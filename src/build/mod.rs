use std::{
    collections::HashMap,
    io::Write,
    path::Path,
    process::{Command, Stdio},
};

use crate::{
    build::BuildError::LoginFailed,
    config_parser::{BuildConfig, BuildSystems},
    deployment::{AgentConfig, Platform, config_parser::platform::RegistryLogin},
};

#[derive(Debug, PartialEq, Eq, thiserror::Error)]
#[allow(clippy::enum_variant_names)]
pub enum BuildError {
    #[error("Image build failed: {0}")]
    BuildFailed(String),
    #[error("Image push failed (is your container tool logged in to the registry?): {0}")]
    PushFailed(String),
    #[error("Image pushed, but tagging the repository failed: {0}")]
    TaggingFailed(String),
    #[error("Docker Login Failed: {0}")]
    LoginFailed(String),
}

#[derive(Debug, PartialEq)]
pub struct BuildSystem {
    system: BuildSystems,
    tag: String,
    architecture: String,
    working_dir: String,
}

impl BuildSystem {
    pub fn new<T: Platform>(
        build_config: &BuildConfig,
        agent_config: &AgentConfig,
        platform: &T,
        working_dir: impl AsRef<Path>,
        tag: &str,
    ) -> Result<Self, BuildError> {
        // Tool availability is verified up front by `preflight`
        let working_dir = working_dir.as_ref();

        Ok(Self {
            system: build_config.system.clone(),
            tag: platform.get_image_uri(agent_config, tag.to_string()),
            architecture: platform.get_os_arch(),
            working_dir: working_dir.display().to_string(),
        })
    }

    // Construct command to run in build
    pub fn build_command(&self) -> Command {
        let mut cmd = Command::new(self.system.to_string());

        // Set required params
        // Docker builds through buildx. Podman's plain `build` supports --platform natively
        if self.system == BuildSystems::Podman {
            cmd.arg("build");
        } else {
            cmd.arg("buildx").arg("build");
        }
        cmd.arg(&self.working_dir);

        // Add tag
        log::debug!("Adding tag to comand: {}", self.tag);
        cmd.arg("-t").arg(&self.tag);

        // --load is buildx only. podman build always stores the image locally
        if self.system != BuildSystems::Podman {
            cmd.arg("--load");
        }

        // Add platform if given
        log::debug!("Adding platform to comand: {}", self.architecture);
        cmd.arg("--platform").arg(&self.architecture);

        // Redirect outputs
        cmd.stdout(Stdio::inherit()).stderr(Stdio::inherit());

        log::debug!("Building with command: {:?}", cmd.get_args());
        cmd
    }

    pub fn push_command(&self) -> Command {
        let mut cmd = Command::new(self.system.to_string());
        cmd.args(["push", &self.tag]);

        cmd
    }

    // TODO add test
    fn login<T: Platform>(&self, platform: &T) -> Result<(), BuildError> {
        let tool = self.system.to_string();
        let registry = self.tag.split('/').next().unwrap_or(&self.tag);

        let Some(login) = platform.registry_login(&tool, registry) else {
            log::info!("Platform needs no registry login. Skipping");
            return Ok(());
        };
        log::info!("Attempting registry login");

        match login {
            // The platform's command does the whole login
            RegistryLogin::Direct(mut cmd) => {
                let output = cmd
                    .output()
                    .map_err(|e| LoginFailed(format!("failed to run login command: {e}")))?;

                if !output.status.success() {
                    return Err(LoginFailed(format!(
                        "login command failed: {}",
                        String::from_utf8_lossy(&output.stderr)
                    )));
                }
            }
            // Run the password command, then pipe its output into `<tool> login`
            RegistryLogin::PasswordStdin {
                username,
                mut password_cmd,
            } => {
                let password_output = password_cmd
                    .output()
                    .map_err(|e| LoginFailed(format!("failed to run password command: {e}")))?;

                if !password_output.status.success() {
                    return Err(LoginFailed(format!(
                        "password command failed: {}",
                        String::from_utf8_lossy(&password_output.stderr)
                    )));
                }

                let mut login_child = Command::new(&tool)
                    .args([
                        "login",
                        "--username",
                        &username,
                        "--password-stdin",
                        registry,
                    ])
                    .stdin(Stdio::piped())
                    .stdout(Stdio::piped())
                    .stderr(Stdio::piped())
                    .spawn()
                    .map_err(|e| LoginFailed(format!("failed to spawn {tool} login: {e}")))?;

                if let Some(mut stdin) = login_child.stdin.take() {
                    stdin.write_all(&password_output.stdout).map_err(|e| {
                        LoginFailed(format!("failed to write password to {tool} stdin: {e}"))
                    })?;
                }

                let login_output = login_child
                    .wait_with_output()
                    .map_err(|e| LoginFailed(format!("failed waiting for {tool} login: {e}")))?;

                if !login_output.status.success() {
                    return Err(LoginFailed(format!(
                        "{tool} login failed: {}",
                        String::from_utf8_lossy(&login_output.stderr)
                    )));
                }
            }
        }

        log::info!("Successfully logged in");
        Ok(())
    }

    pub fn build(&self) -> Result<(), BuildError> {
        let build_status = self
            .build_command()
            .status()
            .map_err(|e| BuildError::BuildFailed(e.to_string()))?;
        if !build_status.success() {
            return Err(BuildError::BuildFailed(format!(
                "Build failed with exit status: {}",
                build_status
            )));
        }

        Ok(())
    }

    pub fn push<T: Platform>(
        &self,
        platform: &T,
        agent_config: &AgentConfig,
        tags: &HashMap<String, String>,
    ) -> Result<(), BuildError> {
        // A platform with no registry login (local) has nowhere to push to
        if platform.registry_login(self.system.as_ref(), "").is_none() {
            log::info!("Platform has no image registry. Skipping push");
            return Ok(());
        }

        // Attempt to login to docker remote
        self.login(platform)?;

        // Push image to remote image_repo
        let push_status = self
            .push_command()
            .status()
            .map_err(|e| BuildError::PushFailed(e.to_string()))?;

        if !push_status.success() {
            return Err(BuildError::PushFailed(format!(
                "Push failed with exit status: {}",
                push_status
            )));
        }

        log::info!("Successfully pushed image");

        // The repository only exists once something has been pushed to it
        if let Some(mut cmd) = platform.repository_tag_command(agent_config, tags) {
            let status = cmd
                .stdout(Stdio::null())
                .status()
                .map_err(|e| BuildError::TaggingFailed(e.to_string()))?;
            if !status.success() {
                return Err(BuildError::TaggingFailed(format!(
                    "Tagging failed with exit status: {status}"
                )));
            }
            log::info!("Successfully tagged repository");
        }

        Ok(())
    }
}

impl Default for BuildSystem {
    fn default() -> Self {
        Self {
            system: BuildSystems::default(),
            tag: "latest".to_string(),
            architecture: "linux/arm64".to_string(),
            working_dir: ".".to_string(),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{
        config_parser::{
            BuildConfig,
            BuildSystems::{self},
        },
        deployment::config_parser::platform::{AwsPlatform, PlatformConfig},
    };
    use rstest::rstest;
    use std::fs::File;
    use tempfile::TempDir;

    #[test]
    fn returns_instance_of_buildsystem() {
        // Create a dockerfile to run test with
        let temp_dir = TempDir::new().unwrap();
        let dockerfile_path = temp_dir.path().join("Dockerfile");
        let _ = File::create(&dockerfile_path).unwrap();

        let agent_config = AgentConfig::default();
        let platform = PlatformConfig::default();
        let _ = BuildSystem::new(
            &BuildConfig {
                system: BuildSystems::Podman,
                ..Default::default()
            },
            &agent_config,
            &platform,
            temp_dir.path(),
            "tag",
        )
        .unwrap();
    }

    #[rstest]
    // #[case(ImageRepoConfig::Local, "", vec![])]
    #[case("12345".to_string(), "us-east-1".to_string(), "12345.dkr.ecr.us-east-1.amazonaws.com/", vec!["--platform", "linux/arm64"])]
    fn test_build_command_with_repo_configs(
        #[case] account_id: String,
        #[case] region: String,
        #[case] _image_prefix: String,
        #[case] platform_args: Vec<&str>,
    ) {
        let agent_name = "test_agent";
        let tag = "test_tag";

        let temp_dir = TempDir::new().unwrap();
        let _ = File::create(temp_dir.path().join("Dockerfile"));

        let platform = PlatformConfig::Aws(AwsPlatform {
            region: region.to_string(),
            account_id: account_id.to_string(),
            ..Default::default()
        });
        let result = BuildSystem::new(
            &BuildConfig::default(),
            &AgentConfig {
                name: agent_name.to_string(),
                ..Default::default()
            },
            &platform,
            temp_dir.path().display().to_string(),
            tag,
        )
        .unwrap();
        // Get the constructed Command
        let cmd = result.build_command();

        // 1. Verify executable program name
        assert_eq!(cmd.get_program(), "docker");

        // 2. Collect and verify command arguments
        let args: Vec<&str> = cmd.get_args().map(|arg| arg.to_str().unwrap()).collect();

        let expected_tag =
            format!("{account_id}.dkr.ecr.{region}.amazonaws.com/{agent_name}:{tag}");
        let mut expected_args = vec![
            "buildx",
            "build",
            temp_dir.path().to_str().unwrap(),
            "-t",
            &expected_tag,
            "--load",
        ];
        expected_args.extend(platform_args);
        assert_eq!(args, expected_args);
    }

    #[test]
    fn test_podman_build_command() {
        let build_system = BuildSystem {
            system: BuildSystems::Podman,
            tag: "registry.example.com/agent:v1".to_string(),
            architecture: "linux/arm64".to_string(),
            working_dir: "/ctx".to_string(),
        };

        let cmd = build_system.build_command();
        assert_eq!(cmd.get_program(), "podman");

        let args: Vec<&str> = cmd.get_args().map(|arg| arg.to_str().unwrap()).collect();
        // No buildx and no --load for podman
        assert_eq!(
            args,
            vec![
                "build",
                "/ctx",
                "-t",
                "registry.example.com/agent:v1",
                "--platform",
                "linux/arm64",
            ]
        );
    }

    #[test]
    fn test_docker_build_command_uses_buildx_and_load() {
        let build_system = BuildSystem {
            system: BuildSystems::Docker,
            tag: "agent:v1".to_string(),
            architecture: "linux/amd64".to_string(),
            working_dir: "/ctx".to_string(),
        };

        let cmd = build_system.build_command();
        assert_eq!(cmd.get_program(), "docker");

        let args: Vec<&str> = cmd.get_args().map(|arg| arg.to_str().unwrap()).collect();
        assert_eq!(
            args,
            vec![
                "buildx",
                "build",
                "/ctx",
                "-t",
                "agent:v1",
                "--load",
                "--platform",
                "linux/amd64",
            ]
        );
    }

    #[test]
    fn test_podman_push_command() {
        let build_system = BuildSystem {
            system: BuildSystems::Podman,
            tag: "registry.example.com/agent:v1".to_string(),
            ..Default::default()
        };

        let cmd = build_system.push_command();
        assert_eq!(cmd.get_program(), "podman");
        let args: Vec<&str> = cmd.get_args().map(|arg| arg.to_str().unwrap()).collect();
        assert_eq!(args, vec!["push", "registry.example.com/agent:v1"]);
    }

    // TODO testing with other remote configs
    #[test]
    fn test_push_command() {
        let account_id = "1";
        let region = "2";
        let agent_name = "3";
        let tag = "4";

        let temp_dir = TempDir::new().unwrap();
        let _ = File::create(temp_dir.path().join("Dockerfile"));

        let platform = PlatformConfig::Aws(AwsPlatform {
            region: region.to_string(),
            account_id: account_id.to_string(),
            ..Default::default()
        });
        let result = BuildSystem::new(
            &BuildConfig::default(),
            &AgentConfig {
                name: agent_name.to_string(),
                ..Default::default()
            },
            &platform,
            temp_dir.path().display().to_string(),
            tag,
        )
        .unwrap();

        let cmd = result.push_command();

        // 1. Verify executable program name
        assert_eq!(cmd.get_program(), "docker");

        // 2. Collect and verify command arguments
        let args: Vec<&str> = cmd.get_args().map(|arg| arg.to_str().unwrap()).collect();

        let expected_args = vec![
            "push".to_string(),
            format!("{account_id}.dkr.ecr.{region}.amazonaws.com/{agent_name}:{tag}"),
        ];
        assert_eq!(args, expected_args);
    }

    #[test]
    fn test_build_only_builds() {
        // A missing tool fails the build step itself, never a later login or push
        let build_system = BuildSystem {
            system: BuildSystems::NotAnExecutable,
            ..Default::default()
        };
        assert!(matches!(
            build_system.build(),
            Err(BuildError::BuildFailed(_))
        ));
    }

    #[test]
    fn test_push_skipped_when_platform_has_no_registry() {
        // The local platform has no registry login, so push returns before running
        // any command. The missing tool would otherwise make it fail.
        let build_system = BuildSystem {
            system: BuildSystems::NotAnExecutable,
            ..Default::default()
        };
        assert_eq!(
            build_system.push(
                &PlatformConfig::default(),
                &AgentConfig::default(),
                &HashMap::new()
            ),
            Ok(())
        );
    }
}

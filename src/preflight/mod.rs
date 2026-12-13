//! Preflight checks: verify that everything a command needs is in place
//! *before* running it, and report every problem at once.

use std::path::Path;
use std::process::{Command, Stdio};

use which::which;

use crate::config_parser::{BuildConfig, DeploymentConfig};
use crate::deployment::Platform;
use crate::deployment::config_parser::platform::{PermissionCheck, RegistryLogin};

#[derive(Debug, PartialEq, Eq, thiserror::Error)]
#[error("Preflight checks failed:\n{}", format_problems(.0))]
pub struct PreflightError(pub Vec<String>);

/// Host CPU architecture in the Docker/OCI naming (amd64, arm64, ...).
fn host_arch() -> &'static str {
    match std::env::consts::ARCH {
        "x86_64" => "amd64",
        "aarch64" => "arm64",
        "x86" => "386",
        other => other,
    }
}

/// Name of the binfmt_misc entry that qemu-user-static registers for an architecture.
fn qemu_binfmt_name(arch: &str) -> Option<&'static str> {
    match arch {
        "arm64" => Some("qemu-aarch64"),
        "amd64" => Some("qemu-x86_64"),
        "arm" => Some("qemu-arm"),
        "386" => Some("qemu-i386"),
        "riscv64" => Some("qemu-riscv64"),
        "ppc64le" => Some("qemu-ppc64le"),
        "s390x" => Some("qemu-s390x"),
        _ => None,
    }
}

/// Check the JSON from `aws ecr describe-repository-creation-templates`: the template
/// must exist and be applied when a repository is created on push.
pub fn check_creation_template(json: &str) -> Result<(), String> {
    let value: serde_json::Value = serde_json::from_str(json)
        .map_err(|e| format!("could not parse the repository creation template: {e}"))?;

    let templates = value["repositoryCreationTemplates"]
        .as_array()
        .map(|a| a.as_slice())
        .unwrap_or(&[]);
    let Some(template) = templates.first() else {
        return Err("the configured ECR repository creation template does not exist".to_string());
    };

    let on_push = template["appliedFor"]
        .as_array()
        .map(|a| a.iter().any(|v| v.as_str() == Some("CREATE_ON_PUSH")))
        .unwrap_or(false);
    if !on_push {
        return Err(
            "the configured ECR repository creation template is not applied for CREATE_ON_PUSH"
                .to_string(),
        );
    }
    Ok(())
}

/// Convert a caller ARN into one `simulate-principal-policy` accepts. Assumed-role
/// session ARNs become the underlying role ARN (any IAM path is not recoverable).
pub fn policy_source_arn(caller_arn: &str) -> String {
    let parts: Vec<&str> = caller_arn.splitn(6, ':').collect();
    if parts.len() == 6
        && let Some(rest) = parts[5].strip_prefix("assumed-role/")
        && let Some(role) = rest.split('/').next()
    {
        return format!("arn:{}:iam::{}:role/{}", parts[1], parts[4], role);
    }
    caller_arn.to_string()
}

/// Check the JSON from `aws iam simulate-principal-policy`: every action must be allowed.
pub fn check_simulation(json: &str) -> Result<(), String> {
    let value: serde_json::Value = serde_json::from_str(json)
        .map_err(|e| format!("could not parse the IAM simulation result: {e}"))?;

    let denied: Vec<String> = value["EvaluationResults"]
        .as_array()
        .map(|a| a.as_slice())
        .unwrap_or(&[])
        .iter()
        .filter(|r| r["EvalDecision"].as_str() != Some("allowed"))
        .map(|r| {
            r["EvalActionName"]
                .as_str()
                .unwrap_or("unknown")
                .to_string()
        })
        .collect();

    if denied.is_empty() {
        Ok(())
    } else {
        Err(format!(
            "the current AWS identity is not allowed to: {} (needed to create the ECR repository on first push)",
            denied.join(", ")
        ))
    }
}

fn format_problems(problems: &[String]) -> String {
    problems
        .iter()
        .map(|p| format!("  - {p}"))
        .collect::<Vec<_>>()
        .join("\n")
}

#[derive(Debug, Default)]
pub struct Preflight {
    problems: Vec<String>,
}

impl Preflight {
    pub fn new() -> Self {
        Self::default()
    }

    /// Record a problem unless `program` is on PATH. Returns whether it was found.
    pub fn require_tool(&mut self, program: &str, needed_for: &str) -> bool {
        if which(program).is_ok() {
            return true;
        }
        self.problems.push(format!(
            "'{program}' was not found on PATH (needed for {needed_for})"
        ));
        false
    }

    pub fn require_file(&mut self, path: &Path, needed_for: &str) {
        if !path.is_file() {
            self.problems.push(format!(
                "'{}' does not exist (needed for {needed_for})",
                path.display()
            ));
        }
    }

    /// Record `problem` unless `program args...` runs and exits successfully.
    pub fn require_success(&mut self, program: &str, args: &[&str], problem: &str) {
        let ok = Command::new(program)
            .args(args)
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .status()
            .map(|s| s.success())
            .unwrap_or(false);

        if !ok {
            self.problems.push(problem.to_string());
        }
    }

    /// Checks for `build`: Dockerfile, container tool (+ buildx, daemon) and QEMU
    /// emulation for cross-architecture builds.
    pub fn build<T: Platform>(
        &mut self,
        build_config: &BuildConfig,
        platform: &T,
        working_dir: &Path,
    ) {
        let tool = build_config.system.to_string();

        self.require_file(&working_dir.join("Dockerfile"), "building the image");

        if self.require_tool(&tool, "building images") {
            // Only docker uses buildx. Podman builds cross-platform with `build --platform`
            if tool == "docker" {
                self.require_success(
                    &tool,
                    &["buildx", "version"],
                    &format!("'{tool} buildx' is not available (the build uses buildx)"),
                );
            }
            self.require_success(
                &tool,
                &["info"],
                &format!("'{tool}' is installed but not responding. Is the daemon running?"),
            );
        }

        // Platforms with a repository creation template (AWS) must have it present
        // Cross-architecture builds run under QEMU user-mode emulation (Linux only check)
        #[cfg(target_os = "linux")]
        self.require_emulation(
            &platform.get_os_arch(),
            host_arch(),
            Path::new("/proc/sys/fs/binfmt_misc"),
        );
    }

    /// Checks for pushing the image: the repository creation template, the caller's
    /// permission to create the repository, and the platform's registry login program.
    pub fn push<T: Platform>(&mut self, build_config: &BuildConfig, platform: &T) {
        let tool = build_config.system.to_string();

        // Platforms with a repository creation template (AWS) must have it present
        if let Some(cmd) = platform.repository_template_check() {
            self.require_repository_template(cmd);
        }

        // The first push creates the repository, so the caller must be allowed to
        if let Some(check) = platform.repository_permission_check() {
            self.require_permissions(check);
        }

        if let Some(login) = platform.registry_login(&tool, "") {
            let cmd = match &login {
                RegistryLogin::Direct(cmd) => cmd,
                RegistryLogin::PasswordStdin { password_cmd, .. } => password_cmd,
            };
            let program = cmd.get_program().to_string_lossy().into_owned();
            self.require_tool(&program, "logging in to the image registry");
        }
    }

    /// If `target_platform` (e.g. `linux/arm64`) differs from the host architecture,
    /// check QEMU emulation is registered and enabled in binfmt_misc.
    pub fn require_emulation(&mut self, target_platform: &str, host_arch: &str, binfmt_dir: &Path) {
        let Some(target_arch) = target_platform.split('/').nth(1) else {
            return;
        };
        if target_arch == host_arch {
            return;
        }

        let Some(name) = qemu_binfmt_name(target_arch) else {
            log::warn!("Cannot verify QEMU emulation for unknown architecture '{target_arch}'");
            return;
        };

        // A registered entry's first line is `enabled` or `disabled`
        let enabled = std::fs::read_to_string(binfmt_dir.join(name))
            .map(|c| c.lines().next() == Some("enabled"))
            .unwrap_or(false);

        if !enabled {
            self.problems.push(format!(
                "Building for {target_platform} on a {host_arch} host needs QEMU emulation, but '{name}' is not registered and enabled in {}",
                binfmt_dir.display()
            ));
        }
    }

    /// Run the platform's describe-template command and check the result.
    pub fn require_repository_template(&mut self, mut cmd: Command) {
        let program = cmd.get_program().to_string_lossy().into_owned();
        // A missing program is already reported by the registry login check
        if which(&program).is_err() {
            return;
        }

        match cmd.output() {
            Err(e) => self.problems.push(format!(
                "failed to run '{program}' to check the repository creation template: {e}"
            )),
            Ok(out) if !out.status.success() => self.problems.push(format!(
                "could not describe the repository creation template (needs ecr:DescribeRepositoryCreationTemplates): {}",
                String::from_utf8_lossy(&out.stderr).trim()
            )),
            Ok(out) => {
                if let Err(problem) = check_creation_template(&String::from_utf8_lossy(&out.stdout))
                {
                    self.problems.push(problem);
                }
            }
        }
    }

    /// Simulate the caller's IAM permissions. If the simulation can't run (no
    /// credentials, or no iam:SimulatePrincipalPolicy) only a warning is logged.
    pub fn require_permissions(&mut self, check: PermissionCheck) {
        if which("aws").is_err() {
            return;
        }

        let identity = Command::new("aws")
            .args([
                "sts",
                "get-caller-identity",
                "--region",
                &check.region,
                "--query",
                "Arn",
                "--output",
                "text",
            ])
            .output();
        let caller = match identity {
            Ok(out) if out.status.success() => {
                String::from_utf8_lossy(&out.stdout).trim().to_string()
            }
            _ => {
                log::warn!("Skipping permission check: could not determine the AWS identity");
                return;
            }
        };

        let mut cmd = Command::new("aws");
        cmd.args([
            "iam",
            "simulate-principal-policy",
            "--region",
            &check.region,
            "--policy-source-arn",
            &policy_source_arn(&caller),
            "--resource-arns",
            &check.resource,
            "--output",
            "json",
            "--action-names",
        ]);
        cmd.args(&check.actions);

        match cmd.output() {
            Ok(out) if out.status.success() => {
                if let Err(problem) = check_simulation(&String::from_utf8_lossy(&out.stdout)) {
                    self.problems.push(problem);
                }
            }
            Ok(out) => log::warn!(
                "Skipping permission check (needs iam:SimulatePrincipalPolicy): {}",
                String::from_utf8_lossy(&out.stderr).trim()
            ),
            Err(e) => log::warn!("Skipping permission check: {e}"),
        }
    }

    /// Checks for `plan` / `apply` / `destroy`: the terraform/tofu binary.
    pub fn deployment(&mut self, deployment_config: &DeploymentConfig) {
        self.require_tool(
            deployment_config.tool.as_ref(),
            "planning and applying infrastructure",
        );
    }

    pub fn finish(self) -> Result<(), PreflightError> {
        if self.problems.is_empty() {
            Ok(())
        } else {
            Err(PreflightError(self.problems))
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::config_parser::{BuildSystems, DeploymentTool};
    use crate::deployment::config_parser::platform::PlatformConfig;
    use tempfile::TempDir;

    #[test]
    fn assumed_role_arn_becomes_role_arn() {
        assert_eq!(
            policy_source_arn("arn:aws:sts::123:assumed-role/Dev/session-1"),
            "arn:aws:iam::123:role/Dev"
        );
        let user = "arn:aws:iam::123:user/ava";
        assert_eq!(policy_source_arn(user), user);
    }

    #[test]
    fn simulation_all_allowed() {
        let json = r#"{"EvaluationResults":[{"EvalActionName":"ecr:CreateRepository","EvalDecision":"allowed"},{"EvalActionName":"ecr:TagResource","EvalDecision":"allowed"}]}"#;
        assert_eq!(check_simulation(json), Ok(()));
    }

    #[test]
    fn simulation_reports_denied_actions() {
        let json = r#"{"EvaluationResults":[{"EvalActionName":"ecr:CreateRepository","EvalDecision":"implicitDeny"},{"EvalActionName":"ecr:TagResource","EvalDecision":"allowed"}]}"#;
        let err = check_simulation(json).unwrap_err();
        assert!(err.contains("ecr:CreateRepository"));
        assert!(!err.contains("ecr:TagResource"));
    }

    #[test]
    fn creation_template_valid() {
        let json = r#"{"repositoryCreationTemplates":[{"prefix":"agents","appliedFor":["CREATE_ON_PUSH","REPLICATION"]}]}"#;
        assert_eq!(check_creation_template(json), Ok(()));
    }

    #[test]
    fn creation_template_missing() {
        let json = r#"{"repositoryCreationTemplates":[]}"#;
        assert!(
            check_creation_template(json)
                .unwrap_err()
                .contains("does not exist")
        );
    }

    #[test]
    fn creation_template_not_for_create_on_push() {
        let json =
            r#"{"repositoryCreationTemplates":[{"prefix":"agents","appliedFor":["REPLICATION"]}]}"#;
        assert!(
            check_creation_template(json)
                .unwrap_err()
                .contains("CREATE_ON_PUSH")
        );
    }

    #[test]
    fn creation_template_bad_json() {
        assert!(check_creation_template("not json").is_err());
    }

    #[test]
    fn emulation_skipped_for_same_arch() {
        let dir = TempDir::new().unwrap();
        let mut pf = Preflight::new();
        pf.require_emulation("linux/arm64", "arm64", dir.path());
        assert!(pf.finish().is_ok());
    }

    #[test]
    fn emulation_missing_is_reported() {
        let dir = TempDir::new().unwrap();
        let mut pf = Preflight::new();
        pf.require_emulation("linux/arm64", "amd64", dir.path());
        assert!(
            pf.finish()
                .unwrap_err()
                .to_string()
                .contains("qemu-aarch64")
        );
    }

    #[test]
    fn emulation_registered_and_enabled_passes() {
        let dir = TempDir::new().unwrap();
        std::fs::write(
            dir.path().join("qemu-aarch64"),
            "enabled\ninterpreter /usr/bin/qemu-aarch64-static\n",
        )
        .unwrap();
        let mut pf = Preflight::new();
        pf.require_emulation("linux/arm64", "amd64", dir.path());
        assert!(pf.finish().is_ok());
    }

    #[test]
    fn emulation_disabled_is_reported() {
        let dir = TempDir::new().unwrap();
        std::fs::write(dir.path().join("qemu-aarch64"), "disabled\n").unwrap();
        let mut pf = Preflight::new();
        pf.require_emulation("linux/arm64", "amd64", dir.path());
        assert!(pf.finish().is_err());
    }

    #[test]
    fn missing_tool_is_reported() {
        let mut pf = Preflight::new();
        assert!(!pf.require_tool("definitely-not-a-real-binary", "testing"));
        let err = pf.finish().unwrap_err();
        assert_eq!(err.0.len(), 1);
        assert!(err.0[0].contains("definitely-not-a-real-binary"));
    }

    #[test]
    fn present_tool_passes() {
        // cargo is on PATH whenever the tests run
        let mut pf = Preflight::new();
        assert!(pf.require_tool("cargo", "testing"));
        assert!(pf.finish().is_ok());
    }

    #[test]
    fn missing_file_is_reported() {
        let dir = TempDir::new().unwrap();
        let mut pf = Preflight::new();
        pf.require_file(&dir.path().join("Dockerfile"), "testing");
        assert_eq!(pf.finish().unwrap_err().0.len(), 1);
    }

    #[test]
    fn failing_command_is_reported() {
        let mut pf = Preflight::new();
        pf.require_success("definitely-not-a-real-binary", &[], "it broke");
        assert_eq!(pf.finish().unwrap_err().0, vec!["it broke".to_string()]);
    }

    #[test]
    fn build_reports_all_problems_together() {
        let dir = TempDir::new().unwrap();
        let config = BuildConfig {
            system: BuildSystems::NotAnExecutable,
            ..Default::default()
        };

        let mut pf = Preflight::new();
        pf.build(&config, &PlatformConfig::default(), dir.path());

        // Missing Dockerfile and missing build tool, in one error
        let err = pf.finish().unwrap_err();
        assert_eq!(err.0.len(), 2);
        assert!(err.to_string().contains("Dockerfile"));
        assert!(err.to_string().contains("notanexecutable"));
    }

    #[test]
    fn deployment_reports_missing_tool() {
        let config = DeploymentConfig {
            tool: DeploymentTool::NotAnExecutable,
            ..Default::default()
        };

        let mut pf = Preflight::new();
        pf.deployment(&config);
        assert!(
            pf.finish()
                .unwrap_err()
                .to_string()
                .contains("notanexecutable")
        );
    }

    #[test]
    fn push_needs_nothing_for_platform_without_registry() {
        // The local platform has no registry, template or permission requirements
        let mut pf = Preflight::new();
        pf.push(&BuildConfig::default(), &PlatformConfig::default());
        assert!(pf.finish().is_ok());
    }
}

use std::io::IsTerminal;
use std::path::Path;
use std::process::{Command, Stdio};

// mod components2;
mod helper_functions;
pub use helper_functions::backend_hcl;

pub mod config_parser;

use crate::config_parser::DeploymentConfig;
pub use crate::config_parser::DeploymentTool;
use crate::deployment::DeploymentSystemError::ApplyCancelled;
pub use crate::deployment::config_parser::AgentProjectConfig;
use crate::shared::command_runner::run_with_prefix;
use cliclack::{confirm, outro, outro_cancel};
use which::which;

pub use crate::deployment::config_parser::agent::AgentConfig;
pub use crate::deployment::config_parser::platform::Platform;

#[derive(Debug, PartialEq, Eq, thiserror::Error)]
pub enum DeploymentSystemError {
    #[error("Deployment tool '{0}' was not found on PATH")]
    ToolNotOnPath(String),
    #[error("Plan file does not exist: {0}")]
    PlanFileDoesNotExist(String),
    #[error("Planning failed: {0}")]
    PlanningFailed(String),
    #[error("Init failed: {0}")]
    InitFailed(String),
    #[error("Apply failed: {0}")]
    ApplyFailed(String),
    #[error("Apply Cancelled: {0}")]
    ApplyCancelled(String),
}

#[derive(Debug, PartialEq)]
pub struct DeploymentSystem {
    system: DeploymentTool,
}

impl DeploymentSystem {
    pub fn new(config: &DeploymentConfig) -> Result<Self, DeploymentSystemError> {
        let deployment_tool = config.tool.to_string();

        // Check the selected deployment tool is installed
        if which(&deployment_tool).is_err() {
            return Err(DeploymentSystemError::ToolNotOnPath(deployment_tool));
        }

        // Return instance
        Ok(Self {
            system: config.tool.clone(),
        })
    }

    pub fn init_command(&self, context: impl AsRef<Path>) -> Command {
        let mut cmd = Command::new(self.system.to_string());

        // Set working dir
        cmd.arg(format!("-chdir={}", context.as_ref().display()));

        // Set required params
        cmd.arg("init");

        // Never let tofu/terraform prompt. This CLI handles confirmation itself
        cmd.arg("-input=false");

        // Needed as backend gets recreated everytime
        // TODO Can maybe remove if the terraform.tf stops getting remade?
        cmd.arg("-reconfigure");

        // Redirect outputs
        cmd.stdout(Stdio::inherit()).stderr(Stdio::inherit());

        cmd
    }

    pub fn init(&self, context: &Path) -> Result<(), DeploymentSystemError> {
        let _terraform_dir = context.join(".terraform");

        // if terraform_dir.exists() {
        //     log::debug!("Terraform already initialized. Skipping init.");
        //     return Ok(());
        // }
        // log::info!("Directory not initialized. Initilizing");

        let status = run_with_prefix(&mut self.init_command(context), " |")
            .map_err(|e| DeploymentSystemError::InitFailed(e.to_string()))?;
        if !status.success() {
            return Err(DeploymentSystemError::InitFailed(format!(
                "Init failed with exit status: {}",
                status
            )));
        }
        Ok(())
    }

    pub fn plan_command(&self, context: impl AsRef<Path>, destroy: bool) -> Command {
        let mut cmd = Command::new(self.system.to_string());

        // Set working dir
        cmd.arg(format!("-chdir={}", context.as_ref().display()));

        // Set required params
        cmd.args([
            "plan",
            "-input=false",
            "--detailed-exitcode",
            "--out",
            "plan.out",
        ]);

        // If destroy is true add the destroy flag
        if destroy {
            cmd.arg("-destroy");
        }

        log::debug!("Planning with command args: {:?}", cmd.get_args());
        cmd
    }

    pub fn plan(&self, context: &Path, destroy: bool) -> Result<bool, DeploymentSystemError> {
        // Execute terraform plan
        let status = run_with_prefix(&mut self.plan_command(context, destroy), " |")
            .map_err(|e| DeploymentSystemError::PlanningFailed(e.to_string()))?;
        match status.code() {
            Some(0) => {
                // Success, but no changes detected.
                log::debug!("No changes detected.");
                Ok(false)
            }
            Some(2) => {
                // Success, and changes ARE pending.
                log::debug!("Changes detected.");
                Ok(true)
            }
            Some(code) => {
                // An error happened
                Err(DeploymentSystemError::PlanningFailed(format!(
                    "Planning failed with exit code: {}",
                    code
                )))
            }
            None => Err(DeploymentSystemError::PlanningFailed(
                "Planning process terminated abnormally (e.g., by a signal)".into(),
            )),
        }
    }

    pub fn apply_command(
        &self,
        working_dir: impl AsRef<Path>,
    ) -> Result<Command, DeploymentSystemError> {
        let plan_file = working_dir.as_ref().join("plan.out");

        let mut cmd = Command::new(self.system.to_string());
        cmd.arg(format!("-chdir={}", working_dir.as_ref().display()));

        // Ensure plan file exists
        if !plan_file.exists() {
            return Err(DeploymentSystemError::PlanFileDoesNotExist(
                plan_file.display().to_string(),
            ));
        }

        // Set the path to the plan file
        cmd.args(["apply", "-input=false", "plan.out"]);

        log::debug!("applying with command args: {:?}", cmd.get_args());
        Ok(cmd)
    }

    fn request_approval(&self, question: impl AsRef<str>, default_answer: bool) -> bool {
        let res = confirm(question.as_ref())
            .initial_value(default_answer)
            .interact();

        match res {
            Ok(ans) => ans,
            Err(err) => {
                let _ = outro_cancel(format!("Cancelled due to err: {}", err));
                false
            }
        }
    }

    pub fn apply(
        &self,
        context: &Path,
        question: impl AsRef<str>,
        auto_approve: bool,
    ) -> Result<(), DeploymentSystemError> {
        // Without a terminal the prompt can't be answered. Require explicit consent
        if !auto_approve && !std::io::stdin().is_terminal() {
            return Err(ApplyCancelled(
                "no terminal available to confirm. Re-run with --yes to approve non-interactively"
                    .to_string(),
            ));
        }

        // Prompt user and handle result
        if !auto_approve && !self.request_approval(question, false) {
            return Err(ApplyCancelled("declined at prompt".to_string()));
        }
        let _ = outro("Applying changes");

        let status = run_with_prefix(&mut self.apply_command(context)?, " |")
            .map_err(|e| DeploymentSystemError::ApplyFailed(e.to_string()))?;

        if status.success() {
            log::info!("Successfully applied infrastructure");
            Ok(())
        } else {
            Err(DeploymentSystemError::ApplyFailed(format!(
                "{} apply failed with exit code: {:?}",
                self.system,
                status.code()
            )))
        }
    }
}

#[cfg(test)]
mod tests {
    use std::fs::File;

    use tempfile::TempDir;

    use super::*;
    use crate::config_parser::{DeploymentConfig, DeploymentTool};
    use rstest::{fixture, rstest};

    // Built directly so these command-construction tests do not need tofu
    // installed. `new` (which checks the PATH) is covered separately.
    #[fixture]
    fn system() -> DeploymentSystem {
        DeploymentSystem {
            system: DeploymentTool::Tofu,
        }
    }

    #[test]
    fn returns_error_when_binary_missing() {
        // Create the instance of DeploymentSystem
        let system = DeploymentSystem::new(&DeploymentConfig {
            tool: DeploymentTool::NotAnExecutable,
            ..Default::default()
        });

        assert_eq!(
            system,
            Err(DeploymentSystemError::ToolNotOnPath(
                "notanexecutable".into()
            ))
        );
    }

    #[rstest]
    fn returns_instance_of_buildsystem(system: DeploymentSystem) {
        assert_eq!(system.system, DeploymentTool::Tofu);
    }

    #[rstest]
    fn test_init_command_is_correct(system: DeploymentSystem) {
        let temp_dir = TempDir::new().unwrap();

        // Get the constructed Command
        let cmd = system.init_command(temp_dir.path());

        // 1. Verify executable program name
        assert_eq!(cmd.get_program(), "tofu");

        // 2. Collect and verify command arguments
        let args: Vec<&str> = cmd.get_args().map(|arg| arg.to_str().unwrap()).collect();
        let expected_args = vec![
            format!("-chdir={}", temp_dir.path().display()),
            "init".to_string(),
            "-input=false".to_string(),
            "-reconfigure".to_string(),
        ];
        assert_eq!(args, expected_args);
    }

    #[rstest]
    #[case::plan(false, None)]
    #[case::destroy(true, Some("-destroy"))]
    fn test_plan_command_is_correct(
        system: DeploymentSystem,
        #[case] destroy: bool,
        #[case] expected_arg: Option<&str>,
    ) {
        let temp_dir = TempDir::new().unwrap();

        // Get the constructed Command
        let cmd = system.plan_command(temp_dir.path(), destroy);

        // 1. Verify executable program name
        assert_eq!(cmd.get_program(), "tofu");

        // 2. Collect and verify command arguments
        let args: Vec<&str> = cmd.get_args().map(|arg| arg.to_str().unwrap()).collect();
        let mut expected_args = vec![
            format!("-chdir={}", temp_dir.path().display()),
            "plan".to_string(),
            "-input=false".to_string(),
            "--detailed-exitcode".to_string(),
            "--out".to_string(),
            "plan.out".to_string(),
        ];

        // Add destroy flag maybe
        if let Some(arg) = expected_arg {
            expected_args.push(arg.to_string());
        }

        assert_eq!(args, expected_args);
    }

    #[rstest]
    fn test_apply_command_missing_plan_file(system: DeploymentSystem) {
        let temp_dir = TempDir::new().unwrap();

        // Get the constructed Command
        let cmd = system.apply_command(temp_dir.path());

        assert_eq!(
            cmd.err().unwrap(),
            DeploymentSystemError::PlanFileDoesNotExist(
                temp_dir
                    .path()
                    .join("plan.out")
                    .to_str()
                    .unwrap()
                    .to_string()
            )
        );
    }

    #[rstest]
    fn test_apply_command_is_correct(system: DeploymentSystem) {
        let temp_dir = TempDir::new().unwrap();

        // Create a plan file
        let plan_file_path = temp_dir.path().join("plan.out");
        let _ = File::create(&plan_file_path).unwrap();

        // Get the constructed Command
        let cmd = system.apply_command(temp_dir.path()).unwrap();

        // 1. Verify executable program name
        assert_eq!(cmd.get_program(), "tofu");

        // 2. Collect and verify command arguments
        let args: Vec<&str> = cmd.get_args().map(|arg| arg.to_str().unwrap()).collect();
        let expected_args = vec![
            format!("-chdir={}", temp_dir.path().display()),
            "apply".to_string(),
            "-input=false".to_string(),
            "plan.out".to_string(),
        ];
        assert_eq!(args, expected_args);
    }
}

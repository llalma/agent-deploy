use clap::{Parser, Subcommand};
use std::path::PathBuf;

#[derive(Subcommand)]
pub enum Commands {
    /// Check the working directory and agent.yaml for correctness
    Validate {},
    /// Build the agent container image
    Build {
        /// Image tag to build
        #[arg(long, default_value = "latest")]
        tag: String,
    },
    /// Push an already built image to the platform's registry
    Push {
        /// Image tag to push
        #[arg(long, default_value = "latest")]
        tag: String,
    },
    /// Preview the infrastructure changes Terraform/OpenTofu would make
    Plan {
        /// Image tag to plan for
        #[arg(long, default_value = "latest")]
        tag: String,
    },
    /// Apply the infrastructure changes for an already built and pushed image
    Apply {
        /// Image tag to apply
        #[arg(long, default_value = "latest")]
        tag: String,
    },
    /// Build and deploy the agent, asking for confirmation before applying
    Deploy {
        /// Image tag to build and deploy
        #[arg(long, default_value = "latest")]
        tag: String,
    },
    /// Destroy the deployed infrastructure, asking for confirmation first
    Destroy {},
    /// Create template files for a new agent project in the working directory
    Init {},
}

#[derive(Parser)]
#[command(
    author,
    version,
    about,
    long_about = None,
    after_help = "Platforms: aws (Bedrock AgentCore), azure (Foundry, EXPERIMENTAL: incomplete and may change or break), local (Preview)"
)]
pub struct Cli {
    /// Path to the platform config (agent-cli.yaml). Relative paths are resolved from the
    /// current directory, not from --working-dir
    #[arg(short, long, global = true, default_value = "agent-cli.yaml")]
    pub config: PathBuf,

    /// Skip the confirmation prompt (required when not running in a terminal, e.g. CI)
    #[arg(short = 'y', long, global = true)]
    pub yes: bool,

    /// Directory containing the agent project (agent.yaml and the agent code)
    #[arg(long, default_value = ".")]
    pub working_dir: PathBuf,

    #[command(subcommand)]
    pub command: Commands,
}

#[cfg(test)]
mod tests {
    use super::*;

    fn parse(args: &[&str]) -> Result<Cli, clap::Error> {
        Cli::try_parse_from(std::iter::once("agent-deployment-cli").chain(args.iter().copied()))
    }

    #[test]
    fn build_defaults_tag_to_latest() {
        let cli = parse(&["build"]).unwrap();
        assert!(matches!(cli.command, Commands::Build { ref tag } if tag == "latest"));
    }

    #[test]
    fn push_defaults_tag_to_latest() {
        let cli = parse(&["push"]).unwrap();
        assert!(matches!(cli.command, Commands::Push { ref tag } if tag == "latest"));
    }

    #[test]
    fn push_accepts_a_tag() {
        let cli = parse(&["push", "--tag", "v1"]).unwrap();
        assert!(matches!(cli.command, Commands::Push { ref tag } if tag == "v1"));
    }

    #[test]
    fn deploy_accepts_a_tag() {
        let cli = parse(&["deploy", "--tag", "v1"]).unwrap();
        assert!(matches!(cli.command, Commands::Deploy { ref tag } if tag == "v1"));
    }

    #[test]
    fn build_and_deploy_have_no_push_flag() {
        assert!(parse(&["build", "--no-push"]).is_err());
        assert!(parse(&["deploy", "--no-push"]).is_err());
    }

    #[test]
    fn every_subcommand_and_flag_has_help_text() {
        use clap::CommandFactory;
        let cmd = Cli::command();
        for sub in cmd.get_subcommands() {
            assert!(
                sub.get_about().is_some(),
                "subcommand `{}` has no description",
                sub.get_name()
            );
        }
        for arg in cmd.get_arguments().chain(
            cmd.get_subcommands()
                .flat_map(|s| s.get_arguments())
                .filter(|a| a.get_id() != "help"),
        ) {
            if matches!(arg.get_id().as_str(), "help" | "version") {
                continue;
            }
            assert!(
                arg.get_help().is_some(),
                "argument `{}` has no help text",
                arg.get_id()
            );
        }
    }

    #[test]
    fn default_config_path() {
        let cli = parse(&["validate"]).unwrap();
        assert_eq!(cli.config, PathBuf::from("agent-cli.yaml"));
    }
}

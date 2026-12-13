mod build_system;
mod deployment_system;
mod logging;
mod tags;

pub use build_system::{BuildConfig, BuildSystems, ROOT_TEMPLATE, default_creation_template};

pub use deployment_system::{DeploymentConfig, DeploymentTool, StateBackend};

use logging::LoggingConfig;
#[cfg(test)]
pub use tags::TagRule;
pub use tags::TagsConfig;

use serde::Deserialize;
use std::fs;
use std::path::Path;

#[derive(Debug, Deserialize, Default)]
pub struct AppConfig {
    pub tags: TagsConfig,
    pub build_config: BuildConfig,
    pub deployment_config: DeploymentConfig,

    #[serde(default)]
    pub logging: LoggingConfig,
}

impl AppConfig {
    // Parse from string
    pub fn parse(content: &str) -> Result<Self, Box<dyn std::error::Error>> {
        let config: AppConfig = serde_yaml::from_str(content)?;
        Ok(config)
    }

    // Load file into string
    pub fn load<P: AsRef<Path>>(path: P) -> Result<Self, Box<dyn std::error::Error>> {
        let content = fs::read_to_string(path.as_ref()).map_err(|e| {
            format!(
                "Failed to read config '{}': {e} (use --config to point at one)",
                path.as_ref().display()
            )
        })?;
        Self::parse(&content)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use pretty_assertions::assert_eq;

    #[test]
    fn test_yaml_struct() {
        let sample_yaml = include_str!("../../tests/config/valid_config.yaml");
        let config = AppConfig::parse(sample_yaml).unwrap();

        assert_eq!(
            config.deployment_config.state_location,
            StateBackend::S3 {
                bucket: "test-state-123456789012-ap-southeast-2-an".to_string(),
                region: "ap-southeast-2".to_string(),
            }
        );
    }

    fn config_with_state(state: &str) -> String {
        format!(
            r#"
tags:
  allow_extra_tags: true
  required: []
build_config:
  system: docker
  image_repository:
    type: local
deployment_config:
  tool: tofu
  state_location:
{state}
"#
        )
    }

    #[test]
    fn test_local_state() {
        let config = AppConfig::parse(&config_with_state("    type: local")).unwrap();
        assert_eq!(config.deployment_config.state_location, StateBackend::Local);
    }

    #[test]
    fn test_aws_is_not_a_state_backend() {
        // The state backend is named after the backend ("s3"), not a cloud
        let state = "    type: aws\n    bucket: b\n    region: r";
        assert!(AppConfig::parse(&config_with_state(state)).is_err());
    }
}

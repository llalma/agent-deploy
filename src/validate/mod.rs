use std::{fs::File, path::PathBuf};

use crate::{deployment::AgentProjectConfig, init::REQUIRED_FILES};
use thiserror::Error;

#[derive(Error, Debug)]
pub enum ValidationError {
    #[error("Path does not exist or is not a directory: {0:?}")]
    NotADirectory(PathBuf),

    #[error("Required file '{file}' is missing in directory {dir:?}")]
    MissingFile { dir: PathBuf, file: String },

    #[error(transparent)]
    IoError(#[from] std::io::Error),

    #[error("Failed to parse YAML syntax or schema in '{path}': {source}")]
    YamlError {
        path: PathBuf,
        #[source]
        source: serde_yaml::Error,
    },
}

// Validate the directory exists and contains required files
fn validate_working_dir(working_dir: &std::path::Path) -> Result<(), ValidationError> {
    // Validate working_dir exists
    if !working_dir.exists() || !working_dir.is_dir() {
        return Err(ValidationError::NotADirectory(working_dir.to_path_buf()));
    }

    // Validate that required files are presenet
    for &f in REQUIRED_FILES {
        if !working_dir.join(f).is_file() {
            return Err(ValidationError::MissingFile {
                dir: working_dir.to_path_buf(),
                file: f.to_string(),
            });
        }
    }

    Ok(())
}

pub fn validate(working_dir: PathBuf) -> Result<(), ValidationError> {
    // Validate the working dir
    validate_working_dir(&working_dir)?;

    // Validate agent.yaml
    let agent_path = working_dir.join("agent.yaml");
    let file = File::open(&agent_path)?; // Uses ? instead of .unwrap() to catch IO errors cleanly

    let _config: AgentProjectConfig =
        serde_yaml::from_reader(file).map_err(|e| ValidationError::YamlError {
            path: agent_path.clone(),
            source: e,
        })?;

    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;
    use tempfile::tempdir;

    #[test]
    fn test_validate_not_a_directory() {
        let non_existent_path = PathBuf::from("path/that/definitely/does/not/exist_abc123");

        let result = validate(non_existent_path);

        assert!(matches!(result, Err(ValidationError::NotADirectory(_))));
    }

    #[test]
    fn test_validate_missing_required_file() {
        let temp = tempdir().unwrap();
        let working_dir = temp.path().to_path_buf();

        // We leave REQUIRED_FILES uncreated intentionally
        let result = validate(working_dir);

        assert!(matches!(result, Err(ValidationError::MissingFile { .. })));
    }

    #[test]
    fn test_validate_invalid_yaml() {
        let temp = tempdir().unwrap();
        let working_dir = temp.path().to_path_buf();

        // 1. Create all REQUIRED_FILES so it passes directory check
        for &f in REQUIRED_FILES {
            fs::write(working_dir.join(f), "dummy content").unwrap();
        }

        // 2. Write invalid/malformed YAML to agent.yaml
        let bad_yaml = "some_key: [unclosed array bracket";
        fs::write(working_dir.join("agent.yaml"), bad_yaml).unwrap();

        let result = validate(working_dir);

        assert!(matches!(result, Err(ValidationError::YamlError { .. })));
    }

    #[test]
    fn test_validate_success() {
        let temp = tempdir().unwrap();
        let working_dir = temp.path().to_path_buf();

        // 1. Create all REQUIRED_FILES
        for &f in REQUIRED_FILES {
            fs::write(working_dir.join(f), "dummy content").unwrap();
        }

        // 2. Write a valid YAML representation of AgentProjectConfig
        // (Adjust these fields to match whatever keys your AgentProjectConfig struct expects)
        let valid_yaml = r#"
            platform_config: 
              provider: azure
              region: swedencentral
              resource_group_id: /subscriptions/00000000-0000-0000-0000-000000000000/resourceGroups/my-resource-group
              acr_id: /subscriptions/00000000-0000-0000-0000-000000000000/resourceGroups/my-resource-group/providers/Microsoft.ContainerRegistry/registries/myregistry
            agent_config:
              name: test-agent-8
              runtime_type: Agent
              network_mode: Public
              env_vars:
                test: test
            tags:
              tag1: val1
              tag2: A-000000
              tag3: r
        "#;
        fs::write(working_dir.join("agent.yaml"), valid_yaml).unwrap();

        let result = validate(working_dir);

        // If your test YAML doesn't match the exact schema of AgentProjectConfig,
        // adjust `valid_yaml` fields above to satisfy serde's deserializer.
        assert!(
            result.is_ok(),
            "Expected validation to succeed, got: {:?}",
            result
        );
    }
}

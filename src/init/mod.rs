use include_dir::{Dir, include_dir};
use std::fs;
use std::io;
use std::path::Path;

pub static REQUIRED_FILES: &[&str] = &[
    "agent.yaml",
    "Dockerfile",
    "agent.py",
    "requirements.txt",
    ".dockerignore",
];
static TEMPLATES: Dir = include_dir!("src/init/templates");

pub fn create_files(folder_path: impl AsRef<Path>) -> io::Result<()> {
    let folder = folder_path.as_ref();
    fs::create_dir_all(folder)?;

    // Adjust the relative path to point to your actual template files
    for f in REQUIRED_FILES {
        if let Some(file) = TEMPLATES.get_file(f) {
            fs::write(folder.join(f), file.contents())?;
        }
    }

    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{config_parser::TagsConfig, deployment::AgentProjectConfig};
    use tempfile::tempdir;

    #[test]
    fn test_template_config_generates_hcl() -> Result<(), Box<dyn std::error::Error>> {
        let temp_dir = tempdir()?;
        create_files(temp_dir.path())?;

        let mut config =
            AgentProjectConfig::new(temp_dir.path().join("agent.yaml"), &TagsConfig::default())?;
        let generated = hcl::to_string(&config.generate_hcl("v1").generated)?;

        assert!(generated.contains("aws_bedrockagentcore_agent_runtime"));
        assert!(generated.contains("MODEL_PRIMARY"));
        Ok(())
    }

    #[test]
    fn test_create_files_writes_embedded_content() -> io::Result<()> {
        // 1. Create a temporary directory for the output
        let temp_dir = tempdir()?;

        // 2. Call the function
        create_files(temp_dir.path())?;

        // 3. Verify that all files were created and their contents
        // match what was embedded via include_bytes!
        assert_eq!(
            fs::read(temp_dir.path().join("agent.yaml"))?,
            include_bytes!("templates/agent.yaml") as &[u8]
        );
        assert_eq!(
            fs::read(temp_dir.path().join("Dockerfile"))?,
            include_bytes!("templates/Dockerfile") as &[u8]
        );
        assert_eq!(
            fs::read(temp_dir.path().join("agent.py"))?,
            include_bytes!("templates/agent.py") as &[u8]
        );
        assert_eq!(
            fs::read(temp_dir.path().join("requirements.txt"))?,
            include_bytes!("templates/requirements.txt") as &[u8]
        );

        Ok(())
    }
}

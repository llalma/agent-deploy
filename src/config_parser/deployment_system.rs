use serde::Deserialize;
use strum::{AsRefStr, Display};

#[derive(Debug, Deserialize, PartialEq, Eq, Display, AsRefStr, Default, Clone)]
#[serde(rename_all = "lowercase")]
#[strum(serialize_all = "lowercase")]
pub enum DeploymentTool {
    #[default]
    Tofu,
    Terraform,
    #[cfg(test)]
    NotAnExecutable,
}

// Where TF state is stored. Not reliant on agent location
#[derive(Debug, Deserialize, PartialEq, Eq, Default, Clone)]
#[serde(tag = "type", rename_all = "lowercase")]
pub enum StateBackend {
    #[default]
    Local,
    S3 {
        bucket: String,
        region: String,
    },
}

#[derive(Debug, Deserialize, Default)]
pub struct DeploymentConfig {
    pub tool: DeploymentTool,
    pub state_location: StateBackend,
}

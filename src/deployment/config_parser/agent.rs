use std::collections::HashMap;

use crate::deployment::config_parser::deserialize_literals;
use hcl::Expression;
use serde::Deserialize;

#[derive(Debug, Deserialize)]
pub enum RuntimeType {
    Agent,
    McpServer,
}

#[derive(Debug, Deserialize)]
pub struct AgentConfig {
    pub name: String,
    pub runtime_type: RuntimeType,
    #[serde(default, deserialize_with = "deserialize_literals")]
    pub env_vars: HashMap<String, Expression>,
}

impl Default for AgentConfig {
    fn default() -> Self {
        AgentConfig {
            name: "AgentName".to_string(),
            runtime_type: RuntimeType::Agent,
            env_vars: HashMap::new(),
        }
    }
}

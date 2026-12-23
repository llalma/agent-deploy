use serde::Deserialize;

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct LLMConfig {
    /// Model or system inference profile ID, e.g. `apac.amazon.nova-lite-v1:0`
    pub model: String,
    /// The role the model plays in the agent, e.g. `primary`
    pub name: String,
}

impl LLMConfig {
    /// Environment variable the agent reads this model's ARN from.
    pub fn env_var(&self) -> String {
        format!("MODEL_{}", self.name.to_uppercase())
    }
}

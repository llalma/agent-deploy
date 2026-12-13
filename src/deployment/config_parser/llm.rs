use serde::Deserialize;

#[derive(Debug, Deserialize)]
pub struct LLMConfig {
    pub model: String,
    pub name: Option<String>,
}

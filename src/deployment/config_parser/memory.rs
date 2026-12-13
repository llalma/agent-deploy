use serde::{Deserialize, Serialize};
use strum::{AsRefStr, Display};

#[derive(Debug, Deserialize, PartialEq, Eq, Display, AsRefStr, Default, Serialize)]
#[serde(rename_all = "lowercase")]
#[strum(serialize_all = "lowercase")]
pub enum MemoryStrategy {
    #[default]
    Semantic,
    Summarization,
    #[strum(serialize = "USER_PREFERENCE")]
    UserPreference,
    Episodic,
}

#[derive(Debug, Deserialize)]
pub struct MemoryConfig {
    pub expiry_duration: u64,
    pub strategy: MemoryStrategy,
}

use serde::Deserialize;
use strum::AsRefStr;

#[derive(Debug, Deserialize, PartialEq, Eq, AsRefStr, Default)]
#[serde(rename_all = "lowercase")]
#[strum(serialize_all = "lowercase")]
pub enum Levels {
    Debug,
    #[default]
    Info,
    Error,
}

#[derive(Debug, Deserialize, Default)]
pub struct LoggingConfig {
    pub level: Levels,
}

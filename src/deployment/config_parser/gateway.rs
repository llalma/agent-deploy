use serde::Deserialize;

#[derive(Deserialize, Debug)]
#[allow(clippy::upper_case_acronyms)]
pub enum GatewayAuth {
    #[serde(rename = "oauth")]
    OAuth {
        provider: String,
        grant_type: String,
        scopes: Vec<String>,
    },
    #[serde(rename = "jwt")]
    JWT {},
    #[serde(rename = "iam")]
    IAMRole { service: Option<String> },
}

#[derive(Debug, Deserialize)]
pub struct GatewayConfig {
    pub id: String,
    #[serde(with = "serde_yaml::with::singleton_map")]
    pub auth: GatewayAuth,
}

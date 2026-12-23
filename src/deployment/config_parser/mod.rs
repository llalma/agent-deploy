use std::collections::{HashMap, HashSet};
use std::path::PathBuf;

use hcl::{Body, Expression};
use regex::Regex;
use serde::{Deserialize, Deserializer};

pub mod platform;
use crate::deployment::config_parser::agent::NetworkMode;
pub use crate::deployment::config_parser::platform::Platform;
use crate::deployment::config_parser::platform::PlatformConfig;

pub mod agent;
pub use crate::deployment::config_parser::agent::AgentConfig;

mod memory;
use crate::deployment::config_parser::memory::MemoryConfig;

mod llm;
use crate::deployment::config_parser::llm::LLMConfig;

mod gateway;
use crate::deployment::config_parser::gateway::GatewayConfig;

mod tags;
use crate::config_parser::TagsConfig;
use crate::deployment::config_parser::tags::TagValidationError;

fn deserialize_literals<'de, D>(d: D) -> Result<HashMap<String, Expression>, D::Error>
where
    D: Deserializer<'de>,
{
    let raw = HashMap::<String, String>::deserialize(d)?;
    Ok(raw
        .into_iter()
        .map(|(k, v)| (k, Expression::from(v)))
        .collect())
}

#[derive(Debug, Deserialize, Default)]
pub struct AgentProjectConfig {
    pub platform_config: PlatformConfig,
    pub agent_config: AgentConfig,
    pub gateway_config: Option<GatewayConfig>,
    pub memory_config: Option<MemoryConfig>,
    pub llm_config: Option<Vec<LLMConfig>>,
    pub tags: Option<HashMap<String, String>>,
}

pub struct GenerateHclReturn {
    pub terraform: Body,
    pub generated: Body,
}

#[derive(Debug, thiserror::Error)]
pub enum AgentConfigError {
    #[error("Failed to read agent config '{path}': {source}")]
    Read {
        path: PathBuf,
        #[source]
        source: std::io::Error,
    },

    #[error("Failed to parse agent config '{path}': {source}")]
    Parse {
        path: PathBuf,
        #[source]
        source: serde_yaml::Error,
    },

    #[error(transparent)]
    Tags(#[from] TagValidationError),

    #[error("VPC Config missing when in private network mode")]
    MissingVpcConfig,

    #[error("VPC Config given when in public network mode")]
    UnexpectedVpcConfig,
}

impl AgentProjectConfig {
    pub fn new(path: PathBuf, tags_config: &TagsConfig) -> Result<Self, AgentConfigError> {
        let contents = std::fs::read_to_string(&path).map_err(|source| AgentConfigError::Read {
            path: path.clone(),
            source,
        })?;
        let config: Self =
            serde_yaml::from_str(&contents).map_err(|source| AgentConfigError::Parse {
                path: path.clone(),
                source,
            })?;

        config.validate_tags(tags_config)?;
        config.validate_network()?;

        Ok(config)
    }

    fn validate_network(&self) -> Result<(), AgentConfigError> {
        match &self.platform_config {
            PlatformConfig::Aws(aws) => match self.agent_config.network_mode {
                NetworkMode::Private => {
                    let n = aws
                        .network
                        .as_ref()
                        .ok_or(AgentConfigError::MissingVpcConfig)?;
                    if n.subnet_ids.is_empty() || n.security_group_ids.is_empty() {
                        return Err(AgentConfigError::MissingVpcConfig);
                    }
                }
                NetworkMode::Public => {
                    if aws.network.is_some() {
                        return Err(AgentConfigError::UnexpectedVpcConfig);
                    }
                }
            },

            PlatformConfig::Azure(_azure) => todo!("Azure not implmented"),
            PlatformConfig::Local(_local) => todo!("Azure not implmented"),
        }
        Ok(())
    }

    fn validate_tags(&self, tag_config: &TagsConfig) -> Result<(), TagValidationError> {
        // Get hashmap of tags
        let empty_map: HashMap<String, String> = HashMap::new();
        let tags = self.tags.as_ref().unwrap_or(&empty_map);

        // Loop over each tag rule and validate
        for rule in &tag_config.required {
            // Find the key - handles if tag is missing
            let value = tags
                .get(&rule.name)
                .ok_or_else(|| TagValidationError::MissingRequiredTag(rule.name.clone()))?;

            // Validate if its an options match rule
            if let Some(options) = rule.options.as_ref()
                && !options.contains(value)
            {
                return Err(TagValidationError::TagValueMismatch {
                    name: rule.name.clone(),
                    options: options.clone(),
                    found: value.clone(),
                });
            }

            // Validate if its a regex rule
            if let Some(pattern) = rule.regex.as_ref() {
                let re = Regex::new(pattern).map_err(|e| TagValidationError::InvalidRegex {
                    pattern: pattern.to_string(),
                    err: e.to_string(),
                })?;

                if !re.is_match(value) {
                    return Err(TagValidationError::RegexMatchFailed {
                        name: rule.name.clone(),
                        pattern: pattern.clone(),
                        found: value.clone(),
                    });
                }
            }
        }

        // Check no additional tags are present if all_extra_tags is false
        if !tag_config.allow_extra_tags {
            let allowed_keys: HashSet<&String> =
                tag_config.required.iter().map(|v| &v.name).collect();
            let mut additional_keys: Vec<String> = tags
                .keys()
                .filter(|key| !allowed_keys.contains(key))
                .cloned()
                .collect();
            additional_keys.sort();

            if !additional_keys.is_empty() {
                return Err(TagValidationError::DisallowedTag(additional_keys));
            }
        }

        Ok(())
    }

    pub fn generate_hcl(&mut self, tag: &str) -> GenerateHclReturn {
        let terraform_hcl = self.platform_config.create_provider();

        let mut return_body = Body::builder().build();

        // TODO surely I can removw clone somehow?
        let tags = self.tags.clone().unwrap_or_default();

        // Configure memory
        if let Some(memory_config) = &self.memory_config {
            let memory_hcl = self
                .platform_config
                .create_memory_hcl(&mut self.agent_config, memory_config);
            return_body.extend(memory_hcl);
        }
        // Configure LLMs
        if let Some(llm_config) = &self.llm_config {
            let llm_hcl =
                self.platform_config
                    .create_llm_hcl(&mut self.agent_config, llm_config, &tags);
            return_body.extend(llm_hcl);
        }
        // Configure Agent
        return_body.extend(
            self.platform_config
                .create_agent_hcl(&self.agent_config, tag),
        );

        // Configure gateway register
        if let Some(gateway_config) = &self.gateway_config {
            let gateway_hcl = self
                .platform_config
                .create_gateway_hcl(&self.agent_config, gateway_config);
            return_body.extend(gateway_hcl);
        }

        GenerateHclReturn {
            terraform: terraform_hcl,
            generated: return_body,
        }
    }
}

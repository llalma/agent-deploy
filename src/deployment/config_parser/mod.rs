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

mod permissions;
use crate::deployment::config_parser::permissions::PermissionConfig;

mod llm;
pub mod observability;
use crate::deployment::config_parser::llm::LLMConfig;
use crate::deployment::config_parser::observability::ObservabilityConfig;

mod gateway;
use crate::deployment::config_parser::gateway::GatewayConfig;

mod tags;
use crate::config_parser::{AppConfig, TagsConfig};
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
    #[serde(rename = "models", alias = "llm_config")]
    pub llm_config: Option<Vec<LLMConfig>>,
    #[serde(default)]
    pub permissions: Vec<PermissionConfig>,
    pub observability: Option<ObservabilityConfig>,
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

    #[error("Invalid model name '{0}': use letters, numbers and single underscores")]
    InvalidModelName(String),

    #[error("Model name '{0}' is used more than once (names are case-insensitive)")]
    DuplicateModelName(String),

    #[error("env_vars '{0}' clashes with the variable generated for a model")]
    ModelEnvVarClash(String),

    #[error(
        "Invalid permissions entry {0}: actions and resources must not be empty, and only \
         ${{region}} and ${{account_id}} can be used as placeholders, in resources"
    )]
    InvalidPermission(usize),

    #[error("observability is only supported on AWS")]
    UnsupportedObservability,

    #[error("permissions are only supported on AWS")]
    UnsupportedPermissions,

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
        config.validate_models()?;
        config.validate_permissions()?;
        config.validate_observability()?;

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

    fn validate_permissions(&self) -> Result<(), AgentConfigError> {
        if !self.permissions.is_empty() && !matches!(self.platform_config, PlatformConfig::Aws(_)) {
            return Err(AgentConfigError::UnsupportedPermissions);
        }
        match self.permissions.iter().position(|p| !p.is_valid()) {
            Some(index) => Err(AgentConfigError::InvalidPermission(index + 1)),
            None => Ok(()),
        }
    }

    fn validate_observability(&self) -> Result<(), AgentConfigError> {
        match (&self.observability, &self.platform_config) {
            (Some(_), PlatformConfig::Azure(_) | PlatformConfig::Local(_)) => {
                Err(AgentConfigError::UnsupportedObservability)
            }
            _ => Ok(()),
        }
    }

    /// Apply the settings the platform admin controls.
    pub fn apply_platform_settings(&mut self, app_config: &AppConfig) {
        if let Some(template) = app_config.build_config.image_repository.creation_template() {
            self.platform_config
                .set_repository_prefix(template.to_string());
        }
    }

    fn validate_models(&self) -> Result<(), AgentConfigError> {
        // Single underscores only, as AWS rejects consecutive separators in profile names
        let valid_name = Regex::new(r"^[A-Za-z0-9]+(_[A-Za-z0-9]+)*$").expect("valid regex");
        let mut seen = HashSet::new();

        for model in self.llm_config.iter().flatten() {
            if !valid_name.is_match(&model.name) {
                return Err(AgentConfigError::InvalidModelName(model.name.clone()));
            }
            let env_var = model.env_var();
            if self.agent_config.env_vars.contains_key(&env_var) {
                return Err(AgentConfigError::ModelEnvVarClash(env_var));
            }
            if !seen.insert(env_var) {
                return Err(AgentConfigError::DuplicateModelName(model.name.clone()));
            }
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
        let tags = self.tags.clone().unwrap_or_default();
        let terraform_hcl = self.platform_config.create_provider(&tags);

        let mut return_body = Body::builder().build();

        if let Some(observability) = &self.observability {
            self.platform_config
                .set_observability(observability.clone());
        }

        // Configure memory
        if let Some(memory_config) = &self.memory_config {
            let memory_hcl = self
                .platform_config
                .create_memory_hcl(&mut self.agent_config, memory_config);
            return_body.extend(memory_hcl);
        }
        // Configure LLMs
        if let Some(llm_config) = &self.llm_config {
            let llm_hcl = self
                .platform_config
                .create_llm_hcl(&mut self.agent_config, llm_config);
            return_body.extend(llm_hcl);
        }
        let permissions_hcl = self
            .platform_config
            .create_permissions_hcl(&self.agent_config, &self.permissions);
        return_body.extend(permissions_hcl);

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

#[cfg(test)]
mod tests {
    use super::*;

    fn with_models(yaml: &str) -> AgentProjectConfig {
        AgentProjectConfig {
            llm_config: Some(serde_yaml::from_str(yaml).unwrap()),
            ..Default::default()
        }
    }

    #[test]
    fn test_models_key_and_legacy_alias_parse() {
        for key in ["models", "llm_config"] {
            let yaml = format!(
                "platform_config: {{provider: local}}\n\
                 agent_config: {{name: a, runtime_type: Agent, network_mode: Public}}\n\
                 {key}: [{{name: primary, model: m}}]"
            );
            let config: AgentProjectConfig = serde_yaml::from_str(&yaml).unwrap();
            assert_eq!(config.llm_config.unwrap()[0].env_var(), "MODEL_PRIMARY");
        }
    }

    #[test]
    fn test_example_with_models_is_valid() {
        let config: AgentProjectConfig =
            serde_yaml::from_str(include_str!("../../../examples/ex1/agent.yaml")).unwrap();
        config.validate_models().unwrap();
        assert_eq!(config.llm_config.unwrap().len(), 2);
    }

    #[test]
    fn test_model_name_is_required() {
        assert!(serde_yaml::from_str::<LLMConfig>("model: m").is_err());
    }

    #[test]
    fn test_model_names_are_validated() {
        let ok = with_models("[{name: primary, model: m}, {name: fall_back2, model: m}]");
        assert!(ok.validate_models().is_ok());

        for name in ["''", "has-hyphen", "has space", "a__b", "_a", "a_"] {
            let config = with_models(&format!("[{{name: {name}, model: m}}]"));
            assert!(
                matches!(
                    config.validate_models(),
                    Err(AgentConfigError::InvalidModelName(_))
                ),
                "{name} should be rejected"
            );
        }
    }

    #[test]
    fn test_duplicate_model_names_are_rejected() {
        let config = with_models("[{name: primary, model: a}, {name: PRIMARY, model: b}]");
        assert!(matches!(
            config.validate_models(),
            Err(AgentConfigError::DuplicateModelName(_))
        ));
    }

    #[test]
    fn test_model_env_var_clash_is_rejected() {
        let mut config = with_models("[{name: primary, model: m}]");
        config
            .agent_config
            .env_vars
            .insert("MODEL_PRIMARY".to_string(), Expression::from("x"));
        assert!(matches!(
            config.validate_models(),
            Err(AgentConfigError::ModelEnvVarClash(_))
        ));
    }

    #[test]
    fn test_permissions_are_validated() {
        let check = |yaml: &str| {
            AgentProjectConfig {
                platform_config: PlatformConfig::Aws(Default::default()),
                permissions: serde_yaml::from_str(yaml).unwrap(),
                ..Default::default()
            }
            .validate_permissions()
        };

        assert!(check("[{actions: ['s3:GetObject'], resources: ['a:${region}']}]").is_ok());
        for bad in [
            "[{actions: [], resources: [a]}]",
            "[{actions: [a], resources: []}]",
            "[{actions: [a], resources: ['${file(\"x\")}']}]",
            "[{actions: [a], resources: ['%{if true}x%{endif}']}]",
            "[{actions: ['${region}'], resources: [a]}]",
        ] {
            assert!(
                matches!(check(bad), Err(AgentConfigError::InvalidPermission(1))),
                "{bad} should be rejected"
            );
        }
    }

    #[test]
    fn test_permissions_are_aws_only() {
        let config = AgentProjectConfig {
            permissions: serde_yaml::from_str("[{actions: [a], resources: [b]}]").unwrap(),
            ..Default::default()
        };
        assert!(matches!(
            config.validate_permissions(),
            Err(AgentConfigError::UnsupportedPermissions)
        ));
    }

    /// The unit tests cover each piece. This checks they are connected.
    #[test]
    fn test_settings_reach_the_generated_hcl() {
        let app_config = AppConfig::parse(
            r#"
            tags: {allow_extra_tags: true, required: []}
            build_config:
              system: docker
              image_repository: {type: aws, account_id: "123", creation_template: agents}
            deployment_config:
              tool: tofu
              state_location: {type: local}
            "#,
        )
        .unwrap();
        let mut config: AgentProjectConfig = serde_yaml::from_str(
            r#"
            platform_config: {provider: aws, region: us-west-1, account_id: "123"}
            agent_config: {name: a, runtime_type: Agent, network_mode: Public}
            permissions:
              - {actions: ["s3:GetObject"], resources: ["arn:aws:s3:::b/*"]}
            observability: {tracing: true}
            tags: {team: agents}
            "#,
        )
        .unwrap();

        config.apply_platform_settings(&app_config);
        let bodies = config.generate_hcl("v1");
        let terraform = hcl::to_string(&bodies.terraform).unwrap();
        let generated = hcl::to_string(&bodies.generated).unwrap();

        assert!(terraform.contains("default_tags"));
        assert!(terraform.contains(r#""team" = "agents""#));
        assert!(generated.contains("repository/agents/a"));
        assert!(generated.contains("xray:PutTraceSegments"));
        assert!(
            generated.contains(
                r#"resource "aws_iam_role_policy_attachment" "agent_custom_permissions""#
            )
        );
    }

    #[test]
    fn test_observability_parsing() {
        let parse = |yaml: &str| serde_yaml::from_str::<ObservabilityConfig>(yaml);

        // Setting one leaves the others at their defaults
        assert_eq!(
            parse("tracing: true").unwrap(),
            ObservabilityConfig {
                logs: true,
                tracing: true,
                metrics: false
            }
        );
        assert!(parse("trace: true").is_err());
    }

    #[test]
    fn test_observability_is_aws_only() {
        let config = AgentProjectConfig {
            observability: Some(Default::default()),
            ..Default::default()
        };
        assert!(matches!(
            config.validate_observability(),
            Err(AgentConfigError::UnsupportedObservability)
        ));
    }
}

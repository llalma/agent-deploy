use std::collections::HashMap;

use crate::deployment::config_parser::gateway::GatewayConfig;
use crate::deployment::config_parser::{agent::AgentConfig, llm::LLMConfig, memory::MemoryConfig};

use super::Platform;
use hcl::expr::FuncCall;
use hcl::{Body, Expression};
use serde::Deserialize;

#[derive(Debug, Deserialize, Default)]
pub struct LocalPlatform {}

impl Platform for LocalPlatform {
    fn get_os_arch(&self) -> String {
        let os = match std::env::consts::OS {
            "macos" => "darwin",
            other => other,
        };

        let arch = match std::env::consts::ARCH {
            "x86_64" => "amd64",
            "aarch64" => "arm64",
            "x86" => "386",
            other => other,
        };

        format!("{}/{}", os, arch)
    }
    fn get_image_uri(&self, agent_config: &AgentConfig, tag: String) -> String {
        format!("{}:{}", agent_config.name, tag)
    }
    fn create_provider(&self, _tags: &HashMap<String, String>) -> Body {
        hcl::body!({
            terraform {
                required_providers {
                    docker = {
                        source  = "kreuzwerker/docker"
                        version = "~> 3.0"
                    }
                }
            }
            provider "docker" {}
        })
    }

    fn create_agent_hcl(&mut self, agent_config: &AgentConfig, tag: &str) -> Body {
        let image = self.get_image_uri(agent_config, tag.to_string());

        // Fetch keys so it can be sorted for unit testing
        let mut keys: Vec<_> = agent_config.env_vars.keys().collect();
        keys.sort();

        // Convert env vars to "X=1" format
        let env_vars: Vec<Expression> = keys
            .into_iter()
            .map(|k| {
                FuncCall::builder("format")
                    .arg(format!("{k}=%s"))
                    .arg(agent_config.env_vars[k].clone())
                    .build()
                    .into()
            })
            .collect();

        Body::builder()
            .add_block(hcl::block!({
                resource "docker_container" "agent" {
                    name  = (agent_config.name)
                    image = (image)
                    env   = (env_vars)
                    ports {
                        internal = 8080
                        external = 8080
                    }
                }
            }))
            .build()
    }
    fn create_memory_hcl(
        &mut self,
        _agent_config: &mut AgentConfig,
        _memory_config: &MemoryConfig,
    ) -> Body {
        todo!("memory not implemented")
    }

    fn create_llm_hcl(
        &mut self,
        _agent_config: &mut AgentConfig,
        _llm_config: &[LLMConfig],
    ) -> Body {
        todo!("llm not implemented")
    }
    fn create_gateway_hcl(
        &self,
        _agent_config: &AgentConfig,
        _gateway_config: &GatewayConfig,
    ) -> Body {
        Body::builder().build()
    }
}

#[cfg(test)]
mod tests {

    use crate::deployment::config_parser::agent::{NetworkMode, RuntimeType};

    use super::*;

    use pretty_assertions::assert_eq;

    #[test]
    fn test_registry_login_is_none() {
        let platform = LocalPlatform::default();
        assert!(platform.registry_login("docker", "registry").is_none());
    }

    #[test]
    fn test_create_provider() {
        let platform = LocalPlatform::default();
        let expected = hcl::body!({
            terraform {
                required_providers {
                    docker = {
                        source  = "kreuzwerker/docker"
                        version = "~> 3.0"
                    }
                }
            }
            provider "docker" {}
        });

        assert_eq!(expected, platform.create_provider(&HashMap::new()))
    }

    #[test]
    fn test_create_agent() {
        let agent_name = "test_agent";
        let tag = "tag1";
        let env_vars: HashMap<String, Expression> = HashMap::from_iter(vec![
            ("env1".to_string(), Expression::from("val1")),
            ("env2".to_string(), Expression::from("val2")),
        ]);

        let agent_config = AgentConfig {
            name: agent_name.to_string(),
            runtime_type: RuntimeType::Agent,
            network_mode: NetworkMode::Public,
            env_vars,
        };
        let mut platform = LocalPlatform::default();

        let expected: hcl::Body = hcl::from_str(&format!(
            r#"
            resource "docker_container" "agent" {{
                    name  = "{agent_name}"
                    image = "{agent_name}:{tag}"
                    env = [
                        format("env1=%s", "val1"),
                        format("env2=%s", "val2"),
                    ]
                    ports {{
                        internal = 8080
                        external = 8080
                    }}
            }}
            "#
        ))
        .unwrap();

        assert_eq!(platform.create_agent_hcl(&agent_config, tag), expected)
    }
}

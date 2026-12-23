use std::collections::HashMap;

use crate::deployment::{
    config_parser::{
        agent::AgentConfig, gateway::GatewayConfig, llm::LLMConfig, memory::MemoryConfig,
    },
    helper_functions::reference,
};

use super::Platform;
use hcl::{Body, Expression};
use serde::Deserialize;

#[derive(Debug, Deserialize)]
pub struct AzurePlatform {
    region: String,
    resource_group_id: String,
    acr_id: String,
}

impl AzurePlatform {
    /// The registry name is the last segment of the ACR resource id.
    fn acr_name(&self) -> &str {
        self.acr_id.rsplit('/').next().unwrap_or(&self.acr_id)
    }
}

impl Platform for AzurePlatform {
    fn is_experimental(&self) -> bool {
        true
    }

    fn registry_login(&self, tool: &str, _registry: &str) -> Option<super::RegistryLogin> {
        let mut cmd = std::process::Command::new("az");
        cmd.args(["acr", "login", "--name", self.acr_name()]);

        // `az acr login` only configures docker. For other tools fetch a token
        // and pipe it in. The all-zero GUID is the documented username for token auth.
        if tool != "docker" {
            cmd.args([
                "--expose-token",
                "--output",
                "tsv",
                "--query",
                "accessToken",
            ]);
            return Some(super::RegistryLogin::PasswordStdin {
                username: "00000000-0000-0000-0000-000000000000".to_string(),
                password_cmd: cmd,
            });
        }

        Some(super::RegistryLogin::Direct(cmd))
    }

    fn get_os_arch(&self) -> String {
        "linux/amd64".to_string()
    }
    fn get_image_uri(&self, agent_config: &AgentConfig, tag: String) -> String {
        let acr_name = self.acr_name();
        format!("{}.azurecr.io/{}:{}", acr_name, agent_config.name, tag)
    }
    fn create_provider(&self) -> Body {
        hcl::body!({
            terraform {
                required_version = ">= 1.0"
                required_providers {
                    azurerm = {
                        source  = "hashicorp/azurerm"
                        version = "~> 4.0"
                    }
                    azapi = {
                        source  = "Azure/azapi"
                        version = ">= 2.9.0, < 3.0.0"
                    }
                }
            }

            provider "azurerm" {
                features {}
            }

            provider "azapi" {}
        })
    }

    fn create_agent_hcl(&mut self, agent_config: &AgentConfig, tag: &str) -> Body {
        let foundry_account_hcl = hcl::block!({
            resource "azapi_resource" "account" {
              type      = "Microsoft.CognitiveServices/accounts@2025-06-01"
              name      = (agent_config.name)
              parent_id = (&self.resource_group_id)
              location  = (&self.region)
              identity { type = "SystemAssigned" }
              body = {
                kind = "AIServices"
                sku  = { name = "S0" }
                properties = {
                  allowProjectManagement = true
                  customSubDomainName    = (agent_config.name)
                }
              }
            }
        });

        let foundry_account_agent_capability_hcl = hcl::block!({
            resource "azapi_resource" "caphost" {
                type      = "Microsoft.CognitiveServices/accounts/capabilityHosts@2025-10-01-preview"
                name      = "agents"
                parent_id = (reference(&foundry_account_hcl, Some("id")))
                body = {
                    properties = {
                    capabilityHostKind           = "Agents"
                    enablePublicHostingEnvironment = true
                    }
                }
            }
        });

        let foundry_project_hcl = hcl::block!({
          resource "azapi_resource" "foundry_project" {
              type      = "Microsoft.CognitiveServices/accounts/projects@2025-06-01"
              name      = (agent_config.name)
              parent_id = (reference(&foundry_account_hcl, Some("id")))
              location  = (&self.region)
              identity { type = "SystemAssigned" }
              body = { properties = {} }

              depends_on = [reference(&foundry_account_agent_capability_hcl, None)]
            }
        });

        let acr_pull_permissions_hcl = hcl::block!({
            resource "azurerm_role_assignment" "acr_pull" {
              scope                = (&self.acr_id)
              role_definition_name = "AcrPull"
              principal_id = (reference(&foundry_project_hcl, Some("identity.0.principal_id")))
            }
        });

        let agent_hcl = hcl::block!({
            resource "azapi_data_plane_resource" "agent" {
                type      = "Microsoft.Foundry/agents@v1"
                name      = (agent_config.name)
                parent_id = (format!(
                    "{}.services.ai.azure.com/api/projects/{}",
                    agent_config.name, agent_config.name
                ))

              body = {
                name = (agent_config.name)
                definition = {
                  kind                    = "hosted"
                  container_configuration = { image = (self.get_image_uri(agent_config, tag.to_string()))
                  },
                  cpu                     = "0.5"
                  memory                  = "1Gi"
                  protocol_versions       = [{ protocol = "responses", version = "2.0.0" }]
                  environment_variables = (Expression::from_iter(agent_config.env_vars.clone()))
                }
              }
            }
        });

        Body::builder()
            .add_block(foundry_account_hcl)
            .add_block(foundry_account_agent_capability_hcl)
            .add_block(foundry_project_hcl)
            .add_block(acr_pull_permissions_hcl)
            .add_block(agent_hcl)
            .build()
    }
    fn create_memory_hcl(
        &mut self,

        _agent_config: &mut AgentConfig,
        _memory_config: &MemoryConfig,
    ) -> Body {
        todo!();
    }

    fn create_llm_hcl(
        &mut self,
        _agent_config: &mut AgentConfig,
        _llm_config: &[LLMConfig],
        _tags: &HashMap<String, String>,
    ) -> Body {
        todo!();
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

    fn test_platform() -> AzurePlatform {
        AzurePlatform {
            region: "swedencentral".to_string(),
            resource_group_id: "/subscriptions/sub/resourceGroups/rg".to_string(),
            acr_id: "accr_it".to_string(),
        }
    }

    #[test]
    fn test_missing_fields_fail_to_parse() {
        assert!(serde_yaml::from_str::<AzurePlatform>("region: swedencentral\n").is_err());
        assert!(serde_yaml::from_str::<AzurePlatform>("{}").is_err());
    }

    #[test]
    fn test_registry_login_docker_is_direct() {
        use crate::deployment::config_parser::platform::RegistryLogin;

        let platform = test_platform();
        let Some(RegistryLogin::Direct(cmd)) = platform.registry_login("docker", "registry") else {
            panic!("expected a direct login");
        };

        assert_eq!(cmd.get_program(), "az");
        let args: Vec<&str> = cmd.get_args().map(|a| a.to_str().unwrap()).collect();
        assert_eq!(args, vec!["acr", "login", "--name", "accr_it"]);
    }

    #[test]
    fn test_registry_login_podman_pipes_token() {
        use crate::deployment::config_parser::platform::RegistryLogin;

        let platform = test_platform();
        let Some(RegistryLogin::PasswordStdin {
            username,
            password_cmd,
        }) = platform.registry_login("podman", "registry")
        else {
            panic!("expected a password-stdin login");
        };

        assert_eq!(username, "00000000-0000-0000-0000-000000000000");
        assert_eq!(password_cmd.get_program(), "az");
        let args: Vec<&str> = password_cmd
            .get_args()
            .map(|a| a.to_str().unwrap())
            .collect();
        assert!(args.contains(&"--expose-token"));
    }

    #[test]
    fn test_get_os_architecture() {
        let platform = test_platform();
        assert_eq!("linux/amd64", platform.get_os_arch())
    }

    #[test]
    fn test_get_image_uri() {
        let tag = "tag";
        let agent_name = "agent_name";
        let acr_id = "test/agent_name";

        let agent_config = AgentConfig {
            name: agent_name.to_string(),
            ..Default::default()
        };
        let platform = AzurePlatform {
            acr_id: acr_id.to_string(),
            ..test_platform()
        };

        assert_eq!(
            format!(
                "{}.azurecr.io/{}:{}",
                &acr_id.split("/").last().unwrap(),
                &agent_name,
                &tag
            ),
            platform.get_image_uri(&agent_config, tag.into())
        )
    }

    #[test]
    #[ignore = "azure memory not implemented"]
    fn test_memory() {
        todo!()
    }

    #[test]
    fn test_agent_output() {
        let agent_name = "test_agent";
        let region = "swedencentral".to_string();
        let acr_name = "myregistry".to_string();
        let image_uri = format!("{}.azurecr.io/{}:latest", acr_name, agent_name);
        let resource_group_id =
            "/subscriptions/00000000-0000-0000-0000-000000000000/resourceGroups/my-resource-group";
        let acr_id = format!(
            "{resource_group_id}/providers/Microsoft.ContainerRegistry/registries/{acr_name}"
        );

        let env_vars = HashMap::from([
            ("var_2".to_string(), Expression::from("1")),
            ("test_var".to_string(), Expression::from("yyy")),
        ]);

        let agent_config = AgentConfig {
            name: agent_name.to_string(),
            runtime_type: RuntimeType::Agent,
            network_mode: NetworkMode::Public,
            env_vars,
        };
        let mut platform = AzurePlatform {
            region,
            resource_group_id: resource_group_id.to_string(),
            acr_id: acr_id.clone(),
        };

        let actual = platform.create_agent_hcl(&agent_config, "latest");
        let expected: hcl::Body = hcl::from_str(&format!(
            r#"
            resource "azapi_resource" "account" {{
              type = "Microsoft.CognitiveServices/accounts@2025-06-01"
              name = "{agent_name}"
              parent_id = "{resource_group_id}"
              location = "swedencentral"

              identity {{
                type = "SystemAssigned"
              }}

              body = {{
                kind = "AIServices"
                sku = {{
                  name = "S0"
                }}
                properties = {{
                  allowProjectManagement = true
                  customSubDomainName = "{agent_name}"
                }}
              }}
            }}

            resource "azapi_resource" "caphost" {{
              type = "Microsoft.CognitiveServices/accounts/capabilityHosts@2025-10-01-preview"
              name = "agents"
              parent_id = resource.azapi_resource.account.id
              body = {{
                properties = {{
                  capabilityHostKind = "Agents"
                  enablePublicHostingEnvironment = true
                }}
              }}
            }}

            resource "azapi_resource" "foundry_project" {{
              type      = "Microsoft.CognitiveServices/accounts/projects@2025-06-01"
              name      = "{agent_name}"
              parent_id = resource.azapi_resource.account.id
              location  = "swedencentral"
              identity {{ type = "SystemAssigned" }}
              body = {{ properties = {{}} }}
              depends_on = [
                resource.azapi_resource.caphost
              ]
            }}

            resource "azurerm_role_assignment" "acr_pull" {{
              scope                = "{acr_id}"
              role_definition_name = "AcrPull"
              principal_id         = resource.azapi_resource.foundry_project.identity[0].principal_id
            }}

            resource "azapi_data_plane_resource" "agent" {{
              type      = "Microsoft.Foundry/agents@v1"
              name      = "{agent_name}"
              parent_id = "{agent_name}.services.ai.azure.com/api/projects/{agent_name}"

              body = {{
                name = "{agent_name}"
                definition = {{
                  kind                    = "hosted"
                  container_configuration = {{ image = "{image_uri}"}}
                  cpu                     = "0.5"
                  memory                  = "1Gi"
                  protocol_versions       = [{{ protocol = "responses", version = "2.0.0" }}]
                  environment_variables = {{
                    "test_var" = "yyy"
                    "var_2" = "1"
                  }}
                }}
              }}
            }}
            "#
        ))
        .unwrap();
        assert_eq!(actual, expected)
    }
}

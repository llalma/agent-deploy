use std::collections::HashMap;

use crate::deployment::{
    config_parser::{
        agent::{AgentConfig, NetworkMode, RuntimeType},
        gateway::{GatewayAuth, GatewayConfig},
        llm::LLMConfig,
        memory::MemoryConfig,
    },
    helper_functions::reference,
};

use super::Platform;
use hcl::{
    Block, Body, Expression,
    expr::{TemplateExpr, Traversal},
};
use serde::Deserialize;

#[derive(Debug, Deserialize, Clone)]
pub struct AwsNetworkConfig {
    pub subnet_ids: Vec<String>,
    pub security_group_ids: Vec<String>,
}

#[derive(Debug, Deserialize)]
pub struct AwsPlatform {
    pub region: String,
    pub account_id: String,

    #[serde(default)]
    pub network: Option<AwsNetworkConfig>,

    #[serde(skip)]
    pub iam_policy_attachments: Vec<Traversal>,
    #[serde(
        skip_deserializing,
        default = "crate::config_parser::default_creation_template"
    )]
    pub repository_prefix: String,
}

impl Default for AwsPlatform {
    fn default() -> Self {
        Self {
            region: "ap-southeast-2".to_string(),
            account_id: "1111".to_string(),
            network: None,
            iam_policy_attachments: Vec::new(),
            repository_prefix: crate::config_parser::default_creation_template(),
        }
    }
}

impl AwsPlatform {
    /// ECR repository name. With a creation template the name must start with the
    /// template's prefix (`ROOT` matches every repository, so adds nothing).
    fn repository_name(&self, agent_config: &AgentConfig) -> String {
        match self.repository_prefix.as_str() {
            crate::config_parser::ROOT_TEMPLATE => agent_config.name.clone(),
            prefix => format!("{}/{}", prefix.trim_end_matches('/'), agent_config.name),
        }
    }
}

impl Platform for AwsPlatform {
    fn set_repository_prefix(&mut self, prefix: String) {
        self.repository_prefix = prefix;
    }

    fn repository_template_check(&self) -> Option<std::process::Command> {
        let prefix = &self.repository_prefix;
        let mut cmd = std::process::Command::new("aws");
        cmd.args([
            "ecr",
            "describe-repository-creation-templates",
            "--region",
            &self.region,
            "--prefixes",
            prefix,
            "--output",
            "json",
        ]);
        Some(cmd)
    }

    fn repository_permission_check(&self) -> Option<super::PermissionCheck> {
        // ROOT matches every repository, otherwise repos live under the prefix
        let repo_path = match self.repository_prefix.as_str() {
            crate::config_parser::ROOT_TEMPLATE => "*".to_string(),
            prefix => format!("{}/*", prefix.trim_end_matches('/')),
        };
        Some(super::PermissionCheck {
            region: self.region.clone(),
            actions: vec![
                "ecr:CreateRepository".to_string(),
                "ecr:TagResource".to_string(),
            ],
            resource: format!(
                "arn:aws:ecr:{}:{}:repository/{}",
                self.region, self.account_id, repo_path
            ),
        })
    }

    fn registry_login(&self, _tool: &str, _registry: &str) -> Option<super::RegistryLogin> {
        let mut password_cmd = std::process::Command::new("aws");
        password_cmd.args(["ecr", "get-login-password", "--region", &self.region]);

        Some(super::RegistryLogin::PasswordStdin {
            username: "AWS".to_string(),
            password_cmd,
        })
    }

    fn get_os_arch(&self) -> String {
        "linux/arm64".to_string()
    }

    fn get_image_uri(&self, agent_config: &AgentConfig, tag: String) -> String {
        format!(
            "{}.dkr.ecr.{}.amazonaws.com/{}:{}",
            self.account_id,
            self.region,
            self.repository_name(agent_config),
            tag
        )
    }
    fn create_provider(&self) -> Body {
        hcl::body!({
            terraform {
                required_version = ">= 1.0"
                required_providers {
                    aws = {
                        source  = "hashicorp/aws"
                        version = "~> 6.73"
                    }
                }
            }

            provider "aws" {{
                region = (&self.region)
            }}
        })
    }

    fn create_agent_hcl(&mut self, agent_config: &AgentConfig, tag: &str) -> Body {
        // Assume policy
        let assume_policy_hcl = hcl::block!({
            data "aws_iam_policy_document" "assume_document" {
                statement {
                    effect = "Allow"
                    actions = ["sts:AssumeRole"]

                    principals {
                        type = "Service"
                        identifiers = ["bedrock-agentcore.amazonaws.com"]
                    }
                }
            }
        });

        // Permission policy
        let permission_policy_document_hcl = hcl::block!({
            data "aws_iam_policy_document" "permission_document" {
                statement {
                    effect = "Allow"
                    actions = [
                        "ecr:GetAuthorizationToken"
                    ]
                    resources = ["*"]
                }

                statement {
                    effect = "Allow"
                    actions = [
                        "ecr:BatchGetImage",
                        "ecr:GetDownloadUrlForLayer",
                        "ecr:BatchCheckLayerAvailability"
                    ]
                    resources = [
                            (format!("arn:aws:ecr:{}:{}:repository/{}", &self.region, &self.account_id, self.repository_name(agent_config)))
                    ]
                }
            }
        });

        // Create iam_policy for permissions
        let resource_name = format!("{}_AgentCoreECRPermissions", agent_config.name);
        let permission_iam_policy_hcl = hcl::block!({
            resource "aws_iam_policy" "agent_ecr_permissions" {{
              name        = (resource_name)
              description = "Grants read access for ecr"
              policy      = (reference(&permission_policy_document_hcl, Some("json")))
            }}
        });

        // Add the permisison policy attachment to vec
        self.iam_policy_attachments
            .insert(0, reference(&permission_iam_policy_hcl, Some("arn")));

        // Create IAM role with assume_role_policy and attach the iam_policy
        let iam_role_hcl = hcl::block!({
            resource "aws_iam_role" "iam_role" {
                name = (format!("{}-runtime-role", agent_config.name))
                assume_role_policy = (reference(&assume_policy_hcl, Some("json")))
            }
        });

        let policy_attachments_hcl: Vec<Block> = self
            .iam_policy_attachments
            .iter()
            .enumerate()
            .map(|(index, iam_policy_reference)| {
                hcl::block!({
                    resource "aws_iam_role_policy_attachment" (format!("attachment_{}", index)) {
                        role = (reference(&iam_role_hcl, Some("name")))
                        policy_arn = (iam_policy_reference)
                    }
                })
            })
            .collect();

        // Create the agent hcl
        let mut agent_hcl = hcl::block!({
            resource "aws_bedrockagentcore_agent_runtime" "runtime" {
              agent_runtime_name = (agent_config.name)
              role_arn           = (reference(&iam_role_hcl, Some("arn")))

              agent_runtime_artifact {
                container_configuration {
                    container_uri = (&&self.get_image_uri(agent_config, tag.to_string()))
                }
              }

              environment_variables = (Expression::from_iter(agent_config.env_vars.clone()))

              protocol_configuration {
                server_protocol = (
                    match &agent_config.runtime_type {
                        RuntimeType::Agent => "HTTP",
                        RuntimeType::McpServer => "MCP"
                    }
                )
              }
            }
        });

        // insert the network block in agent hcl
        // Construct the network config based on private vs public networking
        let network_config = match agent_config.network_mode {
            NetworkMode::Public => {
                hcl::block!({
                 network_configuration {
                     network_mode = "PUBLIC"
                 }
                })
            }
            NetworkMode::Private => {
                let network = self.network.as_ref().unwrap();
                hcl::block!({
                 network_configuration {
                     network_mode = "VPC"
                     network_mode_config {
                         security_groups = (network.security_group_ids)
                         subnets =  (network.subnet_ids)
                     }
                 }
                })
            }
        };

        // Add networking config to hcl
        agent_hcl
            .body
            .0
            .insert(agent_hcl.body.0.len(), network_config.into());

        Body::builder()
            .add_block(assume_policy_hcl)
            .add_block(iam_role_hcl)
            .add_block(permission_policy_document_hcl)
            .add_block(permission_iam_policy_hcl)
            .add_blocks(policy_attachments_hcl)
            .add_block(agent_hcl)
            .build()
    }

    fn create_memory_hcl(
        &mut self,
        agent_config: &mut AgentConfig,
        memory_config: &MemoryConfig,
    ) -> Body {
        let memory_hcl = hcl::block!({
            resource "aws_bedrockagentcore_memory" "memory" {{
              name                  = (agent_config.name)
              event_expiry_duration = (memory_config.expiry_duration)
            }}
        });

        let strategy_hcl = hcl::block!({
            resource "aws_bedrockagentcore_memory_strategy" "strategy" {{
                name = (&memory_config.strategy)
                type = (&memory_config.strategy.to_string().to_uppercase())
                memory_id = (reference(&memory_hcl, Some("id")))
                namespace_templates = ["/strategies/{memoryStrategyId}/actors/{actorId}/sessions/{sessionId}"]
            }}
        });
        let document_policy_hcl = hcl::block!({
            data "aws_iam_policy_document" "agent_memory" {{
              statement {{
                sid    = "AgentCoreMemoryAccess"
                effect = "Allow"

                actions = [
                  "bedrock-agentcore:CreateEvent",
                  "bedrock-agentcore:GetEvent",
                  "bedrock-agentcore:ListEvents",
                  "bedrock-agentcore:DeleteEvent",
                  "bedrock-agentcore:RetrieveMemoryRecords",
                  "bedrock-agentcore:ListMemoryRecords",
                  "bedrock-agentcore:GetMemoryRecord",
                  "bedrock-agentcore:DeleteMemoryRecord"
                ]

                resources = [
                    (reference(&memory_hcl, Some("arn")))
                ]
              }}
            }}
        });

        let policy_name = format!("{}_BedrockAgentCoreMemoryUsagePolicy", agent_config.name);
        let iam_policy_hcl = hcl::block!({
            resource "aws_iam_policy" "agent_memory" {{
              name        = (policy_name)
              description = "Grants the agent read/write permissions for short-term and long-term AgentCore memory."
              policy      = (reference(&document_policy_hcl, Some("json")))
            }}
        });

        // Add the env varaible required for memory and the ima policy reference
        self.iam_policy_attachments
            .push(reference(&iam_policy_hcl, Some("arn")));
        agent_config.env_vars.insert(
            "BEDROCK_AGENTCORE_MEMORY_ID".to_string(),
            Expression::from(reference(&memory_hcl, Some("id"))),
        );

        // Build the body
        Body::builder()
            .add_block(memory_hcl)
            .add_block(strategy_hcl)
            .add_block(document_policy_hcl)
            .add_block(iam_policy_hcl)
            .build()
    }

    fn create_llm_hcl(
        &mut self,
        agent_config: &mut AgentConfig,
        llm_config: &[LLMConfig],
        tags: &HashMap<String, String>,
    ) -> Body {
        let llm_blocks = llm_config.iter().enumerate().map(|(i, llm_conf)| {
            let name = match &llm_conf.name {
                Some(n) => n,
                None => &format!("{}-llm_{}", agent_config.name, i),
            };
            let model_arn = format!(
                "arn:aws:bedrock:{}:{}:inference-profile/{}",
                self.region, self.account_id, llm_conf.model
            );

            hcl::block!({
                resource "aws_bedrock_inference_profile" (format!("llm_{}", i)) {{
                  name        = (name)

                  model_source {{
                    copy_from = (&model_arn)
                  }}

                  tags = (&tags)
                }}
            })
        });

        // Fetch the ARN for each application inference profile for use in document policy
        let llm_references: Vec<Traversal> = llm_blocks
            .clone()
            .map(|l| reference(&l, Some("arn")))
            .collect();

        let document_policy_hcl = hcl::block!({
            data "aws_iam_policy_document" "llm_invoke" {{
                statement {{
                    actions = [
                      "bedrock:InvokeModel",
                      "bedrock:InvokeModelWithResponseStream"
                    ]
                    resources = (llm_references)
                }}
            }}
        });

        let policy_name = format!("{}_BedrockAgentCoreLLMUsagePolicy", agent_config.name);
        let iam_policy_hcl = hcl::block!({
            resource "aws_iam_policy" "llm_policy" {{
              name        = (policy_name)
              description = "Allows agent to call defined LLMs"
              policy      = (reference(&document_policy_hcl, Some("json")))
            }}
        });

        // Add the iam policy reference
        self.iam_policy_attachments
            .push(reference(&iam_policy_hcl, Some("arn")));

        Body::builder()
            .add_blocks(llm_blocks)
            .add_block(document_policy_hcl)
            .add_block(iam_policy_hcl)
            .build()
    }

    fn create_gateway_hcl(
        &self,
        agent_config: &AgentConfig,
        gateway_config: &GatewayConfig,
    ) -> Body {
        let credential_provider = match &gateway_config.auth {
            GatewayAuth::OAuth {
                provider,
                grant_type,
                scopes,
            } => hcl::block!({
                credential_provider_configuration {
                    oauth {
                        provider_arn       = (provider)
                        scopes             = (scopes)
                        grant_type         = (grant_type.to_uppercase())
                    }
                }
            }),
            GatewayAuth::JWT {} => hcl::block!({
                credential_provider_configuration {
                    jwt_passthrough {}
                }
            }),
            GatewayAuth::IAMRole { service } => {
                // If service is provided confgiure with service in iam_role gateway
                if let Some(s) = service {
                    hcl::block!({
                        credential_provider_configuration {
                            gateway_iam_role {
                                service = s
                            }
                        }
                    })
                } else {
                    hcl::block!({
                        credential_provider_configuration {
                            gateway_iam_role {}
                        }
                    })
                }
            }
        };

        let endpoint = TemplateExpr::from(format!(
            "https://bedrock-agentcore.{}.amazonaws.com/runtimes/${{urlencode(resource.aws_bedrockagentcore_agent_runtime.runtime.agent_runtime_arn)}}/invocations?qualifier=DEFAULT",
            self.region
        ));

        let gateway_target_name = format!("{}-target", agent_config.name.replace("_", "-"));
        let mut gateway_target = hcl::block!({
            resource "aws_bedrockagentcore_gateway_target" "gateway_registration" {
                name               = (gateway_target_name)
                gateway_identifier = (&gateway_config.id)

                target_configuration {
                    mcp {
                        mcp_server {
                            endpoint = (endpoint)
                        }
                    }
                }
            }
        });
        gateway_target.body.0.insert(2, credential_provider.into());

        Body::builder().add_block(gateway_target).build()
    }
}

#[cfg(test)]
mod tests {
    // use std::collections::HashMap;

    use hcl::{Variable, expr::Traversal};
    use rstest::rstest;

    // use crate::deployment::providers::aws::MemoryStrategy::Semantic;
    use pretty_assertions::assert_eq;

    use crate::deployment::config_parser::{
        agent::{NetworkMode, RuntimeType},
        llm::LLMConfig,
        memory::MemoryStrategy::Semantic,
    };

    use super::*;

    #[test]
    fn test_create_provider_pins_aws_provider() {
        let platform = AwsPlatform {
            region: "us-west-1".to_string(),
            ..Default::default()
        };

        let expected: hcl::Body = hcl::from_str(
            r#"
            terraform {
              required_version = ">= 1.0"
              required_providers {
                aws = {
                  source  = "hashicorp/aws"
                  version = "~> 6.73"
                }
              }
            }

            provider "aws" {
              region = "us-west-1"
            }
            "#,
        )
        .unwrap();

        assert_eq!(platform.create_provider(), expected);
    }

    #[test]
    fn test_image_uri_uses_template_prefix() {
        let agent_config = AgentConfig {
            name: "agent_name".to_string(),
            ..Default::default()
        };
        let mut platform = AwsPlatform {
            account_id: "123".to_string(),
            region: "us-west-1".to_string(),
            ..Default::default()
        };

        platform.set_repository_prefix("agents/".to_string());
        assert_eq!(
            platform.get_image_uri(&agent_config, "v1".to_string()),
            "123.dkr.ecr.us-west-1.amazonaws.com/agents/agent_name:v1"
        );

        // ROOT matches every repository so the name is unchanged
        platform.set_repository_prefix(crate::config_parser::ROOT_TEMPLATE.to_string());
        assert_eq!(
            platform.get_image_uri(&agent_config, "v1".to_string()),
            "123.dkr.ecr.us-west-1.amazonaws.com/agent_name:v1"
        );
    }

    #[test]
    fn test_pull_policy_uses_prefixed_repository() {
        let agent_config = AgentConfig {
            name: "agent_name".to_string(),
            ..Default::default()
        };
        let mut platform = AwsPlatform {
            account_id: "123".to_string(),
            region: "us-west-1".to_string(),
            repository_prefix: "agents".to_string(),
            ..Default::default()
        };

        let body = hcl::to_string(&platform.create_agent_hcl(&agent_config, "v1")).unwrap();
        assert!(body.contains("arn:aws:ecr:us-west-1:123:repository/agents/agent_name"));
    }

    #[test]
    fn test_repository_permission_check_resource() {
        let mut platform = AwsPlatform {
            region: "us-west-1".to_string(),
            account_id: "123".to_string(),
            ..Default::default()
        };
        let check = platform.repository_permission_check().unwrap();
        assert_eq!(check.resource, "arn:aws:ecr:us-west-1:123:repository/*");
        assert_eq!(
            check.actions,
            vec!["ecr:CreateRepository", "ecr:TagResource"]
        );

        platform.set_repository_prefix("agents/".to_string());
        assert_eq!(
            platform.repository_permission_check().unwrap().resource,
            "arn:aws:ecr:us-west-1:123:repository/agents/*"
        );
    }

    #[test]
    fn test_repository_template_check_command() {
        let mut platform = AwsPlatform {
            region: "us-west-1".to_string(),
            ..Default::default()
        };
        // Defaults to the ROOT template, so the check is always present
        let cmd = platform.repository_template_check().unwrap();
        let args: Vec<&str> = cmd.get_args().map(|a| a.to_str().unwrap()).collect();
        assert_eq!(args[5], "ROOT");

        platform.set_repository_prefix("agents".to_string());
        let cmd = platform.repository_template_check().unwrap();
        assert_eq!(cmd.get_program(), "aws");
        let args: Vec<&str> = cmd.get_args().map(|a| a.to_str().unwrap()).collect();
        assert_eq!(
            args,
            vec![
                "ecr",
                "describe-repository-creation-templates",
                "--region",
                "us-west-1",
                "--prefixes",
                "agents",
                "--output",
                "json"
            ]
        );
    }

    #[test]
    fn test_registry_login_uses_platform_region() {
        use crate::deployment::config_parser::platform::RegistryLogin;

        let platform = AwsPlatform {
            region: "us-west-1".to_string(),
            ..Default::default()
        };
        let Some(RegistryLogin::PasswordStdin {
            username,
            password_cmd,
        }) = platform.registry_login("docker", "registry")
        else {
            panic!("expected a password-stdin login");
        };

        assert_eq!(username, "AWS");
        assert_eq!(password_cmd.get_program(), "aws");
        let args: Vec<&str> = password_cmd
            .get_args()
            .map(|a| a.to_str().unwrap())
            .collect();
        assert_eq!(
            args,
            vec!["ecr", "get-login-password", "--region", "us-west-1"]
        );
    }

    #[test]
    fn test_get_os_architecture() {
        let platform = AwsPlatform::default();
        assert_eq!("linux/arm64", platform.get_os_arch())
    }

    #[test]
    fn test_get_image_uri() {
        let agent_name = "agent_name".to_string();
        let tag = "v1".to_string();
        let account_id = "account_id";
        let region = "us-west-1";

        let agent_config = AgentConfig {
            name: agent_name.clone(),
            ..Default::default()
        };

        let platform = AwsPlatform {
            account_id: account_id.to_string(),

            region: region.to_string(),
            ..Default::default()
        };
        assert_eq!(
            format!(
                "{}.dkr.ecr.{}.amazonaws.com/{}:{}",
                account_id, region, agent_name, tag
            ),
            platform.get_image_uri(&agent_config, tag)
        )
    }

    #[test]
    fn test_memory() {
        let agent_name = "agent_name".to_string();
        let memory_duration = 7;
        let account_id = "account_id";
        let region = "us-west-1";

        let memory_config = MemoryConfig {
            expiry_duration: memory_duration,
            strategy: Semantic,
        };
        let mut agent_config = AgentConfig {
            name: agent_name.clone(),
            ..Default::default()
        };

        let mut platform = AwsPlatform {
            account_id: account_id.to_string(),
            region: region.to_string(),
            ..Default::default()
        };

        let actual = platform.create_memory_hcl(&mut agent_config, &memory_config);

        let expected: hcl::Body = hcl::from_str(&format!(
            r#"
                resource "aws_bedrockagentcore_memory" "memory" {{
                  name                  = "{agent_name}"
                  event_expiry_duration = {memory_duration}
                }}

                resource "aws_bedrockagentcore_memory_strategy" "strategy" {{
                    name = "semantic"
                    type = "SEMANTIC"
                    memory_id = resource.aws_bedrockagentcore_memory.memory.id
                    namespace_templates = ["/strategies/{{memoryStrategyId}}/actors/{{actorId}}/sessions/{{sessionId}}"]
                }}

                data "aws_iam_policy_document" "agent_memory" {{
                  statement {{
                    sid = "AgentCoreMemoryAccess"
                    effect = "Allow"
                    actions = [
                      "bedrock-agentcore:CreateEvent",
                      "bedrock-agentcore:GetEvent",
                      "bedrock-agentcore:ListEvents",
                      "bedrock-agentcore:DeleteEvent",
                      "bedrock-agentcore:RetrieveMemoryRecords",
                      "bedrock-agentcore:ListMemoryRecords",
                      "bedrock-agentcore:GetMemoryRecord",
                      "bedrock-agentcore:DeleteMemoryRecord"
                    ]
                    resources = [
                      resource.aws_bedrockagentcore_memory.memory.arn
                    ]
                  }}
                }}

                resource "aws_iam_policy" "agent_memory" {{
                  name = "{agent_name}_BedrockAgentCoreMemoryUsagePolicy"
                  description = "Grants the agent read/write permissions for short-term and long-term AgentCore memory."
                  policy = data.aws_iam_policy_document.agent_memory.json
                }}
            "#
        ))
        .unwrap();

        assert_eq!(actual, expected);
        assert_eq!(
            platform.iam_policy_attachments,
            vec![
                Traversal::builder(Variable::new("resource").unwrap())
                    .attr("aws_iam_policy")
                    .attr("agent_memory")
                    .attr("arn")
                    .build()
            ]
        )
    }

    #[rstest]
    #[case::agent_public(RuntimeType::Agent, NetworkMode::Public)]
    #[case::agent_private(RuntimeType::Agent, NetworkMode::Private)]
    #[case::mcp_public(RuntimeType::McpServer, NetworkMode::Public)]
    #[case::mcp_private(RuntimeType::McpServer, NetworkMode::Private)]
    fn test_agent_output(#[case] runtime_type: RuntimeType, #[case] network_mode: NetworkMode) {
        let agent_name = "test_name".to_string();
        let account_id = "123456789012";
        let region = "us-west-1";
        let image_uri = format!(
            "{}.dkr.ecr.{}.amazonaws.com/{}:latest",
            account_id, region, agent_name
        );
        let server_protocol = match runtime_type {
            RuntimeType::Agent => "HTTP",
            RuntimeType::McpServer => "MCP",
        };

        let policy_reference_1 = Traversal::builder(Variable::new("resource").ok().unwrap())
            .attr("aws_iam_policy")
            .attr("ref_1")
            .attr("arn")
            .build();
        let policy_reference_2 = Traversal::builder(Variable::new("resource").ok().unwrap())
            .attr("aws_iam_policy")
            .attr("ref_2")
            .attr("arn")
            .build();

        let env_vars = HashMap::from([(
            "key".to_string(),
            Expression::from(
                Traversal::builder(Variable::new("aws_instance").unwrap())
                    .attr("id")
                    .build(),
            ),
        )]);

        let (network_block, network) = match &network_mode {
            NetworkMode::Public => (
                r#"network_configuration {
                network_mode = "PUBLIC"
              }"#
                .to_string(),
                None,
            ),
            NetworkMode::Private => (
                r#"network_configuration {
                network_mode = "VPC"
                network_mode_config {
                  security_groups = ["sg-1"]
                  subnets = ["subnet-1", "subnet-2"]
                }
              }"#
                .to_string(),
                Some(AwsNetworkConfig {
                    subnet_ids: vec!["subnet-1".to_string(), "subnet-2".to_string()],
                    security_group_ids: vec!["sg-1".to_string()],
                }),
            ),
        };

        let agent_config = AgentConfig {
            name: agent_name.clone(),
            runtime_type,
            network_mode,
            env_vars,
        };

        let mut platform = AwsPlatform {
            account_id: account_id.to_string(),
            region: region.to_string(),
            network,
            iam_policy_attachments: vec![policy_reference_1, policy_reference_2],
            ..Default::default()
        };

        let actual = platform.create_agent_hcl(&agent_config, "latest");

        let expected: hcl::Body = hcl::from_str(&format!(
            r#"
            data "aws_iam_policy_document" "assume_document" {{
                statement {{
                    effect = "Allow"
                    actions = ["sts:AssumeRole"]
                    principals {{
                        type = "Service"
                        identifiers = ["bedrock-agentcore.amazonaws.com"]
                    }}
                }}
            }}

            resource "aws_iam_role" "iam_role" {{
              name = "{agent_name}-runtime-role"
              assume_role_policy = data.aws_iam_policy_document.assume_document.json
            }}

            data "aws_iam_policy_document" "permission_document" {{
              statement {{
                effect = "Allow"
                actions = [
                  "ecr:GetAuthorizationToken"
                ]
                resources = [
                  "*"
                ]
              }}

              statement {{
                effect = "Allow"
                actions = [
                  "ecr:BatchGetImage",
                  "ecr:GetDownloadUrlForLayer",
                  "ecr:BatchCheckLayerAvailability"
                ]
                resources = [
                  "arn:aws:ecr:{region}:{account_id}:repository/test_name"
                ]
              }}
            }}

            resource "aws_iam_policy" "agent_ecr_permissions" {{
              name = "{agent_name}_AgentCoreECRPermissions"
              description = "Grants read access for ecr"
              policy = data.aws_iam_policy_document.permission_document.json
            }}

            resource "aws_iam_role_policy_attachment" "attachment_0" {{
              role = resource.aws_iam_role.iam_role.name
              policy_arn = resource.aws_iam_policy.agent_ecr_permissions.arn
            }}


            resource "aws_iam_role_policy_attachment" "attachment_1" {{
              role = resource.aws_iam_role.iam_role.name
              policy_arn = resource.aws_iam_policy.ref_1.arn
            }}

            resource "aws_iam_role_policy_attachment" "attachment_2" {{
              role = resource.aws_iam_role.iam_role.name
              policy_arn = resource.aws_iam_policy.ref_2.arn
            }}


            resource "aws_bedrockagentcore_agent_runtime" "runtime" {{
              agent_runtime_name = "{agent_name}"
              role_arn           = resource.aws_iam_role.iam_role.arn

              agent_runtime_artifact {{
                container_configuration {{
                  container_uri = "{image_uri}"
                }}
              }}

              environment_variables = {{
                "key" = aws_instance.id
              }}

              protocol_configuration {{
                server_protocol = "{server_protocol}"
              }}
              
              {network_block}

            }}
            "#,
        ))
        .unwrap();

        assert_eq!(actual, expected)
    }

    fn oauth_auth() -> GatewayAuth {
        GatewayAuth::OAuth {
            provider: "provider".to_string(),
            grant_type: "AUTHORIZATION_CODE".to_string(),
            scopes: vec!["read".to_string(), "write".to_string()],
        }
    }

    fn jwt_auth() -> GatewayAuth {
        GatewayAuth::JWT {}
    }

    fn iam_auth() -> GatewayAuth {
        GatewayAuth::IAMRole { service: None }
    }

    #[rstest]
    #[case::oauth(oauth_auth())]
    #[case::jwt(jwt_auth())]
    #[case::iam(iam_auth())]
    fn test_gateway(#[case] auth_type: GatewayAuth) {
        let agent_name = "agent_name".to_string();
        let gateway_id = "gateway_id".to_string();
        let region = "ap-southeast-2";

        let agent_config = AgentConfig {
            name: agent_name.clone(),
            ..Default::default()
        };
        let gateway_config = GatewayConfig {
            id: gateway_id.clone(),
            auth: auth_type,
        };

        let platform = AwsPlatform {
            region: region.to_string(),
            ..Default::default()
        };

        let actual = platform.create_gateway_hcl(&agent_config, &gateway_config);

        let credential_provider = match &gateway_config.auth {
            GatewayAuth::OAuth {
                provider,
                grant_type,
                scopes,
            } => {
                let scopes = scopes
                    .iter()
                    .map(|scope| format!("\"{scope}\""))
                    .collect::<Vec<_>>()
                    .join(", ");
                format!(
                    r#"
                    credential_provider_configuration {{
                        oauth {{
                            provider_arn       = "{provider}"
                            scopes             = [{scopes}]
                            grant_type         = "{}"
                        }}
                    }}
                    "#,
                    grant_type.to_uppercase()
                )
            }
            GatewayAuth::JWT {} => r#"
                credential_provider_configuration {
                    jwt_passthrough {}
                }
                "#
            .to_string(),
            GatewayAuth::IAMRole { service: _ } => r#"
                credential_provider_configuration {
                    gateway_iam_role {}
                }
                "#
            .to_string(),
        };

        let target_name = format!("{}-target", agent_name.replace("_", "-"));
        let expected: hcl::Body = hcl::from_str(&format!(
            r#"
            resource "aws_bedrockagentcore_gateway_target" "gateway_registration" {{
                name               = "{target_name}"
                gateway_identifier = "{gateway_id}"

                {credential_provider}

                target_configuration {{
                    mcp {{
                        mcp_server {{
                            endpoint = "https://bedrock-agentcore.{region}.amazonaws.com/runtimes/${{urlencode(resource.aws_bedrockagentcore_agent_runtime.runtime.agent_runtime_arn)}}/invocations?qualifier=DEFAULT"
                        }}
                    }}
                }}
            }}
            "#
        ))
        .unwrap();

        assert_eq!(actual, expected);
    }

    #[test]
    fn test_llm() {
        let agent_name = "agent_name".to_string();
        let account_id = "123456789012";
        let region = "ap-southeast-2";
        let tags = HashMap::from_iter(vec![
            ("tag1".to_string(), "val1".to_string()),
            ("tag2".to_string(), "val2".to_string()),
        ]);

        let model_1 = "apac.amazon.nova-micro-v1:0".to_string();
        let model_2 = "apac.amazon.nova-lite-v1:0".to_string();
        let llm1 = format!(
            "arn:aws:bedrock:{}:{}:inference-profile/{}",
            region, account_id, model_1
        );
        let llm2 = format!(
            "arn:aws:bedrock:{}:{}:inference-profile/{}",
            region, account_id, model_2
        );

        let mut agent_config = AgentConfig {
            name: agent_name.clone(),
            ..Default::default()
        };

        let mut platform = AwsPlatform {
            account_id: account_id.to_string(),
            region: region.to_string(),
            ..Default::default()
        };

        let actual = platform.create_llm_hcl(
            &mut agent_config,
            &[
                LLMConfig {
                    model: model_1.clone(),
                    name: None,
                },
                LLMConfig {
                    model: model_2.clone(),
                    name: Some("test_name".to_string()),
                },
            ],
            &tags,
        );

        let tags_str = serde_json::to_string(&tags).unwrap();
        let expected: hcl::Body = hcl::from_str(&format!(
            r#"
            resource "aws_bedrock_inference_profile" "llm_0" {{
              name        = "{agent_name}-llm_0"

              model_source {{
                copy_from = "{llm1}"
              }}

              tags = {tags_str}
            }}
            
            resource "aws_bedrock_inference_profile" "llm_1" {{
              name        = "test_name"

              model_source {{
                copy_from = "{llm2}"
              }}
              
              tags = {tags_str}
            }}

            data "aws_iam_policy_document" "llm_invoke" {{
              statement {{
                actions = [
                  "bedrock:InvokeModel",
                  "bedrock:InvokeModelWithResponseStream"
                ]
                resources = [
                  resource.aws_bedrock_inference_profile.llm_0.arn,
                  resource.aws_bedrock_inference_profile.llm_1.arn,
                ]
              }}
            }}
                
            resource "aws_iam_policy" "llm_policy" {{
              name = "{agent_name}_BedrockAgentCoreLLMUsagePolicy"
              description = "Allows agent to call defined LLMs"
              policy = data.aws_iam_policy_document.llm_invoke.json
            }}
            "#
        ))
        .unwrap();

        assert_eq!(actual, expected);
        assert_eq!(
            platform.iam_policy_attachments,
            vec![
                Traversal::builder(Variable::new("resource").unwrap())
                    .attr("aws_iam_policy")
                    .attr("llm_policy")
                    .attr("arn")
                    .build()
            ]
        )
    }
}

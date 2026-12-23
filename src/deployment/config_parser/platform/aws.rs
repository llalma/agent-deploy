use std::collections::{BTreeMap, HashMap};

use crate::deployment::{
    config_parser::{
        agent::{AgentConfig, NetworkMode, RuntimeType},
        gateway::{GatewayAuth, GatewayConfig},
        llm::LLMConfig,
        memory::MemoryConfig,
        observability::ObservabilityConfig,
        permissions::PermissionConfig,
    },
    helper_functions::reference,
};

use super::Platform;
use hcl::{
    Block, Body, Expression,
    expr::{FuncCall, TemplateExpr, Traversal, TraversalOperator},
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

    /// Comes from the top level `observability`, not `platform_config`
    #[serde(skip)]
    pub observability: ObservabilityConfig,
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
            observability: ObservabilityConfig::default(),
            iam_policy_attachments: Vec::new(),
            repository_prefix: crate::config_parser::default_creation_template(),
        }
    }
}

/// The resource label of the policy being attached, e.g. `agent_memory`.
fn policy_label(policy: &Traversal) -> String {
    match policy.operators.get(1) {
        Some(TraversalOperator::GetAttr(label)) => label.to_string(),
        _ => unreachable!("policy references are built from resource blocks"),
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

    /// The minimum a runtime needs: pull its image, plus the observability the agent
    /// asks for. Anything else is declared by the agent under `permissions`.
    fn runtime_policy_document(&self, agent_config: &AgentConfig) -> Block {
        let repository = format!(
            "arn:aws:ecr:{}:{}:repository/{}",
            self.region,
            self.account_id,
            self.repository_name(agent_config)
        );

        let mut statements = vec![
            hcl::block!({
                statement {
                    effect = "Allow"
                    actions = ["ecr:GetAuthorizationToken"]
                    resources = ["*"]
                }
            }),
            hcl::block!({
                statement {
                    effect = "Allow"
                    actions = ["ecr:BatchGetImage", "ecr:GetDownloadUrlForLayer"]
                    resources = [(repository)]
                }
            }),
        ];

        if self.observability.logs {
            let logs = format!(
                "arn:aws:logs:{}:{}:log-group:/aws/bedrock-agentcore/runtimes/*",
                self.region, self.account_id
            );
            let log_streams = format!("{logs}:log-stream:*");
            statements.push(hcl::block!({
                statement {
                    effect = "Allow"
                    actions = ["logs:CreateLogGroup", "logs:DescribeLogStreams"]
                    resources = [(logs)]
                }
            }));
            statements.push(hcl::block!({
                statement {
                    effect = "Allow"
                    actions = ["logs:CreateLogStream", "logs:PutLogEvents"]
                    resources = [(log_streams)]
                }
            }));
        }

        if self.observability.tracing {
            statements.push(hcl::block!({
                statement {
                    effect = "Allow"
                    actions = [
                        "xray:PutTraceSegments",
                        "xray:PutTelemetryRecords",
                        "xray:GetSamplingRules",
                        "xray:GetSamplingTargets"
                    ]
                    resources = ["*"]
                }
            }));
        }

        if self.observability.metrics {
            statements.push(hcl::block!({
                statement {
                    effect = "Allow"
                    actions = ["cloudwatch:PutMetricData"]
                    resources = ["*"]

                    condition {
                        test = "StringEquals"
                        variable = "cloudwatch:namespace"
                        values = ["bedrock-agentcore"]
                    }
                }
            }));
        }

        Block::builder("data")
            .add_label("aws_iam_policy_document")
            .add_label("runtime_document")
            .add_blocks(statements)
            .build()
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
    fn repository_tag_command(
        &self,
        agent_config: &AgentConfig,
        tags: &HashMap<String, String>,
    ) -> Option<std::process::Command> {
        if tags.is_empty() {
            return None;
        }
        let tag_list: Vec<_> = BTreeMap::from_iter(tags)
            .into_iter()
            .map(|(key, value)| serde_json::json!({ "Key": key, "Value": value }))
            .collect();

        let mut cmd = std::process::Command::new("aws");
        cmd.args([
            "ecr",
            "tag-resource",
            "--region",
            &self.region,
            "--resource-arn",
            &format!(
                "arn:aws:ecr:{}:{}:repository/{}",
                self.region,
                self.account_id,
                self.repository_name(agent_config)
            ),
            "--tags",
            &serde_json::Value::from(tag_list).to_string(),
        ]);
        Some(cmd)
    }

    fn create_provider(&self, tags: &HashMap<String, String>) -> Body {
        let mut provider = Block::builder("provider")
            .add_label("aws")
            .add_attribute(("region", self.region.as_str()));

        if !tags.is_empty() {
            // Sorted so the generated file is stable between runs
            let tags = Expression::from_iter(BTreeMap::from_iter(tags.clone()));
            provider = provider.add_block(
                Block::builder("default_tags")
                    .add_attribute(("tags", tags))
                    .build(),
            );
        }

        let terraform = hcl::block!({
            terraform {
                required_version = ">= 1.0"
                required_providers {
                    aws = {
                        source  = "hashicorp/aws"
                        version = "~> 6.73"
                    }
                }
            }
        });

        Body::builder()
            .add_block(terraform)
            .add_block(provider.build())
            .build()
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

        // Baseline permissions every runtime gets
        let runtime_document_hcl = self.runtime_policy_document(agent_config);
        let runtime_policy_name = format!("{}_AgentCoreRuntimePermissions", agent_config.name);
        let runtime_iam_policy_hcl = hcl::block!({
            resource "aws_iam_policy" "agent_runtime_permissions" {{
              name        = (runtime_policy_name)
              description = "Image pull and observability for the agent runtime"
              policy      = (reference(&runtime_document_hcl, Some("json")))
            }}
        });
        self.iam_policy_attachments
            .insert(0, reference(&runtime_iam_policy_hcl, Some("arn")));

        // Create IAM role with assume_role_policy and attach the iam_policy
        let iam_role_hcl = hcl::block!({
            resource "aws_iam_role" "iam_role" {
                name = (format!("{}-runtime-role", agent_config.name))
                assume_role_policy = (reference(&assume_policy_hcl, Some("json")))
            }
        });

        // Named after the policy, so adding or removing one leaves the others alone
        let policy_attachments_hcl: Vec<Block> = self
            .iam_policy_attachments
            .iter()
            .map(|iam_policy_reference| {
                hcl::block!({
                    resource "aws_iam_role_policy_attachment" (policy_label(iam_policy_reference)) {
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
            .add_block(runtime_document_hcl)
            .add_block(runtime_iam_policy_hcl)
            .add_blocks(policy_attachments_hcl)
            .add_block(agent_hcl)
            .build()
    }
    fn set_observability(&mut self, observability: ObservabilityConfig) {
        self.observability = observability;
    }

    fn create_permissions_hcl(
        &mut self,
        agent_config: &AgentConfig,
        permissions: &[PermissionConfig],
    ) -> Body {
        if permissions.is_empty() {
            return Body::builder().build();
        }

        let statements = permissions.iter().map(|permission| {
            let resources: Vec<String> = permission
                .resources
                .iter()
                .map(|r| permission.expand(r, &self.region, &self.account_id))
                .collect();

            Block::builder("statement")
                .add_attribute(("effect", "Allow"))
                .add_attribute(("actions", Expression::from_iter(permission.actions.clone())))
                .add_attribute(("resources", Expression::from_iter(resources)))
                .build()
        });
        let document_hcl = Block::builder("data")
            .add_label("aws_iam_policy_document")
            .add_label("custom_permissions")
            .add_blocks(statements)
            .build();

        let policy_name = format!("{}_AgentCoreCustomPermissions", agent_config.name);
        let iam_policy_hcl = hcl::block!({
            resource "aws_iam_policy" "agent_custom_permissions" {{
              name        = (policy_name)
              description = "Permissions declared in the agent's agent.yaml"
              policy      = (reference(&document_hcl, Some("json")))
            }}
        });
        self.iam_policy_attachments
            .push(reference(&iam_policy_hcl, Some("arn")));

        Body::builder()
            .add_block(document_hcl)
            .add_block(iam_policy_hcl)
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

    fn create_llm_hcl(&mut self, agent_config: &mut AgentConfig, llm_config: &[LLMConfig]) -> Body {
        let mut source_blocks = Vec::new();
        let mut llm_blocks = Vec::new();
        let mut profile_arns: Vec<Expression> = Vec::new();
        let mut foundation_model_arns: Vec<Expression> = Vec::new();

        for llm_conf in llm_config {
            // The system inference profile, which lists the models it routes to
            let source_hcl = hcl::block!({
                data "aws_bedrock_inference_profile" (format!("source_{}", llm_conf.name)) {
                    inference_profile_id = (&llm_conf.model)
                }
            });
            let source_arn = reference(&source_hcl, Some("inference_profile_arn"));
            let profile_name = format!("{}-{}", agent_config.name, llm_conf.name);

            let llm_hcl = hcl::block!({
                resource "aws_bedrock_inference_profile" (format!("llm_{}", llm_conf.name)) {{
                  name        = (profile_name)

                  model_source {{
                    copy_from = (source_arn.clone())
                  }}
                }}
            });
            let llm_arn = reference(&llm_hcl, Some("arn"));

            agent_config
                .env_vars
                .insert(llm_conf.env_var(), Expression::from(llm_arn.clone()));

            // Invoking an application profile is also authorised against the system
            // profile and every foundation model it can route to
            profile_arns.push(llm_arn.into());
            profile_arns.push(source_arn.into());
            let mut models = reference(&source_hcl, Some("models"));
            models.operators.push(TraversalOperator::FullSplat);
            models
                .operators
                .push(TraversalOperator::GetAttr("model_arn".into()));
            foundation_model_arns.push(models.into());

            source_blocks.push(source_hcl);
            llm_blocks.push(llm_hcl);
        }

        let resources = foundation_model_arns
            .into_iter()
            .fold(
                FuncCall::builder("concat").arg(Expression::from(profile_arns)),
                |call, arns| call.arg(arns),
            )
            .build();

        let document_policy_hcl = hcl::block!({
            data "aws_iam_policy_document" "llm_invoke" {{
                statement {{
                    actions = [
                      "bedrock:InvokeModel",
                      "bedrock:InvokeModelWithResponseStream"
                    ]
                    resources = (Expression::from(resources))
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
            .add_blocks(source_blocks)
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

        assert_eq!(platform.create_provider(&HashMap::new()), expected);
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
            observability: ObservabilityConfig {
                logs: true,
                tracing: true,
                metrics: true,
            },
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

            data "aws_iam_policy_document" "runtime_document" {{
              statement {{
                effect = "Allow"
                actions = ["ecr:GetAuthorizationToken"]
                resources = ["*"]
              }}
              statement {{
                effect = "Allow"
                actions = ["ecr:BatchGetImage", "ecr:GetDownloadUrlForLayer"]
                resources = ["arn:aws:ecr:{region}:{account_id}:repository/test_name"]
              }}
              statement {{
                effect = "Allow"
                actions = ["logs:CreateLogGroup", "logs:DescribeLogStreams"]
                resources = ["arn:aws:logs:{region}:{account_id}:log-group:/aws/bedrock-agentcore/runtimes/*"]
              }}
              statement {{
                effect = "Allow"
                actions = ["logs:CreateLogStream", "logs:PutLogEvents"]
                resources = ["arn:aws:logs:{region}:{account_id}:log-group:/aws/bedrock-agentcore/runtimes/*:log-stream:*"]
              }}
              statement {{
                effect = "Allow"
                actions = [
                  "xray:PutTraceSegments",
                  "xray:PutTelemetryRecords",
                  "xray:GetSamplingRules",
                  "xray:GetSamplingTargets"
                ]
                resources = ["*"]
              }}
              statement {{
                effect = "Allow"
                actions = ["cloudwatch:PutMetricData"]
                resources = ["*"]
                condition {{
                  test = "StringEquals"
                  variable = "cloudwatch:namespace"
                  values = ["bedrock-agentcore"]
                }}
              }}
            }}

            resource "aws_iam_policy" "agent_runtime_permissions" {{
              name = "{agent_name}_AgentCoreRuntimePermissions"
              description = "Image pull and observability for the agent runtime"
              policy = data.aws_iam_policy_document.runtime_document.json
            }}

            resource "aws_iam_role_policy_attachment" "agent_runtime_permissions" {{
              role = resource.aws_iam_role.iam_role.name
              policy_arn = resource.aws_iam_policy.agent_runtime_permissions.arn
            }}

            resource "aws_iam_role_policy_attachment" "ref_1" {{
              role = resource.aws_iam_role.iam_role.name
              policy_arn = resource.aws_iam_policy.ref_1.arn
            }}

            resource "aws_iam_role_policy_attachment" "ref_2" {{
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

        let model_1 = "apac.amazon.nova-micro-v1:0".to_string();
        let model_2 = "apac.amazon.nova-lite-v1:0".to_string();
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
                    name: "primary".to_string(),
                },
                LLMConfig {
                    model: model_2.clone(),
                    name: "fallback".to_string(),
                },
            ],
        );

        let expected: hcl::Body = hcl::from_str(&format!(
            r#"
            data "aws_bedrock_inference_profile" "source_primary" {{
              inference_profile_id = "{model_1}"
            }}

            data "aws_bedrock_inference_profile" "source_fallback" {{
              inference_profile_id = "{model_2}"
            }}

            resource "aws_bedrock_inference_profile" "llm_primary" {{
              name        = "{agent_name}-primary"

              model_source {{
                copy_from = data.aws_bedrock_inference_profile.source_primary.inference_profile_arn
              }}
            }}

            resource "aws_bedrock_inference_profile" "llm_fallback" {{
              name        = "{agent_name}-fallback"

              model_source {{
                copy_from = data.aws_bedrock_inference_profile.source_fallback.inference_profile_arn
              }}
            }}

            data "aws_iam_policy_document" "llm_invoke" {{
              statement {{
                actions = [
                  "bedrock:InvokeModel",
                  "bedrock:InvokeModelWithResponseStream"
                ]
                resources = concat(
                  [
                    resource.aws_bedrock_inference_profile.llm_primary.arn,
                    data.aws_bedrock_inference_profile.source_primary.inference_profile_arn,
                    resource.aws_bedrock_inference_profile.llm_fallback.arn,
                    data.aws_bedrock_inference_profile.source_fallback.inference_profile_arn
                  ],
                  data.aws_bedrock_inference_profile.source_primary.models[*].model_arn,
                  data.aws_bedrock_inference_profile.source_fallback.models[*].model_arn
                )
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
        assert!(agent_config.env_vars.contains_key("MODEL_PRIMARY"));
        assert!(agent_config.env_vars.contains_key("MODEL_FALLBACK"));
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

    #[test]
    fn test_provider_default_tags() {
        let platform = AwsPlatform {
            region: "us-west-1".to_string(),
            ..Default::default()
        };
        let tags = HashMap::from([
            ("team".to_string(), "agents".to_string()),
            ("cost:center".to_string(), "CC 1".to_string()),
        ]);

        let body = platform.create_provider(&tags);
        let expected: hcl::Body = hcl::from_str(
            r#"
            provider "aws" {
              region = "us-west-1"
              default_tags {
                tags = {
                  "cost:center" = "CC 1"
                  "team" = "agents"
                }
              }
            }
            "#,
        )
        .unwrap();

        assert_eq!(body.blocks().nth(1), expected.blocks().next());
    }

    #[test]
    fn test_repository_tag_command() {
        let mut platform = AwsPlatform {
            region: "us-west-1".to_string(),
            account_id: "123".to_string(),
            ..Default::default()
        };
        platform.set_repository_prefix("agents".to_string());
        let agent_config = AgentConfig {
            name: "a".to_string(),
            ..Default::default()
        };

        assert!(
            platform
                .repository_tag_command(&agent_config, &HashMap::new())
                .is_none()
        );

        let tags = HashMap::from([("team".to_string(), "x,y".to_string())]);
        let cmd = platform
            .repository_tag_command(&agent_config, &tags)
            .unwrap();
        let args: Vec<&str> = cmd.get_args().map(|a| a.to_str().unwrap()).collect();
        assert_eq!(
            args,
            vec![
                "ecr",
                "tag-resource",
                "--region",
                "us-west-1",
                "--resource-arn",
                "arn:aws:ecr:us-west-1:123:repository/agents/a",
                "--tags",
                r#"[{"Key":"team","Value":"x,y"}]"#,
            ]
        );
    }

    #[test]
    fn test_custom_permissions() {
        let mut platform = AwsPlatform {
            region: "us-west-1".to_string(),
            account_id: "123".to_string(),
            ..Default::default()
        };
        let agent_config = AgentConfig {
            name: "a".to_string(),
            ..Default::default()
        };
        let permissions = [PermissionConfig {
            actions: vec!["s3:GetObject".to_string()],
            resources: vec!["arn:aws:x:${region}:${account_id}:y".to_string()],
        }];

        let actual = platform.create_permissions_hcl(&agent_config, &permissions);
        let expected: hcl::Body = hcl::from_str(
            r#"
            data "aws_iam_policy_document" "custom_permissions" {
              statement {
                effect = "Allow"
                actions = ["s3:GetObject"]
                resources = ["arn:aws:x:us-west-1:123:y"]
              }
            }

            resource "aws_iam_policy" "agent_custom_permissions" {
              name = "a_AgentCoreCustomPermissions"
              description = "Permissions declared in the agent's agent.yaml"
              policy = data.aws_iam_policy_document.custom_permissions.json
            }
            "#,
        )
        .unwrap();

        assert_eq!(actual, expected);
        assert_eq!(
            policy_label(&platform.iam_policy_attachments[0]),
            "agent_custom_permissions"
        );
    }

    #[test]
    fn test_no_custom_permissions_creates_nothing() {
        let mut platform = AwsPlatform::default();
        let body = platform.create_permissions_hcl(&AgentConfig::default(), &[]);

        assert_eq!(body, Body::builder().build());
        assert!(platform.iam_policy_attachments.is_empty());
    }

    #[rstest]
    #[case::none(false, false, false)]
    #[case::logs(true, false, false)]
    #[case::tracing(false, true, false)]
    #[case::metrics(false, false, true)]
    fn test_observability_toggles(
        #[case] logs: bool,
        #[case] tracing: bool,
        #[case] metrics: bool,
    ) {
        let mut platform = AwsPlatform::default();
        platform.set_observability(ObservabilityConfig {
            logs,
            tracing,
            metrics,
        });
        let document =
            hcl::to_string(&platform.runtime_policy_document(&AgentConfig::default())).unwrap();

        // Image pull is always needed
        assert!(document.contains("ecr:BatchGetImage"));
        assert_eq!(document.contains("logs:PutLogEvents"), logs);
        assert_eq!(document.contains("xray:PutTraceSegments"), tracing);
        assert_eq!(document.contains("cloudwatch:PutMetricData"), metrics);
    }
}

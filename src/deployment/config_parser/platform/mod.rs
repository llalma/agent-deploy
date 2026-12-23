use std::collections::HashMap;
use std::process::Command;

use enum_dispatch::enum_dispatch;
use hcl::Body;
use serde::Deserialize;

pub mod aws;
use crate::deployment::config_parser::agent::AgentConfig;
use crate::deployment::config_parser::gateway::GatewayConfig;
use crate::deployment::config_parser::llm::LLMConfig;
use crate::deployment::config_parser::memory::MemoryConfig;
use crate::deployment::config_parser::observability::ObservabilityConfig;
use crate::deployment::config_parser::permissions::PermissionConfig;

pub use crate::deployment::config_parser::platform::aws::AwsPlatform;
mod azure;
use crate::deployment::config_parser::platform::azure::AzurePlatform;
mod local;
use crate::deployment::config_parser::platform::local::LocalPlatform;

#[derive(Debug, Deserialize)]
#[serde(tag = "provider", rename_all = "lowercase")]
#[enum_dispatch(Platform)]
pub enum PlatformConfig {
    Aws(AwsPlatform),
    Azure(AzurePlatform),
    Local(LocalPlatform),
}

impl Default for PlatformConfig {
    fn default() -> Self {
        PlatformConfig::Local(LocalPlatform::default())
    }
}

/// How to authenticate a container tool against the platform's own registry.
#[derive(Debug)]
pub enum RegistryLogin {
    /// The command performs the whole login itself (e.g. `az acr login`).
    Direct(Command),
    /// `password_cmd` prints a password/token on stdout, which is piped into
    /// `<tool> login --username <username> --password-stdin <registry>`.
    PasswordStdin {
        username: String,
        password_cmd: Command,
    },
}

/// IAM actions the caller must be allowed on a resource.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PermissionCheck {
    pub region: String,
    pub actions: Vec<String>,
    pub resource: String,
}

#[enum_dispatch]
pub trait Platform {
    /// Login for the platform-hosted registry. `tool` is the container tool
    /// (docker/podman). `None` means no login is needed.
    fn registry_login(&self, _tool: &str, _registry: &str) -> Option<RegistryLogin> {
        None
    }

    /// Whether support for this platform is experimental. A warning is logged when true.
    fn is_experimental(&self) -> bool {
        false
    }

    /// Set by the platform admin's config: prefix of a repository creation template
    /// that image repositories must be created through. Ignored by default.
    fn set_repository_prefix(&mut self, _prefix: String) {}

    /// Command that describes the enforced repository creation template, if any.
    /// Its JSON output is checked by preflight.
    fn repository_template_check(&self) -> Option<Command> {
        None
    }

    /// Permissions the caller needs to push (and so create) a repository.
    /// Checked by preflight via an IAM policy simulation.
    fn repository_permission_check(&self) -> Option<PermissionCheck> {
        None
    }
    /// Command that tags the image repository. It is created by the push rather than
    /// Terraform, so the provider's default tags never reach it.
    fn repository_tag_command(
        &self,
        _agent_config: &AgentConfig,
        _tags: &HashMap<String, String>,
    ) -> Option<Command> {
        None
    }

    /// `tags` are applied to every resource the provider creates, where supported.
    fn create_provider(&self, tags: &HashMap<String, String>) -> Body;
    fn create_agent_hcl(&mut self, agent_config: &AgentConfig, tag: &str) -> Body;
    /// What the agent wants its runtime to be able to send to AWS.
    fn set_observability(&mut self, _observability: ObservabilityConfig) {}

    /// Policy for the permissions the agent declares. Non-AWS platforms reject
    /// `permissions` during validation.
    fn create_permissions_hcl(
        &mut self,
        _agent_config: &AgentConfig,
        _permissions: &[PermissionConfig],
    ) -> Body {
        Body::builder().build()
    }

    fn create_memory_hcl(
        &mut self,
        agent_config: &mut AgentConfig,
        memory_config: &MemoryConfig,
    ) -> Body;
    fn create_llm_hcl(&mut self, agent_config: &mut AgentConfig, llm_config: &[LLMConfig]) -> Body;
    fn get_os_arch(&self) -> String;
    fn get_image_uri(&self, agent_config: &AgentConfig, tag: String) -> String;
    fn create_gateway_hcl(
        &self,
        agent_config: &AgentConfig,
        gateway_config: &GatewayConfig,
    ) -> Body;
}

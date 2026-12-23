use serde::Deserialize;

/// What the agent runtime is allowed to send to AWS.
#[derive(Debug, Deserialize, Clone, PartialEq, Eq)]
#[serde(default, deny_unknown_fields)]
pub struct ObservabilityConfig {
    /// CloudWatch Logs
    pub logs: bool,
    /// X-Ray traces
    pub tracing: bool,
    /// CloudWatch metrics
    pub metrics: bool,
}

impl Default for ObservabilityConfig {
    fn default() -> Self {
        Self {
            logs: true,
            tracing: false,
            metrics: false,
        }
    }
}

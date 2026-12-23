use serde::Deserialize;

/// Extra IAM permissions the agent needs at runtime.
#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct PermissionConfig {
    pub actions: Vec<String>,
    /// ARNs, which may contain `${region}` and `${account_id}`
    pub resources: Vec<String>,
}

impl PermissionConfig {
    pub fn expand(&self, value: &str, region: &str, account_id: &str) -> String {
        value
            .replace("${region}", region)
            .replace("${account_id}", account_id)
    }

    /// Terraform evaluates `${...}` and `%{...}` inside strings, so only the two known
    /// placeholders are allowed.
    pub fn is_valid(&self) -> bool {
        let is_safe = |value: &String| {
            let rest = self.expand(value, "", "");
            !value.is_empty() && !rest.contains("${") && !rest.contains("%{")
        };

        !self.actions.is_empty()
            && !self.resources.is_empty()
            && self.resources.iter().all(is_safe)
            && self.actions.iter().all(|a| is_safe(a) && !a.contains('$'))
    }
}

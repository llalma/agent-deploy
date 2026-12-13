use serde::Deserialize;
use strum::{AsRefStr, Display};

/// ECR creation template prefix that matches every repository.
pub const ROOT_TEMPLATE: &str = "ROOT";

/// The one place the default template is defined.
pub fn default_creation_template() -> String {
    ROOT_TEMPLATE.to_string()
}

#[derive(Debug, Deserialize, PartialEq, Eq, Display, AsRefStr, Default, Clone)]
#[serde(rename_all = "lowercase")]
#[strum(serialize_all = "lowercase")]
pub enum BuildSystems {
    #[default]
    Docker,
    Podman,
    #[cfg(test)]
    NotAnExecutable,
}

#[derive(Debug, Deserialize, PartialEq, Eq, Default, Clone)]
#[serde(tag = "type", rename_all = "lowercase")]
pub enum ImageRepoConfig {
    #[default]
    Local,
    Aws {
        account_id: String,
        /// Prefix of an existing ECR repository creation template that must be used.
        /// The repository is created on first push and the template applied to it.
        /// Defaults to `ROOT` (matches every repository), so a template must always exist.
        #[serde(default = "default_creation_template")]
        creation_template: String,
    },
}

impl ImageRepoConfig {
    /// The configured template, or `None` for image repos without one.
    pub fn creation_template(&self) -> Option<&str> {
        match self {
            ImageRepoConfig::Aws {
                creation_template, ..
            } => Some(creation_template),
            _ => None,
        }
    }
}

#[derive(Debug, Deserialize, Default)]
pub struct BuildConfig {
    pub system: BuildSystems,
    pub image_repository: ImageRepoConfig,
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn template_defaults_to_root_when_unset() {
        let repo: ImageRepoConfig = serde_yaml::from_str("type: aws\naccount_id: '1'").unwrap();
        assert_eq!(repo.creation_template(), Some(ROOT_TEMPLATE));
    }

    #[test]
    fn configured_template_is_used() {
        let repo: ImageRepoConfig =
            serde_yaml::from_str("type: aws\naccount_id: '1'\ncreation_template: agents").unwrap();
        assert_eq!(repo.creation_template(), Some("agents"));
    }

    #[test]
    fn local_has_no_template() {
        assert_eq!(ImageRepoConfig::Local.creation_template(), None);
    }
}

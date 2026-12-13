use thiserror::Error;

#[derive(Debug, Clone, PartialEq, Eq, Error)]
pub enum TagValidationError {
    #[error("Required tag '{0}' is missing")]
    MissingRequiredTag(String),
    #[error("Tags not allowed by tag policy: {}", .0.join(", "))]
    DisallowedTag(Vec<String>),
    #[error("Tag '{name}' has value '{found}', expected one of: {}", options.join(", "))]
    TagValueMismatch {
        name: String,
        options: Vec<String>,
        found: String,
    },
    #[error("Tag '{name}' has value '{found}', which does not match regex '{pattern}'")]
    RegexMatchFailed {
        name: String,
        pattern: String,
        found: String,
    },
    #[error("Invalid tag regex '{pattern}': {err}")]
    InvalidRegex { pattern: String, err: String },
}

#[cfg(test)]
mod tests {

    use super::*;
    use crate::{
        config_parser::{AppConfig, TagRule, TagsConfig},
        deployment::config_parser::AgentProjectConfig,
    };
    use pretty_assertions::assert_eq;

    use std::collections::HashMap;

    #[test]
    fn test_missing_required_tag() {
        let tag_rule = TagRule {
            name: "key1".to_string(),
            regex: Some(".*".to_string()),
            options: None,
        };
        let app_config = AppConfig {
            tags: TagsConfig {
                required: vec![tag_rule],
                ..Default::default()
            },
            ..Default::default()
        };

        let deployment_config = AgentProjectConfig {
            ..Default::default()
        };

        let err = deployment_config
            .validate_tags(&app_config.tags)
            .unwrap_err();

        assert_eq!(
            err,
            TagValidationError::MissingRequiredTag("key1".to_string())
        );
    }

    #[test]
    fn test_options_required_tag() {
        let tag_options = vec!["hello".to_string(), "goodbye".to_string()];
        let tag_rule = TagRule {
            name: "key1".to_string(),
            regex: None,
            options: Some(tag_options.clone()),
        };
        let app_config = AppConfig {
            tags: TagsConfig {
                required: vec![tag_rule],
                ..Default::default()
            },
            ..Default::default()
        };

        let deployment_config = AgentProjectConfig {
            tags: Some(HashMap::from_iter(vec![
                ("key1".to_string(), "f".to_string()),
                ("key2".to_string(), "f".to_string()),
            ])),
            ..Default::default()
        };

        let err = deployment_config
            .validate_tags(&app_config.tags)
            .unwrap_err();

        assert_eq!(
            err,
            TagValidationError::TagValueMismatch {
                name: "key1".to_string(),
                options: tag_options,
                found: "f".to_string()
            }
        );
    }

    #[test]
    fn test_regex_required_tag() {
        let tag_regex = "ABC-\\d{3}";
        let tag_rule = TagRule {
            name: "key1".to_string(),
            regex: Some(tag_regex.to_string()),
            options: None,
        };
        let app_config = AppConfig {
            tags: TagsConfig {
                required: vec![tag_rule],
                ..Default::default()
            },
            ..Default::default()
        };

        let deployment_config = AgentProjectConfig {
            tags: Some(HashMap::from_iter(vec![
                ("key1".to_string(), "h".to_string()),
                ("key2".to_string(), "f".to_string()),
            ])),
            ..Default::default()
        };

        let err = deployment_config
            .validate_tags(&app_config.tags)
            .unwrap_err();

        assert_eq!(
            err,
            TagValidationError::RegexMatchFailed {
                name: "key1".to_string(),
                pattern: tag_regex.to_string(),
                found: "h".to_string()
            }
        );
    }

    #[test]
    fn test_no_extra_rules() {
        let app_config = AppConfig {
            tags: TagsConfig {
                allow_extra_tags: false,
                ..Default::default()
            },
            ..Default::default()
        };

        let deployment_config = AgentProjectConfig {
            tags: Some(HashMap::from_iter(vec![
                ("key1".to_string(), "h".to_string()),
                ("key2".to_string(), "f".to_string()),
            ])),
            ..Default::default()
        };

        let err = deployment_config
            .validate_tags(&app_config.tags)
            .unwrap_err();

        assert_eq!(
            err,
            TagValidationError::DisallowedTag(vec!["key1".to_string(), "key2".to_string()])
        );
    }

    #[test]
    fn test_full_example() {
        let tag_regex = "ABC-\\d{3}";
        let tag_rule_regex = TagRule {
            name: "key1".to_string(),
            regex: Some(tag_regex.to_string()),
            options: None,
        };

        let tag_options = vec!["hi".to_string(), "goodbye".to_string()];
        let tag_rule_options = TagRule {
            name: "key2".to_string(),
            regex: None,
            options: Some(tag_options),
        };

        let app_config = AppConfig {
            tags: TagsConfig {
                required: vec![tag_rule_options, tag_rule_regex],
                ..Default::default()
            },
            ..Default::default()
        };

        let deployment_config = AgentProjectConfig {
            tags: Some(HashMap::from_iter(vec![
                ("key1".to_string(), "ABC-765".to_string()),
                ("key2".to_string(), "hi".to_string()),
            ])),
            ..Default::default()
        };

        deployment_config.validate_tags(&app_config.tags).unwrap();
    }
}

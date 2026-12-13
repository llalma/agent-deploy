use serde::Deserialize;

#[derive(Debug, Deserialize)]
pub struct TagsConfig {
    pub allow_extra_tags: bool,
    pub required: Vec<TagRule>,
}

impl Default for TagsConfig {
    fn default() -> Self {
        Self {
            allow_extra_tags: true,
            required: vec![],
        }
    }
}

#[derive(Debug, Deserialize, Clone)]
pub struct TagRule {
    pub name: String,
    pub regex: Option<String>,
    pub options: Option<Vec<String>>,
}

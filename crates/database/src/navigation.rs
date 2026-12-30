use crate::search_placeholders::{ListItem, Translations};
use serde::{Deserialize, Serialize};

#[derive(Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Navigation {
    pub title: Translations,
    pub url: String,
    pub icon: Option<String>,
    pub parent_id: Option<i64>,
    pub location: String,
    pub target_blank: bool,
    pub updated_at: Option<String>,
}
impl Default for Navigation {
    fn default() -> Self {
        Self {
            title: Translations::new(),
            url: String::new(),
            icon: None,
            parent_id: None,
            location: "header".into(),
            target_blank: false,
            updated_at: None,
        }
    }
}
impl ListItem for Navigation {
    const KEY: &'static str = "core.navigations";
}

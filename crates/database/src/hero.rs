//! Hero copy remains a string, including localized JSON strings from the old editor.
use crate::announcements::Channel;
use serde::{Deserialize, Serialize};

#[derive(Debug, Serialize, Deserialize)]
pub struct Hero {
    pub title: Option<String>,
    pub subtitle: Option<String>,
    pub media_type: String,
    pub media_url: String,
    pub poster_url: Option<String>,
    pub overlay_opacity: i64,
    pub overlay_color: String,
    pub cta_text: Option<String>,
    pub cta_url: Option<String>,
    pub cta_secondary_text: Option<String>,
    pub cta_secondary_url: Option<String>,
    pub text_align: String,
    pub text_color: String,
}

impl Channel for Hero {
    const KEY: &'static str = "hero";
}

impl Default for Hero {
    fn default() -> Self {
        Self {
            title: None,
            subtitle: None,
            media_type: "image".into(),
            media_url: String::new(),
            poster_url: None,
            overlay_opacity: 40,
            overlay_color: "#000000".into(),
            cta_text: None,
            cta_url: None,
            cta_secondary_text: None,
            cta_secondary_url: None,
            text_align: "center".into(),
            text_color: "light".into(),
        }
    }
}

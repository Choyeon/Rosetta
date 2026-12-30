use crate::search_placeholders::{ListItem, Translations};
use serde::{Deserialize, Serialize};

#[derive(Clone, Copy, Default, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "lowercase")]
pub enum Review {
    #[default]
    Pending,
    Approved,
    Rejected,
}
#[derive(Clone, Default, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct FriendLink {
    pub name: Translations,
    pub url: String,
    pub description: Option<Translations>,
    pub logo: Option<String>,
    pub status: Review,
    pub target_blank: bool,
}
impl ListItem for FriendLink {
    const KEY: &'static str = "core.friend_links";
}

//! The built-in about page follows the same field-over-group precedence
//! as other basic settings. Never return a full settings object to the view.
use super::{Backend, Database};
use anyhow::Result;
use serde_json::Value;

mod model;
pub use model::{DeletedPage, Localized, PageData, PageList, PageWrite, StandalonePage};

impl Database {
    pub async fn about_content(&self) -> Result<(String, String)> {
        let rows: Vec<(String, String)> = with_pool!(self, |pool| {
            sqlx::query_as("SELECT name,value FROM seo_settings WHERE name IN ('basic','basic.about_page_html','basic.description')")
                .fetch_all(pool).await?
        });
        let get = |field: &str| {
            rows.iter()
                .find(|(k, _)| k == field)
                .map(|(_, v)| v.as_str())
        };
        let basic = get("basic")
            .and_then(|s| serde_json::from_str::<Value>(s).ok())
            .unwrap_or_default();
        let field = |name: &str| {
            get(&format!("basic.{name}"))
                .or_else(|| basic[name].as_str())
                .unwrap_or_default()
                .trim()
                .to_owned()
        };
        Ok((field("about_page_html"), field("description")))
    }
}

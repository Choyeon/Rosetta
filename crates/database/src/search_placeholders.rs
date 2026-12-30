//! Small, ordered site lists. Each has an independent key and a monotonic ID
//! counter. Never expose the storage envelope through the public settings API.
use super::{Backend, Database};
use anyhow::{Result, ensure};
use serde::{Deserialize, Serialize, de::DeserializeOwned};
use std::collections::BTreeMap;

pub type Translations = BTreeMap<String, String>;
pub const LANGS: [&str; 4] = ["zh", "en", "ja", "zh_Hant"];

pub fn localized<'a>(values: &'a Translations, lang: &str) -> &'a str {
    std::iter::once(lang)
        .chain(LANGS)
        .filter_map(|key| values.get(key))
        .find(|s| !s.is_empty())
        .map_or("", String::as_str)
}

pub trait ListItem: Serialize + DeserializeOwned + Clone + Default {
    const KEY: &'static str;
}

#[derive(Clone, Default, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Placeholder {
    pub text: Translations,
}
impl ListItem for Placeholder {
    const KEY: &'static str = "core.search_placeholders";
}

#[derive(Clone, Serialize, Deserialize)]
pub struct Row<T> {
    pub id: i64,
    pub order: u32,
    pub is_active: bool,
    pub created_at: String,
    #[serde(flatten)]
    pub data: T,
}

impl<T: Default> Default for Row<T> {
    fn default() -> Self {
        Self {
            id: 0,
            order: 0,
            is_active: true,
            created_at: String::new(),
            data: T::default(),
        }
    }
}

#[derive(Default, Serialize, Deserialize)]
pub struct List<T> {
    last_id: i64,
    pub items: Vec<Row<T>>,
}

impl<T: ListItem> List<T> {
    fn decode(raw: &str) -> Result<Self> {
        let list: Self = serde_json::from_str(raw)?;
        ensure!(
            list.last_id >= 0 && list.items.iter().all(|v| v.id > 0 && v.id <= list.last_id),
            "invalid site list"
        );
        Ok(list)
    }

    pub fn insert(&mut self, mut row: Row<T>) -> Result<Row<T>> {
        self.last_id = self
            .last_id
            .checked_add(1)
            .ok_or_else(|| anyhow::anyhow!("exhausted list ids"))?;
        row.id = self.last_id;
        self.items.push(row.clone());
        Ok(row)
    }
}

impl Database {
    pub async fn site_list<T: ListItem>(&self) -> Result<Vec<Row<T>>> {
        let raw: Option<String> = with_pool!(self, |pool| {
            sqlx::query_scalar("SELECT value FROM seo_settings WHERE name=$1")
                .bind(T::KEY)
                .fetch_optional(pool)
                .await?
        });
        let mut rows = raw
            .as_deref()
            .map(List::<T>::decode)
            .transpose()?
            .unwrap_or_default()
            .items;
        rows.sort_unstable_by_key(|r| (r.order, r.id));
        Ok(rows)
    }

    /// Acquire the write lock before reading. Concurrent applications for
    /// the same URL must see each other even across service instances.
    pub async fn edit_site_list<T: ListItem, R, E: From<anyhow::Error>>(
        &self,
        edit: impl FnOnce(&mut List<T>) -> Result<R, E>,
    ) -> Result<R, E> {
        let operation = async {
            with_pool!(self, |pool| {
                let mut tx = pool.begin().await?;
                let raw: String = sqlx::query_scalar(
                    "INSERT INTO seo_settings(name,value) VALUES($1,$2)
                     ON CONFLICT(name) DO UPDATE SET value=seo_settings.value RETURNING value",
                )
                .bind(T::KEY)
                .bind(serde_json::to_string(&List::<T>::default())?)
                .fetch_one(&mut *tx)
                .await?;
                let mut list = List::<T>::decode(&raw)?;
                let result = edit(&mut list);
                if result.is_ok() {
                    let updated = serde_json::to_string(&list)?;
                    if raw != updated {
                        sqlx::query("UPDATE seo_settings SET value=$2 WHERE name=$1")
                            .bind(T::KEY)
                            .bind(updated)
                            .execute(&mut *tx)
                            .await?;
                    }
                    tx.commit().await?;
                } else {
                    tx.rollback().await?;
                }
                Ok::<_, anyhow::Error>(result)
            })
        };
        operation.await?
    }
}

//! Definitions are independent of post bodies. Only the admin result includes linkage.
use super::{Backend, Database};
use anyhow::Result;
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::collections::HashSet;

#[derive(Debug, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct Field {
    pub key: String,
    pub label: String,
    #[serde(default = "text")]
    pub field_type: String,
    #[serde(default)]
    pub required: bool,
    #[serde(default)]
    pub default: Value,
    pub description: Option<String>,
    pub options: Option<Vec<String>>,
}

fn text() -> String {
    "text".into()
}

pub fn valid_key(key: &str, field: bool) -> bool {
    key.starts_with(|c: char| c.is_ascii_lowercase())
        && key.len() <= if field { 64 } else { 50 }
        && key.bytes().all(|c| {
            c.is_ascii_lowercase() || c.is_ascii_digit() || c == b'_' || (!field && c == b'-')
        })
}

impl Field {
    fn normalize(&mut self) -> bool {
        if !valid_key(&self.key, true)
            || self.label.is_empty()
            || self.label.chars().count() > 128
            || self
                .description
                .as_ref()
                .is_some_and(|s| s.chars().count() > 512)
            || !matches!(
                self.field_type.as_str(),
                "text"
                    | "textarea"
                    | "number"
                    | "boolean"
                    | "select"
                    | "date"
                    | "datetime"
                    | "image"
                    | "url"
                    | "markdown"
            )
        {
            return false;
        }
        let mut choices = self.options.take().unwrap_or_default();
        if choices.len() > 100 || (self.field_type == "select") == choices.is_empty() {
            return false;
        }
        let mut seen = HashSet::new();
        for item in &mut choices {
            *item = item.trim().to_owned();
            if item.is_empty() || !seen.insert(item.as_str()) {
                return false;
            }
        }
        self.options = (!choices.is_empty()).then_some(choices);
        true
    }
}

#[derive(Debug, Default, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct Definition {
    pub key: String,
    pub name: String,
    pub icon: Option<String>,
    pub description: Option<String>,
    #[serde(default)]
    pub fields: Vec<Field>,
}

impl Definition {
    pub fn validate(&mut self) -> std::result::Result<(), &'static str> {
        if !valid_key(&self.key, false) {
            return Err("key");
        }
        if self.name.is_empty() || self.name.chars().count() > 128 || self.name.contains('\0') {
            return Err("name");
        }
        if self
            .icon
            .as_ref()
            .is_some_and(|s| s.chars().count() > 64 || s.contains('\0'))
        {
            return Err("icon");
        }
        if self
            .description
            .as_ref()
            .is_some_and(|s| s.chars().count() > 512 || s.contains('\0'))
        {
            return Err("description");
        }
        let mut seen = HashSet::new();
        if self.fields.len() > 50
            || self
                .fields
                .iter_mut()
                .any(|field| !field.normalize() || !seen.insert(field.key.clone()))
        {
            return Err("fields");
        }
        Ok(())
    }

    pub fn fields_json(&self) -> String {
        serde_json::to_string_pretty(&self.fields).expect("serializable content fields")
    }
}

#[derive(Debug, Serialize)]
pub struct ContentType {
    pub id: i64,
    #[serde(flatten)]
    pub definition: Definition,
    pub posts_count: i64,
    #[serde(skip)]
    pub revision: i64,
}

#[derive(sqlx::FromRow)]
struct Row {
    id: i64,
    key: String,
    name: String,
    icon: Option<String>,
    description: Option<String>,
    fields: String,
    posts_count: i64,
    revision: i64,
}

impl From<Row> for ContentType {
    fn from(row: Row) -> Self {
        // Never pass unvalidated JSON from old records through to public responses.
        let mut seen = HashSet::new();
        let fields = serde_json::from_str::<Vec<Value>>(&row.fields)
            .unwrap_or_default()
            .into_iter()
            .filter_map(|v| serde_json::from_value::<Field>(v).ok())
            .filter_map(|mut field| {
                (field.normalize() && seen.insert(field.key.clone())).then_some(field)
            })
            .take(50)
            .collect();
        Self {
            id: row.id,
            revision: row.revision,
            posts_count: row.posts_count,
            definition: Definition {
                key: row.key,
                name: row.name,
                icon: row.icon,
                description: row.description,
                fields,
            },
        }
    }
}

#[derive(Debug, PartialEq)]
pub enum Removal {
    Missing,
    InUse(i64),
    Deleted,
}

const READ: &str = "SELECT t.*, (SELECT count(*) FROM post_content_types p WHERE p.type_id=t.id) AS posts_count FROM content_types t";

impl Database {
    pub async fn content_types(&self) -> Result<Vec<ContentType>> {
        let sql = format!("{READ} ORDER BY t.key,t.id");
        let rows = with_pool!(self, |pool| {
            sqlx::query_as::<_, Row>(&sql).fetch_all(pool).await?
        });
        Ok(rows.into_iter().map(Into::into).collect())
    }

    pub async fn content_type(&self, key: &str) -> Result<Option<ContentType>> {
        let sql = format!("{READ} WHERE t.key=$1");
        with_pool!(self, |pool| {
            Ok(sqlx::query_as::<_, Row>(&sql)
                .bind(key)
                .fetch_optional(pool)
                .await?
                .map(Into::into))
        })
    }

    /// No result means a conflicting insert or a stale edit. Keys never change.
    pub async fn save_content_type(
        &self,
        data: &Definition,
        prior: Option<(i64, i64)>,
    ) -> Result<Option<ContentType>> {
        let mut writer = self.writer().await?;
        let fields = serde_json::to_string(&data.fields)?;
        let sql = if prior.is_some() {
            "UPDATE content_types SET name=$1,icon=$2,description=$3,fields=$4,revision=revision+1
             WHERE key=$5 AND id=$6 AND revision=$7"
        } else {
            "INSERT INTO content_types(name,icon,description,fields,key) VALUES($1,$2,$3,$4,$5)
             ON CONFLICT(key) DO NOTHING"
        };
        let row = with_tx!(writer, |tx| {
            let q = sqlx::query(sql)
                .bind(&data.name)
                .bind(&data.icon)
                .bind(&data.description)
                .bind(&fields)
                .bind(&data.key);
            let q = if let Some((id, revision)) = prior {
                q.bind(id).bind(revision)
            } else {
                q
            };
            if q.execute(&mut *tx).await?.rows_affected() == 0 {
                return Ok(None);
            }
            sqlx::query_as::<_, Row>(&format!("{READ} WHERE t.key=$1"))
                .bind(&data.key)
                .fetch_one(tx)
                .await?
        });
        writer.commit().await?;
        Ok(Some(row.into()))
    }

    pub async fn delete_content_type(&self, id: i64, revision: i64) -> Result<Removal> {
        let mut writer = self.interaction_writer().await?;
        // PostgreSQL locks the target before counting to serialize with new FK references.
        let lock = match self.0 {
            Backend::Postgres(_) => " FOR UPDATE",
            Backend::Sqlite(_) => "",
        };
        with_tx!(writer, |tx| {
            let found = sqlx::query_scalar::<_, i64>(&format!(
                "SELECT id FROM content_types WHERE id=$1 AND revision=$2{lock}"
            ))
            .bind(id)
            .bind(revision)
            .fetch_optional(&mut *tx)
            .await?;
            if found.is_none() {
                return Ok(Removal::Missing);
            }
            let count = sqlx::query_scalar::<_, i64>(
                "SELECT count(*) FROM post_content_types WHERE type_id=$1",
            )
            .bind(id)
            .fetch_one(&mut *tx)
            .await?;
            if count > 0 {
                return Ok(Removal::InUse(count));
            }
            sqlx::query("DELETE FROM content_types WHERE id=$1")
                .bind(id)
                .execute(tx)
                .await?;
        });
        writer.commit().await?;
        Ok(Removal::Deleted)
    }
}

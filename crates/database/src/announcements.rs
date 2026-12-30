//! Scheduled editorial content. A channel owns the JSON payload, while the
//! database filters and orders the common UTC schedule before decoding it.
use super::{Backend, Database};
use anyhow::Result;
use serde::{Deserialize, Serialize, de::DeserializeOwned};

pub trait Channel: Serialize + DeserializeOwned + Default {
    const KEY: &'static str;
}

#[derive(Debug, Serialize, Deserialize)]
pub struct Announcement {
    pub title: String,
    pub content: String,
    #[serde(rename = "type")]
    pub kind: String,
    pub is_dismissible: bool,
}

impl Default for Announcement {
    fn default() -> Self {
        Self {
            title: String::new(),
            content: String::new(),
            kind: "info".into(),
            is_dismissible: true,
        }
    }
}

impl Channel for Announcement {
    const KEY: &'static str = "announcement";
}

#[derive(Debug, Serialize, Deserialize)]
pub struct Entry<T> {
    pub id: i64,
    pub is_active: bool,
    pub sort_order: i64,
    pub start_time: Option<String>,
    pub end_time: Option<String>,
    pub created_at: String,
    pub updated_at: String,
    #[serde(skip)]
    pub revision: i64,
    #[serde(flatten)]
    pub fields: T,
}

impl<T: Channel> Entry<T> {
    pub fn new(now: &str) -> Self {
        Self {
            id: 0,
            is_active: true,
            sort_order: 0,
            start_time: None,
            end_time: None,
            created_at: now.into(),
            updated_at: now.into(),
            revision: 0,
            fields: T::default(),
        }
    }
}

#[derive(sqlx::FromRow)]
struct Record {
    id: i64,
    is_active: bool,
    sort_order: i64,
    start_time: Option<String>,
    end_time: Option<String>,
    created_at: String,
    updated_at: String,
    revision: i64,
    fields: String,
}

impl Record {
    fn entry<T: Channel>(self) -> Result<Entry<T>> {
        Ok(Entry {
            id: self.id,
            is_active: self.is_active,
            sort_order: self.sort_order,
            start_time: self.start_time,
            end_time: self.end_time,
            created_at: self.created_at,
            updated_at: self.updated_at,
            revision: self.revision,
            fields: serde_json::from_str(&self.fields)?,
        })
    }
}

pub enum Audience<'a> {
    Staff(Option<bool>),
    /// Fixed-width UTC with six fractional digits and a trailing Z.
    Public(&'a str),
}

impl Database {
    pub async fn entries<T: Channel>(&self, audience: Audience<'_>) -> Result<Vec<Entry<T>>> {
        let (active, at) = match audience {
            Audience::Staff(filter) => (filter, None),
            Audience::Public(instant) => (Some(true), Some(instant)),
        };
        let query = "SELECT * FROM content_entries WHERE channel=$1
            AND (is_active=$2 OR $2 IS NULL)
            AND (start_time <= $3 OR start_time IS NULL OR $3 IS NULL)
            AND (end_time >= $3 OR end_time IS NULL OR $3 IS NULL)
            ORDER BY sort_order, created_at DESC, id DESC";
        let rows = with_pool!(self, |pool| {
            sqlx::query_as::<_, Record>(query)
                .bind(T::KEY)
                .bind(active)
                .bind(at)
                .fetch_all(pool)
                .await?
        });
        rows.into_iter().map(Record::entry).collect()
    }

    pub async fn entry<T: Channel>(&self, id: i64) -> Result<Option<Entry<T>>> {
        let row = with_pool!(self, |pool| {
            sqlx::query_as::<_, Record>("SELECT * FROM content_entries WHERE channel=$1 AND id=$2")
                .bind(T::KEY)
                .bind(id)
                .fetch_optional(pool)
                .await?
        });
        row.map(Record::entry).transpose()
    }

    /// A missing result on update means a concurrent edit or deletion. Do not
    /// apply a patch validated against an older scheduling or media pair.
    pub async fn save_entry<T: Channel>(&self, entry: &Entry<T>) -> Result<Option<Entry<T>>> {
        let fields = serde_json::to_string(&entry.fields)?;
        let row = with_pool!(self, |pool| {
            let insert = entry.id == 0;
            let sql = if insert {
                "INSERT INTO content_entries
                  (channel, fields, is_active, sort_order, start_time, end_time, updated_at, created_at)
                 VALUES ($1,$2,$3,$4,$5,$6,$7,$7) RETURNING *"
            } else {
                "UPDATE content_entries SET fields=$2, is_active=$3, sort_order=$4,
                 start_time=$5, end_time=$6, updated_at=$7, revision=revision+1
                 WHERE channel=$1 AND id=$8 AND revision=$9 RETURNING *"
            };
            let mut query = sqlx::query_as::<_, Record>(sql)
                .bind(T::KEY)
                .bind(&fields)
                .bind(entry.is_active)
                .bind(entry.sort_order)
                .bind(&entry.start_time)
                .bind(&entry.end_time)
                .bind(&entry.updated_at);
            if !insert {
                query = query.bind(entry.id).bind(entry.revision);
            }
            query.fetch_optional(pool).await?
        });
        row.map(Record::entry).transpose()
    }

    pub async fn delete_entry<T: Channel>(&self, id: i64) -> Result<bool> {
        with_pool!(self, |pool| {
            Ok(
                sqlx::query("DELETE FROM content_entries WHERE channel=$1 AND id=$2")
                    .bind(T::KEY)
                    .bind(id)
                    .execute(pool)
                    .await?
                    .rows_affected()
                    == 1,
            )
        })
    }
}

//! Staff manage a small multilingual catalogue. The public badge never includes
//! holder counts, edit versions or other account metadata.
use super::{Backend, Database, Writer};
use anyhow::Result;
use serde::Serialize;
use sqlx::FromRow;
use std::collections::{BTreeMap, BTreeSet};

pub type TitleText = BTreeMap<String, String>;

#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize)]
pub struct TitleFields {
    pub name: TitleText,
    pub color: String,
    pub icon: Option<String>,
    pub description: Option<TitleText>,
}

#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize)]
pub struct TitleBadge {
    pub id: i64,
    #[serde(flatten)]
    pub fields: TitleFields,
}

#[derive(Debug, Serialize)]
pub struct Title {
    #[serde(flatten)]
    pub badge: TitleBadge,
    pub created_at: String,
    pub users_count: i64,
    pub version: i64,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TitleError {
    Invalid,
    Taken,
    Missing,
    Stale,
}
impl std::fmt::Display for TitleError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "title operation failed ({self:?})")
    }
}
impl std::error::Error for TitleError {}

fn clean(s: &mut String, max: usize) -> Result<()> {
    if s.chars().count() > max || s.contains(['<', '>']) || s.chars().any(char::is_control) {
        return Err(TitleError::Invalid.into());
    }
    *s = s.trim().to_owned();
    Ok(())
}

fn translations(text: &mut TitleText, max: usize) -> Result<bool> {
    for lang in ["zh", "en", "ja", "zh_Hant"] {
        clean(text.entry(lang.into()).or_default(), max)?;
    }
    if text.len() != 4 {
        return Err(TitleError::Invalid.into());
    }
    Ok(text.values().any(|s| !s.is_empty()))
}

impl TitleFields {
    fn normalized(mut self) -> Result<Self> {
        if !translations(&mut self.name, 50)?
            || !self.color.strip_prefix('#').is_some_and(|s| {
                matches!(s.len(), 3 | 4 | 6 | 8) && s.bytes().all(|b| b.is_ascii_hexdigit())
            })
        {
            return Err(TitleError::Invalid.into());
        }
        if let Some(icon) = &mut self.icon {
            clean(icon, 50)?;
            if icon.is_empty() {
                self.icon = None;
            }
        }
        if let Some(desc) = &mut self.description
            && !translations(desc, 500)?
        {
            self.description = None;
        }
        Ok(self)
    }
}

fn keys(name: &TitleText) -> BTreeSet<String> {
    name.values()
        .filter(|s| !s.is_empty())
        .map(|s| unicase::UniCase::unicode(s).to_folded_case())
        .collect()
}

#[derive(FromRow)]
pub(super) struct BadgeRow {
    badge_id: i64,
    name: String,
    color: String,
    icon: Option<String>,
    description: Option<String>,
}
impl BadgeRow {
    pub(super) fn decode(self) -> Result<TitleBadge> {
        Ok(TitleBadge {
            id: self.badge_id,
            fields: TitleFields {
                name: serde_json::from_str(&self.name)?,
                color: self.color,
                icon: self.icon,
                description: self
                    .description
                    .as_deref()
                    .map(serde_json::from_str)
                    .transpose()?,
            }
            .normalized()?,
        })
    }
}

#[derive(FromRow)]
struct TitleRow {
    #[sqlx(flatten)]
    badge: BadgeRow,
    created_at: String,
    users_count: i64,
    version: i64,
}
impl TitleRow {
    fn decode(self) -> Result<Title> {
        Ok(Title {
            badge: self.badge.decode()?,
            created_at: self.created_at,
            users_count: self.users_count,
            version: self.version,
        })
    }
}

const SELECT: &str = "SELECT t.id AS badge_id,t.name,t.color,t.icon,t.description,t.version,t.created_at,
    COALESCE(h.n,0) AS users_count FROM user_titles t
    LEFT JOIN (SELECT title_id, COUNT(*) AS n FROM users WHERE title_id IS NOT NULL GROUP BY title_id) h
    ON h.title_id=t.id";

impl Database {
    pub async fn titles(&self) -> Result<Vec<Title>> {
        let sql = format!("{SELECT} ORDER BY t.created_at DESC,t.id DESC");
        with_pool!(self, |pool| {
            sqlx::query_as::<_, TitleRow>(&sql)
                .fetch_all(pool)
                .await?
                .into_iter()
                .map(TitleRow::decode)
                .collect()
        })
    }

    pub async fn title(&self, id: i64) -> Result<Title> {
        let sql = format!("{SELECT} WHERE t.id=$1");
        with_pool!(self, |pool| {
            sqlx::query_as::<_, TitleRow>(&sql)
                .bind(id)
                .fetch_optional(pool)
                .await?
                .ok_or(TitleError::Missing)?
                .decode()
        })
    }

    // The first statement must be a write. It obtains the SQLite writer lock
    // or the PostgreSQL singleton row lock BEFORE reading any candidate names,
    // holder versions or counts. Independent routers use the same ordering.
    async fn title_writer(&self) -> Result<Writer<'_>> {
        let mut writer = self.writer().await?;
        with_tx!(writer, |tx| {
            sqlx::query("UPDATE title_clock SET last_id=last_id WHERE id=1 RETURNING last_id")
                .fetch_one(tx)
                .await?;
        });
        Ok(writer)
    }

    /// A create allocates an id that can never refer to a later replacement.
    /// For edits the caller merges omitted fields against the supplied version.
    pub async fn save_title(
        &self,
        target: Option<(i64, i64)>,
        fields: TitleFields,
    ) -> Result<Title> {
        let fields = fields.normalized()?;
        let mut writer = self.title_writer().await?;
        let result = with_tx!(writer, |tx| {
            if let Some((id, version)) = target {
                let row = sqlx::query_as::<_, TitleRow>(&format!("{SELECT} WHERE t.id=$1"))
                    .bind(id)
                    .fetch_optional(&mut *tx)
                    .await?
                    .ok_or(TitleError::Missing)?
                    .decode()?;
                if row.version != version {
                    return Err(TitleError::Stale.into());
                }
                if row.badge.fields == fields {
                    return Ok(row);
                }
            }
            let wanted = keys(&fields.name);
            let names: Vec<String> =
                sqlx::query_scalar("SELECT name FROM user_titles WHERE id<>$1")
                    .bind(target.map_or(0, |pair| pair.0))
                    .fetch_all(&mut *tx)
                    .await?;
            for name in names {
                if !wanted.is_disjoint(&keys(&serde_json::from_str(&name)?)) {
                    return Err(TitleError::Taken.into());
                }
            }
            let (id, sql) = if let Some((id, _)) = target {
                let sql = "UPDATE user_titles SET name=$2,color=$3,icon=$4,description=$5,
                           version=version+1 WHERE id=$1";
                (id, sql.to_owned())
            } else {
                let id = sqlx::query_scalar(
                    "UPDATE title_clock SET last_id=last_id+1 WHERE id=1 RETURNING last_id",
                )
                .fetch_one(&mut *tx)
                .await?;
                (
                    id,
                    format!(
                        "INSERT INTO user_titles(id,version,name,color,icon,description,created_at)
                             VALUES($1,1,$2,$3,$4,$5,{})",
                        self.joined_at_sql()
                    ),
                )
            };
            sqlx::query(&sql)
                .bind(id)
                .bind(serde_json::to_string(&fields.name)?)
                .bind(&fields.color)
                .bind(&fields.icon)
                .bind(
                    fields
                        .description
                        .as_ref()
                        .map(serde_json::to_string)
                        .transpose()?,
                )
                .execute(&mut *tx)
                .await?;
            sqlx::query_as::<_, TitleRow>(&format!("{SELECT} WHERE t.id=$1"))
                .bind(id)
                .fetch_one(tx)
                .await?
                .decode()?
        });
        writer.commit().await?;
        Ok(result)
    }

    pub async fn delete_title(&self, id: i64, version: Option<i64>) -> Result<()> {
        let mut writer = self.title_writer().await?;
        with_tx!(writer, |tx| {
            let actual: i64 = sqlx::query_scalar("SELECT version FROM user_titles WHERE id=$1")
                .bind(id)
                .fetch_optional(&mut *tx)
                .await?
                .ok_or(TitleError::Missing)?;
            if version.is_some_and(|v| v != actual) {
                return Err(TitleError::Stale.into());
            }
            // Even a subsequent re-grant must not revive a stale remove form.
            sqlx::query(
                "UPDATE users SET title_id=NULL,title_version=title_version+1 WHERE title_id=$1",
            )
            .bind(id)
            .execute(&mut *tx)
            .await?;
            sqlx::query("DELETE FROM user_titles WHERE id=$1")
                .bind(id)
                .execute(tx)
                .await?;
        });
        writer.commit().await
    }

    pub async fn assign_title(
        &self,
        user: i64,
        version: Option<i64>,
        title: Option<i64>,
        expected_title: Option<i64>,
    ) -> Result<i64> {
        let mut writer = self.title_writer().await?;
        let saved = with_tx!(writer, |tx| {
            let (old, actual): (Option<i64>, i64) =
                sqlx::query_as("SELECT title_id,title_version FROM users WHERE id=$1")
                    .bind(user)
                    .fetch_optional(&mut *tx)
                    .await?
                    .ok_or(TitleError::Missing)?;
            if version.is_some_and(|v| v != actual) {
                return Err(TitleError::Stale.into());
            }
            if let Some(id) = title {
                let current: i64 =
                    sqlx::query_scalar("SELECT version FROM user_titles WHERE id=$1")
                        .bind(id)
                        .fetch_optional(&mut *tx)
                        .await?
                        .ok_or(TitleError::Missing)?;
                if expected_title.is_some_and(|v| v != current) {
                    return Err(TitleError::Stale.into());
                }
            }
            if old == title {
                return Ok(actual);
            }
            // An administrator confirming a delete must have seen the current set of holders.
            sqlx::query("UPDATE user_titles SET version=version+1 WHERE id=$1 OR id=$2")
                .bind(old)
                .bind(title)
                .execute(&mut *tx)
                .await?;
            sqlx::query_scalar(
                "UPDATE users SET title_id=$2,title_version=title_version+1
                                WHERE id=$1 RETURNING title_version",
            )
            .bind(user)
            .bind(title)
            .fetch_one(tx)
            .await?
        });
        writer.commit().await?;
        Ok(saved)
    }
}

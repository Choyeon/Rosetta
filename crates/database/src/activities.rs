//! The timeline only joins public identity fields. A like never rewrites the content.
use super::*;
use std::collections::BTreeMap;

pub type Content = BTreeMap<String, String>;
pub const KINDS: [&str; 5] = ["say", "article", "update", "notice", "link"];

#[derive(Debug, Serialize, sqlx::FromRow)]
pub struct Activity {
    pub id: i64,
    #[sqlx(try_from = "String")]
    pub content: Localized,
    #[serde(rename = "type")]
    pub kind: String,
    pub is_published: bool,
    pub likes_count: i64,
    pub created_at: String,
    pub updated_at: String,
    #[sqlx(flatten)]
    pub author: AuthorCard,
}

#[derive(Debug, Serialize)]
#[serde(transparent)]
pub struct Localized(pub Content);

impl TryFrom<String> for Localized {
    type Error = serde_json::Error;
    fn try_from(value: String) -> std::result::Result<Self, Self::Error> {
        serde_json::from_str(&value).map(Self)
    }
}

impl Localized {
    pub fn text(&self, lang: &str) -> &str {
        [lang, "zh", "en", "ja", "zh_Hant"]
            .iter()
            .filter_map(|key| self.0.get(*key))
            .find(|s| !s.is_empty())
            .map_or("", String::as_str)
    }
}

#[derive(Debug, Serialize, sqlx::FromRow)]
pub struct AuthorCard {
    #[sqlx(rename = "author_id")]
    pub id: i64,
    pub username: String,
    pub nickname: Option<String>,
}

#[derive(Default)]
pub struct Changes {
    pub content: Option<Content>,
    pub kind: Option<String>,
    pub is_published: Option<bool>,
}

pub enum Write {
    New { author_id: i64, fields: Changes },
    Edit(i64, Changes),
    Toggle(i64),
}

const READ: &str =
    "SELECT a.*, u.username, u.nickname FROM activities a JOIN users u ON u.id=a.author_id";
const FILTER: &str = " WHERE (a.is_published=$1 OR $1 IS NULL) AND (a.kind=$2 OR $2 IS NULL)";

impl Database {
    pub async fn activities(
        &self,
        published: Option<bool>,
        kind: Option<&str>,
        limit: i64,
        offset: i64,
    ) -> Result<(Vec<Activity>, i64)> {
        let count = format!("SELECT count(*) FROM activities a{FILTER}");
        let list =
            format!("{READ}{FILTER} ORDER BY a.created_at DESC,a.id DESC LIMIT $3 OFFSET $4");
        with_pool!(self, |pool| {
            let total = sqlx::query_scalar(&count)
                .bind(published)
                .bind(kind)
                .fetch_one(pool)
                .await?;
            let rows = sqlx::query_as(&list)
                .bind(published)
                .bind(kind)
                .bind(limit)
                .bind(offset)
                .fetch_all(pool)
                .await?;
            Ok((rows, total))
        })
    }

    pub async fn write_activity(&self, op: Write, now: &str) -> Result<Option<Activity>> {
        let mut writer = self.interaction_writer().await?;
        let row = with_tx!(writer, |tx| {
            let id: Option<i64> = match op {
                Write::New{author_id,fields} => {
                    let Some(content) = fields.content else { bail!("missing activity content") };
                    sqlx::query_scalar("INSERT INTO activities(author_id,content,kind,is_published,created_at,updated_at)
                        VALUES ($1,$2,$3,$4,$5,$5) RETURNING id")
                        .bind(author_id).bind(serde_json::to_string(&content)?)
                        .bind(fields.kind.as_deref().unwrap_or("say")).bind(fields.is_published.unwrap_or(true))
                        .bind(now).fetch_optional(&mut *tx).await?
                }
                Write::Edit(id,fields) => sqlx::query_scalar("UPDATE activities SET
                    content=COALESCE($1,content),kind=COALESCE($2,kind),is_published=COALESCE($3,is_published),updated_at=$4
                    WHERE id=$5 RETURNING id")
                    .bind(fields.content.as_ref().map(serde_json::to_string).transpose()?)
                    .bind(fields.kind).bind(fields.is_published).bind(now).bind(id).fetch_optional(&mut *tx).await?,
                Write::Toggle(id) => sqlx::query_scalar("UPDATE activities SET is_published=NOT is_published,updated_at=$1 WHERE id=$2 RETURNING id")
                    .bind(now).bind(id).fetch_optional(&mut *tx).await?,
            };
            let Some(id) = id else { return Ok(None) };
            sqlx::query_as(&format!("{READ} WHERE a.id=$1"))
                .bind(id)
                .fetch_one(tx)
                .await?
        });
        writer.commit().await?;
        Ok(Some(row))
    }

    pub async fn like_activity(&self, id: i64, now: &str) -> Result<bool> {
        with_pool!(self, |pool| {
            Ok(sqlx::query("UPDATE activities SET likes_count=likes_count+1,updated_at=$1 WHERE id=$2 AND is_published")
                .bind(now).bind(id).execute(pool).await?.rows_affected()==1)
        })
    }

    pub async fn delete_activity(&self, id: i64) -> Result<bool> {
        with_pool!(self, |pool| {
            Ok(sqlx::query("DELETE FROM activities WHERE id=$1")
                .bind(id)
                .execute(pool)
                .await?
                .rows_affected()
                == 1)
        })
    }
}

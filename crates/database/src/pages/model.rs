use super::*;
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use time::OffsetDateTime;

pub type Localized = BTreeMap<String, String>;

#[derive(Debug, Default, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct PageData {
    pub slug: String,
    pub title: Localized,
    pub content: Localized,
    #[serde(default = "published")]
    pub status: String,
}

fn published() -> String {
    "published".into()
}

#[derive(Debug, Default, Serialize)]
pub struct StandalonePage {
    pub id: i64,
    #[serde(flatten)]
    pub data: PageData,
    pub created_at: String,
    pub updated_at: String,
    #[serde(skip)]
    pub revision: i64,
}

#[derive(Serialize)]
pub struct PageList {
    pub items: Vec<StandalonePage>,
    pub total: i64,
    pub page: i64,
    pub page_size: i64,
    pub total_pages: i64,
}

#[derive(Debug, Serialize, sqlx::FromRow)]
pub struct DeletedPage {
    pub id: i64,
    pub page_id: i64,
    pub slug: String,
    pub deleted_at: String,
    pub expires_at: i64,
}

#[derive(Debug)]
pub enum PageWrite {
    Saved(StandalonePage),
    Occupied,
    Missing,
}

#[derive(sqlx::FromRow)]
struct Row {
    id: i64,
    slug: String,
    title: String,
    content: String,
    status: String,
    created_at: String,
    updated_at: String,
    revision: i64,
}

impl Row {
    fn decode(self) -> Result<StandalonePage> {
        Ok(StandalonePage {
            id: self.id,
            data: PageData {
                slug: self.slug,
                title: serde_json::from_str(&self.title)?,
                content: serde_json::from_str(&self.content)?,
                status: self.status,
            },
            created_at: self.created_at,
            updated_at: self.updated_at,
            revision: self.revision,
        })
    }
}

fn unix_now() -> i64 {
    OffsetDateTime::now_utc().unix_timestamp()
}

impl Database {
    pub async fn standalone_pages(
        &self,
        staff: bool,
        page: i64,
        page_size: i64,
    ) -> Result<PageList> {
        anyhow::ensure!(page > 0 && (1..=100).contains(&page_size));
        let offset = (page - 1).saturating_mul(page_size);
        let (total, rows): (i64, Vec<Row>) = with_pool!(self, |pool| {
            let mut tx = pool.begin().await?;
            let total = sqlx::query_scalar(
                "SELECT count(*) FROM standalone_pages WHERE $1 OR status='published'",
            )
            .bind(staff)
            .fetch_one(&mut *tx)
            .await?;
            let rows = sqlx::query_as(
                "SELECT * FROM standalone_pages WHERE $1 OR status='published'
                ORDER BY created_at DESC, id DESC LIMIT $2 OFFSET $3",
            )
            .bind(staff)
            .bind(page_size)
            .bind(offset)
            .fetch_all(&mut *tx)
            .await?;
            tx.commit().await?;
            (total, rows)
        });
        Ok(PageList {
            items: rows.into_iter().map(Row::decode).collect::<Result<_>>()?,
            total,
            page,
            page_size,
            total_pages: (total + page_size - 1) / page_size,
        })
    }

    pub async fn standalone_page(&self, slug: &str, staff: bool) -> Result<Option<StandalonePage>> {
        with_pool!(self, |pool| {
            sqlx::query_as::<_, Row>(
                "SELECT * FROM standalone_pages WHERE slug=$1 AND ($2 OR status='published')",
            )
            .bind(slug)
            .bind(staff)
            .fetch_optional(pool)
            .await?
            .map(Row::decode)
            .transpose()
        })
    }

    pub async fn page_by_id(&self, id: i64) -> Result<Option<StandalonePage>> {
        with_pool!(self, |pool| {
            sqlx::query_as::<_, Row>("SELECT * FROM standalone_pages WHERE id=$1")
                .bind(id)
                .fetch_optional(pool)
                .await?
                .map(Row::decode)
                .transpose()
        })
    }

    pub async fn save_page(
        &self,
        data: &PageData,
        prior: Option<(i64, i64)>,
        now: &str,
    ) -> Result<PageWrite> {
        let title = serde_json::to_string(&data.title)?;
        let content = serde_json::to_string(&data.content)?;
        let sql = if prior.is_some() {
            "UPDATE standalone_pages SET slug=$1,title=$2,content=$3,status=$4,updated_at=$5,revision=revision+1
             WHERE id=$6 AND revision=$7 RETURNING *"
        } else {
            "INSERT INTO standalone_pages(slug,title,content,status,created_at,updated_at)
             VALUES($1,$2,$3,$4,$5,$5) RETURNING *"
        };
        let result = with_pool!(self, |pool| {
            let q = sqlx::query_as::<_, Row>(sql)
                .bind(&data.slug)
                .bind(&title)
                .bind(&content)
                .bind(&data.status)
                .bind(now);
            let q = if let Some((id, version)) = prior {
                q.bind(id).bind(version)
            } else {
                q
            };
            q.fetch_optional(pool).await
        });
        match result {
            Ok(Some(row)) => Ok(PageWrite::Saved(row.decode()?)),
            Ok(None) => Ok(PageWrite::Missing),
            Err(sqlx::Error::Database(e)) if e.is_unique_violation() => Ok(PageWrite::Occupied),
            Err(e) => Err(e.into()),
        }
    }

    // DELETE RETURNING takes the exact snapshot removed by this transaction.
    pub async fn trash_page(&self, id: i64, actor: i64, now: &str) -> Result<Option<i64>> {
        let mut writer = self.writer().await?;
        let trash_id = with_tx!(writer, |tx| {
            let Some(row) =
                sqlx::query_as::<_, Row>("DELETE FROM standalone_pages WHERE id=$1 RETURNING *")
                    .bind(id)
                    .fetch_optional(&mut *tx)
                    .await?
            else {
                return Ok(None);
            };
            sqlx::query_scalar("INSERT INTO page_trash(page_id,slug,title,content,status,deleted_by_id,deleted_at,expires_at)
                VALUES($1,$2,$3,$4,$5,$6,$7,$8) RETURNING id")
                .bind(id).bind(row.slug).bind(row.title).bind(row.content).bind(row.status)
                .bind(actor).bind(now).bind(unix_now()+30*86400).fetch_one(tx).await?
        });
        writer.commit().await?;
        Ok(Some(trash_id))
    }

    pub async fn deleted_pages(&self, limit: i64, offset: i64) -> Result<Vec<DeletedPage>> {
        with_pool!(self, |pool| {
            Ok(sqlx::query_as(
                "SELECT id,page_id,slug,deleted_at,expires_at FROM page_trash
                WHERE expires_at > $1 ORDER BY id DESC LIMIT $2 OFFSET $3",
            )
            .bind(unix_now())
            .bind(limit)
            .bind(offset)
            .fetch_all(pool)
            .await?)
        })
    }

    pub async fn prune_page_trash(&self) -> Result<()> {
        with_pool!(self, |pool| {
            sqlx::query("DELETE FROM page_trash WHERE expires_at <= $1")
                .bind(unix_now())
                .execute(pool)
                .await?;
        });
        Ok(())
    }

    pub async fn restore_page(&self, trash_id: i64, now: &str) -> Result<PageWrite> {
        let mut writer = self.writer().await?;
        let row = with_tx!(writer, |tx| {
            let snapshot: Option<(String,String,String,String)> = sqlx::query_as(
                "DELETE FROM page_trash WHERE id=$1 AND expires_at>$2 RETURNING slug,title,content,status")
                .bind(trash_id).bind(unix_now()).fetch_optional(&mut *tx).await?;
            let Some((slug, title, content, status)) = snapshot else {
                return Ok(PageWrite::Missing);
            };
            sqlx::query_as::<_, Row>(
                "INSERT INTO standalone_pages(slug,title,content,status,created_at,updated_at)
                VALUES($1,$2,$3,$4,$5,$5) ON CONFLICT(slug) DO NOTHING RETURNING *",
            )
            .bind(slug)
            .bind(title)
            .bind(content)
            .bind(status)
            .bind(now)
            .fetch_optional(tx)
            .await?
        });
        // Dropping the uncommitted writer puts a conflicting snapshot back in the bin.
        let Some(row) = row else {
            return Ok(PageWrite::Occupied);
        };
        let page = row.decode()?;
        writer.commit().await?;
        Ok(PageWrite::Saved(page))
    }
}

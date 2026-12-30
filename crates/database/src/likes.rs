//! The live association is the sole source of both personal state and totals.
use super::{Backend, Database, ReadingTarget, RecommendedPost, User, adjacent, terms};
use anyhow::{Result, ensure};
use sqlx::{FromRow, Row};

pub(super) const COUNT: &str = "(SELECT COUNT(*) FROM post_likes l WHERE l.post_id=b.id)";
pub(super) const STATE: &str = "SELECT COUNT(*) AS likes_count,
    COUNT(CASE WHEN user_id=$2 THEN 1 END)>0 AS liked FROM post_likes WHERE post_id=$1";

#[derive(Debug, PartialEq, Eq, FromRow, serde::Serialize)]
pub struct LikeState {
    pub liked: bool,
    pub likes_count: i64,
}

#[derive(Clone, Copy)]
pub enum LikeAction {
    Toggle,
    /// Native forms express intent so a repeated submission cannot reverse it.
    Set(bool),
}

pub struct LikedPage {
    pub items: Vec<RecommendedPost>,
    pub total: i64,
    pub total_pages: i64,
}

impl Database {
    /// Serialize on the publication, even when this user's pair doesn't exist.
    /// The next statement sees the preceding writer's commit at READ COMMITTED.
    pub async fn change_like(
        &self,
        reader: &User,
        target: ReadingTarget<'_>,
        action: LikeAction,
    ) -> Result<Option<LikeState>> {
        let Some((mut writer, id)) = self.lock_interaction(reader, target).await? else {
            return Ok(None);
        };
        let state = with_tx!(writer, |tx| {
            let insert = match action {
                LikeAction::Set(true) => true,
                _ => {
                    let removed =
                        sqlx::query("DELETE FROM post_likes WHERE post_id=$1 AND user_id=$2")
                            .bind(id)
                            .bind(reader.id)
                            .execute(&mut *tx)
                            .await?
                            .rows_affected();
                    removed == 0 && matches!(action, LikeAction::Toggle)
                }
            };
            if insert {
                sqlx::query(
                    "INSERT INTO post_likes(post_id,user_id) VALUES($1,$2)
                    ON CONFLICT(post_id,user_id) DO NOTHING",
                )
                .bind(id)
                .bind(reader.id)
                .execute(&mut *tx)
                .await?;
            }
            sqlx::query_as(STATE)
                .bind(id)
                .bind(reader.id)
                .fetch_one(&mut *tx)
                .await?
        });
        writer.commit().await?;
        Ok(Some(state))
    }

    /// The preview stores publication time, not a separate creation time.
    /// Count only currently visible rows, even on pages beyond the end.
    pub async fn liked_posts(&self, reader: &User, page: i64, size: i64) -> Result<LikedPage> {
        ensure!(
            page > 0 && (1..=100).contains(&size),
            "invalid likes window"
        );
        let (_, published) = self.ranking_times();
        let comments = crate::comments::public_count();
        let sql = format!(
            "WITH visible AS (
                SELECT b.id,b.published_at {}
                JOIN post_likes a ON a.post_id=b.id JOIN users u ON u.id=a.user_id
                WHERE u.id=$1 AND u.session_version=$2 AND u.is_active AND NOT u.is_banned AND {}
             ), selected AS (
                SELECT id FROM visible ORDER BY published_at DESC,id DESC LIMIT $3 OFFSET $4
             )
             SELECT totals.n,b.id,b.slug,b.title,b.excerpt AS body,b.views,b.word_count,
                    b.generation,b.withdrawn,b.is_pinned,{published} AS published_at,{COUNT} AS likes_count,{comments} AS comments_count
             FROM (SELECT COUNT(*) AS n FROM visible) totals
             LEFT JOIN selected p ON TRUE LEFT JOIN posts b ON b.id=p.id
             ORDER BY b.published_at DESC,b.id DESC",
            self.article_source(), adjacent::VISIBLE
        );
        with_pool!(self, |pool| {
            let mut tx = pool.begin_with(self.read_snapshot()).await?;
            let rows = sqlx::query(&sql)
                .bind(reader.id)
                .bind(reader.session_version)
                .bind(size)
                .bind((page - 1).saturating_mul(size))
                .fetch_all(&mut *tx)
                .await?;
            let mut total = 0;
            let mut items = Vec::with_capacity(rows.len());
            for row in rows {
                total = row.try_get("n")?;
                if row.try_get::<Option<i64>, _>("id")?.is_some() {
                    items.push(RecommendedPost::from_row(&row)?);
                }
            }
            if !items.is_empty() {
                terms::attach_terms!(&mut *tx, items.iter_mut().map(|row| &mut row.post));
            }
            tx.commit().await?;
            Ok(LikedPage {
                items,
                total,
                total_pages: total / size + i64::from(total % size != 0),
            })
        })
    }
}

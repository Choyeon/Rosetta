//! Only approved contributions to currently readable articles belong in an
//! author's public archive. Keep totals and page rows in one statement.
use super::*;
use crate::Author;

#[derive(Serialize)]
pub struct Contribution {
    pub id: i64,
    pub content: String,
    pub created_at: String,
    pub post: ContributionPost,
}

#[derive(Serialize)]
pub struct ContributionPost {
    pub id: i64,
    pub slug: String,
    pub title: String,
}

impl Database {
    fn contributions(&self) -> String {
        format!(
            "{} JOIN comments c ON c.post_id=b.id WHERE c.user_id=$1 AND {PUBLIC} AND {}",
            self.article_source(),
            adjacent::VISIBLE
        )
    }

    pub async fn author_comments(
        &self,
        author: &Author,
        page: i64,
        size: i64,
    ) -> Result<CommentPage<Contribution>> {
        let start = offset(page, size)?;
        ensure!(size <= 50, "invalid author comment size");
        if !author.comments_visible() {
            return Ok(CommentPage::new(vec![], 0, page, size));
        }
        let sql=format!("WITH matches AS (SELECT c.id,c.created_at {}),
                selected AS (SELECT id FROM matches ORDER BY created_at DESC,id DESC LIMIT $2 OFFSET $3)
                SELECT totals.n,c.id,c.created_at,substr(c.content,1,201) AS excerpt,b.id AS post_id,b.slug,b.title
                FROM (SELECT COUNT(*) AS n FROM matches) totals LEFT JOIN selected s ON TRUE
                LEFT JOIN comments c ON c.id=s.id LEFT JOIN posts b ON b.id=c.post_id
                ORDER BY c.created_at DESC,c.id DESC",self.contributions());
        with_pool!(self, |pool| {
            let rows = sqlx::query(&sql)
                .bind(author.id)
                .bind(size)
                .bind(start)
                .fetch_all(pool)
                .await?;
            let mut total = 0;
            let mut items = Vec::with_capacity(rows.len());
            for row in rows {
                total = row.try_get("n")?;
                let Some(id) = row.try_get("id")? else {
                    continue;
                };
                let mut content: String = row.try_get("excerpt")?;
                if let Some((end, _)) = content.char_indices().nth(200) {
                    content.truncate(end);
                    content.push_str("...");
                }
                items.push(Contribution {
                    id,
                    content,
                    created_at: row.try_get("created_at")?,
                    post: ContributionPost {
                        id: row.try_get("post_id")?,
                        slug: row.try_get("slug")?,
                        title: row.try_get("title")?,
                    },
                });
            }
            Ok(CommentPage::new(items, total, page, size))
        })
    }

    pub async fn author_engagement(&self, author: &Author) -> Result<(i64, i64)> {
        let comments =
            author.privileged || (author.privacy.show_stats && author.comments_visible());
        let posts = author.stats_visible();
        if !comments && !posts {
            return Ok((0, 0));
        }
        let sql=format!("SELECT (SELECT COUNT(*) {} AND $2),
            (SELECT COUNT(*) {} JOIN post_likes l ON l.post_id=b.id WHERE b.author_id=$1 AND {} AND $3)",
            self.contributions(),self.article_source(),adjacent::VISIBLE);
        with_pool!(self, |pool| {
            Ok(sqlx::query_as(&sql)
                .bind(author.id)
                .bind(comments)
                .bind(posts)
                .fetch_one(pool)
                .await?)
        })
    }
}

//! Small administrative operations. No external index, shell or network access.
use super::{Backend, Database, series::public_clock};
use anyhow::Result;
use serde::Serialize;

#[derive(sqlx::FromRow, Serialize)]
pub struct SearchStats {
    pub total_posts: i64,
    pub total_categories: i64,
    pub posts_without_excerpt: i64,
    pub posts_without_slug: i64,
    pub posts_without_tags: i64,
    pub avg_slug_length: f64,
    pub avg_excerpt_length: f64,
}

#[derive(Serialize, sqlx::FromRow)]
pub struct Totals {
    total_posts: i64,
    total_published: i64,
    total_drafts: i64,
    total_comments: i64,
    total_pending_comments: i64,
    total_users: i64,
    total_comments_today: i64,
}

#[derive(Serialize, sqlx::FromRow)]
pub struct Article {
    id: i64,
    title: String,
    views: i64,
    comments_count: i64,
}

#[derive(Serialize, sqlx::FromRow)]
pub struct Commenter {
    name: String,
    comments_count: i64,
    #[sqlx(skip)]
    avatar: Option<String>,
    #[sqlx(skip)]
    resolved_avatar_url: Option<String>,
    #[sqlx(skip)]
    title: Option<String>,
}

pub struct Dashboard {
    pub totals: Totals,
    pub articles: Vec<Article>,
    pub commenters: Vec<Commenter>,
    pub daily: Vec<(String, String, i64)>,
    pub db_ms: f64,
}

impl Database {
    /// Soft deletion retains article ownership. Clear even recycled comments
    /// so that restoring one cannot resurrect the old account association.
    pub async fn disable_and_detach(&self, id: i64, version: i64) -> Result<bool> {
        let mut writer = self.interaction_writer().await?;
        with_tx!(writer, |tx| {
            let changed = sqlx::query(
                "UPDATE users SET is_active=FALSE,is_banned=TRUE,
                version=version+1,session_version=session_version+1
                WHERE id=$1 AND id<>1 AND role<>'super_admin' AND version=$2",
            )
            .bind(id)
            .bind(version)
            .execute(&mut *tx)
            .await?
            .rows_affected();
            if changed != 1 {
                return Ok(false);
            }
            for sql in [
                "UPDATE comments SET user_id=NULL,version=version+1 WHERE user_id=$1",
                "UPDATE comment_trash SET user_id=NULL,version=version+1 WHERE user_id=$1",
                "UPDATE guestbook_entries SET user_id=NULL WHERE user_id=$1",
            ] {
                sqlx::query(sql).bind(id).execute(&mut *tx).await?;
            }
        });
        writer.commit().await?;
        Ok(true)
    }

    pub async fn search_stats(&self) -> Result<SearchStats> {
        let sql="SELECT count(*) AS total_posts,
            (SELECT count(*) FROM terms WHERE kind='category') AS total_categories,
            count(*) FILTER (WHERE excerpt='') AS posts_without_excerpt,
            count(*) FILTER (WHERE slug='') AS posts_without_slug,
            count(*) FILTER (WHERE NOT EXISTS (SELECT 1 FROM post_terms t WHERE t.post_slug=posts.slug AND t.kind='tag')) AS posts_without_tags,
            coalesce(avg(CAST(length(slug) AS DOUBLE PRECISION)),0.0) AS avg_slug_length,
            coalesce(avg(CAST(length(excerpt) AS DOUBLE PRECISION)),0.0) AS avg_excerpt_length FROM posts";
        with_pool!(self, |pool| {
            Ok(sqlx::query_as(sql).fetch_one(pool).await?)
        })
    }

    /// The Rust schema enforces a nonempty unique slug. Only excerpts
    /// can be missing. Read one bounded batch at a time in a single transaction.
    pub async fn fill_sqlite_excerpts(&self) -> Result<(usize, usize)> {
        let Backend::Sqlite(pool) = &self.0 else {
            anyhow::bail!("SQLite only")
        };
        let mut tx = pool.begin_with("BEGIN IMMEDIATE").await?;
        let (mut scanned, mut filled, mut after) = (0, 0, 0i64);
        loop {
            let batch = sqlx::query_as::<_, (i64, String)>(
                "SELECT id,body FROM posts WHERE excerpt='' AND id>$1 ORDER BY id LIMIT 8",
            )
            .bind(after)
            .fetch_all(&mut *tx)
            .await?;
            if batch.is_empty() {
                break;
            }
            for (id, body) in batch {
                after = id;
                scanned += 1;
                let text = plain_excerpt(&body);
                if !text.is_empty() {
                    sqlx::query("UPDATE posts SET excerpt=$1 WHERE id=$2 AND excerpt=''")
                        .bind(text)
                        .bind(id)
                        .execute(&mut *tx)
                        .await?;
                    filled += 1;
                }
            }
        }
        tx.commit().await?;
        Ok((scanned, filled))
    }

    pub async fn dashboard(&self, first: &str, today: &str) -> Result<Dashboard> {
        let summary=format!("SELECT count(*) AS total_posts,
            count(*) FILTER(WHERE NOT p.withdrawn AND p.published_at<=clock.cutoff) AS total_published,
            count(*) FILTER(WHERE p.id IS NULL OR p.withdrawn) AS total_drafts,
            (SELECT count(*) FROM comments) AS total_comments,
            (SELECT count(*) FROM comments WHERE status='pending') AS total_pending_comments,
            (SELECT count(*) FROM users) AS total_users,
            (SELECT count(*) FROM comments WHERE substr(created_at,1,10)=$1) AS total_comments_today
            FROM post_keys k LEFT JOIN posts p ON p.slug=k.slug CROSS JOIN {}",public_clock(self));
        with_pool!(self, |pool| {
            let mut tx = pool.begin().await?;
            let start = std::time::Instant::now();
            sqlx::query("SELECT 1").execute(&mut *tx).await?;
            let db_ms = start.elapsed().as_secs_f64() * 1000.0;
            let totals = sqlx::query_as(&summary)
                .bind(today)
                .fetch_one(&mut *tx)
                .await?;
            let articles = sqlx::query_as(
                "SELECT k.id,p.title,p.views,
                (SELECT count(*) FROM comments WHERE post_id=p.id) AS comments_count
                FROM posts p JOIN post_keys k ON k.slug=p.slug ORDER BY p.views DESC,k.id LIMIT 5",
            )
            .fetch_all(&mut *tx)
            .await?;
            let commenters = sqlx::query_as(
                "SELECT coalesce(nullif(u.nickname,''),u.username) AS name,
                count(*) AS comments_count FROM comments c JOIN users u ON c.user_id=u.id
                GROUP BY u.id,u.nickname,u.username ORDER BY comments_count DESC,u.id LIMIT 5",
            )
            .fetch_all(&mut *tx)
            .await?;
            let daily=sqlx::query_as("SELECT kind,day,count(*) FROM (
                SELECT 'users' AS kind,substr(created_at,1,10) AS day FROM users WHERE created_at>=$1
                UNION ALL SELECT 'comments',substr(created_at,1,10) FROM comments WHERE created_at>=$1
                UNION ALL SELECT 'posts',substr(created_at,1,10) FROM post_keys WHERE created_at>=$1
                ) AS events WHERE day BETWEEN $1 AND $2 GROUP BY kind,day")
                .bind(first).bind(today).fetch_all(&mut *tx).await?;
            tx.commit().await?;
            Ok(Dashboard {
                totals,
                articles,
                commenters,
                daily,
                db_ms,
            })
        })
    }
}

fn plain_excerpt(body: &str) -> String {
    let mut chars = Vec::with_capacity(200);
    let mut space = false;
    for c in body.chars() {
        if c.is_whitespace() || c.is_control() || "#*\u{60}>[]()!_-|<".contains(c) {
            space = !chars.is_empty();
            continue;
        }
        if space {
            if chars.len() == 199 {
                break;
            }
            chars.push(' ');
            space = false;
        }
        chars.push(c);
        if chars.len() == 200 {
            break;
        }
    }
    chars.into_iter().collect()
}

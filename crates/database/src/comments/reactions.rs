//! A reaction belongs to one reader, one comment number and one exact string.
use super::{Backend, Database, User, adjacent, history};
use anyhow::Result;
use serde::Serialize;
use sqlx::{FromRow, Row};
use time::OffsetDateTime;

#[derive(Debug, Serialize, FromRow, PartialEq, Eq)]
pub struct Reaction {
    pub id: i64,
    pub comment_id: i64,
    pub user_id: i64,
    pub emoji: String,
    pub created_at: String,
}

#[derive(Debug, Serialize, PartialEq, Eq)]
pub struct Summary {
    pub emoji: String,
    pub count: i64,
    pub reacted: bool,
}

#[derive(Debug, Serialize, PartialEq, Eq)]
pub struct Totals {
    pub comment_id: i64,
    pub reactions: Vec<Summary>,
    pub total: i64,
}

// The picker offers six shortcuts. The API also accepts short text. Keep
// grapheme sequences intact and reject values that cannot round-trip as a
// visible label and a URL segment.
pub fn valid_emoji(emoji: &str) -> bool {
    !emoji.trim().is_empty()
        && !matches!(emoji, "." | "..")
        && emoji.chars().count() <= 20
        && !emoji
            .chars()
            .any(|c| c.is_control() || matches!(c, '<' | '>'))
}

/// API visibility follows the article, independently of comment moderation.
/// A discussion form is narrower: only approved entries in that publication.
#[derive(Clone, Copy)]
pub enum Surface<'a> {
    Api,
    Discussion { slug: &'a str, generation: i64 },
}

impl Database {
    pub(super) fn readable_comment_source(&self) -> String {
        format!(
            "{} JOIN comments c ON c.post_id=b.id
             LEFT JOIN users v ON v.id=$2 AND v.session_version=$3 AND v.is_active AND NOT v.is_banned
             WHERE c.id=$1 AND ({} OR b.author_id=v.id OR v.role IN ('admin','super_admin'))",
            self.article_source(), adjacent::VISIBLE
        )
    }

    /// The left join yields one null group for a visible comment with no
    /// reactions. A missing or inaccessible comment produces no groups.
    pub async fn comment_reactions(
        &self,
        id: i64,
        reader: Option<&User>,
    ) -> Result<Option<Totals>> {
        let sql = format!(
            "WITH target AS (SELECT c.id, v.id AS viewer {})
             SELECT r.emoji, COUNT(r.id) AS n,
                    COUNT(CASE WHEN r.user_id=t.viewer THEN 1 END)>0 AS reacted
             FROM target t LEFT JOIN comment_reactions r ON r.comment_id=t.id
             GROUP BY r.emoji ORDER BY r.emoji",
            self.readable_comment_source()
        );
        with_pool!(self, |pool| {
            let rows = sqlx::query(&sql)
                .bind(id)
                .bind(reader.map(|u| u.id))
                .bind(reader.map(|u| u.session_version))
                .fetch_all(pool)
                .await?;
            if rows.is_empty() {
                return Ok(None);
            }
            let mut reactions = Vec::with_capacity(rows.len());
            let mut total = 0;
            for row in rows {
                if let Some(emoji) = row.try_get("emoji")? {
                    let count: i64 = row.try_get("n")?;
                    total += count;
                    reactions.push(Summary {
                        emoji,
                        count,
                        reacted: row.try_get("reacted")?,
                    });
                }
            }
            Ok(Some(Totals {
                comment_id: id,
                reactions,
                total,
            }))
        })
    }

    /// Lock publication and target before insertion. A concurrent recycle
    /// either moves this row too or prevents insertion. A duplicate returns
    /// the original receipt, even across independent connections.
    pub async fn add_comment_reaction(
        &self,
        id: i64,
        reader: &User,
        emoji: &str,
        surface: Surface<'_>,
    ) -> Result<Option<Reaction>> {
        anyhow::ensure!(valid_emoji(emoji), "invalid reaction label");
        let lock = match self.0 {
            Backend::Sqlite(_) => "",
            Backend::Postgres(_) => "FOR SHARE OF b,c",
        };
        let (slug, generation) = match surface {
            Surface::Api => (None, None),
            Surface::Discussion { slug, generation } => (Some(slug), Some(generation)),
        };
        let sql = format!(
            "INSERT INTO comment_reactions(comment_id,user_id,emoji,created_at)
             SELECT c.id,v.id,$4,$5 {} AND v.id IS NOT NULL
               AND (CAST($6 AS TEXT) IS NULL OR
                    (b.slug=$6 AND b.generation=$7 AND c.status='approved' AND {})) {lock}
             ON CONFLICT(comment_id,user_id,emoji) DO UPDATE SET emoji=excluded.emoji
             RETURNING id,comment_id,user_id,emoji,created_at",
            self.readable_comment_source(),
            adjacent::VISIBLE
        );
        with_pool!(self, |pool| {
            Ok(sqlx::query_as(&sql)
                .bind(id)
                .bind(reader.id)
                .bind(reader.session_version)
                .bind(emoji)
                .bind(history::timestamp(OffsetDateTime::now_utc())?)
                .bind(slug)
                .bind(generation)
                .fetch_optional(pool)
                .await?)
        })
    }

    /// Withdrawal and recycling must not revoke a reader's ability to
    /// retract their own reaction. Neither operation reassigns a comment ID.
    pub async fn remove_comment_reaction(
        &self,
        id: i64,
        reader: &User,
        emoji: &str,
    ) -> Result<bool> {
        if !valid_emoji(emoji) {
            return Ok(false);
        }
        with_pool!(self, |pool| {
            Ok(sqlx::query(
                "DELETE FROM comment_reactions
                 WHERE (comment_id=$1 OR archived_comment_id=$1) AND user_id=$2 AND emoji=$3
                 AND EXISTS(SELECT 1 FROM users WHERE id=$2 AND session_version=$4 AND is_active AND NOT is_banned)"
            ).bind(id).bind(reader.id).bind(emoji).bind(reader.session_version)
                .execute(pool).await?.rows_affected() == 1)
        })
    }
}

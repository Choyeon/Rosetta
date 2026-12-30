//! Each tree or page, including its totals, is one SQL snapshot.
use std::collections::HashMap;

use super::{Backend, Comment, CommentPage, Database, ReadingTarget, User, adjacent, offset};
use anyhow::{Result, ensure};
use sqlx::{FromRow, Row};

// Reload the viewer in the statement. A stale session loses both the broader
// view and private form versions. Never infer ownership from a public byline.
const VIEWER: &str = "LEFT JOIN users v ON v.id=$5 AND v.session_version=$6
                       AND v.is_active AND NOT v.is_banned";
const AUDIENCE: &str = "b.id, v.id AS viewer,
    (v.id=b.author_id OR v.role IN ('admin','super_admin')) AS privileged";
const VISIBLE: &str = "(c.status='approved' OR ($7 AND (a.privileged OR
    (c.user_id=a.viewer AND c.status IN ('pending','rejected')))))";
const DISPLAY: &str =
    "c.id,c.post_id,c.parent_id,c.likes_count,c.content,c.status,c.created_at,c.is_pinned,
    CASE WHEN c.user_id=a.viewer THEN c.version END AS own_version,
    c.author_website,c.guest_network IS NOT NULL AS is_guest,
    CASE WHEN c.guest_network IS NOT NULL OR (u.is_active AND NOT u.is_banned AND COALESCE(p.public_profile,TRUE)
        AND COALESCE(p.show_comments,TRUE)) THEN c.author_name ELSE '' END AS author_name";
const BYLINE: &str = "LEFT JOIN users u ON u.id=c.user_id
    LEFT JOIN user_preferences p ON p.user_id=c.user_id";

pub(super) fn article_key(target: ReadingTarget<'_>) -> &'static str {
    match target {
        ReadingTarget::Id(_) => "b.id=$1",
        ReadingTarget::Slug(..) => "b.slug=$1",
    }
}

impl Database {
    /// All approved roots and their complete public replies. A visible article
    /// with no comments is distinct from an unavailable article for HTML.
    pub async fn public_comment_tree(
        &self,
        target: ReadingTarget<'_>,
    ) -> Result<Option<Vec<Comment>>> {
        let sql = format!(
            "WITH article AS (
                 SELECT b.id,CAST(NULL AS BIGINT) AS viewer {}
                 WHERE {} AND {} AND (CAST($2 AS BIGINT) IS NULL OR b.generation=$2)
             )
             SELECT {DISPLAY} FROM article a
             LEFT JOIN comments c ON c.post_id=a.id AND c.status='approved'
             {BYLINE} ORDER BY c.is_pinned DESC,c.created_at DESC,c.id DESC",
            self.article_source(),
            article_key(target),
            adjacent::VISIBLE
        );
        with_pool!(self, |pool| {
            let query = sqlx::query(&sql);
            let query = match target {
                ReadingTarget::Id(id) => query.bind(id).bind(None::<i64>),
                ReadingTarget::Slug(slug, generation) => query.bind(slug).bind(generation),
            };
            let rows = query.fetch_all(pool).await?;
            if rows.is_empty() {
                return Ok(None);
            }
            // Both levels share the SQL order. A reply may precede its root.
            // Attach only to roots returned for this publication: an approved
            // reply to a hidden root must never become a standalone comment.
            let mut roots = Vec::new();
            let mut children: HashMap<i64, Vec<Comment>> = HashMap::new();
            for row in rows {
                if row.try_get::<Option<i64>, _>("id")?.is_none() {
                    continue;
                }
                let item = Comment::from_row(&row)?;
                if let Some(parent) = item.parent_id {
                    children.entry(parent).or_default().push(item);
                } else {
                    roots.push(item);
                }
            }
            for root in &mut roots {
                if let Some(replies) = children.remove(&root.id) {
                    root.reply_total = i64::try_from(replies.len())?;
                    root.replies = replies;
                }
            }
            Ok(Some(roots))
        })
    }

    pub async fn approved_comments(
        &self,
        target: ReadingTarget<'_>,
        page: i64,
        size: i64,
    ) -> Result<Option<CommentPage<Comment>>> {
        self.discussion_comments(target, page, size, None).await
    }

    pub async fn discussion_comments(
        &self,
        target: ReadingTarget<'_>,
        page: i64,
        size: i64,
        viewer: Option<&User>,
    ) -> Result<Option<CommentPage<Comment>>> {
        self.root_comments(target, page, size, viewer, false).await
    }

    pub async fn root_comments(
        &self,
        target: ReadingTarget<'_>,
        page: i64,
        size: i64,
        viewer: Option<&User>,
        include_unapproved: bool,
    ) -> Result<Option<CommentPage<Comment>>> {
        let start = offset(page, size)?;
        let anchor = article_key(target);
        // Rank only IDs for the selected roots. Join text and private display
        // preferences after trimming each partition to its first three rows.
        let sql = format!(
            "WITH article AS (SELECT {AUDIENCE} {} {VIEWER}
                 WHERE {anchor} AND {} AND (CAST($2 AS BIGINT) IS NULL OR b.generation=$2)),
             roots AS (
                 SELECT c.id,c.is_pinned,c.created_at FROM article a JOIN comments c ON c.post_id=a.id
                 WHERE c.parent_id IS NULL AND {VISIBLE}
             ), selected AS (
                 SELECT * FROM roots ORDER BY is_pinned DESC,created_at DESC,id DESC LIMIT $3 OFFSET $4
             ), ranked AS (
                 SELECT c.id,c.parent_id,COUNT(*) OVER(PARTITION BY c.parent_id) AS replies,
                        ROW_NUMBER() OVER(PARTITION BY c.parent_id ORDER BY c.created_at,c.id) AS pos
                 FROM selected r JOIN comments c ON c.parent_id=r.id
                 JOIN article a ON a.id=c.post_id WHERE {VISIBLE}
             ), entries AS (
                 SELECT id AS root,id,0 AS replies,0 AS pos FROM selected
                 UNION ALL SELECT parent_id,id,replies,pos FROM ranked WHERE pos<=3
             )
             SELECT (SELECT COUNT(*) FROM roots) AS n,e.replies,{DISPLAY}
             FROM article a LEFT JOIN selected r ON TRUE LEFT JOIN entries e ON e.root=r.id
             LEFT JOIN comments c ON c.id=e.id {BYLINE}
             ORDER BY r.is_pinned DESC,r.created_at DESC,r.id DESC,e.pos",
            self.article_source(), adjacent::VISIBLE
        );
        with_pool!(self, |pool| {
            let query = sqlx::query(&sql);
            let query = match target {
                ReadingTarget::Id(id) => query.bind(id).bind(None::<i64>),
                ReadingTarget::Slug(slug, generation) => query.bind(slug).bind(generation),
            };
            let rows = query
                .bind(size)
                .bind(start)
                .bind(viewer.map(|u| u.id))
                .bind(viewer.map(|u| u.session_version))
                .bind(include_unapproved)
                .fetch_all(pool)
                .await?;
            let Some(first) = rows.first() else {
                return Ok(None);
            };
            let total = first.try_get("n")?;
            let mut items: Vec<Comment> = Vec::new();
            for row in rows {
                if row.try_get::<Option<i64>, _>("id")?.is_none() {
                    continue;
                }
                let entry = Comment::from_row(&row)?;
                if let Some(parent) = entry.parent_id {
                    let root = items
                        .last_mut()
                        .ok_or_else(|| anyhow::anyhow!("missing preview root"))?;
                    ensure!(root.id == parent, "invalid preview parent");
                    root.reply_total = row.try_get("replies")?;
                    root.replies.push(entry);
                } else {
                    items.push(entry);
                }
            }
            Ok(Some(CommentPage::new(items, total, page, size)))
        })
    }

    /// The standalone API scopes visibility to each reply, even when its
    /// parent is moderated. It must never return the parent's text.
    pub async fn comment_replies(
        &self,
        id: i64,
        page: i64,
        size: i64,
        viewer: Option<&User>,
    ) -> Result<CommentPage<Comment>> {
        let (_, replies) = self.thread(id, page, size, viewer, None).await?;
        Ok(replies)
    }

    /// The public discussion requires an approved root on this exact article.
    pub async fn discussion_thread(
        &self,
        slug: &str,
        id: i64,
        page: i64,
        size: i64,
        viewer: Option<&User>,
    ) -> Result<Option<(Comment, CommentPage<Comment>)>> {
        let (root, replies) = self.thread(id, page, size, viewer, Some(slug)).await?;
        Ok(root.map(|r| (r, replies)))
    }

    async fn thread(
        &self,
        id: i64,
        page: i64,
        size: i64,
        viewer: Option<&User>,
        slug: Option<&str>,
    ) -> Result<(Option<Comment>, CommentPage<Comment>)> {
        let start = offset(page, size)?;
        let sql = format!(
            "WITH article AS (SELECT {AUDIENCE},r.id AS root {} {VIEWER}
                 JOIN comments r ON r.post_id=b.id AND r.id=$1 AND r.parent_id IS NULL
                 WHERE {} AND (CAST($2 AS TEXT) IS NULL OR (b.slug=$2 AND r.status='approved'))),
             matching AS (
                 SELECT c.id,c.created_at FROM article a
                 JOIN comments c ON c.parent_id=a.root AND c.post_id=a.id WHERE {VISIBLE}
             ), selected AS (
                 SELECT id FROM matching ORDER BY created_at,id LIMIT $3 OFFSET $4
             ), entries AS (
                 SELECT root AS id FROM article WHERE CAST($2 AS TEXT) IS NOT NULL
                 UNION ALL SELECT id FROM selected
             )
             SELECT (SELECT COUNT(*) FROM matching) AS n,{DISPLAY}
             FROM article a LEFT JOIN entries e ON TRUE LEFT JOIN comments c ON c.id=e.id
             {BYLINE} ORDER BY c.created_at,c.id",
            self.article_source(),
            adjacent::VISIBLE
        );
        with_pool!(self, |pool| {
            let rows = sqlx::query(&sql)
                .bind(id)
                .bind(slug)
                .bind(size)
                .bind(start)
                .bind(viewer.map(|u| u.id))
                .bind(viewer.map(|u| u.session_version))
                .bind(slug.is_none())
                .fetch_all(pool)
                .await?;
            let mut root = None;
            let mut items = Vec::new();
            let mut total = 0;
            for row in rows {
                total = row.try_get("n")?;
                if row.try_get::<Option<i64>, _>("id")?.is_none() {
                    continue;
                }
                let mut item = Comment::from_row(&row)?;
                if item.id == id {
                    item.reply_total = total;
                    root = Some(item);
                } else {
                    items.push(item);
                }
            }
            Ok((root, CommentPage::new(items, total, page, size)))
        })
    }
}

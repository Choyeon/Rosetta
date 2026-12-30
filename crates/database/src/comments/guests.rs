//! Keep the publication locked from the access check through the rate check
//! and insert. Never use a NULL user id alone to identify a guest.
use super::*;
use std::net::IpAddr;
use time::{Duration, OffsetDateTime};

pub struct Guest<'a> {
    pub name: &'a str,
    pub ip: IpAddr,
    pub email: Option<&'a str>,
    pub website: Option<&'a str>,
    pub qq: Option<&'a str>,
    pub github: Option<&'a str>,
    pub avatar_source: &'a str,
}

fn network(ip: IpAddr) -> String {
    match ip.to_canonical() {
        IpAddr::V4(ip) => {
            let [a, b, _, _] = ip.octets();
            format!("{a}.{b}.x.x")
        }
        IpAddr::V6(ip) => {
            let [a, b, c, d, ..] = ip.segments();
            format!("{a:x}:{b:x}:{c:x}:{d:x}::")
        }
    }
}

pub struct CommentWriter<'a> {
    writer: crate::Writer<'a>,
    post_id: i64,
    member: Option<i64>,
    pub generation: i64,
    allowed: bool,
}

impl Database {
    pub async fn comment_writer(
        &self,
        reader: Option<&User>,
        target: ReadingTarget<'_>,
    ) -> Result<Option<CommentWriter<'_>>> {
        let (mut writer, post_id) = if let Some(reader) = reader {
            let Some(pair) = self.lock_interaction(reader, target).await? else {
                return Ok(None);
            };
            pair
        } else {
            let mut writer = self.interaction_writer().await?;
            let lock = match self.0 {
                Backend::Sqlite(_) => "",
                Backend::Postgres(_) => "FOR UPDATE OF b",
            };
            let sql = format!(
                "SELECT b.id {} WHERE {} AND {} AND (CAST($2 AS BIGINT) IS NULL OR b.generation=$2) {lock}",
                self.article_source(),
                threads::article_key(target),
                adjacent::VISIBLE
            );
            let id = with_tx!(writer, |tx| {
                let query = sqlx::query_scalar(&sql);
                match target {
                    ReadingTarget::Slug(slug, generation) => query.bind(slug).bind(generation),
                    ReadingTarget::Id(id) => query.bind(id).bind(None::<i64>),
                }
                .fetch_optional(tx)
                .await?
            });
            let Some(id) = id else { return Ok(None) };
            (writer, id)
        };
        let (generation, allowed) = with_tx!(writer, |tx| {
            sqlx::query_as("SELECT generation,allow_comments FROM posts WHERE id=$1")
                .bind(post_id)
                .fetch_one(tx)
                .await?
        });
        Ok(Some(CommentWriter {
            writer,
            post_id,
            member: reader.map(|u| u.id),
            generation,
            allowed,
        }))
    }

    pub async fn set_comments_allowed(
        &self,
        actor: &User,
        slug: &str,
        generation: i64,
        allow: bool,
    ) -> Result<bool> {
        let Some(mut writer) = self.review_writer(actor).await? else {
            return Ok(false);
        };
        let updated = with_tx!(writer, |tx| {
            sqlx::query("UPDATE posts SET allow_comments=$1 WHERE slug=$2 AND generation=$3 AND NOT withdrawn")
                .bind(allow).bind(slug).bind(generation).execute(tx).await?.rows_affected()
        });
        writer.commit().await?;
        Ok(updated == 1)
    }
}

impl CommentWriter<'_> {
    pub fn allowed(&self) -> bool {
        self.allowed
    }
    pub async fn submit(
        self,
        guest: Option<Guest<'_>>,
        parent_id: Option<i64>,
        content: &str,
        review: Review,
    ) -> Result<CommentWrite> {
        let Self {
            mut writer,
            post_id,
            member,
            allowed,
            ..
        } = self;
        if !allowed {
            return Ok(CommentWrite::Closed);
        }
        if !valid_content(content)
            || parent_id.is_some_and(|id| id <= 0)
            || guest.is_some() == member.is_some()
        {
            return Ok(CommentWrite::Invalid);
        }
        let guest = guest.as_ref();
        if let Some(g) = guest
            && (!(2..=30).contains(&g.name.trim().chars().count())
                || g.name.contains(['<', '>'])
                || g.name.chars().any(char::is_control)
                || !matches!(
                    g.avatar_source,
                    "auto" | "custom" | "github" | "qq" | "gravatar"
                ))
        {
            return Ok(CommentWrite::Invalid);
        }
        if let Some(parent) = parent_id {
            // The publication is locked already. Hold the root until insertion
            // so recycling either promotes this reply or precedes validation.
            let lock = match writer.db.0 {
                Backend::Sqlite(_) => "",
                Backend::Postgres(_) => "FOR SHARE OF c",
            };
            let sql = format!(
                "SELECT c.post_id,c.parent_id {} JOIN comments c ON c.post_id=b.id
                 WHERE c.id=$1 AND {} {lock}",
                writer.db.article_source(),
                adjacent::VISIBLE
            );
            let row = with_tx!(writer, |tx| {
                sqlx::query_as::<_, (i64, Option<i64>)>(&sql)
                    .bind(parent)
                    .fetch_optional(tx)
                    .await?
            });
            let Some((article, ancestor)) = row else {
                return Ok(CommentWrite::ParentMissing);
            };
            if article != post_id {
                return Ok(CommentWrite::WrongPost);
            }
            if ancestor.is_some() {
                return Ok(CommentWrite::TooDeep);
            }
        }
        let now = OffsetDateTime::now_utc();
        let cutoff = history::timestamp(now - Duration::seconds(30))?;
        let status = match review {
            Review::Automatic => "approved",
            Review::Required => "pending",
            Review::Rejected => "rejected",
        };
        let mask = guest.map(|g| network(g.ip));
        // Include independent snapshots, so deleting cannot reset the clock.
        let recent = if guest.is_some() {
            "guest_network=$8"
        } else {
            "user_id=$1"
        };
        let sql=format!("INSERT INTO comments(user_id,post_id,author_name,content,status,created_at,parent_id,
                        guest_network,author_website,author_email,qq,github,avatar_source)
             SELECT $1,$2,COALESCE($3,(SELECT substr(COALESCE(NULLIF(nickname,''),username),1,30) FROM users WHERE id=$1)),
                    $4,$5,$6,$7,$8,$9,$10,$11,$12,$13
             WHERE NOT EXISTS (SELECT 1 FROM comments WHERE {recent} AND post_id=$2 AND created_at>=$14)
             AND NOT EXISTS (SELECT 1 FROM comment_trash WHERE {recent} AND post_id=$2 AND created_at>=$14)
             RETURNING id,post_id,parent_id,likes_count,author_name,author_website,guest_network IS NOT NULL AS is_guest,
                       is_pinned,content,status,created_at,NULL AS own_version");
        let row = with_tx!(writer, |tx| {
            sqlx::query_as::<_, Comment>(&sql)
                .bind(member)
                .bind(post_id)
                .bind(guest.map(|g| g.name.trim()))
                .bind(content.trim())
                .bind(status)
                .bind(history::timestamp(now)?)
                .bind(parent_id)
                .bind(&mask)
                .bind(guest.and_then(|g| g.website))
                .bind(guest.and_then(|g| g.email))
                .bind(guest.and_then(|g| g.qq))
                .bind(guest.and_then(|g| g.github))
                .bind(guest.map(|g| g.avatar_source))
                .bind(&cutoff)
                .fetch_optional(tx)
                .await?
        });
        if let Some(comment) = &row {
            writer.route_notifications(comment.id).await?;
        }
        writer.commit().await?;
        Ok(row
            .map(Box::new)
            .map_or(CommentWrite::TooFrequent, CommentWrite::Created))
    }
}

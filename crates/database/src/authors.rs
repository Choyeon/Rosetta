//! Only author-facing columns cross this boundary. Read visibility and contact
//! details in one snapshot, without a cache or an account-detail serializer.
use super::{
    AdjacentPosts, Backend, Database, Post, PostLink, SeriesBrief, User, adjacent, series, terms,
};
use super::{
    ProfileImage, is_local_avatar,
    profile_images::{ACTIVE_AVATAR, ACTIVE_COVER},
};
use anyhow::{Result, ensure};
use serde::Serialize;
use sqlx::{FromRow, Row};

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, FromRow)]
pub struct Privacy {
    pub public_profile: bool,
    pub show_email: bool,
    pub show_posts: bool,
    pub show_comments: bool,
    pub show_stats: bool,
    pub show_social_links: bool,
}

impl Default for Privacy {
    fn default() -> Self {
        Self {
            public_profile: true,
            show_email: false,
            show_posts: true,
            show_comments: true,
            show_stats: true,
            show_social_links: true,
        }
    }
}

/// Version zero represents an absent row. Preference saves never touch account
/// or login versions, so the two forms can be edited independently.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, FromRow)]
pub struct Preferences {
    pub version: i64,
    #[sqlx(flatten)]
    #[serde(flatten)]
    pub privacy: Privacy,
    pub theme: String,
    pub notify_by_email: bool,
}

impl Default for Preferences {
    fn default() -> Self {
        Self {
            version: 0,
            privacy: Privacy::default(),
            theme: "light".into(),
            notify_by_email: true,
        }
    }
}

pub enum AuthorKey<'a> {
    Id(i64),
    Username(&'a str),
}

#[derive(Serialize)]
pub struct Author {
    pub id: i64,
    pub username: String,
    pub nickname: Option<String>,
    pub bio: Option<String>,
    pub created_at: Option<String>,
    pub email: Option<String>,
    pub website: Option<String>,
    pub github: Option<String>,
    // Never project raw profile addresses. Cover and resolved avatar come from owned rows.
    pub avatar: Option<String>,
    pub cover_image: Option<String>,
    pub avatar_source: Option<String>,
    pub resolved_avatar_url: Option<String>,
    pub title: Option<super::TitleBadge>,
    #[serde(skip)]
    pub title_version: i64,
    #[serde(skip)]
    pub privacy: Privacy,
    #[serde(skip)]
    pub privileged: bool,
    #[serde(skip)]
    pub can_message: bool,
}

impl Author {
    pub fn comments_visible(&self) -> bool {
        self.privileged || self.privacy.show_comments
    }

    pub fn posts_visible(&self) -> bool {
        self.privileged || self.privacy.show_posts
    }

    pub fn stats_visible(&self) -> bool {
        self.privileged || (self.privacy.show_stats && self.privacy.show_posts)
    }
}

#[derive(Serialize, FromRow)]
pub struct AuthorCard {
    pub id: i64,
    pub username: String,
    pub nickname: Option<String>,
    pub bio: Option<String>,
    pub post_count: Option<i64>,
    pub last_published_at: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub resolved_avatar_url: Option<String>,
    #[sqlx(skip)]
    pub title: Option<super::TitleBadge>,
}

/// A byline is always a visitor view. It cannot hold a profile or contact links.
#[derive(Debug, PartialEq, Eq, Hash, Serialize)]
pub struct PostAuthor {
    pub id: i64,
    pub username: String,
    pub nickname: Option<String>,
    pub created_at: Option<String>,
    /// Legacy clients expect the key, but must never receive the raw address.
    pub avatar: (),
    pub resolved_avatar_url: Option<String>,
    pub title: Option<super::TitleBadge>,
}

/// Read before every detail cache lookup. Only the public projection and
/// article identity affect equality, not account or preference versions.
#[derive(Debug, PartialEq, Eq, Hash)]
pub struct ArticleHead {
    pub allow_comments: bool,
    pub likes_count: i64,
    pub generation: i64,
    pub published_at: String,
    pub(super) revision: Option<i64>,
    pub author: Option<PostAuthor>,
    pub adjacent: AdjacentPosts,
    pub series: Option<Box<SeriesBrief>>,
}

/// Personal flags are intentionally separate from the public cache key.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct ReaderState {
    pub liked: bool,
    pub favorited: bool,
}

/// Published content and its visitor-visible byline from one read snapshot.
pub struct NumberedPost {
    pub allow_comments: bool,
    pub likes_count: i64,
    pub post: Post,
    pub excerpt: String,
    pub author: Option<PostAuthor>,
}

// All projections use the same five badge fields from the privacy-filtered row.
macro_rules! badge {
    ($row:expr) => {
        if $row.try_get::<Option<i64>, _>("badge_id")?.is_some() {
            Some(super::titles::BadgeRow::from_row($row)?.decode()?)
        } else {
            None
        }
    };
}

pub(super) const PUBLIC_BYLINE: &str = "LEFT JOIN user_preferences p ON p.user_id=b.author_id
    LEFT JOIN users u ON u.id=b.author_id AND u.is_active AND NOT u.is_banned
        AND COALESCE(p.public_profile,TRUE)";

macro_rules! byline {
    ($row:ident) => {
        if let Some(id) = $row.try_get::<Option<i64>, _>("id")? {
            Some(PostAuthor {
                id,
                username: $row.try_get("username")?,
                nickname: $row.try_get("nickname")?,
                created_at: $row.try_get("created_at")?,
                avatar: (),
                resolved_avatar_url: $row
                    .try_get::<Option<String>, _>("resolved_avatar_url")?
                    .filter(|path| is_local_avatar(path)),
                title: badge!(&$row),
            })
        } else {
            None
        }
    };
}

impl Database {
    pub async fn preferences(&self, id: i64) -> Result<Preferences> {
        with_pool!(self, |pool| {
            Ok(
                sqlx::query_as("SELECT * FROM user_preferences WHERE user_id=$1")
                    .bind(id)
                    .fetch_optional(pool)
                    .await?
                    .unwrap_or_default(),
            )
        })
    }

    /// Insert only on the first write. Neither a stale insert nor a stale update
    /// can replace a more recent choice, even if two devices both saw defaults.
    pub async fn save_preferences(
        &self,
        id: i64,
        next: &Preferences,
    ) -> Result<Option<Preferences>> {
        let sql = if next.version == 0 {
            "INSERT INTO user_preferences(user_id,public_profile,show_email,show_posts,
             show_comments,show_stats,show_social_links,theme,notify_by_email,version)
             VALUES ($1,$2,$3,$4,$5,$6,$7,$8,$9,CAST($10 AS BIGINT)+1)
             ON CONFLICT(user_id) DO NOTHING RETURNING *"
        } else {
            "UPDATE user_preferences SET public_profile=$2,show_email=$3,show_posts=$4,
             show_comments=$5,show_stats=$6,show_social_links=$7,theme=$8,notify_by_email=$9,
             version=version+1 WHERE user_id=$1 AND version=$10 RETURNING *"
        };
        let p = next.privacy;
        with_pool!(self, |pool| {
            Ok(sqlx::query_as(sql)
                .bind(id)
                .bind(p.public_profile)
                .bind(p.show_email)
                .bind(p.show_posts)
                .bind(p.show_comments)
                .bind(p.show_stats)
                .bind(p.show_social_links)
                .bind(&next.theme)
                .bind(next.notify_by_email)
                .bind(next.version)
                .fetch_optional(pool)
                .await?)
        })
    }

    /// Both identifiers use exactly the same privacy decision. The caller
    /// supplies a freshly authenticated viewer, never a role from the request.
    pub async fn author(
        &self,
        key: AuthorKey<'_>,
        viewer: Option<&User>,
    ) -> Result<Option<Author>> {
        let predicate = match key {
            AuthorKey::Id(_) => "u.id=$1",
            AuthorKey::Username(_) => "u.username=$1",
        };
        let sql = format!(
            "SELECT u.id,u.username,u.nickname,u.bio,u.created_at,u.email,u.website,u.github,
                    u.is_active,u.is_banned,p.user_id,p.public_profile,p.show_email,p.show_posts,
                    p.show_comments,p.show_stats,p.show_social_links,u.title_version,
                    a.url AS resolved_avatar_url,c.url AS cover_image,t.id AS badge_id,t.name,t.color,t.icon,t.description
             FROM users u LEFT JOIN user_preferences p ON p.user_id=u.id
             LEFT JOIN user_avatars a ON {ACTIVE_AVATAR}
             LEFT JOIN user_covers c ON {ACTIVE_COVER}
             LEFT JOIN user_titles t ON t.id=u.title_id WHERE {predicate}"
        );
        with_pool!(self, |pool| {
            let query = sqlx::query(&sql);
            let query = match key {
                AuthorKey::Id(id) => query.bind(id),
                AuthorKey::Username(name) => query.bind(name),
            };
            let Some(row) = query.fetch_optional(pool).await? else {
                return Ok(None);
            };
            let id = row.try_get("id")?;
            let privacy = if row.try_get::<Option<i64>, _>("user_id")?.is_some() {
                Privacy::from_row(&row)?
            } else {
                Privacy::default()
            };
            let privileged = viewer.is_some_and(|v| v.enabled() && (v.id == id || v.role.staff()));
            if !privileged
                && (!privacy.public_profile
                    || !row.try_get::<bool, _>("is_active")?
                    || row.try_get::<bool, _>("is_banned")?)
            {
                return Ok(None);
            }
            let links = privileged || privacy.show_social_links;
            Ok(Some(Author {
                id,
                username: row.try_get("username")?,
                nickname: row.try_get("nickname")?,
                bio: row.try_get("bio")?,
                created_at: row.try_get("created_at")?,
                email: if privileged || privacy.show_email {
                    row.try_get("email")?
                } else {
                    Some("***".into())
                },
                website: if links { row.try_get("website")? } else { None },
                github: if links { row.try_get("github")? } else { None },
                avatar: None,
                cover_image: row
                    .try_get::<Option<String>, _>("cover_image")?
                    .filter(|path| ProfileImage::Cover.matches(path)),
                avatar_source: None,
                resolved_avatar_url: row
                    .try_get::<Option<String>, _>("resolved_avatar_url")?
                    .filter(|path| is_local_avatar(path)),
                title: badge!(&row),
                title_version: row.try_get("title_version")?,
                privacy,
                privileged,
                can_message: viewer.is_some_and(|v| v.enabled() && v.id != id)
                    && privacy.public_profile
                    && row.try_get::<bool, _>("is_active")?
                    && !row.try_get::<bool, _>("is_banned")?,
            }))
        })
    }

    /// A missing row means the article is offline. A hidden author only
    /// nulls the byline. show_posts controls the author's archive, not attribution.
    pub async fn article_head(&self, slug: &str) -> Result<Option<ArticleHead>> {
        Ok(self
            .read_article_head(slug, false, None)
            .await?
            .map(|x| x.0))
    }

    /// Include the two navigation links in the same snapshot as the byline
    /// for HTML. JSON details do not render them or pay for the extra seeks.
    pub async fn article_page_head(&self, slug: &str) -> Result<Option<ArticleHead>> {
        Ok(self.read_article_head(slug, true, None).await?.map(|x| x.0))
    }

    /// Personal state never enters the public representation cache key.
    pub async fn article_for_reader(
        &self,
        slug: &str,
        reader: &User,
    ) -> Result<Option<(ArticleHead, ReaderState)>> {
        self.read_article_head(slug, true, Some(reader)).await
    }

    fn article_query(
        &self,
        fields: impl std::fmt::Display,
        joins: impl std::fmt::Display,
        key: &str,
    ) -> String {
        // Use the same displayed timestamp as post_select! in the cache key.
        let published = match self.0 {
            Backend::Sqlite(_) => "b.published_at",
            Backend::Postgres(_) => {
                "to_char(b.published_at AT TIME ZONE 'UTC','YYYY-MM-DD HH24:MI:SS')"
            }
        };
        let likes = super::likes::COUNT;
        format!(
            "SELECT {fields},{likes} AS likes_count,b.allow_comments,b.generation,{published} AS published_at,u.id,u.username,u.nickname,u.created_at,
                    a.url AS resolved_avatar_url,t.id AS badge_id,t.name,t.color,t.icon,t.description
             {} {joins}
             {PUBLIC_BYLINE}
             LEFT JOIN user_avatars a ON {ACTIVE_AVATAR}
             LEFT JOIN user_titles t ON t.id=u.title_id
             WHERE {key}=$1 AND {}",
            self.article_source(), adjacent::VISIBLE
        )
    }

    async fn read_article_head(
        &self,
        slug: &str,
        links: bool,
        reader: Option<&User>,
    ) -> Result<Option<(ArticleHead, ReaderState)>> {
        let (fields, joins) = if links {
            (adjacent::FIELDS, adjacent::JOINS)
        } else {
            ("", "")
        };
        let flags = if reader.is_some() {
            "EXISTS(SELECT 1 FROM post_likes l WHERE l.post_id=b.id AND l.user_id=r.id) AS liked,
             EXISTS(SELECT 1 FROM favorites f WHERE f.post_id=b.id AND f.user_id=r.id) AS favorited"
        } else {
            "FALSE AS liked, FALSE AS favorited"
        };
        let viewer = if reader.is_some() {
            "JOIN users r ON r.id=$2 AND r.session_version=$3 AND r.is_active AND NOT r.is_banned"
        } else {
            ""
        };
        let comma = if links { "," } else { "" };
        let brief = series::BRIEF_FIELDS;
        let chapters = series::brief_join(self);
        let sql = self.article_query(
            format_args!("{fields}{comma}k.revision,{flags},{brief}"),
            format_args!("{joins} {viewer} {chapters} LEFT JOIN post_keys k ON k.slug=b.slug"),
            "b.slug",
        );
        with_pool!(self, |pool| {
            let mut query = sqlx::query(&sql).bind(slug);
            if let Some(user) = reader {
                query = query.bind(user.id).bind(user.session_version);
            }
            let Some(row) = query.fetch_optional(pool).await? else {
                return Ok(None);
            };
            let series = if let Some(id) = row.try_get("book_id")? {
                let link = |slug: &str, title: &str| -> Result<Option<PostLink>> {
                    Ok(match row.try_get(slug)? {
                        Some(slug) => Some(PostLink {
                            slug,
                            title: row.try_get(title)?,
                        }),
                        None => None,
                    })
                };
                Some(Box::new(SeriesBrief {
                    id,
                    slug: row.try_get("book_slug")?,
                    title: row.try_get("book_title")?,
                    title_en: row.try_get("title_en")?,
                    title_ja: row.try_get("title_ja")?,
                    title_zh_hant: row.try_get("title_zh_hant")?,
                    post_count: row.try_get("chapter_count")?,
                    position: row.try_get("chapter_position")?,
                    prev: link("prior_slug", "prior_title")?,
                    next: link("following_slug", "following_title")?,
                }))
            } else {
                None
            };
            Ok(Some((
                ArticleHead {
                    series,
                    allow_comments: row.try_get("allow_comments")?,
                    likes_count: row.try_get("likes_count")?,
                    generation: row.try_get("generation")?,
                    published_at: row.try_get("published_at")?,
                    revision: row.try_get("revision")?,
                    author: byline!(row),
                    adjacent: if links {
                        adjacent::LinkRow::from_row(&row)?.into()
                    } else {
                        AdjacentPosts::default()
                    },
                },
                ReaderState {
                    liked: row.try_get("liked")?,
                    favorited: row.try_get("favorited")?,
                },
            )))
        })
    }

    /// Resolve only the current public row. Row numbers may be reused after trashing.
    pub async fn article_slug_by_id(&self, id: i64) -> Result<Option<String>> {
        let sql = format!(
            "SELECT b.slug {} WHERE b.id=$1 AND {}",
            self.article_source(),
            adjacent::VISIBLE
        );
        with_pool!(self, |pool| {
            Ok(sqlx::query_scalar(&sql)
                .bind(id)
                .fetch_optional(pool)
                .await?)
        })
    }

    /// Never resolve to a slug first and then read outside the snapshot. Both
    /// the row number and the slug can be reassigned between those reads.
    pub async fn article_by_id(&self, id: i64) -> Result<Option<NumberedPost>> {
        let sql = self.article_query(
            "b.slug,b.title,b.body,b.excerpt,b.word_count,b.withdrawn,b.is_pinned",
            "",
            "b.id",
        );
        let terms_sql = format!(
            "{} WHERE a.post_slug=$1 ORDER BY a.kind,a.term_slug",
            terms::ASSIGNMENTS
        );
        with_pool!(self, |pool| {
            let mut tx = pool.begin_with(self.read_snapshot()).await?;
            let row = sqlx::query(&sql).bind(id).fetch_optional(&mut *tx).await?;
            let result = if let Some(row) = row {
                let mut post = Post::from_row(&row)?;
                let assignments = sqlx::query_as::<_, terms::Assignment>(&terms_sql)
                    .bind(&post.slug)
                    .fetch_all(&mut *tx)
                    .await?;
                for assignment in assignments {
                    assignment.attach(&mut post.category, &mut post.tags);
                }
                Some(NumberedPost {
                    allow_comments: row.try_get("allow_comments")?,
                    likes_count: row.try_get("likes_count")?,
                    post,
                    excerpt: row.try_get("excerpt")?,
                    author: byline!(row),
                })
            } else {
                None
            };
            tx.commit().await?;
            Ok(result)
        })
    }

    /// Directory membership is always public, even when the viewer is staff.
    /// Apply visibility before counting, sorting or slicing the result.
    pub async fn authors(&self, limit: i64, offset: i64) -> Result<(Vec<AuthorCard>, i64)> {
        ensure!(limit > 0 && offset >= 0, "invalid author window");
        let latest = match self.0 {
            Backend::Sqlite(_) => "latest",
            Backend::Postgres(_) => "to_char(latest AT TIME ZONE 'UTC','YYYY-MM-DD HH24:MI:SS')",
        };
        let sql = format!(
            "WITH live AS (
                SELECT author_id,COUNT(*) AS n,MAX(published_at) AS latest
                FROM posts WHERE NOT withdrawn GROUP BY author_id
             ), visible AS (
                SELECT u.id,u.username,u.nickname,u.bio,u.title_id,{latest} AS last_published_at,
                       a.url AS resolved_avatar_url,
                       CASE WHEN COALESCE(p.show_stats,TRUE) THEN n END AS post_count
                FROM live JOIN users u ON u.id=live.author_id
                LEFT JOIN user_avatars a ON {ACTIVE_AVATAR}
                LEFT JOIN user_preferences p ON p.user_id=u.id
                WHERE u.is_active AND NOT u.is_banned AND COALESCE(p.public_profile,TRUE)
                  AND COALESCE(p.show_posts,TRUE)
             )
             SELECT totals.total,page.*,t.id AS badge_id,t.name,t.color,t.icon,t.description
             FROM (SELECT COUNT(*) AS total FROM visible) totals
             LEFT JOIN (SELECT * FROM visible ORDER BY post_count DESC NULLS LAST,username,id
                        LIMIT $1 OFFSET $2) page ON TRUE
             LEFT JOIN user_titles t ON page.title_id=t.id
             ORDER BY page.post_count DESC NULLS LAST,page.username,page.id"
        );
        with_pool!(self, |pool| {
            let rows = sqlx::query(&sql)
                .bind(limit)
                .bind(offset)
                .fetch_all(pool)
                .await?;
            let mut items = Vec::with_capacity(rows.len());
            let mut total = 0;
            for row in &rows {
                total = row.try_get("total")?;
                if row.try_get::<Option<i64>, _>("id")?.is_some() {
                    let mut card = AuthorCard::from_row(row)?;
                    card.resolved_avatar_url = card
                        .resolved_avatar_url
                        .filter(|path| is_local_avatar(path));
                    card.title = badge!(row);
                    items.push(card);
                }
            }
            Ok((items, total))
        })
    }
}

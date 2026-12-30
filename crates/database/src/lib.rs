//! Storage for fresh Rosetta installations on SQLite and PostgreSQL.

use std::time::Duration;

use anyhow::{Result, bail, ensure};
use serde::Serialize;
use sqlx::postgres::PgPoolOptions;
use sqlx::sqlite::{SqliteConnectOptions, SqlitePoolOptions};
use sqlx::{PgPool, QueryBuilder, SqlitePool};

#[derive(Clone)]
pub struct Database(Backend);

mod public_reads;
pub use public_reads::{PublicReadClock, PublicRevision, PublicSnapshot};

#[derive(Clone)]
enum Backend {
    Sqlite(SqlitePool),
    Postgres(PgPool),
}

#[derive(Clone, Debug, Serialize, sqlx::FromRow)]
pub struct Post {
    pub slug: String,
    pub title: String,
    /// Full text for detail reads, a stored excerpt for lists and empty for sitemaps.
    pub body: String,
    /// UTC, formatted as YYYY-MM-DD HH:MM:SS on both backends.
    pub published_at: String,
    pub word_count: i64,
    /// Part of the private edit token. Never expose the shared clock in public JSON.
    #[serde(skip)]
    pub generation: i64,
    #[serde(skip)]
    pub withdrawn: bool,
    pub is_pinned: bool,
    #[sqlx(skip)]
    pub category: Option<Term>,
    #[sqlx(skip)]
    pub tags: Vec<Term>,
    #[sqlx(default)]
    #[serde(skip)]
    pub series_id: Option<i64>,
    #[sqlx(default)]
    #[serde(skip)]
    pub series_order: i64,
}

// Normalize the PostgreSQL timestamp in the projection only. Order on the
// original timestamp so both engines can use the posts_latest index.
macro_rules! post_select {
    ($db:expr, $body:literal, $suffix:literal) => {
        match &$db.0 {
            Backend::Sqlite(_) => concat!(
                "SELECT slug, title, ", $body, " AS body, word_count, generation, withdrawn, is_pinned, series_id, CASE WHEN series_id IS NULL THEN 0 ELSE series_order END AS series_order, published_at FROM posts ", $suffix
            ),
            Backend::Postgres(_) => concat!(
                "SELECT slug, title, ", $body, " AS body, word_count, generation, withdrawn, is_pinned, series_id, CASE WHEN series_id IS NULL THEN 0 ELSE series_order END AS series_order, ",
                "to_char(published_at AT TIME ZONE 'UTC', 'YYYY-MM-DD HH24:MI:SS') AS published_at ",
                "FROM posts ", $suffix
            ),
        }
    };
}

// Count and page queries must apply the same author and taxonomy restrictions.
macro_rules! post_filters {
    ($sql:ident, $author:expr, $category:expr, $tag:expr) => {
        if let Some(id) = $author {
            $sql.push("AND author_id = ").push_bind(id).push(" ");
        }
        for (kind, filter) in [(Kind::Category, $category), (Kind::Tag, $tag)] {
            if let Some(slug) = filter {
                $sql.push("AND posts.slug IN (SELECT post_slug FROM post_terms WHERE kind = ")
                    .push_bind(kind.key())
                    .push(" AND term_slug = ")
                    .push_bind(slug)
                    .push(") ");
            }
        }
    };
}

// Both drivers support $1 placeholders. Keep concrete pool types at the call site.
macro_rules! with_pool {
    ($db:expr, |$pool:ident| $body:block) => {
        match &$db.0 {
            Backend::Sqlite($pool) => $body,
            Backend::Postgres($pool) => $body,
        }
    };
}

pub mod calendar;
macro_rules! with_tx {
    ($writer:expr, |$tx:ident| $body:block) => {
        match $writer.connection() {
            crate::writer::Connection::Lite($tx) => $body,
            crate::writer::Connection::Pg($tx) => $body,
        }
    };
}

pub mod batch;
mod writer;
use writer::Writer;
mod adjacent;
pub mod admin_small;
pub use adjacent::{AdjacentPosts, PostLink};
pub mod activities;
pub mod announcements;
mod authors;
mod avatars;
pub mod content_types;
pub mod friend_links;
pub mod guestbook;
pub mod navigation;
pub mod oobe;
pub mod pages;
pub mod plugins;
mod profile_images;
pub mod search_placeholders;
pub mod sponsors;
pub mod themes;
pub mod voting;
pub mod webhooks;
pub use avatars::{avatar_path, is_local_avatar};
pub use profile_images::{ProfileImage, SavedImages};
mod comments;
pub use comments::{
    AccountStats, Comment, CommentPage, CommentWrite, CommentWriter, Contribution,
    ContributionPost, Guest, MyComment, Review,
};
pub use comments::{moderation, reactions, reports};
mod drafts;
mod folders;
pub use folders::{FavoriteFolder, Filing, FolderEdit, FolderUpdate};
mod favorites;
pub use favorites::{
    Favorite, FavoriteAction, FavoriteChange, FavoriteEdit, FavoritePage, FavoriteRecord,
};
pub mod gallery;
pub mod hero;
mod history;
pub use history::{HistoryEntry, HistoryPage, ReadingTarget};
mod hot;
pub use hot::{HotList, HotPost};
pub mod import_export;
mod likes;
pub use likes::{LikeAction, LikeState, LikedPage};
mod media;
pub use media::{MediaBlob, MediaPage, MediaRecord, MediaStats, MediaTypeStat, NewMedia};
pub mod messages;
pub mod migration_sample;
mod migrations;
mod my_posts;
pub mod notifications;
mod seo;
mod series;
mod site_stats;
mod sitemap;
pub use my_posts::{MyPost, MyPostStatus, MyPosts};
pub use seo::{SeoArticle, SeoScore, SeoScores};
pub use series::{Series, SeriesBrief, SeriesChapter, SeriesCount, SeriesInput, SeriesSuggestion};
pub use site_stats::SiteStats;
pub use sitemap::SitemapCheck;
mod recommended;
pub use recommended::{
    HomeRanking, RecommendationAudience, RecommendationList, RecommendationRequest,
    RecommendedPost, Selection as HomeSelection, heat_score,
};
mod users;
pub use authors::{
    ArticleHead, Author, AuthorCard, AuthorKey, NumberedPost, PostAuthor, Preferences, Privacy,
    ReaderState,
};
pub use users::{ProfileConflict, Role, User, UserFilter, UserProfile};
mod revisions;
mod schedule;
pub use schedule::ScheduledDraft;
mod similar;
pub use similar::{Candidate, SimilarRow};
mod terms;
mod titles;
pub use titles::{Title, TitleBadge, TitleError, TitleFields, TitleText};
mod trash;

pub use drafts::{DraftInput, DraftSummary, StoredDraft};
pub use revisions::{Revision, RevisionSummary};
pub use terms::{Kind, Term, TermCount, UnknownTerm};
pub use trash::{OriginalPostMissing, Restored, SlugOccupied, TrashEntry, TrashKind};

enum Write<'a> {
    New(i64),
    FromDraft(i64, Option<&'a str>),
    Update(Option<i64>),
}

/// Missing placement keeps the previous selection. A placement without an id clears it.
#[derive(Clone, Copy, Default)]
pub struct SeriesPlacement {
    pub id: Option<i64>,
    pub order: i64,
}

#[derive(Clone, Copy, Default)]
pub struct PostSelection<'a> {
    pub category: Option<&'a str>,
    pub tags: Option<&'a [String]>,
    pub series: Option<SeriesPlacement>,
}

impl Database {
    fn read_snapshot(&self) -> &'static str {
        match self.0 {
            Backend::Sqlite(_) => "BEGIN",
            Backend::Postgres(_) => "BEGIN ISOLATION LEVEL REPEATABLE READ READ ONLY",
        }
    }

    pub fn engine(&self) -> &'static str {
        match self.0 {
            Backend::Sqlite(_) => "SQLite",
            Backend::Postgres(_) => "PostgreSQL",
        }
    }

    /// Bootstrap an empty database or open this application's existing schema.
    /// Reject legacy installations before running any DDL.
    pub async fn connect(url: &str) -> Result<Self> {
        Self::open(url, false).await
    }

    /// Open an installed site without creating a new SQLite file or bootstrapping
    /// an empty database when a production mount or configuration is missing.
    pub async fn connect_installed(url: &str) -> Result<Self> {
        Self::open(url, true).await
    }

    async fn open(url: &str, require_install: bool) -> Result<Self> {
        if let Some(path) = url.strip_prefix("sqlite:") {
            ensure!(!path.trim_matches('/').is_empty(), "missing SQLite path");
            let memory = path.contains(":memory:") || url.contains("mode=memory");
            let options = url
                .parse::<SqliteConnectOptions>()?
                .create_if_missing(!require_install)
                .foreign_keys(true)
                .busy_timeout(Duration::from_secs(5));
            let mut builder = SqlitePoolOptions::new();
            if memory {
                builder = builder
                    .max_connections(1)
                    .idle_timeout(None)
                    .max_lifetime(None);
            } else {
                builder = builder.max_connections(8);
            }
            let pool = builder.connect_with(options).await?;
            let db = Self(Backend::Sqlite(pool));
            db.initialize(require_install).await?;
            if !memory && let Backend::Sqlite(pool) = &db.0 {
                sqlx::query("PRAGMA journal_mode = WAL")
                    .execute(pool)
                    .await?;
            }
            Ok(db)
        } else if url.starts_with("postgres://") || url.starts_with("postgresql://") {
            let pool = PgPoolOptions::new()
                .max_connections(16)
                .connect(url)
                .await?;
            let db = Self(Backend::Postgres(pool));
            db.initialize(require_install).await?;
            Ok(db)
        } else {
            bail!("expected an explicit SQLite or PostgreSQL database URL")
        }
    }

    pub async fn site_name(&self) -> Result<Option<String>> {
        with_pool!(self, |pool| {
            Ok(sqlx::query_scalar("SELECT name FROM site WHERE id = 1")
                .fetch_optional(pool)
                .await?)
        })
    }

    /// A singleton primary key elects one installer even across processes.
    pub async fn install(
        &self,
        site_name: &str,
        username: &str,
        password_hash: &str,
    ) -> Result<()> {
        ensure!(
            !site_name.trim().is_empty()
                && !username.trim().is_empty()
                && !password_hash.trim().is_empty(),
            "empty installation field"
        );
        with_pool!(self, |pool| {
            let mut tx = pool.begin().await?;
            sqlx::query("INSERT INTO site (id, name) VALUES (1, $1)")
                .bind(site_name)
                .execute(&mut *tx)
                .await?;
            sqlx::query(&format!("INSERT INTO users (id, username, password_hash, role, created_at) VALUES (1, $1, $2, 'super_admin', {})", self.joined_at_sql()))
                .bind(username)
                .bind(password_hash)
                .execute(&mut *tx)
                .await?;
            tx.commit().await?;
            Ok(())
        })
    }

    pub async fn password_hash(&self, username: &str) -> Result<Option<String>> {
        with_pool!(self, |pool| {
            Ok(
                sqlx::query_scalar("SELECT password_hash FROM users WHERE username = $1")
                    .bind(username)
                    .fetch_optional(pool)
                    .await?,
            )
        })
    }

    /// Return false for an existing slug without overwriting the original.
    pub async fn publish(&self, slug: &str, title: &str, body: &str) -> Result<bool> {
        self.publish_with_terms(slug, title, body, None, None).await
    }

    /// Publish the post and all its selected terms in a single transaction.
    pub async fn publish_with_terms(
        &self,
        slug: &str,
        title: &str,
        body: &str,
        category: Option<&str>,
        tags: Option<&[String]>,
    ) -> Result<bool> {
        self.publish_as(1, slug, title, body, category, tags).await
    }

    pub async fn publish_as(
        &self,
        author: i64,
        slug: &str,
        title: &str,
        body: &str,
        category: Option<&str>,
        tags: Option<&[String]>,
    ) -> Result<bool> {
        self.save_article(
            Some(author),
            slug,
            title,
            body,
            PostSelection {
                category,
                tags,
                series: None,
            },
        )
        .await
    }

    /// Keep the original publication date and slug. Return false if absent.
    pub async fn update(&self, slug: &str, title: &str, body: &str) -> Result<bool> {
        self.update_with_terms(slug, title, body, None, None).await
    }

    /// Omit either selection to retain it, or send an empty string / empty slice to clear it.
    pub async fn update_with_terms(
        &self,
        slug: &str,
        title: &str,
        body: &str,
        category: Option<&str>,
        tags: Option<&[String]>,
    ) -> Result<bool> {
        self.save_article(
            None,
            slug,
            title,
            body,
            PostSelection {
                category,
                tags,
                series: None,
            },
        )
        .await
    }

    /// Set new_author on creation only. An edit cannot transfer authorship.
    pub async fn save_article(
        &self,
        new_author: Option<i64>,
        slug: &str,
        title: &str,
        body: &str,
        selection: PostSelection<'_>,
    ) -> Result<bool> {
        let action = new_author.map_or(Write::Update(None), Write::New);
        self.write_post(action, slug, title, body, selection).await
    }

    async fn write_post(
        &self,
        operation: Write<'_>,
        slug: &str,
        title: &str,
        body: &str,
        selection: PostSelection<'_>,
    ) -> Result<bool> {
        let mut writer = self.writer().await?;
        let result = writer
            .write_post(operation, slug, title, body, selection)
            .await?;
        if result {
            writer.commit().await?;
        }
        Ok(result)
    }

    /// Move a live post and its working copy to the trash.
    pub async fn delete(&self, slug: &str) -> Result<bool> {
        if self.post_title(slug).await?.is_none() {
            return Ok(false);
        }
        Ok(self
            .trash_post(slug, self.draft_version(slug).await?)
            .await?
            .is_some())
    }

    pub async fn posts(&self) -> Result<Vec<Post>> {
        self.posts_page(20, 0).await
    }

    pub async fn posts_page(&self, limit: i64, offset: i64) -> Result<Vec<Post>> {
        self.filtered_posts(None, None, limit, offset).await
    }

    /// Match both filters when supplied and return all terms of each matching article.
    pub async fn filtered_posts(
        &self,
        category: Option<&str>,
        tag: Option<&str>,
        limit: i64,
        offset: i64,
    ) -> Result<Vec<Post>> {
        self.filtered_posts_for(None, category, tag, limit, offset)
            .await
    }

    pub async fn filtered_posts_for(
        &self,
        author: Option<i64>,
        category: Option<&str>,
        tag: Option<&str>,
        limit: i64,
        offset: i64,
    ) -> Result<Vec<Post>> {
        ensure!(limit > 0 && offset >= 0, "invalid post window");
        let mut posts = with_pool!(self, |pool| {
            let mut sql = QueryBuilder::new(post_select!(self, "excerpt", "WHERE NOT withdrawn "));
            sql.push(self.due_filter());
            post_filters!(sql, author, category, tag);
            sql.push("ORDER BY is_pinned DESC, posts.published_at DESC, id DESC LIMIT ")
                .push_bind(limit)
                .push(" OFFSET ")
                .push_bind(offset);
            sql.build_query_as::<Post>().fetch_all(pool).await?
        });
        self.load_terms(&mut posts).await?;
        Ok(posts)
    }

    fn due_filter(&self) -> &'static str {
        match self.0 {
            Backend::Sqlite(_) => "AND published_at <= strftime('%Y-%m-%d %H:%M:%f','now') ",
            Backend::Postgres(_) => "AND published_at <= statement_timestamp() ",
        }
    }

    pub async fn post_count(&self) -> Result<i64> {
        self.post_count_for(None).await
    }

    pub async fn post_count_for(&self, author: Option<i64>) -> Result<i64> {
        self.filtered_post_count(author, None, None).await
    }

    pub async fn filtered_post_count(
        &self,
        author: Option<i64>,
        category: Option<&str>,
        tag: Option<&str>,
    ) -> Result<i64> {
        with_pool!(self, |pool| {
            let mut sql = QueryBuilder::new("SELECT COUNT(*) FROM posts WHERE NOT withdrawn ");
            sql.push(self.due_filter());
            post_filters!(sql, author, category, tag);
            Ok(sql.build_query_scalar().fetch_one(pool).await?)
        })
    }

    /// Only return authors whose article archive is public and nonempty.
    pub async fn sitemap_authors(&self) -> Result<Vec<(i64, String)>> {
        let sql=format!("SELECT u.id,u.username FROM users u
            LEFT JOIN user_preferences prefs ON prefs.user_id=u.id CROSS JOIN {}
            WHERE u.is_active AND NOT u.is_banned AND COALESCE(prefs.public_profile,TRUE)
            AND COALESCE(prefs.show_posts,TRUE)
            AND EXISTS (SELECT 1 FROM posts p WHERE p.author_id=u.id AND NOT p.withdrawn AND p.published_at<=clock.cutoff)
            ORDER BY u.id",series::public_clock(self));
        with_pool!(self, |pool| {
            Ok(sqlx::query_as(&sql).fetch_all(pool).await?)
        })
    }

    pub async fn sitemap_post_slugs(&self, page: u32) -> Result<Vec<String>> {
        ensure!(page > 0, "invalid page");
        let sql=format!("SELECT p.slug FROM posts p CROSS JOIN {} WHERE NOT p.withdrawn
            AND p.published_at<=clock.cutoff ORDER BY p.published_at DESC,p.id DESC LIMIT 1000 OFFSET $1",series::public_clock(self));
        with_pool!(self, |pool| {
            Ok(sqlx::query_scalar(&sql)
                .bind(i64::from(page - 1) * 1000)
                .fetch_all(pool)
                .await?)
        })
    }

    /// Read every published URL independently of the RSS feed's page limit.
    pub async fn sitemap_posts(&self) -> Result<Vec<Post>> {
        let sql = format!(
            "{} CROSS JOIN {} WHERE NOT withdrawn AND published_at<=clock.cutoff ORDER BY slug",
            post_select!(self, "''", ""),
            series::public_clock(self)
        );
        with_pool!(self, |pool| {
            Ok(sqlx::query_as(&sql).fetch_all(pool).await?)
        })
    }

    pub async fn post(&self, slug: &str) -> Result<Option<Post>> {
        let sql = post_select!(self, "body", "WHERE slug = $1 AND NOT withdrawn");
        self.read_post(slug, sql).await
    }

    /// Owner-only projection, including the last published text of a withdrawn article.
    pub async fn editor_post(&self, slug: &str) -> Result<Option<Post>> {
        let sql = post_select!(self, "body", "WHERE slug = $1");
        self.read_post(slug, sql).await
    }

    async fn read_post(&self, slug: &str, sql: &str) -> Result<Option<Post>> {
        let mut post = with_pool!(self, |pool| {
            sqlx::query_as(sql).bind(slug).fetch_optional(pool).await?
        });
        self.load_terms(post.as_mut_slice()).await?;
        Ok(post)
    }
}

impl Writer<'_> {
    async fn write_post(
        &mut self,
        operation: Write<'_>,
        slug: &str,
        title: &str,
        body: &str,
        selection: PostSelection<'_>,
    ) -> Result<bool> {
        ensure!(
            !slug.trim().is_empty() && !title.trim().is_empty() && !body.trim().is_empty(),
            "empty post field"
        );
        let excerpt = body
            .split_at(body.char_indices().nth(160).map_or(body.len(), |(i, _)| i))
            .0;
        let count = rosetta_shared::word_count(body);
        let (statement, draft) = match operation {
            Write::New(_) | Write::FromDraft(..) => (
                "INSERT INTO posts (author_id, slug, title, body, excerpt, word_count, generation, is_pinned)
                 SELECT $7, $1, $2, $3, $4, $5, $6, COALESCE(
                    (SELECT pending_pin FROM post_keys WHERE slug=$1),FALSE)
                 WHERE NOT EXISTS
                    (SELECT 1 FROM post_drafts WHERE slug = $1)
                 ON CONFLICT (slug) DO NOTHING",
                if let Write::FromDraft(version, _) = operation { Some(version) } else { None },
            ),
            Write::Update(expected) => (
                "UPDATE posts SET title = $2, body = $3, excerpt = $4, word_count = $5,
                 generation = COALESCE($6, generation), withdrawn = FALSE
                 WHERE slug = $1 AND (NOT withdrawn OR $6 IS NOT NULL)",
                expected,
            ),
        };
        let updating = matches!(operation, Write::Update(_));
        let db = self.db;
        with_tx!(self, |tx| {
            // Keep the clock -> post -> draft lock order even for direct edits:
            // a public write revokes any approval based on the previous text.
            let next: i64 = sqlx::query_scalar(drafts::NEXT_VERSION)
                .fetch_one(&mut *tx)
                .await?;
            let generation = (!updating || draft.is_some()).then_some(next);
            let post = sqlx::query(statement)
                .bind(slug)
                .bind(title)
                .bind(body)
                .bind(excerpt)
                .bind(count)
                .bind(generation);
            if updating && matches!(db.0, Backend::Postgres(_)) {
                sqlx::query("SELECT id FROM posts WHERE slug = $1 FOR UPDATE")
                    .bind(slug)
                    .execute(&mut *tx)
                    .await?;
            }
            // Consume the exact working copy and inherit its author, even if
            // a different manager or the scheduler approved publication.
            let post = if let Some(version) = draft {
                let removed: Option<i64> = sqlx::query_scalar(
                    "DELETE FROM post_drafts WHERE slug = $1 AND version = $2
                     AND (post_slug IS NOT NULL) = $3 RETURNING author_id",
                )
                .bind(slug)
                .bind(version)
                .bind(updating)
                .fetch_optional(&mut *tx)
                .await?;
                let Some(author) = removed else {
                    return Ok(false);
                };
                if updating { post } else { post.bind(author) }
            } else if let Write::New(author) = operation {
                post.bind(author)
            } else {
                post
            };
            if updating {
                sqlx::query(revisions::SNAPSHOT)
                    .bind(slug)
                    .bind(title)
                    .bind(body)
                    .execute(&mut *tx)
                    .await?;
            }
            if post.execute(&mut *tx).await?.rows_affected() == 0 {
                return Ok(false);
            }
            match operation {
                Write::FromDraft(_, Some(at)) => {
                    // Public timestamps have second precision. Truncate, never
                    // round a fractional second into a different UTC day.
                    let stamp = match db.0 {
                        Backend::Sqlite(_) => {
                            "UPDATE posts SET published_at = replace(substr($2,1,19),'T',' ') WHERE slug = $1"
                        }
                        Backend::Postgres(_) => {
                            "UPDATE posts SET published_at = substr($2::text,1,19)::timestamp AT TIME ZONE 'UTC' WHERE slug = $1"
                        }
                    };
                    sqlx::query(stamp)
                        .bind(slug)
                        .bind(at)
                        .execute(&mut *tx)
                        .await?;
                }
                Write::Update(None) => {
                    sqlx::query(
                        "UPDATE post_drafts SET version = $2, scheduled_at = NULL
                                 WHERE slug = $1 AND scheduled_at IS NOT NULL",
                    )
                    .bind(slug)
                    .bind(next)
                    .execute(&mut *tx)
                    .await?;
                }
                _ => {}
            }
            let PostSelection {
                category,
                tags,
                series,
            } = selection;
            terms::replace_terms!(tx, "post_terms", slug, category, tags);
            if let Some(series) = series {
                sqlx::query("UPDATE posts SET series_id=$2,series_order=$3 WHERE slug=$1")
                    .bind(slug)
                    .bind(series.id)
                    .bind(if series.id.is_some() { series.order } else { 0 })
                    .execute(&mut *tx)
                    .await?;
            }
            sqlx::query(
                "INSERT INTO post_keys (id,slug,revision,created_at) VALUES ($1,$2,$1,$3)
                         ON CONFLICT (slug) DO UPDATE SET revision=excluded.revision, pending_pin=FALSE",
            )
            .bind(next)
            .bind(slug)
            .bind(history::timestamp(time::OffsetDateTime::now_utc())?)
            .execute(&mut *tx)
            .await?;
            Ok(true)
        })
    }
}

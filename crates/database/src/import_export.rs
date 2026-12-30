//! A transfer reads a single consistent snapshot. Nothing here opens a media path.
use super::{Backend, Database, Kind, PostSelection, Term, Write, Writer, drafts, history, terms};
use anyhow::{Result, ensure};
use futures_util::TryStreamExt;
use std::collections::BTreeMap;

#[derive(Default)]
pub struct Filter {
    pub author: Option<i64>,
    pub drafts: bool,
    pub from: Option<String>,
    pub to: Option<String>,
}

#[derive(sqlx::FromRow)]
pub struct Article {
    pub id: i64,
    pub slug: String,
    pub title: String,
    pub body: String,
    pub created_at: String,
    pub published_at: Option<String>,
    pub views: i64,
    pub is_pinned: bool,
    #[sqlx(skip)]
    pub terms: Vec<(String, String)>,
}

#[derive(sqlx::FromRow)]
pub struct Label {
    pub id: i64,
    pub kind: String,
    #[sqlx(flatten)]
    pub term: Term,
}

#[derive(Default)]
pub struct Snapshot {
    pub posts: Vec<Article>,
    pub labels: Vec<Label>,
    // The non-restorable models are inventoried by numeric ID only.
    pub inventory: BTreeMap<&'static str, Vec<i64>>,
    pub counts: BTreeMap<&'static str, i64>,
}

const INVENTORY: &[(&str, &str)] = &[
    ("users", "users"),
    ("media", "media"),
    ("comments", "comments WHERE trash_id IS NULL"),
    (
        "announcements",
        "content_entries WHERE channel='announcement'",
    ),
    ("hero_slides", "content_entries WHERE channel='hero'"),
    ("post_series", "post_series"),
    ("pages", "standalone_pages"),
];

#[derive(Debug)]
pub struct TooLarge;
impl std::fmt::Display for TooLarge {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("export size limit")
    }
}
impl std::error::Error for TooLarge {}
pub const MAX_ROWS: usize = 2000;
pub const MAX_BYTES: usize = 20 * 1024 * 1024;

impl Database {
    pub async fn transfer_snapshot(
        &self,
        f: Filter,
        content: bool,
        backup: bool,
        counts_only: bool,
    ) -> Result<Snapshot> {
        let mut result = Snapshot::default();
        let from = f.from.as_deref().unwrap_or("");
        let to = f.to.as_deref().unwrap_or("9999-12-31T23:59:59.999999999Z");
        let filter = format!(
            "FROM post_keys k LEFT JOIN posts p ON p.slug=k.slug
            LEFT JOIN post_drafts d ON d.slug=k.slug CROSS JOIN {}
            WHERE ((NOT p.withdrawn AND ($1 OR p.published_at<=clock.cutoff))
            OR ($1 AND d.slug IS NOT NULL AND (p.slug IS NULL OR p.withdrawn)))
            AND ($2 IS NULL OR COALESCE(p.author_id,d.author_id)=$2)
            AND k.created_at >= $3 AND k.created_at <= $4",
            super::series::public_clock(self)
        );
        let published = match self.0 {
            Backend::Sqlite(_) => "replace(p.published_at,' ','T') || 'Z'",
            Backend::Postgres(_) => {
                "to_char(p.published_at AT TIME ZONE 'UTC','YYYY-MM-DD\"T\"HH24:MI:SS\"Z\"')"
            }
        };
        let body = if content {
            "CASE WHEN NOT p.withdrawn THEN p.body ELSE d.body END"
        } else {
            "''"
        };
        let sql=format!("SELECT k.id,k.slug,k.created_at,CASE WHEN NOT p.withdrawn THEN p.title ELSE d.title END AS title,
            {body} AS body, CASE WHEN NOT p.withdrawn THEN {published} END AS published_at,
            COALESCE(p.is_pinned,k.pending_pin) AS is_pinned, COALESCE(p.views,0) AS views
            {filter} ORDER BY k.created_at DESC,k.id DESC");
        with_pool!(self, |pool| {
            let mut tx = pool.begin_with(self.read_snapshot()).await?;
            let posts: i64 = sqlx::query_scalar(&format!("SELECT COUNT(*) {filter}"))
                .bind(f.drafts)
                .bind(f.author)
                .bind(from)
                .bind(to)
                .fetch_one(&mut *tx)
                .await?;
            result.counts.insert("posts", posts);
            for (key, kind) in [("categories", "category"), ("tags", "tag")] {
                let n: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM terms WHERE kind=$1")
                    .bind(kind)
                    .fetch_one(&mut *tx)
                    .await?;
                result.counts.insert(key, n);
            }
            if backup {
                for &(key, table) in INVENTORY {
                    let n: i64 = sqlx::query_scalar(&format!("SELECT COUNT(*) FROM {table}"))
                        .fetch_one(&mut *tx)
                        .await?;
                    result.counts.insert(key, n);
                    if !counts_only {
                        ensure!(n <= MAX_ROWS as i64, TooLarge);
                        let ids =
                            sqlx::query_scalar(&format!("SELECT id FROM {table} ORDER BY id"))
                                .fetch_all(&mut *tx)
                                .await?;
                        result.inventory.insert(key, ids);
                    }
                }
                // Do not select configuration names, values or credentials. Site lists
                // have separate count keys and are excluded from the configuration count.
                let n:i64=sqlx::query_scalar("SELECT COUNT(*) FROM seo_settings WHERE name NOT IN ('core.friend_links','core.navigations')").fetch_one(&mut *tx).await?;
                result.counts.insert("site_config", n);
                for key in ["friend_links", "navigations"] {
                    let raw: Option<Option<String>> = sqlx::query_scalar(
                        "SELECT CASE WHEN length(value)<=1048576 THEN value END FROM seo_settings WHERE name=$1",
                    )
                    .bind(format!("core.{key}"))
                    .fetch_optional(&mut *tx)
                    .await?;
                    #[derive(serde::Deserialize)]
                    struct Id {
                        id: i64,
                    }
                    #[derive(serde::Deserialize)]
                    struct List {
                        items: Vec<Id>,
                    }
                    let ids = raw
                        .map(|s| s.ok_or(TooLarge))
                        .transpose()?
                        .as_deref()
                        .map(serde_json::from_str::<List>)
                        .transpose()?
                        .map_or_else(Vec::new, |l| l.items.into_iter().map(|i| i.id).collect());
                    result.counts.insert(key, ids.len() as i64);
                    if !counts_only {
                        result.inventory.insert(key, ids);
                    }
                }
            }
            if !counts_only {
                ensure!(
                    result.counts.values().all(|&n| n <= MAX_ROWS as i64),
                    TooLarge
                );
                result.labels = sqlx::query_as(
                    "SELECT k.id,t.kind,t.slug,t.name,t.name_en,t.name_ja,t.name_zh_hant
                    FROM terms t JOIN term_keys k ON k.kind=t.kind AND k.slug=t.slug ORDER BY k.id",
                )
                .fetch_all(&mut *tx)
                .await?;
                let mut rows = sqlx::query_as::<_, Article>(&sql)
                    .bind(f.drafts)
                    .bind(f.author)
                    .bind(from)
                    .bind(to)
                    .fetch(&mut *tx);
                let mut bytes = 0;
                while let Some(row) = rows.try_next().await? {
                    ensure!(result.posts.len() < MAX_ROWS, TooLarge);
                    bytes += row.body.len() + row.title.len();
                    ensure!(bytes <= MAX_BYTES, TooLarge);
                    result.posts.push(row);
                }
                drop(rows);
                result.counts.insert("posts", result.posts.len() as i64);
                let indexes: BTreeMap<_, _> = result
                    .posts
                    .iter()
                    .enumerate()
                    .map(|(i, row)| (row.slug.clone(), i))
                    .collect();
                for (table, live) in [("post_terms", true), ("draft_terms", false)] {
                    for chunk in result.posts.chunks_mut(300) {
                        let mut query = sqlx::QueryBuilder::new(format!(
                            "SELECT post_slug,kind,term_slug FROM {table} WHERE post_slug IN ("
                        ));
                        let mut params = query.separated(",");
                        for row in chunk.iter() {
                            params.push_bind(row.slug.clone());
                        }
                        query.push(") ORDER BY post_slug,kind,term_slug");
                        let links = query
                            .build_query_as::<(String, String, String)>()
                            .fetch_all(&mut *tx)
                            .await?;
                        let first = indexes[&chunk[0].slug];
                        for (slug, kind, term) in links {
                            let row = &mut chunk[indexes[&slug] - first];
                            if row.published_at.is_some() == live {
                                bytes += term.len() + 32;
                                ensure!(bytes <= MAX_BYTES, TooLarge);
                                row.terms.push((kind, term));
                            }
                        }
                    }
                }
            }
            tx.commit().await?;
            Ok(result)
        })
    }
}

pub struct Incoming {
    pub slug: String,
    pub title: String,
    pub body: String,
    pub draft: bool,
    pub category: Option<String>,
    pub tags: Vec<String>,
    pub pinned: bool,
    pub created: Option<String>,
    pub published: Option<String>,
    pub views: i64,
}

#[derive(Default)]
pub struct Package {
    pub terms: Vec<(Kind, Term)>,
    pub posts: Vec<Incoming>,
}
#[derive(Default, Debug, PartialEq)]
pub struct Outcome {
    pub written: usize,
    pub skipped: usize,
    pub terms: usize,
    pub existing_terms: usize,
}

#[derive(Debug)]
pub enum Conflict {
    Foreign,
    Lifecycle,
}
impl std::fmt::Display for Conflict {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("article transfer conflict")
    }
}
impl std::error::Error for Conflict {}

impl Database {
    // The version clock serializes slug acquisition with normal edits and scheduled publication.
    // A failed term association or a conflicting working copy rolls back the whole archive.
    pub async fn import_package(
        &self,
        actor: i64,
        own_only: bool,
        package: &Package,
        overwrite: bool,
        restore: bool,
    ) -> Result<Outcome> {
        let mut w = self.writer().await?;
        let mut counts = Outcome::default();
        with_tx!(w, |tx| {
            sqlx::query("UPDATE draft_clock SET version=version WHERE id=1")
                .execute(&mut *tx)
                .await?;
            for (kind, t) in &package.terms {
                let insert = sqlx::query(
                    "INSERT INTO terms (kind,slug,name,name_en,name_ja,name_zh_hant)
                    VALUES($1,$2,$3,$4,$5,$6) ON CONFLICT(kind,slug) DO NOTHING",
                )
                .bind(kind.key())
                .bind(&t.slug)
                .bind(&t.name)
                .bind(&t.name_en)
                .bind(&t.name_ja)
                .bind(&t.name_zh_hant)
                .execute(&mut *tx)
                .await?
                .rows_affected()
                    == 1;
                if !insert && !(restore && overwrite) {
                    counts.existing_terms += 1;
                    continue;
                }
                let next: i64 = sqlx::query_scalar(drafts::NEXT_VERSION)
                    .fetch_one(&mut *tx)
                    .await?;
                if insert {
                    sqlx::query("INSERT INTO term_keys(id,kind,slug) VALUES ($1,$2,$3)")
                        .bind(next)
                        .bind(kind.key())
                        .bind(&t.slug)
                        .execute(&mut *tx)
                        .await?;
                } else {
                    sqlx::query("UPDATE terms SET name=$3,name_en=$4,name_ja=$5,name_zh_hant=$6 WHERE kind=$1 AND slug=$2")
                        .bind(kind.key()).bind(&t.slug).bind(&t.name).bind(&t.name_en).bind(&t.name_ja).bind(&t.name_zh_hant).execute(&mut *tx).await?;
                }
                counts.terms += 1;
            }
        });
        for p in &package.posts {
            let existing: Option<(i64, bool, bool, bool)> = with_tx!(w, |tx| {
                sqlx::query_as("SELECT COALESCE(p.author_id,d.author_id),p.slug IS NOT NULL,d.slug IS NOT NULL,COALESCE(p.withdrawn,FALSE)
                  FROM post_keys k LEFT JOIN posts p ON p.slug=k.slug LEFT JOIN post_drafts d ON d.slug=k.slug WHERE k.slug=$1")
                  .bind(&p.slug).fetch_optional(&mut *tx).await?
            });
            if let Some((owner, live, working, withdrawn)) = existing {
                if !overwrite {
                    counts.skipped += 1;
                    continue;
                }
                ensure!(!own_only || owner == actor, Conflict::Foreign);
                ensure!(
                    !withdrawn && live != working && p.draft == working,
                    Conflict::Lifecycle
                );
            }
            w.import_one(p, actor, existing.is_some()).await?;
            counts.written += 1;
        }
        w.commit().await?;
        Ok(counts)
    }
}

impl Writer<'_> {
    async fn import_one(&mut self, p: &Incoming, actor: i64, exists: bool) -> Result<()> {
        let slug = p.slug.as_str();
        let category = Some(p.category.as_deref().unwrap_or(""));
        let tags = Some(p.tags.as_slice());
        let stamp = history::timestamp(time::OffsetDateTime::now_utc())?;
        if p.draft {
            with_tx!(self, |tx| {
                let next: i64 = sqlx::query_scalar(drafts::NEXT_VERSION)
                    .fetch_one(&mut *tx)
                    .await?;
                sqlx::query("INSERT INTO post_drafts(slug,title,body,version,author_id,saved_at) VALUES($1,$2,$3,$4,$5,$6)
                  ON CONFLICT(slug) DO UPDATE SET title=excluded.title,body=excluded.body,version=excluded.version,saved_at=excluded.saved_at,scheduled_at=NULL")
                  .bind(slug).bind(&p.title).bind(&p.body).bind(next).bind(actor).bind(stamp[0..19].replace('T'," ")).execute(&mut *tx).await?;
                terms::replace_terms!(tx, "draft_terms", slug, category, tags);
                sqlx::query("INSERT INTO post_keys(id,slug,revision,created_at,pending_pin) VALUES($1,$2,$1,$3,$4)
                  ON CONFLICT(slug) DO UPDATE SET revision=excluded.revision,pending_pin=excluded.pending_pin")
                  .bind(next).bind(slug).bind(p.created.as_ref().unwrap_or(&stamp)).bind(p.pinned).execute(&mut *tx).await?;
            });
        } else {
            let op = if exists {
                Write::Update(None)
            } else {
                Write::New(actor)
            };
            ensure!(
                self.write_post(
                    op,
                    slug,
                    &p.title,
                    &p.body,
                    PostSelection {
                        category,
                        tags,
                        series: None
                    }
                )
                .await?,
                Conflict::Lifecycle
            );
            let at = match self.db.0 {
                Backend::Sqlite(_) => {
                    "UPDATE posts SET published_at=replace(substr($2,1,19),'T',' ') WHERE slug=$1"
                }
                Backend::Postgres(_) => {
                    "UPDATE posts SET published_at=substr($2::text,1,19)::timestamp AT TIME ZONE 'UTC' WHERE slug=$1"
                }
            };
            with_tx!(self, |tx| {
                sqlx::query("UPDATE posts SET is_pinned=$2,views=CASE WHEN $3 THEN views ELSE $4 END WHERE slug=$1")
                     .bind(slug).bind(p.pinned).bind(exists).bind(p.views).execute(&mut *tx).await?;
                if !exists {
                    if let Some(t) = &p.created {
                        sqlx::query("UPDATE post_keys SET created_at=$2 WHERE slug=$1")
                            .bind(slug)
                            .bind(t)
                            .execute(&mut *tx)
                            .await?;
                    }
                    if let Some(t) = &p.published {
                        sqlx::query(at).bind(slug).bind(t).execute(&mut *tx).await?;
                    }
                }
            });
        }
        Ok(())
    }
}

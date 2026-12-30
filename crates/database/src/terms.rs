//! Categories and tags have independent slug namespaces.

use std::fmt;

use super::*;

// Keep bound parameters under the limit even on SQLite builds with a 999-variable cap.
pub(super) const BATCH_SIZE: usize = 500;

#[derive(Clone, Copy, Debug, Eq, Hash, PartialEq)]
pub enum Kind {
    Category,
    Tag,
}

impl Kind {
    pub const ALL: [Self; 2] = [Self::Category, Self::Tag];

    pub fn path(self) -> &'static str {
        match self {
            Self::Category => "/categories",
            Self::Tag => "/tags",
        }
    }

    pub(super) fn key(self) -> &'static str {
        match self {
            Self::Category => "category",
            Self::Tag => "tag",
        }
    }
}

#[derive(Clone, Debug, Default, Eq, PartialEq, Serialize, sqlx::FromRow)]
pub struct Term {
    pub slug: String,
    pub name: String,
    pub name_en: String,
    pub name_ja: String,
    pub name_zh_hant: String,
}

#[derive(Clone, Debug, Serialize, sqlx::FromRow)]
pub struct TermCount {
    #[serde(flatten)]
    #[sqlx(flatten)]
    pub term: Term,
    pub count: i64,
}

/// The article references a category or tag that is no longer available.
#[derive(Debug)]
pub struct UnknownTerm;

impl fmt::Display for UnknownTerm {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("unknown category or tag")
    }
}

impl std::error::Error for UnknownTerm {}

pub(super) const ASSIGNMENTS: &str =
    "SELECT a.post_slug, a.kind, t.slug, t.name, t.name_en, t.name_ja, t.name_zh_hant
     FROM post_terms a JOIN terms t ON t.kind = a.kind AND t.slug = a.term_slug";

#[derive(sqlx::FromRow)]
pub(super) struct Assignment {
    post_slug: String,
    kind: String,
    #[sqlx(flatten)]
    term: Term,
}

impl Assignment {
    pub(super) fn slug(&self) -> &str {
        &self.post_slug
    }

    pub(super) fn attach(self, category: &mut Option<Term>, tags: &mut Vec<Term>) {
        if self.kind == Kind::Category.key() {
            *category = Some(self.term);
        } else {
            tags.push(self.term);
        }
    }
}

// Keep the normal list and transaction-backed recommendation page on the
// same batched projection. SQLx requires a concrete driver at the call site.
macro_rules! attach_terms {
    ($executor:expr, $posts:expr) => {{
        let mut by_slug: std::collections::HashMap<_, _> = $posts
            .map(|p| (p.slug.as_str(), (&mut p.category, &mut p.tags)))
            .collect();
        let mut query = sqlx::QueryBuilder::new($crate::terms::ASSIGNMENTS);
        query.push(" WHERE a.post_slug IN (");
        let mut params = query.separated(", ");
        for &slug in by_slug.keys() {
            params.push_bind(slug);
        }
        query.push(") ORDER BY a.post_slug, a.kind, a.term_slug");
        for row in query
            .build_query_as::<$crate::terms::Assignment>()
            .fetch_all($executor)
            .await?
        {
            if let Some((category, tags)) = by_slug.get_mut(row.slug()) {
                row.attach(category, tags);
            }
        }
    }};
}
pub(super) use attach_terms;

/// An omitted field preserves the existing associations. An empty selection clears them.
pub(super) fn changes<'a>(
    category: Option<&'a str>,
    tags: Option<&'a [String]>,
) -> impl Iterator<Item = (Kind, Vec<&'a str>)> {
    let category = category.map(|slug| {
        let slugs = if slug.is_empty() {
            Vec::new()
        } else {
            vec![slug]
        };
        (Kind::Category, slugs)
    });
    let tags = tags.map(|tags| {
        let mut slugs: Vec<_> = tags.iter().map(String::as_str).collect();
        slugs.sort_unstable();
        slugs.dedup();
        (Kind::Tag, slugs)
    });
    category.into_iter().chain(tags)
}

// Both drivers need a concrete transaction type. Only the literal table name
// varies between public and private selections, never a client-provided value.
macro_rules! replace_terms {
    ($tx:ident, $table:literal, $slug:expr, $category:expr, $tags:expr) => {
        for (kind, slugs) in $crate::terms::changes($category, $tags) {
            sqlx::query(concat!(
                "DELETE FROM ",
                $table,
                " WHERE post_slug = $1 AND kind = $2"
            ))
            .bind($slug)
            .bind(kind.key())
            .execute(&mut *$tx)
            .await?;
            for batch in slugs.chunks($crate::terms::BATCH_SIZE) {
                let mut query = sqlx::QueryBuilder::new(concat!(
                    "INSERT INTO ",
                    $table,
                    " (post_slug, kind, term_slug) SELECT "
                ));
                query
                    .push_bind($slug)
                    .push(", kind, slug FROM terms WHERE kind = ")
                    .push_bind(kind.key())
                    .push(" AND slug IN (");
                let mut params = query.separated(", ");
                for &term in batch {
                    params.push_bind(term);
                }
                query.push(")");
                let written = query.build().execute(&mut *$tx).await?.rows_affected();
                if written != batch.len() as u64 {
                    return Err($crate::UnknownTerm.into());
                }
            }
        }
    };
}
pub(super) use replace_terms;

impl Database {
    /// Return false when this kind already has the requested slug.
    pub async fn create_term(&self, kind: Kind, term: &Term) -> Result<bool> {
        self.write_term(
            true,
            "INSERT INTO terms (kind, slug, name, name_en, name_ja, name_zh_hant)
             VALUES ($1, $2, $3, $4, $5, $6) ON CONFLICT (kind, slug) DO NOTHING",
            kind,
            term,
        )
        .await
    }

    /// Replace all names, keeping the archive URL and existing associations.
    pub async fn update_term(&self, kind: Kind, term: &Term) -> Result<bool> {
        self.write_term(
            false,
            "UPDATE terms SET name = $3, name_en = $4, name_ja = $5, name_zh_hant = $6
             WHERE kind = $1 AND slug = $2",
            kind,
            term,
        )
        .await
    }

    async fn write_term(&self, create: bool, sql: &str, kind: Kind, term: &Term) -> Result<bool> {
        ensure!(
            !term.slug.trim().is_empty() && !term.name.trim().is_empty(),
            "empty term field"
        );
        with_pool!(self, |pool| {
            let mut tx = pool.begin().await?;
            let id: i64 = sqlx::query_scalar(drafts::NEXT_VERSION)
                .fetch_one(&mut *tx)
                .await?;
            let result = sqlx::query(sql)
                .bind(kind.key())
                .bind(&term.slug)
                .bind(&term.name)
                .bind(&term.name_en)
                .bind(&term.name_ja)
                .bind(&term.name_zh_hant)
                .execute(&mut *tx)
                .await?;
            if result.rows_affected() != 1 {
                return Ok(false);
            }
            if create {
                sqlx::query("INSERT INTO term_keys (id, kind, slug) VALUES ($1,$2,$3)")
                    .bind(id)
                    .bind(kind.key())
                    .bind(&term.slug)
                    .execute(&mut *tx)
                    .await?;
            }
            tx.commit().await?;
            Ok(true)
        })
    }

    /// The foreign key cascades to associations, leaving all articles intact.
    pub async fn delete_term(&self, kind: Kind, slug: &str) -> Result<bool> {
        with_pool!(self, |pool| {
            // A cascade alters a draft. Invalidate forms that still contain the
            // removed slug, even if a new term later reuses the same address.
            let mut tx = pool.begin().await?;
            let version: i64 = sqlx::query_scalar(drafts::NEXT_VERSION)
                .fetch_one(&mut *tx)
                .await?;
            sqlx::query(
                "UPDATE post_drafts SET version = $3, scheduled_at = NULL
                 WHERE slug IN (SELECT post_slug FROM draft_terms WHERE kind = $1 AND term_slug = $2)
                 OR (scheduled_at IS NOT NULL AND post_slug IN
                     (SELECT post_slug FROM post_terms WHERE kind = $1 AND term_slug = $2))",
            )
            .bind(kind.key())
            .bind(slug)
            .bind(version)
            .execute(&mut *tx)
            .await?;
            sqlx::query(
                "UPDATE post_keys SET revision=$3 WHERE slug IN
                (SELECT post_slug FROM post_terms WHERE kind=$1 AND term_slug=$2)",
            )
            .bind(kind.key())
            .bind(slug)
            .bind(version)
            .execute(&mut *tx)
            .await?;
            let result = sqlx::query("DELETE FROM terms WHERE kind = $1 AND slug = $2")
                .bind(kind.key())
                .bind(slug)
                .execute(&mut *tx)
                .await?;
            tx.commit().await?;
            Ok(result.rows_affected() == 1)
        })
    }

    pub async fn term(&self, kind: Kind, slug: &str) -> Result<Option<TermCount>> {
        Ok(self.term_counts(kind, Some(slug)).await?.pop())
    }

    pub async fn terms(&self, kind: Kind) -> Result<Vec<TermCount>> {
        self.term_counts(kind, None).await
    }

    async fn term_counts(&self, kind: Kind, slug: Option<&str>) -> Result<Vec<TermCount>> {
        let sql = "SELECT t.slug, t.name, t.name_en, t.name_ja, t.name_zh_hant,
                          COUNT(p.slug) AS count
                   FROM terms t LEFT JOIN post_terms a ON a.kind = t.kind AND a.term_slug = t.slug
                   LEFT JOIN posts p ON p.slug = a.post_slug AND NOT p.withdrawn
                   WHERE t.kind = $1 AND (t.slug = $2 OR $2 IS NULL)
                   GROUP BY t.kind, t.slug ORDER BY t.slug";
        with_pool!(self, |pool| {
            Ok(sqlx::query_as(sql)
                .bind(kind.key())
                .bind(slug)
                .fetch_all(pool)
                .await?)
        })
    }

    /// Fetch every association in a page together, after paginating the articles.
    pub(super) async fn load_terms(&self, posts: &mut [Post]) -> Result<()> {
        for batch in posts.chunks_mut(BATCH_SIZE) {
            with_pool!(self, |pool| {
                attach_terms!(pool, batch.iter_mut());
            });
        }
        Ok(())
    }
}

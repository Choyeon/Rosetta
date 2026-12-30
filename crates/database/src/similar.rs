//! Live, bounded inputs for related posts. Ranking never needs draft text,
//! management ids, user records or a query per card.

use super::{ArticleHead, Backend, Database, QueryBuilder, adjacent, likes::COUNT, recommended};
use anyhow::{Result, ensure};
use std::collections::HashMap;

/// Internal snapshot. Deliberately not serializable. The first row is the
/// anchor, followed by candidates in deterministic tie-breaking order.
#[derive(Debug, PartialEq, Eq, Hash, sqlx::FromRow)]
pub struct Candidate {
    pub slug: String,
    pub title: String,
    pub excerpt: String,
    pub published_at: String,
    pub published_micros: i64,
    pub tag_count: i64,
    pub shared_tags: i64,
    pub same_category: bool,
    generation: i64,
    revision: Option<i64>,
}

impl Candidate {
    pub fn matches(&self, head: &ArticleHead) -> bool {
        self.generation == head.generation && self.revision == head.revision
    }
}

/// Engagement and content come from the same statement, but only content
/// determines whether tokenization and document frequencies can be reused.
#[derive(Debug, PartialEq, Eq, sqlx::FromRow)]
pub struct SimilarRow {
    #[sqlx(flatten)]
    pub candidate: Candidate,
    pub id: i64,
    pub views: i64,
    pub likes_count: i64,
    pub comments_count: i64,
}

impl SimilarRow {
    pub fn heat(&self) -> f64 {
        recommended::heat_score(self.views, self.likes_count, self.comments_count)
    }
}

impl Database {
    /// One snapshot for both cache hits and misses. A missing anchor yields no
    /// rows. An article without recommendations still returns its anchor row.
    pub async fn similar_pool(
        &self,
        slug: &str,
        legacy: bool,
        limit: u8,
    ) -> Result<Vec<SimilarRow>> {
        ensure!((1..=20).contains(&limit), "invalid similar post count");
        let (anchor, id) = adjacent::anchor(slug, legacy);
        let (published, micros) = match self.0 {
            Backend::Sqlite(_) => (
                "substr(b.published_at,1,19)",
                "CAST(strftime('%s',substr(b.published_at,1,19)) AS BIGINT)*1000000
                    + CAST(substr(b.published_at || '0000000',21,6) AS BIGINT)",
            ),
            Backend::Postgres(_) => (
                "to_char(b.published_at AT TIME ZONE 'UTC','YYYY-MM-DD HH24:MI:SS')",
                "CAST(EXTRACT(EPOCH FROM b.published_at)*1000000 AS BIGINT)",
            ),
        };
        // As in RecommendationService, limit the recent supplement BEFORE
        // deduplicating it against the taxonomy matches. Never match two
        // uncategorized posts just because they both lack a category.
        let target = limit * 6;
        let comments = crate::comments::public_count();
        let sql = format!(
            "WITH anchor AS (
                SELECT b.id,b.slug,clock.cutoff {} WHERE {anchor} AND {}
             ), matched AS (
                SELECT p.id,
                    COUNT(*) FILTER (WHERE t.kind='tag') AS shared_tags,
                    COUNT(*) FILTER (WHERE t.kind='category') > 0 AS same_category
                FROM anchor a JOIN post_terms t ON t.post_slug=a.slug
                JOIN post_terms u ON u.kind=t.kind AND u.term_slug=t.term_slug
                JOIN posts p ON p.slug=u.post_slug
                WHERE p.id<>a.id AND NOT p.withdrawn AND p.published_at<=a.cutoff
                GROUP BY p.id,p.published_at
                ORDER BY p.published_at DESC,p.id DESC LIMIT 300
             ), recent AS (
                SELECT p.id FROM anchor a CROSS JOIN posts p
                WHERE p.id<>a.id AND NOT p.withdrawn AND p.published_at<=a.cutoff
                ORDER BY p.published_at DESC,p.id DESC
                LIMIT (SELECT CASE WHEN COUNT(*)<{target} THEN {target}-COUNT(*) ELSE 0 END FROM matched)
             ), pool AS (
                SELECT id FROM anchor UNION SELECT id FROM matched UNION SELECT id FROM recent
             )
             SELECT b.id,b.slug,b.title,b.excerpt,b.generation,k.revision,
                b.views,{COUNT} AS likes_count,{comments} AS comments_count,
                {published} AS published_at,{micros} AS published_micros,
                (SELECT COUNT(*) FROM post_terms t WHERE t.post_slug=b.slug AND t.kind='tag') AS tag_count,
                COALESCE(m.shared_tags,0) AS shared_tags,COALESCE(m.same_category,FALSE) AS same_category
             FROM pool JOIN posts b ON b.id=pool.id CROSS JOIN anchor a
             LEFT JOIN matched m ON m.id=b.id LEFT JOIN post_keys k ON k.slug=b.slug
             ORDER BY (b.id=a.id) DESC,b.published_at DESC,b.id DESC",
            self.article_source(), adjacent::VISIBLE
        );
        with_pool!(self, |pool| {
            let mut query = sqlx::query_as(&sql).bind(slug);
            if let Some(id) = id {
                query = query.bind(id);
            }
            Ok(query.fetch_all(pool).await?)
        })
    }

    /// Only needed on a ranking miss. Recheck publication and identity before
    /// joining a bounded body sample to its metadata. None signals a race.
    pub async fn similar_bodies(&self, rows: &[Candidate]) -> Result<Option<Vec<String>>> {
        ensure!((1..=301).contains(&rows.len()), "invalid candidate pool");
        let mut bodies = with_pool!(self, |pool| {
            let mut sql = QueryBuilder::new(format!(
                "SELECT b.slug,b.generation,k.revision,substr(b.body,1,4096)
                 {} LEFT JOIN post_keys k ON k.slug=b.slug WHERE {} AND b.slug IN (",
                self.article_source(),
                adjacent::VISIBLE
            ));
            let mut slugs = sql.separated(",");
            for row in rows {
                slugs.push_bind(&row.slug);
            }
            sql.push(")");
            sql.build_query_as::<(String, i64, Option<i64>, String)>()
                .fetch_all(pool)
                .await?
        })
        .into_iter()
        .map(|(slug, generation, revision, text)| ((slug, generation, revision), text))
        .collect::<HashMap<_, _>>();
        Ok(rows
            .iter()
            .map(|row| bodies.remove(&(row.slug.clone(), row.generation, row.revision)))
            .collect())
    }
}

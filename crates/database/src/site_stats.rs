//! Anonymous site totals, independent of author directory preferences.

use std::borrow::Cow;

use anyhow::Result;
use futures_util::TryStreamExt;
use serde::Serialize;

use super::{Backend, Database, series::public_clock};

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize)]
pub struct SiteStats {
    pub total_posts: i64,
    pub total_words: i64,
    pub total_categories: i64,
    pub total_tags: i64,
}

// Match the two non-greedy substitutions in blog.py. An unmatched delimiter
// survives this pass, including any text after it.
fn remove_pairs<'a>(mut text: &'a str, marker: &str) -> Cow<'a, str> {
    let mut out = String::new();
    while let Some((before, rest)) = text.split_once(marker) {
        let Some((_, after)) = rest.split_once(marker) else {
            break;
        };
        out.push_str(before);
        text = after;
    }
    if out.is_empty() {
        Cow::Borrowed(text)
    } else {
        out.push_str(text);
        Cow::Owned(out)
    }
}

fn legacy_words(body: &str) -> i64 {
    // The editor's word_count counts whole words, digits and more CJK ranges.
    let prose = remove_pairs(body, "```");
    remove_pairs(&prose, "`")
        .chars()
        .filter(|c| c.is_ascii_alphabetic() || ('\u{4e00}'..='\u{9fa5}').contains(c))
        .count() as i64
}

impl Database {
    pub async fn site_stats(&self) -> Result<SiteStats> {
        // One statement gives both branches the same publication snapshot.
        // Keep bodies out of the CTE and never multiply them by the tag count.
        let sql = format!(
            "WITH visible AS (
                SELECT p.slug FROM posts p CROSS JOIN {}
                WHERE NOT p.withdrawn AND p.published_at <= clock.cutoff
             )
             SELECT p.body, CAST(0 AS BIGINT), CAST(0 AS BIGINT)
             FROM visible v JOIN posts p ON p.slug = v.slug
             UNION ALL
             SELECT NULL,
                COUNT(DISTINCT CASE WHEN t.kind = 'category' THEN t.term_slug END),
                COUNT(DISTINCT CASE WHEN t.kind = 'tag' THEN t.term_slug END)
             FROM post_terms t JOIN visible v ON v.slug = t.post_slug",
            public_clock(self)
        );
        // Bound queued text on a cold read and run the character scan off the
        // async executor. Dropping the producer also stops a cancelled scan.
        let (tx, mut rx) = tokio::sync::mpsc::channel::<String>(4);
        let words = tokio::task::spawn_blocking(move || {
            let mut total = 0;
            while let Some(body) = rx.blocking_recv() {
                total += legacy_words(&body);
            }
            total
        });
        let mut stats = SiteStats::default();
        with_pool!(self, |pool| {
            let mut rows = sqlx::query_as::<_, (Option<String>, i64, i64)>(&sql).fetch(pool);
            while let Some((body, categories, tags)) = rows.try_next().await? {
                if let Some(body) = body {
                    stats.total_posts += 1;
                    tx.send(body).await?;
                } else {
                    stats.total_categories = categories;
                    stats.total_tags = tags;
                }
            }
        });
        drop(tx);
        stats.total_words = words.await?;
        Ok(stats)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn legacy_counts_letters_and_basic_han_outside_paired_code() {
        for (body, expected) in [
            ("", 0),
            ("é 123 かな 한글 🦀 龥龦 A-z", 3),
            ("中```rust\nabc中\n```A`B`c", 3),
            ("```one``````two```", 0),
            ("a`b\nc`d`end", 5),
            ("```unclosed 中文", 10),
        ] {
            assert_eq!(legacy_words(body), expected, "{body}");
        }
    }
}

//! UTC publication statistics and paged archive projections.

use super::{Backend, Database, Post};
use anyhow::{Context, Result, ensure};
use serde::Serialize;

#[derive(Debug, Serialize, PartialEq, Eq)]
pub struct YearCount {
    pub year: u16,
    pub count: i64,
    pub months: Vec<MonthCount>,
}

#[derive(Debug, Serialize, PartialEq, Eq)]
pub struct MonthCount {
    pub month: u8,
    pub count: i64,
}

fn bounds(year: u16, month: Option<u8>) -> Result<(String, String)> {
    ensure!((1..=9999).contains(&year), "invalid archive year");
    let start = month.unwrap_or(1);
    let (next_year, next_month) = match month {
        None | Some(12) => (year + 1, 1),
        Some(m @ 1..=11) => (year, m + 1),
        _ => anyhow::bail!("invalid archive month"),
    };
    Ok((
        format!("{year:04}-{start:02}-01"),
        format!("{next_year:04}-{next_month:02}-01"),
    ))
}

impl Database {
    // Compare the indexed column directly. PostgreSQL must interpret the bound
    // dates as midnight UTC even if the connection uses another time zone.
    fn archive_filter(&self) -> &'static str {
        match self.0 {
            Backend::Sqlite(_) => {
                // SQLite sorts a five-digit year before most four-digit years.
                "WHERE NOT withdrawn AND published_at >= $1 AND published_at <
                 CASE WHEN $2 = '10000-01-01' THEN '9999-13' ELSE $2 END"
            }
            Backend::Postgres(_) => {
                "WHERE NOT withdrawn AND published_at >= ($1::text::timestamp AT TIME ZONE 'UTC')
                   AND published_at < ($2::text::timestamp AT TIME ZONE 'UTC')"
            }
        }
    }

    /// Nonempty years and months in descending order, optionally within a given period.
    pub async fn archive_counts(
        &self,
        year: Option<u16>,
        month: Option<u8>,
    ) -> Result<Vec<YearCount>> {
        ensure!(
            year.is_some() || month.is_none(),
            "archive month needs a year"
        );
        let range = year.map(|y| bounds(y, month)).transpose()?;
        let period = match self.0 {
            Backend::Sqlite(_) => "substr(published_at, 1, 7)",
            Backend::Postgres(_) => "to_char(published_at AT TIME ZONE 'UTC', 'YYYY-MM')",
        };
        let filter = if range.is_some() {
            self.archive_filter()
        } else {
            match self.0 {
                Backend::Sqlite(_) => {
                    "WHERE NOT withdrawn AND published_at<=strftime('%Y-%m-%d %H:%M:%f','now')"
                }
                Backend::Postgres(_) => {
                    "WHERE NOT withdrawn AND published_at<=statement_timestamp()"
                }
            }
        };
        let sql =
            format!("SELECT {period}, COUNT(*) FROM posts {filter} GROUP BY 1 ORDER BY 1 DESC");
        let rows = with_pool!(self, |pool| {
            let mut query = sqlx::query_as::<_, (String, i64)>(&sql);
            if let Some((start, end)) = &range {
                query = query.bind(start).bind(end);
            }
            query.fetch_all(pool).await?
        });
        let mut years = Vec::<YearCount>::new();
        for (date, count) in rows {
            let (year, month) = date.split_once('-').context("invalid publication date")?;
            let year = year.parse()?;
            let month = month.parse()?;
            ensure!(
                (1..=9999).contains(&year) && (1..=12).contains(&month),
                "invalid publication month"
            );
            let entry = match years.last_mut() {
                Some(row) if row.year == year => row,
                _ => years.push_mut(YearCount {
                    year,
                    count: 0,
                    months: Vec::new(),
                }),
            };
            entry.count += count;
            entry.months.push(MonthCount { month, count });
        }
        Ok(years)
    }

    /// List excerpts in a half-open publication interval with stable pagination.
    pub async fn archive_posts(
        &self,
        year: u16,
        month: Option<u8>,
        limit: i64,
        offset: i64,
    ) -> Result<Vec<Post>> {
        ensure!(limit > 0 && offset >= 0, "invalid archive window");
        let (start, end) = bounds(year, month)?;
        let sql = format!(
            "{} {} ORDER BY posts.published_at DESC, id DESC LIMIT $3 OFFSET $4",
            post_select!(self, "excerpt", ""),
            self.archive_filter(),
        );
        let mut posts: Vec<Post> = with_pool!(self, |pool| {
            sqlx::query_as(&sql)
                .bind(start)
                .bind(end)
                .bind(limit)
                .bind(offset)
                .fetch_all(pool)
                .await?
        });
        self.load_terms(&mut posts).await?;
        Ok(posts)
    }
}

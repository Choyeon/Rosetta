//! UTC archives share one page window across the HTML and JSON routes.

use super::*;
use articles::{PAGE_SIZE, Pagination, PostPage};
use rosetta_database::calendar::YearCount;

pub(super) fn routes(l: Lang) -> Router<App> {
    Router::new()
        .route(&l.path("/archive"), get(index))
        .route(&l.path("/archive/{year}"), get(period))
        .route(&l.path("/archive/{year}/{month}"), get(period))
}

pub(super) fn api() -> Router<App> {
    Router::new()
        .route("/api/v1/archive", get(all))
        .route("/api/v1/archive/stats", get(stats))
        .route("/api/v1/archive/{year}", get(by_period))
        .route("/api/v1/archive/{year}/{month}", get(by_period))
}

#[derive(Deserialize)]
struct DatePath {
    year: String,
    month: Option<String>,
}

#[derive(Clone, Copy, Debug, Hash, PartialEq, Eq)]
pub(super) struct Period {
    year: u16,
    month: Option<u8>,
}

impl DatePath {
    fn parse(&self) -> Result<Period> {
        // Reject non-calendar paths before they reach either database driver.
        if self.year.len() != 4 || !self.year.bytes().all(|b| b.is_ascii_digit()) {
            return Err(Failure::Missing);
        }
        let year = self.year.parse().map_err(|_| Failure::Missing)?;
        if year == 0 {
            return Err(Failure::Missing);
        }
        let month = self
            .month
            .as_deref()
            .map(|value| {
                if value.len() > 2 || !value.bytes().all(|b| b.is_ascii_digit()) {
                    return Err(Failure::Missing);
                }
                value
                    .parse()
                    .ok()
                    .filter(|n| (1..=12).contains(n))
                    .ok_or(Failure::Missing)
            })
            .transpose()?;
        Ok(Period { year, month })
    }
}

#[derive(Serialize)]
struct Archive {
    years: Vec<YearCount>,
    #[serde(flatten)]
    posts: PostPage,
}

impl Service {
    async fn archive(&self, period: Option<Period>, page: u32) -> Result<Archive> {
        let offset = articles::offset(page)?;
        let posts = match period {
            None => self.window(page, None, None).await?,
            Some(period) => {
                let items = self
                    .db
                    .archive_posts(period.year, period.month, PAGE_SIZE + 1, offset)
                    .await?;
                if items.is_empty() {
                    return Err(Failure::Missing);
                }
                PostPage::new(items, page)?
            }
        };
        // A month page also needs its siblings for navigation.
        let years = self.db.archive_counts(period.map(|p| p.year), None).await?;
        Ok(Archive { years, posts })
    }

    pub(super) async fn archive_html(
        &self,
        lang: Lang,
        period: Option<Period>,
        page: u32,
    ) -> Result<String> {
        let Archive { years, posts } = self.archive(period, page).await?;
        let view = self.page(lang);
        Ok(match period {
            None => view.calendar_index(&years, &posts.items, page, posts.more),
            Some(p) => view.calendar_period(
                years.first().ok_or(Failure::Missing)?,
                p.month,
                &posts.items,
                page,
                posts.more,
            ),
        })
    }
}

async fn index(
    State(s): State<App>,
    Extension(l): Extension<Lang>,
    Query(q): Query<Pagination>,
) -> Result<Response> {
    public::Document::Calendar(l, None, q.page)
        .respond(&s)
        .await
}

async fn period(
    State(s): State<App>,
    Extension(l): Extension<Lang>,
    Path(path): Path<DatePath>,
    Query(q): Query<Pagination>,
) -> Result<Response> {
    let Ok(period) = path.parse() else {
        return Ok(public::not_found(&s, l));
    };
    if let Some(month) = period.month
        && path.month.as_ref().is_some_and(|m| m.len() == 1)
    {
        let path = format!("/archive/{:04}/{month:02}", period.year);
        return Ok(
            Redirect::permanent(&l.path(&rosetta_web::list_path(&path, q.page))).into_response(),
        );
    }
    public::Document::Calendar(l, Some(period), q.page)
        .respond(&s)
        .await
}

async fn stats(State(s): State<App>) -> Result<Json<Success<Vec<YearCount>>>> {
    Ok(ok(s.db.archive_counts(None, None).await?))
}

async fn all(State(s): State<App>, Query(q): Query<Pagination>) -> Result<Json<Success<Archive>>> {
    Ok(ok(s.archive(None, q.page).await?))
}

async fn by_period(
    State(s): State<App>,
    Path(path): Path<DatePath>,
    Query(q): Query<Pagination>,
) -> Result<Json<Success<Archive>>> {
    Ok(ok(s.archive(Some(path.parse()?), q.page).await?))
}

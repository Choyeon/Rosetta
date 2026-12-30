//! Private article snapshots. Both the HTML and JSON restore paths require
//! the version that was visible when the owner reviewed the published text.

use super::*;
use articles::{PAGE_SIZE, Pagination, offset, version};
use rosetta_database::{Revision, RevisionSummary};
use rosetta_web::{Comparison, SelectedRevision};

pub(super) fn routes(l: Lang) -> Router<App> {
    let path = l.path("/admin/posts/{slug}/revisions");
    Router::new()
        .route(&path, get(history))
        .route(&format!("{path}/{{id}}"), get(review))
        .route(&format!("{path}/{{id}}/restore"), post(restore_form))
}

pub(super) fn api() -> Router<App> {
    let path = "/api/v1/posts/{slug}/revisions";
    Router::new()
        .route(path, get(list))
        .route(&format!("{path}/compare"), get(compare))
        .route(&format!("{path}/{{id}}"), get(detail))
        .route(&format!("{path}/{{id}}/restore"), post(restore))
}

#[derive(Serialize)]
struct History {
    current_title: String,
    items: Vec<RevisionSummary>,
    page: u32,
    more: bool,
}

#[derive(Deserialize)]
struct Restore {
    version: String,
}

#[derive(Deserialize)]
struct Pair {
    rev1: i64,
    rev2: i64,
}

#[derive(Deserialize)]
struct Review {
    compare: Option<i64>,
    page: Option<u32>,
}

impl Service {
    async fn history(&self, slug: &str, page: u32) -> Result<History> {
        let start = offset(page)?;
        let current_title = self.db.post_title(slug).await?.ok_or(Failure::Missing)?;
        let mut items = self.db.revisions(slug, PAGE_SIZE + 1, start).await?;
        if items.is_empty() && page > 1 {
            return Err(Failure::Missing);
        }
        let more = items.len() > PAGE_SIZE as usize;
        items.truncate(PAGE_SIZE as usize);
        Ok(History {
            current_title,
            items,
            page,
            more,
        })
    }

    async fn revision(&self, slug: &str, id: i64) -> Result<Revision> {
        self.db.revision(slug, id).await?.ok_or(Failure::Missing)
    }

    async fn restore_revision(
        &self,
        actor: Staff,
        slug: &str,
        id: i64,
        input: &Restore,
    ) -> Result<()> {
        let _guard = self.staff_lock(actor, Some(slug)).await?;
        let revision = self.revision(slug, id).await?;
        self.check_version(slug, Some(&input.version)).await?;
        // The normal update path also snapshots the outgoing text, keeps the
        // publication date and assignments, and recalculates excerpt and word count.
        if !self
            .db
            .update(slug, &revision.summary.title, &revision.body)
            .await?
        {
            return Err(Failure::Missing);
        }
        self.changed();
        self.notify_post(slug, "post.updated");
        Ok(())
    }
}

async fn list(
    State(s): State<App>,
    actor: Staff,
    Path(slug): Path<String>,
    Query(q): Query<Pagination>,
) -> Result<Json<Success<History>>> {
    let _guard = s.staff_lock(actor, Some(&slug)).await?;
    Ok(ok(s.history(&slug, q.page).await?))
}

async fn detail(
    State(s): State<App>,
    actor: Staff,
    Path((slug, id)): Path<(String, i64)>,
) -> Result<Response> {
    let _guard = s.staff_lock(actor, Some(&slug)).await?;
    let revision = s.revision(&slug, id).await?;
    let current = s.db.post(&slug).await?.ok_or(Failure::Missing)?;
    #[derive(Serialize)]
    struct Detail {
        #[serde(flatten)]
        revision: Revision,
        version: String,
    }
    Ok(ok(Detail {
        revision,
        version: version(&current),
    })
    .into_response())
}

#[derive(Serialize)]
struct ComparisonData {
    revision1: Revision,
    revision2: Revision,
}

async fn compare(
    State(s): State<App>,
    actor: Staff,
    Path(slug): Path<String>,
    Query(q): Query<Pair>,
) -> Result<Json<Success<ComparisonData>>> {
    let _guard = s.staff_lock(actor, Some(&slug)).await?;
    if q.rev1 == q.rev2 {
        return Err(Failure::Invalid);
    }
    Ok(ok(ComparisonData {
        revision1: s.revision(&slug, q.rev1).await?,
        revision2: s.revision(&slug, q.rev2).await?,
    }))
}

async fn restore(
    State(s): State<App>,
    actor: Staff,
    Path((slug, id)): Path<(String, i64)>,
    Json(input): Json<Restore>,
) -> Result<Response> {
    s.restore_revision(actor, &slug, id, &input).await?;
    Ok(ok(json!({"slug":slug})).into_response())
}

async fn history(
    State(s): State<App>,
    actor: Staff,
    Extension(l): Extension<Lang>,
    Path(slug): Path<String>,
    Query(q): Query<Review>,
) -> Result<Response> {
    let _guard = s.staff_lock(actor, Some(&slug)).await?;
    let result = match s.history(&slug, q.page.unwrap_or(1)).await {
        Err(Failure::Missing) => return Ok(public::not_found(&s, l)),
        other => other?,
    };
    let selected = if let Some(id) = q.compare {
        let number = match result.items.iter().find(|row| row.id == id) {
            Some(row) => row.revision_number,
            None => match s.db.revision_number(&slug, id).await? {
                Some(number) => number,
                None => return Ok(public::not_found(&s, l)),
            },
        };
        Some(SelectedRevision { id, number })
    } else {
        None
    };
    Ok(Html(s.page(l).history(
        &slug,
        &result.current_title,
        &result.items,
        result.page,
        result.more,
        selected,
    ))
    .into_response())
}

async fn review(
    State(s): State<App>,
    actor: Staff,
    Extension(l): Extension<Lang>,
    Path((slug, id)): Path<(String, i64)>,
    Query(q): Query<Review>,
) -> Result<Response> {
    let _guard = s.staff_lock(actor, Some(&slug)).await?;
    let Some(revision) = s.db.revision(&slug, id).await? else {
        return Ok(public::not_found(&s, l));
    };
    let page = s.page(l);
    let html = if let Some(other) = q.compare {
        let Some(target) = s.db.revision(&slug, other).await?.filter(|_| other != id) else {
            return Ok(public::not_found(&s, l));
        };
        page.revision(&slug, &revision, Comparison::Saved(&target))
    } else {
        let Some(current) = s.db.post(&slug).await? else {
            return Ok(public::not_found(&s, l));
        };
        page.revision(
            &slug,
            &revision,
            Comparison::Published(&current, &version(&current)),
        )
    };
    Ok(Html(html).into_response())
}

async fn restore_form(
    State(s): State<App>,
    actor: Staff,
    Extension(l): Extension<Lang>,
    Path((slug, id)): Path<(String, i64)>,
    Form(input): Form<Restore>,
) -> Result<Response> {
    match s.restore_revision(actor, &slug, id, &input).await {
        Ok(()) => Ok(redirect(l, &format!("/admin/posts/{slug}/edit"))),
        Err(Failure::Missing) => Ok(public::not_found(&s, l)),
        Err(Failure::Stale) => Ok((
            Status::CONFLICT,
            Html(s.page(l).revision_conflict(&slug, id)),
        )
            .into_response()),
        Err(error) => Err(error),
    }
}

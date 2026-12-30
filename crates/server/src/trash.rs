//! Visibility transitions share one write lock with publishing and revision restore.
//! Trash IDs identify a single removal, even when a slug is reused.

use super::*;
use articles::{PAGE_SIZE, content_version, offset, scoped_version};
use rosetta_database::{Restored, TrashEntry, TrashKind};

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Browse {
    page: Option<u32>,
    resource_type: Option<TrashKind>,
}
type Filters = std::result::Result<Query<Browse>, axum::extract::rejection::QueryRejection>;

pub(super) fn routes(l: Lang) -> Router<App> {
    Router::new()
        .route(&l.path("/admin/posts/{slug}/withdraw"), post(withdraw_form))
        .route(&l.path("/admin/posts/{slug}/delete"), post(remove_form))
        .route(&l.path("/admin/trash"), get(index))
        .route(&l.path("/admin/trash/{id}/restore"), post(restore_form))
        .route(&l.path("/admin/trash/{id}/purge"), post(purge_form))
        .route(&l.path("/admin/trash/empty"), post(empty_form))
}

pub(super) fn api() -> Router<App> {
    Router::new()
        .route("/api/v1/posts/{slug}/withdraw", post(withdraw))
        .route("/api/v1/trash", get(list).delete(empty))
        .route("/api/v1/trash/{id}/restore", post(restore))
        .route("/api/v1/trash/{id}", axum::routing::delete(purge))
}

// The task must neither keep a discarded Router alive nor block startup if an
// hourly sweep fails. Reads and restores independently exclude expired entries.
pub(super) fn start_retention(state: &App) {
    let weak = Arc::downgrade(state);
    tokio::spawn(async move {
        loop {
            {
                let Some(s) = weak.upgrade() else { return };
                let _guard = s.writes.lock().await;
                if let Err(error) = s.db.prune_trash().await {
                    tracing::warn!(%error, "trash cleanup failed");
                }
            }
            tokio::time::sleep(Duration::from_secs(3600)).await;
        }
    });
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Snapshot {
    // Empty only for a new, never published draft.
    version: String,
    draft_version: Option<i64>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Purge {
    confirm: String,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Empty {
    confirm: String,
    through_id: i64,
    resource_type: Option<TrashKind>,
}

#[derive(Serialize)]
struct TrashPage {
    items: Vec<TrashEntry>,
    page: u32,
    more: bool,
    total: i64,
    through_id: i64,
}

impl Service {
    async fn trash_page(&self, actor: Staff, q: &Browse) -> Result<TrashPage> {
        let page = q.page.unwrap_or(1);
        let mut items = self
            .db
            .trash_items(actor.scope(), q.resource_type, PAGE_SIZE + 1, offset(page)?)
            .await?;
        if page > 1 && items.is_empty() {
            return Err(Failure::Missing);
        }
        let more = items.len() > PAGE_SIZE as usize;
        items.truncate(PAGE_SIZE as usize);
        // Only the first page offers "empty". Never include records added
        // after the administrator read this page.
        let through_id = if page == 1 {
            items.first().map_or(0, |row| row.id)
        } else {
            0
        };
        Ok(TrashPage {
            items,
            page,
            more,
            through_id,
            total: self.db.trash_total(actor.scope(), q.resource_type).await?,
        })
    }

    async fn withdraw(&self, actor: Staff, slug: &str, snapshot: &Snapshot) -> Result<()> {
        let _guard = self.staff_lock(actor, Some(slug)).await?;
        let post = self.db.post(slug).await?.ok_or(Failure::Missing)?;
        let hash = content_version(&post);
        if scoped_version(post.generation, hash.clone()) != snapshot.version {
            return Err(Failure::Stale);
        }
        if !self
            .db
            .withdraw(slug, &hash, snapshot.draft_version)
            .await?
        {
            return Err(Failure::DraftChanged);
        }
        self.changed();
        self.notify_post(slug, "post.updated");
        Ok(())
    }

    async fn move_to_trash(
        &self,
        actor: Staff,
        slug: &str,
        snapshot: Option<&Snapshot>,
    ) -> Result<i64> {
        let _guard = self.staff_lock(actor, Some(slug)).await?;
        let post = self.db.editor_post(slug).await?;
        let expected_draft = snapshot.and_then(|v| v.draft_version);
        match (post.as_ref(), snapshot) {
            (Some(post), Some(v)) if articles::version(post) != v.version => {
                return Err(Failure::Stale);
            }
            (None, Some(v)) if v.version.is_empty() && expected_draft.is_some() => {}
            (None, _) => return Err(Failure::Missing),
            // Retain the v4 bodyless DELETE only for a live post without a draft.
            (Some(post), None) if post.withdrawn => return Err(Failure::Withdrawn),
            _ => {}
        }
        let id = self
            .db
            .trash_post(slug, expected_draft)
            .await?
            .ok_or(Failure::DraftChanged)?;
        if post.is_some_and(|p| !p.withdrawn) {
            self.changed();
        }
        self.notify_post(slug, "post.deleted");
        Ok(id)
    }

    async fn restore_trash(&self, actor: Staff, id: i64) -> Result<Restored> {
        let _guard = self.staff_lock(actor, None).await?;
        let entry = self
            .db
            .restore_entry_for(actor.scope(), id)
            .await?
            .ok_or(Failure::Missing)?;
        if entry.resource_type == TrashKind::Post {
            self.changed();
        }
        Ok(entry)
    }

    async fn purge_trash(&self, actor: Staff, id: i64, input: &Purge) -> Result<()> {
        if input.confirm != "purge" {
            return Err(Failure::Invalid);
        }
        let _guard = self.staff_lock(actor, None).await?;
        if !self.db.purge_trash_for(actor.scope(), id).await? {
            return Err(Failure::Missing);
        }
        Ok(())
    }

    async fn empty_trash(&self, actor: Staff, input: &Empty) -> Result<u64> {
        if input.confirm != "empty" || input.through_id <= 0 {
            return Err(Failure::Invalid);
        }
        let _guard = self.staff_lock(actor, None).await?;
        Ok(self
            .db
            .empty_selection(actor.scope(), input.resource_type, input.through_id)
            .await?)
    }
}

async fn list(
    State(s): State<App>,
    actor: Staff,
    query: Filters,
) -> Result<Json<Success<TrashPage>>> {
    let Query(q) = query.map_err(|_| Failure::Invalid)?;
    Ok(ok(s.trash_page(actor, &q).await?))
}

async fn withdraw(
    State(s): State<App>,
    actor: Staff,
    Path(slug): Path<String>,
    Json(input): Json<Snapshot>,
) -> Result<Response> {
    s.withdraw(actor, &slug, &input).await?;
    Ok(ok(json!({"slug":slug})).into_response())
}

pub(super) async fn remove(
    State(s): State<App>,
    actor: Staff,
    Path(slug): Path<String>,
    body: Bytes,
) -> Result<Response> {
    let snapshot = if body.is_empty() {
        None
    } else {
        Some(serde_json::from_slice(&body).map_err(|_| Failure::Invalid)?)
    };
    let id = s.move_to_trash(actor, &slug, snapshot.as_ref()).await?;
    Ok(ok(json!({"slug":slug,"id":id})).into_response())
}

async fn restore(State(s): State<App>, actor: Staff, Path(id): Path<i64>) -> Result<Response> {
    Ok(ok(s.restore_trash(actor, id).await?).into_response())
}

async fn purge(
    State(s): State<App>,
    actor: Staff,
    Path(id): Path<i64>,
    Json(input): Json<Purge>,
) -> Result<Response> {
    s.purge_trash(actor, id, &input).await?;
    Ok(ok(json!({"id":id})).into_response())
}

async fn empty(
    State(s): State<App>,
    actor: Staff,
    query: Filters,
    Json(mut input): Json<Empty>,
) -> Result<Response> {
    let Query(q) = query.map_err(|_| Failure::Invalid)?;
    if q.page.is_some()
        || (q.resource_type.is_some()
            && input.resource_type.is_some()
            && q.resource_type != input.resource_type)
    {
        return Err(Failure::Invalid);
    }
    input.resource_type = input.resource_type.or(q.resource_type);
    let deleted = s.empty_trash(actor, &input).await?;
    Ok(ok(json!({"deleted":deleted})).into_response())
}

async fn index(
    State(s): State<App>,
    actor: Staff,
    Extension(l): Extension<Lang>,
    query: Filters,
) -> Result<Response> {
    let Ok(Query(q)) = query else {
        return Ok(public::not_found(&s, l));
    };
    let page = match s.trash_page(actor, &q).await {
        Err(Failure::Missing) => return Ok(public::not_found(&s, l)),
        result => result?,
    };
    Ok(Html(s.page(l).filtered_trash(
        q.resource_type,
        &page.items,
        page.total,
        page.page,
        page.more,
        page.through_id,
    ))
    .into_response())
}

fn notice(s: &Service, l: Lang, error: Failure) -> Response {
    let message = match error {
        Failure::Duplicate => l.text(
            "已有文章或草稿占用这个地址。原记录仍在回收站，空出地址后可再次恢复。",
            "A post or draft uses this address. The original is still in Trash. Free the address and try again.",
            "同じアドレスの記事または下書きがあります。元の記事はゴミ箱に残っています。アドレスを空けてから再度お試しください。",
            "已有文章或草稿佔用這個網址。原紀錄仍在回收站，空出網址後可再次復原。",
        ),
        Failure::Missing => l.text(
            "这条记录已过期或已被处理。请刷新回收站。",
            "This item has expired or has already been handled. Refresh Trash.",
            "この項目は期限切れか、すでに処理されています。ゴミ箱を更新してください。",
            "這筆紀錄已過期或已被處理。請重新整理回收站。",
        ),
        _ => error.message(l),
    };
    let html = if matches!(error, Failure::DraftChanged | Failure::Withdrawn) {
        s.page(l).draft_notice(message)
    } else {
        s.page(l).trash_notice(message)
    };
    (error.details().0, Html(html)).into_response()
}

async fn withdraw_form(
    State(s): State<App>,
    actor: Staff,
    Extension(l): Extension<Lang>,
    Path(slug): Path<String>,
    Form(input): Form<Snapshot>,
) -> Response {
    match s.withdraw(actor, &slug, &input).await {
        Ok(()) => redirect(l, &format!("/admin/drafts/{slug}/edit")),
        Err(e) => notice(&s, l, e),
    }
}

async fn remove_form(
    State(s): State<App>,
    actor: Staff,
    Extension(l): Extension<Lang>,
    Path(slug): Path<String>,
    Form(input): Form<Snapshot>,
) -> Response {
    match s.move_to_trash(actor, &slug, Some(&input)).await {
        Ok(_) => redirect(l, "/admin/trash"),
        Err(e) => notice(&s, l, e),
    }
}

async fn restore_form(
    State(s): State<App>,
    actor: Staff,
    Extension(l): Extension<Lang>,
    Path(id): Path<i64>,
) -> Response {
    match s.restore_trash(actor, id).await {
        Ok(entry) if entry.resource_type == TrashKind::Comment => {
            redirect(l, rosetta_web::MODERATION)
        }
        Ok(entry) => redirect(l, &format!("/admin/posts/{}/edit", entry.slug)),
        Err(e) => notice(&s, l, e),
    }
}

async fn purge_form(
    State(s): State<App>,
    actor: Staff,
    Extension(l): Extension<Lang>,
    Path(id): Path<i64>,
    Form(input): Form<Purge>,
) -> Response {
    match s.purge_trash(actor, id, &input).await {
        Ok(()) => redirect(l, "/admin/trash"),
        Err(e) => notice(&s, l, e),
    }
}

async fn empty_form(
    State(s): State<App>,
    actor: Staff,
    Extension(l): Extension<Lang>,
    Form(input): Form<Empty>,
) -> Response {
    match s.empty_trash(actor, &input).await {
        Ok(_) => redirect(l, rosetta_web::trash_path(input.resource_type)),
        Err(e) => notice(&s, l, e),
    }
}

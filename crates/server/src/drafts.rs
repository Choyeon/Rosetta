//! Private working copies. Only publication changes the public cache generation.

use super::*;
use articles::{
    Article, Fields, Intent, PAGE_SIZE, Pagination, Target, content_version, offset,
    scoped_version, version,
};
use rosetta_database::{DraftInput, DraftSummary, Post, StoredDraft};
use rosetta_web::{Draft, ServerDraft};

pub(super) fn routes(l: Lang) -> Router<App> {
    Router::new()
        .route(&l.path("/admin/drafts"), get(index))
        .route(&l.path("/admin/drafts/{slug}/edit"), get(edit).post(submit))
        .route(&l.path("/admin/drafts/{slug}/discard"), post(discard_form))
}

pub(super) fn api() -> Router<App> {
    Router::new()
        .route("/api/v1/posts/{slug}/edit", get(published))
        .route("/api/v1/drafts", get(list).post(create))
        .route(
            "/api/v1/drafts/{slug}",
            get(detail).put(update).delete(discard),
        )
        .route("/api/v1/drafts/{slug}/publish", post(publish))
}

#[derive(Serialize)]
struct DraftPage {
    items: Vec<DraftSummary>,
    page: u32,
    more: bool,
    total: i64,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Expected {
    version: i64,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Payload {
    #[serde(default)]
    slug: String,
    title: String,
    body: String,
    category: Option<String>,
    tags: Option<Vec<String>>,
    #[serde(default, deserialize_with = "articles::optional_series")]
    series_id: Option<Option<i64>>,
    #[serde(default)]
    series_order: Option<i64>,
    version: Option<i64>,
    base_version: Option<String>,
}

impl From<Payload> for Article {
    fn from(value: Payload) -> Self {
        Self {
            slug: value.slug,
            title: value.title,
            body: value.body,
            category: value.category,
            tags: value.tags,
            series_id: value.series_id,
            series_order: value.series_order,
            version: value.base_version,
            receipt: None,
        }
    }
}

impl Service {
    async fn drafts(&self, actor: Staff, page: u32) -> Result<DraftPage> {
        let mut items = self
            .db
            .drafts_for(actor.scope(), PAGE_SIZE + 1, offset(page)?)
            .await?;
        if items.is_empty() && page > 1 {
            return Err(Failure::Missing);
        }
        let more = items.len() > PAGE_SIZE as usize;
        items.truncate(PAGE_SIZE as usize);
        for draft in &mut items {
            draft.base_version = draft
                .base_version
                .take()
                .map(|v| scoped_version(draft.generation, v));
        }
        Ok(DraftPage {
            items,
            page,
            more,
            total: self.db.draft_count_for(actor.scope()).await?,
        })
    }

    async fn expected_draft(&self, slug: &str, expected: i64) -> Result<StoredDraft> {
        self.db
            .draft(slug)
            .await?
            .filter(|d| d.version == expected)
            .ok_or(Failure::DraftChanged)
    }

    async fn editing_draft(&self, slug: &str) -> Result<(StoredDraft, Option<Post>)> {
        let mut draft = self.db.draft(slug).await?.ok_or(Failure::Missing)?;
        let current = if let Some(base) = draft.base_version.take() {
            let post = self.db.editor_post(slug).await?.ok_or(Failure::Missing)?;
            draft.base_version = Some(scoped_version(post.generation, base));
            Some(post)
        } else {
            None
        };
        Ok((draft, current))
    }

    pub(super) async fn save_draft(
        &self,
        actor: Staff,
        slug: &str,
        form: &Article,
        expected: Option<i64>,
        reviewed: Option<&str>,
    ) -> Result<i64> {
        form.validate(slug, Intent::Draft)?;
        let _guard = self.staff_lock(actor, Some(slug)).await?;
        let previous = match expected {
            Some(token) => Some(self.expected_draft(slug, token).await?),
            None => None,
        };
        let base = previous.as_ref().and_then(|d| d.base_version.as_deref());
        let published = self.db.editor_post(slug).await?;
        let current = published.as_ref().map(content_version);
        // A fresh draft for a published article must identify the text it was
        // based on. An existing draft may move forward only after explicit review.
        if expected.is_none() && reviewed.is_none() && current.is_some() {
            return Err(Failure::Duplicate);
        }
        if previous.is_some() && base.is_some() != current.is_some() {
            return Err(Failure::Stale);
        }
        let matches = match reviewed {
            Some(value) => published
                .as_ref()
                .zip(current.as_ref())
                .is_some_and(|(post, hash)| value == scoped_version(post.generation, hash.clone())),
            None => base == current.as_deref(),
        };
        if !matches {
            return Err(Failure::Stale);
        }
        let category = form
            .category
            .as_deref()
            .or_else(|| match &previous {
                Some(d) => d.category.as_deref(),
                None => published
                    .as_ref()?
                    .category
                    .as_ref()
                    .map(|term| term.slug.as_str()),
            })
            .filter(|s| !s.is_empty());
        let inherited;
        let tags = match (&form.tags, &previous) {
            (Some(tags), _) => tags.as_slice(),
            (None, Some(d)) => &d.tags,
            (None, None) => {
                inherited = published
                    .iter()
                    .flat_map(|p| &p.tags)
                    .map(|term| term.slug.clone())
                    .collect::<Vec<_>>();
                &inherited
            }
        };
        let input = DraftInput {
            slug,
            title: form.title.trim(),
            body: &form.body,
            category,
            tags,
            base_version: current.as_deref(),
        };
        let prior = previous
            .as_ref()
            .map(|d| (d.series_id, d.series_order))
            .or_else(|| published.as_ref().map(|p| (p.series_id, p.series_order)));
        let series = form.placement(&self.db, prior).await?;
        self.db
            .save_draft_in_series(actor.id, input, expected, series)
            .await?
            .ok_or(Failure::DraftChanged)
    }

    pub(super) async fn publish_draft(
        &self,
        actor: Staff,
        slug: &str,
        expected: i64,
        edits: Option<&Article>,
    ) -> Result<()> {
        self.release(Some(actor), slug, expected, edits, None).await
    }

    // The caller holds the writer lock through approval or publication.
    pub(super) async fn checked_draft(&self, slug: &str, expected: i64) -> Result<StoredDraft> {
        let draft = self.expected_draft(slug, expected).await?;
        let base = draft.base_version.as_deref();
        if let Some(base) = base {
            let post = self.db.editor_post(slug).await?.ok_or(Failure::Stale)?;
            if content_version(&post) != base {
                return Err(Failure::Stale);
            }
        }
        Ok(draft)
    }

    pub(super) async fn release(
        &self,
        actor: Option<Staff>,
        slug: &str,
        expected: i64,
        edits: Option<&Article>,
        at: Option<&str>,
    ) -> Result<()> {
        let _guard = match actor {
            Some(actor) => self.staff_lock(actor, Some(slug)).await?,
            None => self.writes.lock().await,
        };
        let draft = self.checked_draft(slug, expected).await?;
        let base = draft.base_version.as_deref();
        // A native publish can include further edits since the last save.
        // Publishing through the API always uses exactly the approved snapshot.
        let saved;
        let form = if let Some(edits) = edits {
            edits
        } else {
            saved = Article {
                title: draft.title,
                body: draft.body,
                slug: draft.slug,
                version: None,
                receipt: None,
                category: None,
                tags: None,
                series_id: None,
                series_order: None,
            };
            &saved
        };
        form.validate(slug, Intent::Publish)?;
        let input = DraftInput {
            slug,
            title: form.title.trim(),
            body: &form.body,
            category: form
                .category
                .as_deref()
                .or(draft.category.as_deref())
                .filter(|s| !s.is_empty()),
            tags: form.tags.as_deref().unwrap_or(&draft.tags),
            base_version: base,
        };
        let series = form
            .placement(&self.db, Some((draft.series_id, draft.series_order)))
            .await?
            .unwrap_or(rosetta_database::SeriesPlacement {
                id: draft.series_id,
                order: draft.series_order,
            });
        if !self
            .db
            .publish_draft_in_series(input, expected, at, Some(series))
            .await?
        {
            return Err(Failure::DraftChanged);
        }
        self.changed();
        self.published(slug);
        Ok(())
    }

    async fn discard_draft(&self, actor: Staff, slug: &str, expected: i64) -> Result<()> {
        let _guard = self.staff_lock(actor, Some(slug)).await?;
        if !self.db.discard_draft(slug, expected).await? {
            if self
                .db
                .draft(slug)
                .await?
                .is_some_and(|draft| draft.version == expected && draft.withdrawn)
            {
                return Err(Failure::Withdrawn);
            }
            return Err(Failure::DraftChanged);
        }
        Ok(())
    }
}

async fn list(
    State(s): State<App>,
    actor: Staff,
    Query(q): Query<Pagination>,
) -> Result<Json<Success<DraftPage>>> {
    Ok(ok(s.drafts(actor, q.page).await?))
}

async fn published(
    State(s): State<App>,
    actor: Staff,
    Path(slug): Path<String>,
) -> Result<Response> {
    let _guard = s.staff_lock(actor, Some(&slug)).await?;
    #[derive(Serialize)]
    struct Published {
        #[serde(flatten)]
        post: Post,
        version: String,
        draft_version: Option<i64>,
    }
    let post = s.db.post(&slug).await?.ok_or(Failure::Missing)?;
    Ok(ok(Published {
        version: version(&post),
        draft_version: s.db.draft_version(&slug).await?,
        post,
    })
    .into_response())
}

async fn detail(State(s): State<App>, actor: Staff, Path(slug): Path<String>) -> Result<Response> {
    let _guard = s.staff_lock(actor, Some(&slug)).await?;
    #[derive(Serialize)]
    struct Detail {
        #[serde(flatten)]
        draft: StoredDraft,
        current_version: Option<String>,
    }
    let (draft, post) = s.editing_draft(&slug).await?;
    let current_version = post.as_ref().map(version);
    Ok(ok(Detail {
        draft,
        current_version,
    })
    .into_response())
}

async fn create(
    State(s): State<App>,
    actor: Staff,
    Json(input): Json<Payload>,
) -> Result<Response> {
    if input.version.is_some() {
        return Err(Failure::Invalid);
    }
    let form = Article::from(input);
    let version = s
        .save_draft(actor, &form.slug, &form, None, form.version.as_deref())
        .await?;
    Ok((
        Status::CREATED,
        ok(json!({"slug":form.slug,"version":version})),
    )
        .into_response())
}

async fn update(
    State(s): State<App>,
    actor: Staff,
    Path(slug): Path<String>,
    Json(input): Json<Payload>,
) -> Result<Response> {
    let token = input.version.ok_or(Failure::Invalid)?;
    let form = Article::from(input);
    let version = s
        .save_draft(actor, &slug, &form, Some(token), form.version.as_deref())
        .await?;
    Ok(ok(json!({"slug":slug,"version":version})).into_response())
}

async fn publish(
    State(s): State<App>,
    actor: Staff,
    Path(slug): Path<String>,
    Json(input): Json<Expected>,
) -> Result<Response> {
    s.publish_draft(actor, &slug, input.version, None).await?;
    Ok(ok(json!({"slug":slug})).into_response())
}

async fn discard(
    State(s): State<App>,
    actor: Staff,
    Path(slug): Path<String>,
    Json(input): Json<Expected>,
) -> Result<Response> {
    s.discard_draft(actor, &slug, input.version).await?;
    Ok(ok(json!({"slug":slug})).into_response())
}

async fn index(
    State(s): State<App>,
    actor: Staff,
    Extension(l): Extension<Lang>,
    Query(q): Query<Pagination>,
) -> Result<Response> {
    let drafts = match s.drafts(actor, q.page).await {
        Err(Failure::Missing) => return Ok(public::not_found(&s, l)),
        result => result?,
    };
    Ok(Html(
        s.page(l)
            .drafts(&drafts.items, drafts.total, drafts.page, drafts.more),
    )
    .into_response())
}

async fn edit(
    State(s): State<App>,
    actor: Staff,
    Extension(l): Extension<Lang>,
    Path(slug): Path<String>,
) -> Result<Response> {
    let _guard = s.staff_lock(actor, Some(&slug)).await?;
    let (draft, current) = match s.editing_draft(&slug).await {
        Err(Failure::Missing) => return Ok(public::not_found(&s, l)),
        result => result?,
    };
    let hash = current.as_ref().map(version);
    let conflict = current
        .as_ref()
        .zip(hash.as_deref())
        .filter(|(_, v)| Some(*v) != draft.base_version.as_deref());
    let values = Draft {
        slug: &slug,
        title: &draft.title,
        body: &draft.body,
        selected_category: draft.category.as_deref().unwrap_or_default(),
        series_id: draft.series_id,
        series_order: draft.series_order,
        selected_tags: &draft.tags,
        editing: draft.base_version.is_some(),
        withdrawn: draft.withdrawn,
        version: draft.base_version.as_deref().unwrap_or_default(),
        scheduled_at: draft.scheduled_at.as_deref(),
        server: Some(ServerDraft {
            version: draft.version,
            saved_at: Some(&draft.saved_at),
            conflict,
        }),
        ..Default::default()
    };
    Ok(articles::editor(&s, actor, l, values)
        .await?
        .into_response())
}

async fn submit(
    State(s): State<App>,
    actor: Staff,
    Extension(l): Extension<Lang>,
    Path(slug): Path<String>,
    Form(fields): Form<Fields>,
) -> Result<Response> {
    articles::save_form(&s, actor, l, Target::Draft(&slug), fields).await
}

async fn discard_form(
    State(s): State<App>,
    actor: Staff,
    Extension(l): Extension<Lang>,
    Path(slug): Path<String>,
    Form(input): Form<Expected>,
) -> Result<Response> {
    match s.discard_draft(actor, &slug, input.version).await {
        Ok(()) => Ok(redirect(l, "/admin/drafts")),
        Err(e) => Ok((e.details().0, Html(s.page(l).draft_notice(e.message(l)))).into_response()),
    }
}

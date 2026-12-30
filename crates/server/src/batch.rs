//! One locked preflight and one database commit, also for mixed draft/live
//! selections. Legacy IDs address the current object. Native requests additionally
//! identify the exact public and private versions that the editor reviewed.
use super::*;
use articles::{PAGE_SIZE, content_version, offset};
use rosetta_database::batch::{Action, Change, Choice, Entry, Filter};
use std::collections::{BTreeSet, HashMap};

mod forms;
pub(super) fn routes(l: Lang) -> Router<App> {
    forms::routes(l)
}

pub(super) fn api() -> Router<App> {
    Router::new()
        .route("/api/v1/admin/posts", get(list))
        .route("/api/v1/admin/posts/batch", post(apply))
        .route("/api/admin/posts/batch", post(legacy_admin))
        .route("/api/blog/posts/batch-status", post(legacy_status))
}

#[derive(Deserialize, Default)]
#[serde(default, deny_unknown_fields)]
struct Browse {
    page: Option<u32>,
    filter: Filter,
    changed: Option<usize>,
    skipped: Option<usize>,
}

#[derive(Serialize)]
struct Index {
    items: Vec<Entry>,
    terms: Vec<Choice>,
    page: u32,
    more: bool,
}

#[derive(Deserialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
struct Selection {
    id: i64,
    revision: i64,
    draft_version: Option<i64>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct RequestBody {
    action: Action,
    items: Vec<Selection>,
    category_id: Option<i64>,
    tag_ids: Option<Vec<i64>>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Legacy {
    action: String,
    post_ids: Vec<i64>,
    category_id: Option<i64>,
    tag_ids: Option<Vec<i64>>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct StatusChange {
    post_ids: Vec<i64>,
    status: String,
}

#[derive(Clone, Copy, PartialEq)]
enum Mode {
    Native,
    Admin,
    Status,
}

struct Batch {
    action: Action,
    ids: Vec<i64>,
    expected: HashMap<i64, Selection>,
    category: Option<i64>,
    tags: Vec<i64>,
    mode: Mode,
}

impl RequestBody {
    fn checked(self) -> Result<Batch> {
        let mut expected = HashMap::new();
        let mut ids = Vec::new();
        for item in self.items {
            if item.revision <= 0 || item.draft_version.is_some_and(|v| v <= 0) {
                return Err(Failure::InvalidBatch);
            }
            ids.push(item.id);
            if expected.insert(item.id, item).is_some() {
                return Err(Failure::InvalidBatch);
            }
        }
        Ok(Batch {
            action: self.action,
            ids,
            expected,
            category: self.category_id,
            tags: self.tag_ids.unwrap_or_default(),
            mode: Mode::Native,
        })
    }
}

impl Batch {
    fn validate(&self) -> Result<()> {
        if !(1..=100).contains(&self.ids.len())
            || self.ids.iter().any(|id| *id <= 0)
            || self.tags.len() > 100
            || self.tags.iter().any(|id| *id <= 0)
        {
            return Err(Failure::InvalidBatch);
        }
        let valid = match self.action {
            Action::MoveCategory => self.category.is_some_and(|id| id > 0) && self.tags.is_empty(),
            Action::AddTag | Action::RemoveTag => self.category.is_none() && !self.tags.is_empty(),
            _ => self.category.is_none() && self.tags.is_empty(),
        };
        if !valid {
            return Err(Failure::InvalidBatch);
        }
        Ok(())
    }

    fn check(&self, rows: &[Entry]) -> Result<()> {
        if rows.is_empty() && self.mode != Mode::Status {
            return Err(Failure::Missing);
        }
        if self.mode == Mode::Native {
            if rows.len() != self.ids.len() {
                return Err(Failure::Missing);
            }
            for row in rows {
                let expected = self.expected.get(&row.id).ok_or(Failure::Missing)?;
                if row.revision != expected.revision {
                    return Err(Failure::Stale);
                }
                if row.draft_version != expected.draft_version {
                    return Err(Failure::DraftChanged);
                }
            }
        }
        Ok(())
    }
}

#[derive(Serialize)]
struct Report {
    affected_count: usize,
    matched_count: usize,
    missing_count: usize,
    unchanged_count: usize,
    changed_ids: Vec<i64>,
}

struct Outcome {
    report: Report,
    entries: Vec<Entry>,
    terms: Vec<Choice>,
}

impl Service {
    async fn batch_index(&self, actor: Staff, q: &Browse) -> Result<Index> {
        let page = q.page.unwrap_or(1);
        let mut items = self
            .db
            .management_posts_for(actor.scope(), q.filter, PAGE_SIZE + 1, offset(page)?)
            .await?;
        if items.is_empty() && page > 1 {
            return Err(Failure::Missing);
        }
        let more = items.len() > PAGE_SIZE as usize;
        items.truncate(PAGE_SIZE as usize);
        Ok(Index {
            items,
            terms: self.db.management_terms().await?,
            page,
            more,
        })
    }

    async fn change_terms(
        &self,
        row: &Entry,
        batch: &Batch,
        terms: &[Choice],
    ) -> Result<Option<Change>> {
        let (old_category, mut tags) = if row.published {
            let post = self.db.post(&row.slug).await?.ok_or(Failure::Missing)?;
            (
                post.category.map(|c| c.slug),
                post.tags
                    .into_iter()
                    .map(|t| t.slug)
                    .collect::<BTreeSet<_>>(),
            )
        } else {
            let draft = self.db.draft(&row.slug).await?.ok_or(Failure::Missing)?;
            (draft.category, draft.tags.into_iter().collect())
        };
        if let Some(id) = batch.category {
            let category = &terms
                .iter()
                .find(|t| t.id == id)
                .ok_or(Failure::Missing)?
                .term
                .slug;
            return Ok(
                (old_category.as_ref() != Some(category)).then(|| Change::Terms {
                    category: Some(category.clone()),
                    tags: None,
                }),
            );
        }
        let before = tags.len();
        for choice in terms {
            if batch.action == Action::AddTag {
                tags.insert(choice.term.slug.clone());
            } else {
                tags.remove(&choice.term.slug);
            }
        }
        if tags.len() > 100 {
            return Err(Failure::InvalidTerm);
        }
        Ok((before != tags.len()).then(|| Change::Terms {
            category: None,
            tags: Some(tags.into_iter().collect()),
        }))
    }

    async fn plan_change(
        &self,
        row: &Entry,
        batch: &Batch,
        terms: &[Choice],
    ) -> Result<Option<Change>> {
        use Action::*;
        let slug = &row.slug;
        Ok(match batch.action {
            // The old status switch never meant "replace my live article
            // with its private, unfinished edits". Only explicit snapshots do.
            Publish
                if row.published && batch.mode == Mode::Status && row.scheduled_at.is_some() =>
            {
                Some(Change::Cancel)
            }
            Publish if row.published && batch.mode != Mode::Native => None,
            Publish if row.draft_version.is_some() => {
                let version = row.draft_version.ok_or(Failure::DraftChanged)?;
                let draft = self.checked_draft(slug, version).await?;
                if draft.title.trim().is_empty() || draft.body.trim().is_empty() {
                    return Err(Failure::IncompletePost);
                }
                Some(Change::Publish(draft))
            }
            Draft if row.published => {
                let post = self.db.post(slug).await?.ok_or(Failure::Missing)?;
                Some(Change::Withdraw(content_version(&post)))
            }
            Draft if row.scheduled_at.is_some() && batch.mode != Mode::Admin => {
                Some(Change::Cancel)
            }
            Delete => Some(Change::Trash),
            Pin | Unpin if row.is_pinned != (batch.action == Pin) => {
                Some(Change::Pin(batch.action == Pin))
            }
            MoveCategory | AddTag | RemoveTag => self.change_terms(row, batch, terms).await?,
            _ => None,
        })
    }

    async fn run_batch(&self, actor: Staff, batch: &Batch, commit: bool) -> Result<Outcome> {
        batch.validate()?;
        let _guard = self.staff_lock(actor, None).await?;
        let mut rows = self.db.selected_posts(&batch.ids).await?;
        if let Some(author) = actor.scope() {
            // The two Python contracts intentionally differ. Only the old
            // administrative endpoint allows cross-author staff actions.
            match batch.mode {
                Mode::Admin => {}
                Mode::Status => rows.retain(|row| row.author_id == author),
                Mode::Native if rows.iter().any(|row| row.author_id != author) => {
                    return Err(Failure::Denied);
                }
                Mode::Native => {}
            }
        }
        batch.check(&rows)?;
        let terms = if batch.category.is_some() || !batch.tags.is_empty() {
            let choices = self.db.management_terms().await?;
            let selected: Vec<_> = choices
                .into_iter()
                .filter(|t| match t.kind.as_str() {
                    "category" => Some(t.id) == batch.category,
                    "tag" => batch.tags.contains(&t.id),
                    _ => false,
                })
                .collect();
            // Legacy tag operations touch the intersection with existing tags.
            // A reviewed selection instead has to resolve every requested term.
            if (batch.category.is_some() && selected.is_empty())
                || (batch.mode == Mode::Native
                    && batch.category.is_none()
                    && selected.len() != batch.tags.iter().collect::<BTreeSet<_>>().len())
            {
                return Err(Failure::Missing);
            }
            selected
        } else {
            Vec::new()
        };
        let mut plan = Vec::new();
        for row in &rows {
            if let Some(change) = self.plan_change(row, batch, &terms).await? {
                plan.push((row, change));
            }
        }
        let report = Report {
            affected_count: plan.len(),
            matched_count: rows.len(),
            missing_count: batch.ids.iter().collect::<BTreeSet<_>>().len() - rows.len(),
            unchanged_count: rows.len() - plan.len(),
            changed_ids: plan.iter().map(|(row, _)| row.id).collect(),
        };
        if commit && !plan.is_empty() {
            if !self.db.apply_batch(&plan).await? {
                return Err(Failure::Stale);
            }
            if plan
                .iter()
                .any(|(row, change)| row.published || matches!(change, Change::Publish(_)))
            {
                self.changed();
            }
            for (row, change) in &plan {
                match change {
                    Change::Publish(_) => self.published(&row.slug),
                    Change::Trash => self.notify_post(&row.slug, "post.deleted"),
                    _ => self.notify_post(&row.slug, "post.updated"),
                }
            }
        }
        Ok(Outcome {
            report,
            entries: rows,
            terms,
        })
    }
}

async fn list(
    State(s): State<App>,
    actor: Staff,
    Query(q): Query<Browse>,
) -> Result<Json<Success<Index>>> {
    Ok(ok(s.batch_index(actor, &q).await?))
}

async fn apply(
    State(s): State<App>,
    actor: Staff,
    Json(input): Json<RequestBody>,
) -> Result<Json<Success<Report>>> {
    Ok(ok(s
        .run_batch(actor, &input.checked()?, true)
        .await?
        .report))
}

async fn legacy_admin(
    State(s): State<App>,
    actor: Staff,
    Json(input): Json<Legacy>,
) -> Result<Response> {
    let Ok(action) = serde_json::from_value::<Action>(json!(input.action)) else {
        if input.action.len() <= 40
            && input
                .action
                .bytes()
                .all(|c| c.is_ascii_alphanumeric() || c == b'_')
        {
            return Ok((
                Status::BAD_REQUEST,
                Json(json!({
                    "success":false, "error_code":"INVALID_ACTION",
                    "message":format!("不支持的操作：{}",input.action)
                })),
            )
                .into_response());
        }
        return Err(Failure::InvalidAction);
    };
    let batch = Batch {
        action,
        ids: input.post_ids,
        expected: HashMap::new(),
        category: input.category_id,
        tags: input.tag_ids.unwrap_or_default(),
        mode: Mode::Admin,
    };
    let report = s.run_batch(actor, &batch, true).await?.report;
    let count = if matches!(action, Action::Publish | Action::Draft | Action::Delete) {
        report.affected_count
    } else {
        report.matched_count
    };
    Ok(Json(json!({
        "success":true, "message":format!("已处理 {count} 篇文章"),
        "affected_count":count, "changed_count":report.affected_count,
        "missing_count":report.missing_count
    }))
    .into_response())
}

async fn legacy_status(
    State(s): State<App>,
    actor: Staff,
    Json(input): Json<StatusChange>,
) -> Result<Response> {
    if input.post_ids.is_empty() {
        return Err(Failure::Invalid);
    }
    let action = match input.status.as_str() {
        "draft" => Action::Draft,
        "published" => Action::Publish,
        "scheduled" => return Err(Failure::InvalidSchedule),
        _ => return Err(Failure::Invalid),
    };
    let batch = Batch {
        action,
        ids: input.post_ids,
        expected: HashMap::new(),
        category: None,
        tags: Vec::new(),
        mode: Mode::Status,
    };
    let report = s.run_batch(actor, &batch, true).await?.report;
    Ok(Json(json!({
        "success":true, "message":"文章状态已批量更新",
        "data":{"updated_count":report.matched_count,"changed_count":report.affected_count}
    }))
    .into_response())
}

use super::*;
use rosetta_web::{BatchPage, BatchReview};

const PATH: &str = "/admin/content/posts";

pub(super) fn routes(l: Lang) -> Router<App> {
    Router::new().route(&l.path(PATH), get(index).post(submit))
}

async fn index(
    State(s): State<App>,
    actor: Staff,
    Extension(l): Extension<Lang>,
    Query(q): Query<Browse>,
) -> Result<Response> {
    let data = match s.batch_index(actor, &q).await {
        Err(Failure::Missing) => return Ok(public::not_found(&s, l)),
        result => result?,
    };
    Ok(Html(s.page(l).batch_list(BatchPage {
        rows: &data.items,
        terms: &data.terms,
        filter: q.filter,
        page: data.page,
        more: data.more,
        receipt: q.changed.zip(q.skipped),
    }))
    .into_response())
}

fn number(value: &str) -> Result<i64> {
    value.parse().map_err(|_| Failure::InvalidBatch)
}

fn selection(value: &str) -> Result<Selection> {
    let mut parts = value.split('.');
    let mut take = || number(parts.next().ok_or(Failure::InvalidBatch)?);
    let id = take()?;
    let revision = take()?;
    let version = take()?;
    if parts.next().is_some() {
        return Err(Failure::InvalidBatch);
    }
    Ok(Selection {
        id,
        revision,
        draft_version: (version != 0).then_some(version),
    })
}

fn parse(fields: articles::Fields) -> Result<(Batch, bool)> {
    let mut items = vec![];
    let mut tags = vec![];
    let mut category = None;
    let mut intent = None;
    let mut action = None;
    for (key, value) in fields {
        match key.as_str() {
            "item" => items.push(selection(&value)?),
            "action" if action.is_none() => {
                action = Some(
                    serde_json::from_value::<Action>(json!(value))
                        .map_err(|_| Failure::InvalidAction)?,
                )
            }
            "intent" if intent.is_none() => intent = Some(value),
            "category_id" if category.is_none() => category = Some(value),
            "tag_ids" => tags.push(number(&value)?),
            _ => return Err(Failure::InvalidBatch),
        }
    }
    if items.len() > PAGE_SIZE as usize {
        return Err(Failure::InvalidBatch);
    }
    let commit = match intent.as_deref() {
        Some("review") => false,
        Some("confirm") => true,
        _ => return Err(Failure::InvalidBatch),
    };
    let action = action.ok_or(Failure::InvalidAction)?;
    // The no-script picker includes controls for every operation. The
    // confirmation form, however, must contain only the reviewed parameters.
    let category_id = if commit || action == Action::MoveCategory {
        category
            .filter(|v| !v.is_empty())
            .as_deref()
            .map(number)
            .transpose()?
    } else {
        None
    };
    let tag_ids = (commit || matches!(action, Action::AddTag | Action::RemoveTag)).then_some(tags);
    Ok((
        RequestBody {
            action,
            items,
            category_id,
            tag_ids,
        }
        .checked()?,
        commit,
    ))
}

async fn handle(s: &Service, actor: Staff, l: Lang, fields: articles::Fields) -> Result<Response> {
    let (batch, commit) = parse(fields)?;
    let result = s.run_batch(actor, &batch, commit).await?;
    let report = result.report;
    if commit {
        return Ok(redirect(
            l,
            &format!(
                "{PATH}?changed={}&skipped={}",
                report.affected_count, report.unchanged_count
            ),
        ));
    }
    Ok(Html(s.page(l).batch_review(BatchReview {
        action: batch.action,
        rows: &result.entries,
        terms: &result.terms,
        changes: &report.changed_ids,
    }))
    .into_response())
}

async fn submit(
    State(s): State<App>,
    actor: Staff,
    Extension(l): Extension<Lang>,
    Form(fields): Form<articles::Fields>,
) -> Response {
    match handle(&s, actor, l, fields).await {
        Ok(response) => response,
        Err(e) => (e.details().0, Html(s.page(l).batch_error(e.message(l)))).into_response(),
    }
}

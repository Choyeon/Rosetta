use super::model::{Change, Problem};
use super::*;
use rosetta_web::pages::Dashboard;
use std::collections::HashMap;

#[derive(Default, Deserialize)]
pub(super) struct Paging {
    page: Option<u32>,
    bin: Option<u32>,
}

async fn render(s: &Service, l: Lang, paging: Paging, error: Option<Problem>) -> Result<Response> {
    let page = paging.page.unwrap_or(1).max(1);
    let bin = paging.bin.unwrap_or(1).max(1);
    let list = s.db.standalone_pages(true, page.into(), 10).await?;
    if i64::from(page) > list.total_pages.max(1) && error.is_none() {
        return Ok(Redirect::to(&l.path(PATH)).into_response());
    }
    let mut trash = s.db.deleted_pages(11, i64::from(bin - 1) * 10).await?;
    let more = trash.len() > 10;
    trash.truncate(10);
    let status = error.as_ref().map_or(Status::OK, Problem::status);
    let html = s.page(l).page_manager(Dashboard {
        list,
        trash,
        bin,
        more,
        error: status.as_u16(),
    });
    Ok((status, Html(html)).into_response())
}

pub(super) async fn manage(
    State(s): State<App>,
    _: Staff,
    Extension(l): Extension<Lang>,
    Query(q): Query<Paging>,
) -> Result<Response> {
    render(&s, l, q, None).await
}

pub(super) async fn submit(
    State(s): State<App>,
    a: Staff,
    h: HeaderMap,
    Extension(l): Extension<Lang>,
    Query(q): Query<Paging>,
    Form(fields): Form<HashMap<String, String>>,
) -> Result<Response> {
    let id = fields
        .get("id")
        .map(|v| v.parse::<i64>())
        .transpose()
        .map_err(|_| Failure::Invalid)?;
    let rev = fields
        .get("revision")
        .map(|v| v.parse::<i64>())
        .transpose()
        .map_err(|_| Failure::Invalid)?;
    let op = match fields.get("action").map(String::as_str) {
        Some("restore") => Change::Restore(id.ok_or(Failure::Invalid)?),
        Some("delete") if fields.get("confirm").is_some_and(|s| s == "yes") && rev.is_some() => {
            Change::Delete(id.ok_or(Failure::Invalid)?)
        }
        Some("save") if id.is_none() || rev.is_some() => {
            let mut patch = model::Payload::new();
            for name in ["title", "content"] {
                let map = rosetta_web::LANGUAGES
                    .iter()
                    .filter_map(|(key, _)| {
                        fields
                            .get(&format!("{name}_{key}"))
                            .map(|value| (key.to_string(), json!(value)))
                    })
                    .collect::<model::Payload>();
                if map.is_empty() {
                    return Err(Failure::Invalid);
                }
                patch.insert(name.into(), map.into());
            }
            for key in ["slug", "status"] {
                patch.insert(key.into(), json!(fields.get(key)));
            }
            Change::Save {
                id,
                patch,
                form: true,
            }
        }
        _ => return Err(Failure::Invalid),
    };
    match model::change(&s, a, &h, op, rev).await {
        Ok(_) => Ok(Redirect::to(&l.path(PATH)).into_response()),
        Err(Problem::Service(e)) => Err(e),
        Err(problem) => render(&s, l, q, Some(problem)).await,
    }
}

use super::*;
use rosetta_web::webhooks::{Content, PATH, Panel, url};

pub(crate) fn routes(l: Lang) -> Router<App> {
    Router::new().route(&l.path(PATH), get(index).post(submit))
}

fn selected(q: &Params) -> Outcome<Option<i64>> {
    q.get("endpoint")
        .map(|v| number(v, "query.endpoint"))
        .transpose()
}

async fn render(s: &Service, l: Lang, q: &Params, invalid: bool) -> Outcome<Response> {
    let (page, _) = window(q, 20)?;
    let offset = (page - 1)
        .checked_mul(20)
        .ok_or_else(|| Issue::Field("query.page".into()))?;
    let endpoint = selected(q)?;
    let (content, total) = if let Some(id) = endpoint {
        let ep = s.db.webhook(id).await?.ok_or(Issue::Missing(MISSING))?;
        let (rows, n) =
            s.db.webhook_deliveries(id, 20, offset)
                .await?
                .ok_or(Issue::Missing(MISSING))?;
        (Content::History(ep, rows), n)
    } else {
        let (rows, n) = s.db.webhooks(20, offset).await?;
        (Content::Endpoints(rows), n)
    };
    let pages = activities::pages_count(total, 20);
    if page > pages.max(1) && !invalid {
        return Ok(Redirect::to(&url(l, endpoint, 1)).into_response());
    }
    let html = s.page(l).webhooks(Panel {
        content,
        page,
        pages,
        total,
        invalid,
        events: EVENTS,
    });
    Ok((
        if invalid {
            Status::UNPROCESSABLE_ENTITY
        } else {
            Status::OK
        },
        Html(html),
    )
        .into_response())
}

async fn index(
    State(s): State<App>,
    Extension(l): Extension<Lang>,
    _: Staff,
    Query(q): Query<Params>,
) -> Outcome<Response> {
    render(&s, l, &q, false).await
}

fn fields(form: &Params) -> Outcome<Value> {
    let events = EVENTS
        .iter()
        .filter_map(|(k, _)| form.contains_key(&format!("event.{k}")).then_some(k))
        .collect::<Vec<_>>();
    let mut input = json!({"name":form.get("name"),"url":form.get("url"),"provider":form.get("provider"),
        "active":form.contains_key("active"),"events":events});
    let secret = form.get("secret").map_or("", String::as_str).trim();
    if form.contains_key("clear") && !secret.is_empty() {
        return Err(Issue::field("secret"));
    }
    if form.contains_key("clear") || !secret.is_empty() {
        input["secret"] = json!(secret);
    }
    Ok(input)
}

async fn change(
    s: &Service,
    actor: Staff,
    form: &Params,
    endpoint: Option<i64>,
) -> Outcome<Option<i64>> {
    let id = form.get("id").map(|v| key(v)).transpose()?;
    let required = || id.ok_or_else(|| Issue::field("id"));
    match form.get("action").map(String::as_str) {
        Some("save") => {
            save(s, actor, id, fields(form)?).await?;
        }
        Some("toggle") => {
            let id = required()?;
            let ep = s.db.webhook(id).await?.ok_or(Issue::Missing(MISSING))?;
            save(s, actor, Some(id), json!({"active":!ep.active})).await?;
        }
        Some("delete") if form.get("confirm").is_some_and(|v| v == "on") => {
            delete(s, actor, required()?).await?;
        }
        Some(action @ ("test" | "simulate")) => {
            let event = if action == "test" {
                "test"
            } else {
                form.get("event")
                    .map(String::as_str)
                    .filter(|v| EVENTS.iter().any(|(k, _)| k == v))
                    .ok_or_else(|| Issue::field("event"))?
            };
            let id = required()?;
            dispatch(s, actor, synthetic(id, event)?).await?;
            return Ok(Some(id));
        }
        Some("retry") => {
            dispatch(s, actor, Dispatch::Retry(required()?)).await?;
            return Ok(endpoint);
        }
        _ => return Err(Issue::field("action")),
    }
    Ok(None)
}

async fn submit(
    State(s): State<App>,
    Extension(l): Extension<Lang>,
    actor: Staff,
    h: HeaderMap,
    Query(q): Query<Params>,
    Form(form): Form<Params>,
) -> Outcome<Response> {
    let (page, _) = window(&q, 20)?;
    let endpoint = selected(&q)?;
    let result = {
        let _guard = s.active_staff_lock(actor, &h).await?;
        change(&s, actor, &form, endpoint).await
    };
    match result {
        Ok(dest) => Ok(
            Redirect::to(&url(l, dest, if dest == endpoint { page } else { 1 })).into_response(),
        ),
        Err(Issue::Field(_) | Issue::Invalid(_)) => render(&s, l, &q, true).await,
        Err(e) => Err(e),
    }
}

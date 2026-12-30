use super::*;
use rosetta_web::activities::Timeline;

pub(crate) fn routes(l: Lang) -> Router<App> {
    Router::new()
        .route(&l.path(PUBLIC), get(index).post(submit))
        .route(&l.path(ADMIN), get(manage).post(change))
}

async fn render(
    s: &Service,
    l: Lang,
    q: &Params,
    admin: bool,
    signed_in: bool,
    invalid: bool,
) -> Outcome<Response> {
    let f = filter(q, admin)?;
    let page = q
        .get("page")
        .and_then(|v| v.parse::<i32>().ok())
        .unwrap_or(1)
        .max(1) as i64;
    let (rows, total) = fetch(s, &f, page, 20).await?;
    let pages = pages_count(total, 20);
    if page > 1 && page > pages {
        let mut response = Redirect::permanent(&f.url(l, admin, 1)).into_response();
        *response.status_mut() = Status::MOVED_PERMANENTLY;
        return Ok(response);
    }
    let html = s.page(l).timeline(Timeline {
        rows: &rows,
        filter: &f,
        page,
        pages,
        admin,
        signed_in,
        invalid,
    });
    let status = if invalid {
        Status::UNPROCESSABLE_ENTITY
    } else {
        Status::OK
    };
    Ok((status, Html(html)).into_response())
}

async fn index(
    State(s): State<App>,
    Extension(l): Extension<Lang>,
    Query(q): Query<Params>,
    h: HeaderMap,
) -> Outcome<Response> {
    render(&s, l, &q, false, viewer(&s, &h).await?.is_some(), false).await
}
async fn manage(
    State(s): State<App>,
    Extension(l): Extension<Lang>,
    _: Staff,
    Query(q): Query<Params>,
) -> Outcome<Response> {
    render(&s, l, &q, true, true, false).await
}

fn key(form: &Params) -> Outcome<i64> {
    id(form.get("id").ok_or_else(|| Issue::field("id"))?)
}
fn back(l: Lang, q: &Params, admin: bool) -> Outcome<Response> {
    let page = q
        .get("page")
        .and_then(|v| v.parse::<i32>().ok())
        .unwrap_or(1)
        .max(1);
    Ok(Redirect::to(&filter(q, admin)?.url(l, admin, page.into())).into_response())
}
async fn submit(
    State(s): State<App>,
    Extension(l): Extension<Lang>,
    Query(q): Query<Params>,
    h: HeaderMap,
    Form(form): Form<Params>,
) -> Outcome<Response> {
    match form.get("action").map(String::as_str) {
        Some("like") => {
            increment(&s, key(&form)?).await?;
            back(l, &q, false)
        }
        Some("publish") => {
            let _guard = s.writes.lock().await;
            let user = s.current(&h).await?;
            let input = json!({"content":{(LANGUAGES[l as usize].0):form.get("content")}});
            let Ok(fields) = changes(input, true) else {
                return render(&s, l, &q, false, true, true).await;
            };
            save(
                &s,
                Write::New {
                    author_id: user.id,
                    fields,
                },
            )
            .await?;
            Ok(redirect(l, PUBLIC))
        }
        _ => Err(Issue::field("action")),
    }
}

async fn change(
    State(s): State<App>,
    Extension(l): Extension<Lang>,
    actor: Staff,
    h: HeaderMap,
    Query(q): Query<Params>,
    Form(form): Form<Params>,
) -> Outcome<Response> {
    filter(&q, true)?;
    let _guard = s.active_staff_lock(actor, &h).await?;
    match form.get("action").map(String::as_str) {
        Some("delete") => delete(&s, key(&form)?).await?,
        Some("toggle") => {
            save(&s, Write::Toggle(key(&form)?)).await?;
        }
        Some("save") => {
            let content = LANGUAGES
                .iter()
                .filter_map(|(code, _)| {
                    form.get(*code)
                        .filter(|s| !s.trim().is_empty())
                        .map(|v| ((*code).to_owned(), v.clone()))
                })
                .collect::<Content>();
            let input = json!({"content":content,"type":form.get("type"),"is_published":form.contains_key("is_published")});
            let new = !form.contains_key("id");
            let Ok(fields) = changes(input, new) else {
                return render(&s, l, &q, true, true, true).await;
            };
            let op = if new {
                Write::New {
                    author_id: actor.id,
                    fields,
                }
            } else {
                Write::Edit(key(&form)?, fields)
            };
            save(&s, op).await?;
        }
        _ => return Err(Issue::field("action")),
    }
    back(l, &q, true)
}

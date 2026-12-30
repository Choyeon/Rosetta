use super::*;
use rosetta_web::voting::{Filter, PATH};

pub(crate) fn routes(l: Lang) -> Router<App> {
    Router::new().route(&l.path(PATH), get(index).post(submit))
}

fn params(q: &Params) -> Outcome<(Filter, i64)> {
    let (active, post) = filter(q)?;
    let page = q
        .get("page")
        .and_then(|v| v.parse::<i32>().ok())
        .unwrap_or(1)
        .max(1);
    Ok((Filter { active, post }, page.into()))
}

async fn render(
    s: &Service,
    l: Lang,
    f: Filter,
    page: i64,
    error: Option<&str>,
) -> Outcome<Response> {
    let (rows, total) =
        s.db.polls(f.active, f.post, true, 12, (page - 1) * 12)
            .await?;
    let pages = activities::pages_count(total, 12);
    if page > 1 && page > pages {
        return Ok(Redirect::to(&f.url(l, 1)).into_response());
    }
    let status = if error.is_some() {
        Status::UNPROCESSABLE_ENTITY
    } else {
        Status::OK
    };
    Ok((
        status,
        Html(s.page(l).poll_manager(&rows, f, page, pages, error)),
    )
        .into_response())
}

async fn index(
    State(s): State<App>,
    Extension(l): Extension<Lang>,
    _: Staff,
    Query(q): Query<Params>,
) -> Outcome<Response> {
    let (f, page) = params(&q)?;
    render(&s, l, f, page, None).await
}

async fn apply(s: &Service, form: &Params) -> Outcome<Saved> {
    let key = form.get("id").map(|v| id(v)).transpose()?;
    let input = match (form.get("action").map(String::as_str), key) {
        (Some("delete"), Some(key)) => {
            delete(s, key).await?;
            return Ok(Saved::Id(key));
        }
        (Some(act @ ("close" | "open")), Some(_)) => json!({"is_active":act=="open"}),
        (Some("save"), _) => {
            let post = form
                .get("post_id")
                .filter(|v| !v.trim().is_empty())
                .map(|v| number(v, "body.post_id"))
                .transpose()?;
            let mut payload = json!({"title":form.get("title"),"description":form.get("description").filter(|v|!v.trim().is_empty()),"post_id":post,
                "is_active":form.contains_key("is_active"),"show_results":form.contains_key("show_results"),"allow_multiple":form.contains_key("allow_multiple")});
            if let Some(raw) = form.get("choices") {
                payload["choices"] = json!(
                    raw.lines()
                        .map(str::trim)
                        .filter(|v| !v.is_empty())
                        .collect::<Vec<_>>()
                );
            }
            payload
        }
        _ => return Err(Issue::field("action")),
    };
    store(s, key, &input).await
}
async fn submit(
    State(s): State<App>,
    Extension(l): Extension<Lang>,
    actor: Staff,
    h: HeaderMap,
    Query(q): Query<Params>,
    Form(form): Form<Params>,
) -> Outcome<Response> {
    let (f, page) = params(&q)?;
    let saved = {
        let _guard = s.active_staff_lock(actor, &h).await?;
        apply(&s, &form).await
    };
    let error = match saved {
        Ok(Saved::Id(_)) => return Ok(Redirect::to(&f.url(l, page)).into_response()),
        Ok(Saved::Missing) => return Err(MISSING),
        Ok(Saved::MissingPost) => l.text(
            "绑定的文章不存在",
            "Post not found",
            "記事が見つかりません",
            "綁定的文章不存在",
        ),
        Err(Issue::Field(_)) => l.text(
            "请检查标题、说明、选项和文章编号。",
            "Check the title, description, choices and post ID.",
            "タイトル、説明、選択肢と記事 ID を確認してください。",
            "請檢查標題、說明、選項和文章編號。",
        ),
        Err(e) => return Err(e),
    };
    render(&s, l, f, page, Some(error)).await
}

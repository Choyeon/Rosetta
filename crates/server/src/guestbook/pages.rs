use super::*;
use rosetta_web::guestbook::{ADMIN, Board, PUBLIC, STATES, url};

pub(crate) fn routes(l: Lang) -> Router<App> {
    Router::new()
        .route(&l.path(PUBLIC), get(index).post(submit))
        .route(&l.path(ADMIN), get(manage).post(change))
}

pub(super) async fn captcha() -> impl IntoResponse {
    (
        [(header::CONTENT_TYPE, "text/javascript; charset=utf-8")],
        include_str!("captcha.js"),
    )
}

fn filters(q: &Params) -> (&str, &str) {
    let status = q
        .get("status")
        .map(String::as_str)
        .filter(|s| STATES.contains(s))
        .unwrap_or("all");
    let keyword = q
        .get("keyword")
        .map(String::as_str)
        .filter(|s| !s.contains('\0') && s.chars().count() <= 254)
        .unwrap_or("");
    (status, keyword)
}

fn page(q: &Params) -> i64 {
    i64::from(
        q.get("page")
            .and_then(|n| n.parse::<u32>().ok())
            .unwrap_or(1)
            .max(1),
    )
}

impl Error {
    fn notice(&self, l: Lang) -> &'static str {
        match self {
            Self::Issue(Issue::Service(e)) => e.message(l),
            Self::Issue(_) => l.text(
                "请检查填写的内容。",
                "Check the form fields.",
                "入力内容を確認してください。",
                "請檢查填寫的內容。",
            ),
            Self::Disabled => l.text(
                "留言板已关闭。",
                "The guestbook is closed.",
                "投稿を受け付けていません。",
                "留言板已關閉。",
            ),
            Self::Missing => l.text(
                "留言不存在。",
                "Message not found.",
                "投稿が見つかりません。",
                "留言不存在。",
            ),
            Self::Frequent => l.text(
                "请等待 30 秒后再留言。",
                "Please wait 30 seconds before posting again.",
                "30 秒後に再投稿してください。",
                "請等待 30 秒後再留言。",
            ),
            Self::Limit(_) => Failure::Busy.message(l),
        }
    }
}

async fn render(
    s: &Service,
    l: Lang,
    h: &HeaderMap,
    q: &Params,
    admin: bool,
    error: Option<Error>,
) -> Outcome<Response> {
    let user = viewer(s, h).await?;
    if admin {
        require_staff(user.as_ref())?;
    }
    let (status, keyword) = if admin { filters(q) } else { ("approved", "") };
    let state = admin.then_some(status);
    let page = page(q);
    let size = if admin { 20 } else { 10 };
    let filter = Filter {
        status: Some(status),
        keyword: Some(keyword),
        include_trashed: false,
    };
    let (rows, total) =
        s.db.guestbook(user.as_ref(), filter, size, (page - 1) * size)
            .await?;
    let pages = pages_count(total, size);
    if page > 1 && page > pages && error.is_none() {
        let mut redirect = Redirect::permanent(&url(l, state, keyword, 1)).into_response();
        *redirect.status_mut() = Status::MOVED_PERMANENTLY;
        return Ok(redirect);
    }
    let enabled = !admin && submission::enabled(s).await?;
    let captcha = enabled && user.is_none() && s.current_comment_policy().await?.captcha;
    let html = s.page(l).guestbook(Board {
        rows: &rows,
        page,
        pages,
        state,
        keyword,
        name: user
            .as_ref()
            .map(|u| u.nickname.as_deref().unwrap_or(&u.username)),
        enabled,
        captcha,
        submitted: q.get("submitted").map(String::as_str).filter(|s| {
            !admin && error.is_none() && matches!(*s, "pending" | "approved" | "rejected")
        }),
        error: error.as_ref().map(|e| e.notice(l)),
    });
    let mut response = Html(html).into_response();
    if let Some(error) = error {
        let failure = error.into_response();
        *response.status_mut() = failure.status();
        if let Some(delay) = failure.headers().get(header::RETRY_AFTER) {
            response
                .headers_mut()
                .insert(header::RETRY_AFTER, delay.clone());
        }
    }
    Ok(response)
}

async fn index(
    State(s): State<App>,
    Extension(l): Extension<Lang>,
    h: HeaderMap,
    Query(q): Query<Params>,
) -> Outcome<Response> {
    render(&s, l, &h, &q, false, None).await
}

async fn manage(
    State(s): State<App>,
    Extension(l): Extension<Lang>,
    h: HeaderMap,
    Query(q): Query<Params>,
    _: Staff,
) -> Outcome<Response> {
    render(&s, l, &h, &q, true, None).await
}

async fn submit(
    State(s): State<App>,
    Extension(l): Extension<Lang>,
    h: HeaderMap,
    peer: Peer,
    Query(q): Query<Params>,
    Form(mut form): Form<Params>,
) -> Outcome<Response> {
    let ip = address(peer);
    let result: Outcome<_> = async {
        match form.remove("action").as_deref() {
            Some("like") => {
                let id = entry_id(form.get("id").ok_or_else(|| Issue::field("id"))?)?;
                increment(&s, ip, id).await?;
                Ok(url(l, None, "", page(&q)))
            }
            Some("publish") => {
                s.guestbook_limits.post(ip).await?;
                let input =
                    serde_json::from_value(json!(form)).map_err(|_| Issue::field("body"))?;
                let entry = submission::save(&s, &h, ip, input).await?;
                Ok(format!("{}?submitted={}", l.path(PUBLIC), entry.status))
            }
            _ => Err(Issue::field("action").into()),
        }
    }
    .await;
    match result {
        Ok(path) => Ok(Redirect::to(&path).into_response()),
        Err(e) => render(&s, l, &h, &q, false, Some(e)).await,
    }
}

async fn change(
    State(s): State<App>,
    Extension(l): Extension<Lang>,
    h: HeaderMap,
    actor: Staff,
    Query(q): Query<Params>,
    Form(form): Form<Vec<(String, String)>>,
) -> Outcome<Response> {
    let result: Outcome<_> = async {
        let mut ids = Vec::new();
        let mut action = None;
        let mut single = true;
        for (field, value) in form {
            match field.as_str() {
                "batch" if value == "1" => single = false,
                "id" => ids.push(entry_id(&value)?),
                "action" if action.is_none() => {
                    action = Some(
                        serde_json::from_value(Value::String(value))
                            .map_err(|_| Issue::field("action"))?,
                    )
                }
                _ => return Err(Issue::field("body").into()),
            }
        }
        if single && ids.len() != 1 {
            return Err(Issue::field("id").into());
        }
        let op = Batch {
            ids,
            action: action.ok_or_else(|| Issue::field("action"))?,
        };
        moderate(&s, &h, actor, op, single).await
    }
    .await;
    match result {
        Ok(_) => {
            let (state, keyword) = filters(&q);
            Ok(Redirect::to(&url(l, Some(state), keyword, page(&q))).into_response())
        }
        Err(e) => render(&s, l, &h, &q, true, Some(e)).await,
    }
}

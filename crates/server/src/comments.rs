//! Guest and signed-in comments and replies. Neither the account list nor a reader's
//! pending comments participate in the shared article cache.
use super::*;
use rosetta_database::{AccountStats, Comment, CommentWrite, ReadingTarget};

pub(super) mod captcha;
pub(super) mod friend_links;
pub(super) mod likes;
pub(super) mod policy;
pub(super) mod reactions;
pub(super) mod reports;
pub(super) mod settings;
pub(super) mod tree;

const PAGE: &str = "/account/comments";

pub(super) fn api() -> Router<App> {
    Router::new()
        .route("/api/blog/posts/{slug}/comments", get(tree::fetch))
        .route("/api/posts/{slug}/comments", get(roots).post(create))
        .route("/api/v1/posts/{slug}/comments", get(roots).post(create))
        .merge(reactions::api())
        .merge(captcha::api())
        .route(
            "/api/v1/posts/{slug}/comments/settings",
            axum::routing::patch(settings::update),
        )
        .route("/api/comments/{id}/report", post(reports::create))
        .route("/api/v1/comments/{id}/report", post(reports::create))
        .route("/api/comments/{id}/like", post(likes::like))
        .route("/api/v1/comments/{id}/like", post(likes::like))
        .route("/api/comments/{id}/replies", get(replies))
        .route("/api/v1/comments/{id}/replies", get(replies))
        .route("/api/comments/{id}", axum::routing::delete(delete_own))
        .route("/api/v1/comments/{id}", axum::routing::delete(delete_own))
        .route("/api/blog/users/me/comments", get(mine))
        .route("/api/v1/users/me/comments", get(mine))
        .route("/api/blog/users/me/stats", get(stats))
        .route("/api/v1/users/me/stats", get(stats))
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
#[derive(Default)]
pub(crate) struct Input {
    author_name: Option<String>,
    author_email: Option<String>,
    author_website: Option<String>,
    qq: Option<String>,
    github: Option<String>,
    avatar_source: Option<String>,
    author_avatar_source: Option<String>,
    captcha_key: Option<String>,
    captcha_code: Option<String>,
    confirm: Option<String>,
    content: String,
    parent_id: Option<i64>,
}

// Python comments treat an all-digit segment as a row number. The v1 API
// always addresses a slug, even if that slug is all digits.
fn address(raw: &str, legacy: bool) -> Result<ReadingTarget<'_>> {
    if legacy && raw.bytes().all(|b| b.is_ascii_digit()) {
        return raw
            .parse()
            .ok()
            .filter(|&id| id > 0)
            .map(ReadingTarget::Id)
            .ok_or(Failure::Missing);
    }
    if !articles::valid_slug(raw) {
        return Err(Failure::Missing);
    }
    Ok(ReadingTarget::Slug(raw, None))
}

fn with_retry(mut response: Response) -> Response {
    if response.status() == Status::TOO_MANY_REQUESTS {
        response
            .headers_mut()
            .insert(header::RETRY_AFTER, HeaderValue::from_static("30"));
    }
    response
}

fn error(failure: Failure, legacy: bool, l: Lang) -> Response {
    if legacy {
        match failure {
            Failure::Missing => {
                let message = l.text(
                    "文章不存在",
                    "Post not found",
                    "記事が見つかりません",
                    "文章不存在",
                );
                let body = json!({"success":false,"error_code":"POST_NOT_FOUND","message":message});
                return (Status::NOT_FOUND, Json(body)).into_response();
            }
            Failure::Invalid => return legacy_read::error(failure, l, Vec::new()),
            _ => {}
        }
    }
    with_retry(history::error(failure, legacy, l))
}

async fn write(
    s: &Service,
    user: Option<&User>,
    target: ReadingTarget<'_>,
    stamp: Option<&[u8]>,
    input: &Input,
    ip: std::net::IpAddr,
) -> Result<Comment> {
    // Resolve settings before acquiring the database writer's connection.
    let policy = s.current_comment_policy().await?;
    let writer =
        s.db.comment_writer(user, target)
            .await?
            .ok_or(Failure::Missing)?;
    if let Some(stamp) = stamp {
        let ReadingTarget::Slug(slug, _) = target else {
            return Err(Failure::Invalid);
        };
        if history::edition(user.map_or(0, |u| u.id), slug, writer.generation).as_bytes() != stamp {
            return Err(Failure::Stale);
        }
    }
    if input.content.chars().count() > 3000
        || input.content.trim().chars().count() < 2
        || input.captcha_key.as_ref().is_some_and(|v| v.len() > 64)
        || input
            .captcha_code
            .as_ref()
            .is_some_and(|v| v.chars().count() > 10)
    {
        return Err(Failure::Invalid);
    }
    policy.check(writer.allowed(), user.is_none(), input)?;
    let guest = if user.is_none() {
        if policy.captcha {
            s.challenges
                .consume(
                    input.captcha_key.as_deref().unwrap_or_default(),
                    input.captcha_code.as_deref().unwrap_or_default(),
                )
                .await?;
        }
        Some(input.guest(ip)?)
    } else {
        if input.has_identity() {
            return Err(Failure::Invalid);
        }
        None
    };
    match writer
        .submit(
            guest,
            input.parent_id,
            &input.content,
            policy.decision(&input.content),
        )
        .await?
    {
        CommentWrite::Closed => Err(Failure::PostClosed),
        CommentWrite::ParentMissing => Err(Failure::ParentMissing),
        CommentWrite::WrongPost => Err(Failure::ParentWrongPost),
        CommentWrite::TooDeep => Err(Failure::ReplyTooDeep),
        CommentWrite::Created(row) => Ok(*row),
        CommentWrite::Missing => Err(Failure::Missing),
        CommentWrite::Invalid => Err(Failure::Invalid),
        CommentWrite::TooFrequent => Err(Failure::CommentFrequent),
    }
}

async fn create(
    State(s): State<App>,
    peer: likes::Peer,
    uri: axum::http::Uri,
    Path(raw): Path<String>,
    Query(q): Query<Vec<(String, String)>>,
    headers: HeaderMap,
    body: std::result::Result<Json<Input>, axum::extract::rejection::JsonRejection>,
) -> Response {
    let l = public::query_language(&q, &headers);
    let legacy = uri.path().starts_with("/api/posts/");
    let ip = likes::address(peer);
    let user = match viewer(&s, &headers).await {
        Ok(user) => user,
        Err(e) => return error(e, legacy, l),
    };
    if user.is_none()
        && let Some(res) = likes::throttle(&s, &s.guest_attempts, ip, l, false).await
    {
        return res;
    }
    let result: Result<_> = async {
        let Json(input) = body.map_err(|_| Failure::Invalid)?;
        if input.confirm.is_some(){return Err(Failure::Invalid)}
        let stamp = headers.get("x-rosetta-edition").map(HeaderValue::as_bytes);
        let target = address(&raw, legacy)?;
        let _guard=s.writes.lock().await;
        let row=write(&s,user.as_ref(),target,stamp,&input,ip).await?;
        Ok(json!({
            "id": row.id, "post_id": row.post_id, "user_id": user.map(|u|u.id), "parent_id": row.parent_id,
            "author_website":row.author_website,"is_guest":row.is_guest,
            "author_name": row.author_name, "content": row.content, "status": row.status,
            "created_at": row.created_at, "is_pinned": false, "likes_count": row.likes_count,
            "reply_total": 0, "replies": []
        }))
    }
    .await;
    match result {
        Ok(data) if legacy => (Status::CREATED, Json(data)).into_response(),
        Ok(data) => (Status::CREATED, ok(data)).into_response(),
        Err(e) => error(e, legacy, l),
    }
}

async fn delete_own(
    State(s): State<App>,
    uri: axum::http::Uri,
    Path(raw): Path<String>,
    Query(q): Query<Vec<(String, String)>>,
    headers: HeaderMap,
    body: Bytes,
) -> Response {
    let legacy = uri.path().starts_with("/api/comments/");
    let result = async {
        let _guard = s.writes.lock().await;
        let actor = s.current(&headers).await?;
        let (id, version) = moderation::removal(&raw, &q, &body, &headers)?;
        s.db.delete_own_comment(&actor, id, version)
            .await?
            .map_err(moderation::refusal)?;
        Ok(id)
    }
    .await;
    match result {
        Ok(_) if legacy => {
            Json(json!({"success":true,"message":"评论已移入回收站"})).into_response()
        }
        Ok(id) => ok(json!({"id":id})).into_response(),
        Err(e) => error(e, legacy, public::query_language(&q, &headers)),
    }
}

async fn viewer(s: &Service, headers: &HeaderMap) -> Result<Option<User>> {
    match s.current(headers).await {
        Ok(user) => Ok(Some(user)),
        Err(Failure::Unauthorized) => Ok(None),
        Err(e) => Err(e),
    }
}

fn include_unapproved(q: &[(String, String)]) -> Result<bool> {
    let Some((_, value)) = q.iter().rev().find(|(k, _)| k == "include_unapproved") else {
        return Ok(false);
    };
    match value.to_ascii_lowercase().as_str() {
        "true" | "1" | "on" | "yes" | "y" | "t" => Ok(true),
        "false" | "0" | "off" | "no" | "n" | "f" => Ok(false),
        _ => Err(Failure::Invalid),
    }
}

async fn replies(
    State(s): State<App>,
    uri: axum::http::Uri,
    Path(raw): Path<String>,
    Query(q): Query<Vec<(String, String)>>,
    headers: HeaderMap,
) -> Response {
    let legacy = uri.path().starts_with("/api/comments/");
    let l = public::query_language(&q, &headers);
    let (page, size) = match legacy_read::account_window(&q, l) {
        Ok(pair) => pair,
        Err(e) => return legacy_read::invalid_parameters(legacy, l, e),
    };
    let result: Result<_> = async {
        let id = legacy_read::integer(&raw).ok_or(Failure::Invalid)?;
        let user = viewer(&s, &headers).await?;
        Ok(s.db.comment_replies(id, page, size, user.as_ref()).await?)
    }
    .await;
    match result {
        Ok(list) if legacy => Json(list).into_response(),
        Ok(list) => ok(list).into_response(),
        Err(e) => error(e, legacy, l),
    }
}

async fn roots(
    State(s): State<App>,
    uri: axum::http::Uri,
    Path(raw): Path<String>,
    Query(q): Query<Vec<(String, String)>>,
    headers: HeaderMap,
) -> Response {
    let legacy = uri.path().starts_with("/api/posts/");
    let l = public::query_language(&q, &headers);
    let (page, size) = match legacy_read::account_window(&q, l) {
        Ok(pair) => pair,
        Err(e) => return legacy_read::invalid_parameters(legacy, l, e),
    };
    let target = match address(&raw, legacy) {
        Ok(t) => t,
        Err(e) => return error(e, legacy, l),
    };
    let include = match include_unapproved(&q) {
        Ok(include) => include,
        Err(e) => return error(e, legacy, l),
    };
    let user = if include {
        match viewer(&s, &headers).await {
            Ok(user) => user,
            Err(e) => return error(e, legacy, l),
        }
    } else {
        None
    };
    match s
        .db
        .root_comments(target, page, size, user.as_ref(), include)
        .await
    {
        Ok(Some(list)) if legacy => Json(list).into_response(),
        Ok(Some(list)) => ok(list).into_response(),
        Ok(None) => error(Failure::Missing, legacy, l),
        Err(e) => error(e.into(), legacy, l),
    }
}

async fn mine(
    State(s): State<App>,
    uri: axum::http::Uri,
    Query(q): Query<Vec<(String, String)>>,
    headers: HeaderMap,
) -> Response {
    let legacy = uri.path().starts_with("/api/blog/");
    let l = public::query_language(&q, &headers);
    let user = match s.current(&headers).await {
        Ok(user) => user,
        Err(e) => return history::error(e, legacy, l),
    };
    let (page, size) = match legacy_read::account_window(&q, l) {
        Ok(pair) => pair,
        Err(e) => return legacy_read::invalid_parameters(legacy, l, e),
    };
    match s.db.my_comments(&user, page, size).await {
        Ok(list) if legacy => Json(list).into_response(),
        Ok(list) => ok(list).into_response(),
        Err(e) => history::error(e.into(), legacy, l),
    }
}

pub(super) async fn totals(s: &Service, user: &User) -> Result<AccountStats> {
    s.db.account_stats(user).await?.ok_or(Failure::Unauthorized)
}

async fn stats(
    State(s): State<App>,
    uri: axum::http::Uri,
    Query(q): Query<Vec<(String, String)>>,
    headers: HeaderMap,
) -> Response {
    let l = public::query_language(&q, &headers);
    let legacy = uri.path().starts_with("/api/blog/");
    let user = match s.current(&headers).await {
        Ok(user) => user,
        Err(e) => return history::error(e, legacy, l),
    };
    match totals(&s, &user).await {
        Ok(data) if legacy => {
            let message = l.text(
                "获取统计成功",
                "Statistics retrieved",
                "統計を取得しました",
                "取得統計成功",
            );
            Json(json!({"success":true,"data":data,"message":message})).into_response()
        }
        Ok(data) => ok(data).into_response(),
        Err(e) => history::error(e, legacy, l),
    }
}

#[derive(Deserialize)]
pub(super) struct Submission {
    slug: String,
    confirm: String,
    parent_id: Option<i64>,
    content: String,
}

pub(super) async fn submit(
    State(s): State<App>,
    Extension(l): Extension<Lang>,
    headers: HeaderMap,
    Form(input): Form<Submission>,
) -> Response {
    let result = async {
        let _guard = s.writes.lock().await;
        let user = s.current(&headers).await?;
        let body = Input {
            content: input.content,
            parent_id: input.parent_id,
            ..Default::default()
        };
        write(
            &s,
            Some(&user),
            address(&input.slug, false)?,
            Some(input.confirm.as_bytes()),
            &body,
            [0; 4].into(),
        )
        .await
    }
    .await;
    match result {
        Ok(_) => redirect(l, PAGE),
        Err(e) => with_retry(history::page_error(&s, l, e)),
    }
}

pub(super) async fn guest_submit(
    State(s): State<App>,
    Extension(l): Extension<Lang>,
    peer: likes::Peer,
    Path(slug): Path<String>,
    headers: HeaderMap,
    body: std::result::Result<Form<Input>, axum::extract::rejection::FormRejection>,
) -> Response {
    let ip = likes::address(peer);
    if let Some(reply) = likes::throttle(&s, &s.guest_attempts, ip, l, true).await {
        return reply;
    }
    let result = async {
        let Form(input) = body.map_err(|_| Failure::Invalid)?;
        let stamp = input.confirm.as_deref().ok_or(Failure::Invalid)?;
        let _guard = s.writes.lock().await;
        if viewer(&s, &headers).await?.is_some() {
            return Err(Failure::Stale);
        }
        write(
            &s,
            None,
            address(&slug, false)?,
            Some(stamp.as_bytes()),
            &input,
            ip,
        )
        .await
    }
    .await;
    match result {
        Ok(row) => {
            let mut path = format!("/comments/{slug}?submitted={}", row.status);
            if let Some(id) = row.parent_id {
                path.push_str(&format!("&thread={id}"))
            }
            redirect(l, &path)
        }
        Err(e) => with_retry(history::page_error(&s, l, e)),
    }
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct DeleteForm {
    id: i64,
    version: i64,
    confirm: String,
    page: u32,
    slug: Option<String>,
}

pub(super) async fn delete_form(
    State(s): State<App>,
    Extension(l): Extension<Lang>,
    headers: HeaderMap,
    input: std::result::Result<Form<DeleteForm>, axum::extract::rejection::FormRejection>,
) -> Response {
    let result = async {
        let Form(form) = input.map_err(|_| Failure::Invalid)?;
        if form.confirm != "delete" || form.page == 0 {
            return Err(Failure::Invalid);
        }
        // The return destination never determines the target or its owner.
        let path = match form.slug {
            Some(slug) if articles::valid_slug(&slug) => format!("/comments/{slug}"),
            Some(_) => return Err(Failure::Invalid),
            None => PAGE.to_owned(),
        };
        let _guard = s.writes.lock().await;
        let actor = s.current(&headers).await?;
        s.db.delete_own_comment(&actor, form.id, Some(form.version))
            .await?
            .map_err(moderation::refusal)?;
        Ok(rosetta_web::list_path(
            &format!("{path}?removed=1"),
            form.page,
        ))
    }
    .await;
    match result {
        Ok(path) => redirect(l, &path),
        Err(e) => history::page_error(&s, l, e),
    }
}

fn removed(q: &[(String, String)]) -> bool {
    q.iter().any(|(k, v)| k == "removed" && v == "1")
}

pub(super) async fn page(
    State(s): State<App>,
    Extension(l): Extension<Lang>,
    Extension(user): Extension<User>,
    Query(q): Query<Vec<(String, String)>>,
) -> Response {
    let Ok(page) = legacy_read::parameter(&q, "page", 1, u32::MAX.into(), l) else {
        return public::not_found(&s, l);
    };
    match s.db.my_comments(&user, page, 10).await {
        Ok(list) if page > list.total_pages.max(1) => redirect(
            l,
            if removed(&q) {
                "/account/comments?removed=1"
            } else {
                PAGE
            },
        ),
        Ok(list) => Html(s.page(l).my_comments(&list, removed(&q))).into_response(),
        Err(e) => history::page_error(&s, l, e.into()),
    }
}

pub(super) async fn discussion(
    peer: likes::Peer,
    State(s): State<App>,
    Extension(l): Extension<Lang>,
    Path(slug): Path<String>,
    headers: HeaderMap,
    Query(q): Query<Vec<(String, String)>>,
) -> Response {
    let Ok(page) = legacy_read::parameter(&q, "page", 1, u32::MAX.into(), l) else {
        return public::not_found(&s, l);
    };
    if !articles::valid_slug(&slug) {
        return public::not_found(&s, l);
    }
    let user = match viewer(&s, &headers).await {
        Ok(user) => user,
        Err(e) => return history::page_error(&s, l, e),
    };
    let head = match s.db.article_head(&slug).await {
        Ok(Some(head)) => head,
        Ok(None) => return public::not_found(&s, l),
        Err(e) => return history::page_error(&s, l, e.into()),
    };
    let generation = head.generation;
    let policy = match s.current_comment_policy().await {
        Ok(policy) => policy,
        Err(e) => return history::page_error(&s, l, e),
    };
    let reply = q.iter().any(|(key, _)| key == "thread");
    let challenge = if policy.captcha
        && user.is_none()
        && policy.guests
        && policy.enabled
        && head.allow_comments
        && (!reply || policy.nested)
    {
        if let Some(reply) =
            likes::throttle(&s, &s.captcha_attempts, likes::address(peer), l, true).await
        {
            return reply;
        }
        match s.challenges.issue().await {
            Ok((key, _)) => Some(key),
            Err(e) => return history::page_error(&s, l, e),
        }
    } else {
        None
    };
    let posting = rosetta_web::Posting {
        site: policy.enabled,
        open: head.allow_comments,
        nested: policy.nested,
        guests: policy.guests,
        staff: user.as_ref().is_some_and(|u| u.role.staff()),
        max: policy.max_length,
        captcha: challenge.as_deref(),
        submitted: q
            .iter()
            .find(|(k, _)| k == "submitted")
            .map(|(_, v)| v.as_str()),
    };
    let stamp = history::edition(user.as_ref().map_or(0, |u| u.id), &slug, generation);
    let reported = q.iter().find_map(|(k, v)| match k.as_str() {
        "reported" => Some((v.parse().ok()?, false)),
        "duplicate" => Some((v.parse().ok()?, true)),
        _ => None,
    });
    let liked = q
        .iter()
        .find(|(k, _)| k == "liked")
        .and_then(|(_, v)| v.parse().ok());
    let confirm = user.as_ref().map(|_| stamp.as_str());
    let Ok(selected) = legacy_read::parameter(&q, "reactions", 0, i64::MAX, l) else {
        return public::not_found(&s, l);
    };
    if q.iter().any(|(key, _)| key == "thread") {
        let Ok(id) = legacy_read::parameter(&q, "thread", 1, i64::MAX, l) else {
            return public::not_found(&s, l);
        };
        return match s
            .db
            .discussion_thread(&slug, id, page, 10, user.as_ref())
            .await
        {
            Ok(Some((_, list))) if page > list.total_pages.max(1) => {
                redirect(l, &format!("/comments/{slug}?thread={id}"))
            }
            Ok(Some((root, list))) => {
                let panel =
                    match reactions::panel(&s, selected, Some(&root), &list.items, user.as_ref())
                        .await
                    {
                        Ok(panel) => panel,
                        Err(e) => return history::page_error(&s, l, e),
                    };
                let actions = rosetta_web::DiscussionActions {
                    posting,
                    confirm,
                    liked,
                    panel: panel.as_ref(),
                    report_confirm: &stamp,
                    reported,
                };
                Html(s.page(l).thread(&slug, &root, &list, actions)).into_response()
            }
            Ok(None) => public::not_found(&s, l),
            Err(e) => history::page_error(&s, l, e.into()),
        };
    }
    let target = ReadingTarget::Slug(&slug, Some(generation));
    match s
        .db
        .discussion_comments(target, page, 10, user.as_ref())
        .await
    {
        Ok(Some(list)) if page > list.total_pages.max(1) => {
            let suffix = if removed(&q) { "?removed=1" } else { "" };
            redirect(l, &format!("/comments/{slug}{suffix}"))
        }
        Ok(Some(list)) => {
            let panel = match reactions::panel(&s, selected, None, &list.items, user.as_ref()).await
            {
                Ok(panel) => panel,
                Err(e) => return history::page_error(&s, l, e),
            };
            let actions = rosetta_web::DiscussionActions {
                posting,
                confirm,
                liked,
                panel: panel.as_ref(),
                report_confirm: &stamp,
                reported,
            };
            Html(s.page(l).discussion(&slug, &list, removed(&q), actions)).into_response()
        }
        Ok(None) => public::not_found(&s, l),
        Err(e) => history::page_error(&s, l, e.into()),
    }
}

//! Private API and native forms. Only a deliberate thread read acknowledges messages.
use super::*;
use axum::extract::{
    FromRequestParts, OriginalUri,
    rejection::{FormRejection, JsonRejection},
};
use axum::http::request::Parts;
use rosetta_database::messages::{Mark, Sent, valid_body};
use rosetta_web::{MESSAGES, message_path};

pub(super) fn routes() -> Router<App> {
    Router::new()
        .route("/", post(send))
        .route("/conversations", get(list))
        .route("/unread/count", get(unread))
        .route("/{user_id}", get(detail))
        .route("/read-all/{user_id}", axum::routing::put(read_all))
        .route("/{message_id}/read", axum::routing::put(read_one))
}

struct Viewer {
    reader: User,
    lang: Lang,
    legacy: bool,
}

impl FromRequestParts<App> for Viewer {
    type Rejection = Response;

    async fn from_request_parts(parts: &mut Parts, s: &App) -> std::result::Result<Self, Response> {
        let lang = users::language(&parts.headers);
        let uri = parts
            .extensions
            .get::<OriginalUri>()
            .map_or(&parts.uri, |u| &u.0);
        let legacy = uri.path().starts_with("/api/messages");
        let reader = s
            .current(&parts.headers)
            .await
            .map_err(|e| history::error(e, legacy, lang))?;
        Ok(Self {
            reader,
            lang,
            legacy,
        })
    }
}

impl Viewer {
    fn reply(&self, result: Result<impl Serialize>) -> Response {
        match result {
            Ok(data) if self.legacy => Json(data).into_response(),
            Ok(data) => ok(data).into_response(),
            Err(e) => history::error(e, self.legacy, self.lang),
        }
    }

    fn window(
        &self,
        q: &[(String, String)],
        default: i64,
    ) -> std::result::Result<(i64, i64), Response> {
        let page = legacy_read::parameter(q, "page", 1, i64::MAX, self.lang);
        let size = legacy_read::parameter(q, "page_size", default, 100, self.lang);
        match (page, size) {
            (Ok(n), Ok(s)) => Ok((n, s)),
            (p, s) => Err(legacy_read::invalid_parameters(
                self.legacy,
                self.lang,
                p.err().into_iter().chain(s.err()).collect(),
            )),
        }
    }

    async fn mark(&self, s: &Service, mark: Mark) -> Response {
        let _guard = s.writes.lock().await;
        self.reply(
            async {
                let count = s.db.mark_messages(&self.reader, mark).await?;
                if count == 0 && matches!(mark, Mark::One(_)) {
                    return Err(Failure::MessageMissing);
                }
                Ok(json!({"success":true}))
            }
            .await,
        )
    }
}

async fn list(State(s): State<App>, v: Viewer, Query(q): Query<Vec<(String, String)>>) -> Response {
    let (page, size) = match v.window(&q, 20) {
        Ok(w) => w,
        Err(e) => return e,
    };
    v.reply(
        s.db.conversations(&v.reader, page, size)
            .await
            .map_err(Into::into),
    )
}

async fn unread(State(s): State<App>, v: Viewer) -> Response {
    v.reply(
        s.db.unread_messages(&v.reader)
            .await
            .map(|n| json!({"count":n}))
            .map_err(Into::into),
    )
}

// Never mark messages because a browser prefetched a link, checked its
// headers or followed a link from an unrelated site.
fn acknowledge(method: &Method, h: &HeaderMap, base: &str) -> bool {
    method == Method::GET
        && !h.contains_key("purpose")
        && !h.contains_key("sec-purpose")
        && h.get("sec-fetch-site")
            .is_none_or(|v| v == "same-origin" || v == "none")
        && h.get(header::ORIGIN).is_none_or(|v| v == base)
}

async fn detail(
    State(s): State<App>,
    v: Viewer,
    Path(id): Path<i64>,
    Query(q): Query<Vec<(String, String)>>,
    method: Method,
    headers: HeaderMap,
) -> Response {
    let (page, size) = match v.window(&q, 50) {
        Ok(w) => w,
        Err(e) => return e,
    };
    let mark = acknowledge(&method, &headers, &s.base);
    let _guard = if mark {
        Some(s.writes.lock().await)
    } else {
        None
    };
    v.reply(
        async {
            s.db.conversation(&v.reader, id, page, size, mark)
                .await?
                .ok_or(Failure::PeerMissing)
        }
        .await,
    )
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Delivery {
    recipient_id: i64,
    content: String,
}

async fn deliver(s: &Service, reader: &User, target: i64, body: &str) -> Result<Sent> {
    if !valid_body(body) {
        return Err(Failure::Invalid);
    }
    if reader.id == target {
        return Err(Failure::SelfMessage);
    }
    s.db.send_message(reader, target, body)
        .await?
        .ok_or(Failure::PeerMissing)
}

async fn send(
    State(s): State<App>,
    v: Viewer,
    headers: HeaderMap,
    body: std::result::Result<Json<Delivery>, JsonRejection>,
) -> Response {
    let result: Result<Sent> = async {
        let Json(item) = body.map_err(|_| Failure::Invalid)?;
        let _guard = s.writes.lock().await;
        let reader = s.current(&headers).await?;
        deliver(&s, &reader, item.recipient_id, &item.content).await
    }
    .await;
    let mut reply = v.reply(result);
    if reply.status() == Status::OK {
        *reply.status_mut() = Status::CREATED;
    }
    reply
}

async fn read_one(State(s): State<App>, v: Viewer, Path(id): Path<i64>) -> Response {
    v.mark(&s, Mark::One(id)).await
}

async fn read_all(State(s): State<App>, v: Viewer, Path(id): Path<i64>) -> Response {
    v.mark(&s, Mark::FromUser(id)).await
}

fn form_key(user: &User, peer: i64) -> String {
    history::edition(user.id, &message_path(peer, 1), user.session_version)
}

fn notice(s: &Service, l: Lang, failure: Failure) -> Response {
    (
        failure.details().0,
        Html(s.page(l).message_error(failure.message(l))),
    )
        .into_response()
}

pub(super) async fn page(
    State(s): State<App>,
    Extension(l): Extension<Lang>,
    Extension(user): Extension<User>,
    Query(q): Query<Vec<(String, String)>>,
    method: Method,
    headers: HeaderMap,
) -> Response {
    let result: Result<Response> = async {
        let number = |key| {
            legacy_read::parameter(&q, key, 1, u32::MAX.into(), l).map_err(|_| Failure::Invalid)
        };
        let page = number("page")?;
        let thread_page = number("thread_page")?;
        let target = q
            .iter()
            .rev()
            .find(|(k, _)| k == "to")
            .map(|(_, raw)| {
                legacy_read::integer(raw)
                    .filter(|&v| v > 0)
                    .ok_or(Failure::Invalid)
            })
            .transpose()?;
        if target == Some(user.id) {
            return Err(Failure::SelfMessage);
        }
        let selected = if let Some(id) = target {
            let mark = acknowledge(&method, &headers, &s.base);
            let _guard = if mark {
                Some(s.writes.lock().await)
            } else {
                None
            };
            let thread =
                s.db.conversation(&user, id, thread_page, 50, mark)
                    .await?
                    .ok_or(Failure::PeerMissing)?;
            if thread_page > thread.messages.total_pages.max(1) {
                return Ok(redirect(l, &message_path(id, 1)));
            }
            Some((thread, form_key(&user, id)))
        } else {
            None
        };
        let peers = s.db.conversations(&user, page, 20).await?;
        if page > peers.total_pages {
            return Ok(redirect(l, MESSAGES));
        }
        let unread = s.db.unread_messages(&user).await?;
        Ok(Html(s.page(l).messages(
            &peers,
            selected.as_ref().map(|(t, k)| (t, k.as_str())),
            unread,
            |id| form_key(&user, id),
        ))
        .into_response())
    }
    .await;
    result.unwrap_or_else(|e| notice(&s, l, e))
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct FormAction {
    action: String,
    peer: i64,
    confirm: String,
    content: Option<String>,
    page: u32,
}

pub(super) async fn submit(
    State(s): State<App>,
    Extension(l): Extension<Lang>,
    headers: HeaderMap,
    form: std::result::Result<Form<FormAction>, FormRejection>,
) -> Response {
    let result: Result<Response> = async {
        let Form(f) = form.map_err(|_| Failure::Invalid)?;
        if f.peer < 1 || f.page == 0 {
            return Err(Failure::Invalid);
        }
        let _guard = s.writes.lock().await;
        let user = s.current(&headers).await?;
        if f.confirm != form_key(&user, f.peer) {
            return Err(Failure::UserChanged);
        }
        match (f.action.as_str(), f.content) {
            ("send", Some(content)) => {
                deliver(&s, &user, f.peer, content.trim()).await?;
                Ok(redirect(l, &message_path(f.peer, 1)))
            }
            ("read", None) => {
                s.db.mark_messages(&user, Mark::FromUser(f.peer)).await?;
                Ok(redirect(l, &rosetta_web::list_path(MESSAGES, f.page)))
            }
            _ => Err(Failure::Invalid),
        }
    }
    .await;
    result.unwrap_or_else(|e| notice(&s, l, e))
}

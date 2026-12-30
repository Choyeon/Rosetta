//! Anonymous increments share one sliding window across routes and languages.
use super::*;
use axum::extract::ConnectInfo;
use std::{
    collections::{HashMap, VecDeque},
    net::{IpAddr, SocketAddr},
};

const WINDOW: Duration = Duration::from_secs(60);
const MAX_PEERS: usize = 8192;

#[derive(Default)]
pub(crate) struct Limits<const REQUESTS: usize> {
    recent: HashMap<IpAddr, VecDeque<Instant>>,
    swept: Option<Instant>,
}

impl<const REQUESTS: usize> Limits<REQUESTS> {
    fn reserve(&mut self, peer: IpAddr, now: Instant) -> std::result::Result<(), u64> {
        if self
            .swept
            .is_none_or(|last| now.duration_since(last) >= Duration::from_secs(1))
        {
            self.recent
                .retain(|_, hits| hits.back().is_some_and(|&t| now.duration_since(t) < WINDOW));
            self.swept = Some(now);
        }
        // At capacity keep existing windows intact, then retry after a sweep.
        if self.recent.len() >= MAX_PEERS && !self.recent.contains_key(&peer) {
            return Err(1);
        }
        let hits = self.recent.entry(peer).or_default();
        while hits
            .front()
            .is_some_and(|&start| now.duration_since(start) >= WINDOW)
        {
            hits.pop_front();
        }
        if hits.len() >= REQUESTS {
            let remaining = WINDOW - now.duration_since(hits[0]);
            return Err(remaining.as_secs() + u64::from(remaining.subsec_nanos() > 0));
        }
        hits.push_back(now);
        Ok(())
    }
}

pub(super) type Peer = Option<Extension<ConnectInfo<SocketAddr>>>;

pub(super) fn address(peer: Peer) -> IpAddr {
    // The standalone server supplies the socket address. In-process routers
    // without a transport share one bucket. Never trust a forwarded header.
    peer.map_or(IpAddr::from([0; 4]), |Extension(ConnectInfo(addr))| {
        addr.ip().to_canonical()
    })
}

pub(super) async fn throttle<const N: usize>(
    s: &Service,
    limits: &Mutex<Limits<N>>,
    ip: IpAddr,
    l: Lang,
    html: bool,
) -> Option<Response> {
    let delay = limits.lock().await.reserve(ip, Instant::now()).err()?;
    let mut response = if html {
        history::page_error(s, l, Failure::Busy)
    } else {
        (
            Status::TOO_MANY_REQUESTS,
            Json(json!({
                "success":false,"error_code":"RATE_LIMIT_EXCEEDED",
                "message":Failure::Busy.message(l),"retry_after":delay
            })),
        )
            .into_response()
    };
    response
        .headers_mut()
        .insert(header::RETRY_AFTER, HeaderValue::from(delay));
    Some(response)
}

async fn increment(s: &Service, id: i64, slug: Option<&str>) -> Result<i64> {
    s.db.like_comment(id, slug)
        .await?
        .ok_or(Failure::CommentMissing)
}

pub(crate) async fn like(
    State(s): State<App>,
    peer: Peer,
    uri: axum::http::Uri,
    Path(raw): Path<String>,
    Query(q): Query<Vec<(String, String)>>,
    headers: HeaderMap,
) -> Response {
    let legacy = uri.path().starts_with("/api/comments/");
    let l = public::query_language(&q, &headers);
    if let Some(response) = throttle(&s, &s.comment_likes, address(peer), l, false).await {
        return response;
    }
    let Some(id) = legacy_read::integer(&raw) else {
        return error(Failure::Invalid, legacy, l);
    };
    match increment(&s, id, None).await {
        Ok(count) if legacy => Json(json!({"success":true,"likes_count":count})).into_response(),
        Ok(count) => ok(json!({"likes_count":count})).into_response(),
        Err(e) => error(e, legacy, l),
    }
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct LikeForm {
    id: i64,
    page: u32,
    thread: Option<i64>,
}

pub(crate) async fn submit(
    State(s): State<App>,
    peer: Peer,
    Extension(l): Extension<Lang>,
    Path(slug): Path<String>,
    input: std::result::Result<Form<LikeForm>, axum::extract::rejection::FormRejection>,
) -> Response {
    if let Some(response) = throttle(&s, &s.comment_likes, address(peer), l, true).await {
        return response;
    }
    let result = async {
        let Form(form) = input.map_err(|_| Failure::Invalid)?;
        if !articles::valid_slug(&slug) || form.page == 0 || form.thread.is_some_and(|t| t <= 0) {
            return Err(Failure::Invalid);
        }
        increment(&s, form.id, Some(&slug)).await?;
        let mut path = format!("/comments/{slug}?liked={}", form.id);
        if let Some(root) = form.thread {
            path.push_str(&format!("&thread={root}"));
        }
        let path = rosetta_web::list_path(&path, form.page);
        Ok(format!("{path}#comment-{}", form.id))
    }
    .await;
    match result {
        Ok(path) => redirect(l, &path),
        Err(e) => history::page_error(&s, l, e),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn window_releases_only_elapsed_attempts_and_expires_idle_peers() {
        let mut limits = Limits::<30>::default();
        let first = IpAddr::from([127, 0, 0, 1]);
        let other = IpAddr::from([127, 0, 0, 2]);
        let t = Instant::now();
        for n in 0..30 {
            assert_eq!(limits.reserve(first, t + Duration::from_secs(n)), Ok(()));
        }
        assert_eq!(
            limits.reserve(first, t + Duration::from_millis(30050)),
            Err(30)
        );
        assert_eq!(limits.reserve(other, t + Duration::from_secs(59)), Ok(()));
        assert_eq!(limits.reserve(first, t + WINDOW), Ok(()));
        assert_eq!(limits.reserve(first, t + WINDOW), Err(1));
        assert_eq!(limits.reserve(first, t + WINDOW * 2), Ok(()));
        assert_eq!(limits.recent.len(), 1);
    }
}

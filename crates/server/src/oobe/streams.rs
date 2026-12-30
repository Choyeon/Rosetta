use super::*;
use axum::response::{Sse, sse::Event};
pub use rosetta_database::oobe::Progress;
use rosetta_database::oobe::{Frame, Journal};
use std::convert::Infallible;

/// Opt-in synthetic progress sources. Neither endpoint starts a producer.
#[derive(Clone, Default)]
pub struct Streams {
    pub install: Journal,
    pub dependencies: Journal,
}

#[derive(Deserialize)]
pub(super) struct QueryId {
    sid: Option<String>,
}

fn subscribe(s: &Service, id: QueryId, source: Option<Journal>, dependencies: bool) -> Response {
    let Some(journal) = source else {
        return unavailable();
    };
    let sid = id
        .sid
        .unwrap_or_else(|| format!("{:032x}", rand::random::<u128>()));
    if sid.is_empty()
        || sid.len() > 80
        || !sid
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_'))
    {
        return invalid("进度标识无效");
    }
    let origin = s.base.clone();
    let events=journal.subscribe(move |frame|{
        let data=|v:Value|Event::default().data(v.to_string());
        let event=match frame{
            Frame::Connected(n)=>Event::default().event("connected")
                .data(json!({"sid":sid,"buffered":n,"synthetic":true}).to_string()),
            Frame::Ping=>Event::default().comment("ping"),
            Frame::Timeout=>data(json!({"type":"error","message":"进度流空闲超时","synthetic":true})),
            Frame::Update(Progress::Step(n))=>data(json!({"type":"progress","percent":n,
                "step_id":"fixture","name":"fixture","status":"running","message":"合成进度","synthetic":true})),
            Frame::Update(Progress::Done) if dependencies=>data(json!({"type":"done","success":true,"synthetic":true})),
            Frame::Update(Progress::Done)=>data(json!({"type":"done","success":true,"synthetic":true,
                "frontend_url":origin,"admin_url":format!("{origin}/admin")})),
            Frame::Update(Progress::Error)=>data(json!({"type":"error","success":false,"synthetic":true,"message":"合成进度已终止"})),
        };
        Ok::<_,Infallible>(event)
    });
    (
        [
            ("x-accel-buffering", "no"),
            ("cache-control", "no-cache, no-store, private"),
        ],
        Sse::new(events),
    )
        .into_response()
}

pub(super) async fn install(
    State(s): State<App>,
    streams: Option<Extension<Streams>>,
    Query(id): Query<QueryId>,
) -> Result<Response> {
    pending(&s, |_| {
        subscribe(&s, id, streams.map(|Extension(x)| x.install), false)
    })
    .await
}

pub(super) async fn dependencies(
    State(s): State<App>,
    streams: Option<Extension<Streams>>,
    Query(id): Query<QueryId>,
) -> Result<Response> {
    pending(&s, |_| {
        subscribe(&s, id, streams.map(|Extension(x)| x.dependencies), true)
    })
    .await
}

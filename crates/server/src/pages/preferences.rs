use super::*;
use rosetta_web::pages::Palette;

fn selected(headers: &HeaderMap) -> Palette {
    headers
        .get_all(header::COOKIE)
        .iter()
        .filter_map(|h| h.to_str().ok())
        .flat_map(|s| s.split(';'))
        .filter_map(|pair| pair.trim().strip_prefix("rosetta_display="))
        .find_map(Palette::parse)
        .unwrap_or(Palette::System)
}

pub(super) async fn show(
    State(s): State<App>,
    Extension(l): Extension<Lang>,
    headers: HeaderMap,
) -> Html<String> {
    Html(s.page(l).preferences(selected(&headers)))
}

// Keep the shared HTML cache independent of per-browser preferences.
pub(super) async fn palette(headers: HeaderMap) -> Response {
    (
        [
            (header::CONTENT_TYPE, "text/css; charset=utf-8"),
            (header::VARY, "Cookie"),
            (header::CACHE_CONTROL, "private, no-store"),
        ],
        selected(&headers).css(),
    )
        .into_response()
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct Display {
    mode: String,
}

pub(super) async fn save(
    State(s): State<App>,
    Extension(l): Extension<Lang>,
    Form(form): Form<Display>,
) -> Result<Response> {
    let mode = Palette::parse(&form.mode).ok_or(Failure::Invalid)?;
    let age = if mode == Palette::System {
        0
    } else {
        31_536_000
    };
    let tls = if s.base.starts_with("https://") {
        "; Secure"
    } else {
        ""
    };
    let cookie = format!(
        "rosetta_display={}; Path=/; HttpOnly; SameSite=Lax; Max-Age={age}{tls}",
        form.mode
    );
    Ok((
        [(header::SET_COOKIE, cookie)],
        Redirect::to(&l.path("/settings")),
    )
        .into_response())
}

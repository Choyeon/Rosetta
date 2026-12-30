use super::*;

pub(super) async fn get_asset(Path(name): Path<String>) -> Response {
    let (mime, body): (&str, &'static [u8]) = match name.as_str() {
        "site.css" => (
            "text/css; charset=utf-8",
            include_bytes!("../../web/assets/site.css"),
        ),
        "rosetta.png" => ("image/png", include_bytes!("../../web/assets/rosetta.png")),
        #[cfg(not(editor_assets))]
        "start.js" => ("text/javascript", b""),
        #[cfg(editor_assets)]
        "start.js" => (
            "text/javascript",
            include_bytes!("../../web/assets/start.js"),
        ),
        #[cfg(editor_assets)]
        "editor.js" => (
            "text/javascript",
            include_bytes!("../../web/assets/pkg/editor.js"),
        ),
        #[cfg(editor_assets)]
        "editor_bg.wasm" => (
            "application/wasm",
            include_bytes!("../../web/assets/pkg/editor_bg.wasm"),
        ),
        _ => return Status::NOT_FOUND.into_response(),
    };
    (
        [
            (header::CONTENT_TYPE, mime),
            (header::CACHE_CONTROL, "public, max-age=3600"),
        ],
        body,
    )
        .into_response()
}

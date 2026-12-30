use super::*;
use image::{DynamicImage, ImageFormat};
use std::io::Cursor;

pub(super) fn fixture(format: ImageFormat, w: u32, h: u32) -> Vec<u8> {
    let mut bytes = Cursor::new(Vec::new());
    DynamicImage::new_rgb8(w, h)
        .write_to(&mut bytes, format)
        .unwrap();
    bytes.into_inner()
}

pub(super) fn multipart(fields: &[(&str, &str, &[u8])]) -> Vec<u8> {
    let mut b = Vec::new();
    for (name, mime, data) in fields {
        b.extend_from_slice(format!("--test\r\nContent-Disposition: form-data; name=\"file\"; filename=\"{name}\"\r\nContent-Type: {mime}\r\n\r\n").as_bytes());
        b.extend_from_slice(data);
        b.extend_from_slice(b"\r\n");
    }
    b.extend_from_slice(b"--test--\r\n");
    b
}

pub(super) async fn upload(c: &Client, path: &str, body: Vec<u8>, status: S) -> String {
    let mut req = Request::post(path)
        .header(header::ORIGIN, ORIGIN)
        .header(header::ACCEPT_LANGUAGE, "en")
        .header(header::CONTENT_TYPE, "multipart/form-data; boundary=test");
    if let Some(cookie) = &c.cookie {
        req = req.header(header::COOKIE, cookie);
    }
    let r = c
        .app
        .clone()
        .oneshot(req.body(Body::from(body)).unwrap())
        .await
        .unwrap();
    assert_eq!(r.status(), status, "{path}");
    assert_eq!(r.headers()[header::CACHE_CONTROL], "no-store, private");
    String::from_utf8(
        to_bytes(r.into_body(), 3 * 1024 * 1024)
            .await
            .unwrap()
            .to_vec(),
    )
    .unwrap()
}

pub(super) async fn image(c: &Client, path: &str, status: S) -> Vec<u8> {
    let mut req = Request::get(path);
    if let Some(cookie) = &c.cookie {
        req = req.header(header::COOKIE, cookie);
    }
    let r = c
        .app
        .clone()
        .oneshot(req.body(Body::empty()).unwrap())
        .await
        .unwrap();
    assert_eq!(r.status(), status);
    assert_eq!(r.headers()[header::CACHE_CONTROL], "no-store, private");
    if status == S::OK {
        assert_eq!(r.headers()[header::CONTENT_TYPE], "image/jpeg");
        assert_eq!(r.headers()[header::X_CONTENT_TYPE_OPTIONS], "nosniff");
        assert_eq!(r.headers()["cross-origin-resource-policy"], "same-origin");
    }
    to_bytes(r.into_body(), 3 * 1024 * 1024)
        .await
        .unwrap()
        .to_vec()
}

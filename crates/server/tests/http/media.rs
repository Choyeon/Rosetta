use super::*;
use axum::{body::Body, http::header};
use image::{DynamicImage, ImageFormat, Rgb, RgbImage};
use serde_json::Value;
use std::io::Cursor;

#[tokio::test]
async fn synthetic_bing_batch_projects_caches_and_bounds_fallback_by_market() {
    use StatusCode as S;
    let owner = Client::installed_owner().await;
    let mut guest = owner.visitor();
    let mut fixtures = rosetta::bing::Fixtures::default();
    let rows:Vec<_>=(0..23).map(|i|json!({"url":format!("/img{i}.jpg"),"title":format!("Image {i}"),
        "copyrightlink":"https://invalid.example","internal":"not-for-output","startdate":"20261230"})).collect();
    fixtures.insert_market("zh-CN", json!({"images":rows}));
    fixtures.insert_market(
        "ja-JP",
        json!({"images":[{"urlbase":"/photo","url":"//invalid.example/x"},{"url":"file:///none"}]}),
    );
    guest.app = guest
        .app
        .layer(axum::Extension(std::sync::Arc::new(fixtures)));
    let path = "/api/media/bing-wallpaper";
    for (query, cache, first, count) in [
        ("?idx=-20&n=0", "MISS", "https://www.bing.com/img0.jpg", 1),
        ("", "HIT", "https://www.bing.com/img0.jpg", 1),
        ("?idx=8&n=16", "MISS", "https://www.bing.com/img7.jpg", 15),
        (
            "?idx=7&n=15&mkt=zh-CN",
            "HIT",
            "https://www.bing.com/img7.jpg",
            15,
        ),
        (
            "?mkt=ja-JP&n=2",
            "MISS",
            "https://www.bing.com/photo_1920x1080.jpg",
            1,
        ),
        (
            "?mkt=ja-JP&idx=3",
            "FALLBACK",
            "https://www.bing.com/photo_1920x1080.jpg",
            1,
        ),
        ("?mkt=en-US", "FALLBACK", "", 1),
    ] {
        let r = guest
            .request(Method::GET, &format!("{path}{query}"), None, None, S::OK)
            .await;
        assert_eq!(r.headers["x-bing-cache"], cache);
        assert_eq!(r.headers["access-control-allow-origin"], "*");
        assert_eq!(r.headers["x-rosetta-source"], "synthetic");
        assert!(!r.body.contains("invalid.example") && !r.body.contains("not-for-output"));
        let body: Value = serde_json::from_str(&r.body).unwrap();
        assert_eq!(body["images"][0]["full_url"], first);
        assert_eq!(body["images"].as_array().unwrap().len(), count);
        assert_eq!(body["images"][0].as_object().unwrap().len(), 8);
    }
    assert_eq!(get_json(&owner, path).await, json!({"images":[]}));
    guest
        .get(
            &format!("{path}?mkt={}", "a".repeat(33)),
            S::UNPROCESSABLE_ENTITY,
        )
        .await;
}

pub(super) fn png() -> Vec<u8> {
    let image = RgbImage::from_pixel(2, 3, Rgb([32, 96, 160]));
    let mut output = Cursor::new(Vec::new());
    DynamicImage::ImageRgb8(image)
        .write_to(&mut output, ImageFormat::Png)
        .unwrap();
    output.into_inner()
}

pub(super) fn multipart(
    boundary: &str,
    filename: &str,
    content: &[u8],
    fields: &[(&str, &str)],
) -> Vec<u8> {
    let mut body = Vec::new();
    for (name, value) in fields {
        body.extend_from_slice(format!("--{boundary}\r\n").as_bytes());
        body.extend_from_slice(
            format!("Content-Disposition: form-data; name=\"{name}\"\r\n\r\n{value}\r\n")
                .as_bytes(),
        );
    }
    body.extend_from_slice(format!("--{boundary}\r\n").as_bytes());
    body.extend_from_slice(
        format!(
            "Content-Disposition: form-data; name=\"file\"; filename=\"{filename}\"\r\nContent-Type: image/png\r\n\r\n"
        )
        .as_bytes(),
    );
    body.extend_from_slice(content);
    body.extend_from_slice(format!("\r\n--{boundary}--\r\n").as_bytes());
    body
}

pub(super) async fn multipart_response(
    client: &Client,
    path: &str,
    body: Vec<u8>,
) -> axum::response::Response {
    let boundary = "rosetta-media-test";
    let request = Request::builder()
        .method(Method::POST)
        .uri(path)
        .header(header::HOST, "127.0.0.1:8187")
        .header(header::ORIGIN, ORIGIN)
        .header(
            header::CONTENT_TYPE,
            format!("multipart/form-data; boundary={boundary}"),
        )
        .header(header::COOKIE, client.cookie.as_deref().unwrap())
        .body(Body::from(body))
        .unwrap();
    client.app.clone().oneshot(request).await.unwrap()
}

pub(super) async fn multipart_request(client: &Client, path: &str, body: Vec<u8>) -> Value {
    let response = multipart_response(client, path, body).await;
    assert_eq!(response.status(), StatusCode::OK);
    let body = to_bytes(response.into_body(), 2 * 1024 * 1024)
        .await
        .unwrap();
    serde_json::from_slice(&body).unwrap()
}

#[tokio::test]
async fn media_library_upload_read_update_stats_and_delete_round_trip() {
    let client = Client::installed_owner().await;
    let bytes = png();
    let boundary = "rosetta-media-test";
    let upload = multipart_request(
        &client,
        "/api/media/library",
        multipart(boundary, "safe.png", &bytes, &[("title", "Synthetic")]),
    )
    .await;
    let id = upload["id"].as_i64().unwrap();
    assert_eq!(upload["file_type"], "image");
    assert_eq!(upload["width"], 2);
    assert_eq!(upload["height"], 3);
    let url = upload["url"].as_str().unwrap();

    let list = client
        .get(
            "/api/media/library?search=Synthetic&page_size=1",
            StatusCode::OK,
        )
        .await;
    let list: Value = serde_json::from_str(&list).unwrap();
    assert_eq!(list["total"], 1);
    assert_eq!(list["items"][0]["id"], id);

    let stats: Value =
        serde_json::from_str(&client.get("/api/media/library/stats", StatusCode::OK).await)
            .unwrap();
    assert_eq!(stats["data"]["total_files"], 1);
    assert_eq!(stats["data"]["images"], 1);

    let raw_response = client
        .app
        .clone()
        .oneshot(
            Request::builder()
                .method(Method::GET)
                .uri(url)
                .header(header::HOST, "127.0.0.1:8187")
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(raw_response.status(), StatusCode::OK);
    let raw = to_bytes(raw_response.into_body(), 2 * 1024 * 1024)
        .await
        .unwrap();
    assert_eq!(raw.as_ref(), bytes.as_slice());

    let updated = client
        .put(
            &format!("/api/media/library/{id}"),
            &json!({"title":"Updated","alt_text":"Alt"}),
            StatusCode::OK,
        )
        .await;
    let updated: Value = serde_json::from_str(&updated.body).unwrap();
    assert_eq!(updated["media"]["title"], "Updated");
    assert_eq!(updated["media"]["alt_text"], "Alt");

    let deleted = client
        .request(
            Method::DELETE,
            "/api/media/library/batch",
            Some(ORIGIN),
            Some(&json!({"ids":[id,999999]})),
            StatusCode::OK,
        )
        .await;
    let result: Value = serde_json::from_str(&deleted.body).unwrap();
    assert_eq!(result["deleted_count"], 1);
    assert_eq!(result["missing_ids"], json!([999999]));
    assert_eq!(result["refused"], json!([]));
    let removed = client.get(url, StatusCode::NOT_FOUND).await;
    assert!(removed.contains("NOT_FOUND"));
}

const BOUNDARY: &str = "rosetta-media-test";
const LIB: &str = "/api/media/library";

async fn get_json(client: &Client, path: &str) -> Value {
    serde_json::from_str(&client.get(path, StatusCode::OK).await).unwrap()
}

#[tokio::test]
async fn aliases_public_bytes_detail_filters_deletes_and_offline_bing() {
    use StatusCode as S;
    let owner = Client::installed_owner().await;
    let guest = Client {
        app: owner.app.clone(),
        cookie: None,
    };
    let bing = get_json(&guest, "/api/media/bing-wallpaper?idx=8&n=16&mkt=ja-JP").await;
    assert_eq!(bing, json!({"images":[]}));
    let file = multipart_request(
        &owner,
        "/api/media/library/upload",
        multipart(
            BOUNDARY,
            "notes.pdf",
            b"%PDF-1.7",
            &[("category", "gallery")],
        ),
    )
    .await;
    assert_eq!(file["category"], "gallery");
    assert_eq!(file["metadata"]["file_type"], "document");
    assert_eq!(file["mime_type"], "application/pdf");
    assert_eq!(file["is_active"], true);
    assert_eq!(file["storage"], "local");
    let id = file["id"].as_i64().unwrap();
    let by_id = format!("{LIB}/{id}");
    guest.get(&by_id, S::UNAUTHORIZED).await;
    assert_eq!(get_json(&owner, &by_id).await["category"], "document");
    let bytes = png();
    for path in ["/api/media/upload", "/api/media/upload/stream"] {
        let image =
            multipart_request(&owner, path, multipart(BOUNDARY, "photo.png", &bytes, &[])).await;
        assert_eq!(image["width"], 2);
        assert_eq!(image["size"], bytes.len());
        let path = format!("/api{}", image["url"].as_str().unwrap());
        let read = guest
            .app
            .clone()
            .oneshot(
                Request::get(&path)
                    .header(header::HOST, "127.0.0.1:8187")
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(read.status(), S::OK);
        assert_eq!(read.headers()[header::CONTENT_TYPE], "image/png");
        assert_eq!(
            read.headers()[header::CACHE_CONTROL],
            "public, max-age=31536000"
        );
        assert_eq!(read.headers()[header::X_CONTENT_TYPE_OPTIONS], "nosniff");
        assert_eq!(&to_bytes(read.into_body(), 4096).await.unwrap()[..], bytes);
        guest
            .request(Method::DELETE, &path, Some(ORIGIN), None, S::UNAUTHORIZED)
            .await;
        owner
            .request(Method::DELETE, &path, None, None, S::FORBIDDEN)
            .await;
        let page = get_json(
            &owner,
            "/api/media/library?file_type=&category=image&page_size=1",
        )
        .await;
        assert_eq!(page["total"], 1);
        assert_eq!(page["items"][0]["id"], image["id"]);
        owner
            .request(Method::DELETE, &path, Some(ORIGIN), None, S::OK)
            .await;
        guest.get(&path, S::NOT_FOUND).await;
    }
    for suffix in ["page=0", "page=-1", "page_size=0", "page_size=101"] {
        owner
            .get(&format!("{LIB}?{suffix}"), S::UNPROCESSABLE_ENTITY)
            .await;
    }
    owner
        .request(Method::DELETE, &by_id, Some(ORIGIN), None, S::OK)
        .await;
    owner.get(&by_id, S::NOT_FOUND).await;
    owner
        .request(Method::DELETE, &by_id, Some(ORIGIN), None, S::NOT_FOUND)
        .await;
}

#[tokio::test]
async fn upload_limits_types_and_paths_reject_without_writing() {
    use StatusCode as S;
    let c = Client::installed_owner().await;
    let mut truncated = png();
    truncated.truncate(truncated.len() - 8);
    for (name, body, code) in [
        ("../sample.png", png(), S::BAD_REQUEST),
        ("broken.png", truncated, S::BAD_REQUEST),
        ("wrong.png", b"%PDF-1.7".to_vec(), S::UNPROCESSABLE_ENTITY),
        ("wrong.doc", b"PK\x03\x04".to_vec(), S::UNPROCESSABLE_ENTITY),
        ("wrong.xlsx", b"synthetic".to_vec(), S::UNPROCESSABLE_ENTITY),
        (
            "active.svg",
            br#"<svg onload="test"/>"#.to_vec(),
            S::BAD_REQUEST,
        ),
        (
            "link.svg",
            br#"<svg><image href="sample"/></svg>"#.to_vec(),
            S::BAD_REQUEST,
        ),
        ("invalid.svg", b"<svg><g></svg>".to_vec(), S::BAD_REQUEST),
    ] {
        let r = multipart_response(&c, LIB, multipart(BOUNDARY, name, &body, &[])).await;
        assert_eq!(r.status(), code, "{name}");
    }
    for (path, limit) in [
        ("/api/media/upload", 10),
        ("/api/media/upload/stream", 10),
        (LIB, 20),
    ] {
        let bytes = vec![0; limit * 1024 * 1024 + 1];
        let r = multipart_response(&c, path, multipart(BOUNDARY, "limit.png", &bytes, &[])).await;
        assert_eq!(r.status(), S::PAYLOAD_TOO_LARGE, "{path}");
    }
    for path in [
        "/api/media/private/sample.png",
        "/api/media/uploads/a%2Fb.png",
        "/media/uploads/a..png",
    ] {
        c.get(path, S::BAD_REQUEST).await;
    }
    c.request(
        Method::DELETE,
        "/api/media/uploads/a%5Cb.png",
        Some(ORIGIN),
        None,
        S::BAD_REQUEST,
    )
    .await;
    assert_eq!(get_json(&c, LIB).await["total"], 0);
    let svg =
        br#"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 2 2"><path d="M0 0L2 2"/></svg>"#;
    let image = multipart_request(&c, LIB, multipart(BOUNDARY, "drawing.svg", svg, &[])).await;
    assert_eq!(image["mime_type"], "image/svg+xml");
    let mut bytes = vec![0; 20 * 1024 * 1024];
    bytes[..5].copy_from_slice(b"%PDF-");
    let pdf = multipart_request(&c, LIB, multipart(BOUNDARY, "limit.pdf", &bytes, &[])).await;
    assert_eq!(pdf["size"], bytes.len());
}

#[tokio::test]
async fn referenced_series_cover_survives_single_path_and_mixed_batch_delete() {
    use StatusCode as S;
    let c = Client::installed_owner().await;
    let protected = multipart_request(&c, LIB, multipart(BOUNDARY, "cover.png", &png(), &[])).await;
    let other = multipart_request(&c, LIB, multipart(BOUNDARY, "other.png", &png(), &[])).await;
    let id = protected["id"].as_i64().unwrap();
    let url = protected["url"].as_str().unwrap();
    let payload = json!({"title":{"zh":"指南"},"slug":"guides","cover_image":url});
    let created = c.post("/api/admin/series", &payload, S::CREATED).await;
    let series: Value = serde_json::from_str(&created.body).unwrap();
    for path in [format!("{LIB}/{id}"), format!("/api{url}")] {
        let r = c
            .request(Method::DELETE, &path, Some(ORIGIN), None, S::CONFLICT)
            .await;
        assert!(r.body.contains("MEDIA_IN_USE"));
    }
    let batch = c
        .request(
            Method::DELETE,
            "/api/media/library/batch",
            Some(ORIGIN),
            Some(&json!({"ids":[id,id,other["id"],999999,999998]})),
            S::OK,
        )
        .await;
    let result: Value = serde_json::from_str(&batch.body).unwrap();
    assert_eq!(result["refused"][0]["id"], id);
    assert_eq!(result["deleted_count"], 1);
    assert_eq!(result["missing_ids"], json!([999998, 999999]));
    assert_eq!(get_json(&c, LIB).await["total"], 1);
    c.put(
        &format!("/api/admin/series/{}", series["id"]),
        &json!({"cover_image":null}),
        S::OK,
    )
    .await;
    c.request(
        Method::DELETE,
        &format!("{LIB}/{id}"),
        Some(ORIGIN),
        None,
        S::OK,
    )
    .await;
}

#[tokio::test]
async fn localized_pages_search_pagination_and_native_forms() {
    use StatusCode as S;
    let c = Client::installed_owner().await;
    let lib = "/ja/admin/media/library";
    let r = multipart_response(&c, lib, multipart(BOUNDARY, "native.png", &png(), &[])).await;
    assert_eq!(r.status(), S::SEE_OTHER);
    assert_eq!(r.headers()[header::LOCATION], lib);
    let id = get_json(&c, LIB).await["items"][0]["id"].as_i64().unwrap();
    let form = |path: String, data: &'static str| {
        let req = Request::post(path)
            .header(header::HOST, "127.0.0.1:8187")
            .header(header::ORIGIN, ORIGIN)
            .header(header::COOKIE, c.cookie.as_deref().unwrap())
            .header(header::CONTENT_TYPE, "application/x-www-form-urlencoded")
            .body(Body::from(data))
            .unwrap();
        c.app.clone().oneshot(req)
    };
    let saved = form(
        format!("{lib}/{id}"),
        "title=New+title&alt_text=Main&description=Test",
    )
    .await
    .unwrap();
    assert_eq!(saved.status(), S::SEE_OTHER);
    for prefix in ["", "/en", "/ja", "/zh_Hant"] {
        for page in ["library", "gallery"] {
            let path = format!("{prefix}/admin/media/{page}");
            let reply = c.request(Method::GET, &path, None, None, S::OK).await;
            assert_eq!(reply.headers[header::CACHE_CONTROL], "no-store, private");
            assert!(reply.body.contains("noindex, follow") && reply.body.contains("New title"));
            assert!(
                reply
                    .body
                    .contains(&format!("{prefix}/admin/media/library"))
            );
        }
    }
    for i in 0..20 {
        multipart_request(
            &c,
            LIB,
            multipart(BOUNDARY, &format!("native{i}.png"), &png(), &[]),
        )
        .await;
    }
    multipart_request(&c, LIB, multipart(BOUNDARY, "native.pdf", b"%PDF-1.7", &[])).await;
    for page in ["library", "gallery"] {
        let path = format!("/en/admin/media/{page}?search=native");
        let first = c.get(&path, S::OK).await;
        assert!(first.contains("rel=\"next\"") && first.contains("search=native&amp;page=2"));
        assert_eq!(first.contains("native.pdf"), page == "library");
        let second = c.get(&format!("{path}&page=2"), S::OK).await;
        assert!(second.contains("rel=\"prev\"") && second.contains("New title"));
        assert!(
            !c.get(&format!("/en/admin/media/{page}?search=unknown"), S::OK)
                .await
                .contains("New title")
        );
    }
    let removed = form(format!("{lib}/{id}/delete"), "").await.unwrap();
    assert_eq!(removed.status(), S::SEE_OTHER);
    c.get(&format!("{LIB}/{id}"), S::NOT_FOUND).await;
}

#[tokio::test]
async fn media_upload_guards_staff_and_extension_and_pages_render() {
    let owner = Client::installed_owner().await;
    let reader = Client {
        app: owner.app.clone(),
        cookie: None,
    };
    reader
        .request(
            Method::GET,
            "/api/media/library",
            None,
            None,
            StatusCode::UNAUTHORIZED,
        )
        .await;
    let boundary = "rosetta-media-test";
    let bad = owner
        .app
        .clone()
        .oneshot(
            Request::builder()
                .method(Method::POST)
                .uri("/api/media/upload")
                .header(header::HOST, "127.0.0.1:8187")
                .header(header::ORIGIN, ORIGIN)
                .header(header::COOKIE, owner.cookie.as_deref().unwrap())
                .header(
                    header::CONTENT_TYPE,
                    format!("multipart/form-data; boundary={boundary}"),
                )
                .body(Body::from(multipart(boundary, "blocked.exe", &png(), &[])))
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(bad.status(), StatusCode::BAD_REQUEST);
    let body = to_bytes(bad.into_body(), 64 * 1024).await.unwrap();
    assert_eq!(
        serde_json::from_slice::<Value>(&body).unwrap()["error_code"],
        "UPLOAD_EXT_REJECTED"
    );
    assert!(
        owner
            .get("/admin/media/library", StatusCode::OK)
            .await
            .contains("媒体库")
    );
    assert!(
        owner
            .get("/en/admin/media/gallery", StatusCode::OK)
            .await
            .contains("Gallery")
    );
}

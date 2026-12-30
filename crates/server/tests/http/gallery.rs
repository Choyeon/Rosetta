use super::*;
use StatusCode as S;

const ALBUMS: &str = "/api/admin/gallery/albums";
const PHOTOS: &str = "/api/admin/gallery/photos";
const PUBLIC: &str = "/api/gallery/albums";
const BATCH: &str = "/api/admin/gallery/photos/batch";

fn guest(c: &Client) -> Client {
    Client {
        app: c.app.clone(),
        cookie: None,
    }
}
fn value(r: Reply) -> Value {
    serde_json::from_str(&r.body).unwrap()
}
async fn read(c: &Client, path: &str) -> Value {
    serde_json::from_str(&c.get(path, S::OK).await).unwrap()
}
async fn album(c: &Client, title: &str, visible: bool, order: i64) -> i64 {
    let a = value(
        c.post(
            ALBUMS,
            &json!({"title":title,"is_published":visible,"sort_order":order}),
            S::CREATED,
        )
        .await,
    );
    assert!(a.get("author_id").is_none());
    assert_eq!(a["photo_count"], 0);
    a["id"].as_i64().unwrap()
}
async fn photo(c: &Client, id: i64, url: &str, order: i64) -> i64 {
    let p = value(
        c.post(
            PHOTOS,
            &json!({"album_id":id,"original_url":url,"sort_order":order,
        "title":"Label","media_id":4,"thumbnail_url":"/ignored.png"}),
            S::CREATED,
        )
        .await,
    );
    assert_eq!(p["url"], url);
    assert_eq!(p["original_url"], url);
    assert_eq!(p["thumbnail_url"], Value::Null);
    assert!(p.get("media_id").is_none());
    p["id"].as_i64().unwrap()
}
async fn batch(c: &Client, ids: Value, status: S) -> Value {
    value(
        c.request(
            Method::DELETE,
            BATCH,
            Some(ORIGIN),
            Some(&json!({"ids":ids})),
            status,
        )
        .await,
    )
}

#[tokio::test]
async fn list_pagination_visibility_and_partial_edits() {
    let owner = Client::installed_owner().await;
    let c = guest(&owner);
    assert_eq!(
        read(&c, PUBLIC).await,
        json!({"items":[],"page":1,"page_size":12,"total":0,"total_pages":0})
    );
    let private = album(&owner, "Hidden", false, 0).await;
    let a = album(&owner, "Later", true, 2).await;
    let b = album(&owner, "First", true, 1).await;
    let page = read(
        &c,
        &format!("{PUBLIC}?is_published=false&page_size=1&page=2"),
    )
    .await;
    assert_eq!(page["total"], 2);
    assert_eq!(page["items"][0]["id"], a);
    assert_eq!(read(&c, PUBLIC).await["items"][0]["id"], b);
    c.get(&format!("{PUBLIC}/{private}"), S::NOT_FOUND).await;
    let hidden = read(&owner, &format!("{ALBUMS}?is_published=false")).await;
    assert_eq!(hidden["total"], 1);
    assert_eq!(hidden["items"][0]["id"], private);
    let path = format!("{ALBUMS}/{private}");
    owner
        .put(
            &path,
            &json!({"cover":"/a.jpg","description":"Shown","is_published":true}),
            S::OK,
        )
        .await;
    let updated = value(
        owner
            .put(&path, &json!({"cover":null,"title":"Visible"}), S::OK)
            .await,
    );
    assert!(updated["cover"].is_null());
    assert_eq!(updated["description"], "Shown");
    assert_eq!(
        read(&c, &format!("{PUBLIC}/{private}")).await["title"],
        "Visible"
    );
    owner
        .put(&path, &json!({"is_published":false}), S::OK)
        .await;
    c.get(&format!("{PUBLIC}/{private}"), S::NOT_FOUND).await;
    owner.delete(&path).await;
    owner
        .request(Method::DELETE, &path, Some(ORIGIN), None, S::NOT_FOUND)
        .await;
    owner.put(&path, &json!({}), S::NOT_FOUND).await;
    owner.get(&format!("{path}/photos"), S::NOT_FOUND).await;
}

#[tokio::test]
async fn fallback_is_read_only_moves_and_batch_recount_each_album() {
    let owner = Client::installed_owner().await;
    let a = album(&owner, "Garden", true, 0).await;
    let b = album(&owner, "Tree", true, 1).await;
    let p = photo(&owner, a, "/last.jpg", 2).await;
    let q = photo(&owner, a, "/first.jpg", 0).await;
    let r = photo(&owner, b, "/third.jpg", 0).await;
    let card = format!("{PUBLIC}/{a}");
    let detail = read(&owner, &card).await;
    assert_eq!(detail["cover"], "/first.jpg");
    assert_eq!(detail["photos"][0]["id"], q);
    assert_eq!(
        read(&owner, PUBLIC).await["items"][0]["cover"],
        "/first.jpg"
    );
    let raw = value(
        owner
            .put(&format!("{ALBUMS}/{a}"), &json!({"title":"Renamed"}), S::OK)
            .await,
    );
    assert!(raw["cover"].is_null());
    let list = read(&owner, &format!("{ALBUMS}/{a}/photos?page=2&page_size=1")).await;
    assert_eq!(list["items"][0]["id"], p);
    assert_eq!(list["total_pages"], 2);
    let path = format!("{PHOTOS}/{q}");
    owner
        .put(&path, &json!({"album_id":999}), S::NOT_FOUND)
        .await;
    assert_eq!(read(&owner, &card).await["photo_count"], 2);
    let moved=value(owner.put(&path,&json!({"album_id":b,"title":null,"description":"Moved","url":"/ok.jpg","original_url":"/alias.jpg"}),S::OK).await);
    assert_eq!(moved["url"], "/ok.jpg");
    assert!(moved["title"].is_null());
    assert_eq!(read(&owner, &card).await["cover"], "/last.jpg");
    assert_eq!(
        read(&owner, &format!("{PUBLIC}/{b}")).await["photo_count"],
        2
    );
    owner.delete(&path).await;
    owner.put(&path, &json!({}), S::NOT_FOUND).await;
    owner
        .request(Method::DELETE, &path, Some(ORIGIN), None, S::NOT_FOUND)
        .await;
    batch(&owner, json!([]), S::BAD_REQUEST).await;
    batch(&owner, json!([999]), S::NOT_FOUND).await;
    let result = batch(&owner, json!([r, 999, p, 998, 999, p]), S::OK).await;
    assert_eq!(result["success"], true);
    assert_eq!(result["deleted_count"], 2);
    assert_eq!(result["missing_ids"], json!([998, 999]));
    for id in [a, b] {
        let album = read(&owner, &format!("{PUBLIC}/{id}")).await;
        assert_eq!(album["photo_count"], 0);
        assert!(album["cover"].is_null());
        assert_eq!(album["photos"], json!([]));
    }
}

#[tokio::test]
async fn guards_and_input_validation() {
    let owner = Client::installed_owner().await;
    let (reader, _) = users::add(&owner, "gallery_reader", "subscriber").await;
    let guest = guest(&owner);
    for (client, status) in [(&reader, S::FORBIDDEN), (&guest, S::UNAUTHORIZED)] {
        for (method, path) in [
            (Method::GET, ALBUMS),
            (Method::POST, ALBUMS),
            (Method::POST, PHOTOS),
            (Method::DELETE, BATCH),
            (Method::GET, "/api/admin/gallery/albums/1/photos"),
            (Method::PUT, "/api/admin/gallery/albums/1"),
            (Method::DELETE, "/api/admin/gallery/albums/1"),
            (Method::PUT, "/api/admin/gallery/photos/1"),
            (Method::DELETE, "/api/admin/gallery/photos/1"),
        ] {
            client
                .request(method, path, Some(ORIGIN), Some(&json!({})), status)
                .await;
        }
    }
    owner
        .request(
            Method::POST,
            ALBUMS,
            None,
            Some(&json!({"title":"Blocked"})),
            S::FORBIDDEN,
        )
        .await;
    for body in [
        json!({}),
        json!({"title":" "}),
        json!({"title":"a".repeat(201)}),
        json!({"title":"a","sort_order":-1}),
        json!({"title":"a","cover":"//example.invalid/x"}),
        json!({"title":"<i>"}),
        json!({"title":"a","description":"x".repeat(2001)}),
    ] {
        owner.post(ALBUMS, &body, S::UNPROCESSABLE_ENTITY).await;
    }
    for path in [PUBLIC, ALBUMS] {
        for q in ["page=0", "page_size=0", "page_size=101"] {
            owner
                .get(&format!("{path}?{q}"), S::UNPROCESSABLE_ENTITY)
                .await;
        }
    }
    owner
        .post(
            PHOTOS,
            &json!({"album_id":999,"url":"/test.png"}),
            S::NOT_FOUND,
        )
        .await;
    let id = album(&owner, "Test", true, 0).await;
    for url in [
        "",
        "data:image/png,xx",
        "//example.invalid/img",
        "/bad path",
    ] {
        owner
            .post(
                PHOTOS,
                &json!({"album_id":id,"url":url}),
                S::UNPROCESSABLE_ENTITY,
            )
            .await;
    }
    photo(&owner, id, "https://example.invalid/image.png", 0).await;
    assert_eq!(
        read(&guest, &format!("{PUBLIC}/{id}")).await["photos"][0]["url"],
        "https://example.invalid/image.png"
    );
}

#[tokio::test]
async fn uploaded_bytes_are_protected_until_last_gallery_reference_is_removed() {
    let c = Client::installed_owner().await;
    let file = media::multipart_request(
        &c,
        "/api/media/upload",
        media::multipart("rosetta-media-test", "gallery.png", &media::png(), &[]),
    )
    .await;
    let url = file["url"].as_str().unwrap();
    let path = format!("/api/media/library/{}", file["id"]);
    let id = album(&c, "Media", true, 0).await;
    let album_path = format!("{ALBUMS}/{id}");
    c.put(&album_path, &json!({"cover":url}), S::OK).await;
    c.request(Method::DELETE, &path, Some(ORIGIN), None, S::CONFLICT)
        .await;
    photo(&c, id, url, 0).await;
    c.put(&album_path, &json!({"cover":null}), S::OK).await;
    let batch = value(
        c.request(
            Method::DELETE,
            "/api/media/library/batch",
            Some(ORIGIN),
            Some(&json!({"ids":[file["id"]]})),
            S::OK,
        )
        .await,
    );
    assert_eq!(batch["deleted_count"], 0);
    assert_eq!(batch["refused"][0]["id"], file["id"]);
    c.request(
        Method::DELETE,
        &format!("/api{url}"),
        Some(ORIGIN),
        None,
        S::CONFLICT,
    )
    .await;
    c.delete(&album_path).await;
    assert_eq!(read(&c, &path).await["url"], url);
    c.delete(&path).await;
    c.get(url, S::NOT_FOUND).await;
}

#[tokio::test]
async fn public_gallery_has_crawlable_localized_links_and_deep_photo_views() {
    let owner = Client::installed_owner().await;
    let c = guest(&owner);
    let a = album(&owner, "Beyond page one", true, 20).await;
    let secret = album(&owner, "Unlisted album", false, 1).await;
    photo(&owner, a, "/media/uploads/second.png", 2).await;
    photo(&owner, a, "/media/uploads/first.png", 1).await;
    for i in 0..12 {
        album(&owner, &format!("Public {i}"), true, i).await;
    }
    for prefix in ["", "/en", "/ja", "/zh_Hant"] {
        let path = format!("{prefix}/gallery");
        let first = c.get(&path, S::OK).await;
        assert!(!first.contains("Unlisted album") && !first.contains("Beyond page one"));
        assert!(first.contains(&format!("href=\"{path}?album=")));
        assert!(first.contains(&format!("href=\"{path}?page=2\"")));
        let second = c.get(&format!("{path}?page=2"), S::OK).await;
        assert!(second.contains(&format!("href=\"{path}?page=2&amp;album={a}\"")));
        assert!(second.contains("Beyond page one"));
        let opened = c.get(&format!("{path}?album={a}&photo=2"), S::OK).await;
        assert!(opened.contains("Beyond page one") && opened.contains("gallery-viewer"));
        assert!(opened.contains(&format!("href=\"{path}?album={a}&amp;photo=1\"")));
        assert!(opened.contains("href=\"/media/uploads/second.png\""));
        assert!(opened.contains(&format!("rel=\"canonical\" href=\"{ORIGIN}{path}\"")));
        let invalid = c.get(&format!("{path}?album={secret}"), S::NOT_FOUND).await;
        assert!(!invalid.contains("Unlisted album"));
        let redirect = c
            .request(
                Method::GET,
                &format!("{path}?page=3"),
                None,
                None,
                S::MOVED_PERMANENTLY,
            )
            .await;
        assert_eq!(redirect.headers[header::LOCATION], path);
        assert!(
            redirect.headers[header::CACHE_CONTROL]
                .to_str()
                .unwrap()
                .contains("no-store")
        );
    }
    owner
        .put(
            &format!("{ALBUMS}/{a}"),
            &json!({"is_published":false}),
            S::OK,
        )
        .await;
    c.get(&format!("/gallery?album={a}&photo=2"), S::NOT_FOUND)
        .await;
}

async fn form(c: &Client, path: &str, body: &str) -> String {
    let req = Request::builder()
        .method(Method::POST)
        .uri(path)
        .header(header::HOST, "127.0.0.1:8187")
        .header(header::ORIGIN, ORIGIN)
        .header(header::COOKIE, c.cookie.as_deref().unwrap())
        .header(header::CONTENT_TYPE, "application/x-www-form-urlencoded")
        .body(Body::from(body.to_owned()))
        .unwrap();
    let reply = c.app.clone().oneshot(req).await.unwrap();
    assert_eq!(reply.status(), S::SEE_OTHER, "{path}");
    reply.headers()[header::LOCATION]
        .to_str()
        .unwrap()
        .to_owned()
}

#[tokio::test]
async fn native_album_forms_upload_edit_cover_move_and_remove_photos() {
    let c = Client::installed_owner().await;
    let manage = "/en/admin/media/gallery";
    let dest = form(
        &c,
        &format!("{manage}/albums"),
        "title=Ocean&description=Sea&cover=&sort_order=1&is_published=false",
    )
    .await;
    assert_eq!(dest, format!("{manage}?album=1"));
    assert_eq!(read(&c, PUBLIC).await["total"], 0);
    form(
        &c,
        &format!("{manage}/albums/1"),
        "title=Ocean&is_published=true",
    )
    .await;
    let response = media::multipart_response(
        &c,
        &format!("{manage}/albums/1/upload"),
        media::multipart("rosetta-media-test", "photo.png", &media::png(), &[]),
    )
    .await;
    assert_eq!(response.status(), S::SEE_OTHER);
    assert_eq!(response.headers()[header::LOCATION], dest);
    form(
        &c,
        &format!("{manage}/photos"),
        "album_id=1&url=%2Fmedia%2Fuploads%2Fother.png&sort_order=3",
    )
    .await;
    form(&c, &format!("{manage}/photos/2/cover"), "").await;
    form(
        &c,
        &format!("{manage}/photos/2"),
        "title=Sunrise&description=Pink&sort_order=0&album_id=1",
    )
    .await;
    let data = read(&c, &format!("{PUBLIC}/1")).await;
    assert_eq!(data["cover"], "/media/uploads/other.png");
    assert_eq!(data["photo_count"], 2);
    assert_eq!(data["photos"][1]["title"], "Sunrise");
    assert!(
        data["photos"][0]["url"]
            .as_str()
            .unwrap()
            .starts_with("/media/uploads/")
    );
    for prefix in ["", "/en", "/ja", "/zh_Hant"] {
        let path = format!("{prefix}/admin/media/gallery");
        let page = c
            .request(Method::GET, &format!("{path}?album=1"), None, None, S::OK)
            .await;
        assert!(page.body.contains("noindex, follow") && page.body.contains("Sunrise"));
        assert_eq!(page.headers[header::CACHE_CONTROL], "no-store, private");
        for target in [
            "albums",
            "albums/1/upload",
            "albums/1/delete",
            "photos",
            "photos/2/cover",
            "photos/batch",
        ] {
            assert!(
                page.body.contains(&format!("action=\"{path}/{target}\"")),
                "{target}"
            );
        }
    }
    let other = album(&c, "Other", false, 1).await;
    let edit = format!("{manage}/photos/2");
    assert_eq!(
        form(&c, &edit, &format!("album_id={other}")).await,
        format!("{manage}?album={other}")
    );
    form(&c, &edit, "album_id=1").await;
    form(
        &c,
        &format!("{manage}/photos/batch"),
        "album_id=1&ids=1&ids=2",
    )
    .await;
    assert_eq!(read(&c, &format!("{PUBLIC}/1")).await["photo_count"], 0);
    assert_eq!(
        form(&c, &format!("{manage}/albums/1/delete"), "").await,
        manage
    );
    c.get(&format!("{PUBLIC}/1"), S::NOT_FOUND).await;
}

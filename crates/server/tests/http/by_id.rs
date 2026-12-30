use super::*;
use StatusCode as S;
use rosetta_database::{DraftInput, Kind, Term};

const API: &str = "/api/blog/posts/id";

async fn read(c: &Client, segment: &str, status: S) -> Value {
    let r = c
        .request(Method::GET, &format!("{API}/{segment}"), None, None, status)
        .await;
    assert_eq!(r.headers[header::CACHE_CONTROL], "no-store, private");
    assert_eq!(r.headers[header::CONTENT_TYPE], "application/json");
    serde_json::from_str(&r.body).unwrap()
}

#[tokio::test]
async fn explicit_id_is_independent_of_numeric_slugs_and_management_keys() {
    let owner = Client::installed_owner().await;
    let guest = owner.visitor();
    owner
        .post(
            "/api/v1/drafts",
            &json!({"slug":"1","title":"Working","body":"Private"}),
            S::CREATED,
        )
        .await;
    owner
        .post(
            POSTS,
            &json!({"slug":"id","title":"Row one","body":"Public"}),
            S::CREATED,
        )
        .await;
    let row = read(&guest, "1", S::OK).await;
    assert_eq!(row["id"], 1);
    assert_eq!(row["slug"], "id");
    let list = owner.data("/api/v1/admin/posts?filter=live").await;
    let key = list["items"][0]["id"].as_i64().unwrap();
    assert_ne!(key, 1);
    read(&owner, &key.to_string(), S::NOT_FOUND).await;
    guest.get("/api/blog/posts/1", S::NOT_FOUND).await;
    guest.get("/api/v1/posts/1", S::NOT_FOUND).await;
    guest.get("/posts/1", S::NOT_FOUND).await;
    guest.get("/api/blog/posts/1/adjacent", S::NOT_FOUND).await;
    assert_eq!(guest.get("/api/blog/posts/1/similar", S::OK).await, "[]");
    let version = owner.data("/api/v1/drafts/1").await["version"].clone();
    owner
        .post(
            "/api/v1/drafts/1/publish",
            &json!({"version":version}),
            S::OK,
        )
        .await;
    assert_eq!(read(&guest, "1", S::OK).await, row);
    let second = read(&guest, "2", S::OK).await;
    assert_eq!(second["id"], 2);
    assert_eq!(second["slug"], "1");
    let slug: Value = serde_json::from_str(&guest.get("/api/blog/posts/1", S::OK).await).unwrap();
    assert_eq!(slug["id"], "1");
    assert_eq!(slug["title"], second["title"]);
    assert_eq!(
        guest.data("/api/v1/posts/1").await["title"],
        second["title"]
    );
    assert!(guest.get("/posts/1", S::OK).await.contains("Working"));
    // These literal paths were already valid for the slug "id" in v16/v17.
    assert_eq!(
        guest.data("/api/blog/posts/id/adjacent").await["next"]["slug"],
        "1"
    );
    assert_eq!(read(&guest, "similar?limit=1", S::OK).await[0]["slug"], "1");
    assert_eq!(
        read(&guest, "similar?limit=0", S::UNPROCESSABLE_ENTITY).await["error_code"],
        "VALIDATION_FAILED"
    );
    assert_eq!(
        guest.data("/api/blog/posts/1/adjacent").await["previous"]["slug"],
        "id"
    );
    guest.get("/api/v1/posts/id/1", S::NOT_FOUND).await;
}

#[tokio::test]
async fn localized_public_fields_and_temporary_links_ignore_working_copies() -> anyhow::Result<()> {
    let db = Database::connect("sqlite::memory:").await?;
    let owner = Client::install_on(db.clone()).await;
    let guest = owner.visitor();
    let label = Term {
        slug: "field".into(),
        name: "田野".into(),
        name_en: "Field".into(),
        name_ja: "野原".into(),
        name_zh_hant: "田園".into(),
    };
    for kind in Kind::ALL {
        assert!(db.create_term(kind, &label).await?);
    }
    assert!(
        db.publish_with_terms(
            "first-post",
            "Note",
            "**原文**",
            Some("field"),
            Some(&["field".into()])
        )
        .await?
    );
    let public = guest.data(ARTICLE).await;
    let version = owner.data("/api/v1/posts/first-post/edit").await["version"].clone();
    owner
        .post(
            "/api/v1/drafts",
            &json!({
                "slug":"first-post","title":"Private","body":"Working copy","base_version":version
            }),
            S::CREATED,
        )
        .await;
    for (prefix, lang, name) in [
        ("", "zh", "田野"),
        ("/en", "en", "Field"),
        ("/ja", "ja", "野原"),
        ("/zh_Hant", "zh_Hant", "田園"),
    ] {
        let term = json!({"slug":"field","name":name});
        let expected = json!({
            "id":1, "allow_comments":true, "likes_count":0, "slug":"first-post", "title":"Note", "content":"**原文**", "excerpt":"**原文**",
            "author":public["author"], "category":term, "tags":[term], "is_pinned":false,
            "published_at":public["published_at"], "word_count":public["word_count"],
            "status":"published", "visibility":"public", "post_type":"post",
            "is_password_protected":false,"encryption_hint":null,
        });
        for c in [&guest, &owner] {
            assert_eq!(read(c, &format!("1?lang={lang}"), S::OK).await, expected);
            let url = format!("{prefix}/posts/id/1");
            let r = c
                .request(Method::GET, &url, None, None, S::TEMPORARY_REDIRECT)
                .await;
            assert_eq!(r.headers[header::CACHE_CONTROL], "no-store, private");
            let dest = format!("{prefix}/posts/first-post");
            assert_eq!(r.headers[header::LOCATION], dest);
            let html = c.get(&dest, S::OK).await;
            assert!(html.contains(name) && html.contains("原文") && !html.contains("Working copy"));
            assert!(html.contains(&format!("{ORIGIN}{dest}")));
        }
    }
    Ok(())
}

#[tokio::test]
async fn legacy_integer_errors_and_hidden_rows_never_disclose_state() -> anyhow::Result<()> {
    let db = Database::connect("sqlite::memory:").await?;
    let owner = Client::install_on(db.clone()).await;
    let guest = owner.visitor();
    let d = DraftInput {
        slug: "future",
        title: "Embargo",
        body: "Hidden",
        category: None,
        tags: &[],
        base_version: None,
    };
    let v = db.save_draft(d.clone(), None).await?.unwrap();
    assert!(
        db.publish_draft_at(d, v, Some("2096-02-29T00:00:00.000000000Z"))
            .await?
    );
    assert!(db.publish("next", "First", "Live").await?);
    for raw in ["2", "0002", "%2B2", "%202%20", "2.00", "0_2"] {
        assert_eq!(read(&guest, raw, S::OK).await["id"], 2);
    }
    assert!(db.withdraw("next", "base", None).await?);
    for (prefix, lang, missing, invalid) in [
        ("", "zh", "文章不存在", "请求参数验证失败"),
        ("/en", "en", "Post not found", "Request validation failed"),
        (
            "/ja",
            "ja",
            "記事が見つかりません",
            "リクエストパラメータの検証に失敗しました",
        ),
        ("/zh_Hant", "zh_Hant", "文章不存在", "請求參數驗證失敗"),
    ] {
        for raw in ["1", "2", "0", "-1", "99999", "9223372036854775807"] {
            let segment = format!("{raw}?lang={lang}");
            let expected = json!({"success":false,"error_code":"NOT_FOUND","message":missing});
            for c in [&guest, &owner] {
                assert_eq!(read(c, &segment, S::NOT_FOUND).await, expected);
            }
            let html = guest
                .get(&format!("{prefix}/posts/id/{raw}"), S::NOT_FOUND)
                .await;
            assert!(html.contains("noindex") && !html.contains("Embargo"));
        }
        for raw in [
            "next",
            "1e2",
            "2.1",
            "1__2",
            "_2",
            "2_",
            "%FF",
            "9223372036854775808",
        ] {
            let e = read(
                &guest,
                &format!("{raw}?lang={lang}"),
                S::UNPROCESSABLE_ENTITY,
            )
            .await;
            assert_eq!(e["success"], false);
            assert_eq!(e["error_code"], "VALIDATION_ERROR");
            assert_eq!(e["message"], invalid);
            assert_eq!(e["errors"][0]["field"], "path.post_id");
            assert_eq!(e["errors"][0]["type"], "int_parsing");
        }
    }
    for (query, message) in [
        ("", "Post not found"),
        ("?lang=fr", "Post not found"),
        ("?lang=ja&lang=zh", "Post not found"),
        ("?lang=ja", "記事が見つかりません"),
    ] {
        let req = Request::get(format!("{API}/1{query}"))
            .header(header::ACCEPT_LANGUAGE, "en-US,ja;q=0.5")
            .body(Body::empty())?;
        let response = guest.app.clone().oneshot(req).await?;
        assert_eq!(response.status(), S::NOT_FOUND);
        let data: Value = serde_json::from_slice(&to_bytes(response.into_body(), 4096).await?)?;
        assert_eq!(data["message"], message);
    }
    Ok(())
}

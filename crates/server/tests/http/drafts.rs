//! Public discovery, private writing and explicit publication use independent URLs.

use super::*;
use StatusCode as S;

const DRAFTS: &str = "/api/v1/drafts";
const DRAFT: &str = "/api/v1/drafts/first-post";
const PUBLISH: &str = "/api/v1/drafts/first-post/publish";
const EDIT: &str = "/api/v1/posts/first-post/edit";
const FORM: &str = "/admin/drafts/first-post/edit";

#[tokio::test]
async fn admin_assets_share_a_build_specific_directory_including_relative_wasm_imports() {
    let client = Client::installed_owner().await;
    let base = rosetta_web::ASSET_PATH;
    let page = client.get("/admin/posts/new", S::OK).await;
    assert!(base.starts_with("/assets/"));
    for file in ["site.css", "rosetta.png", "start.js"] {
        assert!(page.contains(&format!("\"{base}/{file}\"")));
    }
    let visitor = client.visitor();
    let start = visitor.get(&format!("{base}/start.js"), S::OK).await;
    assert!(
        !visitor
            .get(&format!("{base}/site.css"), S::OK)
            .await
            .is_empty()
    );
    if !start.is_empty() {
        assert!(start.contains("./editor.js"));
        let js = visitor.get(&format!("{base}/editor.js"), S::OK).await;
        assert!(js.contains("editor_bg.wasm"));
        let wasm = visitor
            .app
            .oneshot(
                Request::builder()
                    .uri(format!("{base}/editor_bg.wasm"))
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(wasm.status(), S::OK);
        assert_eq!(wasm.headers()[header::CONTENT_TYPE], "application/wasm");
        let bytes = to_bytes(wasm.into_body(), 2 * 1024 * 1024).await.unwrap();
        assert!(bytes.starts_with(b"\0asm"));
    }
}

#[tokio::test]
async fn an_old_delete_form_cannot_destroy_a_newly_saved_working_copy() {
    let client = Client::installed_owner().await;
    client
        .post(
            POSTS,
            &json!({"slug":"first-post","title":"Published","body":"Public"}),
            S::CREATED,
        )
        .await;
    let live = client.data(EDIT).await;
    let version = live["version"].as_str().unwrap();
    let save = [
        ("intent", "draft"),
        ("title", "Plans"),
        ("body", "Private"),
        ("version", version),
    ];
    let ok = client
        .submit("/admin/posts/first-post/edit", &save, S::SEE_OTHER)
        .await;
    assert_eq!(ok.headers[header::LOCATION], FORM);
    let reply = client
        .submit(
            "/en/admin/posts/first-post/delete",
            &[("version", version)],
            S::CONFLICT,
        )
        .await;
    assert!(reply.body.contains("href=\"/en/admin/drafts\""));
    assert_eq!(client.data(DRAFT).await["title"], "Plans");
    assert_eq!(client.data(ARTICLE).await["title"], "Published");
}

#[tokio::test]
async fn a_submit_without_a_button_does_not_publish_a_server_draft() {
    let client = Client::installed_owner().await;
    client
        .post(
            DRAFTS,
            &json!({"slug":"first-post","title":"Soon","body":"Writing"}),
            S::CREATED,
        )
        .await;
    let token = client.data(DRAFT).await["version"].to_string();
    let fields = [
        ("title", "Still private"),
        ("body", "Work"),
        ("draft_version", token.as_str()),
    ];
    let reply = client.submit(FORM, &fields, S::SEE_OTHER).await;
    assert_eq!(reply.headers[header::LOCATION], FORM);
    assert_eq!(client.data(DRAFT).await["title"], "Still private");
    client.get(ARTICLE, S::NOT_FOUND).await;
}

impl Client {
    pub(super) fn visitor(&self) -> Self {
        Self {
            app: self.app.clone(),
            cookie: None,
        }
    }

    pub(super) async fn submit(
        &self,
        path: &str,
        fields: &[(&str, &str)],
        expected: StatusCode,
    ) -> Reply {
        let body = url::form_urlencoded::Serializer::new(String::new())
            .extend_pairs(fields.iter().copied())
            .finish();
        let request = Request::builder()
            .method(Method::POST)
            .uri(path)
            .header(header::ORIGIN, ORIGIN)
            .header(header::CONTENT_TYPE, "application/x-www-form-urlencoded")
            .header(header::COOKIE, self.cookie.as_ref().unwrap())
            .body(Body::from(body))
            .unwrap();
        let response = self.app.clone().oneshot(request).await.unwrap();
        assert_eq!(response.status(), expected, "{path}");
        let (parts, body) = response.into_parts();
        Reply {
            headers: parts.headers,
            body: String::from_utf8(to_bytes(body, 2 * 1024 * 1024).await.unwrap().to_vec())
                .unwrap(),
        }
    }
}

#[tokio::test]
async fn draft_and_editor_routes_require_owner_and_writes_check_origin() {
    let client = Client::installed_owner().await;
    let reader = client.visitor();
    let data = json!({"slug":"first-post","title":"Only me","body":"Text"});
    let token = json!({"version":1});
    for url in [DRAFTS, DRAFT, EDIT] {
        reader.get(url, S::UNAUTHORIZED).await;
    }
    for (method, url, input) in [
        (Method::POST, DRAFTS, &data),
        (Method::PUT, DRAFT, &data),
        (Method::POST, PUBLISH, &token),
        (Method::DELETE, DRAFT, &token),
    ] {
        reader
            .request(
                method.clone(),
                url,
                Some(ORIGIN),
                Some(input),
                S::UNAUTHORIZED,
            )
            .await;
        client
            .request(method, url, None, Some(input), S::FORBIDDEN)
            .await;
    }
    client.post(DRAFTS, &data, S::CREATED).await;
    for prefix in ["", "/en", "/ja", "/zh_Hant"] {
        for path in ["/admin/drafts", FORM] {
            let url = format!("{prefix}{path}");
            let redirect = reader
                .request(Method::GET, &url, None, None, S::SEE_OTHER)
                .await;
            assert_eq!(
                redirect.headers[header::LOCATION],
                format!("{prefix}/login")
            );
            let reply = client.request(Method::GET, &url, None, None, S::OK).await;
            assert_eq!(reply.headers[header::CACHE_CONTROL], "no-store, private");
            assert!(reply.body.contains("noindex, follow"));
            assert!(reply.body.contains("Only me"));
            assert!(!reply.body.contains("canonical"));
        }
    }
}

#[tokio::test]
async fn new_drafts_stay_out_of_public_documents_and_cached_counts_until_publication() {
    let client = Client::installed_owner().await;
    let reader = client.visitor();
    for path in [CATEGORIES, TAGS] {
        client
            .post(path, &json!({"slug":"field","name":"Field"}), S::CREATED)
            .await;
    }
    let data = json!({"slug":"first-post","title":"SecretHeadline","body":"SecretParagraph","category":"field","tags":["field"]});
    client.post(DRAFTS, &data, S::CREATED).await;
    client.post(POSTS, &data, S::CONFLICT).await;
    let draft = client.data(DRAFT).await;
    assert_eq!(draft["tags"], json!(["field"]));
    assert_eq!(draft["category"], "field");
    let listing = client.data(DRAFTS).await;
    assert_eq!(listing["total"], 1);
    assert!(listing["items"][0].get("body").is_none());
    let paths = [
        "/",
        "/posts",
        "/en/posts?category=field&tag=field",
        "/categories/field",
        "/ja/tags/field",
        "/zh_Hant/archive",
        "/rss.xml",
        "/rss.xml?tag=field",
        "/api/v1/archive",
        POSTS,
        "/sitemap.xml",
    ];
    for path in paths {
        let html = reader.get(path, S::OK).await;
        for marker in ["SecretHeadline", "SecretParagraph", "first-post"] {
            assert!(!html.contains(marker), "{path}");
        }
    }
    for path in ["/posts/first-post", ARTICLE, EDIT, REVISIONS] {
        client.get(path, S::NOT_FOUND).await;
    }
    assert_eq!(reader.data("/api/v1/archive/stats").await, json!([]));
    for path in [CATEGORY, TAG] {
        assert_eq!(reader.data(path).await["count"], 0);
    }
    let token = json!({"version":draft["version"]});
    client.post(PUBLISH, &token, S::OK).await;
    client.get(DRAFT, S::NOT_FOUND).await;
    assert_eq!(client.data(DRAFTS).await["total"], 0);
    for path in paths {
        assert!(
            reader.get(path, S::OK).await.contains("first-post"),
            "{path}"
        );
    }
    for path in [CATEGORY, TAG] {
        assert_eq!(reader.data(path).await["count"], 1);
    }
    assert_eq!(client.data(REVISIONS).await["items"], json!([]));
    assert_eq!(reader.data(ARTICLE).await["body"], "SecretParagraph");
    client.post(PUBLISH, &token, S::CONFLICT).await;
}

#[tokio::test]
async fn editing_a_published_post_preserves_its_text_and_terms_until_atomic_release() {
    let client = Client::installed_owner().await;
    let reader = client.visitor();
    client
        .post(TAGS, &json!({"slug":"field","name":"Field"}), S::CREATED)
        .await;
    let data =
        json!({"slug":"first-post","title":"PublicTitle","body":"Old text","tags":["field"]});
    client.post(POSTS, &data, S::CREATED).await;
    let original = client.data(ARTICLE).await;
    let public = [
        "/",
        "/posts/first-post",
        "/archive",
        "/rss.xml",
        "/tags/field",
        "/rss.xml?tag=field",
    ];
    for path in public {
        assert!(reader.get(path, S::OK).await.contains("PublicTitle"));
    }
    let mut save = json!({"slug":"first-post","title":"WorkingCopy","body":"PrivateBody"});
    client.post(DRAFTS, &save, S::CONFLICT).await;
    save["base_version"] = client.data(EDIT).await["version"].clone();
    client.post(DRAFTS, &save, S::CREATED).await;
    let draft = client.data(DRAFT).await;
    assert_eq!(draft["tags"], json!(["field"]));
    let mut edit =
        json!({"title":"RevisedTitle","body":"New words","version":draft["version"],"tags":[]});
    client.put(DRAFT, &edit, S::OK).await;
    let updated = client.data(DRAFT).await;
    assert_eq!(updated["tags"], json!([]));
    assert_eq!(reader.data(ARTICLE).await, original);
    assert_eq!(reader.data(TAG).await["count"], 1);
    assert_eq!(client.data(REVISIONS).await["items"], json!([]));
    for path in public {
        let text = reader.get(path, S::OK).await;
        assert!(
            text.contains("PublicTitle") && !text.contains("RevisedTitle"),
            "{path}"
        );
    }
    edit["version"] = updated["version"].clone();
    edit["tags"] = json!(["missing"]);
    client.put(DRAFT, &edit, S::UNPROCESSABLE_ENTITY).await;
    assert_eq!(client.data(DRAFT).await, updated);
    client
        .post(PUBLISH, &json!({"version":updated["version"]}), S::OK)
        .await;
    let published = reader.data(ARTICLE).await;
    assert_eq!(published["published_at"], original["published_at"]);
    assert_eq!(published["tags"], json!([]));
    assert_eq!(reader.data(TAG).await["count"], 0);
    assert_eq!(
        client.data(REVISIONS).await["items"][0]["title"],
        "PublicTitle"
    );
    for path in public {
        let text = reader.get(path, S::OK).await;
        assert!(!text.contains("PublicTitle"), "{path}");
        assert_eq!(
            text.contains("RevisedTitle"),
            !path.contains("tag"),
            "{path}"
        );
    }
}

#[tokio::test]
async fn stale_drafts_cannot_overwrite_discard_or_publish_a_newer_copy() {
    let client = Client::installed_owner().await;
    let first = json!({"title":"","body":"A start","slug":"first-post"});
    client.post(DRAFTS, &first, S::CREATED).await;
    client.post(DRAFTS, &first, S::CONFLICT).await;
    let version = client.data(DRAFT).await["version"].clone();
    let token = json!({"version":version});
    client.post(PUBLISH, &token, S::UNPROCESSABLE_ENTITY).await;
    let edit = json!({"version":version,"title":"Next","body":"Newer"});
    let reply = client.put(DRAFT, &edit, S::OK).await;
    assert!(!reply.body.contains("Newer"));
    client.put(DRAFT, &edit, S::CONFLICT).await;
    client.post(PUBLISH, &token, S::CONFLICT).await;
    client
        .request(
            Method::DELETE,
            DRAFT,
            Some(ORIGIN),
            Some(&token),
            S::CONFLICT,
        )
        .await;
    let current = client.data(DRAFT).await;
    assert_eq!(current["body"], "Newer");
    client.get(ARTICLE, S::NOT_FOUND).await;
    client
        .request(
            Method::DELETE,
            DRAFT,
            Some(ORIGIN),
            Some(&json!({"version":current["version"]})),
            S::OK,
        )
        .await;
    client.get(DRAFT, S::NOT_FOUND).await;
    client.post(DRAFTS, &first, S::CREATED).await;
    client.put(DRAFT, &edit, S::CONFLICT).await;
}

#[tokio::test]
async fn restoring_a_revision_requires_review_before_the_working_copy_can_replace_it() {
    let client = Client::installed_owner().await;
    client
        .post(
            POSTS,
            &json!({"slug":"first-post","title":"Original","body":"A"}),
            S::CREATED,
        )
        .await;
    client
        .put(ARTICLE, &json!({"title":"Second","body":"B"}), S::OK)
        .await;
    let base = client.data(EDIT).await["version"].clone();
    client
        .post(
            DRAFTS,
            &json!({"slug":"first-post","title":"Private","body":"C","base_version":base}),
            S::CREATED,
        )
        .await;
    let id = client.data(REVISIONS).await["items"][0]["id"].clone();
    client
        .post(
            &format!("{REVISIONS}/{id}/restore"),
            &json!({"version":base}),
            S::OK,
        )
        .await;
    let draft = client.data(DRAFT).await;
    assert_eq!(draft["body"], "C");
    assert_eq!(draft["base_version"], base);
    assert_ne!(draft["current_version"], base);
    let token = json!({"version":draft["version"]});
    let response = client.post(PUBLISH, &token, S::CONFLICT).await;
    assert!(response.body.contains("POST_CHANGED"));
    let mut save = json!({"title":"Merged","body":"A + C","version":draft["version"]});
    client.put(DRAFT, &save, S::CONFLICT).await;
    let review = client.get(FORM, S::OK).await;
    assert!(review.contains("name=\"reviewed_version\""));
    assert!(!review.contains("value=\"publish\""));
    assert_eq!(client.data(ARTICLE).await["title"], "Original");
    save["base_version"] = draft["current_version"].clone();
    client.put(DRAFT, &save, S::OK).await;
    let merged = client.data(DRAFT).await;
    client
        .post(PUBLISH, &json!({"version":merged["version"]}), S::OK)
        .await;
    assert_eq!(client.data(ARTICLE).await["body"], "A + C");
    assert_eq!(
        client.data(REVISIONS).await["items"][0]["title"],
        "Original"
    );
}

#[tokio::test]
async fn native_forms_preserve_failed_edits_and_only_acknowledge_committed_snapshots() {
    let client = Client::installed_owner().await;
    let receipt = "abcd".repeat(8);
    let mut fields = vec![
        ("title", ""),
        ("body", "\r\n</textarea> & A\r\n"),
        ("slug", "first-post"),
        ("intent", "draft"),
        ("receipt", receipt.as_str()),
    ];
    let result = client
        .submit("/admin/posts/new", &fields, S::SEE_OTHER)
        .await;
    assert_eq!(
        result.headers[header::LOCATION],
        format!("{FORM}?saved={receipt}")
    );
    let version = client.data(DRAFT).await["version"].to_string();
    fields.push(("draft_version", &version));
    fields[0].1 = "Useful";
    fields[3].1 = "publish";
    fields.push(("tags", "missing"));
    let failed = client.submit(FORM, &fields, S::UNPROCESSABLE_ENTITY).await;
    assert!(
        failed
            .body
            .contains("\n\n&lt;/textarea&gt; &amp; A\n</textarea>")
    );
    assert!(!failed.headers.contains_key(header::LOCATION));
    assert_eq!(client.data(DRAFT).await["body"], "\n</textarea> & A\n");
    fields.pop();
    fields[1].1 = "Uncommitted edit";
    let success = client.submit(FORM, &fields, S::SEE_OTHER).await;
    assert_eq!(
        success.headers[header::LOCATION],
        format!("/admin?saved={receipt}")
    );
    assert_eq!(client.data(ARTICLE).await["body"], "Uncommitted edit");
    let stale = client.submit(FORM, &fields, S::CONFLICT).await;
    assert!(stale.body.contains("Uncommitted edit"));
    client.get(DRAFT, S::NOT_FOUND).await;
}

#[tokio::test]
async fn drafts_validate_input_and_paginate_across_all_languages() {
    let client = Client::installed_owner().await;
    for input in [
        json!({"slug":"first-post","title":" ","body":"\n"}),
        json!({"slug":"Bad/Slug","title":"Hey","body":""}),
        json!({"slug":"bad","title":"x","body":"bad\u{0}"}),
        json!({"slug":"bad","title":"x".repeat(201),"body":"body"}),
        json!({"slug":"bad","title":"x","body":"body","tags":vec!["test";101]}),
    ] {
        client.post(DRAFTS, &input, S::UNPROCESSABLE_ENTITY).await;
    }
    for n in 0..21 {
        client
            .post(
                DRAFTS,
                &json!({"slug":format!("draft-{n}"),"title":format!("Title-{n}"),"body":""}),
                S::CREATED,
            )
            .await;
    }
    let first = client.data(DRAFTS).await;
    assert_eq!(first["total"], 21);
    assert_eq!(first["items"][0]["title"], "Title-20");
    assert_eq!(first["more"], true);
    let last = client.data(&format!("{DRAFTS}?page=2")).await;
    assert_eq!(last["items"][0]["slug"], "draft-0");
    assert_eq!(last["more"], false);
    let html = client.get("/en/admin/drafts?page=2", S::OK).await;
    for prefix in ["", "/en", "/ja", "/zh_Hant"] {
        assert!(html.contains(&format!("href=\"{prefix}/admin/drafts?page=2\"")));
    }
    client.get("/admin/drafts?page=3", S::NOT_FOUND).await;
    client.get(&format!("{DRAFTS}?page=0"), S::NOT_FOUND).await;
}

use super::*;

const PREFIXES: [&str; 4] = ["", "/en", "/ja", "/zh_Hant"];

const SITE: &str = "/admin/system/settings";
const SEO: &str = "/admin/tools/seo";

#[tokio::test]
async fn administration_pages_check_staff_origin_and_language() {
    let owner = Client::installed_owner().await;
    let (editor, _) = users::add(&owner, "sitewriter", "editor").await;
    let (admin, _) = users::add(&owner, "siteadmin", "admin").await;
    let mut guest = owner.visitor();
    guest.cookie = Some(String::new());
    for (prefix, heading, report) in [
        ("", "站点设置", "SEO 工具"),
        ("/en", "Site settings", "SEO tools"),
        ("/ja", "サイト設定", "SEO ツール"),
        ("/zh_Hant", "網站設定", "SEO 工具"),
    ] {
        for (route, label) in [(SITE, heading), (SEO, report)] {
            let url = format!("{prefix}{route}");
            for (client, where_to) in [(&guest, "/login"), (&editor, "/account")] {
                let reply = client
                    .request(Method::GET, &url, None, None, S::SEE_OTHER)
                    .await;
                assert_eq!(
                    reply.headers[header::LOCATION],
                    format!("{prefix}{where_to}")
                );
                client
                    .submit(&url, &[("confirm", "yes")], S::SEE_OTHER)
                    .await;
            }
            admin
                .request(
                    Method::POST,
                    &url,
                    Some("https://external.invalid"),
                    None,
                    S::FORBIDDEN,
                )
                .await;
            let page = admin.request(Method::GET, &url, None, None, S::OK).await;
            assert!(page.body.contains(label) && page.body.contains("noindex, follow"));
            assert!(
                page.headers[header::CACHE_CONTROL]
                    .to_str()
                    .unwrap()
                    .contains("no-store")
            );
            assert!(page.body.contains(&format!("action=\"{url}")));
            assert!(!page.body.contains("rel=\"canonical\""));
        }
    }
}

#[tokio::test]
async fn settings_save_only_one_typed_public_field_and_preserve_others() {
    let owner = Client::installed_owner().await;
    let all = |text: &str| serde_json::from_str::<Value>(text).unwrap();
    let mut count = 0;
    for group in ["basic", "features", "comments", "seo"] {
        let url = format!("/en{SITE}?group={group}");
        let html = owner.get(&url, S::OK).await;
        let api = all(&owner.get(&format!("/api/settings/{group}"), S::OK).await);
        for key in api["data"].as_object().unwrap().keys() {
            if group == "basic" && key == "about_page_html" {
                assert!(html.contains("href=\"/en/admin/content/about\""));
                continue;
            }
            assert_eq!(
                html.matches(&format!("name=\"key\" value=\"{key}\""))
                    .count(),
                1,
                "{key}"
            );
            count += 1;
        }
        assert!(!html.contains("about_page_html"));
    }
    assert_eq!(count, 31);
    for (group, key, value, expected) in [
        (
            "basic",
            "site_name",
            "Notes & \"tea\"",
            json!("Notes & \"tea\""),
        ),
        (
            "basic",
            "description",
            "A local site",
            json!("A local site"),
        ),
        ("features", "enable_friend_apply", "true", json!(true)),
        ("comments", "max_length", "321", json!(321)),
        (
            "seo",
            "robots_txt",
            "User-agent: *\r\nDisallow: /test/",
            json!("User-agent: *\nDisallow: /test/"),
        ),
        ("seo", "default_title", "Notes", json!("Notes")),
    ] {
        let path = format!("/en{SITE}?group={group}");
        let before = all(&owner.get("/api/settings", S::OK).await);
        let response = owner
            .submit(&path, &[("key", key), ("value", value)], S::SEE_OTHER)
            .await;
        assert_eq!(
            response.headers[header::LOCATION],
            format!("{path}&saved={key}#{key}")
        );
        let result = owner.get(&format!("{path}&saved={key}"), S::OK).await;
        assert!(result.contains("Saved"));
        let saved = all(&owner.get("/api/settings", S::OK).await);
        let mut wanted = before;
        wanted["groups"][group][key] = expected;
        assert_eq!(saved, wanted);
    }
    let html = owner.get(SITE, S::OK).await;
    assert!(html.contains("Notes &amp; &quot;tea&quot;"));
    assert!(
        owner
            .visitor()
            .get("/friends", S::OK)
            .await
            .contains("name=\"url\"")
    );
    assert!(
        owner
            .visitor()
            .get("/robots.txt", S::OK)
            .await
            .contains("/test/")
    );
    let snapshot = owner.get("/api/settings", S::OK).await;
    for (group, key, value, status) in [
        (
            "basic",
            "about_page_html",
            "ignored",
            S::UNPROCESSABLE_ENTITY,
        ),
        (
            "basic",
            "site_name",
            "<script>alert(1)</script>",
            S::UNPROCESSABLE_ENTITY,
        ),
        ("seo", "robots_txt", "</textarea>", S::UNPROCESSABLE_ENTITY),
        (
            "features",
            "enable_friend_apply",
            "bad",
            S::UNPROCESSABLE_ENTITY,
        ),
        ("comments", "max_length", "99", S::BAD_REQUEST),
    ] {
        let bad = owner
            .submit(
                &format!("/en{SITE}?group={group}"),
                &[("key", key), ("value", value)],
                status,
            )
            .await;
        assert!(bad.body.contains("Not saved.") && !bad.body.contains("<script>alert"));
    }
    assert_eq!(snapshot, owner.get("/api/settings", S::OK).await);
    owner
        .get(&format!("{SITE}?group=private"), S::NOT_FOUND)
        .await;
}

#[tokio::test]
async fn seo_report_matches_publication_scores_and_refreshes_after_confirmation() {
    let db = Database::connect("sqlite::memory:").await.unwrap();
    let owner = Client::install_on(db.clone()).await;
    for i in 0..21 {
        db.publish(
            &format!("entry-{i}"),
            "SEO <script>example</script>",
            "Example",
        )
        .await
        .unwrap();
    }
    let path = format!("/en{SEO}");
    let first = owner.get(&path, S::OK).await;
    let report: Value = serde_json::from_str(
        &owner
            .get("/api/seo/scores?page=1&page_size=20", S::OK)
            .await,
    )
    .unwrap();
    assert_eq!(report["items"].as_array().unwrap().len(), 20);
    for item in report["items"].as_array().unwrap() {
        let link = format!("/en/posts/{}\"", item["slug"].as_str().unwrap());
        let card = first
            .split_once(&link)
            .unwrap()
            .1
            .split_once("</article>")
            .unwrap()
            .0;
        assert!(card.contains(&format!("{}/100", item["score"])));
    }
    assert!(first.contains("Missing cover image") && first.contains("Add at least one tag"));
    assert!(!first.contains("<script>example") && first.contains("&lt;script&gt;"));
    assert!(first.contains(&format!("{path}?page=2")));
    let last = owner.get(&format!("{path}?page=2"), S::OK).await;
    assert!(last.contains("rel=\"prev\"") && !last.contains("rel=\"next\""));
    owner.get(&format!("{path}?page=3"), S::SEE_OTHER).await;
    owner
        .submit(&path, &[("confirm", "no")], S::UNPROCESSABLE_ENTITY)
        .await;
    let reply = owner
        .submit(&path, &[("confirm", "yes")], S::SEE_OTHER)
        .await;
    let dest = reply.headers[header::LOCATION].to_str().unwrap();
    assert_eq!(dest, format!("{path}?refreshed=true"));
    assert!(owner.get(dest, S::OK).await.contains("Cache cleared."));
}

async fn features(owner: &Client, changes: Value) {
    owner
        .request(
            Method::PATCH,
            "/api/settings/features",
            Some(ORIGIN),
            Some(&changes),
            S::OK,
        )
        .await;
}

#[tokio::test]
async fn friend_form_reuses_approval_and_captcha_rules() {
    let owner = Client::installed_owner().await;
    let mut guest = owner.visitor();
    guest.cookie = Some(String::new());
    let fields = [
        ("name", "Tea & notes"),
        ("url", "https://tea.invalid"),
        ("description", "Pending text"),
        ("logo", ""),
    ];
    let path = "/en/friends";
    assert!(!guest.get(path, S::OK).await.contains("name=\"url\""));
    guest.submit(path, &fields, S::FORBIDDEN).await;
    features(&owner, json!({"enable_friend_apply":true})).await;
    guest
        .submit(
            path,
            &[("name", "Invalid"), ("url", "javascript:alert(1)")],
            S::UNPROCESSABLE_ENTITY,
        )
        .await;
    let sent = guest.submit(path, &fields, S::OK).await;
    assert!(sent.body.contains("Submitted for review.") && !sent.body.contains("Pending text"));
    assert!(
        guest
            .submit(path, &fields, S::OK)
            .await
            .body
            .contains("Already listed")
    );
    let all: Value =
        serde_json::from_str(&owner.get("/api/admin/friend-links", S::OK).await).unwrap();
    assert_eq!(all[0]["name"], json!({"en":"Tea & notes"}));
    owner.put(&format!("/api/friend-links/{}",all[0]["id"]),&json!({"status":"approved","target_blank":true,"logo":"https://example.invalid/no-fetch.png"}),S::OK).await;
    for (prefix, title) in
        PREFIXES
            .into_iter()
            .zip(["友情链接", "Friend links", "相互リンク", "友情連結"])
    {
        let path = format!("{prefix}/friends");
        let html = guest.get(&path, S::OK).await;
        assert!(
            html.contains(title)
                && html.contains("Tea &amp; notes")
                && html.contains("Pending text")
        );
        assert!(html.contains("noopener noreferrer ugc") && !html.contains("no-fetch"));
        assert!(html.contains(&format!("action=\"{path}\"")));
    }
    features(&owner, json!({"enable_captcha":true})).await;
    let html = guest.get(path, S::OK).await;
    assert!(html.contains("/api/captcha/") && html.contains("name=\"captcha_key\""));
    assert!(
        !owner
            .get(path, S::OK)
            .await
            .contains("name=\"captcha_code\"")
    );
    guest.submit(path, &fields, S::BAD_REQUEST).await;
    owner.submit(path, &fields, S::OK).await;
}

#[tokio::test]
async fn search_filters_public_titles_and_excerpts_only_and_keeps_locale() {
    let owner = Client::installed_owner().await;
    let c = owner.visitor();
    owner
        .post(
            "/api/search-placeholders",
            &json!({"text":{"zh":"中文提示","en":"Example query"}}),
            S::CREATED,
        )
        .await;
    for path in [CATEGORIES, TAGS] {
        owner
            .post(path, &json!({"slug":"tea","name":"Tea"}), S::CREATED)
            .await;
    }
    owner.post(POSTS,&json!({"slug":"notes","title":"Summer & winter","body":"Ice cold","category":"tea","tags":["tea"]}),S::CREATED).await;
    owner
        .post(
            POSTS,
            &json!({"slug":"other","title":"Cold brew","body":"other"}),
            S::CREATED,
        )
        .await;
    for (prefix, title) in
        PREFIXES
            .into_iter()
            .zip(["搜索文章", "Search posts", "記事を検索", "搜尋文章"])
    {
        let path = format!("{prefix}/search");
        let empty = c.get(&path, S::OK).await;
        assert!(
            empty.contains(title)
                && empty.contains("noindex, follow")
                && !empty.contains("rel=\"canonical\"")
        );
        assert!(!empty.contains("Cold brew"));
        let results = c
            .request(
                Method::GET,
                &format!("{path}?q=COLD&category=tea&tag=tea"),
                None,
                None,
                S::OK,
            )
            .await;
        assert!(
            results.headers[header::CACHE_CONTROL]
                .to_str()
                .unwrap()
                .contains("no-store")
        );
        assert!(
            results
                .body
                .contains(&format!("href=\"{prefix}/posts/notes\""))
        );
        assert!(
            results
                .body
                .contains("/ja/search?q=COLD&amp;category=tea&amp;tag=tea")
        );
        assert!(!results.body.contains("Cold brew"));
    }
    let html = c.get("/en/search?q=cold", S::OK).await;
    assert!(html.contains("Cold brew") && html.contains("Example query"));
    let none = c.get("/en/search?q=%22%3E%3Cscript%3E", S::OK).await;
    assert!(none.contains("No matching posts.") && !none.contains("<script>"));
    for url in [
        "/search?category=%2F",
        "/search?page=0",
        "/search?q=cold&page=2",
        "/search?batch=0",
    ] {
        c.get(url, S::NOT_FOUND).await;
    }
    features(&owner, json!({"enable_search":false})).await;
    let html = c.get("/en/search?q=cold", S::OK).await;
    assert!(
        html.contains("Search is disabled.")
            && !html.contains("Cold brew")
            && !html.contains("role=\"search\"")
    );
}

#[tokio::test]
async fn search_paginates_within_and_across_public_list_windows() {
    let db = Database::connect("sqlite::memory:").await.unwrap();
    let c = Client::install_on(db.clone()).await.visitor();
    for i in 0..201 {
        db.publish(&format!("sample-{i}"), &format!("Trail {i}"), "Text")
            .await
            .unwrap();
    }
    let first = c.get("/en/search?q=trail", S::OK).await;
    assert!(
        first.contains("/en/search?q=trail&amp;page=2")
            && first.contains("/en/search?q=trail&amp;batch=2")
    );
    let last = c.get("/en/search?q=trail&page=10", S::OK).await;
    assert!(last.contains("/en/search?q=trail&amp;page=9") && !last.contains("rel=\"next\""));
    let older = c.get("/en/search?q=trail&batch=2", S::OK).await;
    assert!(older.contains("/en/posts/sample-0") && !older.contains("/en/posts/sample-1\""));
}

#[tokio::test]
async fn public_document_precedes_article_recovery_and_private_content_stays_hidden() {
    let owner = Client::installed_owner().await;
    let guest = owner.visitor();
    owner
        .post(
            POSTS,
            &json!({"slug":"notebook","title":"Entry","body":"An article"}),
            S::CREATED,
        )
        .await;
    for prefix in PREFIXES {
        let path = format!("{prefix}/notebook?from=x%20y");
        let moved = guest
            .request(Method::GET, &path, None, None, S::MOVED_PERMANENTLY)
            .await;
        assert_eq!(
            moved.headers[header::LOCATION],
            format!("{prefix}/posts/notebook?from=x%20y")
        );
        assert_eq!(moved.headers[header::CACHE_CONTROL], "no-store");
        let missing = guest
            .get(&format!("{prefix}/not-found-here"), S::NOT_FOUND)
            .await;
        assert!(missing.contains("noindex") && !missing.contains("rel=\"canonical\""));
    }
    owner.post("/api/pages", &json!({"slug":"notebook","title":{"zh":"笔记","en":"Notes","ja":"手帳","zh_Hant":"筆記"},
        "content":{"zh":"<script>untrusted()</script> [unchanged]"}}), S::CREATED).await;
    owner.post("/api/pages", &json!({"slug":"private-page","title":{"zh":"Draft"},"status":"draft","content":{"zh":"Hidden"}}), S::CREATED).await;
    for (prefix, title) in PREFIXES.into_iter().zip(["笔记", "Notes", "手帳", "筆記"]) {
        let html = guest.get(&format!("{prefix}/notebook"), S::OK).await;
        assert!(
            html.contains(title) && html.contains("&lt;script&gt;") && html.contains("[unchanged]")
        );
        assert!(!html.contains("<script>") && !html.contains("noindex"));
        assert!(html.contains(&format!(
            r#"rel="canonical" href="{ORIGIN}{prefix}/notebook""#
        )));
        assert_eq!(html.matches("hreflang=").count(), 5);
        owner
            .get(&format!("{prefix}/private-page"), S::NOT_FOUND)
            .await;
    }
}

#[tokio::test]
async fn display_preference_is_local_private_and_independent_of_public_html() {
    let owner = Client::installed_owner().await;
    let mut guest = owner.visitor();
    let original = guest.get("/posts", S::OK).await;
    for (prefix, title) in
        PREFIXES
            .into_iter()
            .zip(["显示偏好", "Display preferences", "表示設定", "顯示偏好"])
    {
        let path = format!("{prefix}/settings");
        let page = guest.request(Method::GET, &path, None, None, S::OK).await;
        assert!(page.body.contains(title) && page.body.contains("noindex, follow"));
        assert!(page.body.contains(&format!("action=\"{path}\"")));
        assert!(
            page.headers[header::CACHE_CONTROL]
                .to_str()
                .unwrap()
                .contains("no-store")
        );
        assert!(
            guest
                .get(&format!("{path}/palette.css"), S::OK)
                .await
                .is_empty()
        );
    }
    for mode in ["dark", "light", "system"] {
        let response = owner
            .submit("/ja/settings", &[("mode", mode)], S::SEE_OTHER)
            .await;
        assert_eq!(response.headers[header::LOCATION], "/ja/settings");
        let cookie = response.headers[header::SET_COOKIE].to_str().unwrap();
        assert!(cookie.starts_with("rosetta_display=") && cookie.contains("SameSite=Lax"));
        assert_eq!(cookie.contains("Max-Age=0"), mode == "system");
        guest.cookie = Some(cookie.split(';').next().unwrap().to_string());
        let page = guest.get("/ja/settings", S::OK).await;
        assert!(page.contains(&format!("value=\"{mode}\" checked")));
        let css = guest
            .request(Method::GET, "/en/settings/palette.css", None, None, S::OK)
            .await;
        assert!(
            css.headers[header::CACHE_CONTROL]
                .to_str()
                .unwrap()
                .contains("no-store")
        );
        if mode == "system" {
            assert!(css.body.is_empty());
        } else {
            assert!(css.body.contains(&format!("color-scheme:{mode}")));
        }
        assert_eq!(guest.get("/posts", S::OK).await, original);
    }
    owner
        .submit("/settings", &[("mode", "other")], S::UNPROCESSABLE_ENTITY)
        .await;
    owner
        .request(
            Method::POST,
            "/settings",
            Some("https://other.invalid"),
            None,
            S::FORBIDDEN,
        )
        .await;
}

use super::*;

#[tokio::test]
async fn public_catalog_is_ordered_and_only_returns_embedded_entries() {
    let owner = Client::installed_owner().await;
    let anon = owner.visitor();
    let catalog = anon.data("/api/docs/list").await;
    assert_eq!(catalog["language"], "zh-CN");
    assert_eq!(catalog.as_object().unwrap().len(), 2);
    assert_eq!(catalog["items"].as_array().unwrap().len(), 4);
    for (i, slug) in ["index", "rest-api", "theme-tutorial", "plugin-tutorial"]
        .iter()
        .enumerate()
    {
        let item = &catalog["items"][i];
        assert_eq!(item["slug"], *slug);
        assert_eq!(item["order"], i * 10);
        assert_eq!(item["available"], true);
        let path = format!("/api/docs/{slug}");
        let doc = anon.data(&path).await;
        assert_eq!(doc, owner.data(&path).await);
        assert_eq!(doc["slug"], *slug);
        assert_eq!(doc["language"], "zh-CN");
        assert_eq!(doc["title"], item["title"]);
        assert!(
            doc["markdown"]
                .as_str()
                .unwrap()
                .starts_with(&format!("# {}\n", item["title"].as_str().unwrap()))
        );
    }
    for slug in ["x", "UPPER", "bad_name", "..%2Findex", &"a".repeat(65)] {
        let body = anon
            .get(
                &format!("/api/docs/{slug}"),
                StatusCode::UNPROCESSABLE_ENTITY,
            )
            .await;
        assert!(body.contains("VALIDATION_FAILED"));
    }
    let missing = anon.get("/api/docs/unknown", StatusCode::NOT_FOUND).await;
    assert_eq!(
        serde_json::from_str::<Value>(&missing).unwrap()["success"],
        false
    );
}

#[tokio::test]
async fn localized_reader_requires_staff_and_renders_only_known_markdown() {
    let owner = Client::installed_owner().await;
    let (editor, _) = users::add(&owner, "doceditor", "editor").await;
    for prefix in ["", "/en", "/ja", "/zh_Hant"] {
        let root = format!("{prefix}/admin/docs");
        for c in [&owner.visitor(), &editor] {
            c.get(&root, StatusCode::SEE_OTHER).await;
        }
        for path in [&root, &format!("{root}/"), &format!("{root}/index")] {
            let page = owner
                .request(Method::GET, path, None, None, StatusCode::OK)
                .await;
            assert_eq!(page.headers[header::CACHE_CONTROL], "no-store, private");
            assert!(page.body.contains("开发文档首页"));
            assert!(page.body.contains(&format!("{root}/theme-tutorial")));
            assert!(page.body.contains("noindex"));
        }
        let detail = owner
            .get(&format!("{root}/theme-tutorial/extra"), StatusCode::OK)
            .await;
        assert!(detail.contains("paper-demo") && detail.contains("<pre>"));
        owner
            .get(&format!("{root}/unknown"), StatusCode::NOT_FOUND)
            .await;
    }
}

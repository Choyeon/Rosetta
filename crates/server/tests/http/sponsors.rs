use super::*;
use StatusCode as S;
use search_placeholders::parse;

#[tokio::test]
async fn donation_visibility_precedence_and_projection() {
    let db = Database::connect("sqlite::memory:").await.unwrap();
    let c = Client::install_on(db.clone()).await.visitor();
    let api = "/api/sponsors";
    assert_eq!(parse(&c.get(api, S::OK).await), json!([]));
    let legacy = json!([{"name":"Fallback","internal":"forbidden"}]);
    db.save_seo_settings(&[("SPONSORS".into(), legacy.to_string())].into())
        .await
        .unwrap();
    assert_eq!(
        parse(&c.get(api, S::OK).await),
        json!([{"name":"Fallback","avatar":"","amount":"","date":""}])
    );
    let mut group = json!({
        "title":{"zh":"支持","ja":"応援","en":"Support","zh_Hant":"贊助"},
        "description":"abc & xyz",
        "methods":[{"name":"Synthetic method","image":"https://unused.invalid/image","note":"For tests"}],
        "sponsors":[{"name":"<script>bad</script>","amount":25,"avatar":"javascript:bad","private":"forbidden","date":"2025-01-01"},null,{"name":""}]
    });
    db.save_seo_settings(&[("donate".into(), group.to_string())].into())
        .await
        .unwrap();
    assert_eq!(
        parse(&c.get(api, S::OK).await),
        json!([{"name":"<script>bad</script>","amount":"25","avatar":"","date":"2025-01-01"}])
    );
    for (prefix, title) in [
        ("", "支持"),
        ("/ja", "応援"),
        ("/en", "Support"),
        ("/zh_Hant", "贊助"),
    ] {
        let html = c.get(&format!("{prefix}/sponsor"), S::OK).await;
        assert!(
            html.contains(title)
                && html.contains("abc &amp; xyz")
                && html.contains("&lt;script&gt;")
        );
        assert!(html.contains("Synthetic method") && !html.contains("unused.invalid"));
        assert!(!html.contains("<script>bad") && !html.contains("forbidden"));
    }
    for key in ["show_sponsors_list", "enable"] {
        group[key] = json!(false);
        group["sponsors"] = json!([]);
        db.save_seo_settings(&[("donate".into(), group.to_string())].into())
            .await
            .unwrap();
        assert_eq!(parse(&c.get(api, S::OK).await), json!([]));
        let html = c.get("/sponsor", S::OK).await;
        assert!(!html.contains("Fallback"));
        assert_eq!(html.contains("Synthetic method"), key != "enable");
        group[key] = json!(true);
    }
}

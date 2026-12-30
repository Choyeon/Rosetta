use super::*;
use StatusCode as S;

const LEGACY: &str = "/api/blog/site-stats";
const CURRENT: &str = "/api/v1/site-stats";

async fn stats(c: &Client) -> Value {
    serde_json::from_str(&c.get(LEGACY, S::OK).await).unwrap()
}

#[tokio::test]
async fn site_counts_only_live_posts_and_distinct_used_terms_after_writes() {
    let c = Client::installed_owner().await;
    let guest = c.visitor();
    let empty = json!({"total_posts":0,"total_words":0,"total_categories":0,"total_tags":0});
    assert_eq!(stats(&guest).await, empty);
    for path in [CATEGORIES, TAGS] {
        for slug in ["field", "unused"] {
            c.post(path, &json!({"slug":slug,"name":slug}), S::CREATED)
                .await;
        }
    }
    c.post("/api/v1/drafts",&json!({"slug":"draft","title":"Draft","body":"Hidden","category":"unused","tags":["unused"]}),S::CREATED).await;
    assert_eq!(stats(&guest).await, empty);
    let mut item = json!({"slug":"first-post","title":"Notes","body":"中文 ABC 123 `skip`\n```rs\ncode\n```","category":"field","tags":["field"]});
    c.post(POSTS, &item, S::CREATED).await;
    let one = json!({"total_posts":1,"total_words":5,"total_categories":1,"total_tags":1});
    assert_eq!(stats(&guest).await, one);
    item["slug"] = json!("second");
    item["tags"] = json!(["field", "unused"]);
    c.post(POSTS, &item, S::CREATED).await;
    let both = json!({"total_posts":2,"total_words":10,"total_categories":1,"total_tags":2});
    assert_eq!(guest.data(CURRENT).await, both);
    c.put(ARTICLE, &json!({"title":"Notes","body":"abcd"}), S::OK)
        .await;
    assert_eq!(stats(&guest).await["total_words"], 9);
    let edit = c.data("/api/v1/posts/second/edit").await;
    c.post(
        "/api/v1/posts/second/withdraw",
        &json!({"version":edit["version"]}),
        S::OK,
    )
    .await;
    c.delete(TAG).await;
    assert_eq!(
        stats(&guest).await,
        json!({"total_posts":1,"total_words":4,"total_categories":1,"total_tags":0})
    );
}

#[tokio::test]
async fn concurrent_home_and_api_share_public_totals_without_author_fields() {
    let c = Client::installed_owner().await;
    let guest = c.visitor();
    c.put(
        "/api/users/me/preferences",
        &json!({"public_profile":false,"show_stats":false,"show_posts":false}),
        S::OK,
    )
    .await;
    c.post(
        POSTS,
        &json!({"slug":"first-post","title":"Title","body":"Rosetta 中文"}),
        S::CREATED,
    )
    .await;
    let (legacy, versioned, home) =
        tokio::join!(stats(&guest), c.data(CURRENT), guest.get("/", S::OK));
    assert_eq!(
        legacy,
        json!({"total_posts":1,"total_words":9,"total_categories":0,"total_tags":0})
    );
    assert_eq!(legacy, versioned);
    assert!(home.contains("站点统计"));
    for (path, label) in [
        ("/en", "Site statistics"),
        ("/ja", "サイト統計"),
        ("/zh_Hant", "站點統計"),
    ] {
        let html = guest.get(path, S::OK).await;
        let block = html
            .split_once("<dl ")
            .unwrap()
            .1
            .split_once("</dl>")
            .unwrap()
            .0;
        assert!(
            block.contains("class=\"site-stats\"") && block.contains(label),
            "{block}"
        );
        assert_eq!(block.matches("<dd>").count(), 4);
        assert!(block.contains("<dd>9</dd>"));
        assert!(!block.contains("owner"));
    }
    assert!(!guest.get("/posts", S::OK).await.contains("site-stats"));
}

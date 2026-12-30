use super::*;
use StatusCode as S;

#[path = "settings/switches.rs"]
mod switches;

const CONFIG: &str = "/api/config";
const FULL: &str = "/api/config/full";
const UPDATE: &str = "/api/admin/settings";
const BASIC: &str = "/api/settings/basic";

#[tokio::test]
async fn basic_patches_merge_only_known_overrides_across_all_cached_views() {
    let db = Database::connect("sqlite::memory:").await.unwrap();
    let c = Client::install_on(db.clone()).await;
    seed(
        &db,
        &[
            ("SITE_DESCRIPTION", "Flat"),
            (
                "basic",
                r#"{"subtitle":"Old","keywords":"Legacy","extra":"hidden"}"#,
            ),
            ("basic.extra", "hidden"),
            ("basic.logo", "//invalid"),
        ],
    )
    .await;
    let guest = c.visitor();
    let initial = read(&guest, "/api/settings/public").await;
    let old = &initial["groups"]["basic"];
    assert_eq!(old.as_object().unwrap().len(), 7);
    assert_eq!(old["site_name"], "Field notes");
    assert_eq!(old["description"], "Flat");
    assert_eq!(old["logo"], "");
    assert!(!initial.to_string().contains("hidden"));
    let mut managed = old.clone();
    managed["about_page_html"] = json!("");
    assert_eq!(read(&c, BASIC).await["data"], managed);
    assert_eq!(read(&guest, CONFIG).await["site_description"], "Flat");
    let edits = json!({"description":"Basic","subtitle":"","logo":"/logo.png","unknown":false});
    let result = patch(&c, "basic", edits.clone(), S::OK).await;
    assert_eq!(
        result["changed"],
        json!(["description", "logo", "subtitle"])
    );
    assert_eq!(result["data"]["keywords"], "Legacy");
    assert_eq!(patch(&c, "basic", edits, S::OK).await["changed"], json!([]));
    assert_eq!(
        read(&c, "/api/settings").await["groups"]["basic"],
        result["data"]
    );
    let mut public = result["data"].clone();
    assert_eq!(
        public.as_object_mut().unwrap().remove("about_page_html"),
        Some(json!(""))
    );
    assert_eq!(
        read(&guest, "/api/settings/public").await["groups"]["basic"],
        public
    );
    let data = read(&guest, CONFIG).await;
    assert_eq!(data["site_description"], "Basic");
    assert_eq!(data["site_logo"], "/logo.png");
    assert_eq!(data["site_subtitle"], "");
    let (a, b) = tokio::join!(
        patch(&c, "basic", json!({"site_name":"One"}), S::OK),
        patch(&c, "basic", json!({"keywords":"Two"}), S::OK)
    );
    assert_eq!(a["changed"], json!(["site_name"]));
    assert_eq!(b["changed"], json!(["keywords"]));
    c.post(UPDATE, &json!({"site_description":"New flat"}), S::OK)
        .await;
    patch(&c, "seo", json!({"default_description":"SEO"}), S::OK).await;
    assert_eq!(read(&guest, CONFIG).await["site_description"], "SEO");
    assert_eq!(read(&c, BASIC).await["data"]["description"], "Basic");
    assert_eq!(
        item(&read(&c, FULL).await, "SITE_DESCRIPTION")["value"],
        "New flat"
    );
    patch(&c, "seo", json!({"default_description":""}), S::OK).await;
    let data = read(&guest, CONFIG).await;
    assert_eq!(data["site_name"], "One");
    assert_eq!(data["site_keywords"], "Two");
    assert_eq!(data["site_description"], "Basic");
    patch(&c, "basic", json!({"description":""}), S::OK).await;
    assert_eq!(read(&guest, CONFIG).await["site_description"], "New flat");
    let rows = db.seo_settings().await.unwrap();
    assert!(
        rows.iter()
            .any(|(k, v)| k == "basic" && v.contains("Legacy"))
    );
    assert!(!rows.iter().any(|(k, _)| k == "basic.unknown"));
}

#[tokio::test]
async fn about_is_a_staff_only_setting_with_atomic_validation_and_a_public_text_page() {
    let db = Database::connect("sqlite::memory:").await.unwrap();
    let owner = Client::install_on(db.clone()).await;
    let guest = owner.visitor();
    let (editor, _) = users::add(&owner, "aboutwriter", "editor").await;
    seed(&db, &[
        ("basic", r#"{"about_page_html":"Old body","description":"Site description","private":"hidden"}"#),
        ("ABOUT_PAGE_HTML", "ignored flat"),
    ]).await;
    let key = "about_page_html";
    assert_eq!(read(&owner, BASIC).await["data"][key], "Old body");
    assert!(guest.get("/about", S::OK).await.contains("Old body"));
    for (actor, status) in [(&guest, S::UNAUTHORIZED), (&editor, S::FORBIDDEN)] {
        patch(actor, "basic", json!({(key):"No"}), status).await;
    }
    owner
        .request(
            Method::PATCH,
            BASIC,
            Some("https://external.invalid"),
            Some(&json!({(key):"No"})),
            S::FORBIDDEN,
        )
        .await;
    let before = db.seo_settings().await.unwrap();
    for bad in [
        Value::Null,
        json!(1),
        json!({"zh":"x"}),
        json!("x\u{0}"),
        json!("<script>test</script>"),
        json!("文".repeat(10001)),
    ] {
        patch(
            &owner,
            "basic",
            json!({"description":"Should not change",(key):bad}),
            S::UNPROCESSABLE_ENTITY,
        )
        .await;
    }
    assert_eq!(db.seo_settings().await.unwrap(), before);
    let long = "文".repeat(10000);
    let result = patch(&owner, "basic", json!({(key):long}), S::OK).await;
    assert_eq!(result["changed"], json!([key]));
    assert_eq!(result["data"][key], long);
    assert_eq!(
        read(&owner, "/api/settings").await["groups"]["basic"],
        result["data"]
    );
    assert_eq!(
        patch(&owner, "basic", json!({(key):long}), S::OK).await["changed"],
        json!([])
    );
    assert!(guest.get("/about", S::OK).await.contains(&long));
    for path in ["/api/settings/public", CONFIG] {
        let public = read(&guest, path).await.to_string();
        assert!(!public.contains(key) && !public.contains(&long) && !public.contains("hidden"));
    }
    let result = patch(&owner, "basic", json!({(key):" \r\n\t "}), S::OK).await;
    assert_eq!(result["changed"], json!([key]));
    assert_eq!(result["data"][key], "");
    assert_eq!(read(&owner, BASIC).await["data"][key], "");
    let page = guest.get("/about", S::OK).await;
    assert!(
        page.contains("Site description") && !page.contains("Old body") && !page.contains(&long)
    );
    assert!(
        db.seo_settings()
            .await
            .unwrap()
            .iter()
            .any(|(k, v)| k == "basic" && v.contains("Old body"))
    );
}

#[tokio::test]
async fn basic_group_rejects_unauthorized_and_invalid_batches_before_writing() {
    let db = Database::connect("sqlite::memory:").await.unwrap();
    let c = Client::install_on(db.clone()).await;
    let guest = c.visitor();
    let (editor, _) = users::add(&c, "basiceditor", "editor").await;
    let change = json!({"description":"Changed"});
    for (client, status) in [(&guest, S::UNAUTHORIZED), (&editor, S::FORBIDDEN)] {
        client.get(BASIC, status).await;
        patch(client, "basic", change.clone(), status).await;
    }
    c.request(Method::PATCH, BASIC, None, Some(&change), S::FORBIDDEN)
        .await;
    patch(&c, "basic", json!([]), S::BAD_REQUEST).await;
    for value in [
        json!(false),
        Value::Null,
        json!("//invalid"),
        json!("relative"),
    ] {
        patch(
            &c,
            "basic",
            json!({"description":"Changed","logo":value}),
            S::UNPROCESSABLE_ENTITY,
        )
        .await;
    }
    assert!(db.seo_settings().await.unwrap().is_empty());
}

fn item<'a>(form: &'a Value, name: &str) -> &'a Value {
    form["groups"]
        .as_array()
        .unwrap()
        .iter()
        .flat_map(|group| group["settings"].as_array().unwrap())
        .find(|field| field["key"] == name)
        .unwrap()
}

#[tokio::test]
async fn staff_form_shows_whitelisted_flat_values_even_when_groups_override_them() {
    let db = Database::connect("sqlite::memory:").await.unwrap();
    let c = Client::install_on(db.clone()).await;
    seed(
        &db,
        &[
            ("SITE_DESCRIPTION", "Flat"),
            ("SITE_NAME", "Current"),
            ("SITE_LOGO", "//invalid"),
            ("ENABLE_SEARCH", "false"),
            ("basic", r#"{"description":"Grouped","extra":"hidden"}"#),
            ("features", r#"{"enable_search":true}"#),
            ("SEO_TITLE", "hidden"),
            ("OTHER", "hidden"),
        ],
    )
    .await;
    let form = read(&c, FULL).await;
    let groups = form["groups"].as_array().unwrap();
    let names: Vec<_> = groups.iter().map(|g| g["name"].as_str().unwrap()).collect();
    assert_eq!(
        names,
        ["basic", "footer", "social", "features", "maintenance"]
    );
    let actual: std::collections::BTreeSet<_> = groups
        .iter()
        .flat_map(|g| g["settings"].as_array().unwrap())
        .map(|i| i["key"].as_str().unwrap())
        .collect();
    assert_eq!(actual.len(), 29);
    assert!(!form.to_string().contains("hidden"));
    assert_eq!(item(&form, "SITE_NAME")["required"], true);
    assert_eq!(item(&form, "SITE_NAME")["value"], "Current");
    assert_eq!(item(&form, "SITE_DESCRIPTION")["value"], "Flat");
    assert_eq!(item(&form, "SITE_DESCRIPTION")["type"], "textarea");
    assert_eq!(item(&form, "SITE_LOGO")["value"], "");
    assert_eq!(item(&form, "ENABLE_SEARCH")["value"], false);
    assert_eq!(item(&form, "ENABLE_SEARCH")["default"], true);
    assert_eq!(item(&form, "MAINTENANCE_MODE")["default"], false);
    let public = read(&c.visitor(), CONFIG).await;
    assert_eq!(public["site_description"], "Grouped");
    assert_eq!(public["enable_search"], true);
}

#[tokio::test]
async fn staff_settings_require_a_current_role_and_writes_also_require_same_origin() {
    let c = Client::installed_owner().await;
    let (editor, _) = users::add(&c, "siteeditor", "editor").await;
    let change = json!({"site_name":"Changed"});
    let guest = c.visitor();
    for (client, status) in [(&guest, S::UNAUTHORIZED), (&editor, S::FORBIDDEN)] {
        client.get(FULL, status).await;
        client.post(UPDATE, &change, status).await;
    }
    for origin in [None, Some("https://other.example")] {
        c.request(Method::POST, UPDATE, origin, Some(&change), S::FORBIDDEN)
            .await;
    }
    assert_eq!(read(&guest, CONFIG).await["site_name"], "Field notes");
    let (staff, _) = users::add(&c, "siteadmin", "admin").await;
    assert_eq!(read(&staff, FULL).await, read(&c, FULL).await);
    staff.post(UPDATE, &change, S::OK).await;
    assert_eq!(read(&guest, CONFIG).await["site_name"], "Changed");
}

#[tokio::test]
async fn flat_updates_are_atomic_typed_and_never_persist_unsupported_keys() {
    let db = Database::connect("sqlite::memory:").await.unwrap();
    let c = Client::install_on(db.clone()).await;
    let guest = c.visitor();
    let before = read(&guest, CONFIG).await;
    for bad in [
        json!([]),
        json!({"site_name":1}),
        json!({"site_name":"字".repeat(101)}),
        json!({"site_name":"Changed","enable_comments":"false"}),
        json!({"site_name":"Changed","site_logo":"//invalid"}),
        json!({"site_name":"Changed","footer_text":"<tag>"}),
        json!({"site_description":"Changed","site_url":"/relative"}),
        json!({"site_description":"Changed","enable_search":1}),
        json!({"enable_search":true,"icp_number":"a".repeat(51)}),
    ] {
        c.post(UPDATE, &bad, S::UNPROCESSABLE_ENTITY).await;
    }
    for ignored in [
        json!({}),
        json!({"SITE_NAME":"ignored","basic":{},"extra":true}),
    ] {
        let reply = c.post(UPDATE, &ignored, S::OK).await;
        assert_eq!(
            serde_json::from_str::<Value>(&reply.body).unwrap(),
            json!({"success":true,"message":"没有需要更新的设置"})
        );
    }
    assert!(db.seo_settings().await.unwrap().is_empty());
    assert_eq!(read(&guest, CONFIG).await, before);
    let body = json!({"site_name":"字".repeat(100),"footer_text":"Text","site_logo":"/logo.png",
        "enable_rss_feed":false,"maintenance_mode":true,"site_icon":"/icon.png",
        "site_url":"https://site.example","extra":"ignored","default_og_image":"/ignored.png"});
    let reply = c.post(UPDATE, &body, S::OK).await;
    assert_eq!(
        serde_json::from_str::<Value>(&reply.body).unwrap(),
        json!({"success":true,"message":"设置已保存"})
    );
    let stored = db.seo_settings().await.unwrap();
    assert_eq!(stored.len(), 7);
    assert!(stored.iter().all(|(k, _)| *k == k.to_ascii_uppercase()));
    let data = read(&guest, CONFIG).await;
    for key in [
        "site_name",
        "footer_text",
        "site_logo",
        "enable_rss_feed",
        "maintenance_mode",
        "site_url",
        "site_icon",
    ] {
        assert_eq!(data[key], body[key], "{key}");
    }
    assert_eq!(data["enable_rss"], false);
    assert!(data["default_og_image"].is_null());
    c.post(
        UPDATE,
        &json!({"site_name":null,"footer_text":null,"site_logo":null,"maintenance_mode":null}),
        S::OK,
    )
    .await;
    let data = read(&guest, CONFIG).await;
    assert_eq!(data["site_name"], "Field notes");
    assert_eq!(data["maintenance_mode"], false);
    assert_eq!(data["enable_rss_feed"], false);
    assert!(data["footer_text"].is_null() && data["site_logo"].is_null());
    assert_eq!(item(&read(&c, FULL).await, "SITE_LOGO")["value"], "");
    let reopened = Client {
        app: rosetta::app(db, ORIGIN).await.unwrap(),
        ..guest
    };
    assert_eq!(read(&reopened, CONFIG).await, data);
}

#[tokio::test]
async fn site_and_seo_writers_preserve_both_views_after_warm_reads() {
    let c = Client::installed_owner().await;
    let guest = c.visitor();
    read(&guest, CONFIG).await;
    read(&c, FULL).await;
    let flat = json!({"site_description":"Flat","enable_comments":false});
    let second = json!({"site_name":"Updated"});
    let _ = tokio::join!(
        c.post(UPDATE, &flat, S::OK),
        c.post(UPDATE, &second, S::OK),
        patch(&c, "seo", json!({"default_description":"Override"}), S::OK),
    );
    let data = read(&guest, CONFIG).await;
    assert_eq!(data["site_name"], "Updated");
    assert_eq!(data["site_description"], "Override");
    assert_eq!(data["enable_comments"], false);
    let form = read(&c, FULL).await;
    assert_eq!(item(&form, "SITE_DESCRIPTION")["value"], "Flat");
    assert_eq!(item(&form, "ENABLE_COMMENTS")["value"], false);
    patch(&c, "seo", json!({"default_description":""}), S::OK).await;
    assert_eq!(read(&guest, CONFIG).await["site_description"], "Flat");
}

async fn read(c: &Client, path: &str) -> Value {
    let reply = c.request(Method::GET, path, None, None, S::OK).await;
    assert_eq!(reply.headers[header::CACHE_CONTROL], "no-store, private");
    serde_json::from_str(&reply.body).unwrap()
}

async fn seed(db: &Database, rows: &[(&str, &str)]) {
    let values = rows
        .iter()
        .map(|&(k, v)| (k.to_owned(), v.to_owned()))
        .collect();
    db.save_seo_settings(&values).await.unwrap();
}

async fn patch(c: &Client, group: &str, payload: Value, status: S) -> Value {
    let path = format!("/api/settings/{group}");
    let reply = c
        .request(Method::PATCH, &path, Some(ORIGIN), Some(&payload), status)
        .await;
    serde_json::from_str(&reply.body).unwrap()
}

#[tokio::test]
async fn public_config_uses_installed_name_and_only_public_defaults() {
    let c = Client::installed_owner().await;
    let public = read(&c.visitor(), CONFIG).await;
    assert_eq!(
        public,
        json!({
            "site_name":"Field notes","site_description":"Rosetta开源博客系统",
            "site_keywords":"Rosetta, Rust, Blog","site_author":"Rosetta Team",
            "site_logo":null,"site_favicon":null,"site_icon":null,"site_subtitle":"","site_url":"",
            "footer_text":"Powered by Rosetta","footer_slogan":"Share knowledge, inspire creativity",
            "copyright_text":null,"icp_number":null,"police_icp_number":null,
            "github_url":null,"x_url":null,"bilibili_url":null,"weibo_url":null,"zhihu_url":null,
            "youtube_url":null,"linkedin_url":null,"telegram_url":null,
            "theme_primary":"#0073A8","theme_accent":"#00AEFF","default_og_image":null,
            "enable_comments":true, "enable_registration":true, "enable_rss_feed":true,
            "enable_search":true, "enable_sitemap":true, "enable_guestbook":true,
            "enable_dark_mode":true, "enable_like_button":true, "enable_share_buttons":true,
            "enable_bing_wallpaper":true, "enable_rss":true, "maintenance_mode":false
        })
    );
    assert_eq!(read(&c, CONFIG).await, public);
}

#[tokio::test]
async fn only_typed_group_flags_override_flat_defaults_and_comments_have_one_owner() {
    let db = Database::connect("sqlite::memory:").await.unwrap();
    let c = Client::install_on(db.clone()).await;
    seed(
        &db,
        &[
            ("ENABLE_RSS_FEED", "FALSE"),
            ("ENABLE_COMMENTS", "true"),
            ("ENABLE_BING_WALLPAPER", "false"),
            ("ENABLE_SEARCH", "true"),
            ("ENABLE_SITEMAP", "bad"),
            ("MAINTENANCE_MODE", "true"),
            ("comments", r#"{"enable":false}"#),
            (
                "features",
                r#"{"enable_comments":true,"enable_rss":true,"enable_search":"false",
            "enable_bing_wallpaper":true,"enable_like_button":false,"enable_sitemap":0,
            "maintenance_mode":false,"site_name":false,"other":true}"#,
            ),
        ],
    )
    .await;
    let data = read(&c.visitor(), CONFIG).await;
    for key in ["enable_comments", "enable_rss_feed", "enable_like_button"] {
        assert_eq!(data[key], false, "{key}");
    }
    for key in [
        "enable_rss",
        "enable_search",
        "enable_sitemap",
        "enable_bing_wallpaper",
        "maintenance_mode",
    ] {
        assert_eq!(data[key], true, "{key}");
    }
    assert!(data.get("other").is_none());
    assert!(data["site_name"].is_string());
    assert_eq!(read(&c, CONFIG).await, data);
}

#[tokio::test]
async fn clearing_legacy_seo_directly_restores_basic_without_using_the_article_image() {
    let db = Database::connect("sqlite::memory:").await.unwrap();
    let c = Client::install_on(db.clone()).await;
    seed(
        &db,
        &[
            ("basic", r#"{"description":"Basic"}"#),
            (
                "seo",
                r#"{"default_description":"Legacy","og_image":"/legacy.png"}"#,
            ),
            ("default_og_image", "/article.png"),
        ],
    )
    .await;
    let guest = c.visitor();
    assert_eq!(read(&guest, CONFIG).await["site_description"], "Legacy");
    let result = patch(
        &c,
        "seo",
        json!({"default_description":"","og_image":""}),
        S::OK,
    )
    .await;
    assert_eq!(
        result["changed"],
        json!(["default_description", "og_image"])
    );
    let data = read(&guest, CONFIG).await;
    assert_eq!(data["site_description"], "Basic");
    assert!(data["default_og_image"].is_null());
    assert_eq!(result["data"]["default_og_image"], "/article.png");
}

#[tokio::test]
async fn basic_overrides_flat_before_seo_and_ignored_keys_never_cross_the_boundary() {
    let db = Database::connect("sqlite::memory:").await.unwrap();
    let c = Client::install_on(db.clone()).await;
    seed(&db, &[
        ("site_name", "Old seed"), ("SITE_DESCRIPTION", "Flat"), ("SITE_KEYWORDS", "Old"),
        ("SITE_SUBTITLE", "Old"), ("DEFAULT_OG_IMAGE", "/flat.png"), ("ICP_NUMBER","flat"),
        ("BASIC",r#"{"site_name":"Basic","subtitle":"","description":"Basic description","keywords":"","site_url":"https://public.example","logo":"/logo.svg","icp_number":"","about_page_html":"hidden","email":"hidden"}"#),
        ("seo",r#"{"default_description":"Older SEO","default_keywords":"Legacy keys","og_image":"/legacy.png","indexnow_key":"hidden"}"#),
        ("footer",r#"{"text":"","icp_number":"fallback","police_icp_number":"","slogan":"hello"}"#),
        ("appearance",r##"{"primary_color":"#ABCDEF","accent_color":"hidden"}"##),
        ("SEO_DESCRIPTION","hidden"), ("SITE_EMAIL","hidden"), ("CONTACT_QQ","hidden"),
        ("smtp_password","hidden"), ("FOOTER_CUSTOM_HTML","hidden"), ("security","hidden")
    ]).await;
    let guest = c.visitor();
    let data = read(&guest, CONFIG).await;
    assert_eq!(data["site_name"], "Basic");
    assert_eq!(data["site_description"], "Older SEO");
    assert_eq!(data["site_keywords"], "Legacy keys");
    assert_eq!(data["site_subtitle"], "");
    assert_eq!(data["site_logo"], "/logo.svg");
    assert_eq!(data["site_url"], "https://public.example");
    assert_eq!(data["icp_number"], "fallback");
    assert!(data["police_icp_number"].is_null());
    assert_eq!(data["footer_text"], "");
    assert_eq!(data["theme_primary"], "#ABCDEF");
    assert_eq!(data["default_og_image"], "/legacy.png");
    assert!(!data.to_string().contains("hidden"));
    assert_eq!(read(&c, CONFIG).await, data);

    patch(
        &c,
        "seo",
        json!({"default_description":"New SEO","default_keywords":"New",
        "og_image":"/share.png","default_og_image":"/article.png","default_title":"Different"}),
        S::OK,
    )
    .await;
    let data = read(&guest, CONFIG).await;
    assert_eq!(data["site_name"], "Basic");
    assert_eq!(data["site_description"], "New SEO");
    assert_eq!(data["site_keywords"], "New");
    assert_eq!(data["default_og_image"], "/share.png");
    patch(
        &c,
        "seo",
        json!({"default_description":"","default_keywords":"","og_image":""}),
        S::OK,
    )
    .await;
    let data = read(&guest, CONFIG).await;
    assert_eq!(data["site_description"], "Basic description");
    assert_eq!(data["site_keywords"], "");
    assert_eq!(data["default_og_image"], "/flat.png");
}

#[tokio::test]
async fn corrupt_groups_and_private_values_do_not_hide_unrelated_public_fields() {
    let db = Database::connect("sqlite::memory:").await.unwrap();
    let c = Client::install_on(db.clone()).await;
    seed(
        &db,
        &[
            ("site_name", "old"),
            ("SITE_NAME", "Current"),
            ("basic", "{"),
            ("seo", "[]"),
            ("SITE_DESCRIPTION", "Visible"),
            ("default_description", "private http://10.1.2.3/"),
            ("SITE_KEYWORDS", "private@example.test"),
            ("SITE_AUTHOR", "Bearer private"),
            ("site_url", "http://host.internal"),
            ("SITE_ICON", "http://[::1]/private"),
            ("SITE_FAVICON", "//private.example"),
            ("og_image", "http://127.1/private"),
            ("SITE_LOGO", "https://assets.example/x?token=private"),
            ("FOOTER_TEXT", "<script>private</script>"),
            ("GITHUB_URL", "https://private@host.example"),
            ("X_URL", "https://localhost./private"),
            ("TELEGRAM_URL", "https://intranet/private"),
            ("default_keywords", "Public keys"),
            ("footer", r#"{"slogan":1,"copyright":"Public"}"#),
        ],
    )
    .await;
    let data = read(&c.visitor(), CONFIG).await;
    assert_eq!(data["site_name"], "Current");
    assert_eq!(data["site_description"], "Visible");
    assert_eq!(data["site_keywords"], "Public keys");
    assert_eq!(data["site_url"], "");
    assert_eq!(data["copyright_text"], "Public");
    assert!(data["default_og_image"].is_null());
    assert!(!data.to_string().contains("private"));
    assert_eq!(read(&c, CONFIG).await, data);
}

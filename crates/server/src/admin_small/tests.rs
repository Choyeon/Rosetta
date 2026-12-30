//! Exercise the complete router, including origin, session, and setup guards.
use super::*;
use axum::body::{Body, to_bytes};
use axum::http::Request;
use rosetta_database::Role;
use tower::ServiceExt;

const ORIGIN: &str = "http://127.0.0.1:18568";
const SAMPLE: &str = "Synthetic-Only-68!";
struct Site {
    router: Router,
    pool: sqlx::SqlitePool,
    db: Database,
    _dir: tempfile::TempDir,
}
impl Site {
    async fn new() -> Self {
        let dir = tempfile::tempdir().unwrap();
        let url = format!("sqlite:{}", dir.path().join("sample.db").display());
        let db = Database::connect(&url).await.unwrap();
        let pool = sqlx::SqlitePool::connect(&url).await.unwrap();
        let hash = rosetta_auth::hash_password(SAMPLE.to_owned())
            .await
            .unwrap();
        db.install("Sample", "owner", &hash).await.unwrap();
        db.create_user("manager", &hash, Role::Admin, true)
            .await
            .unwrap();
        db.create_user("reader", &hash, Role::Subscriber, true)
            .await
            .unwrap();
        let router = app(db.clone(), ORIGIN).await.unwrap();
        Self {
            router,
            pool,
            db,
            _dir: dir,
        }
    }
    async fn raw(&self, method: &str, url: &str, cookie: &str, input: Value) -> Response {
        self.router
            .clone()
            .oneshot(
                Request::builder()
                    .method(method)
                    .uri(url)
                    .header(header::ORIGIN, ORIGIN)
                    .header(header::COOKIE, cookie)
                    .header(header::CONTENT_TYPE, "application/json")
                    .body(Body::from(input.to_string()))
                    .unwrap(),
            )
            .await
            .unwrap()
    }
    async fn login(&self, name: &str) -> String {
        let r = self
            .raw(
                "POST",
                "/api/v1/auth/login",
                "",
                json!({"username":name,"password":SAMPLE}),
            )
            .await;
        assert_eq!(r.status(), 200);
        r.headers()[header::SET_COOKIE]
            .to_str()
            .unwrap()
            .split(';')
            .next()
            .unwrap()
            .to_owned()
    }
    async fn call(
        &self,
        method: &str,
        url: &str,
        cookie: &str,
        input: Value,
        status: u16,
    ) -> Value {
        let r = self.raw(method, url, cookie, input).await;
        let actual = r.status();
        let bytes = to_bytes(r.into_body(), 1024 * 1024).await.unwrap();
        assert_eq!(actual, status, "{url}: {}", String::from_utf8_lossy(&bytes));
        serde_json::from_slice(&bytes).unwrap()
    }
    async fn get(&self, url: &str, cookie: &str) -> Value {
        self.call("GET", url, cookie, Value::Null, 200).await
    }
    async fn seed(&self) {
        assert!(
            self.db
                .publish_as(3, "first", "Testing", "## 中文 **sample**", None, None)
                .await
                .unwrap()
        );
        sqlx::query(
            "INSERT INTO comments (user_id,post_id,author_name,content,status,created_at)
            SELECT 3,id,'reader','Sample','pending',CURRENT_TIMESTAMP FROM posts",
        )
        .execute(&self.pool)
        .await
        .unwrap();
        sqlx::query("INSERT INTO guestbook_entries(user_id,author_name,avatar_source,network,content,status,created_at)
            VALUES(3,'reader','local','sample','Sample','approved',CURRENT_TIMESTAMP)").execute(&self.pool).await.unwrap();
    }
}

#[tokio::test]
async fn delete_requires_owner_rolls_back_and_preserves_authorship() {
    let site = Site::new().await;
    site.seed().await;
    let owner = site.login("owner").await;
    let reader = site.login("reader").await;
    let manager = site.login("manager").await;
    let path = "/api/admin/users/3";
    for (url, user, status) in [
        (path, "", 401),
        (path, manager.as_str(), 403),
        ("/api/admin/users/1", &owner, 400),
        ("/api/admin/users/90", &owner, 404),
    ] {
        site.call("DELETE", url, user, Value::Null, status).await;
    }
    sqlx::query("CREATE TRIGGER hold BEFORE UPDATE ON guestbook_entries BEGIN SELECT RAISE(ABORT,'fixture'); END").execute(&site.pool).await.unwrap();
    site.call("DELETE", path, &owner, Value::Null, 500).await;
    assert!(site.db.user(3).await.unwrap().unwrap().enabled());
    assert_eq!(
        sqlx::query_scalar::<_, i64>("SELECT user_id FROM comments")
            .fetch_one(&site.pool)
            .await
            .unwrap(),
        3
    );
    sqlx::query("DROP TRIGGER hold")
        .execute(&site.pool)
        .await
        .unwrap();
    assert_eq!(
        site.call("DELETE", path, &owner, Value::Null, 200).await["success"],
        true
    );
    let u = site.db.user(3).await.unwrap().unwrap();
    assert!(!u.is_active && u.is_banned && u.session_version > 1);
    site.call("GET", "/api/users/me", &reader, Value::Null, 401)
        .await;
    assert_eq!(site.db.article_author("first").await.unwrap(), Some(3));
    for table in ["comments", "guestbook_entries"] {
        assert_eq!(
            sqlx::query_scalar::<_, i64>(&format!(
                "SELECT count(*) FROM {table} WHERE user_id IS NULL"
            ))
            .fetch_one(&site.pool)
            .await
            .unwrap(),
            1
        );
    }
}

#[tokio::test]
async fn search_only_fills_missing_excerpts_in_opted_in_app() {
    let mut site = Site::new().await;
    let manager = site.login("manager").await;
    let stats = "/api/admin/tools/search-stats";
    let fill = "/api/admin/tools/optimize-search";
    assert_eq!(
        site.get(stats, &manager).await["recommendations"],
        json!([])
    );
    site.seed().await;
    sqlx::query("UPDATE posts SET excerpt=''")
        .execute(&site.pool)
        .await
        .unwrap();
    site.db
        .publish("second", "Existing", "Do not replace")
        .await
        .unwrap();
    let result = site.get(stats, &manager).await;
    assert_eq!(result["posts_without_excerpt"], 1);
    assert_eq!(result["posts_without_slug"], 0);
    assert_eq!(result["recommendations"][1]["type"], "tags");
    site.call("POST", fill, &manager, Value::Null, 503).await;
    site.router = site.router.layer(Extension(IsolatedSearch));
    let reader = site.login("reader").await;
    site.call("POST", fill, &reader, Value::Null, 403).await;
    site.call("GET", stats, &reader, Value::Null, 403).await;
    for count in [1, 0] {
        let v = site.call("POST", fill, &manager, Value::Null, 200).await;
        assert_eq!(v["scanned_count"], count);
        assert_eq!(v["excerpt_filled_count"], count);
        assert_eq!(v["slug_filled_count"], 0);
    }
    let excerpts: Vec<String> = sqlx::query_scalar("SELECT excerpt FROM posts ORDER BY slug")
        .fetch_all(&site.pool)
        .await
        .unwrap();
    assert_eq!(excerpts, ["中文 sample", "Do not replace"]);
    assert_eq!(site.get(stats, &manager).await["posts_without_excerpt"], 0);
}

#[tokio::test]
async fn dashboard_ranges_totals_rankings_and_unknown_metrics() {
    let site = Site::new().await;
    site.seed().await;
    let manager = site.login("manager").await;
    site.call("GET", "/api/admin/stats", "", Value::Null, 401)
        .await;
    site.call(
        "GET",
        "/api/admin/stats",
        &site.login("reader").await,
        Value::Null,
        403,
    )
    .await;
    for (range, days) in [("30d", 30), ("other", 7)] {
        let response = site
            .get(&format!("/api/admin/stats?range={range}"), &manager)
            .await;
        let v = &response["data"];
        assert_eq!(v["summary"]["total_users"], 3);
        assert_eq!(v["summary"]["total_published"], 1);
        assert_eq!(v["summary"]["total_pending_comments"], 1);
        assert_eq!(v["top_articles"][0]["comments_count"], 1);
        assert_eq!(v["active_commenters"][0]["name"], "reader");
        assert_eq!(v["timeseries"]["labels"].as_array().unwrap().len(), days);
        assert_eq!(v["timeseries"]["datasets"][1]["available"], false);
        for i in 0..5 {
            assert_eq!(
                v["timeseries"]["datasets"][i]["values"]
                    .as_array()
                    .unwrap()
                    .len(),
                days
            );
        }
        assert_eq!(v["timeseries"]["datasets"][2]["values"][days - 1], 1);
        assert!(v["system_health"]["db_rtt_ms"].is_number());
        assert!(v["system_health"]["cpu_percent"].is_null());
        assert!(!v.to_string().contains("password"));
    }
}

#[tokio::test]
async fn translation_signed_in_only_reuses_terms_and_canned_responses() {
    let mut site = Site::new().await;
    let reader = site.login("reader").await;
    let path = "/api/translate";
    site.call("POST", path, "", json!({"text":"用户"}), 401)
        .await;
    site.call("POST", path, &reader, json!({"text":"  "}), 400)
        .await;
    site.call(
        "POST",
        path,
        &reader,
        json!({"text":"文".repeat(10001)}),
        422,
    )
    .await;
    let initial = site
        .call("POST", path, &reader, json!({"text":"用户"}), 200)
        .await;
    assert_eq!(initial["translations"]["en"], "User");
    assert_eq!(initial["translations"]["zh_Hant"], "使用者");
    let mut dict = translate::Translations::default();
    dict.insert(
        "zh",
        "en",
        "文章",
        json!({"responseStatus":200,"responseData":{"translatedText":"Sample"}}),
    );
    dict.insert("zh", "ja", "文章", json!({"responseStatus":500}));
    site.router = site.router.layer(Extension(Arc::new(dict)));
    let v = site
        .call(
            "POST",
            path,
            &reader,
            json!({"text":"文章","target_langs":["en","en","ja","zh","xx"]}),
            200,
        )
        .await;
    assert_eq!(
        v["translations"],
        json!({"en":"Sample","zh":"文章","ja":"記事"})
    );
}

#[tokio::test]
async fn wallpaper_market_dates_limits_archive_and_fallback() {
    let mut site = Site::new().await;
    let single = "/api/bing/wallpaper";
    let today = "/api/bing/image/today";
    assert_eq!(site.get(today, "").await["fallback"], true);
    assert_eq!(site.get(single, "").await["full_url"], "");
    let mut f = bing::Fixtures::default();
    let mut images = vec![
        json!({"urlbase":"/img?id=first","url":"/first.jpg","startdate":"20240229","enddate":"20240301","title":"First","desc":"Example"}),
    ];
    images.push(images[0].clone());
    images.push(json!({"urlbase":"/bad","url":"/bad.jpg","startdate":"20230229"}));
    for i in 3..12 {
        images.push(json!({"urlbase":format!("/item{i}"),"url":"/x.jpg","startdate":"20240228"}));
    }
    f.insert_market("zh-CN", json!({"images":images}));
    f.insert_market(
        "en-US",
        json!({"images":[{"url":"/other.jpg","title":"Other"}]}),
    );
    site.router = site.router.layer(Extension(Arc::new(f)));
    assert_eq!(site.get(single, "").await["date"], "2024-03-01");
    assert_eq!(
        site.get("/api/bing/wallpaper?market=en-US", "").await["title"],
        "Other"
    );
    assert_eq!(site.get(today, "").await["data"]["date"], "2024-02-29");
    let archive = site.get("/api/bing/image/archive?days=14", "").await;
    assert_eq!(archive["count"], 6);
    assert_eq!(
        archive["data"][0]["url"],
        "https://cn.bing.com/img?id=first_1920x1080.jpg"
    );
    assert_eq!(
        site.get("/api/bing/image/archive?days=14", "").await,
        archive
    );
    assert_eq!(
        site.get("/api/bing/wallpapers?n=1", "").await["images"]
            .as_array()
            .unwrap()
            .len(),
        1
    );
    assert_eq!(
        site.get("/api/bing/wallpapers", "").await["images"]
            .as_array()
            .unwrap()
            .len(),
        8
    );
    for path in [
        "/api/bing/image/archive?days=0",
        "/api/bing/image/archive?days=15",
        "/api/bing/wallpapers?n=9",
    ] {
        site.call("GET", path, "", Value::Null, 422).await;
    }
}

#[tokio::test]
async fn images_are_offline_validated_and_local_on_failure() {
    use base64::{
        Engine,
        engine::general_purpose::{STANDARD, URL_SAFE_NO_PAD},
    };
    let mut site = Site::new().await;
    let mut f = bing::Fixtures::default();
    let mut buf = std::io::Cursor::new(Vec::new());
    image::DynamicImage::new_rgb8(2, 2)
        .write_to(&mut buf, image::ImageFormat::Png)
        .unwrap();
    let bytes = Bytes::from(buf.into_inner());
    let portrait = "https://img.cravatar.cn/sample.png";
    let photo = "https://cn.bing.com/cover.png";
    for raw in [
        "https://example.org/x",
        "http://127.0.0.1/x",
        "https://user@bing.com/x",
        "https://notbing.com/x",
        "https://bing.com.fake.test/x",
    ] {
        assert!(!f.insert_image(raw, "image/png", bytes.clone()));
    }
    assert!(!f.insert_image(photo, "image/png", Bytes::from_static(b"<html>")));
    assert!(!f.insert_image(photo, "image/jpeg", bytes.clone()));
    assert!(f.insert_image(photo, "image/png", bytes.clone()));
    assert!(f.insert_image(portrait, "image/png; charset=utf-8", bytes.clone()));
    site.router = site.router.layer(Extension(Arc::new(f)));
    for (path, age) in [
        (
            format!(
                "/api/media/avatar?fallback=1&src={}",
                URL_SAFE_NO_PAD.encode(portrait)
            ),
            "604800",
        ),
        (
            format!("/api/bing/image?src={}", STANDARD.encode(photo)),
            "2592000",
        ),
    ] {
        for _ in 0..2 {
            let r = site.raw("GET", &path, "", Value::Null).await;
            assert_eq!(r.status(), 200);
            assert_eq!(r.headers()[header::CONTENT_TYPE], "image/png");
            assert_eq!(r.headers()[header::X_CONTENT_TYPE_OPTIONS], "nosniff");
            assert!(
                r.headers()[header::CACHE_CONTROL]
                    .to_str()
                    .unwrap()
                    .contains(age)
            );
            assert_eq!(to_bytes(r.into_body(), 10000).await.unwrap(), bytes);
        }
    }
    for path in [
        "/api/bing/image?src=???".to_owned(),
        format!("/api/media/avatar?src={}", URL_SAFE_NO_PAD.encode(photo)),
        format!("/api/bing/image?src={}", STANDARD.encode(portrait)),
    ] {
        let r = site.raw("GET", &path, "", Value::Null).await;
        assert_eq!(r.status(), 307);
        assert_eq!(r.headers()[header::LOCATION], "/og-default.png");
    }
    site.call(
        "GET",
        "/api/media/avatar?fallback=2&src=x",
        "",
        Value::Null,
        422,
    )
    .await;
}

const PRESETS: &str = "/api/admin/migration/presets";
const START: &str = "/api/admin/migration/start";
const STATUS: &str = "/api/admin/migration/status";
const CANCEL: &str = "/api/admin/migration/cancel";

#[tokio::test]
async fn migration_presets_staff_only_and_isolated_job_cancellation() {
    let site = Site::new().await;
    let manager = site.login("manager").await;
    let reader = site.login("reader").await;
    let presets = site.get(PRESETS, &manager).await;
    assert_eq!(presets["synthetic"], true);
    assert_eq!(
        presets["presets"]["sqlite_default"],
        "sample://sqlite/source"
    );
    assert_eq!(
        presets["presets"]["current_database"],
        "sample://sqlite/target"
    );
    let input = json!({"source":presets["presets"]["sqlite_default"],"target":presets["presets"]["current_database"]});
    for (method, path) in [
        ("GET", PRESETS),
        ("GET", STATUS),
        ("POST", START),
        ("POST", CANCEL),
    ] {
        site.call(method, path, "", input.clone(), 401).await;
        site.call(method, path, &reader, input.clone(), 403).await;
    }
    assert!(site.get(STATUS, &manager).await["job"].is_null());
    site.call("POST", CANCEL, &manager, Value::Null, 404).await;
    let rejected = site
        .call(
            "POST",
            START,
            &manager,
            json!({"source":"not-a-sample","target":"sample://sqlite/target"}),
            422,
        )
        .await;
    assert!(!rejected.to_string().contains("not-a-sample"));
    let run = site.call("POST", START, &manager, input.clone(), 200).await;
    assert_eq!(run["job"]["status"], "running");
    site.call("POST", START, &manager, input, 409).await;
    let cancelled = site.call("POST", CANCEL, &manager, Value::Null, 200).await;
    assert_eq!(cancelled["job"]["status"], "cancelled");
    assert_eq!(cancelled["job"]["job_id"], run["job"]["job_id"]);
    site.call("POST", CANCEL, &manager, Value::Null, 400).await;
    tokio::time::sleep(Duration::from_millis(350)).await;
    assert_eq!(site.get(STATUS, &manager).await, cancelled);
}

#[tokio::test]
async fn migration_sample_verifies_dry_run_copy_and_missing_schema() {
    let site = Site::new().await;
    let manager = site.login("manager").await;
    for (dry, skip, expected) in [
        (true, true, "done"),
        (false, false, "done"),
        (false, true, "error"),
    ] {
        let input = json!({"source":"sample://sqlite/source","target":"sample://sqlite/target","dry_run":dry,"skip_schema":skip});
        let start = site.call("POST", START, &manager, input, 200).await;
        let snapshot = tokio::time::timeout(Duration::from_secs(5), async {
            loop {
                let v = site.get(STATUS, &manager).await;
                if v["job"]["status"] != "running" {
                    break v;
                }
                tokio::time::sleep(Duration::from_millis(20)).await;
            }
        })
        .await
        .unwrap();
        let job = &snapshot["job"];
        assert_eq!(job["job_id"], start["job"]["job_id"]);
        assert_eq!(job["status"], expected);
        assert_eq!(job["latest_progress"]["stage"], expected);
        assert_eq!(job["created_by"], "manager");
        assert!(job["finished_at"].is_number());
        if expected == "done" {
            assert_eq!(job["latest_progress"]["rows_total"], 64);
            assert_eq!(
                job["events_tail"]
                    .as_array()
                    .unwrap()
                    .iter()
                    .any(|e| e["stage"] == "copy"),
                !dry
            );
        } else {
            assert_eq!(job["errors"].as_array().unwrap().len(), 1);
            assert!(!job.to_string().contains("sqlx"));
        }
    }
}

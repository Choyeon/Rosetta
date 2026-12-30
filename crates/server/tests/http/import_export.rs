use super::*;
use StatusCode as S;
use base64::{Engine, engine::general_purpose::STANDARD};

const INFO: &str = "/api/admin/backup/info";
const BACKUP: &str = "/api/admin/backup/full";
const RESTORE: &str = "/api/admin/backup/restore";
const MD: &str = "/api/admin/export/markdown";
const EXPORT: &str = "/api/admin/export/posts";
const IMPORT: &str = "/api/admin/import/posts";
const DRAFT: &str = "/api/admin/import/markdown";
const PAGE: &str = "/admin/tools/import-export";
// Synthetic zipfile.ZIP_DEFLATED fixture with an article, category and tag.
// Includes dummy unknown fields to check that they are never re-exported.
fn legacy() -> Vec<u8> {
    STANDARD.decode("UEsDBBQAAAAIAAAAIQA6lSRk9wAAAAMCAAAKAAAAcG9zdHMuanNvbrVRy2rDMBC85yuEzjW47gPq78gpIQTF3joCRRLaVV7F5/5Cj6UfV+hfdOVIkNBzwcLS7OzMaLWcCfHGSwiJJg6yFfJVB6TKOyR5d6mQJgNcuhAZOG8T8fvz/efrI5MYBZvQ+USesDH3d84SWPqrgGrnDYiN60/iP/a3MZAURUy+Pm6Mxi305YadIhhcOF1HLPOwcMBbIVJDkllmZum46gmRp5fhcfqvilMA9urXKo1DNnXzXNWPVX0/bx7apxf+FiXTXifjVjT5rHHttbUcuhUUImTYK8SDCwmVcOxM7Fl9r0yEIgQ7pU0q68G6wNX0HqqbAo6z1S9QSwMEFAAAAAgAAAAhALo/fkpHAAAAaQAAAA8AAABjYXRlZ29yaWVzLmpzb26L5lJQqAZiBQWlzBQlKwUjHQinOKc0HchVykstL1aCiuUl5qYCxSDKgfyqDJCKZ9M2vJy+G6oGKJqaBxL1A+kDC9VygXAsAFBLAwQUAAAACAAAACEAp5e1DzMAAABFAAAACQAAAHRhZ3MuanNvbovmUlCoBmIFBaXinNJ0JSsFpaLS4hIlHYhYXmJuKlAMogLIr8oAqXg5pUMJLFLLBcKxAFBLAQIUABQAAAAIAAAAIQA6lSRk9wAAAAMCAAAKAAAAAAAAAAAAAACAAQAAAABwb3N0cy5qc29uUEsBAhQAFAAAAAgAAAAhALo/fkpHAAAAaQAAAA8AAAAAAAAAAAAAAIABHwEAAGNhdGVnb3JpZXMuanNvblBLAQIUABQAAAAIAAAAIQCnl7UPMwAAAEUAAAAJAAAAAAAAAAAAAACAAZMBAAB0YWdzLmpzb25QSwUGAAAAAAMAAwCsAAAA7QEAAAAA").unwrap()
}
fn as_json(bytes: &[u8]) -> Value {
    serde_json::from_slice(bytes).unwrap()
}
async fn send(
    c: &Client,
    path: &str,
    name: &str,
    data: &[u8],
    confirm: bool,
    status: S,
) -> Vec<u8> {
    let mut payload = Vec::new();
    if confirm {
        payload
            .extend(b"--bound\r\nContent-Disposition: form-data; name=\"confirm\"\r\n\r\nyes\r\n");
    }
    payload.extend(format!("--bound\r\nContent-Disposition: form-data; name=\"file\"; filename=\"{name}\"\r\nContent-Type: application/octet-stream\r\n\r\n").as_bytes());
    payload.extend(data);
    payload.extend(b"\r\n--bound--\r\n");
    let mut req = Request::post(path)
        .header(header::ORIGIN, ORIGIN)
        .header(header::CONTENT_TYPE, "multipart/form-data; boundary=bound");
    if let Some(cookie) = &c.cookie {
        req = req.header(header::COOKIE, cookie);
    }
    let res = c
        .app
        .clone()
        .oneshot(req.body(Body::from(payload)).unwrap())
        .await
        .unwrap();
    let actual = res.status();
    let bytes = to_bytes(res.into_body(), 2_000_000).await.unwrap();
    assert_eq!(
        actual,
        status,
        "{} {:?}",
        path,
        String::from_utf8_lossy(&bytes[..bytes.len().min(300)])
    );
    bytes.to_vec()
}
async fn zip(c: &Client, path: &str) -> Vec<u8> {
    let req = Request::get(path)
        .header(header::COOKIE, c.cookie.as_ref().unwrap())
        .body(Body::empty())
        .unwrap();
    let res = c.app.clone().oneshot(req).await.unwrap();
    assert_eq!(res.status(), S::OK, "{path}");
    assert_eq!(res.headers()[header::CONTENT_TYPE], "application/zip");
    assert_eq!(res.headers()[header::CACHE_CONTROL], "no-store, private");
    assert!(
        res.headers()[header::CONTENT_DISPOSITION]
            .to_str()
            .unwrap()
            .starts_with("attachment; filename=rosetta_")
    );
    to_bytes(res.into_body(), 22_000_000)
        .await
        .unwrap()
        .to_vec()
}
// Independent reader for our uncompressed downloads.
fn entry<'a>(mut bytes: &'a [u8], key: &str) -> Option<&'a [u8]> {
    while bytes.starts_with(b"PK\x03\x04") {
        assert_eq!(&bytes[8..10], &[0, 0]);
        let n = u16::from_le_bytes(bytes[26..28].try_into().unwrap()) as usize;
        let len = u32::from_le_bytes(bytes[18..22].try_into().unwrap()) as usize;
        if &bytes[30..30 + n] == key.as_bytes() {
            return Some(&bytes[30 + n..30 + n + len]);
        }
        bytes = &bytes[30 + n + len..];
    }
    None
}
async fn seed(c: &Client) {
    let r = as_json(&send(c, IMPORT, "posts.zip", &legacy(), false, S::OK).await);
    assert_eq!(r["created_count"], 1);
    assert_eq!(r["errors"], json!([]));
    let md = b"---\r\ntitle: New draft\r\n---\r\n\r\nPrivate test";
    let reply = as_json(&send(c, DRAFT, "post.md", md, false, S::OK).await);
    assert_eq!(reply["created_count"], 1);
    assert_eq!(
        as_json(&send(c, DRAFT, "post.md", md, false, S::OK).await)["success"],
        false
    );
}
#[tokio::test]
async fn export_scope_dates_taxonomy_and_redaction() {
    let c = Client::installed_owner().await;
    seed(&c).await;
    let bytes = zip(&c, EXPORT).await;
    let rows = as_json(entry(&bytes, "posts.json").unwrap());
    assert_eq!(rows.as_array().unwrap().len(), 1);
    assert_eq!(rows[0]["title"]["zh"], "标题");
    assert_eq!(rows[0]["has_password"], false);
    assert_eq!(rows[0]["tags"][0]["slug"], "rust");
    assert_eq!(rows[0]["category"]["slug"], "news");
    assert_eq!(rows[0]["views"], 2);
    assert!(rows[0]["content"]["zh"].is_string());
    let md = zip(&c, &format!("{MD}?lang=en&include_drafts=true")).await;
    let text = std::str::from_utf8(entry(&md, "first-post.md").unwrap()).unwrap();
    for part in [
        "---\ntitle: 标题",
        "category: News",
        "tags: [锈]",
        "sample body",
    ] {
        assert!(text.contains(part), "{text}");
    }
    assert!(entry(&md, "new-draft.md").is_none());
    assert!(entry(&md, "README.md").is_some());
    for (q, n) in [
        ("include_drafts=true", 2),
        ("include_drafts=true&scope=published", 1),
        ("from=2026-04-01&to=2026-04-01", 1),
        ("from=2026-04-02", 0),
    ] {
        let b = zip(&c, &format!("{EXPORT}?{q}&include_content=false")).await;
        let records = as_json(entry(&b, "posts.json").unwrap());
        assert_eq!(records.as_array().unwrap().len(), n);
        assert!(
            records
                .as_array()
                .unwrap()
                .iter()
                .all(|p| p.get("content").is_none())
        );
        assert_eq!(
            as_json(entry(&b, "export_info.json").unwrap())["posts_count"],
            n
        );
    }
    for path in [
        format!("{EXPORT}?format=wordpress"),
        format!("{MD}?from=bad"),
    ] {
        let r = c.get(&path, S::BAD_REQUEST).await;
        assert_eq!(as_json(r.as_bytes())["success"], false);
    }
    for file in [bytes, zip(&c, BACKUP).await] {
        let raw = String::from_utf8_lossy(&file);
        for secret in [
            "password_hash",
            "excluded_value",
            "ignored_contact",
            "session_version",
            "storage_name",
            "email",
            "\"password\"",
        ] {
            assert!(!raw.contains(secret));
        }
    }
}
#[tokio::test]
async fn restore_round_trip_skips_and_overwrites() {
    let source = Client::installed_owner().await;
    seed(&source).await;
    let info = as_json(source.get(INFO, S::OK).await.as_bytes());
    assert_eq!(info["counts"]["posts"], 2);
    assert_eq!(info["total"], 5);
    assert_eq!(info["queried_by"], "owner");
    let data = zip(&source, BACKUP).await;
    let manifest = as_json(entry(&data, "manifest.json").unwrap());
    assert_eq!(manifest["counts"], info["counts"]);
    assert_eq!(
        as_json(entry(&data, "users.json").unwrap()),
        json!([{"id":1}])
    );
    assert_eq!(
        manifest["restorable"],
        json!(["categories", "tags", "posts"])
    );
    for key in info["counts"].as_object().unwrap().keys() {
        assert!(entry(&data, &format!("{key}.json")).is_some());
    }
    let target = Client::installed_owner().await;
    target.visitor().get("/posts", S::OK).await;
    for (query, written, skipped) in [
        ("", 4, 1),
        ("?strategy=skip_existing", 0, 5),
        ("?strategy=overwrite", 4, 1),
    ] {
        let result = as_json(
            &send(
                &target,
                &format!("{RESTORE}{query}"),
                "site.zip",
                &data,
                false,
                S::OK,
            )
            .await,
        );
        assert_eq!(result["success"], true, "{result}");
        assert_eq!(result["created_count"], written);
        assert_eq!(result["skipped_count"], skipped);
    }
    assert!(
        target
            .visitor()
            .get("/posts", S::OK)
            .await
            .contains("first-post")
    );
    let copy = zip(&target, &format!("{EXPORT}?include_drafts=true")).await;
    assert_eq!(
        as_json(entry(&copy, "posts.json").unwrap())
            .as_array()
            .unwrap()
            .len(),
        2
    );
    assert_eq!(
        as_json(&send(&target, IMPORT, "p.zip", &copy, false, S::OK).await)["skipped_count"],
        2
    );
    assert_eq!(
        as_json(
            &send(
                &target,
                &format!("{IMPORT}?skip_existing=false"),
                "p.zip",
                &copy,
                false,
                S::OK
            )
            .await
        )["created_count"],
        2
    );
    send(&target, RESTORE, "site.zip", &copy, false, S::BAD_REQUEST).await;
}

#[tokio::test]
async fn staff_origin_and_author_controls() {
    let c = Client::installed_owner().await;
    let (editor, _) = users::add(&c, "transfereditor", "editor").await;
    let (admin, _) = users::add(&c, "transferadmin", "admin").await;
    for (method, paths) in [
        (Method::GET, vec![EXPORT, MD, BACKUP, INFO]),
        (Method::POST, vec![IMPORT, DRAFT, RESTORE]),
    ] {
        for path in paths {
            for (client, status) in [(&c.visitor(), S::UNAUTHORIZED), (&editor, S::FORBIDDEN)] {
                let r = client
                    .request(method.clone(), path, Some(ORIGIN), None, status)
                    .await;
                assert_eq!(as_json(r.body.as_bytes())["success"], false);
            }
            if method == Method::POST {
                c.request(method.clone(), path, None, None, S::FORBIDDEN)
                    .await;
            }
        }
    }
    seed(&c).await;
    assert_eq!(
        as_json(admin.get(INFO, S::OK).await.as_bytes())["counts"]["posts"],
        0
    );
    let own = zip(&admin, &format!("{EXPORT}?include_drafts=true")).await;
    assert_eq!(as_json(entry(&own, "posts.json").unwrap()), json!([]));
    send(
        &admin,
        &format!("{IMPORT}?skip_existing=false"),
        "posts.zip",
        &legacy(),
        false,
        S::FORBIDDEN,
    )
    .await;
    send(
        &admin,
        &format!("{RESTORE}?strategy=overwrite"),
        "site.zip",
        &zip(&c, BACKUP).await,
        false,
        S::FORBIDDEN,
    )
    .await;
    assert_eq!(
        as_json(
            &send(
                &admin,
                DRAFT,
                "own.md",
                b"---\ntitle: Own post\n---\ntext",
                false,
                S::OK
            )
            .await
        )["created_count"],
        1
    );
}
#[tokio::test]
async fn localized_forms_require_confirmation_and_report_business_failure() {
    let c = Client::installed_owner().await;
    let (editor, _) = users::add(&c, "forme", "editor").await;
    for (i, (prefix, title, written)) in [
        ("", "导入导出", "已写入"),
        ("/en", "Import and export", "Written"),
        ("/ja", "インポートとエクスポート", "書き込み済み"),
        ("/zh_Hant", "匯入匯出", "已寫入"),
    ]
    .into_iter()
    .enumerate()
    {
        let path = format!("{prefix}{PAGE}");
        editor.get(&path, S::SEE_OTHER).await;
        c.visitor().get(&path, S::SEE_OTHER).await;
        let r = c.request(Method::GET, &path, None, None, S::OK).await;
        assert_eq!(r.headers[header::CACHE_CONTROL], "no-store, private");
        for text in [
            title,
            "noindex, follow",
            EXPORT,
            MD,
            BACKUP,
            "multipart/form-data",
            "skip_existing=false",
            "strategy=overwrite",
            "name=\"confirm\"",
            &format!("{path}?action=restore"),
        ] {
            assert!(r.body.contains(text), "missing {text} on {path}");
        }
        let action = format!("{path}?action=markdown");
        let data = format!("---\ntitle: Form {i}\n---\nBody");
        send(
            &c,
            &action,
            "post.md",
            data.as_bytes(),
            false,
            S::BAD_REQUEST,
        )
        .await;
        let html = send(&c, &action, "post.md", data.as_bytes(), true, S::OK).await;
        assert!(String::from_utf8_lossy(&html).contains(written));
        let err = send(
            &c,
            &action,
            "post.md",
            data.as_bytes(),
            true,
            S::UNPROCESSABLE_ENTITY,
        )
        .await;
        assert!(String::from_utf8_lossy(&err).contains("role=\"alert\""));
    }
    send(
        &c,
        &format!("{PAGE}?action=posts"),
        "posts.zip",
        &legacy(),
        true,
        S::OK,
    )
    .await;
    send(
        &c,
        &format!("{PAGE}?action=restore&strategy=overwrite"),
        "site.zip",
        &zip(&c, BACKUP).await,
        true,
        S::OK,
    )
    .await;
}
#[tokio::test]
async fn upload_format_paths_limits_and_envelopes() {
    let c = Client::installed_owner().await;
    let bad = legacy();
    for (path, name, data) in [
        (IMPORT, "wrong.txt", bad.as_slice()),
        (IMPORT, "../fake.zip", &bad),
        (IMPORT, "a.zip", b"invalid"),
        (DRAFT, "a.md", b"\xff"),
        (DRAFT, "x.txt", b"wrong"),
        (DRAFT, "x.md", b"---\ntitle: text\nslug: ../bad\n---\ntext"),
    ] {
        let error = as_json(&send(&c, path, name, data, false, S::BAD_REQUEST).await);
        assert_eq!(error["success"], false);
        assert!(error["message"].is_string() && error["error_code"].is_string());
    }
    send(
        &c,
        &format!("{IMPORT}?format=halo"),
        "data.zip",
        &bad,
        false,
        S::BAD_REQUEST,
    )
    .await;
    send(
        &c,
        &format!("{RESTORE}?strategy=drop"),
        "data.zip",
        &bad,
        false,
        S::BAD_REQUEST,
    )
    .await;
    let failure = as_json(&send(&c, DRAFT, "test.md", b"no frontmatter", false, S::OK).await);
    assert_eq!(failure["success"], false);
    assert_eq!(failure["error_count"], 1);
    assert_eq!(failure["created_count"], 0);
    // Requests above the global 3 MiB default must reach ZIP validation.
    send(
        &c,
        IMPORT,
        "bad.zip",
        &vec![0; 3 * 1024 * 1024 + 1],
        false,
        S::BAD_REQUEST,
    )
    .await;
    send(
        &c,
        DRAFT,
        "text.md",
        &vec![1; 1024 * 1024 + 1],
        false,
        S::PAYLOAD_TOO_LARGE,
    )
    .await;
    send(
        &c,
        IMPORT,
        "large.zip",
        &vec![0; 20 * 1024 * 1024 + 1],
        false,
        S::PAYLOAD_TOO_LARGE,
    )
    .await;
    assert_eq!(
        as_json(c.get(INFO, S::OK).await.as_bytes())["counts"]["posts"],
        0
    );
}

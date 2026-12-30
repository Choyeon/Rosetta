//! Closed catalog. Only an exact, manifest-only fixture can cross the upload boundary.
use super::*;
use axum::extract::{FromRequest, Multipart};
use base64::{Engine, engine::general_purpose::STANDARD};
use sha2::{Digest, Sha256};

pub(super) const URL: &str = "https://market.invalid/offline-demo.zip";
pub(super) const ZIP: &str = "UEsDBBQAAAAAAAAAIQCJ88vJQwEAAEMBAAAgAAAAb2ZmbGluZS1kZW1vL3Jvc2V0dGEtcGx1Z2luLmpzb257InNsdWciOiJvZmZsaW5lLWRlbW8iLCJuYW1lIjoiT2ZmbGluZSBEZW1vIiwiZGVzY3JpcHRpb24iOiJTeW50aGV0aWMgbWFuaWZlc3QiLCJ2ZXJzaW9uIjoiMS4wLjAiLCJzZXR0aW5nc19zY2hlbWEiOnsicHJvcGVydGllcyI6eyJsYWJlbCI6eyJ0eXBlIjoic3RyaW5nIiwiZGVmYXVsdCI6IkhlbGxvIn0sImNvbG9yIjp7InR5cGUiOiJzdHJpbmcifX19LCJhZG1pbl9tZW51Ijp7InBhdGgiOiIvYWRtaW4vcGx1Z2lucy9vZmZsaW5lLWRlbW8vc2V0dGluZ3MiLCJsYWJlbCI6Ik9mZmxpbmUgRGVtbyIsImljb24iOiJtYXRlcmlhbC1zeW1ib2xzOmV4dGVuc2lvbiJ9fVBLAQIUABQAAAAAAAAAIQCJ88vJQwEAAEMBAAAgAAAAAAAAAAAAAACAAQAAAABvZmZsaW5lLWRlbW8vcm9zZXR0YS1wbHVnaW4uanNvblBLBQYAAAAAAQABAE4AAACBAQAAAAA=";

fn package() -> Check<Vec<u8>> {
    STANDARD.decode(ZIP).map_err(|_| Failure::Internal.into())
}

pub(super) fn checksum() -> Check<String> {
    Ok(format!("{:x}", Sha256::digest(package()?)))
}

fn unpack(bytes: &[u8]) -> Check<Manifest> {
    if bytes.is_empty() {
        return Err(bad("PACKAGE_EMPTY", "包内容为空"));
    }
    // No general ZIP parser or extraction. The fixed stored member follows a 30-byte local header.
    if bytes != package()? {
        return Err(bad("PACKAGE_STRUCTURE_INVALID", "仅接受内置合成 ZIP"));
    }
    let start = 30 + b"offline-demo/rosetta-plugin.json".len();
    let end = bytes
        .windows(4)
        .position(|w| w == b"PK\x01\x02")
        .ok_or(Failure::Internal)?;
    serde_json::from_slice(bytes.get(start..end).ok_or(Failure::Internal)?)
        .map_err(|_| Failure::Internal.into())
}

pub(super) fn local() -> Check<[Manifest; 2]> {
    let mut demo = unpack(&package()?)?;
    demo.version = "1.1.0".into();
    Ok([
        demo,
        Manifest {
            slug: "guestbook-rss".into(),
            name: "Guestbook RSS".into(),
            version: "1.0.0".into(),
            description: "Synthetic RSS settings".into(),
            settings_schema: json!({"type":"object","properties":{
                "feed_title":{"type":"string","default":"Rosetta 留言板 RSS"},
                "feed_description":{"type":"string","default":"最近 50 条公开留言"},
                "max_items":{"type":"integer","minimum":1,"maximum":200,"default":50},
                "include_author_email":{"type":"boolean","default":false},
                "language":{"type":"string","default":"zh-CN","enum":["zh-CN","zh-TW","en-US","ja-JP"]}
            }}),
            admin_menu: Some(
                json!({"path":"/admin/plugins/guestbook-rss/settings","label":"Guestbook RSS","icon":"material-symbols:rss-feed"}),
            ),
        },
    ])
}

pub(super) fn index() -> Check<Value> {
    let m = unpack(&package()?)?;
    Ok(
        json!({"items":[{"name":m.name,"slug":m.slug,"version":m.version,"description":m.description,"zip_url":URL,"checksum_sha256":checksum()?}],"synthetic":true}),
    )
}

pub(super) fn market(slug: &str) -> Check<Manifest> {
    let index = index()?;
    let item = index["items"]
        .as_array()
        .ok_or(Error::Api(
            Status::BAD_GATEWAY,
            "MARKET_INDEX_INVALID",
            "市场索引格式异常",
        ))?
        .iter()
        .find(|x| x["slug"] == slug)
        .ok_or(Error::Api(
            Status::NOT_FOUND,
            "MARKET_ITEM_NOT_FOUND",
            "市场中未找到插件",
        ))?;
    let url = item["zip_url"]
        .as_str()
        .filter(|s| !s.is_empty())
        .ok_or(Error::Api(
            Status::BAD_GATEWAY,
            "MARKET_ITEM_MISSING_ZIP_URL",
            "市场条目缺少 zip_url",
        ))?;
    remote(url, item["checksum_sha256"].as_str())
}

pub(super) fn remote(url: &str, hash: Option<&str>) -> Check<Manifest> {
    if url != URL {
        return Err(bad("REMOTE_URL_NOT_ALLOWED", "仅允许离线示例地址"));
    }
    if let Some(hash) = hash
        && !hash.eq_ignore_ascii_case(&checksum()?)
    {
        return Err(bad("PACKAGE_CHECKSUM_MISMATCH", "合成包摘要不匹配"));
    }
    unpack(&package()?)
}

pub(super) async fn upload(req: Request, state: &App) -> Check<Manifest> {
    let missing = || bad("PACKAGE_UPLOAD_FILE_REQUIRED", "请提供 file 文件字段");
    let invalid = || bad("PACKAGE_STRUCTURE_INVALID", "上传格式无效");
    let mut form = Multipart::from_request(req, state)
        .await
        .map_err(|_| missing())?;
    let mut file = form
        .next_field()
        .await
        .map_err(|_| invalid())?
        .ok_or_else(missing)?;
    if file.name() != Some("file") || file.file_name().is_none() {
        return Err(missing());
    }
    let mut data = Vec::new();
    while let Some(chunk) = file.chunk().await.map_err(|_| invalid())? {
        if data.len() + chunk.len() > 65536 {
            return Err(bad("PACKAGE_TOO_LARGE", "包超过 64 KiB"));
        }
        data.extend_from_slice(&chunk);
    }
    drop(file);
    if form.next_field().await.map_err(|_| invalid())?.is_some() {
        return Err(invalid());
    }
    unpack(&data)
}

//! No extraction or decompression. Accept only two ordinary, stored UTF-8/ASCII
//! ZIP entries. Validate the central directory against the local headers before
//! parsing a manifest. The stylesheet is checked and immediately discarded.
use super::*;
use axum::extract::{FromRequest, Multipart};
use sha2::{Digest, Sha256};

fn crc32(data: &[u8]) -> u32 {
    let mut crc = !0u32;
    for byte in data {
        crc ^= u32::from(*byte);
        for _ in 0..8 {
            crc = (crc >> 1) ^ if crc & 1 == 1 { 0xedb88320 } else { 0 };
        }
    }
    !crc
}

fn word(b: &[u8], i: usize) -> Option<usize> {
    Some(u16::from_le_bytes(b.get(i..i + 2)?.try_into().ok()?) as usize)
}
fn long(b: &[u8], i: usize) -> Option<usize> {
    Some(u32::from_le_bytes(b.get(i..i + 4)?.try_into().ok()?) as usize)
}

fn files(bytes: &[u8]) -> Option<(&str, &[u8], &str)> {
    let end = bytes.len().checked_sub(22)?;
    let footer = &bytes[end..];
    if footer[..12] != *b"PK\x05\x06\0\0\0\0\x02\0\x02\0" || word(footer, 20)? != 0 {
        return None;
    }
    let start = long(footer, 16)?;
    let mut central = bytes.get(start..end)?;
    if central.len() != long(footer, 12)? {
        return None;
    }
    let mut offset = 0;
    let mut folder = None;
    let mut manifest = None;
    let mut style = None;
    for _ in 0..2 {
        let head = central.get(..46)?;
        let local = bytes.get(offset..start)?;
        let n = word(head, 28)?;
        let len = long(head, 24)?;
        let mode = word(head, 40)? & 0xf000;
        if head[..4] != *b"PK\x01\x02"
            || local.get(..4)? != b"PK\x03\x04"
            || head[6..30] != local.get(4..28)?[..]
            || word(local, 28)? != 0
            || !matches!(word(head, 8)?, 0 | 2048)
            || word(head, 10)? != 0
            || len != long(head, 20)?
            || head[30..36] != [0; 6]
            || long(head, 42)? != offset
            || !matches!(mode, 0 | 0x8000)
            || head[38] & 0x10 != 0
            || len > 16384
            || n > 96
        {
            return None;
        }
        let name = central.get(46..46 + n)?;
        let content = local.get(30 + n..30 + n + len)?;
        if name != local.get(30..30 + n)? || crc32(content) as usize != long(head, 16)? {
            return None;
        }
        let (top, file) = std::str::from_utf8(name).ok()?.split_once('/')?;
        if !catalog::slug(top) || folder.is_some_and(|other| other != top) {
            return None;
        }
        folder = Some(top);
        match file {
            "rosetta-theme.json" => manifest = Some(content),
            "style.css" if len <= 4096 => style = Some(std::str::from_utf8(content).ok()?),
            _ => return None,
        }
        offset += 30 + n + len;
        central = central.get(46 + n..)?;
    }
    if offset != start || !central.is_empty() {
        return None;
    }
    Some((folder?, manifest?, style?))
}

pub(super) fn parse(bytes: &[u8]) -> Outcome<Manifest> {
    if bytes.len() > 24576 {
        return Err(bad("PACKAGE_TOO_LARGE"));
    }
    let (folder, raw, css) = files(bytes).ok_or(bad("PACKAGE_ZIP_INVALID"))?;
    let m = Manifest::parse(raw)?;
    if folder != m.slug {
        return Err(bad("PACKAGE_STRUCTURE_INVALID"));
    }
    let guard = format!(r#"[data-theme="{}"]"#, m.slug);
    let color = css
        .trim()
        .strip_prefix(&guard)
        .and_then(|s| s.trim().strip_prefix('{'))
        .and_then(|s| s.trim().strip_suffix('}'))
        .and_then(|s| s.trim().strip_prefix("--accent:"))
        .and_then(|s| s.trim().strip_suffix(';'))
        .map(str::trim)
        .and_then(|s| s.strip_prefix('#'));
    if !color.is_some_and(|s| s.len() == 6 && s.bytes().all(|b| b.is_ascii_hexdigit())) {
        return Err(bad("THEME_STYLE_INVALID"));
    }
    Ok(m)
}

// Construct inert sample packages for the offline index. No file or URL is opened.
fn archive(items: [(&str, &[u8]); 2]) -> Vec<u8> {
    let mut body = Vec::new();
    let mut directory = Vec::new();
    for (name, data) in items {
        let mut fields = Vec::from([20u8, 0, 0, 0, 0, 0, 0, 0, 33, 0]);
        fields.extend(crc32(data).to_le_bytes());
        fields.extend((data.len() as u32).to_le_bytes().repeat(2));
        fields.extend((name.len() as u16).to_le_bytes());
        fields.extend([0; 2]);
        directory.extend(b"PK\x01\x02\x14\x00");
        directory.extend(&fields);
        directory.extend([0; 10]);
        directory.extend((body.len() as u32).to_le_bytes());
        directory.extend(name.as_bytes());
        body.extend(b"PK\x03\x04");
        body.extend(fields);
        body.extend(name.as_bytes());
        body.extend(data);
    }
    let start = body.len() as u32;
    body.extend(&directory);
    body.extend(b"PK\x05\x06\0\0\0\0\x02\0\x02\0");
    body.extend((directory.len() as u32).to_le_bytes());
    body.extend(start.to_le_bytes());
    body.extend([0, 0]);
    body
}
pub(super) fn fixture(m: &Manifest) -> Vec<u8> {
    archive([
        (
            &format!("{}/rosetta-theme.json", m.slug),
            m.encoded().as_bytes(),
        ),
        (
            &format!("{}/style.css", m.slug),
            format!(r#"[data-theme="{}"] {{ --accent: #245678; }}"#, m.slug).as_bytes(),
        ),
    ])
}
pub(super) fn url(m: &Manifest) -> String {
    format!("https://themes.test/{}.zip", m.slug)
}
pub(super) fn digest(data: &[u8]) -> String {
    format!("{:x}", Sha256::digest(data))
}

pub(super) fn remote(remote: &Value) -> Outcome<Manifest> {
    let link = remote
        .get("url")
        .and_then(Value::as_str)
        .ok_or(bad("REMOTE_INFO_MISSING"))?;
    let m = catalog::market()
        .into_iter()
        .find(|m| url(m) == link)
        .ok_or(bad("REMOTE_URL_NOT_ALLOWED"))?;
    let bytes = fixture(&m);
    if remote
        .get("checksum_sha256")
        .is_some_and(|v| !v.is_null() && v.as_str() != Some(digest(&bytes).as_str()))
    {
        return Err(bad("PACKAGE_CHECKSUM_MISMATCH"));
    }
    parse(&bytes)
}

pub(super) async fn upload(request: Request, s: &App) -> Outcome<Manifest> {
    let required = bad("PACKAGE_UPLOAD_FILE_REQUIRED");
    let mut form = Multipart::from_request(request, s)
        .await
        .map_err(|_| required)?;
    let part = form
        .next_field()
        .await
        .map_err(|_| required)?
        .ok_or(required)?;
    if part.name() != Some("file")
        || !part.file_name().is_some_and(|n| {
            n.ends_with(".zip")
                && n.len() <= 96
                && !n.contains(['\\', '/', ':'])
                && !n.contains("..")
        })
    {
        return Err(required);
    }
    let bytes = part.bytes().await.map_err(|_| bad("PACKAGE_TOO_LARGE"))?;
    if form.next_field().await.map_err(|_| required)?.is_some() {
        return Err(required);
    }
    parse(&bytes)
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn bounded_zip_and_scoped_css() {
        let m = &catalog::market()[0];
        let bytes = fixture(m);
        assert_eq!(parse(&bytes).unwrap().slug, m.slug);
        assert_eq!(crc32(b"123456789"), 0xcbf43926);
        for n in 0..bytes.len() {
            assert!(parse(&bytes[..n]).is_err());
        }
        let mut corrupted = bytes;
        corrupted[60] ^= 1;
        assert!(parse(&corrupted).is_err());
        for (path, style) in [
            ("../style.css", ""),
            ("linen-day/../style.css", ""),
            ("linen-day/main.js", "alert()"),
            (
                "linen-day/style.css",
                r#"[data-theme="linen-day"]{--accent:#abcd12;}@import "evil";"#,
            ),
            (
                "linen-day/style.css",
                r#"[data-theme="linen-day"]{--accent:url(javascript:bad);}"#,
            ),
        ] {
            assert!(
                parse(&archive([
                    ("linen-day/rosetta-theme.json", m.encoded().as_bytes()),
                    (path, style.as_bytes())
                ]))
                .is_err()
            );
        }
        assert!(parse(&vec![0; 24577]).is_err());
    }
}

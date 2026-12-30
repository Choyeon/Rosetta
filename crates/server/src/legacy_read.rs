//! Parameter validation, errors and localized terms shared by blog reads.
use super::*;

// The old integer path accepts signs, leading zeroes, underscores
// between digits and an all-zero fraction. Never round through a float.
pub(super) fn integer(raw: &str) -> Option<i64> {
    let raw = raw.trim_ascii();
    let digits = match raw.split_once('.') {
        Some((whole, fraction)) if !fraction.is_empty() && fraction.bytes().all(|b| b == b'0') => {
            whole
        }
        Some(_) => return None,
        None => raw,
    };
    if !digits.contains('_') {
        return digits.parse().ok();
    }
    let unsigned = digits.strip_prefix(['+', '-']).unwrap_or(digits);
    if unsigned
        .split('_')
        .any(|part| part.is_empty() || !part.bytes().all(|b| b.is_ascii_digit()))
    {
        return None;
    }
    digits.replace('_', "").parse().ok()
}

// FastAPI's error codes for these paths differ from the v1 API.
pub(super) fn error(failure: Failure, lang: Lang, errors: Vec<serde_json::Value>) -> Response {
    let (status, code, message) = match failure {
        Failure::Invalid => (
            Status::UNPROCESSABLE_ENTITY,
            "VALIDATION_ERROR",
            lang.text(
                "请求参数验证失败",
                "Request validation failed",
                "リクエストパラメータの検証に失敗しました",
                "請求參數驗證失敗",
            ),
        ),
        Failure::Missing => (
            Status::NOT_FOUND,
            "NOT_FOUND",
            lang.text(
                "文章不存在",
                "Post not found",
                "記事が見つかりません",
                "文章不存在",
            ),
        ),
        _ => (
            Status::INTERNAL_SERVER_ERROR,
            "INTERNAL_SERVER_ERROR",
            lang.text(
                "服务器内部错误",
                "Internal server error",
                "サーバー内部エラー",
                "伺服器內部錯誤",
            ),
        ),
    };
    let mut body = json!({"success":false, "error_code":code, "message":message});
    if !errors.is_empty() {
        body["errors"] = serde_json::Value::Array(errors);
    }
    (status, Json(body)).into_response()
}

pub(super) fn parameter(
    query: &[(String, String)],
    key: &str,
    default: i64,
    max: i64,
    l: Lang,
) -> std::result::Result<i64, serde_json::Value> {
    // FastAPI reads the last occurrence of an integer query parameter.
    let Some((_, raw)) = query.iter().rev().find(|(k, _)| k == key) else {
        return Ok(default);
    };
    let (kind, message) = match integer(raw) {
        None => (
            "int_parsing",
            l.text(
                "请输入整数。",
                "Input should be a valid integer, unable to parse string as an integer",
                "整数を入力してください。",
                "請輸入整數。",
            )
            .to_owned(),
        ),
        Some(n) if n < 1 => (
            "greater_than_equal",
            l.text(
                "请填写大于或等于 1 的值。",
                "Input should be greater than or equal to 1",
                "1 以上の値を入力してください。",
                "請填寫大於或等於 1 的值。",
            )
            .to_owned(),
        ),
        Some(n) if n > max => (
            "less_than_equal",
            format!(
                "{} {max}",
                l.text(
                    "最大值为",
                    "Input should be less than or equal to",
                    "上限は",
                    "最大值為",
                )
            ),
        ),
        Some(n) => return Ok(n),
    };
    Err(json!({"field":format!("query.{key}"),"type":kind,"message":message}))
}

pub(super) fn account_window(
    query: &[(String, String)],
    lang: Lang,
) -> std::result::Result<(i64, i64), Vec<serde_json::Value>> {
    let params = [
        parameter(query, "page", 1, i64::MAX, lang),
        parameter(query, "page_size", 20, 100, lang),
    ];
    match params {
        [Ok(page), Ok(size)] => Ok((page, size)),
        _ => Err(params
            .into_iter()
            .filter_map(std::result::Result::err)
            .collect()),
    }
}

pub(super) fn invalid_parameters(
    legacy: bool,
    lang: Lang,
    errors: Vec<serde_json::Value>,
) -> Response {
    if legacy {
        return error(Failure::Invalid, lang, errors);
    }
    let (status, code) = Failure::Invalid.details();
    (status, Json(json!({"success":false,"error_code":code,"message":Failure::Invalid.message(lang),"errors":errors}))).into_response()
}

#[derive(Serialize)]
pub(super) struct LocalizedTerm<'a> {
    slug: &'a str,
    name: &'a str,
}

impl<'a> LocalizedTerm<'a> {
    pub(super) fn new(term: &'a rosetta_database::Term, lang: Lang) -> Self {
        Self {
            name: lang.term_name(term),
            slug: &term.slug,
        }
    }
}

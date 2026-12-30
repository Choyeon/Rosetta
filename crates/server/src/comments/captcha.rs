//! Short-lived, single-use challenges. A form uses a same-origin PNG so the
//! document policy need not permit inline images. API clients get a data URL.
use super::*;
use base64::{Engine, engine::general_purpose::STANDARD};
use image::{Rgb, RgbImage};
use rand::Rng;
use std::io::Cursor;

const CHARS: &[u8; 32] = b"23456789ABCDEFGHJKLMNPQRSTUVWXYZ";
// Five-bit rows, top to bottom. Independent of installed fonts.
const GLYPHS: [[u8; 7]; 32] = [
    [14, 17, 1, 2, 4, 8, 31],
    [30, 1, 1, 14, 1, 1, 30],
    [2, 6, 10, 18, 31, 2, 2],
    [31, 16, 16, 30, 1, 1, 30],
    [6, 8, 16, 30, 17, 17, 14],
    [31, 1, 2, 4, 8, 8, 8],
    [14, 17, 17, 14, 17, 17, 14],
    [14, 17, 17, 15, 1, 2, 12],
    [14, 17, 17, 31, 17, 17, 17],
    [30, 17, 17, 30, 17, 17, 30],
    [14, 17, 16, 16, 16, 17, 14],
    [28, 18, 17, 17, 17, 18, 28],
    [31, 16, 16, 30, 16, 16, 31],
    [31, 16, 16, 30, 16, 16, 16],
    [14, 17, 16, 23, 17, 17, 15],
    [17, 17, 17, 31, 17, 17, 17],
    [7, 2, 2, 2, 2, 18, 12],
    [17, 18, 20, 24, 20, 18, 17],
    [16, 16, 16, 16, 16, 16, 31],
    [17, 27, 21, 21, 17, 17, 17],
    [17, 25, 25, 21, 19, 19, 17],
    [30, 17, 17, 30, 16, 16, 16],
    [14, 17, 17, 17, 21, 18, 13],
    [30, 17, 17, 30, 20, 18, 17],
    [15, 16, 16, 14, 1, 1, 30],
    [31, 4, 4, 4, 4, 4, 4],
    [17, 17, 17, 17, 17, 17, 14],
    [17, 17, 17, 17, 17, 10, 4],
    [17, 17, 17, 21, 21, 27, 17],
    [17, 17, 10, 4, 10, 17, 17],
    [17, 17, 10, 4, 4, 4, 4],
    [31, 1, 2, 4, 8, 16, 31],
];

fn generate() -> Result<Challenge> {
    let mut rng = rand::rng();
    let mut img = RgbImage::from_pixel(120, 40, Rgb([247u8, 249, 252]));
    for _ in 0..160 {
        img.put_pixel(
            rng.random_range(0..120),
            rng.random_range(0..40),
            Rgb([162, 188, 204]),
        );
    }
    let mut answer = String::new();
    for i in 0..4 {
        let n = rng.random_range(0..CHARS.len());
        answer.push(CHARS[n] as char);
        let x = 5 + i * 29 + rng.random_range(0..4);
        let y = rng.random_range(3..=9);
        let color = Rgb([
            rng.random_range(10..90),
            rng.random_range(20..80),
            rng.random_range(55..125),
        ]);
        for dy in 0..28 {
            for dx in 0..20 {
                if GLYPHS[n][dy as usize / 4] & (16 >> (dx / 4)) != 0 {
                    img.put_pixel(x + dx, y + dy, color);
                }
            }
        }
    }
    let mut bytes = Cursor::new(Vec::new());
    img.write_to(&mut bytes, image::ImageFormat::Png)
        .map_err(|_| Failure::Internal)?;
    Ok(Challenge {
        answer,
        png: bytes.into_inner().into(),
    })
}

#[derive(Clone)]
struct Challenge {
    answer: String,
    png: Bytes,
}

pub(crate) struct Challenges(Cache<String, Challenge>);
impl Default for Challenges {
    fn default() -> Self {
        Self(
            Cache::builder()
                .max_capacity(4096)
                .time_to_live(Duration::from_secs(300))
                .build(),
        )
    }
}
impl Challenges {
    pub(super) async fn issue(&self) -> Result<(String, Bytes)> {
        let key = format!("{:032x}", rand::random::<u128>());
        let challenge = generate()?;
        let png = challenge.png.clone();
        self.0.insert(key.clone(), challenge).await;
        Ok((key, png))
    }

    pub(super) async fn consume(&self, key: &str, code: &str) -> Result<()> {
        if key.is_empty() || code.trim().is_empty() {
            return Err(Failure::CaptchaRequired);
        }
        let challenge = self.0.remove(key).await.ok_or(Failure::CaptchaExpired)?;
        if !challenge.answer.eq_ignore_ascii_case(code.trim()) {
            return Err(Failure::CaptchaInvalid);
        }
        Ok(())
    }
}

pub(super) fn api() -> Router<App> {
    let routes = || {
        Router::new()
            .route("/", get(issue))
            .route("/verify", post(verify))
            .route("/{key}/image", get(image))
    };
    Router::new()
        .nest("/api/captcha", routes())
        .nest("/api/v1/captcha", routes())
}

async fn image(State(s): State<App>, Path(key): Path<String>) -> Response {
    match s.challenges.0.get(&key).await {
        Some(challenge) => ([(header::CONTENT_TYPE, "image/png")], challenge.png).into_response(),
        None => Failure::CaptchaExpired.into_response(),
    }
}

async fn issue(
    State(s): State<App>,
    peer: likes::Peer,
    axum::extract::OriginalUri(uri): axum::extract::OriginalUri,
    headers: HeaderMap,
) -> Result<Response> {
    if let Some(reply) = likes::throttle(
        &s,
        &s.captcha_attempts,
        likes::address(peer),
        users::language(&headers),
        false,
    )
    .await
    {
        return Ok(reply);
    }
    let (key, png) = s.challenges.issue().await?;
    let data = json!({"key":key,"image":format!("data:image/png;base64,{}",STANDARD.encode(png))});
    Ok(if uri.path().starts_with("/api/v1/") {
        ok(data).into_response()
    } else {
        Json(data).into_response()
    })
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Answer {
    key: String,
    code: String,
}

async fn verify(
    State(s): State<App>,
    axum::extract::OriginalUri(uri): axum::extract::OriginalUri,
    headers: HeaderMap,
    Json(a): Json<Answer>,
) -> Response {
    let l = users::language(&headers);
    match s.challenges.consume(&a.key,&a.code).await {
        Err(e)=>e.response_in(l),
        Ok(()) if uri.path().starts_with("/api/v1/")=>ok(json!({"verified":true})).into_response(),
        Ok(())=>Json(json!({"success":true,"message":l.text("验证成功","Verified","確認しました","驗證成功")})).into_response(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[tokio::test]
    async fn valid_answers_work_for_both_verifiers_and_comment_submission() -> anyhow::Result<()> {
        use axum::{extract::OriginalUri, http::Uri};
        let db = Database::connect("sqlite::memory:").await?;
        db.install("Site", "owner", "fixture").await?;
        db.publish("post", "Title", "Body").await?;
        let mut service = Service::new(
            db,
            String::new(),
            OnceLock::from("Site".to_owned()),
            tokio::sync::broadcast::channel(1).0,
        );
        service.comment_policy.captcha = true;
        let s = Arc::new(service);
        for path in ["/api/captcha/verify", "/api/v1/captcha/verify"] {
            let (key, _) = s.challenges.issue().await.unwrap();
            let code = s.challenges.0.get(&key).await.unwrap().answer;
            let response = verify(
                State(s.clone()),
                OriginalUri(Uri::from_static(path)),
                HeaderMap::new(),
                Json(Answer { key, code }),
            )
            .await;
            assert_eq!(response.status(), Status::OK);
        }
        let (key, _) = s.challenges.issue().await.unwrap();
        let code = s.challenges.0.get(&key).await.unwrap().answer;
        let input = Input {
            author_name: Some("Reader".into()),
            captcha_key: Some(key),
            captcha_code: Some(code),
            content: "Comment".into(),
            ..Default::default()
        };
        let submit = || {
            write(
                &s,
                None,
                ReadingTarget::Id(1),
                None,
                &input,
                [127, 0, 0, 1].into(),
            )
        };
        assert!(submit().await.unwrap().is_guest);
        assert!(matches!(submit().await, Err(Failure::CaptchaExpired)));
        Ok(())
    }

    #[tokio::test]
    async fn challenge_is_atomic_case_insensitive_and_consumed_on_error() {
        let cache = Challenges::default();
        let (key, png) = cache.issue().await.unwrap();
        assert_eq!(image::load_from_memory(&png).unwrap().width(), 120);
        let answer = cache.0.get(&key).await.unwrap().answer.to_lowercase();
        let (a, b) = tokio::join!(cache.consume(&key, &answer), cache.consume(&key, &answer));
        assert!(matches!(
            (a, b),
            (Ok(()), Err(Failure::CaptchaExpired)) | (Err(Failure::CaptchaExpired), Ok(()))
        ));
        let (key, _) = cache.issue().await.unwrap();
        assert!(matches!(
            cache.consume(&key, "?").await,
            Err(Failure::CaptchaInvalid)
        ));
        assert!(matches!(
            cache.consume(&key, "?").await,
            Err(Failure::CaptchaExpired)
        ));
    }
}

use super::*;
use rosetta_database::Review;
use std::collections::{HashMap, VecDeque};

#[derive(Default)]
pub(crate) struct Limits {
    posts: Mutex<Window>,
    likes: Mutex<Window>,
}

#[derive(Default)]
struct Window {
    peers: HashMap<IpAddr, VecDeque<Instant>>,
    swept: Option<Instant>,
}

impl Window {
    fn reserve(&mut self, ip: IpAddr, max: usize, now: Instant) -> Outcome<()> {
        const MINUTE: Duration = Duration::from_secs(60);
        if self
            .swept
            .is_none_or(|last| now.duration_since(last) >= Duration::from_secs(1))
        {
            self.peers.retain(|_, hits| {
                hits.back()
                    .is_some_and(|&hit| now.duration_since(hit) < MINUTE)
            });
            self.swept = Some(now);
        }
        if self.peers.len() >= 8192 && !self.peers.contains_key(&ip) {
            return Err(Error::Limit(1));
        }
        let hits = self.peers.entry(ip).or_default();
        while hits
            .front()
            .is_some_and(|&hit| now.duration_since(hit) >= MINUTE)
        {
            hits.pop_front();
        }
        if hits.len() >= max {
            let remaining = MINUTE - now.duration_since(hits[0]);
            return Err(Error::Limit(
                remaining.as_secs() + u64::from(remaining.subsec_nanos() > 0),
            ));
        }
        hits.push_back(now);
        Ok(())
    }
}

impl Limits {
    pub(super) async fn post(&self, ip: IpAddr) -> Outcome<()> {
        self.posts.lock().await.reserve(ip, 10, Instant::now())
    }
    pub(super) async fn like(&self, ip: IpAddr) -> Outcome<()> {
        self.likes.lock().await.reserve(ip, 30, Instant::now())
    }
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct Input {
    content: String,
    author_name: Option<String>,
    author_email: Option<String>,
    author_website: Option<String>,
    author_avatar_source: Option<String>,
    qq: Option<String>,
    github: Option<String>,
    captcha_key: Option<String>,
    captcha_code: Option<String>,
}

fn optional(value: &Option<String>) -> Option<&str> {
    value.as_deref().map(str::trim).filter(|s| !s.is_empty())
}

impl Input {
    fn validate(&self) -> Outcome<()> {
        if self.content.trim().chars().count() < 2
            || self.content.chars().count() > 3000
            || self.content.contains('\0')
        {
            return Err(Issue::field("content").into());
        }
        if self.author_name.as_ref().is_some_and(|name| {
            name.chars().count() > 30
                || name.contains(['<', '>'])
                || name.chars().any(char::is_control)
        }) {
            return Err(Issue::field("author_name").into());
        }
        if let Some(mail) = optional(&self.author_email) {
            users::email(mail).map_err(|_| Issue::field("author_email"))?;
        }
        if optional(&self.author_website).is_some_and(|url| !navigation::safe_url(url, 200, false))
        {
            return Err(Issue::field("author_website").into());
        }
        if optional(&self.qq)
            .is_some_and(|v| !(5..=11).contains(&v.len()) || !v.bytes().all(|c| c.is_ascii_digit()))
        {
            return Err(Issue::field("qq").into());
        }
        if optional(&self.github).is_some_and(|v| {
            v.len() > 39
                || v.starts_with('-')
                || v.ends_with('-')
                || v.contains("--")
                || !v.bytes().all(|c| c.is_ascii_alphanumeric() || c == b'-')
        }) {
            return Err(Issue::field("github").into());
        }
        if self
            .author_avatar_source
            .as_deref()
            .is_some_and(|s| !matches!(s, "auto" | "custom" | "github" | "qq" | "gravatar"))
        {
            return Err(Issue::field("author_avatar_source").into());
        }
        if self.captcha_key.as_ref().is_some_and(|k| k.len() > 64)
            || self
                .captcha_code
                .as_ref()
                .is_some_and(|c| c.chars().count() > 10)
        {
            return Err(Issue::field("captcha_code").into());
        }
        Ok(())
    }
}

// The legacy guestbook uses the words in backend/core/moderation.py,
// independent of the article comments' guest and nesting switches.
fn decision(policy: CommentPolicy, content: &str) -> Review {
    if !policy.antispam {
        return policy.review;
    }
    const BLACK: &[&str] = &[
        "色情片",
        "黄色视频",
        "成人网站",
        "赌博平台",
        "线上赌场",
        "真人百家乐",
        "六合彩",
        "伟哥",
        "迷奸药",
        "枪支弹药",
        "毒品交易",
        "假币",
        "发票代开",
        "走私",
        "黑客破解",
        "加微群领资料",
        "兼职刷单",
        "包养上门",
        "裸聊直播",
        "porn",
        "casino",
        "gambling",
        "escort",
        "viagra",
        "cocaine",
        "counterfeit money",
        "fake id",
        "credit card dump",
        "hacking tool",
    ];
    const GRAY: &[&str] = &[
        "广告",
        "加群",
        "加微信",
        "加qq群",
        "私聊我",
        "联系我",
        "扫码加",
        "点此进入",
        "免费领",
        "点击领取",
        "关注公众号",
        "推广链接",
        "赚钱好项目",
        "月入过万",
        "advertisement",
        "sponsored",
        "dm me",
        "click here",
        "follow me",
        "check my profile",
    ];
    let text = content.to_lowercase();
    if BLACK.iter().any(|word| text.contains(word)) {
        Review::Rejected
    } else if GRAY.iter().any(|word| text.contains(word)) {
        Review::Required
    } else {
        policy.review
    }
}

pub(super) async fn enabled(s: &Service) -> Result<bool> {
    let config = s.seo_config.read(&s.db).await?;
    Ok(settings::Group::Features.view(&config.site)["enable_guestbook"] == true)
}

pub(super) async fn save(s: &Service, h: &HeaderMap, peer: IpAddr, input: Input) -> Outcome<Entry> {
    input.validate()?;
    let _guard = s.writes.lock().await;
    if !enabled(s).await? {
        return Err(Error::Disabled);
    }
    let user = viewer(s, h).await?;
    let policy = s.current_comment_policy().await?;
    let member = user.as_ref();
    let name = optional(&input.author_name)
        .or_else(|| member.map(|u| optional(&u.nickname).unwrap_or(&u.username)))
        .ok_or(Failure::NameRequired)?
        .chars()
        .take(30)
        .collect::<String>();
    if name.chars().count() < 2 {
        return Err(Failure::NameShort.into());
    }
    if policy.captcha && member.is_none() {
        comments::friend_links::verify(
            s,
            optional(&input.captcha_key).unwrap_or_default(),
            optional(&input.captcha_code).unwrap_or_default(),
        )
        .await?;
    }
    let content = input.content.trim();
    let data = Submission {
        user: member,
        name: &name,
        email: optional(&input.author_email).or_else(|| member.and_then(|u| u.email.as_deref())),
        website: optional(&input.author_website),
        source: input.author_avatar_source.as_deref().unwrap_or("auto"),
        peer,
        content,
        review: decision(policy, content),
    };
    s.db.post_guestbook(data).await?.ok_or(Error::Frequent)
}

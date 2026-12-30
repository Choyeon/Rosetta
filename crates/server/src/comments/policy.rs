//! Comment policy is shared by native forms, compatibility paths and v1.
use super::*;
use rosetta_database::{Guest, Review};
use std::net::IpAddr;

#[derive(Clone, Copy)]
pub struct CommentPolicy {
    pub enabled: bool,
    pub guests: bool,
    pub nested: bool,
    pub max_length: usize,
    pub captcha: bool,
    pub antispam: bool,
    pub review: Review,
}

impl Default for CommentPolicy {
    fn default() -> Self {
        Self {
            enabled: true,
            guests: true,
            nested: true,
            max_length: 3000,
            captcha: false,
            antispam: true,
            review: Review::Automatic,
        }
    }
}

impl CommentPolicy {
    pub(super) fn check(self, allowed: bool, guest: bool, input: &Input) -> Result<()> {
        if !self.enabled {
            return Err(Failure::CommentsDisabled);
        }
        if !allowed {
            return Err(Failure::PostClosed);
        }
        if guest && !self.guests {
            return Err(Failure::GuestsDisabled);
        }
        if input.content.trim().chars().count() > self.max_length {
            return Err(Failure::CommentLong);
        }
        if !self.nested && input.parent_id.is_some() {
            return Err(Failure::NestingDisabled);
        }
        Ok(())
    }

    pub(super) fn decision(self, content: &str) -> Review {
        if !self.antispam {
            return self.review;
        }
        // The renderer escapes all input. Check the literal text and a copy
        // without tag boundaries. Neither projection changes the stored text.
        static TAGS: OnceLock<regex::Regex> = OnceLock::new();
        let lower = content.to_lowercase();
        let plain = TAGS
            .get_or_init(|| regex::Regex::new(r"</?[a-z][^<>]*>").unwrap())
            .replace_all(&lower, "");
        let matches = |w: &&str| lower.contains(w) || plain.contains(w);
        if BLACK.iter().any(matches) {
            Review::Rejected
        } else if GRAY.iter().any(matches) {
            Review::Required
        } else {
            self.review
        }
    }
}

impl Input {
    pub(super) fn guest(&self, ip: IpAddr) -> Result<Guest<'_>> {
        let name = self.author_name.as_deref().unwrap_or_default();
        if name.trim().is_empty() {
            return Err(Failure::NameRequired);
        }
        if name.trim().chars().count() < 2 {
            return Err(Failure::NameShort);
        }
        if name.chars().count() > 30
            || name.contains(['<', '>'])
            || name.chars().any(char::is_control)
        {
            return Err(Failure::Invalid);
        }
        let email = nonempty(&self.author_email);
        if let Some(value) = email {
            users::email(value).map_err(|_| Failure::Invalid)?;
        }
        let website = nonempty(&self.author_website);
        if let Some(value) = website {
            let lower = value.to_ascii_lowercase();
            if !(lower.starts_with("http://") || lower.starts_with("https://")) {
                return Err(Failure::Invalid);
            }
            users::link(value, false).map_err(|_| Failure::Invalid)?;
        }
        let qq = nonempty(&self.qq);
        let github = nonempty(&self.github);
        if qq
            .is_some_and(|v| !(5..=11).contains(&v.len()) || !v.bytes().all(|c| c.is_ascii_digit()))
            || github.is_some_and(|v| {
                v.len() > 39
                    || v.starts_with('-')
                    || v.ends_with('-')
                    || v.contains("--")
                    || !v.bytes().all(|c| c.is_ascii_alphanumeric() || c == b'-')
            })
        {
            return Err(Failure::Invalid);
        }
        for v in [
            self.avatar_source.as_deref(),
            self.author_avatar_source.as_deref(),
        ]
        .into_iter()
        .flatten()
        {
            if !matches!(v, "auto" | "gravatar" | "custom" | "github" | "qq") {
                return Err(Failure::Invalid);
            }
        }
        let avatar_source = self
            .avatar_source
            .as_deref()
            .filter(|&v| v != "auto")
            .or(self.author_avatar_source.as_deref())
            .unwrap_or("auto");
        Ok(Guest {
            name,
            ip,
            email,
            website,
            qq,
            github,
            avatar_source,
        })
    }

    pub(super) fn has_identity(&self) -> bool {
        [
            &self.author_name,
            &self.author_email,
            &self.author_website,
            &self.qq,
            &self.github,
            &self.avatar_source,
            &self.author_avatar_source,
        ]
        .iter()
        .any(|v| v.is_some())
    }
}

fn nonempty(field: &Option<String>) -> Option<&str> {
    field.as_deref().map(str::trim).filter(|v| !v.is_empty())
}

// Same vocabulary and precedence as backend/core/moderation.py.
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

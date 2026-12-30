//! Display labels for bounded, synthetic UA strings. Order follows the old
//! parser: specialized browsers precede Chrome, and named bots precede Bot.
use regex::{Regex, RegexSet};
use std::sync::LazyLock;

#[derive(serde::Serialize)]
pub(super) struct Agent {
    pub os: &'static str,
    pub os_version: String,
    pub browser: String,
    pub browser_version: String,
    pub device: &'static str,
    pub bot_name: String,
}

const BOTS: &[(&str, &str)] = &[
    (r"Googlebot-Image", "Googlebot-Image"),
    (r"Googlebot-Video", "Googlebot-Video"),
    (
        r"Googlebot|Google-Read-Aloud|Mediapartners-Google",
        "Googlebot",
    ),
    (r"Bingbot|msnbot", "Bingbot"),
    (r"Baiduspider", "Baiduspider"),
    (r"Yandex(bot|Images|Video)", "Yandexbot"),
    (r"DuckDuckBot", "DuckDuckBot"),
    (r"Slurp", "Yahoo Slurp"),
    (r"facebot|facebookexternalhit", "Facebook"),
    (r"Twitterbot", "X/Twitter"),
    (r"LinkedInBot", "LinkedIn"),
    (r"Slackbot", "Slack"),
    (r"TelegramBot", "Telegram"),
    (r"WhatsApp", "WhatsApp"),
    (r"PetalBot", "PetalBot"),
    (r"Sogou (web|inst)?", "Sogou"),
    (r"360Spider", "360Spider"),
    (r"AhrefsBot", "AhrefsBot"),
    (r"SemrushBot|Semrush", "Semrush"),
    (r"MJ12bot", "Majestic"),
    (r"DotBot", "DotBot"),
    (r"DataForSeoBot", "DataForSeo"),
    (r"Pulsepoint|Turnbot|Gigabot", "广告/抓取bot"),
    (r"FeedFetcher|Google-Favicon", "Google 辅助抓取"),
    (r"curl/", "curl"),
    (r"Wget/", "wget"),
    (r"python-requests", "python-requests"),
    (r"Python-urllib", "python-urllib"),
    (r"Go-http-client", "Go http-client"),
    (r"okhttp/", "okhttp"),
    (r"node-fetch|und\.io|got/|axios/", "Node HTTP 客户端"),
    (r"libwww-perl", "libwww-perl"),
    (r"Java/", "Java HTTP 客户端"),
    (r"HTTPie/", "HTTPie"),
    (r"Zgrab|Masscan|Censys|Netcraft|ScoutJet", "扫描器"),
];

fn bot(ua: &str) -> &str {
    static NAMED: LazyLock<RegexSet> = LazyLock::new(|| {
        RegexSet::new(BOTS.iter().map(|(pattern, _)| format!("(?i){pattern}"))).unwrap()
    });
    static GENERIC: LazyLock<Regex> =
        LazyLock::new(|| Regex::new(r"[A-Za-z0-9._-]*[Bb]ot").unwrap());
    if let Some(index) = NAMED.matches(ua).into_iter().next() {
        BOTS[index].1
    } else if let Some(name) = GENERIC.find(ua) {
        name.as_str()
    } else if ua.is_empty() {
        "空 UA"
    } else if !ua.contains('/') {
        "无标识客户端"
    } else {
        ""
    }
}

type Rules = Vec<(Regex, &'static str)>;
fn rules(items: &[(&str, &'static str)]) -> Rules {
    items
        .iter()
        .map(|(pattern, label)| (Regex::new(pattern).unwrap(), *label))
        .collect()
}
fn lookup<'a>(ua: &'a str, rules: &Rules) -> (&'static str, &'a str) {
    for (pattern, label) in rules {
        if let Some(m) = pattern.captures(ua) {
            return (label, m.get(1).map_or("", |v| v.as_str()));
        }
    }
    ("未知", "")
}

pub(super) fn parse(ua: Option<&str>) -> Agent {
    static OS: LazyLock<Rules> = LazyLock::new(|| {
        rules(&[
            (r"Windows NT ([\d.]+)", "Windows"),
            (r"Windows Phone|WPDesktop", "Windows Phone"),
            (r"iPad;.*OS ([\d_]+)", "iPadOS"),
            (r"(?:iPhone |CPU )OS ([\d_]+)", "iOS"),
            (r"Android(?: ([\d.]+))?", "Android"),
            (r"CrOS \S+ ([\d.]+)", "ChromeOS"),
            (r"Mac OS X ([\d_.]+)", "macOS"),
            (r"Macintosh", "macOS"),
            (r"Ubuntu", "Linux (Ubuntu)"),
            (r"X11|Linux", "Linux"),
            (r"BlackBerry|BB10", "BlackBerry"),
        ])
    });
    static BROWSERS: LazyLock<Rules> = LazyLock::new(|| {
        rules(&[
            (r"Edg(?:e|A|iOS)?/([\d.]+)", "Edge"),
            (r"(?:OPR/|OPiOS/|\bOpera[ /])([\d.]+)", "Opera"),
            (r"SamsungBrowser/([\d.]+)", "Samsung Internet"),
            (r"YaBrowser/([\d.]+)", "Yandex"),
            (r"UCBrowser/([\d.]+)", "UC Browser"),
            (r"Vivaldi/([\d.]+)", "Vivaldi"),
            (r"MicroMessenger/([\d.]+)", "微信"),
            (r"\bMQQBrowser/([\d.]+)", "QQ 浏览器"),
            (r"DingTalk", "钉钉"),
            (r"(?i)whatsapp", "WhatsApp"),
            (r"(?:Chrome|CriOS)/([\d.]+)", "Chrome"),
            (r"(?:Firefox|FxiOS)/([\d.]+)", "Firefox"),
            (r"Version/([\d.]+).*Safari", "Safari"),
            (r"Safari", "Safari"),
        ])
    });
    static PRODUCT: LazyLock<Regex> =
        LazyLock::new(|| Regex::new(r"^([A-Za-z][\w .-]*)/([\d.]+)").unwrap());
    static MOBILE: LazyLock<Regex> =
        LazyLock::new(|| Regex::new(r"(?i)iPhone|iPod|Mobile|BlackBerry|Windows Phone").unwrap());
    let ua = ua.unwrap_or("").trim();
    let bot_name = bot(ua);
    let device = if ua.is_empty() {
        "unknown"
    } else if !bot_name.is_empty() {
        "bot"
    } else if ua.contains("iPad") || (ua.contains("Android") && !ua.contains("Mobile")) {
        "tablet"
    } else if MOBILE.is_match(ua) {
        "mobile"
    } else {
        "desktop"
    };
    let (os, version) = lookup(ua, &OS);
    let os_version = match (os, version) {
        ("Windows", "10.0") => "10 / 11",
        ("Windows", "6.3") => "8.1",
        ("Windows", "6.2") => "8",
        ("Windows", "6.1") => "7",
        ("Windows", "6.0") => "Vista",
        ("Windows", "5.2") => "Server 2003",
        ("Windows", "5.1") => "XP",
        _ => version,
    }
    .replace('_', ".");
    let (mut browser, mut browser_version) = lookup(ua, &BROWSERS);
    if browser == "未知"
        && let Some(m) = PRODUCT.captures(ua)
    {
        (_, [browser, browser_version]) = m.extract();
    }
    Agent {
        os,
        os_version,
        browser: browser.into(),
        browser_version: browser_version.into(),
        device,
        bot_name: bot_name.into(),
    }
}

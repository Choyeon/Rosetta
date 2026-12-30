//! Rosetta HTTP entry point. Both HTML forms and the JSON API share the same
//! installation, authentication and article write operations.
#![forbid(unsafe_code)]

mod accounts;
mod users;
use ProfileImage::{Avatar, Cover};
use rosetta_database::{ProfileImage, Role, User};
pub use users::ResetDelivery;
use users::Staff;
mod activities;
mod announcements;
mod articles;
mod assets;
mod batch;
mod by_id;
mod calendar;
mod comments;
mod content_types;
mod friend_links;
mod guestbook;
mod navigation;
mod pages;
mod plugins;
mod search_placeholders;
mod sponsors;
mod themes;
mod voting;
mod webhooks;
pub use comments::policy::CommentPolicy;
mod admin_small;
pub use admin_small::IsolatedSearch;
mod admin_tools;
mod audit_logs;
mod avatar;
pub mod bing;
mod docs;
mod drafts;
mod favorites;
mod feeds;
mod gallery;
mod hero;
mod history;
mod hot;
mod import_export;
mod legacy_read;
mod likes;
mod media;
mod messages;
mod migration_sample;
mod moderation;
pub mod monitoring;
mod my_posts;
mod notifications;
pub mod oobe;
mod performance;
mod public;
mod recommended;
mod revisions;
mod schedule;
mod seo;
mod series;
mod settings;
mod shortcodes;
mod similar;
mod site_stats;
mod terms;
pub mod translate;
mod trash;

use std::{
    sync::{
        Arc, OnceLock,
        atomic::{AtomicU64, Ordering},
    },
    time::{Duration, Instant},
};

use anyhow::ensure;
use axum::{
    Extension, Form, Json, Router,
    body::Bytes,
    extract::{DefaultBodyLimit, Path, Query, Request, State},
    http::{HeaderMap, HeaderValue, Method, StatusCode as Status, header},
    middleware::{self, Next},
    response::{Html, IntoResponse, Redirect, Response},
    routing::{get, post, put},
};
use moka::future::Cache;
use rosetta_auth::Sessions;
use rosetta_database::{Database, Kind};
use rosetta_web::{Lang, Page};
use serde::{Deserialize, Serialize};
use serde_json::json;
use tokio::sync::Mutex;
use tower_http::compression::CompressionLayer;
use url::Url;

type App = Arc<Service>;
type Result<T> = std::result::Result<T, Failure>;

struct Service {
    db: Database,
    base: String,
    site: OnceLock<String>,
    sessions: Sessions,
    reset_codes: Mutex<users::ResetCodes>,
    setup_draft: Mutex<rosetta_database::oobe::Draft>,
    attempts: Mutex<std::collections::VecDeque<(Instant, String)>>,
    comment_likes: Mutex<comments::likes::Limits<30>>,
    comment_policy: CommentPolicy,
    guest_attempts: Mutex<comments::likes::Limits<30>>,
    friend_attempts: Mutex<comments::likes::Limits<10>>,
    guestbook_limits: guestbook::Limits,
    captcha_attempts: Mutex<comments::likes::Limits<30>>,
    challenges: comments::captcha::Challenges,
    comment_reports: Mutex<comments::likes::Limits<10>>,
    writes: Mutex<()>,
    image_jobs: Arc<tokio::sync::Semaphore>,
    events: tokio::sync::broadcast::Sender<PostEvent>,
    generation: AtomicU64,
    sitemap_generation: AtomicU64,
    seo_config: seo::config::ConfigCache,
    shortcodes: std::sync::Mutex<shortcodes::Registry>,
    performance: performance::Store,
    rehearsal: Mutex<admin_tools::Rehearsal>,
    audit: Mutex<audit_logs::Store>,
    webhook_queue: Mutex<webhooks::Queue>,
    pages: Cache<(u64, public::CacheKey), Bytes>,
    site_stats: Cache<(u64, Option<rosetta_database::PublicRevision>), rosetta_database::SiteStats>,
    recommendations: similar::Recommendations,
    exploration: Cache<(), Option<u64>>,
    public_clock: rosetta_database::PublicReadClock,
    home_rankings: recommended::HomeCache,
    hot_reads: Cache<(u64, rosetta_database::PublicRevision, public::HotRead), Bytes>,
}

/// Post-commit notifications for in-process listeners. No credentials or bodies.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PostEvent {
    pub name: &'static str,
    pub slug: String,
}

impl Service {
    fn new(
        db: Database,
        base: String,
        site: OnceLock<String>,
        events: tokio::sync::broadcast::Sender<PostEvent>,
    ) -> Self {
        Self {
            public_clock: db.public_read_clock(),
            home_rankings: recommended::home_cache(),
            db,
            base,
            site,
            sessions: Sessions::default(),
            reset_codes: Mutex::default(),
            setup_draft: Mutex::default(),
            attempts: Mutex::default(),
            comment_likes: Mutex::default(),
            comment_policy: CommentPolicy::default(),
            guest_attempts: Mutex::default(),
            friend_attempts: Mutex::default(),
            guestbook_limits: guestbook::Limits::default(),
            captcha_attempts: Mutex::default(),
            challenges: comments::captcha::Challenges::default(),
            comment_reports: Mutex::default(),
            writes: Mutex::default(),
            image_jobs: Arc::new(tokio::sync::Semaphore::new(2)),
            events,
            generation: AtomicU64::default(),
            sitemap_generation: AtomicU64::default(),
            seo_config: seo::config::ConfigCache::default(),
            shortcodes: std::sync::Mutex::default(),
            performance: performance::Store::default(),
            rehearsal: Mutex::default(),
            audit: Mutex::default(),
            webhook_queue: Mutex::default(),
            site_stats: Cache::builder()
                .max_capacity(4)
                .time_to_live(Duration::from_secs(600))
                .build(),
            recommendations: similar::Recommendations::default(),
            hot_reads: Cache::builder()
                .max_capacity(4 * 1024 * 1024)
                .weigher(|_, value: &Bytes| {
                    u32::try_from(value.len()).unwrap_or(u32::MAX).max(4096)
                })
                .time_to_live(Duration::from_secs(1))
                .build(),
            exploration: Cache::builder()
                .max_capacity(1)
                .time_to_live(Duration::from_secs(300))
                .build(),
            pages: Cache::builder()
                .max_capacity(32 * 1024 * 1024)
                .weigher(|_, value: &Bytes| u32::try_from(value.len()).unwrap_or(u32::MAX).max(256))
                .time_to_live(Duration::from_secs(300))
                .build(),
        }
    }

    fn notify_post(&self, slug: &str, name: &'static str) {
        let _ = self.events.send(PostEvent {
            name,
            slug: slug.to_owned(),
        });
    }

    fn published(&self, slug: &str) {
        self.notify_post(slug, "post.updated");
        self.notify_post(slug, "post.published");
    }

    fn page(&self, lang: Lang) -> Page<'_> {
        Page {
            base: &self.base,
            site: self.site.get().map_or("Rosetta", String::as_str),
            lang,
            show_rss: self.seo_config.show_rss(),
        }
    }

    fn changed(&self) {
        // Render jobs that started before a write can only populate obsolete keys.
        self.generation.fetch_add(1, Ordering::AcqRel);
        self.sitemap_generation.fetch_add(1, Ordering::AcqRel);
        self.pages.invalidate_all();
        self.hot_reads.invalidate_all();
        self.home_rankings.invalidate_all();
        self.site_stats.invalidate_all();
        self.recommendations.clear();
    }
}

#[derive(Clone, Copy, Debug)]
enum Failure {
    Account(users::AccountIssue),
    SetupRequired,
    Installed,
    Invalid,
    InvalidSimilarLimit,
    InvalidTerm,
    UnknownTerm,
    Duplicate,
    DuplicateSeries,
    AlreadySaved,
    FavoriteMissing,
    FavoriteChanged,
    NotificationMissing,
    MessageMissing,
    PeerMissing,
    SelfMessage,
    FolderMissing,
    Missing,
    Unauthorized,
    Denied,
    Disabled,
    InvalidRole,
    UserTaken,
    EmailTaken,
    InvalidEmail,
    InvalidLink,
    InvalidProfile,
    ImageSize(ProfileImage),
    ImageType(ProfileImage),
    ImageInvalid(ProfileImage),
    ImageMissing(ProfileImage),
    MediaSize,
    MediaType,
    MediaInvalid,
    MediaMagicMismatch,
    MediaSvgUnsafe,
    MediaInUse,
    PathTraversal,
    SelfChange,
    SelfReset,
    PasswordMismatch,
    UserChanged,
    TitleTaken,
    InvalidTitle,
    TitleChanged,
    WrongPassword,
    Weak,
    SamePassword,
    Credentials,
    Origin,
    Stale,
    DraftChanged,
    Withdrawn,
    InvalidDraft,
    InvalidSchedule,
    InvalidBatch,
    InvalidAction,
    IncompletePost,
    OriginalPostMissing,
    NoCommentsSelected,
    CommentsDisabled,
    PostClosed,
    GuestsDisabled,
    NestingDisabled,
    CommentLong,
    NameRequired,
    NameShort,
    CaptchaRequired,
    CaptchaExpired,
    CaptchaInvalid,
    CommentFrequent,
    ParentMissing,
    ParentWrongPost,
    ReplyTooDeep,
    CommentMissing,
    ReactionMissing,
    ReportMissing,
    SelfReport,
    CommentChanged,
    Busy,
    Internal,
}

impl Failure {
    fn details(self) -> (Status, &'static str) {
        match self {
            Self::Account(issue) => issue.details(),
            Self::SetupRequired => (Status::SERVICE_UNAVAILABLE, "OOBE_REQUIRED"),
            Self::Installed => (Status::CONFLICT, "ALREADY_INSTALLED"),
            Self::Invalid | Self::InvalidSimilarLimit => {
                (Status::UNPROCESSABLE_ENTITY, "VALIDATION_FAILED")
            }
            Self::InvalidTerm => (Status::UNPROCESSABLE_ENTITY, "INVALID_TERM"),
            Self::UnknownTerm => (Status::UNPROCESSABLE_ENTITY, "UNKNOWN_TERM"),
            Self::DuplicateSeries => (Status::BAD_REQUEST, "SLUG_TAKEN"),
            Self::Duplicate => (Status::CONFLICT, "SLUG_TAKEN"),
            Self::AlreadySaved => (Status::BAD_REQUEST, "BAD_REQUEST"),
            Self::FavoriteChanged => (Status::CONFLICT, "FAVORITE_CHANGED"),
            Self::FavoriteMissing
            | Self::MessageMissing
            | Self::PeerMissing
            | Self::NotificationMissing
            | Self::FolderMissing
            | Self::Missing => (Status::NOT_FOUND, "NOT_FOUND"),
            Self::Denied => (Status::FORBIDDEN, "PERMISSION_DENIED"),
            Self::Disabled => (Status::FORBIDDEN, "ACCOUNT_DISABLED"),
            Self::ImageSize(Avatar) => (Status::PAYLOAD_TOO_LARGE, "AVATAR_TOO_LARGE"),
            Self::ImageSize(Cover) => (Status::PAYLOAD_TOO_LARGE, "COVER_TOO_LARGE"),
            Self::ImageType(Avatar) => (Status::UNSUPPORTED_MEDIA_TYPE, "AVATAR_TYPE"),
            Self::ImageType(Cover) => (Status::UNSUPPORTED_MEDIA_TYPE, "COVER_TYPE"),
            Self::ImageInvalid(Avatar) => (Status::BAD_REQUEST, "INVALID_AVATAR"),
            Self::ImageInvalid(Cover) => (Status::BAD_REQUEST, "INVALID_COVER"),
            Self::ImageMissing(Avatar) => (Status::UNPROCESSABLE_ENTITY, "AVATAR_UNAVAILABLE"),
            Self::ImageMissing(Cover) => (Status::UNPROCESSABLE_ENTITY, "COVER_UNAVAILABLE"),
            Self::MediaSize => (Status::PAYLOAD_TOO_LARGE, "REQUEST_ENTITY_TOO_LARGE"),
            Self::MediaType => (Status::BAD_REQUEST, "UPLOAD_EXT_REJECTED"),
            Self::MediaInvalid => (Status::BAD_REQUEST, "INVALID_MEDIA"),
            Self::MediaMagicMismatch => (Status::UNPROCESSABLE_ENTITY, "UPLOAD_MAGIC_MISMATCH"),
            Self::MediaSvgUnsafe => (Status::BAD_REQUEST, "UPLOAD_SVG_UNSAFE"),
            Self::MediaInUse => (Status::CONFLICT, "MEDIA_IN_USE"),
            Self::PathTraversal => (Status::BAD_REQUEST, "UPLOAD_PATH_TRAVERSAL"),
            Self::InvalidRole => (Status::BAD_REQUEST, "INVALID_ROLE"),
            Self::EmailTaken => (Status::BAD_REQUEST, "EMAIL_TAKEN"),
            Self::InvalidEmail | Self::InvalidLink | Self::InvalidProfile => {
                (Status::UNPROCESSABLE_ENTITY, "VALIDATION_FAILED")
            }
            Self::UserTaken => (Status::BAD_REQUEST, "USERNAME_TAKEN"),
            Self::SelfMessage => (Status::BAD_REQUEST, "SELF_MESSAGE"),
            Self::SelfChange => (Status::BAD_REQUEST, "SELF_CHANGE"),
            Self::SelfReset => (Status::BAD_REQUEST, "SELF_CHANGE"),
            Self::PasswordMismatch => (Status::BAD_REQUEST, "PASSWORD_MISMATCH"),
            Self::UserChanged => (Status::CONFLICT, "USER_CHANGED"),
            Self::TitleTaken => (Status::BAD_REQUEST, "TITLE_NAME_TAKEN"),
            Self::InvalidTitle => (Status::UNPROCESSABLE_ENTITY, "VALIDATION_FAILED"),
            Self::TitleChanged => (Status::CONFLICT, "TITLE_CHANGED"),
            Self::WrongPassword => (Status::BAD_REQUEST, "WRONG_PASSWORD"),
            Self::SamePassword => (Status::BAD_REQUEST, "PASSWORD_UNCHANGED"),
            Self::Weak => (Status::UNPROCESSABLE_ENTITY, "WEAK_PASSWORD"),
            Self::Unauthorized => (Status::UNAUTHORIZED, "LOGIN_REQUIRED"),
            Self::Credentials => (Status::UNAUTHORIZED, "INVALID_CREDENTIALS"),
            Self::Origin => (Status::FORBIDDEN, "ORIGIN_MISMATCH"),
            Self::Stale => (Status::CONFLICT, "POST_CHANGED"),
            Self::DraftChanged => (Status::CONFLICT, "DRAFT_CHANGED"),
            Self::Withdrawn => (Status::CONFLICT, "POST_WITHDRAWN"),
            Self::InvalidDraft => (Status::UNPROCESSABLE_ENTITY, "INVALID_DRAFT"),
            Self::InvalidSchedule => (Status::UNPROCESSABLE_ENTITY, "INVALID_SCHEDULE"),
            Self::InvalidBatch => (Status::BAD_REQUEST, "INVALID_SELECTION"),
            Self::InvalidAction => (Status::BAD_REQUEST, "INVALID_ACTION"),
            Self::IncompletePost => (Status::UNPROCESSABLE_ENTITY, "INCOMPLETE_POST"),
            Self::OriginalPostMissing => (Status::BAD_REQUEST, "ORIGINAL_POST_MISSING"),
            Self::NoCommentsSelected => (Status::UNPROCESSABLE_ENTITY, "NO_COMMENTS_SELECTED"),
            Self::ParentMissing => (Status::NOT_FOUND, "COMMENT_PARENT_NOT_FOUND"),
            Self::ParentWrongPost => (Status::UNPROCESSABLE_ENTITY, "COMMENT_PARENT_WRONG_POST"),
            Self::ReplyTooDeep => (Status::UNPROCESSABLE_ENTITY, "NESTED_REPLY_TOO_DEEP"),
            Self::ReportMissing => (Status::NOT_FOUND, "REPORT_NOT_FOUND"),
            Self::SelfReport => (Status::BAD_REQUEST, "SELF_REPORT"),
            Self::ReactionMissing => (Status::NOT_FOUND, "REACTION_NOT_FOUND"),
            Self::CommentMissing => (Status::NOT_FOUND, "COMMENT_NOT_FOUND"),
            Self::CommentChanged => (Status::CONFLICT, "COMMENT_CHANGED"),
            Self::CommentsDisabled => (Status::FORBIDDEN, "COMMENTS_DISABLED"),
            Self::PostClosed => (Status::FORBIDDEN, "COMMENT_POST_CLOSED"),
            Self::GuestsDisabled => (Status::FORBIDDEN, "COMMENT_GUEST_NOT_ALLOWED"),
            Self::NestingDisabled => (Status::UNPROCESSABLE_ENTITY, "COMMENT_NESTING_DISABLED"),
            Self::CommentLong => (Status::UNPROCESSABLE_ENTITY, "COMMENT_TOO_LONG"),
            Self::NameRequired => (Status::UNPROCESSABLE_ENTITY, "AUTHOR_NAME_REQUIRED"),
            Self::NameShort => (Status::UNPROCESSABLE_ENTITY, "AUTHOR_NAME_TOO_SHORT"),
            Self::CaptchaRequired => (Status::BAD_REQUEST, "CAPTCHA_REQUIRED"),
            Self::CaptchaExpired => (Status::BAD_REQUEST, "CAPTCHA_EXPIRED"),
            Self::CaptchaInvalid => (Status::BAD_REQUEST, "CAPTCHA_INVALID"),
            Self::CommentFrequent => (Status::TOO_MANY_REQUESTS, "TOO_FREQUENT_COMMENT"),
            Self::Busy => (Status::TOO_MANY_REQUESTS, "RATE_LIMITED"),
            Self::Internal => (Status::INTERNAL_SERVER_ERROR, "SERVER_ERROR"),
        }
    }

    fn message(self, l: Lang) -> &'static str {
        match self {
            Self::Account(issue) => issue.message(l),
            Self::SetupRequired => l.text(
                "请先安装站点。",
                "Set up the site first.",
                "セットアップが必要です。",
                "請先安裝站點。",
            ),
            Self::Installed => l.text(
                "站点已安装。",
                "Site already installed.",
                "セットアップ済みです。",
                "站點已安裝。",
            ),
            Self::InvalidSimilarLimit => l.text(
                "请填写一个 1 至 20 的整数作为推荐篇数。",
                "Set limit to one integer between 1 and 20.",
                "関連記事の件数は 1 から 20 までの整数で指定してください。",
                "請填寫一個 1 至 20 的整數作為推薦篇數。",
            ),
            Self::Invalid => l.text(
                "请检查必填字段和长度。",
                "Check the required fields and their lengths.",
                "必須項目と文字数を確認してください。",
                "請檢查必填欄位與長度。",
            ),
            Self::InvalidTerm => l.text(
                "请检查地址和名称。名称最多 80 个字符，不能使用尖括号。",
                "Check the slug and names. Use up to 80 characters per name and no angle brackets.",
                "スラッグと名前を確認してください。名前は80文字以内で、山括弧は使えません。",
                "請檢查網址和名稱。名稱最多 80 個字元，不能使用尖括號。",
            ),
            Self::UnknownTerm => l.text(
                "所选分类或标签已不存在，请重新选择后保存。",
                "A selected category or tag no longer exists. Check your selection and save again.",
                "選択したカテゴリーまたはタグが見つかりません。選択し直してください。",
                "所選分類或標籤已不存在，請重新選擇後儲存。",
            ),
            Self::DuplicateSeries => l.text("系列地址已存在。","This series slug is taken.","このシリーズのスラッグは使用中です。","系列網址已存在。"),
            Self::Duplicate => l.text(
                "这个地址已被占用，请换一个。",
                "Choose another slug. This one is taken.",
                "このスラッグは使用中です。",
                "這個網址已被使用，請換一個。",
            ),
            Self::AlreadySaved => l.text("已收藏此文章","Already saved","この記事は保存済みです","已收藏此文章"),
            Self::FavoriteMissing => l.text("收藏不存在","Favorite not found","お気に入りが見つかりません","收藏不存在"),
            Self::MessageMissing => l.text("消息不存在","Message not found","メッセージが見つかりません","訊息不存在"),
            Self::PeerMissing => l.text("用户不存在或无法接收私信","User unavailable","このユーザーには送信できません","使用者不存在或無法接收私訊"),
            Self::SelfMessage => l.text("不能给自己发送私信","You cannot message yourself","自分宛には送信できません","不能傳私訊給自己"),
            Self::NotificationMissing => l.text("通知不存在","Notification not found","通知が見つかりません","通知不存在"),
            Self::FavoriteChanged => l.text(
                "收藏已变更或不可用，请刷新收藏列表后重试。",
                "This favorite changed or is unavailable. Refresh your favorites and try again.",
                "お気に入りが変更されたか、利用できません。一覧を更新して再度お試しください。",
                "收藏已變更或無法使用，請重新整理收藏列表後再試。",
            ),
            Self::FolderMissing => l.text("收藏夹不存在","Folder not found","フォルダーが見つかりません","收藏夾不存在"),
            Self::Missing => l.text(
                "找不到这项内容。",
                "Content not found.",
                "コンテンツが見つかりません。",
                "找不到這項內容。",
            ),
            Self::Denied => l.text("你没有执行此操作的权限。","You do not have permission to do this.","この操作を行う権限がありません。","你沒有執行此操作的權限。"),
            Self::Disabled => l.text("账户已停用或被封禁，请联系站长。","This account is inactive or banned. Contact the site owner.","このアカウントは無効または利用停止中です。管理者にお問い合わせください。","帳號已停用或遭封鎖，請聯絡站長。"),
            Self::InvalidRole => l.text("请选择有效角色。","Choose a valid role.","有効な権限を選んでください。","請選擇有效角色。"),
            Self::EmailTaken => l.text("邮箱已被使用。","This email is taken.","このメールアドレスは使用中です。","電子郵件地址已有人使用。"),
            Self::InvalidEmail => l.text("请填写有效邮箱，已设置的邮箱不能清空。","Enter a valid email. An existing email cannot be removed.","有効なメールアドレスを入力してください。登録済みのアドレスは削除できません。","請填寫有效的電子郵件地址，已設定的地址不能清空。"),
            Self::InvalidLink => l.text("请检查链接。仅支持 HTTP、HTTPS 和站内媒体路径。","Check the links. Use HTTP, HTTPS or a local media path.","リンクを確認してください。HTTP、HTTPS、サイト内のメディアパスが使えます。","請檢查連結。僅支援 HTTP、HTTPS 和站內媒體路徑。"),
            Self::InvalidProfile => l.text("请检查资料长度，不能含有尖括号或控制字符。","Check field lengths and remove angle brackets and control characters.","文字数を確認し、山かっこと制御文字を削除してください。","請確認資料長度，並移除角括號與控制字元。"),
            Self::UserTaken => l.text("用户名已被使用。","This username is taken.","このユーザー名は使用中です。","使用者名稱已有人使用。"),
            Self::SelfChange => l.text("不能修改自己的角色或状态。","You cannot change your own role or status.","自分の権限や状態は変更できません。","不能變更自己的角色或狀態。"),
            Self::SelfReset => l.text("请在我的账户中修改自己的密码。","Change your own password in My account.","自分のパスワードはアカウント画面で変更してください。","請在我的帳號中變更自己的密碼。"),
            Self::PasswordMismatch => l.text("两次输入的密码不一致。","The passwords do not match.","入力したパスワードが一致しません。","兩次輸入的密碼不一致。"),
            Self::UserChanged => l.text("账户已更新，请刷新后重试。","This account changed. Refresh and try again.","アカウントが更新されました。再読み込みしてください。","帳號已更新，請重新整理後再試。"),
            Self::TitleTaken => l.text("已有称号使用了这个名称，请检查各语言的译名。","Another title uses this name. Check all translations.","別の称号に同じ名前があります。各言語の名前をご確認ください。","已有稱號使用了這個名稱，請檢查各語言的譯名。"),
            Self::InvalidTitle => l.text("请检查名称、颜色和长度。仅限纯文本，不能使用尖括号。","Check the name, color and lengths. Use plain text without angle brackets.","名前、色、長さをご確認ください。山括弧を含まないテキストのみ使用できます。","請檢查名稱、顏色和長度。僅限純文字，不能使用尖括號。"),
            Self::TitleChanged => l.text("称号或持有人已变更，请核对最新内容后再提交。","The title or its holders changed. Review the latest details before submitting.","称号または付与先が変更されました。最新の内容を確認してください。","稱號或持有人已變更，請核對最新內容後再提交。"),
            Self::WrongPassword => l.text("当前密码不正确。","The current password is incorrect.","現在のパスワードが違います。","目前密碼不正確。"),
            Self::SamePassword=>l.text("新密码不能与当前密码相同。","Choose a different password.","別のパスワードを指定してください。","新密碼不能與目前密碼相同。"),
            Self::Weak => l.text("新密码须为 12 至 256 个字符，且与原密码不同。","Use 12–256 characters and a different password.","新しいパスワードは現在と異なる12〜256文字にしてください。","新密碼須為 12 至 256 個字元，且與原密碼不同。"),
            Self::Unauthorized => l.text(
                "请重新登录。",
                "Please sign in again.",
                "再ログインしてください。",
                "請重新登入。",
            ),
            Self::Credentials => l.text(
                "用户名或密码不正确。",
                "Incorrect username or password.",
                "ユーザー名またはパスワードが違います。",
                "使用者名稱或密碼不正確。",
            ),
            Self::Origin => l.text(
                "请从站点的正式地址提交。",
                "Submit from the configured site origin.",
                "サイトの正式な URL を使用してください。",
                "請從網站正式網址送出。",
            ),
            Self::Stale => l.text(
                "文章已在别处更新。请保留你的修改，重新打开文章后再合并。",
                "The post changed elsewhere. Copy your edits and reopen it to merge them.",
                "記事が更新されました。変更をコピーしてから再度開いてください。",
                "文章已在別處更新。請保留修改，重新開啟後再合併。",
            ),
            Self::DraftChanged => l.text(
                "服务器上的草稿已变动。请先复制你的修改，再打开最新草稿核对。",
                "The draft changed elsewhere. Copy your edits before reopening the latest draft.",
                "下書きが変更されました。編集内容をコピーしてから最新の下書きを開いてください。",
                "伺服器上的草稿已變動。請先複製你的修改，再開啟最新草稿核對。",
            ),
            Self::Withdrawn => l.text(
                "文章已撤下。请在草稿箱重新发布，或将它移入回收站。",
                "This post is offline. Republish it from Drafts or move it to Trash.",
                "この記事は非公開です。下書きから再公開するか、ゴミ箱に移動してください。",
                "文章已撤下。請在草稿匣重新發佈，或將它移至回收站。",
            ),
            Self::InvalidDraft => l.text(
                "请填写有效的文章地址，并至少写下标题或正文。",
                "Enter a valid URL slug and a title or some text.",
                "有効なスラッグと、タイトルか本文を入力してください。",
                "請填寫有效的文章網址，並至少寫下標題或內文。",
            ),
            Self::InvalidSchedule => l.text(
                "请选择将来的 UTC 日期和时间。若要现在公开，请使用「立即发布」。",
                "Choose a future UTC date and time. To publish immediately, use Publish now.",
                "UTC の未来の日時を選んでください。今すぐ公開する場合は「今すぐ公開」を選んでください。",
                "請選擇未來的 UTC 日期與時間。若要現在公開，請選擇「立即發佈」。",
            ),
            Self::InvalidBatch => l.text("请选择 1 至 100 篇文章，并检查分类或标签。","Select 1–100 posts and check the category or tags.","記事を1〜100件選択し、カテゴリーまたはタグを確認してください。","請選擇 1 至 100 篇文章，並檢查分類或標籤。"),
            Self::InvalidAction => l.text("请选择有效的批量操作。","Choose a valid batch action.","有効な一括操作を選択してください。","請選擇有效的批次操作。"),
            Self::IncompletePost => l.text("发布前请补全所选草稿的标题和正文。","Complete each selected draft’s title and body before publishing.","公開前に選択した下書きのタイトルと本文を入力してください。","發佈前請補齊所選草稿的標題和內文。"),
            Self::ImageSize(_) => l.text("图片文件不能超过 10 MiB。","Choose an image of 10 MiB or less.","10 MiB 以下の画像を選択してください。","圖片檔案不能超過 10 MiB。"),
            Self::ImageType(_) => l.text("请使用扩展名和格式一致的 JPEG、PNG、GIF 或 WebP 图片。","Choose a JPEG, PNG, GIF or WebP image with a matching extension.","拡張子と形式が一致する JPEG、PNG、GIF、WebP を選択してください。","請使用副檔名與格式相符的 JPEG、PNG、GIF 或 WebP 圖片。"),
            Self::ImageInvalid(_) => l.text("图片损坏或过大。每边最多 4096 像素，总计最多 1200 万像素。","Image unreadable or too large. Use at most 4096 px per side and 12 megapixels in total.","画像を読み込めないか、サイズが大きすぎます。各辺4096ピクセル以内、合計1200万画素以内にしてください。","圖片損毀或過大。每邊最多 4096 像素，總計最多 1200 萬像素。"),
            Self::ImageMissing(Cover) => l.text("此封面不可用，请重新上传。","This cover is unavailable. Upload it again.","このカバーは使用できません。再度アップロードしてください。","此封面無法使用，請重新上傳。"),
            Self::ImageMissing(Avatar) => l.text("此头像不可用，请重新上传。","This avatar is unavailable. Upload it again.","この画像は利用できません。もう一度アップロードしてください。","此頭像無法使用，請重新上傳。"),
            Self::MediaSize => l.text("文件超过媒体库大小上限。","The file exceeds the media size limit.","ファイルがメディアの上限を超えています。","檔案超過媒體大小上限。"),
            Self::MediaType => l.text("不支持此文件类型。","This file type is not supported.","このファイル形式には対応していません。","不支援此檔案類型。"),
            Self::MediaInvalid => l.text("媒体文件无效。","The media file is invalid.","メディアファイルが無効です。","媒體檔案無效。"),
            Self::MediaMagicMismatch => l.text("文件内容与扩展名不匹配。","The file content does not match its extension.","ファイル内容と拡張子が一致しません。","檔案內容與副檔名不相符。"),
            Self::MediaSvgUnsafe => l.text("SVG 含有不安全内容。","The SVG contains unsafe content.","SVG に安全でない内容があります。","SVG 含有不安全內容。"),
            Self::MediaInUse => l.text("媒体仍在使用中，请先解除引用。","Remove the reference before deleting this media file.","このファイルへの参照を解除してから削除してください。","媒體仍在使用中，請先解除引用。"),
            Self::PathTraversal => l.text("非法文件路径。","The file path is invalid.","ファイルパスが無効です。","檔案路徑無效。"),
            Self::OriginalPostMissing => l.text(
                "原文章不在站内。请先恢复原文。若原文已永久删除，评论无法恢复。",
                "Restore the original post first. A comment cannot return to a permanently deleted post.",
                "元の記事を先に復元してください。完全に削除された記事のコメントは復元できません。",
                "請先復原原文。若原文已永久刪除，評論無法復原。"),
            Self::NoCommentsSelected => l.text("请先勾选评论。","Select comments first.","コメントを選択してください。","請先勾選評論。"),
            Self::ParentMissing => l.text(
                "要回复的评论不存在。","The comment you want to reply to was not found.",
                "返信先のコメントが見つかりません。","找不到要回覆的評論。"),
            Self::ParentWrongPost => l.text(
                "要回复的评论属于另一篇文章。","That comment belongs to another post.",
                "返信先のコメントは別の記事にあります。","要回覆的評論屬於另一篇文章。"),
            Self::ReplyTooDeep => l.text(
                "请直接回复主评论。","Reply directly to the original comment.",
                "元のコメントに直接返信してください。","請直接回覆主評論。"),
            Self::ReportMissing => l.text("举报记录不存在。","Report not found.","通報が見つかりません。","找不到檢舉紀錄。"),
            Self::SelfReport => l.text("不能举报自己的评论。","You cannot report your own comment.","自分のコメントは通報できません。","不能檢舉自己的評論。"),
            Self::ReactionMissing => l.text(
                "未找到对应的表情反应", "Reaction not found.", "リアクションが見つかりません。", "找不到對應的表情反應。",
            ),
            Self::CommentMissing => l.text("评论不存在。","Comment not found.","コメントが見つかりません。","評論不存在。"),
            Self::CommentChanged => l.text(
                "评论或账号已变化，请刷新列表后重试。",
                "The comment or account changed. Refresh the list and try again.",
                "コメントまたはアカウントが変わりました。一覧を更新して再度お試しください。",
                "評論或帳號已變更，請重新整理列表後再試。"),
            Self::CommentsDisabled => l.text("站点已关闭评论。","Comments are disabled on this site.","サイトのコメントは停止中です。","網站已關閉評論。"),
            Self::PostClosed => l.text("本文已关闭评论。","Comments are closed on this post.","この記事のコメントは締め切りました。","本文已關閉評論。"),
            Self::GuestsDisabled => l.text("请登录后评论。","Sign in to comment.","ログインしてコメントしてください。","請登入後評論。"),
            Self::NestingDisabled => l.text("回复已关闭，请直接评论。","Replies are closed. Comment on the post instead.","返信は停止中です。記事にコメントしてください。","回覆已關閉，請直接評論。"),
            Self::CommentLong => l.text("评论超过字数限制。","The comment is too long.","コメントが長すぎます。","評論超過字數限制。"),
            Self::NameRequired => l.text("请填写昵称。","Enter your display name.","表示名を入力してください。","請填寫暱稱。"),
            Self::NameShort => l.text("昵称至少两个字。","Use at least two characters for your name.","表示名は2文字以上必要です。","暱稱至少兩個字。"),
            Self::CaptchaRequired => l.text("请输入图片中的验证码。","Enter the code in the image.","画像の文字を入力してください。","請輸入圖片中的驗證碼。"),
            Self::CaptchaExpired => l.text("验证码已失效，请刷新后重试。","The code expired. Refresh and try again.","期限切れです。更新してやり直してください。","驗證碼已失效，請重新整理後重試。"),
            Self::CaptchaInvalid => l.text("验证码错误，请刷新后重试。","Incorrect code. Refresh and try again.","文字が違います。更新してやり直してください。","驗證碼錯誤，請重新整理後重試。"),
            Self::CommentFrequent => l.text(
                "同一篇文章每 30 秒可评论一次，请稍后再试。",
                "Wait 30 seconds between comments on the same post.",
                "同じ記事へのコメントは30秒以上空けてください。",
                "同一篇文章每 30 秒可評論一次，請稍後再試。",
            ),
            Self::Busy => l.text(
                "请求过多，请稍后重试。",
                "Too many requests. Try again shortly.",
                "しばらくしてから再試行してください。",
                "請稍後再試。",
            ),
            Self::Internal => l.text(
                "暂时无法完成，请重试。",
                "Could not complete this request. Please retry.",
                "処理できません。再試行してください。",
                "暫時無法完成，請重試。",
            ),
        }
    }
}

impl From<anyhow::Error> for Failure {
    fn from(error: anyhow::Error) -> Self {
        use rosetta_database::TitleError;
        if let Some(e) = error.downcast_ref::<TitleError>() {
            return match e {
                TitleError::Taken => Self::TitleTaken,
                TitleError::Invalid => Self::InvalidTitle,
                TitleError::Stale => Self::TitleChanged,
                TitleError::Missing => Self::Missing,
            };
        }
        if error.is::<rosetta_database::UnknownTerm>() {
            return Self::UnknownTerm;
        }
        if error.is::<rosetta_database::OriginalPostMissing>() {
            return Self::OriginalPostMissing;
        }
        if error.is::<rosetta_database::SlugOccupied>() {
            return Self::Duplicate;
        }
        tracing::error!(%error, "operation failed");
        Self::Internal
    }
}

impl Failure {
    fn response_in(self, lang: Lang) -> Response {
        let (status, code) = self.details();
        (
            status,
            Extension(self),
            Json(json!({"success":false,"error_code":code,"message":self.message(lang)})),
        )
            .into_response()
    }
}

impl IntoResponse for Failure {
    fn into_response(self) -> Response {
        self.response_in(Lang::Zh)
    }
}

#[derive(Serialize)]
struct Success<T> {
    success: bool,
    data: T,
}

fn ok<T: Serialize>(data: T) -> Json<Success<T>> {
    Json(Success {
        success: true,
        data,
    })
}

fn redirect(lang: Lang, path: &str) -> Response {
    Redirect::to(&lang.path(path)).into_response()
}

async fn root(
    State(s): State<App>,
    Extension(lang): Extension<Lang>,
    headers: HeaderMap,
) -> Response {
    let wants_json = headers
        .get(header::ACCEPT)
        .and_then(|value| value.to_str().ok())
        .is_some_and(|value| {
            value.split(',').any(|item| {
                let mut parts = item.split(';').map(str::trim);
                parts
                    .next()
                    .is_some_and(|mime| mime.eq_ignore_ascii_case("application/json"))
                    && !parts.any(|p| {
                        p.strip_prefix("q=")
                            .is_some_and(|q| q.parse::<f32>().unwrap_or(0.0) <= 0.0)
                    })
            })
        });
    let mut reply = if wants_json {
        Json(json!({
            "name": s.site.get().map_or("Rosetta", String::as_str),
            "version": env!("CARGO_PKG_VERSION"),
            "docs": null,
            "health": "/api/v1/system/health",
            "api": "/api",
        }))
        .into_response()
    } else {
        recommended::home(State(s), Extension(lang), headers).await
    };
    reply
        .headers_mut()
        .append(header::VARY, HeaderValue::from_static("Accept"));
    reply
}

fn router(lang: Lang) -> Router<App> {
    use accounts as a;
    use articles as p;
    let mut routes = calendar::routes(lang)
        .merge(revisions::routes(lang))
        .merge(schedule::routes(lang))
        .merge(users::routes(lang))
        .merge(media::routes(lang))
        .merge(gallery::routes(lang))
        .merge(activities::routes(lang))
        .merge(voting::routes(lang))
        .merge(themes::routes(lang))
        .merge(webhooks::routes(lang))
        .merge(plugins::routes(lang))
        .merge(announcements::routes(lang))
        .merge(search_placeholders::routes(lang))
        .merge(pages::routes(lang))
        .merge(content_types::routes(lang))
        .merge(sponsors::routes(lang))
        .merge(friend_links::routes(lang))
        .merge(guestbook::routes(lang))
        .merge(navigation::routes(lang))
        .merge(hero::routes(lang))
        .merge(import_export::routes(lang))
        .merge(shortcodes::routes(lang))
        .merge(monitoring::routes(lang))
        .merge(docs::routes(lang))
        .merge(admin_tools::routes(lang))
        .merge(audit_logs::routes(lang))
        .merge(performance::routes(lang))
        .merge(batch::routes(lang))
        .merge(trash::routes(lang))
        .merge(drafts::routes(lang));
    for kind in Kind::ALL {
        routes = routes.merge(terms::routes(lang, kind));
    }
    routes = routes.merge(series::routes(lang));
    routes
        .route(&lang.path("/"), get(root))
        .route(&lang.path("/posts"), get(public::index))
        .route(&lang.path("/posts/hot"), get(hot::page))
        .route(&lang.path(rosetta_web::HOT_ARTICLE), get(hot::article))
        .route(&lang.path("/posts/id/{post_id}"), get(by_id::page))
        .route(&lang.path("/posts/{slug}"), get(public::detail))
        .route(&lang.path("/setup"), get(oobe::page).post(a::install_form))
        .route(&lang.path("/setup/preflight"), post(oobe::preview))
        .route(&lang.path("/setup/reset"), post(oobe::discard))
        .route(&lang.path("/login"), get(a::login).post(a::login_form))
        .route(
            &lang.path("/account/history"),
            get(history::page).post(history::clear_form),
        )
        .route(&lang.path("/account/posts"), get(my_posts::page))
        .route(
            &lang.path(rosetta_web::MESSAGES),
            get(messages::page).post(messages::submit),
        )
        .route(
            &lang.path(rosetta_web::NOTIFICATIONS),
            get(notifications::page).post(notifications::submit),
        )
        .route(
            &lang.path("/account/comments"),
            get(comments::page).post(comments::submit),
        )
        .route(
            &lang.path("/account/comments/delete"),
            post(comments::delete_form),
        )
        .route(
            &lang.path("/comments/{slug}"),
            get(comments::discussion).post(comments::guest_submit),
        )
        .route(
            &lang.path("/comments/{slug}/settings"),
            post(comments::settings::submit),
        )
        .route(
            &lang.path("/comments/{slug}/all"),
            get(comments::tree::page),
        )
        .route(
            &lang.path("/comments/{slug}/reactions"),
            post(comments::reactions::submit),
        )
        .route(
            &lang.path("/comments/{slug}/report"),
            post(comments::reports::submit),
        )
        .route(
            &lang.path("/comments/{slug}/like"),
            post(comments::likes::submit),
        )
        .route(
            &lang.path("/account/likes"),
            get(likes::page).post(likes::submit),
        )
        .route(
            &lang.path("/account/favorites"),
            get(favorites::page).post(favorites::submit),
        )
        .route(&lang.path("/account/favorites/edit"), post(favorites::edit))
        .route(
            &lang.path("/account/favorites/folders"),
            post(favorites::manage),
        )
        .route(&lang.path("/logout"), post(a::logout_form))
        .route(&lang.path("/admin"), get(p::dashboard))
        .merge(moderation::routes(lang))
        .route(
            &lang.path("/admin/posts/new"),
            get(p::new_post).post(p::create_form),
        )
        .route(
            &lang.path("/admin/posts/{slug}/edit"),
            get(p::edit_post).post(p::update_form),
        )
        .layer(Extension(lang))
}

pub async fn app(db: Database, origin: &str) -> anyhow::Result<Router> {
    app_with_review(db, origin, rosetta_database::Review::Automatic).await
}

pub async fn app_with_review(
    db: Database,
    origin: &str,
    review: rosetta_database::Review,
) -> anyhow::Result<Router> {
    app_with_comment_policy(
        db,
        origin,
        CommentPolicy {
            review,
            ..Default::default()
        },
    )
    .await
}

pub async fn app_with_comment_policy(
    db: Database,
    origin: &str,
    policy: CommentPolicy,
) -> anyhow::Result<Router> {
    ensure!(
        (2..=3000).contains(&policy.max_length),
        "comment limit must be 2 to 3000"
    );
    build_app(db, origin, tokio::sync::broadcast::channel(256).0, policy).await
}

pub async fn app_with_events(
    db: Database,
    origin: &str,
    events: tokio::sync::broadcast::Sender<PostEvent>,
) -> anyhow::Result<Router> {
    build_app(db, origin, events, CommentPolicy::default()).await
}

/// Normalize the public origin before opening a database or building routes.
pub fn site_origin(origin: &str) -> anyhow::Result<String> {
    let url = Url::parse(origin)?;
    ensure!(
        matches!(url.scheme(), "http" | "https")
            && url.has_host()
            && url.username().is_empty()
            && url.password().is_none()
            && url.path() == "/"
            && url.query().is_none()
            && url.fragment().is_none(),
        "ROSETTA_SITE_URL must be an HTTP(S) origin without credentials or a path"
    );
    Ok(url.origin().ascii_serialization())
}

async fn build_app(
    db: Database,
    origin: &str,
    events: tokio::sync::broadcast::Sender<PostEvent>,
    policy: CommentPolicy,
) -> anyhow::Result<Router> {
    let base = site_origin(origin)?;
    let site = OnceLock::new();
    if let Some(name) = db.site_name().await? {
        let _ = site.set(name);
    }
    let mut service = Service::new(db, base, site, events);
    service.comment_policy = policy;
    if service.site.get().is_some() {
        service
            .seo_config
            .read(&service.db)
            .await
            .map_err(|_| anyhow::anyhow!("cannot load site settings"))?;
    }
    service.shortcodes = shortcodes::Registry::load(&service.db).await?.into();
    let state = Arc::new(service);
    schedule::start(&state).await;
    trash::start_retention(&state);
    pages::start_retention(&state);
    let mut routes = Router::new()
        .route(
            "/api/v1/system/health",
            get(|| async { ok(json!({"status":"ok"})) }),
        )
        .route("/api/v1/system/ready", get(monitoring::ready))
        .route(
            "/api/v1/setup",
            get(accounts::status).post(accounts::install),
        )
        .route("/api/v1/auth/login", post(accounts::sign_in))
        .route("/api/v1/auth/logout", post(accounts::sign_out))
        .route("/api/v1/preview", post(articles::preview))
        .route("/api/blog/site-stats", get(site_stats::legacy))
        .route("/api/v1/site-stats", get(site_stats::fetch))
        .route("/api/blog/posts", get(articles::list))
        .route("/api/blog/posts/hot", get(hot::fetch))
        .route("/api/blog/posts/slug/hot", get(hot::legacy_article))
        .route("/api/v1/hot-posts", get(hot::fetch))
        .route("/api/ranking/posts", get(hot::ranking))
        .route("/api/v1/ranking/posts", get(hot::ranking))
        .route("/api/blog/posts/recommended", get(recommended::fetch))
        .route(
            "/api/blog/posts/slug/recommended",
            get(recommended::legacy_article),
        )
        .route("/api/v1/recommended-posts", get(recommended::fetch))
        .route("/api/blog/posts/id/{post_id}", get(by_id::fetch))
        // The literal id prefix would otherwise claim this POST and return 405.
        .route(
            "/api/blog/posts/id/view",
            get(by_id::fetch).post(history::record),
        )
        .route(
            "/api/blog/posts/id/like",
            get(by_id::fetch).post(likes::toggle),
        )
        .route("/api/blog/posts/{slug}/like", post(likes::toggle))
        .route("/api/v1/posts/{slug}/like", post(likes::toggle))
        .nest("/api/favorites", favorites::routes())
        .nest("/api/v1/favorites", favorites::routes())
        .nest("/api/messages", messages::routes())
        .nest("/api/v1/messages", messages::routes())
        .nest("/api/notifications", notifications::routes())
        .nest("/api/v1/notifications", notifications::routes())
        .route("/api/blog/users/me/posts", get(my_posts::list))
        .route("/api/v1/users/me/posts", get(my_posts::list))
        .route("/api/blog/users/me/likes", get(likes::list))
        .route("/api/v1/users/me/likes", get(likes::list))
        .route("/api/blog/posts/{slug}/view", post(history::record))
        .route("/api/v1/posts/{slug}/view", post(history::record))
        .route(
            "/api/blog/users/me/history",
            get(history::list).delete(history::clear),
        )
        .route(
            "/api/v1/users/me/history",
            get(history::list).delete(history::clear),
        )
        .route("/api/blog/posts/{slug}", get(public::fetch))
        .route("/api/blog/posts/{slug}/adjacent", get(public::adjacent))
        .route("/api/v1/posts/{slug}/adjacent", get(public::adjacent))
        .route("/api/blog/posts/{slug}/similar", get(similar::fetch))
        .route("/api/v1/posts/{slug}/similar", get(similar::fetch))
        .route("/api/v1/posts", get(articles::list).post(articles::create))
        .route(
            "/api/v1/posts/{slug}",
            get(public::fetch)
                .put(articles::update)
                .delete(trash::remove),
        )
        .route("/rss.xml", get(public::rss))
        .route("/api/blog/rss", get(public::rss))
        .route("/sitemap.xml", get(public::sitemap))
        .route("/api/blog/sitemap.xml", get(public::sitemap))
        .route("/api/config", get(settings::public))
        .route("/api/config/full", get(settings::full))
        .route("/api/admin/settings", post(settings::update))
        .route(
            "/api/seo/config",
            get(seo::config::get).put(seo::config::update),
        )
        .route("/api/seo/robots.txt", get(seo::config::robots))
        .route("/api/settings", get(seo::config::all_settings))
        .route("/api/settings/public", get(seo::config::public_settings))
        .route(
            "/api/settings/{group}",
            get(seo::config::group).patch(seo::config::patch),
        )
        .route("/api/seo/sitemap.xml", get(public::seo_sitemap))
        .route("/api/seo/sitemap/generate", post(seo::refresh))
        .route(
            "/api/seo/open-graph/{resource_type}/{resource_id}",
            get(seo::metadata::open_graph),
        )
        .route(
            "/api/seo/schema/{resource_type}/{resource_id}",
            get(seo::metadata::schema),
        )
        .merge(activities::api())
        .merge(pages::api())
        .merge(content_types::api())
        .merge(voting::api())
        .merge(themes::api())
        .merge(webhooks::api())
        .merge(plugins::api())
        .merge(announcements::api())
        .merge(search_placeholders::api())
        .merge(sponsors::api())
        .merge(friend_links::api())
        .merge(guestbook::api())
        .merge(navigation::api())
        .merge(hero::api())
        .merge(import_export::api())
        .merge(shortcodes::api())
        .merge(monitoring::api())
        .merge(docs::api())
        .merge(admin_small::api())
        .merge(bing::api())
        .merge(translate::api())
        .merge(migration_sample::api())
        .merge(admin_tools::api())
        .merge(audit_logs::api())
        .merge(performance::api())
        .route(
            "/og-default.png",
            get(|| assets::get_asset(Path("rosetta.png".into()))),
        )
        .route("/api/seo/scores", get(seo::scores))
        .route("/api/seo/sitemap-check", get(seo::sitemap_check))
        .route("/sitemap-pages.xml", get(public::sitemap_pages))
        .route("/api/blog/sitemap-pages.xml", get(public::sitemap_pages))
        .route("/sitemap-posts.xml", get(public::sitemap_posts))
        .route("/api/blog/sitemap-posts.xml", get(public::sitemap_posts))
        .route("/sitemap-taxonomies.xml", get(public::sitemap_taxonomies))
        .route(
            "/api/blog/sitemap-taxonomies.xml",
            get(public::sitemap_taxonomies),
        )
        .route("/robots.txt", get(seo::config::robots))
        .route("/assets/{name}", get(assets::get_asset))
        .route(
            &format!("{}/{{name}}", rosetta_web::ASSET_PATH),
            get(assets::get_asset),
        )
        .merge(oobe::api())
        .merge(revisions::api())
        .merge(schedule::api())
        .merge(users::api())
        .merge(media::api())
        .merge(gallery::api())
        .merge(batch::api())
        .merge(trash::api())
        .merge(drafts::api())
        .merge(calendar::api())
        .merge(series::api())
        .merge(comments::api())
        .nest("/api/admin/comments", moderation::api())
        .nest("/api/v1/admin/comments", moderation::api())
        .fallback(public::missing);
    for kind in Kind::ALL {
        routes = routes.merge(terms::api(kind));
    }
    for lang in Lang::ALL {
        routes = routes.merge(router(lang));
    }
    Ok(routes
        .layer(DefaultBodyLimit::max(3 * 1024 * 1024))
        .layer(middleware::from_fn_with_state(state.clone(), guard))
        .layer(CompressionLayer::new().gzip(true))
        .with_state(state))
}

fn localized_path(path: &str) -> (Lang, &str) {
    for (prefix, lang) in [
        ("/en", Lang::En),
        ("/ja", Lang::Ja),
        ("/zh_Hant", Lang::Hant),
    ] {
        if path == prefix {
            return (lang, "/");
        }
        if let Some(rest) = path.strip_prefix(prefix).filter(|s| s.starts_with('/')) {
            return (lang, rest);
        }
    }
    (Lang::Zh, path)
}

async fn guard(State(s): State<App>, mut req: Request, next: Next) -> Response {
    let started = Instant::now();
    let path = req.uri().path();
    // Keep the route pattern only. Dynamic segments may contain private values.
    let metric_path = req
        .extensions()
        .get::<axum::extract::MatchedPath>()
        .cloned();
    let metric_method = req.method().clone();
    let (lang, neutral) = localized_path(path);
    let api = path.starts_with("/api/");
    let write = !matches!(*req.method(), Method::GET | Method::HEAD);
    let allowed = path.starts_with("/assets/")
        || matches!(neutral, "/setup" | "/setup/preflight" | "/setup/reset")
        || (path.starts_with("/api/oobe/") && metric_path.is_some())
        || matches!(
            path,
            "/api/v1/setup"
                | "/api/v1/system/health"
                | "/api/v1/system/ready"
                | "/api/monitoring/health"
        );
    let mut reply = if write
        && req
            .headers()
            .get(header::ORIGIN)
            .and_then(|v| v.to_str().ok())
            != Some(&s.base)
    {
        Failure::Origin.response_in(if api {
            users::language(req.headers())
        } else {
            lang
        })
    } else if !allowed && s.site.get().is_none() {
        if api {
            Failure::SetupRequired.into_response()
        } else {
            redirect(lang, "/setup")
        }
    } else if neutral == "/admin"
        || neutral.starts_with("/admin/")
        || neutral == "/account"
        || neutral.starts_with("/account/")
    {
        match s.current(req.headers()).await {
            Err(Failure::Unauthorized) => redirect(lang, "/login"),
            Err(e) => e.into_response(),
            Ok(user) if neutral.starts_with("/admin") && !user.role.staff() => {
                redirect(lang, "/account")
            }
            Ok(user) => {
                req.extensions_mut().insert(user);
                next.run(req).await
            }
        }
    } else {
        next.run(req).await
    };
    if !api
        && reply.status() == Status::FORBIDDEN
        && let Some(error) = reply.extensions().get::<Failure>()
    {
        reply = (
            Status::FORBIDDEN,
            Html(s.page(lang).access_notice(error.message(lang))),
        )
            .into_response();
    }
    // Normalize framework rejections, including malformed JSON and invalid query types.
    if api
        && reply.status().is_client_error()
        && !reply
            .headers()
            .get(header::CONTENT_TYPE)
            .is_some_and(|v| v.as_bytes().starts_with(b"application/json"))
    {
        let status = reply.status();
        reply = Failure::Invalid.into_response();
        *reply.status_mut() = status;
    }
    let duration_ms = u64::try_from(started.elapsed().as_millis()).unwrap_or(u64::MAX);
    s.performance.record(
        metric_path.as_ref().map_or("(unmatched)", |p| p.as_str()),
        metric_method.as_str(),
        reply.status().as_u16(),
        duration_ms,
    );
    let h = reply.headers_mut();
    h.entry(header::CACHE_CONTROL)
        .or_insert(HeaderValue::from_static("no-store, private"));
    h.insert(
        header::X_CONTENT_TYPE_OPTIONS,
        HeaderValue::from_static("nosniff"),
    );
    h.insert(
        header::REFERRER_POLICY,
        HeaderValue::from_static("strict-origin-when-cross-origin"),
    );
    h.insert(header::X_FRAME_OPTIONS, HeaderValue::from_static("DENY"));
    h.insert(header::CONTENT_SECURITY_POLICY, HeaderValue::from_static(
        "default-src 'self'; script-src 'self' 'wasm-unsafe-eval'; img-src 'self' https:; object-src 'none'; base-uri 'none'; frame-ancestors 'none'; form-action 'self'"));
    reply
}

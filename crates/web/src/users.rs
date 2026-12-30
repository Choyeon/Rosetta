//! Account and access management use native controls even without WASM.
use super::*;
use ProfileImage::{Avatar, Cover};
use admin::{alert, management_nav};
use rosetta_database::{ProfileImage, Role, SavedImages, User, UserProfile};

pub(super) fn directory(l: Lang) -> &'static str {
    l.text("用户管理", "Users", "ユーザー管理", "使用者管理")
}

pub(super) fn account(l: Lang) -> &'static str {
    l.text("我的账户", "My account", "アカウント", "我的帳號")
}

fn label(l: Lang, role: Role) -> &'static str {
    match role {
        Role::Subscriber => l.text("订阅者", "Subscriber", "購読者", "訂閱者"),
        Role::Contributor => l.text("投稿者", "Contributor", "寄稿者", "投稿者"),
        Role::Author => l.text("作者", "Author", "投稿者", "作者"),
        Role::Editor => l.text("编辑", "Editor", "編集者", "編輯"),
        Role::Admin => l.text("管理员", "Administrator", "管理者", "管理員"),
        Role::SuperAdmin => l.text(
            "超级管理员",
            "Super administrator",
            "特権管理者",
            "超級管理員",
        ),
    }
}

fn fields(l: Lang, role: Role, active: bool) -> impl IntoView {
    let roles = Role::ASSIGNABLE
        .into_iter()
        .map(|r| {
            view! {
                <option value=r.key() selected=r==role>{label(l,r)}</option>
            }
        })
        .collect_view();
    view! {
        <label>{l.text("角色","Role","権限","角色")}<select name="role">{roles}</select></label>
        <label>{l.text("账户状态","Account status","アカウントの状態","帳號狀態")}
            <select name="is_active">
                <option value="true" selected=active>{l.text("已激活","Active","有効","已啟用")}</option>
                <option value="false" selected=!active>{l.text("已停用","Inactive","無効","已停用")}</option>
            </select>
        </label>
        <p class="muted">{l.text(
            "只有管理员能进入后台。管理员可以管理自己的文章、全站分类和标签，也能通过旧版管理接口批量更改他人的文章。只有站长能管理账户。",
            "Only administrators can enter the dashboard. They manage their own posts and site-wide categories and tags. The legacy bulk management API also lets them change other users’ posts. Only the site owner can manage accounts.",
            "管理画面に入れるのは管理者のみです。自分の記事とサイト全体のカテゴリーやタグを管理でき、旧一括操作 API では他の人の記事も変更できます。アカウントの管理はサイト所有者に限られます。",
            "只有管理員能進入後台。管理員可以管理自己的文章、全站分類和標籤，也能透過舊版管理介面批次變更他人的文章。只有站長能管理帳號。"
        )}</p>
    }
}

fn new_password(l: Lang) -> impl IntoView {
    view! {
        <label>{l.text("新密码","New password","新しいパスワード","新密碼")}
            <input type="password" name="new_password" autocomplete="new-password" required minlength="12" maxlength="256"/>
            <small>{l.text("12 至 256 个字符","12 to 256 characters","12〜256文字","12 至 256 個字元")}</small>
        </label>
    }
}

pub struct Directory<'a> {
    pub path: String,
    pub search: &'a str,
    pub role: &'a str,
    pub status: &'a str,
    pub flags: Vec<(&'static str, bool)>,
    pub page: u32,
    pub page_size: u32,
    pub total: i64,
}

fn filters(l: Lang, q: &Directory<'_>) -> impl IntoView {
    let role = match q.role {
        "staff" => "admin",
        "superuser" => "super_admin",
        other => other,
    };
    let roles = [
        Role::SuperAdmin,
        Role::Admin,
        Role::Editor,
        Role::Author,
        Role::Contributor,
        Role::Subscriber,
    ]
    .into_iter()
    .map(|r| {
        view! {
            <option value=r.key() selected=r.key()==role>{label(l,r)}</option>
        }
    })
    .collect_view();
    let mut sizes = vec![10, 20, 50, 100];
    if !sizes.contains(&q.page_size) {
        sizes.push(q.page_size);
        sizes.sort_unstable();
    }
    let sizes = sizes
        .into_iter()
        .map(|size| {
            view! {
                <option value=size selected=size==q.page_size>{size}</option>
            }
        })
        .collect_view();
    let flags = q
        .flags
        .iter()
        .map(|&(name, value)| {
            let label = match name {
                "is_staff" => l.text("后台权限", "Dashboard access", "管理画面の権限", "後台權限"),
                "is_superuser" => self::label(l, Role::SuperAdmin),
                "is_active" => l.text("已激活", "Active", "有効", "已啟用"),
                _ => l.text("已封禁", "Banned", "利用停止", "已封鎖"),
            };
            let state = if value {
                l.text("是", "Yes", "はい", "是")
            } else {
                l.text("否", "No", "いいえ", "否")
            };
            view! {
                <input type="hidden" name=name value=value.to_string()/>
                <span class="meta">{label}" · "{state}</span>
            }
        })
        .collect_view();
    view! {
        <p class="muted search-hint">{l.text("可搜索用户名、昵称、邮箱、QQ 或 GitHub。","Search by username, nickname, email, QQ or GitHub.","ユーザー名、ニックネーム、メールアドレス、QQ、GitHub で検索できます。","可搜尋使用者名稱、暱稱、電子郵件、QQ 或 GitHub。")}</p>
        <form class="user-filters" method="get" action=l.path("/admin/users") role="search">
            <label>{l.text("搜索用户","Search users","ユーザーを検索","搜尋使用者")}
                <input type="search" name="search" value=q.search maxlength="256" autocomplete="off"/>
            </label>
            <label>{l.text("角色","Role","権限","角色")}
                <select name="role">
                    <option value="all">{l.text("全部角色","All roles","すべての権限","全部角色")}</option>
                    <option value="normal" selected=q.role=="normal">{l.text("非管理员","Non-admins","管理者以外","非管理員")}</option>
                    {roles}
                </select>
            </label>
            <label>{l.text("状态","Status","状態","狀態")}
                <select name="status">
                    <option value="all">{l.text("全部状态","All statuses","すべての状態","全部狀態")}</option>
                    <option value="active" selected=q.status=="active">{l.text("已激活","Active","有効","已啟用")}</option>
                    <option value="inactive" selected=q.status=="inactive">{l.text("已停用","Inactive","無効","已停用")}</option>
                    <option value="banned" selected=q.status=="banned">{l.text("已封禁","Banned","利用停止","已封鎖")}</option>
                </select>
            </label>
            <label>{l.text("每页","Per page","表示件数","每頁")}
                <select name="page_size">{sizes}</select>
            </label>
            <button class="primary">{l.text("筛选","Filter","絞り込む","篩選")}</button>
            <a class="secondary" href=l.path("/admin/users")>{l.text("清除","Clear","クリア","清除")}</a>
            {flags}
        </form>
    }
}

fn reset_label(l: Lang) -> &'static str {
    l.text(
        "重置密码",
        "Reset password",
        "パスワードをリセット",
        "重設密碼",
    )
}

fn reset_password(l: Lang, user: &User, error: Option<&str>) -> impl IntoView {
    let action = reset_label(l);
    view! {
        <details class="sheet reset-user" open=error.is_some()>
            <summary>{action}</summary>
            <form id="reset-password" method="post" action=l.path(&format!("/admin/users/{}/reset-password",user.id))>
                <strong>{user.username.as_str()}</strong>
                <p class="muted">{l.text(
                    "重置后，此用户将在所有设备上退出。角色、激活和封禁状态保持不变。",
                    "This signs the user out on every device. Their role, activation and ban status stay the same.",
                    "すべての端末でログアウトします。権限、有効状態、利用停止の設定は変わりません。",
                    "重設後，此使用者將在所有裝置上登出。角色、啟用及封鎖狀態維持不變。"
                )}</p>
                <div inner_html=alert(error)></div>
                <input type="hidden" name="version" value=user.version/>
                {new_password(l)}
                <label>{l.text("确认新密码","Confirm new password","新しいパスワードの確認","確認新密碼")}
                    <input type="password" name="confirm_password" autocomplete="new-password" required minlength="12" maxlength="256"/>
                </label>
                <button class="primary">{action}</button>
            </form>
        </details>
    }
}

fn profile_label(l: Lang) -> &'static str {
    l.text("编辑资料", "Edit profile", "プロフィールを編集", "編輯資料")
}

#[derive(Clone, Copy)]
pub enum SettingsNotice<'a> {
    Error(&'a str),
    Saved,
    PrivacySaved,
    Preview(ProfileImage),
}

fn image_form(
    l: Lang,
    p: &UserProfile,
    images: &SavedImages,
    kind: ProfileImage,
    preview: bool,
) -> impl IntoView {
    let (label, visibility, name, raw, src, remove) = match kind {
        Avatar => (
            l.text("本地头像", "Local avatar", "プロフィール画像", "本機頭像"),
            l.text("头像跟随主页的公开设置。","Your avatar follows your profile visibility.","画像の公開範囲はプロフィールと同じです。","頭像沿用主頁的公開設定。"),
            "avatar", &p.avatar, images.avatar.as_deref(),
            l.text("移除头像","Remove avatar","画像を削除","移除頭像")
        ),
        Cover => (
            l.text("主页封面","Profile cover","カバー画像","主頁封面"),
            l.text("封面与主页的公开范围相同。建议选择横图，页面会居中裁切。","Your cover follows your profile visibility. Choose a landscape image for the centered crop.","公開範囲はプロフィールと同じです。中央を切り抜くため横長の画像がおすすめです。","封面與主頁的公開範圍相同。建議選擇橫圖，頁面會置中裁切。"),
            "cover", &p.cover_image, images.cover.as_deref(),
            l.text("移除封面","Remove cover","カバーを削除","移除封面")
        ),
    };
    let action = format!("/account/{name}");
    let limits = format!("{name}-limits");
    view! {
        <section class=format!("sheet image-panel {name}-panel") aria-label=label>
            <div class="avatar-summary">
                {(kind == Avatar).then(||authors::portrait(p.user.nickname.as_deref().unwrap_or(&p.user.username),src))}
                <div>
                    <h2>{label}</h2>
                    <p class="muted">{visibility}</p>
                </div>
            </div>
            {(kind == Cover).then(||authors::banner(src))}
            {preview.then(||view! {
                <p class="ready" role="status">{l.text("预览仅你可见。点击下方「保存资料」应用图片，再上传其他图片。","Only you can see this preview. Select Save profile below before uploading another image.","プレビューは本人だけに表示されます。次の画像をアップロードする前に下の「プロフィールを保存」を押してください。","預覽僅你可見。按下方「儲存資料」套用圖片，再上傳其他圖片。")}</p>
            })}
            <form method="post" action=l.path(&action) enctype="multipart/form-data">
                <label>{l.text("选择图片","Choose an image","画像を選択","選擇圖片")}
                    <input name="file" type="file" accept="image/jpeg,image/png,image/gif,image/webp" required aria-describedby=limits.clone()/>
                </label>
                <small id=limits>{l.text(
                    "JPEG、PNG、GIF 或 WebP，最大 10 MiB。每边最多 4096 像素，最多 1200 万像素。仅保留首帧。请先保存其他资料改动。",
                    "JPEG, PNG, GIF or WebP up to 10 MiB, 4096 px per side and 12 MP. First frame only. Save other edits before uploading.",
                    "JPEG、PNG、GIF、WebP。10 MiB、各辺4096ピクセル、1200万画素まで。先頭フレームのみ。ほかの変更は先に保存してください。",
                    "JPEG、PNG、GIF 或 WebP，最大 10 MiB。每邊最多 4096 像素，最多 1200 萬像素。僅保留首幀。請先儲存其他資料變更。")}</small>
                <button>{l.text("上传并预览","Upload preview","アップロードして確認","上傳並預覽")}</button>
            </form>
            {if preview {
                Some(view! {
                    <form method="post" action=l.path(&format!("{action}/discard"))>
                        <input type="hidden" name="url" value=src.unwrap_or_default()/>
                        <button>{l.text("放弃预览","Discard preview","プレビューを削除","放棄預覽")}</button>
                    </form>
                }.into_any())
            } else {
                raw.as_ref().map(|_| view! {
                    <form method="post" action=l.path("/account/settings")>
                        <input type="hidden" name="version" value=p.user.version/>
                        {match kind {
                            Avatar => view! {
                                <input type="hidden" name="avatar" value=""/>
                                <input type="hidden" name="avatar_source" value="auto"/>
                            }.into_any(),
                            Cover => view! {<input type="hidden" name="cover_image" value=""/>}.into_any()
                        }}
                        <button>{remove}</button>
                    </form>
                }.into_any())
            }}
        </section>
    }
}

fn profile_form(l: Lang, p: &UserProfile, managed: bool, saved: bool) -> impl IntoView {
    let user = &p.user;
    let action = if managed {
        l.path(&format!("/admin/users/{}/profile", user.id))
    } else {
        l.path("/account/settings")
    };
    let username = l.text("用户名", "Username", "ユーザー名", "使用者名稱");
    let email = l.text("邮箱", "Email", "メールアドレス", "電子郵件");
    let sources = [
        ("auto", l.text("自动", "Automatic", "自動", "自動")),
        ("custom", l.text("自定义", "Custom", "カスタム", "自訂")),
        ("github", "GitHub"),
        ("qq", "QQ"),
        ("gravatar", "Gravatar"),
    ]
    .into_iter()
    .map(|(key, name)| view! {<option value=key selected=key==p.avatar_source>{name}</option>})
    .collect_view();
    view! {
        <form class="sheet profile-form" method="post" action=action autocomplete="off">
            <input type="hidden" name="version" value=user.version/>
            {saved.then(||view!{
                <p role="status" class="ready">{l.text("资料已保存。","Profile saved.","プロフィールを保存しました。","資料已儲存。")}</p>
            })}
            <div>
                <h2>{user.username.as_str()}</h2>
                <p class="muted">{l.text(
                    "主页公开时，访客能看到用户名、昵称和简介。网站、GitHub 和邮箱按本人设置显示。管理员可查看隐藏项，也可按 QQ 或 GitHub 搜索。",
                    "Public profiles show the username, nickname and bio. Privacy settings control website, GitHub and email. Administrators can see hidden details and search by QQ or GitHub.",
                    "公開時はユーザー名、ニックネーム、自己紹介が表示されます。サイト、GitHub、メールは本人が公開範囲を選べます。管理者は非公開項目の閲覧と QQ・GitHub での検索が可能です。",
                    "主頁公開時，訪客能看到使用者名稱、暱稱和簡介。網站、GitHub 和電子郵件依本人設定顯示。管理員可查看隱藏項目，也可按 QQ 或 GitHub 搜尋。")}</p>
            </div>
            {managed.then(||view!{
                <div class="profile-pair">
                    <label>{username}<input name="username" value=user.username.as_str() required maxlength="64"/></label>
                    <label>{email}<input name="email" inputmode="email" required=user.email.is_some() value=user.email.as_deref().unwrap_or_default() maxlength="254"/></label>
                </div>
                <p class="muted">{l.text("用户名用于登录。邮箱一旦填写就不能清空。","Use the username to sign in. Once set, an email cannot be removed.","ログインにはユーザー名を使います。登録したメールアドレスは削除できません。","使用者名稱用於登入。電子郵件一旦填寫就不能清空。")}</p>
            })}
            {(!managed).then(||view!{
                <div class="profile-pair">
                    <label>{username}<input readonly value=user.username.as_str()/></label>
                    <label>{email}<input readonly value=user.email.as_deref().unwrap_or_default()/></label>
                </div>
                <p class="muted">{l.text("只有站长能修改用户名和邮箱。","Only the site owner can change usernames and email addresses.","ユーザー名とメールアドレスの変更はサイト所有者のみ可能です。","只有站長能修改使用者名稱和電子郵件。")}</p>
            })}
            <div class="profile-pair">
                <label>{l.text("昵称","Nickname","ニックネーム","暱稱")}<input name="nickname" maxlength="50" value=user.nickname.as_deref().unwrap_or_default()/></label>
                <label>"QQ"<input name="qq" maxlength="20" inputmode="numeric" value=p.qq.as_deref().unwrap_or_default()/></label>
            </div>
            <label>{l.text("个人简介","Bio","自己紹介","個人簡介")}
                <textarea name="bio" rows="4" maxlength="500">{p.bio.as_deref().unwrap_or_default()}</textarea>
            </label>
            <div class="profile-pair">
                <label>{l.text("个人网站","Website","ウェブサイト","個人網站")}<input name="website" maxlength="200" inputmode="url" value=p.website.as_deref().unwrap_or_default()/></label>
                <label>"GitHub"<input name="github" maxlength="200" value=p.github.as_deref().unwrap_or_default()/></label>
            </div>
            <details>
                <summary>{l.text("头像与封面","Avatar and cover","アイコンとカバー","頭像與封面")}</summary>
                <div class="profile-images">
                    <p class="muted">{l.text("仅展示本人在本站上传的图片。头像需选择自动或自定义来源。外部地址仅保存。","Only your local uploads are displayed. Choose Automatic or Custom for avatars. External URLs are stored only.","本人がこのサイトにアップロードした画像だけを表示します。アイコンは自動かカスタムを選んでください。外部 URL は保存のみです。","僅顯示本人在本站上傳的圖片。頭像需選擇自動或自訂來源。外部網址僅儲存。")}</p>
                    <label>{l.text("头像来源","Avatar source","アイコンの取得元","頭像來源")}<select name="avatar_source">{sources}</select></label>
                    <label>{l.text("自定义头像地址","Custom avatar URL","アイコンの URL","自訂頭像網址")}<input name="avatar" maxlength="500" inputmode="url" value=p.avatar.as_deref().unwrap_or_default()/></label>
                    <label>{l.text("封面地址","Cover URL","カバーの URL","封面網址")}<input name="cover_image" maxlength="500" inputmode="url" value=p.cover_image.as_deref().unwrap_or_default()/></label>
                </div>
            </details>
            <button class="primary">{l.text("保存资料","Save profile","プロフィールを保存","儲存資料")}</button>
        </form>
    }
}

fn privacy_label(l: Lang) -> &'static str {
    l.text("主页隐私", "Profile privacy", "公開設定", "主頁隱私")
}

fn privacy_form(l: Lang, prefs: &rosetta_database::Preferences, saved: bool) -> impl IntoView {
    let p = prefs.privacy;
    let entries = [
        (
            "public_profile",
            p.public_profile,
            l.text(
                "公开作者主页",
                "Public author page",
                "著者ページを公開",
                "公開作者主頁",
            ),
            l.text(
                "关闭后，只有你和管理员可以查看主页。",
                "Turn off to limit the page to you and administrators.",
                "オフにすると、本人と管理者だけが閲覧できます。",
                "關閉後，只有你和管理員可以查看主頁。",
            ),
        ),
        (
            "show_email",
            p.show_email,
            l.text(
                "公开邮箱",
                "Show email",
                "メールアドレスを公開",
                "公開電子郵件",
            ),
            l.text(
                "开启后，所有访客都能读取你的邮箱地址。",
                "Anyone visiting your public page can read your email address.",
                "オンにすると、公開ページでメールアドレスを閲覧できます。",
                "開啟後，所有訪客都能讀取你的電子郵件地址。",
            ),
        ),
        (
            "show_social_links",
            p.show_social_links,
            l.text(
                "显示网站和 GitHub",
                "Show website and GitHub",
                "ウェブサイトと GitHub を表示",
                "顯示網站與 GitHub",
            ),
            l.text(
                "使用上方已保存的链接。",
                "Uses the links saved in your profile.",
                "保存済みのリンクを使用します。",
                "使用上方已儲存的連結。",
            ),
        ),
        (
            "show_posts",
            p.show_posts,
            l.text(
                "列出已发布文章",
                "List published posts",
                "公開記事を一覧に表示",
                "列出已發佈文章",
            ),
            l.text(
                "关闭后从作者目录移除，文章本身仍然公开。",
                "Turning this off hides your directory entry. Published posts stay public.",
                "オフにすると著者一覧から外れます。記事自体は公開のままです。",
                "關閉後從作者目錄移除，文章本身仍然公開。",
            ),
        ),
        (
            "show_comments",
            p.show_comments,
            l.text(
                "显示评论署名",
                "Show my name on comments",
                "コメントに名前を表示",
                "顯示評論署名",
            ),
            l.text(
                "关闭后，已通过的评论仍然公开，署名统一显示为「读者」。",
                "Turn off to appear as “Reader” on all approved comments. The text stays public.",
                "オフにすると承認済みのコメントは「読者」名義で公開されます。",
                "關閉後，已通過的評論仍然公開，署名統一顯示為「讀者」。",
            ),
        ),
        (
            "show_stats",
            p.show_stats,
            l.text(
                "显示文章数",
                "Show post count",
                "記事数を表示",
                "顯示文章數",
            ),
            l.text(
                "在作者主页和目录显示篇数。",
                "Show the count on your page and in the directory.",
                "著者ページと一覧に記事数を表示します。",
                "在作者主頁和目錄顯示篇數。",
            ),
        ),
    ];
    let controls = entries
        .into_iter()
        .map(|(key, enabled, title, hint)| {
            view! {
                <label><input type="checkbox" name=key value="true" checked=enabled/>
                    <span>{title}<small>{hint}</small></span>
                </label>
            }
        })
        .collect_view();
    view! {
        <form id="privacy" class="sheet privacy" method="post" action=l.path("/account/preferences") autocomplete="off">
            <input type="hidden" name="version" value=prefs.version/>
            <h2>{privacy_label(l)}</h2>
            {saved.then(||view!{<p role="status" class="ready">{l.text("隐私设置已保存。","Privacy settings saved.","公開設定を保存しました。","隱私設定已儲存。")}</p>})}
            <div>{controls}</div>
            <button class="primary">{l.text("保存隐私设置","Save privacy settings","公開設定を保存","儲存隱私設定")}</button>
        </form>
    }
}

impl Page<'_> {
    pub fn profile(
        self,
        user: &User,
        cover: Option<&str>,
        stats: &rosetta_database::AccountStats,
        error: Option<&str>,
    ) -> String {
        let l = self.lang;
        let title = account(l);
        let action = l.text(
            "修改密码",
            "Change password",
            "パスワードを変更",
            "變更密碼",
        );
        let content=view!{
            <section class="manager members">
                {user.role.staff().then(||view!{<a class="back" href=l.path("/admin")>{l.text("返回后台","Back to dashboard","管理画面に戻る","返回後台")}</a>})}
                <h1>{title}</h1>
                {authors::banner(cover)}
                <div class="identity">
                    <strong>{user.nickname.as_deref().unwrap_or(&user.username)}</strong>
                    {user.nickname.as_ref().map(|_|view!{<span>{user.username.as_str()}</span>})}
                    <span>{label(l,user.role)}</span>
                    <a href=l.path("/account/settings")>{profile_label(l)}</a>
                    <a href=l.path("/account/posts")>{my_posts::title(l)}</a>
                    <a href=l.path("/account/comments")>{comments::title(l)}</a>
                    <a href=l.path(MESSAGES)>{messages::title(l)}</a>
                    <a href=l.path(NOTIFICATIONS)>{notifications::title(l)}</a>
                    <a href=l.path("/account/favorites")>{favorites::title(l)}</a>
                    <a href=l.path("/account/likes")>{likes::title(l)}</a>
                    <a href=l.path("/account/history")>{history::title(l)}</a>
                </div>
                <dl class="account-stats">
                    <div><dt>{l.text("文章","Posts","記事","文章")}</dt><dd>{stats.posts}</dd></div>
                    <div><dt>{l.text("评论","Comments","コメント","評論")}</dt><dd>{stats.comments}</dd></div>
                    <div><dt>{l.text("获赞","Likes received","獲得したいいね","獲讚")}</dt><dd>{stats.likes}</dd></div>
                </dl>
                <form class="sheet" method="post" action=l.path("/account")>
                    <h2>{action}</h2>
                    <div inner_html=alert(error)></div>
                    <label>{l.text("当前密码","Current password","現在のパスワード","目前密碼")}
                        <input name="old_password" type="password" required maxlength="256" autocomplete="current-password"/>
                    </label>
                    {new_password(l)}
                    <p class="muted">{l.text("修改后，所有设备都需要重新登录。","Changing your password signs you out on all devices.","変更後はすべての端末で再ログインが必要です。","變更後，所有裝置都需要重新登入。")}</p>
                    <button class="primary">{action}</button>
                </form>
            </section>
        }.to_html();
        self.document("/account", title, Scope::Admin, content)
    }

    pub fn users(
        self,
        items: &[User],
        q: Directory<'_>,
        owner: Option<i64>,
        error: Option<&str>,
    ) -> String {
        let l = self.lang;
        let title = directory(l);
        let more = i64::from(q.page) * i64::from(q.page_size) < q.total;
        let manage = owner.is_some();
        let create = l.text("创建用户", "Create user", "ユーザーを作成", "建立使用者");
        let rows=items.iter().map(|user|{
            let status=if user.is_banned { l.text("已封禁","Banned","利用停止","已封鎖") }
                else if !user.is_active {l.text("已停用","Inactive","無効","已停用")}
                else {l.text("已激活","Active","有効","已啟用")};
            view!{
                <li>
                    <div class="directory-name"><strong>{user.username.as_str()}</strong>
                        {user.nickname.as_deref().map(|n|view!{<span class="muted">" · "{n}</span>})}
                        {user.email.as_deref().map(|e|view!{<p class="meta">{e}</p>})}
                        <p class="meta">{label(l,user.role)}" · "<span class:blocked=!user.enabled()>{status}</span></p>
                    </div>
                    <a class="secondary" href=l.path(&format!("/admin/users/{}/title",user.id))>
                        {l.text("设置称号","Set title","称号を設定","設定稱號")}
                    </a>
                    {(owner==Some(user.id)).then(||view!{
                        <a class="secondary" href=l.path(&format!("/admin/users/{}/edit",user.id))>{profile_label(l)}</a>
                    })}
                    {(manage && user.role!=Role::SuperAdmin && user.id!=1).then(||view!{
                        <div class="member-actions">
                            <a class="secondary" href=l.path(&format!("/admin/users/{}/edit",user.id))>
                                {l.text("编辑用户","Edit user","ユーザーを編集","編輯使用者")}
                            </a>
                            <a class="secondary" href=l.path(&format!("/admin/users/{}/edit#reset-password",user.id))>
                                {reset_label(l)}
                            </a>
                        </div>
                    })}
                </li>
            }
        }).collect_view();
        let content=view!{
            <section class="manager members">
                {management_nav(l,"/users",None)}
                <h1>{title}<small>{q.total}</small></h1>
                <p class="title-link"><a href=l.path("/admin/users/titles")>{titles::label(l)}" →"</a></p>
                <div inner_html=alert(error)></div>
                {manage.then(||view!{
                    <details class="sheet create-user" open=error.is_some()>
                        <summary>{create}</summary>
                        <form method="post" action=l.path("/admin/users")>
                            <label>{l.text("用户名","Username","ユーザー名","使用者名稱")}
                                <input name="username" required maxlength="64" autocomplete="off"/>
                            </label>
                            <label>{l.text("初始密码（12 至 256 个字符）","Initial password (12–256 characters)","初期パスワード（12〜256文字）","初始密碼（12 至 256 個字元）")}
                                <input name="password" type="password" required minlength="12" maxlength="256" autocomplete="new-password"/>
                            </label>
                            {fields(l,Role::Subscriber,true)}
                            <button class="primary">{create}</button>
                        </form>
                    </details>
                })}
                {filters(l,&q)}
                {(!manage).then(||view!{<p class="muted read-only">{l.text("只有站长能管理账户。","Only the site owner can manage accounts.","アカウントを管理できるのはサイト所有者のみです。","只有站長能管理帳號。")}</p>})}
                {items.is_empty().then(||view!{<p class="empty">{l.text("没有符合条件的用户。","No matching users.","該当するユーザーはいません。","沒有符合條件的使用者。")}</p>})}
                <ul>{rows}</ul>
                <div inner_html=pagination(l,&q.path,q.page,more)></div>
            </section>
        }.to_html();
        self.document(&list_path(&q.path, q.page), title, Scope::Admin, content)
    }

    pub fn settings(
        self,
        p: &UserProfile,
        prefs: &rosetta_database::Preferences,
        images: &SavedImages,
        notice: Option<SettingsNotice<'_>>,
    ) -> String {
        let error = match notice {
            Some(SettingsNotice::Error(e)) => Some(e),
            _ => None,
        };
        let saved = matches!(notice, Some(SettingsNotice::Saved));
        let privacy_saved = matches!(notice, Some(SettingsNotice::PrivacySaved));
        let l = self.lang;
        let title = profile_label(l);
        let content = view! {
            <section class="manager members">
                <a class="back" href=l.path("/account")>{account(l)}</a>
                <h1>{title}</h1>
                <div inner_html=alert(error)></div>
                <div class="identity">
                    <a href="#privacy">{privacy_label(l)}</a>
                    <a href=l.path(&authors::path(p.user.id,&p.user.username))>{l.text("查看作者主页","View author page","著者ページを見る","查看作者主頁")}</a>
                </div>
                {image_form(l,p,images,Avatar,matches!(notice,Some(SettingsNotice::Preview(Avatar))))}
                {image_form(l,p,images,Cover,matches!(notice,Some(SettingsNotice::Preview(Cover))))}
                {profile_form(l,p,false,saved)}
                {privacy_form(l,prefs,privacy_saved)}
            </section>
        }
        .to_html();
        self.document("/account/settings", title, Scope::Admin, content)
    }

    pub fn edit_user(
        self,
        p: &UserProfile,
        own: bool,
        error: Option<&str>,
        reset: bool,
        saved: bool,
    ) -> String {
        let l = self.lang;
        let user = &p.user;
        let path = format!("/admin/users/{}/edit", user.id);
        let title = l.text("编辑用户", "Edit user", "ユーザーを編集", "編輯使用者");
        let content=view!{
            <section class="manager members">
                <a class="back" href=l.path("/admin/users")>{directory(l)}</a>
                <h1>{title}</h1>
                {(reset && error.is_none()).then(||view!{
                    <p role="status" class="ready">{l.text("密码已重置，该用户已在所有设备上退出。","Password reset. The user is signed out on all devices.","パスワードをリセットし、すべての端末からログアウトしました。","密碼已重設，該使用者已在所有裝置上登出。")}</p>
                })}
                <div inner_html=alert(error.filter(|_| !reset))></div>
                {profile_form(l,p,true,saved)}
                {(!own).then(||view!{
                <form class="sheet" method="post" action=l.path(&path)>
                    <h2>{l.text("编辑权限","Edit access","権限を編集","編輯權限")}</h2>
                    <input type="hidden" name="version" value=user.version/>
                    {fields(l,user.role,user.is_active)}
                    <label>{l.text("登录限制","Sign-in restriction","ログイン制限","登入限制")}
                        <select name="is_banned">
                            <option value="false" selected=!user.is_banned>{l.text("未封禁","Not banned","制限なし","未封鎖")}</option>
                            <option value="true" selected=user.is_banned>{l.text("封禁","Banned","利用停止","封鎖")}</option>
                        </select>
                    </label>
                    <p class="muted">{l.text("更改权限或状态会让该用户在所有设备上退出。只有已激活且未封禁的账户可以登录。","Changes sign this user out on every device. Only active users without a ban can sign in.","変更すると全端末からログアウトします。ログインには有効な状態で、利用停止の解除が必要です。","變更權限或狀態會讓使用者在所有裝置上登出。只有已啟用且未封鎖的帳號可以登入。")}</p>
                    <button class="primary">{l.text("保存更改","Save changes","変更を保存","儲存變更")}</button>
                </form>
                {reset_password(l,user,error.filter(|_| reset))}
                })}
            </section>
        }.to_html();
        self.document(&path, title, Scope::Admin, content)
    }

    pub fn access_notice(self, message: &str) -> String {
        let l = self.lang;
        let content =
            view! {<section class="manager members"><p role="alert" class="error">{message}</p>
            <a href=l.path("/account")>{account(l)}</a></section>}
            .to_html();
        self.document("/account", account(l), Scope::Admin, content)
    }
}

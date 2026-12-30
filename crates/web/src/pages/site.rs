use super::*;

pub const SETTINGS: &str = "/admin/system/settings";
pub const SEO: &str = "/admin/tools/seo";

pub fn title(l: Lang) -> &'static str {
    l.text("站点设置", "Site settings", "サイト設定", "網站設定")
}

#[derive(Clone, Copy)]
pub enum Control {
    Text,
    Long,
    Flag,
    Length,
}

pub type Field = (&'static str, Control, [&'static str; 4]);

// Only render editable, non-secret keys. The server uses this same list to
// select a single typed change for the existing settings group handler.
pub fn fields(group: &str) -> &'static [Field] {
    use Control::*;
    match group {
        "basic" => &[
            (
                "site_name",
                Text,
                ["站点名称", "Site name", "サイト名", "網站名稱"],
            ),
            (
                "subtitle",
                Text,
                ["副标题", "Subtitle", "サブタイトル", "副標題"],
            ),
            ("description", Text, ["简介", "Description", "説明", "簡介"]),
            (
                "keywords",
                Text,
                ["关键词", "Keywords", "キーワード", "關鍵字"],
            ),
            (
                "site_url",
                Text,
                ["站点地址", "Site URL", "サイト URL", "網站網址"],
            ),
            (
                "logo",
                Text,
                ["标志地址", "Logo URL", "ロゴ URL", "標誌網址"],
            ),
            (
                "icp_number",
                Text,
                ["备案号", "ICP registration", "ICP 登録番号", "備案號"],
            ),
        ],
        "features" => &[
            (
                "enable_registration",
                Flag,
                ["允许注册", "Registration", "ユーザー登録", "允許註冊"],
            ),
            (
                "enable_rss",
                Flag,
                ["RSS 订阅", "RSS feeds", "RSS 配信", "RSS 訂閱"],
            ),
            (
                "enable_search",
                Flag,
                ["站内搜索", "Site search", "サイト内検索", "站內搜尋"],
            ),
            (
                "enable_sitemap",
                Flag,
                ["站点地图", "Sitemap", "サイトマップ", "網站地圖"],
            ),
            (
                "enable_guestbook",
                Flag,
                ["留言簿", "Guestbook", "ゲストブック", "留言簿"],
            ),
            (
                "enable_dark_mode",
                Flag,
                ["深色模式", "Dark mode", "ダークモード", "深色模式"],
            ),
            (
                "enable_like_button",
                Flag,
                ["点赞按钮", "Like button", "いいねボタン", "按讚按鈕"],
            ),
            (
                "enable_share_buttons",
                Flag,
                ["分享按钮", "Share buttons", "共有ボタン", "分享按鈕"],
            ),
            (
                "enable_reading_progress",
                Flag,
                ["阅读进度", "Reading progress", "読書の進捗", "閱讀進度"],
            ),
            (
                "enable_captcha",
                Flag,
                ["验证码", "Verification code", "画像認証", "驗證碼"],
            ),
            (
                "enable_friend_apply",
                Flag,
                [
                    "友链申请",
                    "Friend link applications",
                    "相互リンク申請",
                    "友鏈申請",
                ],
            ),
        ],
        "comments" => &[
            (
                "enable",
                Flag,
                ["启用评论", "Comments", "コメント", "啟用評論"],
            ),
            (
                "require_approval",
                Flag,
                ["发布前审核", "Require approval", "承認制", "發佈前審核"],
            ),
            (
                "allow_guest",
                Flag,
                [
                    "允许游客评论",
                    "Guest comments",
                    "ゲストのコメント",
                    "允許訪客評論",
                ],
            ),
            (
                "max_length",
                Length,
                ["字数上限", "Character limit", "文字数の上限", "字數上限"],
            ),
            (
                "enable_antispam",
                Flag,
                ["反垃圾评论", "Spam protection", "スパム防止", "防垃圾評論"],
            ),
            (
                "enable_nested",
                Flag,
                ["嵌套回复", "Nested replies", "返信の入れ子", "巢狀回覆"],
            ),
        ],
        "seo" => &[
            (
                "default_title",
                Text,
                ["默认标题", "Default title", "既定のタイトル", "預設標題"],
            ),
            (
                "default_description",
                Long,
                ["默认描述", "Default description", "既定の説明", "預設描述"],
            ),
            (
                "default_keywords",
                Text,
                [
                    "默认关键词",
                    "Default keywords",
                    "既定のキーワード",
                    "預設關鍵字",
                ],
            ),
            (
                "og_image",
                Text,
                [
                    "分享图地址",
                    "Open Graph image",
                    "共有画像 URL",
                    "分享圖網址",
                ],
            ),
            (
                "default_og_image",
                Text,
                [
                    "默认分享图地址",
                    "Default sharing image",
                    "既定の共有画像 URL",
                    "預設分享圖網址",
                ],
            ),
            (
                "twitter_handle",
                Text,
                [
                    "社交账号",
                    "Twitter handle",
                    "Twitter アカウント",
                    "社群帳號",
                ],
            ),
            (
                "robots_txt",
                Long,
                [
                    "爬虫规则",
                    "Robots.txt rules",
                    "robots.txt のルール",
                    "爬蟲規則",
                ],
            ),
        ],
        _ => &[],
    }
}

impl Page<'_> {
    pub fn site_settings(
        self,
        group: &str,
        values: &[String],
        saved: Option<&str>,
        invalid: bool,
    ) -> String {
        let l = self.lang;
        let labels = [
            (
                "basic",
                l.text("基本信息", "General", "基本情報", "基本資訊"),
            ),
            ("features", l.text("功能", "Features", "機能", "功能")),
            ("comments", l.text("评论", "Comments", "コメント", "評論")),
            ("seo", "SEO"),
        ];
        let path = format!("{SETTINGS}?group={group}");
        let forms = fields(group).iter().zip(values).map(|(&(key,control,labels),value)| {
            let label=labels[l as usize];
            let input = match control {
                Control::Flag => view! {
                    <select name="value" id=key>
                        <option value="true" selected=value=="true">{l.text("开启","On","有効","開啟")}</option>
                        <option value="false" selected=value=="false">{l.text("关闭","Off","無効","關閉")}</option>
                    </select>
                }.to_html(),
                Control::Length => view! {<input type="number" id=key name="value" required min="100" max="5000" value=value.as_str()/>}.to_html(),
                Control::Long => view! {<textarea name="value" rows="5" id=key>{textarea_value(value)}</textarea>}.to_html(),
                Control::Text => view! {<input name="value" id=key value=value.as_str()/>}.to_html(),
            };
            view!{
                <form method="post" class="sheet" action=l.path(&path)>
                    <input type="hidden" name="key" value=key/>
                    <label for=key>{label}</label>
                    <div inner_html=input></div>
                    <button class="primary">{l.text("保存","Save","保存","儲存")}" "{label}</button>
                    {(saved==Some(key)).then(|| view!{ <span role="status">{l.text("已保存","Saved","保存しました","已儲存")}</span> })}
                </form>
            }
        }).collect_view();
        let html=view!{
            <section class="manager"><h1>{title(l)}</h1>
                <nav class="post-filters">
                    {labels.into_iter().map(|(key,name)|view!{
                        <a href=l.path(&format!("{SETTINGS}?group={key}")) aria-current=(group==key).then_some("page")>{name}</a>
                    }).collect_view()}
                </nav>
                <p>{l.text("每次只保存当前字段。部分功能开关仅记录偏好。","Save one field at a time. Some switches only store a preference.","項目ごとに保存します。一部の設定は保存のみに対応しています。","一次只儲存目前欄位。部分功能開關僅記錄偏好。")}</p>
                {invalid.then(|| view!{ <p role="alert">{l.text("未保存，请检查输入值。","Not saved. Check the value.","保存できません。入力値をご確認ください。","未儲存，請檢查輸入值。")}</p> })}
                {(group=="basic").then(||view!{<a href=l.path(ABOUT_EDITOR)>{about_editor::title(l)}</a>})}
                {(group=="seo").then(||view!{<a href=l.path(SEO)>{l.text("查看 SEO 报告","View SEO report","SEO レポートを見る","查看 SEO 報告")}</a>})}
                {forms}
            </section>
        }.to_html();
        self.document_with_links(SETTINGS, title(l), Scope::Admin, html, None, &path)
    }
}

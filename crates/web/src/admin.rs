use super::*;

#[derive(Default)]
pub struct Credentials<'a> {
    pub site_name: &'a str,
    pub username: &'a str,
    pub error: Option<&'a str>,
}

#[derive(Default)]
pub struct Draft<'a> {
    pub editor_id: i64,
    pub title: &'a str,
    pub slug: &'a str,
    pub body: &'a str,
    pub categories: &'a [TermCount],
    pub tags: &'a [TermCount],
    pub series: &'a [SeriesCount],
    pub series_id: Option<i64>,
    pub series_order: i64,
    pub selected_category: &'a str,
    pub selected_tags: &'a [String],
    pub editing: bool,
    /// The last publication is offline and can only return through the draft.
    pub withdrawn: bool,
    pub version: &'a str,
    pub server: Option<ServerDraft<'a>>,
    pub scheduled_at: Option<&'a str>,
    pub error: Option<&'a str>,
}

pub(super) fn alert(error: Option<&str>) -> String {
    error
        .map(|message| view! { <p class="error" role="alert">{message}</p> }.to_html())
        .unwrap_or_default()
}

pub(super) fn slug_hint(lang: Lang) -> &'static str {
    lang.text(
        "使用小写英文字母、数字和短横线。",
        "Use lowercase letters, numbers and hyphens.",
        "半角英小文字、数字、ハイフンを使用。",
        "使用小寫英文字母、數字和連字號。",
    )
}

pub(super) fn management_nav(l: Lang, current: &str, count: Option<i64>) -> impl IntoView {
    let label = l.text("内容管理", "Manage content", "コンテンツ管理", "內容管理");
    let posts = l.text("文章", "Posts", "記事", "文章");
    let links = Kind::ALL.into_iter().map(|kind| view! {
        <a href=l.path(&format!("/admin{}", kind.path()))
            aria-current=(current == kind.path()).then_some("page")>{l.directory_name(kind)}</a>
    }).collect_view();
    view! {
        <nav class="sections" aria-label=label>
            <a href=l.path("/admin") aria-current=(current == "/posts").then_some("page")>{posts}</a>
            <a href=l.path("/admin/content/posts") aria-current=(current=="/batch").then_some("page")>{l.text("批量操作","Bulk actions","一括操作","批次操作")}</a>
            <a href=l.path("/admin/drafts") aria-current=(current == "/drafts").then_some("page")>
                {l.drafts_label()}{count.filter(|n| *n > 0).map(|n| view!{<small class="draft-count">{n}</small>})}
            </a>
            <a href=l.path("/admin/scheduled") aria-current=(current == "/scheduled").then_some("page")>
                {l.scheduled_label()}
            </a>
            {links}
            <a href=l.path("/admin/content/series") aria-current=(current == "/series").then_some("page")>{l.text("文章系列","Series","シリーズ","文章系列")}</a>
            <a href=l.path(MODERATION) aria-current=(current == "/comments").then_some("page")>{moderation::heading(l)}</a>
            <a href=l.path("/admin/trash") aria-current=(current == "/trash").then_some("page")>
                {l.trash_label()}
            </a>
            <a href=l.path("/admin/users") aria-current=(current == "/users").then_some("page")>{users::directory(l)}</a>
            <a href=l.path("/account")>{users::account(l)}</a>
        </nav>
    }
}

impl Page<'_> {
    pub fn account(self, setup: bool, storage: &str, values: Credentials<'_>) -> String {
        let l = self.lang;
        let path = if setup { "/setup" } else { "/login" };
        let heading = if setup {
            l.text(
                "创建你的博客",
                "Create your blog",
                "ブログを作成",
                "建立你的部落格",
            )
        } else {
            l.text("登录后台", "Sign in", "ログイン", "登入後台")
        };
        let action = if setup {
            l.text("完成安装", "Finish setup", "セットアップを完了", "完成安裝")
        } else {
            l.text("登录", "Sign in", "ログイン", "登入")
        };
        let site = l.text("站点名称", "Site name", "サイト名", "網站名稱");
        let user = l.text("管理员用户名", "Admin username", "管理者名", "管理員名稱");
        let password = l.text("密码", "Password", "パスワード", "密碼");
        let hint = l.text(
            "至少 12 个字符",
            "At least 12 characters",
            "12 文字以上",
            "至少 12 個字元",
        );
        let ready = l.text(
            "数据库已连接",
            "Database connected",
            "データベースに接続しました",
            "資料庫已連線",
        );
        let intro = l.text(
            "设置站点名称和管理员账号，安装后即可开始写作。",
            "Choose a name and an administrator account to start publishing.",
            "サイト名と管理者アカウントを設定すると、記事を書き始められます。",
            "設定站點名稱和管理員帳號，安裝後即可開始寫作。",
        );
        let content = view! {
            <section class="gate">
                <div class="welcome">
                    <h1>{heading}</h1>
                    {setup.then(|| view! {
                        <p>{intro}</p>
                        <div class="ready"><span></span>{storage}" · "{ready}</div>
                    })}
                    {(!setup).then(|| view! {<p>{self.site}</p>})}
                </div>
                <form class="sheet" method="post" action=l.path(path)>
                    <div inner_html=alert(values.error)></div>
                    {setup.then(|| view! {
                        <label>{site}<input name="site_name" value=values.site_name maxlength="80" required placeholder="Rosetta"/></label>
                    })}
                    <label>{user}
                        <input name="username" autocomplete="username" maxlength="64" required value=values.username/>
                    </label>
                    <label>{password}
                        <input name="password" type="password" required
                            autocomplete=if setup { "new-password" } else { "current-password" }
                            minlength=if setup { "12" } else { "1" } maxlength="256"/>
                        {setup.then(|| view! {<small>{hint}</small>})}
                    </label>
                    <button class="primary" type="submit">{action}<span aria-hidden="true">" →"</span></button>
                </form>
            </section>
        }.to_html();
        self.document(path, heading, Scope::Account, content)
    }

    pub fn dashboard(
        self,
        posts: &[Post],
        total: i64,
        page: u32,
        more: bool,
        drafts: i64,
    ) -> String {
        let l = self.lang;
        let title = l.text("文章管理", "Posts", "記事管理", "文章管理");
        let new = l.text("写文章", "New post", "記事を書く", "寫文章");
        let empty = l.text(
            "还没有文章，写下第一篇吧。",
            "Write your first post.",
            "最初の記事を書きましょう。",
            "還沒有文章，寫下第一篇吧。",
        );
        let edit = l.text("编辑", "Edit", "編集", "編輯");
        let unit = l.text(" 字", " words", " 文字", " 字");
        let rows = posts.iter().map(|post| view! {
            <li>
                <div>
                    <a href=l.path(&article_path(&post.slug))>{post.title.as_str()}</a>
                    <div class="meta">{date(post)}" · "{post.word_count}{unit}</div>
                </div>
                <a class="secondary" href=l.path(&format!("/admin/posts/{}/edit",post.slug))>{edit}</a>
            </li>
        }).collect_view();
        let content = view! {
            <section class="manager">
                {management_nav(l, "/posts", Some(drafts))}
                <div class="row"><h1>{title}<small>{total}</small></h1>
                <a class="primary" href=l.path("/admin/posts/new")><span aria-hidden="true">"＋ "</span>{new}</a></div>
                {posts.is_empty().then(||view! {<p class="empty">{empty}</p>})}
                <ul>{rows}</ul>
                <div inner_html=pagination(l, "/admin", page, more)></div>
            </section>
        }.to_html();
        self.document(&list_path("/admin", page), title, Scope::Admin, content)
    }

    pub fn editor(self, draft: Draft<'_>) -> String {
        let l = self.lang;
        let (title, action, path) = if draft.server.is_some() {
            (
                l.text("编辑草稿", "Edit draft", "下書きを編集", "編輯草稿"),
                if draft.withdrawn {
                    l.text("重新发布", "Republish", "再公開", "重新發佈")
                } else if draft.editing {
                    l.publish_changes()
                } else {
                    l.text("发布文章", "Publish", "公開", "發佈文章")
                },
                format!("/admin/drafts/{}/edit", draft.slug),
            )
        } else if draft.editing {
            (
                l.text("编辑文章", "Edit post", "記事を編集", "編輯文章"),
                l.publish_changes(),
                format!("/admin/posts/{}/edit", draft.slug),
            )
        } else {
            (
                l.text("写文章", "New post", "記事を書く", "寫文章"),
                l.text("发布文章", "Publish", "公開", "發佈文章"),
                "/admin/posts/new".to_string(),
            )
        };
        let key = if draft.server.is_some() {
            format!("server:{}", draft.slug)
        } else if draft.editing {
            format!("post:{}:{}", draft.slug, draft.version)
        } else {
            "new".to_string()
        };
        // Keep the v7 owner's unsaved drafts accessible after upgrade.
        let key = if draft.editor_id > 1 {
            format!("user:{}:{key}", draft.editor_id)
        } else {
            key
        };
        let (back, list) = if draft.server.is_some() {
            (l.drafts_label(), "/admin/drafts")
        } else {
            (
                l.text("文章管理", "Posts", "記事管理", "文章管理"),
                "/admin",
            )
        };
        let conflict = draft.server.and_then(|d| d.conflict);
        let fixed_slug = draft.editing || draft.server.is_some();
        let save = l.text("保存草稿", "Save draft", "下書きを保存", "儲存草稿");
        let placeholder = l.text("文章标题", "Post title", "記事タイトル", "文章標題");
        let body = l.text("正文", "Content", "本文", "內文");
        let start = l.text(
            "从这里开始写作…",
            "Start writing…",
            "ここから書き始める…",
            "從這裡開始寫作…",
        );
        let preview = l.text("预览", "Preview", "プレビュー", "預覽");
        let write = l.text("继续编辑", "Edit", "編集に戻る", "繼續編輯");
        let restore = l.text(
            "恢复本机草稿",
            "Restore local draft",
            "端末の下書きを復元",
            "復原本機草稿",
        );
        let skip = l.text(
            "丢弃本机副本",
            "Discard local copy",
            "端末の下書きを破棄",
            "捨棄本機副本",
        );
        let recover = l.text(
            "本机有另一份未保存的修改。",
            "This browser has unsaved edits.",
            "この端末に未保存の変更があります。",
            "本機有另一份未儲存的修改。",
        );
        let settings = l.text("发布设置", "Publishing", "公開設定", "發佈設定");
        let slug = l.text("文章地址", "URL slug", "スラッグ", "文章網址");
        let category = l.text("分类", "Category", "カテゴリー", "分類");
        let none = l.text("未分类", "Uncategorized", "未分類", "未分類");
        let add_category = l.text("新建分类", "Add category", "カテゴリーを追加", "新增分類");
        let add_tag = l.text("新建标签", "Add tag", "タグを追加", "新增標籤");
        let categories = draft
            .categories
            .iter()
            .map(|row| {
                let term = &row.term;
                let selected = term.slug == draft.selected_category;
                view! {
                    <option value=term.slug.as_str() selected=selected>
                        {l.term_name(term)}
                    </option>
                }
            })
            .collect_view();
        let tags = draft
            .tags
            .iter()
            .map(|row| {
                let term = &row.term;
                view! {
                    <label>
                        <input type="checkbox" name="tags" value=term.slug.as_str()
                            checked=draft.selected_tags.contains(&term.slug)/>
                        <span>{l.term_name(term)}</span>
                    </label>
                }
            })
            .collect_view();
        let bold = l.text("加粗", "Bold", "太字", "粗體");
        let italic = l.text("斜体", "Italic", "斜体", "斜體");
        let link = l.text("链接", "Link", "リンク", "連結");
        let unit = l.text(" 字", " words", " 文字", " 字");
        let published = draft.editing && !draft.withdrawn;
        let can_manage = fixed_slug && conflict.is_none() && draft.error.is_none();
        let content = view! {
            <section class="studio">
                <div class="row editor-links">
                    <a class="back" href=l.path(list)>"← "{back}</a>
                    {published.then(|| view! {
                        <a href=l.path(&format!("/admin/posts/{}/revisions",draft.slug))>
                            {l.history_label()}
                        </a>
                    })}
                </div>
                <div class="row draft-heading">
                    <h1>{title}</h1>
                    {draft.server.and_then(|d| d.saved_at).map(|saved| drafts::save_status(l, saved))}
                </div>
                <div inner_html=alert(draft.error)></div>
                <div class="row recovery" id="recovery" hidden>
                    <span>{recover}</span>
                    <div>
                        <button id="restore" class="secondary" type="button">{restore}</button>
                        <button id="discard-local" type="button">{skip}</button>
                    </div>
                </div>
                {conflict.map(|(post, _)| drafts::review(l, post))}
                <form method="post" id="editor" action=l.path(&path)
                    data-rejected=draft.error.map(|_| "true")
                    data-draft=format!("rosetta:draft:{key}") data-preview=preview data-edit=write>
                    {drafts::saved_versions(&draft)}
                    <input type="hidden" id="receipt" name="receipt"/>
                    <div class="paper">
                        <input class="headline" id="title" name="title" aria-label=placeholder
                            placeholder=placeholder value=draft.title maxlength="200" required/>
                        <div class="tools">
                            <button type="button" id="bold" title=bold aria-label=bold><strong>"B"</strong></button>
                            <button type="button" id="italic" title=italic aria-label=italic><i>"I"</i></button>
                            <button type="button" id="link">{link}</button>
                            <button type="button" id="preview" aria-pressed="false">{preview}</button>
                        </div>
                        <textarea id="body" name="body" aria-label=body placeholder=start required
                            maxlength="200000" rows="14">{textarea_value(draft.body)}</textarea>
                        <div id="rendered" class="prose" hidden></div>
                        <div class="status"><span>"Markdown"</span>
                            <span id="draft-status" role="status" aria-live="polite" aria-atomic="true"></span>
                            <span class="count"><span id="word-count"></span>{unit}</span>
                        </div>
                    </div>
                    <aside class="sheet">
                        <h2>{settings}</h2>
                        <label>{slug}
                            <input id="slug" name="slug" autocomplete="off" spellcheck="false"
                                maxlength="96" placeholder="first-post" required readonly=fixed_slug
                                value=draft.slug pattern="[a-z0-9]+(-[a-z0-9]+)*"/>
                            <small>{if fixed_slug { article_path(draft.slug) } else { slug_hint(l).into() }}</small>
                        </label>
                        <fieldset class="choices">
                            <legend>{l.text("文章系列","Article series","記事シリーズ","文章系列")}</legend>
                            <select id="series_id" name="series_id" aria-label=l.text("系列","Series","シリーズ","系列")>
                                <option value="" selected=draft.series_id.is_none()>{none}</option>
                                {draft.series.iter().map(|row|{
                                    let s=&row.series;
                                    let disabled=if s.is_active {""} else {l.text("（停用）"," (inactive)","（無効）","（停用）")};
                                    view!{<option value=s.id selected={Some(s.id)==draft.series_id}>{series::title(l,s)}{disabled}</option>}
                                }).collect_view()}
                            </select>
                            <label>{l.text("章节顺序","Chapter order","章の順序","章節順序")}
                                <input type="number" min="0" name="series_order" value=draft.series_order/>
                            </label>
                            <a class="manage-topics" href=l.path("/admin/content/series")>{l.text("管理系列","Manage series","シリーズ管理","管理系列")}</a>
                        </fieldset>
                        <fieldset class="choices">
                            <legend>{category}</legend>
                            <select id="category" name="category" aria-label=category>
                                <option value="" selected=draft.selected_category.is_empty()>{none}</option>
                                {categories}
                            </select>
                            {draft.categories.is_empty().then(|| view! {
                                <a class="manage-topics" href=l.path("/admin/categories")>{add_category}</a>
                            })}
                        </fieldset>
                        <fieldset class="choices">
                            <legend>{l.directory_name(Kind::Tag)}</legend>
                            <div class="tag-options">{tags}</div>
                            {draft.tags.is_empty().then(|| view! {
                                <a class="manage-topics" href=l.path("/admin/tags")>{add_tag}</a>
                            })}
                        </fieldset>
                        <div class="draft-actions">
                            {conflict.map(|(post, hash)| drafts::acknowledge(l, hash, post.withdrawn))}
                            <button class="secondary" id="save-draft" name="intent" value="draft" formnovalidate
                                aria-keyshortcuts="Control+S Meta+S">
                                {save}
                            </button>
                            {conflict.is_none().then(|| view!{
                                <button class="primary" type="submit" name="intent" value="publish">{action}</button>
                            })}
                            <small>{drafts::visibility(l, &draft)}</small>
                            {draft.scheduled_at.map(|at| schedule::warning(l, at))}
                            {draft.server.is_none().then(|| view!{<small>{l.text(
                                "保存草稿后可设置定时发布。",
                                "Save a draft to schedule publication.",
                                "下書きを保存すると公開を予約できます。",
                                "儲存草稿後可設定定時發佈。")}</small>})}
                        </div>
                    </aside>
                </form>
                {draft.server.filter(|_| can_manage).map(|d|
                    schedule::editor(l, draft.slug, d.version, draft.scheduled_at,
                        !draft.title.trim().is_empty() && !draft.body.trim().is_empty()))}
                {draft.server.filter(|_| !draft.withdrawn && draft.error.is_none())
                    .map(|d| drafts::discard(l, draft.slug, d.version, published))}
                {(can_manage && published).then(|| drafts::withdraw(l, &draft))}
                {can_manage.then(|| trash::move_to_trash(l, &draft))}
            </section>
        }.to_html();
        self.document(&path, title, Scope::Editor, content)
    }
}

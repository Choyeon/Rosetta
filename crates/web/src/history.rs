//! Private account history with native pagination and clear confirmation.
use super::*;
use rosetta_database::HistoryPage;

pub(super) fn title(l: Lang) -> &'static str {
    l.text("阅读历史", "Reading history", "閲覧履歴", "閱讀歷史")
}

impl Page<'_> {
    pub fn reading_history(self, list: &HistoryPage, page: u32, confirmation: &str) -> String {
        let l = self.lang;
        let path = "/account/history";
        let clear = l.text(
            "清空阅读历史",
            "Clear reading history",
            "閲覧履歴を削除",
            "清空閱讀歷史",
        );
        let empty = l.text(
            "还没有可显示的阅读记录。",
            "No reading history to show yet.",
            "表示できる閲覧履歴はありません。",
            "還沒有可顯示的閱讀記錄。",
        );
        let message = l.text(
            "仅你可见。登录后在启用脚本的浏览器中阅读文章，会在这里保留最近一次阅读时间。",
            "Only you can see this list. When you read while signed in with JavaScript enabled, it shows your last visit to each post.",
            "この履歴は本人にのみ表示されます。ログイン中に JavaScript が有効なブラウザーで記事を読むと、最後に読んだ日時が記録されます。",
            "僅你可見。登入後在啟用指令碼的瀏覽器中閱讀文章，會在這裡保留最近一次閱讀時間。"
        );
        let warning = l.text(
            "所有阅读记录都将永久删除，包括已撤下或移入回收站的文章记录。",
            "This permanently removes all your reading history, including entries for unpublished and trashed posts.",
            "非公開やゴミ箱内の記事を含むすべての閲覧履歴が完全に削除されます。",
            "所有閱讀記錄都將永久刪除，包括已撤下或移入回收桶的文章記錄。"
        );
        let views = l.text("次浏览", "views", "回閲覧", "次瀏覽");
        let content = view! {
            <section class="manager members reading-history">
                <a class="back" href=l.path("/account")>{users::account(l)}</a>
                <h1>{title(l)}<small>{list.total}</small></h1>
                <p class="muted">{message}</p>
                {list.items.is_empty().then(||view!{<p class="sheet">{empty}</p>})}
                <ul>
                    {list.items.iter().map(|row| {
                        let at = row.viewed_at.get(..19).unwrap_or(&row.viewed_at).replace('T'," ");
                        view!{
                            <li>
                                <div class="directory-name">
                                    <a href=l.path(&article_path(&row.slug))><bdi>{row.title.as_str()}</bdi></a>
                                    <div class="meta">
                                        <time datetime=row.viewed_at.as_str()>{at}" UTC"</time>
                                        {row.category.as_ref().map(|t|view!{<span>{l.term_name(t)}</span>})}
                                    </div>
                                </div>
                                <span class="muted">{row.views}" "{views}</span>
                            </li>
                        }
                    }).collect_view()}
                </ul>
                <div inner_html=pagination(l,path,page,i64::from(page)<list.total_pages)></div>
                <details class="sheet remove">
                    <summary>{clear}</summary>
                    <form method="post" action=l.path(path)>
                        <span>{warning}</span>
                        <button class="danger" type="submit" name="confirm" value=confirmation>
                            {l.text("确认清空","Delete all history","すべて削除する","確認清空")}
                        </button>
                    </form>
                </details>
            </section>
        }.to_html();
        self.document(path, title(l), Scope::Admin, content)
    }
}

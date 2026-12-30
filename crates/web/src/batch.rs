//! Server-side review freezes the exact selection, even without JavaScript.
use super::*;
use rosetta_database::batch::{Action, Choice, Entry, Filter};
const PATH: &str = "/admin/content/posts";

pub struct BatchPage<'a> {
    pub rows: &'a [Entry],
    pub terms: &'a [Choice],
    pub filter: Filter,
    pub page: u32,
    pub more: bool,
    pub receipt: Option<(usize, usize)>,
}

pub struct BatchReview<'a> {
    pub action: Action,
    pub rows: &'a [Entry],
    pub terms: &'a [Choice],
    pub changes: &'a [i64],
}

const ACTIONS: [(Action, &str); 8] = [
    (Action::Publish, "publish"),
    (Action::Draft, "draft"),
    (Action::Pin, "pin"),
    (Action::Unpin, "unpin"),
    (Action::MoveCategory, "move_category"),
    (Action::AddTag, "add_tag"),
    (Action::RemoveTag, "remove_tag"),
    (Action::Delete, "delete"),
];

impl Lang {
    fn action(self, action: Action) -> &'static str {
        match action {
            Action::Publish => self.text(
                "发布已保存的草稿",
                "Publish saved drafts",
                "保存済みの下書きを公開",
                "發佈已儲存的草稿",
            ),
            Action::Draft => self.text("转为草稿", "Move to drafts", "下書きに戻す", "轉為草稿"),
            Action::Pin => self.text("置顶", "Pin", "固定表示", "置頂"),
            Action::Unpin => self.text("取消置顶", "Unpin", "固定を解除", "取消置頂"),
            Action::Delete => {
                self.text("移入回收站", "Move to trash", "ゴミ箱に移動", "移入回收站")
            }
            Action::MoveCategory => self.text(
                "更改分类",
                "Change category",
                "カテゴリーを変更",
                "變更分類",
            ),
            Action::AddTag => self.text("添加标签", "Add tags", "タグを追加", "新增標籤"),
            Action::RemoveTag => self.text("移除标签", "Remove tags", "タグを削除", "移除標籤"),
        }
    }
    fn effect(self, action: Action) -> &'static str {
        match action{
            Action::Publish=>self.text("立即公开服务器上的草稿，包括对已发布文章的修改。原排期将取消。","Publish the saved drafts now, including edits to live posts. This cancels their schedules.","公開中の記事の変更も含め、保存済みの下書きを今すぐ公開し、予約を解除します。","立即公開伺服器上的草稿，包含已發佈文章的修改。原排程將取消。"),
            Action::Draft=>self.text("撤下公开文章并取消排期。已保存的草稿会保留。","Take the posts offline and cancel schedules. Existing drafts are kept.","記事を非公開にし、予約を解除します。既存の下書きは残ります。","撤下公開文章並取消排程。已儲存的草稿會保留。"),
            Action::Delete=>self.text("原文、草稿和修订将一并移入回收站，30 天内可恢复。恢复后不会重新排期。","Posts, drafts and revisions can be restored for 30 days. Schedules will be lost.","記事、下書き、変更履歴は30日間復元可能です。予約は復元されません。","原文、草稿和修訂將一併移入回收站，30 天內可復原。復原後不會重新排程。"),
            Action::Pin|Action::Unpin=>self.text("仅调整展示顺序，草稿仍然保密。","Only the display order changes. Drafts stay private.","表示順のみ変更します。下書きは公開されません。","僅調整顯示順序，草稿仍然保密。"),
            _=>self.text("已发布的文章只改公开版，其余改草稿。变动会取消排期。","This updates live posts or, if offline, their drafts. Changes cancel schedules.","公開中は公開版、それ以外は下書きに反映します。変更した記事の予約は解除されます。","已發佈的文章只改公開版，其餘改草稿。變動會取消排程。"),
        }
    }

    fn batch_title(self) -> &'static str {
        self.text("批量操作", "Bulk actions", "一括操作", "批次操作")
    }
    fn batch_back(self) -> impl IntoView {
        view! {<a class="secondary" href=self.path(PATH)>{self.text("返回选择","Back to selection","選択に戻る","返回選擇")}</a>}
    }
}

fn token(row: &Entry) -> String {
    format!(
        "{}.{}.{}",
        row.id,
        row.revision,
        row.draft_version.unwrap_or_default()
    )
}

fn summary(l: Lang, row: &Entry) -> impl IntoView {
    let title = row
        .title
        .as_deref()
        .or(row.draft_title.as_deref())
        .filter(|s| !s.is_empty())
        .unwrap_or(&row.slug);
    let status = if row.published {
        l.text("已发布", "Live", "公開中", "已發佈")
    } else if row.title.is_some() {
        l.text("已撤下", "Offline", "非公開", "已撤下")
    } else {
        l.text("草稿", "Draft", "下書き", "草稿")
    };
    let pin = l.text("已置顶", "Pinned", "固定中", "已置頂");
    let draft = l.text("另有草稿", "Saved edits", "下書きあり", "另有草稿");
    view! {
        <span class="batch-summary"><strong>{title.to_owned()}</strong>
            <span class="meta">{format!("/{} · {status}",row.slug)}{row.is_pinned.then(||format!(" · {pin}"))}</span>
            {row.title.is_some().then_some(row.draft_title.as_ref()).flatten().map(|v|view!{<span class="draft-flag">{format!("{draft} · {v}")}</span>})}
            {row.scheduled_at.as_deref().map(|at|view!{<span class="draft-flag">{format!("{} · {} UTC",l.scheduled_label(),at.get(..19).unwrap_or(at).replace('T'," "))}</span>})}
        </span>
    }
}

fn stats(l: Lang, count: usize, skipped: usize) -> String {
    l.text(
        &format!("已更改 {count} 篇，未变更 {skipped} 篇。"),
        &format!("Changed {count} · Unchanged {skipped}"),
        &format!("{count} 件変更、{skipped} 件変更なし。"),
        &format!("已變更 {count} 篇，未變更 {skipped} 篇。"),
    )
    .to_owned()
}

impl Page<'_> {
    pub fn batch_list(self, data: BatchPage<'_>) -> String {
        let l = self.lang;
        let title = l.batch_title();
        let filters = [
            (Filter::All, "all", l.text("全部", "All", "すべて", "全部")),
            (
                Filter::Live,
                "live",
                l.text("已发布", "Live", "公開中", "已發佈"),
            ),
            (Filter::Drafts, "drafts", l.drafts_label()),
            (Filter::Scheduled, "scheduled", l.scheduled_label()),
        ];
        let mut path = PATH.to_owned();
        let links=filters.into_iter().map(|(f,key,label)|{
            let url=format!("{PATH}?filter={key}");
            if f==data.filter {path=url.clone();}
            view!{<a href=l.path(&url) aria-current=(f==data.filter).then_some("page")>{label}</a>}
        }).collect_view();
        let edit = l.text("编辑", "Edit", "編集", "編輯");
        let rows=data.rows.iter().map(|row|{
            let section=if row.draft_version.is_some(){"drafts"}else{"posts"};
            view!{<li>
                <label><input type="checkbox" name="item" value=token(row)/>{summary(l,row)}</label>
                <a href=l.path(&format!("/admin/{section}/{}/edit",row.slug))>{edit}</a>
            </li>}
        }).collect_view();
        let actions = ACTIONS
            .into_iter()
            .map(|(op, key)| view! {<option value=key>{l.action(op)}</option>})
            .collect_view();
        let categories = data
            .terms
            .iter()
            .filter(|t| t.kind == "category")
            .map(|c| view! {<option value=c.id>{l.term_name(&c.term).to_owned()}</option>})
            .collect_view();
        let tags=data.terms.iter().filter(|t|t.kind=="tag").map(|t|view!{<label><input type="checkbox" name="tag_ids" value=t.id/>{l.term_name(&t.term).to_owned()}</label>}).collect_view();
        let content=view!{<section class="manager bulk">
            {admin::management_nav(l,"/batch",None)}
            <h1>{title}</h1>
            <nav class="bulk-filters" aria-label=l.text("文章状态","Post status","記事の状態","文章狀態")>{links}</nav>
            {data.receipt.map(|(n,s)|view!{<p class="bulk-notice" role="status">{stats(l,n,s)}</p>})}
            {data.rows.is_empty().then(||view!{<p class="empty">{l.text("没有符合条件的文章。","No matching posts.","該当する記事はありません。","沒有符合條件的文章。")}</p>})}
            {(!data.rows.is_empty()).then(||view!{
            <form id="batch" action=l.path(PATH) method="post" autocomplete="off">
                <div class="bulk-tools">
                    <label class="choices">{l.text("操作","Action","操作","操作")}
                        <select name="action" required><option value="">{l.text("选择操作","Choose an action","操作を選択","選擇操作")}</option>{actions}</select>
                    </label>
                    <label class="choices bulk-category">{l.directory_name(Kind::Category)}
                        <select name="category_id"><option value="">{l.text("选择分类","Choose a category","カテゴリーを選択","選擇分類")}</option>{categories}</select>
                    </label>
                    <fieldset class="bulk-tags"><legend>{l.directory_name(Kind::Tag)}</legend><div class="tag-options">{tags}</div></fieldset>
                    <button class="primary" name="intent" value="review">{l.text("核对所选文章","Review selection","選択内容を確認","核對所選文章")}</button>
                </div>
                <div class="bulk-select" hidden>
                    <label><input type="checkbox" id="batch-all"/>{l.text("全选本页","Select this page","このページを全選択","全選本頁")}</label>
                    <span role="status">{l.text("已选 ","Selected ","選択中 ","已選 ")}<strong id="batch-count">"0"</strong>{format!(" / {}",data.rows.len())}</span>
                </div>
                <ul>{rows}</ul>
            </form>})}
            <div inner_html=pagination(l,&path,data.page,data.more)></div>
        </section>}.to_html();
        self.document(&list_path(&path, data.page), title, Scope::Admin, content)
    }

    pub fn batch_review(self, r: BatchReview<'_>) -> String {
        let l = self.lang;
        let title = l.action(r.action);
        let key = ACTIONS
            .iter()
            .find(|(a, _)| *a == r.action)
            .map_or("", |(_, key)| *key);
        let cancel = l.batch_back();
        let count = r.changes.len();
        let label = l.text("将更改", "Will change", "変更予定", "將變更");
        let same = l.text("保持不变", "Unchanged", "変更なし", "保持不變");
        let rows=r.rows.iter().map(|row|view!{<li>
            <input type="hidden" name="item" value=token(row)/>
            {summary(l,row)}
            <span class="bulk-result">{if r.changes.contains(&row.id){label}else{same}}</span>
        </li>}).collect_view();
        let terms=r.terms.iter().map(|t|view!{
            <input type="hidden" name=if t.kind=="tag"{"tag_ids"}else{"category_id"} value=t.id/>
            <strong class="bulk-term">{l.term_name(&t.term).to_owned()}</strong>
        }).collect_view();
        let content=view!{<section class="manager bulk">
            <h1>{title}</h1>
            <p class="bulk-notice">{l.effect(r.action)}</p>
            <form id="batch-confirm" method="post" action=l.path(PATH)>
                <input type="hidden" name="action" value=key/>
                {terms}
                <ul>{rows}</ul>
                <div class="bulk-buttons">
                    {cancel}
                    {(count>0).then(||view!{<button class=if r.action==Action::Delete{"danger"}else{"primary"} name="intent" value="confirm">
                        {format!("{} ({count})",l.text("确认操作","Confirm","確定","確認操作"))}
                    </button>})}
                </div>
            </form>
        </section>}.to_html();
        self.document(PATH, title, Scope::Admin, content)
    }

    pub fn batch_error(self, message: &str) -> String {
        let l = self.lang;
        let title = l.text(
            "整批未更改",
            "No changes made",
            "変更はありません",
            "整批未變更",
        );
        let content = view! {<section class="manager bulk"><h1>{title}</h1>
            <p role="alert" class="bulk-notice">{message}</p>{l.batch_back()}
        </section>}
        .to_html();
        self.document(PATH, title, Scope::Admin, content)
    }
}

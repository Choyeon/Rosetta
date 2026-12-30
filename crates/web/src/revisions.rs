//! Read-only Markdown comparison. Only the published comparison offers a restore.

use super::*;
use rosetta_database::{Revision, RevisionSummary};

#[derive(Clone, Copy)]
pub struct SelectedRevision {
    pub id: i64,
    pub number: i64,
}

pub enum Comparison<'a> {
    Published(&'a Post, &'a str),
    Saved(&'a Revision),
}

impl Lang {
    pub(super) fn history_label(self) -> &'static str {
        self.text("修订历史", "Revision history", "変更履歴", "修訂歷史")
    }
}

impl Page<'_> {
    pub fn history(
        self,
        slug: &str,
        title: &str,
        items: &[RevisionSummary],
        page: u32,
        more: bool,
        selected: Option<SelectedRevision>,
    ) -> String {
        let l = self.lang;
        let heading = l.history_label();
        let back = l.text("返回编辑", "Back to editor", "編集に戻る", "返回編輯");
        let empty = l.text(
            "修改标题或正文后，旧版本会保存在这里。",
            "When you edit the title or text, the previous version will appear here.",
            "タイトルや本文を変更すると、変更前の内容がここに保存されます。",
            "修改標題或內文後，舊版本會儲存在這裡。",
        );
        let compare = l.text("比较版本", "Compare", "比較する", "比較版本");
        let choose = l.text(
            "选择另一个版本与之比较",
            "Choose another revision to compare",
            "比較する別の版を選択",
            "選擇另一個版本進行比較",
        );
        let cancel = l.text(
            "取消比较",
            "Cancel comparison",
            "比較をキャンセル",
            "取消比較",
        );
        let review = l.text("查看", "Review", "確認", "檢視");
        let unit = l.text(" 字", " words", " 文字", " 字");
        let base = format!("/admin/posts/{slug}/revisions");
        let path = selected.map_or_else(|| base.clone(), |r| format!("{base}?compare={}", r.id));
        let rows = items.iter().map(|row| {
            let target = format!("{base}/{}", row.id);
            let chosen = selected.is_some_and(|r| r.id == row.id);
            let url = match selected {
                Some(r) if !chosen => format!("{base}/{}?compare={}", r.id, row.id),
                _ => target,
            };
            let action = if selected.is_some() && !chosen {compare} else {review};
            view! {
                <li class:chosen=chosen>
                    <div>
                        <a href=l.path(&url)>{row.title.as_str()}</a>
                        <div class="meta">"#"{row.revision_number}" · "{row.saved_at.as_str()}" UTC · "{row.word_count}{unit}</div>
                    </div>
                    <div class="revision-actions">
                        {(selected.is_none()).then(||view! {
                            <a href=l.path(&list_path(&format!("{base}?compare={}",row.id),page))>
                                {compare}
                            </a>
                        })}
                        <a class="secondary" href=l.path(&url)>{action}</a>
                    </div>
                </li>
            }
        }).collect_view();
        let content = view! {
            <section class="manager studio history">
                <a class="back" href=l.path(&format!("/admin/posts/{slug}/edit"))>"← "{back}</a>
                <h1>{heading}</h1>
                <p class="current-title">{title}</p>
                {items.is_empty().then(||view! {<p class="muted">{empty}</p>})}
                {selected.map(|r|view! {
                    <div class="row selection">
                        <span><strong>"#"{r.number}</strong>" · "{choose}</span>
                        <a href=l.path(&list_path(&base,page))>{cancel}</a>
                    </div>
                })}
                <ul>{rows}</ul>
                <div inner_html=pagination(l,&path,page,more)></div>
            </section>
        }
        .to_html();
        self.document(&list_path(&path, page), heading, Scope::Admin, content)
    }

    pub fn revision(self, slug: &str, snapshot: &Revision, other: Comparison<'_>) -> String {
        let l = self.lang;
        let history = l.history_label();
        let title = l.text("版本比较", "Compare revisions", "版の比較", "版本比較");
        let live = l.text("当前发布版", "Published now", "現在の公開版", "目前發佈版");
        let restore = l.text(
            "恢复此版本",
            "Restore this revision",
            "この版を復元",
            "還原此版本",
        );
        let confirm = l.text(
            "确认恢复并发布",
            "Restore and publish",
            "復元して公開",
            "確認還原並發佈",
        );
        let warning = l.text(
            "将立即发布所选版本的标题和正文。当前内容会存入历史，分类、标签和发布日期保持不变。",
            "This will publish the selected title and text immediately. The current text will be saved. The category, tags and publication date will stay the same.",
            "選んだタイトルと本文をすぐに公開します。現在の内容は履歴に保存され、カテゴリー、タグ、公開日は変わりません。",
            "將立即發佈所選版本的標題和內文。目前內容會儲存至歷史，分類、標籤和發佈日期保持不變。",
        );
        let same = l.text(
            "两个版本的标题和正文相同。",
            "Both versions have the same title and text.",
            "タイトルと本文は同じです。",
            "兩個版本的標題和內文相同。",
        );
        let review = l.text(
            "与当前发布版比较",
            "Compare with published",
            "公開版と比較",
            "與目前發佈版比較",
        );
        let base = format!("/admin/posts/{slug}/revisions");
        let target = format!("{base}/{}", snapshot.summary.id);
        let label = |r: &Revision| {
            format!(
                "#{} · {} UTC",
                r.summary.revision_number, r.summary.saved_at
            )
        };
        let (path, right, heading, body, token) = match other {
            Comparison::Published(post, token) => (
                target.clone(),
                live.to_owned(),
                &post.title,
                &post.body,
                Some(token),
            ),
            Comparison::Saved(r) => (
                format!("{target}?compare={}", r.summary.id),
                label(r),
                &r.summary.title,
                &r.body,
                None,
            ),
        };
        let changed = snapshot.summary.title != *heading || snapshot.body != *body;
        let (before_title, after_title) = highlight(&snapshot.summary.title, heading);
        let (before, after) = highlight(&snapshot.body, body);
        let content = view! {
            <section class="studio revision">
                <a class="back" href=l.path(&base)>"← "{history}</a>
                <h1>{title}</h1>
                {(!changed).then(||view!{ <p class="muted">{same}</p> })}
                <div class="comparison">
                    <section class="sheet">
                        <small>{label(snapshot)}</small>
                        <h2 inner_html=before_title></h2>
                        <div class="source" inner_html=before></div>
                    </section>
                    <section class="sheet">
                        <small>{right}</small>
                        <h2 inner_html=after_title></h2>
                        <div class="source" inner_html=after></div>
                    </section>
                </div>
                {token.filter(|_|changed).map(|version|view! {
                    <details class="restore-revision">
                        <summary>{restore}" #"{snapshot.summary.revision_number}</summary>
                        <form class="sheet" method="post" action=l.path(&format!("{target}/restore"))>
                            <input type="hidden" name="version" value=version/>
                            <p>{warning}</p>
                            <button type="submit" class="primary">{confirm}</button>
                        </form>
                    </details>
                })}
                {token.is_none().then(||view! {
                    <a class="secondary" href=l.path(&target)>{review}" · #"{snapshot.summary.revision_number}</a>
                })}
            </section>
        }.to_html();
        self.document(&path, title, Scope::Admin, content)
    }

    pub fn revision_conflict(self, slug: &str, id: i64) -> String {
        let l = self.lang;
        let heading = l.text(
            "文章已更新",
            "The post has changed",
            "記事が更新されました",
            "文章已更新",
        );
        let notice = l.text(
            "未执行恢复，请先查看最新内容。",
            "Nothing was restored. Review the latest text first.",
            "復元していません。最新の内容を確認してください。",
            "未執行還原，請先檢視最新內容。",
        );
        let review = l.text("重新比较", "Compare again", "再度比較", "重新比較");
        let path = format!("/admin/posts/{slug}/revisions/{id}");
        let content = view! {
            <section class="manager sheet">
                <h1>{heading}</h1><p role="alert">{notice}</p>
                <a href=l.path(&path)>{review}</a>
            </section>
        }
        .to_html();
        self.document(&path, heading, Scope::Admin, content)
    }
}

// Both sides always contain the exact source, including whitespace. Escape the
// text before adding markup. Bound work for manuscripts with many short lines.
fn highlight(left: &str, right: &str) -> (String, String) {
    let (mut before, mut after) = (String::new(), String::new());
    if left == right || left.lines().nth(500).is_some() || right.lines().nth(500).is_some() {
        mark_change(left, right, &mut before, &mut after);
        return (before, after);
    }
    let a: Vec<_> = left.split_inclusive('\n').collect();
    let b: Vec<_> = right.split_inclusive('\n').collect();
    let width = b.len() + 1;
    let mut common = vec![0u16; (a.len() + 1) * width];
    for i in (0..a.len()).rev() {
        for j in (0..b.len()).rev() {
            let k = i * width + j;
            common[k] = if a[i] == b[j] {
                1 + common[k + width + 1]
            } else {
                common[k + width].max(common[k + 1])
            };
        }
    }
    let (mut i, mut j, mut start_a, mut start_b) = (0, 0, 0, 0);
    while i < a.len() && j < b.len() {
        if a[i] == b[j] {
            mark_change(
                &a[start_a..i].concat(),
                &b[start_b..j].concat(),
                &mut before,
                &mut after,
            );
            let line = a[i].to_html();
            before.push_str(&line);
            after.push_str(&line);
            i += 1;
            j += 1;
            start_a = i;
            start_b = j;
        } else if common[(i + 1) * width + j] >= common[i * width + j + 1] {
            i += 1;
        } else {
            j += 1;
        }
    }
    mark_change(
        &a[start_a..].concat(),
        &b[start_b..].concat(),
        &mut before,
        &mut after,
    );
    (before, after)
}

fn mark_change(a: &str, b: &str, before: &mut String, after: &mut String) {
    fn equal_bytes(chars: impl Iterator<Item = (char, char)>) -> usize {
        chars
            .take_while(|(p, q)| p == q)
            .map(|(c, _)| c.len_utf8())
            .sum()
    }
    let start = equal_bytes(a.chars().zip(b.chars()));
    let tail = equal_bytes(a[start..].chars().rev().zip(b[start..].chars().rev()));
    for (source, html) in [(a, before), (b, after)] {
        let end = source.len() - tail;
        if start > 0 {
            html.push_str(&source[..start].to_html());
        }
        if start < end {
            html.push_str("<mark>");
            html.push_str(&source[start..end].to_html());
            html.push_str("</mark>");
        }
        if tail > 0 {
            html.push_str(&source[end..].to_html());
        }
    }
}

#[cfg(test)]
mod tests {
    use super::highlight;

    #[test]
    fn comparison_keeps_unicode_newlines_and_escapes_both_sides() {
        let (left, right) = highlight("\n雨☂\n<&>\n小河\n", "\n雨🌈\n<&>\n大河\n");
        assert_eq!(
            left,
            "\n雨<mark>☂</mark>\n&lt;&amp;&gt;\n<mark>小</mark>河\n"
        );
        assert_eq!(
            right,
            "\n雨<mark>🌈</mark>\n&lt;&amp;&gt;\n<mark>大</mark>河\n"
        );
        let (removed, empty) = highlight("</mark><img>", "");
        assert_eq!(removed, "<mark>&lt;/mark&gt;&lt;img&gt;</mark>");
        assert!(empty.is_empty());
    }

    #[test]
    fn long_source_uses_a_single_bounded_change_region() {
        let start = "开头\n".repeat(10_000);
        let (a, b) = highlight(&format!("{start}雪"), &format!("{start}晴"));
        assert_eq!(a, format!("{start}<mark>雪</mark>"));
        assert_eq!(b, format!("{start}<mark>晴</mark>"));
    }
}

//! Server-rendered UTC archives with a shared year and month navigation.

use rosetta_database::calendar::{MonthCount, YearCount};

use super::*;

fn month_name(lang: Lang, month: u8) -> &'static str {
    const ENGLISH: [&str; 12] = [
        "January",
        "February",
        "March",
        "April",
        "May",
        "June",
        "July",
        "August",
        "September",
        "October",
        "November",
        "December",
    ];
    const MONTHS: [&str; 12] = [
        "1月", "2月", "3月", "4月", "5月", "6月", "7月", "8月", "9月", "10月", "11月", "12月",
    ];
    let names = if lang == Lang::En { &ENGLISH } else { &MONTHS };
    month
        .checked_sub(1)
        .and_then(|i| names.get(usize::from(i)))
        .copied()
        .unwrap_or_default()
}

fn period_label(lang: Lang, date: &str, count: i64) -> String {
    match lang {
        Lang::En if count == 1 => format!("{date}, 1 post"),
        Lang::En => format!("{date}, {count} posts"),
        Lang::Ja => format!("{date}、記事{count}件"),
        _ => format!("{date}，{count} 篇文章"),
    }
}

fn period_name(lang: Lang, year: u16, month: Option<u8>) -> String {
    match (lang, month) {
        (Lang::En, Some(m)) => format!("{} {year:04}", month_name(lang, m)),
        (Lang::En, None) => format!("{year:04}"),
        (_, Some(m)) => format!("{year:04}年{m}月"),
        (_, None) => format!("{year:04}年"),
    }
}

fn path_for(year: u16, month: Option<u8>) -> String {
    match month {
        Some(m) => format!("/archive/{year:04}/{m:02}"),
        None => format!("/archive/{year:04}"),
    }
}

fn month_link(lang: Lang, year: u16, month: &MonthCount, active: &str) -> impl IntoView {
    let target = path_for(year, Some(month.month));
    let date = period_name(lang, year, Some(month.month));
    view! {
        <li>
            <a href=lang.path(&target) aria-current=(target == active).then_some("page")
               aria-label=period_label(lang, &date, month.count)>
                {month_name(lang, month.month)}<small>{month.count}</small>
            </a>
        </li>
    }
}

fn calendar_nav(lang: Lang, years: &[YearCount], active: &str) -> impl IntoView {
    let label = lang.text("按日期浏览", "Browse by date", "日付で探す", "按日期瀏覽");
    let rows = years
        .iter()
        .map(|year| {
            let path = path_for(year.year, None);
            let year_name = period_name(lang, year.year, None);
            let year_label = period_label(lang, &year_name, year.count);
            let months = year
                .months
                .iter()
                .map(|month| month_link(lang, year.year, month, active))
                .collect_view();
            view! {
                <li class="archive-year">
                    <a href=lang.path(&path) aria-current=(path == active).then_some("page")
                       aria-label=year_label>
                        <strong>{year_name}</strong><small>{year.count}</small>
                    </a>
                    <ul>{months}</ul>
                </li>
            }
        })
        .collect_view();
    view! { <nav class="calendar-links" aria-label=label><ul>{rows}</ul></nav> }
}

impl Page<'_> {
    /// Show every nonempty year and month followed by the current page of posts.
    pub fn calendar_index(
        self,
        years: &[YearCount],
        posts: &[Post],
        page: u32,
        more: bool,
    ) -> String {
        self.calendar_page("/archive", None, years, posts, page, more)
    }

    /// Keep all months of the selected year available when viewing one month.
    pub fn calendar_period(
        self,
        year: &YearCount,
        month: Option<u8>,
        posts: &[Post],
        page: u32,
        more: bool,
    ) -> String {
        let path = path_for(year.year, month);
        let heading = period_name(self.lang, year.year, month);
        self.calendar_page(
            &path,
            Some(&heading),
            std::slice::from_ref(year),
            posts,
            page,
            more,
        )
    }

    fn calendar_page(
        self,
        path: &str,
        period: Option<&str>,
        years: &[YearCount],
        posts: &[Post],
        page: u32,
        more: bool,
    ) -> String {
        let l = self.lang;
        let archive = l.text("文章归档", "Archive", "アーカイブ", "文章歸檔");
        let title = period.map(|date| format!("{archive} · {date}"));
        let empty = l.text(
            "还没有可归档的文章。",
            "Nothing to archive yet.",
            "アーカイブする記事はありません。",
            "還沒有可歸檔的文章。",
        );
        let content = view! {
            <section class="index">
                <h1>{period.unwrap_or(archive)}</h1>
                <div inner_html=public::sections(l, "/archive", None)></div>
                {(!years.is_empty()).then(|| calendar_nav(l, years, path))}
                {posts.is_empty().then(|| view! { <p class="muted">{empty}</p> })}
                {(!posts.is_empty()).then(|| view! {
                    <div inner_html=public::cards(l, posts, false)></div>
                    <div inner_html=pagination(l, path, page, more)></div>
                })}
            </section>
        }
        .to_html();
        self.document(
            &list_path(path, page),
            title.as_deref().unwrap_or(archive),
            Scope::Public,
            content,
        )
    }
}

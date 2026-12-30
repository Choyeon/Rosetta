//! CPU-only counterpart of recommendation.py::score_similar_posts.
//! Only text processing needs the blocking pool. Live scoring is bounded to 300 rows.

use regex::Regex;
use rosetta_database::Candidate;
use std::collections::BTreeMap;
use std::sync::LazyLock;
use unicode_normalization::UnicodeNormalization;

type Frequencies = BTreeMap<String, u32>;

fn terms(text: &str) -> Frequencies {
    static NOISE: LazyLock<Regex> = LazyLock::new(|| {
        Regex::new(r"(?s)\x60{3}.*?\x60{3}|\x60[^\x60]*\x60|!?\[[^\]]*\]\([^)]*\)|<[^>]+>").unwrap()
    });
    let normalized = text.nfkc().collect::<String>().to_lowercase();
    let plain = NOISE.replace_all(&normalized, " ");
    let mut tf = Frequencies::new();
    for word in
        plain.split(|c: char| !c.is_ascii_alphanumeric() && !('\u{c0}'..='\u{24f}').contains(&c))
    {
        if word.chars().nth(1).is_some() {
            *tf.entry(word.to_owned()).or_default() += 1;
        }
    }
    // As in the original tokenizer, pairs span punctuation and Latin words.
    let mut previous = None;
    for c in plain.chars().filter(|c| {
        matches!(c,
        '\u{3400}'..='\u{9fff}' | '\u{f900}'..='\u{faff}' |
        '\u{3040}'..='\u{30ff}' | '\u{ac00}'..='\u{d7af}')
    }) {
        if let Some(a) = previous {
            *tf.entry(format!("{a}{c}")).or_default() += 1;
        }
        previous = Some(c);
    }
    tf
}

fn similarities(docs: &[Frequencies]) -> Vec<f64> {
    // Count each distinct term once per document, including the anchor.
    let mut idf = BTreeMap::new();
    for term in docs.iter().flat_map(|tf| tf.keys()) {
        *idf.entry(term).or_insert(0.0) += 1.0;
    }
    for df in idf.values_mut() {
        *df = (docs.len() as f64 / (1.0 + *df)).ln_1p();
    }
    let norm = |tf: &Frequencies| {
        tf.iter()
            .map(|(term, &count)| (idf[term] * f64::from(count)).powi(2))
            .sum::<f64>()
            .sqrt()
    };
    let anchor = &docs[0];
    let baseline = norm(anchor);
    docs[1..]
        .iter()
        .map(|tf| {
            if baseline == 0.0 || tf.is_empty() {
                return 0.0;
            }
            let (a, b) = if tf.len() < anchor.len() {
                (tf, anchor)
            } else {
                (anchor, tf)
            };
            let dot = a
                .iter()
                .filter_map(|(term, &count)| {
                    b.get(term)
                        .map(|&n| f64::from(count) * f64::from(n) * idf[term].powi(2))
                })
                .sum::<f64>();
            let cosine = (dot / (baseline * norm(tf))).clamp(0.0, 1.0);
            let length = tf.values().sum::<u32>();
            let normalization = 0.25 + 0.75 * f64::from(length) / 1200.0;
            cosine / normalization.clamp(0.3, 1.0)
        })
        .collect()
}

fn score(
    tags: i64,
    other: i64,
    shared: i64,
    category: bool,
    text: f64,
    days: f64,
    heat: f64,
) -> f64 {
    let jaccard = shared as f64 / (tags + other - shared).max(1) as f64;
    let decay = (-0.06 * days).exp() + 0.05 * (-days / 30.0).exp();
    0.30 * jaccard + 0.20 * f64::from(category) + 0.30 * text + 0.12 * decay + 0.08 * heat
}

pub(super) fn text_scores(rows: &[Candidate], bodies: Vec<String>) -> Vec<f64> {
    let docs: Vec<_> = rows
        .iter()
        .zip(bodies)
        .map(|(row, body)| terms(&format!("{} {} {body}", row.title, row.excerpt)))
        .collect();
    similarities(&docs)
}

pub(super) fn order(rows: &[Candidate], text: &[f64], heat: &[f64]) -> Vec<usize> {
    debug_assert_eq!(text.len(), rows.len() - 1);
    debug_assert_eq!(heat.len(), text.len());
    let now = time::OffsetDateTime::now_utc().unix_timestamp_nanos() / 1000;
    let mut scores: Vec<_> = rows[1..]
        .iter()
        .enumerate()
        .map(|(i, row)| {
            let days = (now - i128::from(row.published_micros)).max(0) as f64 / 86_400_000_000.0;
            (
                i + 1,
                score(
                    rows[0].tag_count,
                    row.tag_count,
                    row.shared_tags,
                    row.same_category,
                    text[i],
                    days,
                    heat[i],
                ),
            )
        })
        .collect();
    // Stable sort preserves native publication time and row id on a tie.
    scores.sort_by(|a, b| b.1.total_cmp(&a.1));
    scores.into_iter().map(|(index, _)| index).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn similar_tokens_cover_cjk_nfkc_latin_and_markdown_noise() {
        assert_eq!(
            terms("中，Ｒｕｓｔ a 文 かナ 한글 café CAFÉ"),
            terms("rust 中文かナ한글 café café")
        );
        assert_eq!(terms("中x文 rust 2")["中文"], 1);
        assert_eq!(terms("CAFÉ café")["café"], 2);
        assert!(
            terms("<img> ![abc](file) [name](url) \x60code\x60 \x60\x60\x60foo\nbar\x60\x60\x60")
                .is_empty()
        );
    }

    #[test]
    fn similar_weights_include_document_frequency_length_and_tag_union() {
        let a = terms("red blue");
        let sims = similarities(&[a.clone(), a, terms("red"), terms("yellow"), terms("")]);
        let red = (5.0_f64 / 4.0).ln_1p();
        let blue = (5.0_f64 / 3.0).ln_1p();
        assert!((sims[0] - 1.0 / 0.3).abs() < 1e-12);
        assert!((sims[1] - red / red.hypot(blue) / 0.3).abs() < 1e-12);
        assert_eq!(&sims[2..], &[0.0, 0.0]);
        let long = terms(&"red ".repeat(1500));
        assert_eq!(similarities(&[terms("red"), long]), [1.0]);
        assert_eq!(similarities(&[terms(""), terms("red")]), [0.0]);
        assert!((score(2, 2, 1, true, 0.0, 0.0, 0.0) - 0.426).abs() < 1e-12);
        assert!(score(0, 0, 0, false, 0.0, 1.0, 0.0) > score(0, 0, 0, false, 0.0, 30.0, 0.0));
    }

    #[test]
    fn similar_heat_adds_at_most_eight_hundredths_without_rescaling_relevance() {
        let with_heat = |heat| score(2, 2, 1, true, 0.0, 0.0, heat);
        assert!((with_heat(0.75) - 0.486).abs() < 1e-12);
        assert!((with_heat(1.0) - 0.506).abs() < 1e-12);
        assert!(with_heat(1.0) < score(2, 2, 2, true, 0.0, 0.0, 0.0));
    }
}

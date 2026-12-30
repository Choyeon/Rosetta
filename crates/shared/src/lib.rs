//! Text metrics shared by the writing tools and both SQL backends.
#![forbid(unsafe_code)]

/// Each Han character counts separately; other alphanumeric runs count as words.
pub fn word_count(body: &str) -> i64 {
    let mut total = 0;
    let mut in_word = false;
    for ch in body.chars() {
        if matches!(ch, '\u{3400}'..='\u{4dbf}' | '\u{4e00}'..='\u{9fff}' | '\u{20000}'..='\u{2fa1f}')
        {
            total += 1;
            in_word = false;
        } else if ch.is_alphanumeric() {
            total += i64::from(!in_word);
            in_word = true;
        } else {
            in_word = false;
        }
    }
    total
}

#[cfg(test)]
mod tests {
    use super::word_count;

    #[test]
    fn mixed_scripts_match_the_stored_word_count() {
        assert_eq!(word_count("## Rust语言 🌱 2026\n𠀀+A"), 6);
        assert_eq!(word_count("… \n\t"), 0);
    }
}

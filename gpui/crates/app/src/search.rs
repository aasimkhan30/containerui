//! Matching what is typed in a search box, and marking it where it was found.

use std::ops::Range;

use gpui_kit::*;

use crate::theme::Palette;

/// The words of a search, in lower case.
pub fn words(query: &str) -> Vec<String> {
    query.to_lowercase().split_whitespace().map(String::from).collect()
}

/// Whether every word is somewhere in the text.
pub fn matches(words: &[String], text: &str) -> bool {
    let text = text.to_lowercase();
    words.iter().all(|w| text.contains(w.as_str()))
}

/// Where the words are in a text, in order and without overlaps.
pub fn ranges(text: &str, words: &[String]) -> Vec<Range<usize>> {
    let mut found: Vec<Range<usize>> = vec![];
    for word in words.iter().filter(|w| !w.is_empty()) {
        let mut from = 0;
        while let Some(r) = find(text, word, from) {
            from = r.end;
            found.push(r);
        }
    }
    found.sort_by_key(|r| (r.start, r.end));
    let mut out: Vec<Range<usize>> = vec![];
    for r in found {
        match out.last_mut() {
            Some(last) if r.start <= last.end => last.end = last.end.max(r.end),
            _ => out.push(r),
        }
    }
    out
}

/// The first place at or after `from` where the text, in lower case, reads `word`. Lower case can be
/// longer or shorter than the original, so this compares letter by letter to keep to its positions.
fn find(text: &str, word: &str, from: usize) -> Option<Range<usize>> {
    text[from..].char_indices().map(|(i, _)| from + i).find_map(|start| {
        let mut rest = word;
        for (i, c) in text[start..].char_indices() {
            for l in c.to_lowercase() {
                rest = rest.strip_prefix(l)?;
                if rest.is_empty() {
                    return Some(start..start + i + c.len_utf8());
                }
            }
        }
        None
    })
}

/// A text with the searched words marked.
pub fn marked(text: impl Into<SharedString>, words: &[String]) -> AnyElement {
    let text: SharedString = text.into();
    let found = ranges(&text, words);
    if found.is_empty() {
        return text.into_any_element();
    }
    let style = HighlightStyle { background_color: Some(Palette::mark()), ..Default::default() };
    StyledText::new(text).with_highlights(found.into_iter().map(|r| (r, style))).into_any_element()
}

#[cfg(test)]
mod tests {
    use super::{matches, ranges, words};

    fn found(text: &str, query: &str) -> Vec<String> {
        ranges(text, &words(query)).into_iter().map(|r| text[r].to_string()).collect()
    }

    #[test]
    fn every_word_is_marked_everywhere() {
        assert_eq!(found("Docker in WSL, docker", "dock wsl"), ["Dock", "WSL", "dock"]);
        assert_eq!(found("shop-api", "shop hop-a"), ["shop-a"]);
        assert!(found("shop-api", "").is_empty() && found("shop-api", "web").is_empty());
    }

    #[test]
    fn letters_that_change_length_in_lower_case_stay_whole() {
        // "İ" becomes two characters in lower case.
        assert_eq!(found("İstanbul", "stan"), ["stan"]);
        assert_eq!(found("aİb", "i"), ["İ"]);
        assert_eq!(found("naïve café", "café"), ["café"]);
    }

    #[test]
    fn all_words_have_to_match() {
        assert!(matches(&words("shop db"), "shop-db postgres:17"));
        assert!(!matches(&words("shop web"), "shop-db postgres:17"));
        assert!(matches(&[], "anything"));
    }
}

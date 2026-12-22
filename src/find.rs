//! Search and replace in the active text of a pane.

use regex::{NoExpand, Regex, RegexBuilder};
use std::ops::Range;

#[derive(Default)]
pub struct Find {
    pub open: bool,
    /// With the row to replace
    pub replace: bool,
    pub query: String,
    pub replacement: String,
    pub match_case: bool,
    pub regex: bool,
    /// Put the cursor into the search field in the next frame
    pub focus: bool,
    pattern: Option<Regex>,
    pub error: Option<String>,
    /// What `bytes` and `chars` were made for
    key: Option<Key>,
    pub bytes: Vec<Range<usize>>,
    pub chars: Vec<Range<usize>>,
}

/// Text (id and revision), query, match case, regular expression
type Key = (u64, u64, String, bool, bool);

impl Find {
    /// Searches `text`, which is revision `revision` of the document `id`.
    pub fn update(&mut self, id: u64, revision: u64, text: &str) {
        let key = (
            id,
            revision,
            self.query.clone(),
            self.match_case,
            self.regex,
        );
        if self.key.as_ref() == Some(&key) {
            return;
        }
        self.key = Some(key);
        self.bytes.clear();
        self.chars.clear();
        self.error = None;
        self.pattern = None;
        if self.query.is_empty() {
            return;
        }
        let pattern = if self.regex {
            self.query.clone()
        } else {
            regex::escape(&self.query)
        };
        let built = RegexBuilder::new(&pattern)
            .case_insensitive(!self.match_case)
            .multi_line(true)
            .build();
        let pattern = match built {
            Ok(pattern) => pattern,
            Err(e) => {
                let text = e.to_string();
                let last = text.lines().last().unwrap_or_default();
                self.error = Some(last.trim_start_matches("error: ").into());
                return;
            }
        };
        let (mut byte, mut index) = (0, 0);
        for m in pattern.find_iter(text).filter(|m| !m.is_empty()) {
            index += text[byte..m.start()].chars().count();
            let start = index;
            index += m.as_str().chars().count();
            byte = m.end();
            self.bytes.push(m.range());
            self.chars.push(start..index);
        }
        self.pattern = Some(pattern);
    }

    /// The match after the selection, or before it; starts over at the end.
    pub fn next(&self, sel: &Range<usize>, back: bool) -> Option<Range<usize>> {
        let found = if back {
            self.bytes.iter().rev().find(|m| m.end <= sel.start)
        } else {
            self.bytes
                .iter()
                .find(|m| m.start >= sel.end && (*m != sel || sel.is_empty()))
        };
        let around = if back {
            self.bytes.last()
        } else {
            self.bytes.first()
        };
        found.or(around).cloned()
    }

    /// The match at or after the start of the selection, while typing.
    pub fn nearest(&self, sel: &Range<usize>) -> Option<Range<usize>> {
        self.next(&(sel.start..sel.start), false)
    }

    /// Number of the selected match, from 1.
    pub fn current(&self, sel: &Range<usize>) -> Option<usize> {
        self.bytes.iter().position(|m| m == sel).map(|i| i + 1)
    }

    /// Replaces the match `at` and returns where the new text is.
    pub fn replace_one(&self, text: &mut String, at: Range<usize>) -> Range<usize> {
        let Some(captures) = self
            .pattern
            .as_ref()
            .and_then(|p| p.captures_at(text, at.start))
        else {
            return at;
        };
        let mut new = String::new();
        if self.regex {
            captures.expand(&self.replacement, &mut new);
        } else {
            new.clone_from(&self.replacement);
        }
        text.replace_range(at.clone(), &new);
        at.start..at.start + new.len()
    }

    pub fn replace_all(&self, text: &str) -> String {
        match &self.pattern {
            Some(p) if self.regex => p.replace_all(text, self.replacement.as_str()).into(),
            Some(p) => p.replace_all(text, NoExpand(&self.replacement)).into(),
            None => text.into(),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn find(query: &str, regex: bool, text: &str) -> Find {
        let mut find = Find {
            query: query.into(),
            regex,
            ..Default::default()
        };
        find.update(1, 1, text);
        find
    }

    #[test]
    fn finds_forward_back_and_around() {
        let f = find("a.", false, "äA. a. aa a.");
        assert_eq!(f.chars, [1..3, 4..6, 10..12]);
        assert_eq!(f.bytes, [2..4, 5..7, 11..13]);
        assert_eq!(f.next(&(2..4), false), Some(5..7));
        assert_eq!(f.next(&(11..13), false), Some(2..4));
        assert_eq!(f.next(&(2..4), true), Some(11..13));
        assert_eq!(f.nearest(&(5..7)), Some(5..7));
        assert_eq!(f.current(&(5..7)), Some(2));
    }

    #[test]
    fn replaces() {
        let mut f = find("(\\w)-(\\w)", true, "a-b c-d");
        f.replacement = "$2$1".into();
        assert_eq!(f.replace_all("a-b c-d"), "ba dc");
        let mut text = "a-b c-d".to_string();
        assert_eq!(f.replace_one(&mut text, 4..7), 4..6);
        assert_eq!(text, "a-b dc");
        let mut f = find("a", false, "aba");
        f.replacement = "$1".into();
        assert_eq!(f.replace_all("aba"), "$1b$1");
    }

    #[test]
    fn broken_and_empty_patterns() {
        assert!(find("(", true, "(").error.is_some());
        assert_eq!(find("(", false, "(").current(&(0..1)), Some(1));
        assert!(find("x*", true, "aaa").bytes.is_empty());
        assert_eq!(find("", false, "a").next(&(0..0), false), None);
    }
}

//! Syntax highlighting with Sublime Text grammars (syntect). A document's
//! lines keep the parser state behind them, so an edit only parses the
//! changed lines and those after it until the states agree again. Parsing has
//! a time budget per frame: a long file shows as plain text first.

use eframe::egui::Color32;
use std::hash::{DefaultHasher, Hash, Hasher};
use std::path::Path;
use std::sync::OnceLock;
use std::time::{Duration, Instant};
use syntect::highlighting::{
    FontStyle, HighlightIterator, HighlightState, Highlighter as Styler, Theme,
};
use syntect::parsing::{ParseState, ScopeStack, SyntaxReference, SyntaxSet};
use two_face::theme::EmbeddedThemeName;

/// Longer files are shown without colors.
pub const MAX_TEXT: usize = 1024 * 1024;
/// Longer lines (minified code) stay plain: parsing one could take seconds.
const MAX_LINE: usize = 4000;

struct Assets {
    syntaxes: SyntaxSet,
    dark: Theme,
    light: Theme,
}

fn assets() -> &'static Assets {
    static ASSETS: OnceLock<Assets> = OnceLock::new();
    ASSETS.get_or_init(|| {
        let themes = two_face::theme::extra();
        Assets {
            syntaxes: two_face::syntax::extra_newlines(),
            dark: themes.get(EmbeddedThemeName::MonokaiExtended).clone(),
            light: themes.get(EmbeddedThemeName::MonokaiExtendedLight).clone(),
        }
    })
}

pub type Syntax = &'static SyntaxReference;

/// The syntax for a file: by its name, its extension, or its first line
/// (such as `#!/bin/sh`).
pub fn syntax_for(path: Option<&Path>, text: &str) -> Syntax {
    let set = &assets().syntaxes;
    let part = |p: Option<&std::ffi::OsStr>| p.and_then(|s| s.to_str()).map(str::to_owned);
    part(path.and_then(Path::file_name))
        .and_then(|name| set.find_syntax_by_extension(&name))
        .or_else(|| {
            part(path.and_then(Path::extension)).and_then(|ext| set.find_syntax_by_extension(&ext))
        })
        .or_else(|| {
            let end = text.find('\n').unwrap_or(text.len()).min(200);
            text.get(..end)
                .and_then(|line| set.find_syntax_by_first_line(line))
        })
        .unwrap_or_else(|| set.find_syntax_plain_text())
}

/// The syntax of a Markdown code block, by the language after the fence.
pub fn syntax_for_language(language: &str) -> Syntax {
    let set = &assets().syntaxes;
    set.find_syntax_by_token(language)
        .unwrap_or_else(|| set.find_syntax_plain_text())
}

/// How a piece of text looks. `None`: the normal text color.
#[derive(Clone, Copy, PartialEq, Debug, Default)]
pub struct Look {
    pub color: Option<Color32>,
    pub italics: bool,
    pub underline: bool,
}

#[derive(Clone, PartialEq)]
struct State {
    parse: ParseState,
    style: HighlightState,
}

struct Line {
    hash: u64,
    len: usize,
    /// Lengths in bytes and looks; plain text until parsed
    spans: Vec<(usize, Look)>,
    /// The state behind this line, once parsed
    state: Option<Box<State>>,
}

pub struct Highlighter {
    syntax: Syntax,
    dark: bool,
    lines: Vec<Line>,
    /// Lines before this one are up to date
    verified: usize,
    /// Lines from `settled` to `known` follow from each other: once the state
    /// behind one of them comes out the same again, all up to `known` are
    /// up to date.
    settled: usize,
    known: usize,
}

fn hash(text: &str) -> u64 {
    let mut hasher = DefaultHasher::new();
    text.hash(&mut hasher);
    hasher.finish()
}

impl Highlighter {
    pub fn new(syntax: Syntax, dark: bool) -> Self {
        Self {
            syntax,
            dark,
            lines: Vec::new(),
            verified: 0,
            settled: 0,
            known: 0,
        }
    }

    pub fn matches(&self, syntax: Syntax, dark: bool) -> bool {
        std::ptr::eq(self.syntax, syntax) && self.dark == dark
    }

    /// Takes over an edited text: keeps the lines before and after the edit.
    pub fn set_text(&mut self, text: &str) {
        let new: Vec<(u64, usize)> = text
            .split_inclusive('\n')
            .map(|line| (hash(line), line.len()))
            .collect();
        let same = |(line, new): &(&Line, &(u64, usize))| (line.hash, line.len) == **new;
        let start = self.lines.iter().zip(&new).take_while(same).count();
        let rest = self.lines.len().min(new.len()) - start;
        let end = self
            .lines
            .iter()
            .rev()
            .zip(new.iter().rev())
            .take(rest)
            .take_while(same)
            .count();
        let (old_end, new_end) = (self.lines.len() - end, new.len() - end);
        if start == old_end && start == new_end {
            return;
        }
        let edited = new[start..new_end].iter().map(|&(hash, len)| Line {
            hash,
            len,
            spans: vec![(len, Look::default())],
            state: None,
        });
        self.lines.splice(start..old_end, edited);
        let moved = |i: usize| i - old_end + new_end;
        self.settled = if self.settled > old_end {
            moved(self.settled)
        } else {
            new_end
        };
        self.known = if self.known > old_end {
            moved(self.known)
        } else {
            self.known.min(start)
        };
        self.verified = self.verified.min(start);
    }

    /// Parses for up to `budget`; false if there is more to do.
    pub fn parse(&mut self, text: &str, budget: Duration) -> bool {
        if self.verified >= self.lines.len() {
            return true;
        }
        let started = Instant::now();
        let assets = assets();
        let theme = if self.dark {
            &assets.dark
        } else {
            &assets.light
        };
        let styler = Styler::new(theme);
        let normal = theme.settings.foreground;
        let mut state = match self.verified.checked_sub(1) {
            Some(i) => (**self.lines[i].state.as_ref().expect("line is parsed")).clone(),
            None => State {
                parse: ParseState::new(self.syntax),
                style: HighlightState::new(&styler, ScopeStack::new()),
            },
        };
        let skip: usize = self.lines[..self.verified].iter().map(|l| l.len).sum();
        for line_text in text[skip..].split_inclusive('\n') {
            let index = self.verified;
            let line = &mut self.lines[index];
            line.spans.clear();
            let ops = (line.len <= MAX_LINE)
                .then(|| state.parse.parse_line(line_text, &assets.syntaxes).ok())
                .flatten();
            match ops {
                Some(ops) => {
                    for (style, piece) in
                        HighlightIterator::new(&mut state.style, &ops, line_text, &styler)
                    {
                        let c = style.foreground;
                        let look = Look {
                            color: (Some(c) != normal).then(|| Color32::from_rgb(c.r, c.g, c.b)),
                            italics: style.font_style.contains(FontStyle::ITALIC),
                            underline: style.font_style.contains(FontStyle::UNDERLINE),
                        };
                        push_span(&mut line.spans, piece, look);
                    }
                }
                None => line.spans.push((line.len, Look::default())),
            }
            self.verified += 1;
            let unchanged = line.state.as_deref() == Some(&state);
            if unchanged && index >= self.settled && index < self.known {
                self.verified = self.known;
                self.settled = 0;
                // Anything after `known` goes on from there in the next call.
                return self.verified >= self.lines.len();
            }
            line.state = Some(Box::new(state.clone()));
            if started.elapsed() > budget {
                break;
            }
        }
        if self.verified >= self.known {
            self.known = self.verified;
            self.settled = 0;
        }
        self.verified >= self.lines.len()
    }

    pub fn is_finished(&self) -> bool {
        self.verified >= self.lines.len()
    }

    /// All pieces of the text in order.
    pub fn spans(&self) -> impl Iterator<Item = (usize, Look)> + '_ {
        self.lines.iter().flat_map(|l| l.spans.iter().copied())
    }
}

/// Adds a piece, joined with the one before if it looks the same (blanks
/// look like anything without an underline).
fn push_span(spans: &mut Vec<(usize, Look)>, piece: &str, look: Look) {
    let blank = !look.underline && piece.chars().all(char::is_whitespace);
    match spans.last_mut() {
        Some((len, last)) if *last == look || (blank && !last.underline) => *len += piece.len(),
        _ => spans.push((piece.len(), look)),
    }
}

/// Highlights a short text at once.
pub fn highlight(text: &str, syntax: Syntax, dark: bool) -> Vec<(usize, Look)> {
    let mut highlighter = Highlighter::new(syntax, dark);
    highlighter.set_text(text);
    highlighter.parse(text, Duration::from_millis(200));
    highlighter.spans().collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    const LONG: Duration = Duration::from_secs(60);

    fn rust() -> Syntax {
        syntax_for(Some(Path::new("/x/main.rs")), "")
    }

    #[test]
    fn finds_syntaxes() {
        assert_eq!(rust().name, "Rust");
        assert_eq!(syntax_for(Some(Path::new("Makefile")), "").name, "Makefile");
        assert_eq!(syntax_for(Some(Path::new("a.toml")), "").name, "TOML");
        assert_eq!(
            syntax_for(Some(Path::new("README.md")), "").name,
            "Markdown"
        );
        let shell = &syntax_for(None, "#!/bin/bash\n").name;
        assert!(shell.contains("bash"), "{shell}");
        assert_eq!(syntax_for(None, "hello").name, "Plain Text");
        // A cut inside a character must not panic
        syntax_for(None, &"ä".repeat(150));
        syntax_for(None, &format!("a{}", "ä".repeat(150)));
    }

    #[test]
    fn edits_give_the_same_result_as_a_fresh_start() {
        let mut lines: Vec<String> = (0..300)
            .map(|i| format!("fn f{i}() {{ let s = \"a{i}\"; }} // note\n"))
            .collect();
        let mut kept = Highlighter::new(rust(), true);
        kept.set_text(&lines.concat());
        kept.parse(&lines.concat(), LONG);
        // Small steps in between, so edits also hit half-parsed texts.
        let edits: [(usize, &str); 7] = [
            (200, "/* open\n"),
            (100, "let x = 1;\n"),
            (150, "close */\n"),
            (50, "\"open string\n"),
            (250, "*/ fn g() {}\n"),
            (0, "// first\n"),
            (299, "last"),
        ];
        for (at, text) in edits {
            lines[at] = text.into();
            kept.set_text(&lines.concat());
            kept.parse(&lines.concat(), Duration::ZERO);
        }
        lines.remove(120);
        lines.insert(30, "/*\n".into());
        let text = lines.concat();
        kept.set_text(&text);
        while !kept.parse(&text, Duration::ZERO) {}
        let fresh = {
            let mut h = Highlighter::new(rust(), true);
            h.set_text(&text);
            h.parse(&text, LONG);
            h
        };
        let (a, b): (Vec<_>, Vec<_>) = (kept.spans().collect(), fresh.spans().collect());
        assert_eq!(a, b);
        assert_eq!(a.iter().map(|s| s.0).sum::<usize>(), text.len());
    }

    #[test]
    fn small_edit_stops_early() {
        let text = "fn a() {}\n".repeat(2000);
        let mut h = Highlighter::new(rust(), false);
        h.set_text(&text);
        while !h.parse(&text, LONG) {}
        let edited = format!("let b = 2;\n{text}");
        h.set_text(&edited);
        assert_eq!(h.verified, 0);
        // One line for the edit, one to see that the state is the same.
        for _ in 0..3 {
            h.parse(&edited, Duration::ZERO);
        }
        assert_eq!(h.verified, 2001);
    }
}

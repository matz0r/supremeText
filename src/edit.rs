//! Changes to a text that the text field doesn't have itself: line commands,
//! indentation, and the Markdown buttons. All work on byte ranges: they get
//! the selection and return the new one.

use std::ops::Range;

pub type Selection = Range<usize>;

/// Byte offset of the character `index`.
pub fn byte_of(text: &str, index: usize) -> usize {
    text.char_indices()
        .nth(index)
        .map_or(text.len(), |(byte, _)| byte)
}

/// Character index at a byte offset.
pub fn char_of(text: &str, byte: usize) -> usize {
    text[..byte].chars().count()
}

/// The full lines the selection touches, without the last line's newline. A
/// selection that ends at the start of a line doesn't touch it.
fn lines_of(text: &str, sel: &Selection) -> Range<usize> {
    let start = text[..sel.start].rfind('\n').map_or(0, |i| i + 1);
    let last = if sel.end > sel.start && text[..sel.end].ends_with('\n') {
        sel.end - 1
    } else {
        sel.end
    };
    let end = text[last..].find('\n').map_or(text.len(), |i| last + i);
    start..end
}

/// Rewrites each selected line. The lines are selected afterwards; a plain
/// cursor stays where it is in its line.
fn map_lines(
    text: &mut String,
    sel: Selection,
    mut change: impl FnMut(usize, &str) -> String,
) -> Selection {
    let range = lines_of(text, &sel);
    let new = text[range.clone()]
        .split('\n')
        .enumerate()
        .map(|(i, line)| change(i, line))
        .collect::<Vec<_>>()
        .join("\n");
    let result = if sel.is_empty() {
        let from_end = range.end - sel.start;
        let mut at = range.start + new.len().saturating_sub(from_end);
        while !new.is_char_boundary(at - range.start) {
            at -= 1;
        }
        at..at
    } else {
        range.start..range.start + new.len()
    };
    text.replace_range(range, &new);
    result
}

fn indentation(line: &str) -> &str {
    &line[..line.len() - line.trim_start_matches([' ', '\t']).len()]
}

/// One level of indentation, as the text already uses it: a tab, or the
/// spaces of its first indented line. Four spaces if it has none.
pub fn indent_unit(text: &str) -> String {
    for line in text.lines().take(1000) {
        let indent = indentation(line);
        if indent.starts_with('\t') {
            return "\t".into();
        }
        if (2..=8).contains(&indent.len()) && indent.len() < line.len() {
            return indent.into();
        }
    }
    "    ".into()
}

/// The Tab key: indents the selected lines, or inserts up to the next stop.
pub fn indent(text: &mut String, sel: Selection) -> Selection {
    let unit = indent_unit(text);
    if text[sel.clone()].contains('\n') {
        return map_lines(text, sel, |_, line| {
            if line.is_empty() {
                String::new()
            } else {
                format!("{unit}{line}")
            }
        });
    }
    let line = lines_of(text, &sel);
    let fill = if unit == "\t" {
        unit
    } else {
        let column = text[line.start..sel.start].chars().count();
        " ".repeat(unit.len() - column % unit.len())
    };
    text.replace_range(sel.clone(), &fill);
    let at = sel.start + fill.len();
    at..at
}

pub fn unindent(text: &mut String, sel: Selection) -> Selection {
    let width = indent_unit(text).len().max(2);
    map_lines(text, sel, |_, line| {
        let spaces = line.len() - line.trim_start_matches(' ').len();
        line.strip_prefix('\t')
            .unwrap_or(&line[spaces.min(width)..])
            .into()
    })
}

pub fn duplicate_lines(text: &mut String, sel: Selection) -> Selection {
    let range = lines_of(text, &sel);
    let copy = format!("{}\n", &text[range.clone()]);
    text.insert_str(range.start, &copy);
    sel.start + copy.len()..sel.end + copy.len()
}

pub fn delete_lines(text: &mut String, sel: Selection) -> Selection {
    let mut range = lines_of(text, &sel);
    if range.end < text.len() {
        range.end += 1;
    } else if range.start > 0 {
        range.start -= 1;
    }
    text.replace_range(range.clone(), "");
    let at = text[..range.start].rfind('\n').map_or(0, |i| i + 1);
    let at = if text[range.start..].is_empty() {
        at
    } else {
        range.start
    };
    at..at
}

/// Moves the selected lines above the line before, or below the one after.
pub fn move_lines(text: &mut String, sel: Selection, up: bool) -> Selection {
    let range = lines_of(text, &sel);
    let moved = text[range.clone()].to_string();
    if up {
        if range.start == 0 {
            return sel;
        }
        let other = lines_of(text, &(range.start - 1..range.start - 1));
        let shift = range.start - other.start;
        let new = format!("{moved}\n{}", &text[other.clone()]);
        text.replace_range(other.start..range.end, &new);
        sel.start - shift..sel.end - shift
    } else {
        if range.end == text.len() {
            return sel;
        }
        let other = lines_of(text, &(range.end + 1..range.end + 1));
        let new = format!("{}\n{moved}", &text[other.clone()]);
        let shift = other.len() + 1;
        text.replace_range(range.start..other.end, &new);
        sel.start + shift..(sel.end + shift).min(text.len())
    }
}

/// The start of a comment that goes to the end of the line.
pub fn line_comment(syntax: &str) -> Option<&'static str> {
    let has = |names: &[&str]| names.iter().any(|n| syntax.contains(n));
    if has(&[
        "Bash",
        "Shell",
        "Python",
        "Ruby",
        "YAML",
        "TOML",
        "Makefile",
        "Dockerfile",
        "Perl",
        "CMake",
        "INI",
        "nginx",
        "GraphQL",
        "Elixir",
        "PowerShell",
        "Git",
        "DotENV",
        "Nix",
        "Terraform",
        "fstab",
        "Crystal",
        "Julia",
    ]) || syntax == "R"
    {
        Some("#")
    } else if has(&["SQL", "Lua", "Haskell", "Elm", "Ada"]) {
        Some("--")
    } else if has(&["Batch"]) {
        Some("REM")
    } else if has(&["LaTeX", "TeX", "Erlang", "MATLAB"]) {
        Some("%")
    } else if has(&["Lisp", "Clojure", "Assembly", "Scheme"]) {
        Some(";")
    } else if syntax == "PHP"
        || !has(&[
            "Plain",
            "Markdown",
            "HTML",
            "XML",
            "CSS",
            "JSON",
            "reStructured",
            "Diff",
            "CSV",
            "Log",
            "log",
        ])
    {
        Some("//")
    } else {
        None
    }
}

/// Comments the selected lines out, or back in if all of them are comments.
pub fn toggle_comment(text: &mut String, sel: Selection, token: &str) -> Selection {
    let selected = &text[lines_of(text, &sel)];
    let filled = || selected.lines().filter(|l| !l.trim().is_empty());
    let remove = filled().count() > 0 && filled().all(|l| l.trim_start().starts_with(token));
    let column = filled().map(|l| indentation(l).len()).min().unwrap_or(0);
    map_lines(text, sel, |_, line| {
        if line.trim().is_empty() {
            line.into()
        } else if remove {
            let (indent, rest) = line.split_at(indentation(line).len());
            let rest = &rest[token.len()..];
            format!("{indent}{}", rest.strip_prefix(' ').unwrap_or(rest))
        } else {
            format!("{}{token} {}", &line[..column], &line[column..])
        }
    })
}

/// The marker a list item or quote line starts with, after its indentation:
/// "- ", "3. ", "- [x] " or "> ".
pub fn list_marker(rest: &str) -> &str {
    let digits = rest.len() - rest.trim_start_matches(|c: char| c.is_ascii_digit()).len();
    let bullet = if (1..=9).contains(&digits)
        && (rest[digits..].starts_with(". ") || rest[digits..].starts_with(") "))
    {
        digits + 2
    } else if ["- ", "* ", "+ "].iter().any(|b| rest.starts_with(b)) {
        2
    } else if rest.starts_with("> ") {
        return &rest[..2];
    } else {
        return "";
    };
    let task = ["[ ] ", "[x] ", "[X] "]
        .iter()
        .any(|t| rest[bullet..].starts_with(t));
    &rest[..bullet + if task { 4 } else { 0 }]
}

/// The Enter key: keeps the indentation and, in Markdown, continues a list
/// or quote. Enter in an empty item ends the list.
pub fn new_line(text: &mut String, sel: Selection, markdown: bool) -> Selection {
    let start = lines_of(text, &(sel.start..sel.start)).start;
    let before = &text[start..sel.start];
    let indent = indentation(before);
    let marker = if markdown {
        list_marker(&before[indent.len()..])
    } else {
        ""
    };
    if !marker.is_empty() && before.len() == indent.len() + marker.len() && sel.is_empty() {
        let end = lines_of(text, &sel).end;
        if text[sel.start..end].trim().is_empty() {
            text.replace_range(start..end, "");
            return start..start;
        }
    }
    let next = match marker.find(['.', ')']) {
        Some(i) if marker.as_bytes()[0].is_ascii_digit() => {
            let number: u64 = marker[..i].parse().unwrap_or(0);
            format!("{}{}", number + 1, &marker[i..])
        }
        _ => marker.into(),
    }
    .replace("[x]", "[ ]")
    .replace("[X]", "[ ]");
    let insert = format!("\n{indent}{next}");
    text.replace_range(sel.clone(), &insert);
    let at = sel.start + insert.len();
    at..at
}

/// The Markdown buttons.
#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Markup {
    Bold,
    Italic,
    Strike,
    Code,
    Heading,
    Link,
    List,
    Task,
    Quote,
    Table,
}

impl Markup {
    /// What is put before and behind a text
    pub fn marker(self) -> Option<&'static str> {
        match self {
            Self::Bold => Some("**"),
            Self::Italic => Some("*"),
            Self::Strike => Some("~~"),
            Self::Code => Some("`"),
            _ => None,
        }
    }
}

pub fn markup(text: &mut String, sel: Selection, markup: Markup) -> Selection {
    match markup {
        Markup::Bold => wrap(text, sel, "**"),
        Markup::Italic => wrap(text, sel, "*"),
        Markup::Strike => wrap(text, sel, "~~"),
        Markup::Code if text[sel.clone()].contains('\n') => fence(text, sel),
        Markup::Code => wrap(text, sel, "`"),
        Markup::Heading => heading(text, sel),
        Markup::Link => link(text, sel),
        Markup::List => prefix(text, sel, "- "),
        Markup::Task => prefix(text, sel, "- [ ] "),
        Markup::Quote => quote(text, sel),
        Markup::Table => table(text, sel),
    }
}

/// Puts `marker` around the selection or the word at the cursor, or takes it
/// away if it is there. Without a word the cursor goes between two markers.
fn wrap(text: &mut String, mut sel: Selection, marker: &str) -> Selection {
    let cursor = sel.is_empty().then_some(sel.start);
    if cursor.is_some() {
        let word = |c: char| c.is_alphanumeric() || c == '_';
        let (before, after) = text.split_at(sel.start);
        sel.start = before.trim_end_matches(word).len();
        sel.end += after.len() - after.trim_start_matches(word).len();
    } else {
        // Markdown needs the markers right at the words.
        let selected = &text[sel.clone()];
        let end = sel.start + selected.trim_end().len();
        let start = sel.start + (selected.len() - selected.trim_start().len());
        if start < end {
            sel = start..end;
        }
    }
    let c = marker.chars().next().expect("marker is not empty");
    let count = |len: usize| {
        // "***" is both bold and italic; a single "*" is not bold.
        if marker.len() == 1 && c == '*' {
            len % 2 == 1
        } else {
            len >= marker.len()
        }
    };
    let m = marker.len();
    // Markers inside the selection
    let selected = &text[sel.clone()];
    let left = selected.len() - selected.trim_start_matches(c).len();
    let right = selected.len() - selected.trim_end_matches(c).len();
    if left < selected.len() && count(left) && count(right) {
        text.replace_range(sel.end - m..sel.end, "");
        text.replace_range(sel.start..sel.start + m, "");
        return sel.start..sel.end - 2 * m;
    }
    // Markers around it
    let (before, after) = (&text[..sel.start], &text[sel.end..]);
    let left = before.len() - before.trim_end_matches(c).len();
    let right = after.len() - after.trim_start_matches(c).len();
    if count(left) && count(right) {
        text.replace_range(sel.end..sel.end + m, "");
        text.replace_range(sel.start - m..sel.start, "");
        return match cursor {
            Some(at) => at - m..at - m,
            None => sel.start - m..sel.end - m,
        };
    }
    text.insert_str(sel.end, marker);
    text.insert_str(sel.start, marker);
    match cursor {
        Some(at) => at + m..at + m,
        None => sel.start + m..sel.end + m,
    }
}

/// A code block around the selected lines.
fn fence(text: &mut String, sel: Selection) -> Selection {
    let range = lines_of(text, &sel);
    text.insert_str(range.end, "\n```");
    text.insert_str(range.start, "```\n");
    // The cursor goes where the language is typed.
    range.start + 3..range.start + 3
}

/// Cycles through #, ##, ### and no heading.
fn heading(text: &mut String, sel: Selection) -> Selection {
    map_lines(text, sel, |_, line| {
        let level = line.len() - line.trim_start_matches('#').len();
        let is_heading = level > 0 && (line.len() == level || line[level..].starts_with(' '));
        match level {
            1 | 2 if is_heading => format!("#{line}"),
            _ if is_heading => line[level..].trim_start().into(),
            _ => format!("# {line}"),
        }
    })
}

fn link(text: &mut String, sel: Selection) -> Selection {
    let selected = text[sel.clone()].to_string();
    let is_url = ["http://", "https://", "mailto:"]
        .iter()
        .any(|s| selected.starts_with(s));
    let (label, url) = if is_url {
        ("text", selected.as_str())
    } else if selected.is_empty() {
        ("text", "https://")
    } else {
        (selected.as_str(), "https://")
    };
    text.replace_range(sel.clone(), &format!("[{label}]({url})"));
    // Select what is left to type.
    let label_start = sel.start + 1;
    if is_url || selected.is_empty() {
        label_start..label_start + label.len()
    } else {
        let url_start = label_start + label.len() + 2;
        url_start..url_start + url.len()
    }
}

/// Turns the lines into list items, or back if all of them already are.
fn prefix(text: &mut String, sel: Selection, marker: &str) -> Selection {
    let bare = |line: &str| {
        let indent = indentation(line).to_string();
        let old = list_marker(&line[indent.len()..]).to_string();
        let old = if old == "> " { String::new() } else { old };
        let rest = line[indent.len() + old.len()..].to_string();
        (indent, old, rest)
    };
    let lines = &text[lines_of(text, &sel)];
    let single = !lines.contains('\n');
    let filled = || lines.lines().filter(|l| !l.trim().is_empty());
    let same = |old: &str| old.len() == marker.len() && old.starts_with(['-', '*', '+']);
    let remove = filled().count() > 0 && filled().all(|l| same(&bare(l).1));
    map_lines(text, sel, |_, line| {
        if line.trim().is_empty() && !single {
            return line.into();
        }
        let (indent, _, rest) = bare(line);
        format!("{indent}{}{rest}", if remove { "" } else { marker })
    })
}

fn quote(text: &mut String, sel: Selection) -> Selection {
    let lines = &text[lines_of(text, &sel)];
    let remove = lines.split('\n').all(|l| l.starts_with('>'));
    map_lines(text, sel, |_, line| {
        if remove {
            let rest = &line[1..];
            rest.strip_prefix(' ').unwrap_or(rest).into()
        } else {
            format!("> {line}")
        }
    })
}

/// An empty table below the current line, with a blank line before it.
fn table(text: &mut String, sel: Selection) -> Selection {
    const TABLE: &str = "| Column | Column |\n| --- | --- |\n|  |  |\n";
    let line = lines_of(text, &(sel.end..sel.end));
    let gap = if !text[line.clone()].trim().is_empty() {
        "\n\n"
    } else if text[..line.start].is_empty() || text[..line.start].ends_with("\n\n") {
        ""
    } else {
        "\n"
    };
    text.insert_str(line.end, &format!("{gap}{TABLE}"));
    let first = line.end + gap.len() + 2;
    first..first + "Column".len()
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Runs `change` on a text whose selection is between two `|`, or at one.
    fn run(marked: &str, change: impl FnOnce(&mut String, Selection) -> Selection) -> String {
        let start = marked.find('¦').unwrap();
        let mut text = marked.replacen('¦', "", 1);
        let end = text.find('¦').unwrap_or(start);
        let mut text = std::mem::take(&mut text).replacen('¦', "", 1);
        let sel = change(&mut text, start..end);
        text.insert(sel.end, '¦');
        if !sel.is_empty() {
            text.insert(sel.start, '¦');
        }
        text
    }

    fn md(marked: &str, m: Markup) -> String {
        run(marked, |t, s| markup(t, s, m))
    }

    #[test]
    fn wraps_and_unwraps() {
        assert_eq!(md("a ¦word¦ b", Markup::Bold), "a **¦word¦** b");
        assert_eq!(md("a **¦word¦** b", Markup::Bold), "a ¦word¦ b");
        assert_eq!(md("a ¦**word**¦ b", Markup::Bold), "a ¦word¦ b");
        assert_eq!(md("a wö¦rd b", Markup::Bold), "a **wö¦rd** b");
        assert_eq!(md("a **wö¦rd** b", Markup::Bold), "a wö¦rd b");
        assert_eq!(md("a ¦ b", Markup::Strike), "a ~~¦~~ b");
        assert_eq!(md("a ~~¦~~ b", Markup::Strike), "a ¦ b");
        assert_eq!(md("¦word ¦b", Markup::Italic), "*¦word¦* b");
    }

    #[test]
    fn italic_and_bold_combine() {
        assert_eq!(md("**¦word¦**", Markup::Italic), "***¦word¦***");
        assert_eq!(md("***¦word¦***", Markup::Italic), "**¦word¦**");
        assert_eq!(md("***¦word¦***", Markup::Bold), "*¦word¦*");
        assert_eq!(md("*¦word¦*", Markup::Bold), "***¦word¦***");
    }

    #[test]
    fn code_and_links() {
        assert_eq!(md("¦x¦", Markup::Code), "`¦x¦`");
        assert_eq!(md("¦a\nb¦\nc", Markup::Code), "```¦\na\nb\n```\nc");
        assert_eq!(md("¦site¦", Markup::Link), "[site](¦https://¦)");
        assert_eq!(md("¦https://a.b¦", Markup::Link), "[¦text¦](https://a.b)");
        assert_eq!(md("¦", Markup::Link), "[¦text¦](https://)");
    }

    #[test]
    fn headings_cycle() {
        assert_eq!(md("Ti¦tle", Markup::Heading), "# Ti¦tle");
        assert_eq!(md("# Ti¦tle", Markup::Heading), "## Ti¦tle");
        assert_eq!(md("### ¦Title", Markup::Heading), "¦Title");
        assert_eq!(md("#¦tag", Markup::Heading), "# #¦tag");
        assert_eq!(md("¦", Markup::Heading), "# ¦");
    }

    #[test]
    fn list_buttons() {
        assert_eq!(md("¦a\n\n  b¦", Markup::List), "¦- a\n\n  - b¦");
        assert_eq!(md("¦- a\n  * b¦", Markup::List), "¦a\n  b¦");
        assert_eq!(md("¦1. a\n- b¦", Markup::Task), "¦- [ ] a\n- [ ] b¦");
        assert_eq!(md("- [x] a¦", Markup::Task), "a¦");
        assert_eq!(md("- [x] a¦", Markup::List), "- a¦");
        assert_eq!(md("¦", Markup::List), "- ¦");
        assert_eq!(md("¦a\n\nb¦", Markup::Quote), "¦> a\n> \n> b¦");
        assert_eq!(md("¦> a\n>\n> b¦", Markup::Quote), "¦a\n\nb¦");
    }

    #[test]
    fn table_gets_a_blank_line_before() {
        let table = "| ¦Column¦ | Column |\n| --- | --- |\n|  |  |\n";
        assert_eq!(md("te¦xt", Markup::Table), format!("text\n\n{table}"));
        assert_eq!(md("text\n¦", Markup::Table), format!("text\n\n{table}"));
        assert_eq!(md("¦", Markup::Table), table);
    }

    #[test]
    fn enter_continues() {
        let enter = |t: &str| run(t, |t, s| new_line(t, s, true));
        assert_eq!(enter("  - a¦"), "  - a\n  - ¦");
        assert_eq!(enter("- [x] a¦\nb"), "- [x] a\n- [ ] ¦\nb");
        assert_eq!(enter("9. a¦"), "9. a\n10. ¦");
        assert_eq!(enter("- a\n- ¦\nb"), "- a\n¦\nb");
        assert_eq!(enter("> a¦"), "> a\n> ¦");
        assert_eq!(enter("¦- a"), "\n¦- a");
        assert_eq!(enter("2024 was¦"), "2024 was\n¦");
        assert_eq!(enter("a¦bc¦d"), "a\n¦d");
        let plain = |t: &str| run(t, |t, s| new_line(t, s, false));
        assert_eq!(plain("\t- a¦"), "\t- a\n\t¦");
    }

    #[test]
    fn indents() {
        assert_eq!(run("ab¦c", indent), "ab  ¦c");
        assert_eq!(run("\ta\nb¦c", indent), "\ta\nb\t¦c");
        assert_eq!(run("¦a\n\nb¦\nc", indent), "¦    a\n\n    b¦\nc");
        assert_eq!(run("¦a\n¦b", indent), "¦    a¦\nb");
        assert_eq!(run("      ¦a", unindent), "¦a");
        assert_eq!(run("¦\ta\n  b\nc¦", unindent), "¦a\nb\nc¦");
        assert_eq!(indent_unit("a\n  b\n    c"), "  ");
    }

    #[test]
    fn line_commands() {
        assert_eq!(run("a\nb¦b\nc", duplicate_lines), "a\nbb\nb¦b\nc");
        assert_eq!(run("a\nb¦b\nc", delete_lines), "a\n¦c");
        assert_eq!(run("a\nb¦b", delete_lines), "¦a");
        assert_eq!(run("¦", delete_lines), "¦");
        assert_eq!(
            run("a\n¦b\nc¦\nd", |t, s| move_lines(t, s, true)),
            "¦b\nc¦\na\nd"
        );
        assert_eq!(
            run("a\n¦b\nc¦\nd", |t, s| move_lines(t, s, false)),
            "a\nd\n¦b\nc¦"
        );
        assert_eq!(run("a¦\nb", |t, s| move_lines(t, s, true)), "a¦\nb");
        assert_eq!(run("¦a\n¦b", |t, s| move_lines(t, s, false)), "b\n¦a¦");
    }

    #[test]
    fn comments() {
        let toggle = |t: &str| run(t, |t, s| toggle_comment(t, s, "//"));
        assert_eq!(toggle("¦  a\n\n    b¦"), "¦  // a\n\n  //   b¦");
        assert_eq!(toggle("¦  // a\n\n  //   b¦"), "¦  a\n\n    b¦");
        assert_eq!(line_comment("Rust"), Some("//"));
        assert_eq!(line_comment("Python"), Some("#"));
        assert_eq!(line_comment("Markdown"), None);
    }

    #[test]
    fn offsets() {
        assert_eq!(byte_of("äb", 1), 2);
        assert_eq!(byte_of("äb", 9), 3);
        assert_eq!(char_of("äb", 2), 1);
    }
}

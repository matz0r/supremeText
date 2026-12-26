//! Markdown that looks formatted while it is edited. The text field needs
//! every character of the text in its layout, so marks such as `**` are not
//! left out but laid out so small that they take no space. Marks that stand
//! for something (bullets, boxes, lines) keep their place, invisible, and
//! that something is painted over them.

use crate::edit;
use crate::highlight;
use crate::markdown;
use crate::style;
use eframe::egui::{
    self, Color32, FontFamily, FontId, Stroke, TextFormat, Ui,
    text::{LayoutJob, LayoutSection},
};
use pulldown_cmark::{
    Alignment, BlockQuoteKind, CodeBlockKind, Event, Options, Parser, Tag, TagEnd,
};
use std::ops::Range;

/// Longer texts are shown with their marks: each change formats all of it.
pub const MAX_TEXT: usize = 300 * 1024;
pub const BODY: f32 = 15.;
/// Around the cells of a table
const PAD: f32 = 6.;
const ROW_HEIGHT: f32 = 30.;
/// Height of a code block's hidden fences: the room above and below the code
pub const FENCE: f32 = 8.;

#[derive(Clone, Copy, PartialEq, Debug)]
pub enum HiddenKind {
    /// `**` and the like, within a line
    Inline,
    /// At the start of a line: `# `, `- [ ] `, `> `
    Prefix,
    /// A whole line, such as the fence of a code block
    Line,
}

#[derive(Clone, PartialEq, Debug)]
pub struct Hidden {
    pub range: Range<usize>,
    pub kind: HiddenKind,
}

/// What is painted at a place in the text
#[derive(Clone, PartialEq, Debug)]
pub enum Paint {
    Bullet,
    Task(bool),
    /// The bar of a quote or an alert
    Quote(Option<BlockQuoteKind>),
    /// "Tip" and the like, over the letters of `[!TIP]`
    Alert(BlockQuoteKind),
    /// Background of `code` within a line
    InlineCode,
    Rule,
    /// Background of a code block's lines
    Code,
    /// Borders of a table row at its `|`; the header is row 0
    Row {
        pipes: Vec<usize>,
        index: usize,
    },
}

#[derive(Clone, PartialEq, Default, Debug)]
struct Look {
    heading: u8,
    bold: bool,
    italic: bool,
    strike: bool,
    mono: bool,
    link: bool,
    weak: bool,
    underline: bool,
    /// In a table: a higher line
    cell: bool,
    /// Takes no space
    hidden: bool,
    /// Hidden, but with some height
    fence: bool,
    /// Takes its space, but isn't drawn
    clear: bool,
    color: Option<Color32>,
}

struct Table {
    /// Cells of each row: from behind a `|` to the next one
    rows: Vec<Vec<Range<usize>>>,
    align: Vec<Alignment>,
}

pub struct Live {
    looks: Vec<Look>,
    /// Index into `looks` for each byte
    map: Vec<u16>,
    /// In order, without overlaps
    pub hidden: Vec<Hidden>,
    pub paint: Vec<(Range<usize>, Paint)>,
    pub links: Vec<(Range<usize>, String)>,
    /// Hidden marks that belong together, before and behind their text
    pairs: Vec<(Range<usize>, Range<usize>)>,
    tables: Vec<Table>,
}

impl Live {
    pub fn new(text: &str, dark: bool) -> Self {
        let mut live = Self {
            looks: vec![Look::default()],
            map: vec![0; text.len()],
            hidden: Vec::new(),
            paint: Vec::new(),
            links: Vec::new(),
            pairs: Vec::new(),
            tables: Vec::new(),
        };
        live.parse(text, dark);
        live.hidden.retain(|h| !h.range.is_empty());
        live.hidden.sort_by_key(|h| (h.range.start, h.range.end));
        let mut end = 0;
        live.hidden.retain(|h| {
            let keep = h.range.start >= end;
            if keep {
                end = h.range.end;
            }
            keep
        });
        live.paint.sort_by_key(|p| p.0.start);
        live
    }

    fn look(&mut self, range: Range<usize>, change: impl Fn(&mut Look)) {
        let mut at = range.start;
        while at < range.end {
            let old = self.map[at];
            let run = self.map[at..range.end]
                .iter()
                .take_while(|&&i| i == old)
                .count();
            let mut look = self.looks[old as usize].clone();
            change(&mut look);
            let new = match self.looks.iter().position(|l| *l == look) {
                Some(i) => i as u16,
                None => {
                    self.looks.push(look);
                    (self.looks.len() - 1) as u16
                }
            };
            self.map[at..at + run].fill(new);
            at += run;
        }
    }

    fn hide(&mut self, range: Range<usize>, kind: HiddenKind) {
        if range.start < range.end {
            self.look(range.clone(), |l| l.hidden = true);
            self.hidden.push(Hidden { range, kind });
        }
    }

    fn hide_pair(&mut self, before: Range<usize>, behind: Range<usize>) {
        if !before.is_empty() && !behind.is_empty() {
            self.pairs.push((before.clone(), behind.clone()));
        }
        self.hide(before, HiddenKind::Inline);
        self.hide(behind, HiddenKind::Inline);
    }

    fn clear(&mut self, range: Range<usize>, paint: Paint) {
        self.look(range.clone(), |l| l.clear = true);
        self.paint.push((range, paint));
    }

    fn parse(&mut self, text: &str, dark: bool) {
        let options = Options::ENABLE_TABLES
            | Options::ENABLE_STRIKETHROUGH
            | Options::ENABLE_TASKLISTS
            | Options::ENABLE_GFM;
        // Open elements, and the range of what is directly or deeper in them
        let mut open: Vec<(Tag, Range<usize>, Option<Range<usize>>)> = Vec::new();
        let mut text_end = 0;
        let mut item = 0..0;
        for (event, range) in Parser::new_ext(text, options).into_offset_iter() {
            if !matches!(event, Event::End(_))
                && let Some((_, _, inner)) = open.last_mut()
            {
                let start = inner.as_ref().map_or(range.start, |r| r.start);
                *inner = Some(start..range.end);
            }
            let in_link = open
                .iter()
                .any(|(t, ..)| matches!(t, Tag::Link { .. } | Tag::Image { .. }));
            match event {
                Event::Start(tag) => {
                    match &tag {
                        Tag::Item => item = self.item(text, &range),
                        Tag::BlockQuote(kind) => self.quote(text, &range, *kind),
                        Tag::CodeBlock(kind) => self.code_block(text, &range, kind, dark),
                        Tag::Table(align) => self.table(text, &range, align),
                        _ => {}
                    }
                    open.push((tag, range, None));
                }
                Event::End(end) => {
                    if let Some((tag, range, inner)) = open.pop() {
                        self.element(text, tag, range, inner);
                    }
                    if end == TagEnd::CodeBlock {
                        text_end = range.end;
                    }
                }
                Event::Code(_) => {
                    let ticks = text[range.clone()]
                        .bytes()
                        .take_while(|&b| b == b'`')
                        .count();
                    self.look(range.clone(), |l| l.mono = true);
                    let code = range.start + ticks..range.end - ticks;
                    self.paint.push((code, Paint::InlineCode));
                    self.hide_pair(
                        range.start..range.start + ticks,
                        range.end - ticks..range.end,
                    );
                }
                Event::Text(_) => {
                    let in_code = matches!(open.last(), Some((Tag::CodeBlock(_), ..)));
                    if !in_code {
                        // The backslash of \*
                        let before = range.start.wrapping_sub(1);
                        if range.start > text_end && text.as_bytes().get(before) == Some(&b'\\') {
                            self.hide(before..range.start, HiddenKind::Inline);
                        }
                        let mut at = range.start;
                        while !in_link
                            && let Some(found) = markdown::bare_link(&text[at..range.end])
                        {
                            let found = at + found.start..at + found.end;
                            self.look(found.clone(), |l| l.link = true);
                            let url = &text[found.clone()];
                            let url = if url.starts_with("www.") {
                                format!("http://{url}")
                            } else {
                                url.into()
                            };
                            at = found.end;
                            self.links.push((found, url));
                        }
                    }
                    text_end = range.end;
                }
                Event::Html(_) | Event::InlineHtml(_) => self.look(range, |l| {
                    l.weak = true;
                    l.mono = true;
                }),
                Event::TaskListMarker(checked) => {
                    // The box replaces the bullet.
                    self.paint
                        .retain(|(r, p)| *p != Paint::Bullet || r.start != item.start);
                    self.look(item.clone(), |l| l.clear = false);
                    self.look(item.start..range.start, |l| l.hidden = true);
                    self.look(range.clone(), |l| l.mono = true);
                    for hidden in &mut self.hidden {
                        if hidden.range.start == item.start && hidden.kind == HiddenKind::Prefix {
                            let space = text[range.end..].starts_with(' ') as usize;
                            hidden.range.end = range.end + space;
                        }
                    }
                    self.clear(range, Paint::Task(checked));
                }
                // "****" is where the Bold button waits for text.
                Event::Rule if !text[range.clone()].starts_with("****") => {
                    let end = range.start + text[range.clone()].trim_end().len();
                    self.clear(range.start..end, Paint::Rule);
                }
                _ => {}
            }
        }
    }

    /// Looks and marks of an element whose content is known.
    fn element(&mut self, text: &str, tag: Tag, range: Range<usize>, inner: Option<Range<usize>>) {
        let mark = |len: usize| (range.start + len, range.end.saturating_sub(len));
        match tag {
            Tag::Strong | Tag::Emphasis | Tag::Strikethrough => {
                let len = match tag {
                    Tag::Strong => 2,
                    Tag::Emphasis => 1,
                    _ if text[range.clone()].starts_with("~~") => 2,
                    _ => 1,
                };
                self.look(range.clone(), |l| match tag {
                    Tag::Strong => l.bold = true,
                    Tag::Emphasis => l.italic = true,
                    _ => l.strike = true,
                });
                let (start, end) = mark(len);
                self.hide_pair(range.start..start, end..range.end);
            }
            Tag::Link { dest_url, .. } | Tag::Image { dest_url, .. } => {
                // Without a text there would be nothing left to see.
                let Some(inner) = inner else {
                    self.look(range, |l| l.link = true);
                    return;
                };
                self.look(inner.clone(), |l| l.link = true);
                self.hide_pair(range.start..inner.start, inner.end..range.end);
                self.links.push((inner, dest_url.to_string()));
            }
            Tag::Heading { level, .. } => {
                let Some(inner) = inner else {
                    return;
                };
                let after = inner.end..range.start + text[range.clone()].trim_end().len();
                let after = after.start..after.end.max(after.start);
                if text[range.clone()].starts_with('#') {
                    self.hide(range.start..inner.start, HiddenKind::Prefix);
                    if text[after.clone()].contains('#') {
                        self.hide(after, HiddenKind::Inline);
                    }
                } else if let Some(i) = text[after.clone()].find('\n') {
                    // Underlined with === or ---; a single - may become a list.
                    let line = after.start + i + 1..after.end;
                    if text[line.clone()].trim().len() < 3 {
                        return;
                    }
                    let end = line_end(text, line.start);
                    self.hide(line.start..end, HiddenKind::Line);
                }
                self.look(inner, |l| l.heading = level as u8);
            }
            _ => {}
        }
    }

    /// The mark of a list item. Returns where it is.
    fn item(&mut self, text: &str, range: &Range<usize>) -> Range<usize> {
        let marker = edit::list_marker(&text[range.clone()]);
        let len = if marker.starts_with(|c: char| c.is_ascii_digit()) {
            marker.find(' ').map_or(0, |i| i + 1)
        } else {
            marker.len().min(2)
        };
        let marker = range.start..range.start + len;
        let line = text[..range.start].rfind('\n').map_or(0, |i| i + 1);
        // Levels are easier to see with wide blanks.
        self.look(line..range.start, |l| l.mono = true);
        self.look(marker.clone(), |l| l.mono = true);
        if len == 2 && !text[marker.clone()].starts_with(|c: char| c.is_ascii_digit()) {
            self.clear(marker.clone(), Paint::Bullet);
            // Not hidden, but deleted at once
            self.hidden.push(Hidden {
                range: marker.clone(),
                kind: HiddenKind::Prefix,
            });
        }
        marker
    }

    fn quote(&mut self, text: &str, range: &Range<usize>, kind: Option<BlockQuoteKind>) {
        self.look(range.clone(), |l| l.weak = kind.is_none());
        let mut at = range.start;
        while at < range.end {
            let line = text[..at].rfind('\n').map_or(0, |i| i + 1);
            let marks = text[line..]
                .bytes()
                .take_while(|b| matches!(b, b' ' | b'>'))
                .count();
            for (i, _) in text[line..line + marks].match_indices('>') {
                let mark = line + i..line + i + 1;
                let known =
                    |p: &(Range<usize>, Paint)| p.0 == mark && matches!(p.1, Paint::Quote(_));
                if !self.paint.iter().rev().take(marks + 1).any(known) {
                    self.clear(mark.clone(), Paint::Quote(kind));
                    let blank = text[mark.end..].starts_with(' ') as usize;
                    self.hidden.push(Hidden {
                        range: mark.start..mark.end + blank,
                        kind: HiddenKind::Prefix,
                    });
                }
            }
            at = line_end(text, at);
        }
        if let Some(kind) = kind {
            self.alert(text, range, kind);
        }
    }

    /// The `[!TIP]` of an alert: a part of the `> ` before it, like the box
    /// of a task.
    fn alert(&mut self, text: &str, range: &Range<usize>, kind: BlockQuoteKind) {
        let line = &text[range.start..line_end(text, range.start)];
        let Some(from) = line.find("[!") else {
            return;
        };
        let Some(len) = line[from..].find(']') else {
            return;
        };
        let (start, end) = (range.start + from, range.start + from + len + 1);
        let Some(prefix) = self
            .hidden
            .iter_mut()
            .find(|h| h.kind == HiddenKind::Prefix && h.range.end == start)
        else {
            return;
        };
        prefix.range.end = end;
        self.look(start..end, |l| l.hidden = true);
        let title = start + 2..end - 1;
        self.look(title.clone(), |l| {
            l.hidden = false;
            l.bold = true;
        });
        self.clear(title, Paint::Alert(kind));
    }

    fn code_block(&mut self, text: &str, range: &Range<usize>, kind: &CodeBlockKind, dark: bool) {
        let mut content = range.clone();
        let mut syntax = highlight::syntax_for_language("");
        if let CodeBlockKind::Fenced(info) = kind {
            let start = line_end(text, range.start);
            let end = range.start + text[range.clone()].trim_end().len();
            let last = text[..end].rfind('\n').map_or(0, |i| i + 1);
            let fence = text[last..end].trim_start_matches([' ', '>', '\t']);
            let closed = last >= start && (fence.starts_with("```") || fence.starts_with("~~~"));
            if !closed {
                // Still being typed
                self.look(range.clone(), |l| l.mono = true);
                return;
            }
            self.hide(range.start..start, HiddenKind::Line);
            self.hide(last..line_end(text, last), HiddenKind::Line);
            self.look(range.start..start, |l| l.fence = true);
            self.look(last..line_end(text, last), |l| l.fence = true);
            content = start..last;
            let language = info.split([' ', ',']).next().unwrap_or("");
            syntax = highlight::syntax_for_language(language);
        }
        self.look(content.clone(), |l| {
            l.mono = true;
            l.weak = false;
        });
        let mut at = content.start;
        for (len, look) in highlight::highlight(&text[content.clone()], syntax, dark) {
            self.look(at..at + len, |l| {
                l.color = look.color;
                l.italic = look.italics;
                l.underline = look.underline;
            });
            at += len;
        }
        if !content.is_empty() {
            self.paint.push((content, Paint::Code));
        }
    }

    fn table(&mut self, text: &str, range: &Range<usize>, align: &[Alignment]) {
        let mut rows = Vec::new();
        let mut at = range.start;
        let mut index = 0;
        while at < range.end {
            let end = line_end(text, at);
            let line = at..at + text[at..end].trim_end().len();
            if index == 1 {
                self.hide(at..end, HiddenKind::Line);
            } else {
                self.look(line.clone(), |l| l.cell = true);
                let mut pipes = Vec::new();
                let mut escaped = false;
                for (i, b) in text[line.clone()].bytes().enumerate() {
                    if b == b'|' && !escaped {
                        pipes.push(at + i);
                    }
                    escaped = b == b'\\' && !escaped;
                }
                for &pipe in &pipes {
                    self.look(pipe..pipe + 1, |l| l.clear = true);
                }
                let mut cells = Vec::new();
                // The first pipe is optional.
                let first = match pipes.first() {
                    Some(&p) if text[at..p].trim().is_empty() => p + 1,
                    _ => at,
                };
                let mut from = first;
                for &pipe in pipes.iter().filter(|&&p| p >= first) {
                    cells.push(from..pipe);
                    from = pipe + 1;
                }
                if from < line.end {
                    cells.push(from..line.end);
                }
                if index == 0 {
                    for cell in &cells {
                        self.look(cell.clone(), |l| l.bold = true);
                    }
                }
                let index = rows.len();
                rows.push(cells);
                self.paint.push((line, Paint::Row { pipes, index }));
            }
            index += 1;
            at = end;
        }
        self.tables.push(Table {
            rows,
            align: align.to_vec(),
        });
    }

    fn format(&self, ui: &Ui, look: &Look, scale: f32) -> TextFormat {
        if look.hidden {
            return TextFormat {
                line_height: Some(if look.fence { FENCE } else { 1. }),
                ..TextFormat::simple(FontId::proportional(0.1), Color32::TRANSPARENT)
            };
        }
        let visuals = ui.visuals();
        let size = match look.heading {
            1 => 27.,
            2 => 22.,
            3 => 18.,
            4 => 16.,
            _ => BODY,
        } * scale;
        let family = if look.mono {
            FontFamily::Monospace
        } else if look.bold || look.heading > 0 {
            style::bold()
        } else {
            FontFamily::Proportional
        };
        let color = if look.clear {
            Color32::TRANSPARENT
        } else if let Some(color) = look.color {
            color
        } else if look.link {
            style::link(ui)
        } else if look.weak {
            visuals.weak_text_color()
        } else if look.heading > 0 || look.bold {
            visuals.strong_text_color()
        } else {
            visuals.text_color()
        };
        let line = |on: bool| {
            if on {
                Stroke::new(1., color)
            } else {
                Stroke::NONE
            }
        };
        TextFormat {
            line_height: Some(if look.cell {
                ROW_HEIGHT * scale
            } else {
                (size * 1.5).round()
            }),
            italics: look.italic,
            strikethrough: line(look.strike),
            underline: line(look.underline),
            valign: egui::Align::Center,
            ..TextFormat::simple(
                FontId::new(if look.mono { size * 0.92 } else { size }, family),
                color,
            )
        }
    }

    /// The layout of the whole text; table columns line up if they fit into
    /// `width`.
    pub fn job(&self, ui: &Ui, text: &str, width: f32, scale: f32) -> LayoutJob {
        if text.is_empty() {
            let format = self.format(ui, &Look::default(), scale);
            return LayoutJob::single_section(String::new(), format);
        }
        let mut spaces = self.columns(ui, text, width, scale);
        spaces.sort_by_key(|s| s.0);
        let mut spaces = spaces.into_iter().peekable();
        let formats: Vec<_> = self
            .looks
            .iter()
            .map(|l| self.format(ui, l, scale))
            .collect();
        let mut sections = Vec::new();
        let mut at = 0;
        while at < text.len() {
            let mut leading_space = 0.;
            while let Some((_, space)) = spaces.next_if(|s| s.0 <= at) {
                leading_space += space;
            }
            let limit = spaces.peek().map_or(text.len(), |s| s.0);
            let index = self.map[at];
            let run = self.map[at..limit].iter().take_while(|&&i| i == index);
            let end = at + run.count();
            sections.push(LayoutSection {
                leading_space,
                byte_range: at.into()..end.into(),
                format: formats[index as usize].clone(),
            });
            at = end;
        }
        LayoutJob {
            text: text.into(),
            sections,
            ..Default::default()
        }
    }

    /// Space before some characters so that table columns line up.
    fn columns(&self, ui: &Ui, text: &str, width: f32, scale: f32) -> Vec<(usize, f32)> {
        let mut spaces = Vec::new();
        for table in &self.tables {
            let measure = |cell: &Range<usize>| {
                let mut job = LayoutJob::default();
                let mut at = cell.start;
                while at < cell.end {
                    let index = self.map[at];
                    let run = self.map[at..cell.end].iter().take_while(|&&i| i == index);
                    let end = at + run.count();
                    let look = &self.looks[index as usize];
                    job.append(&text[at..end], 0., self.format(ui, look, scale));
                    at = end;
                }
                job.wrap.max_width = f32::INFINITY;
                job.keep_trailing_whitespace = true;
                ui.fonts_mut(|f| f.layout_job(job)).size().x
            };
            let sizes: Vec<Vec<f32>> = table
                .rows
                .iter()
                .map(|row| row.iter().map(measure).collect())
                .collect();
            let count = sizes.iter().map(Vec::len).max().unwrap_or(0);
            let mut widths = vec![30f32; count];
            for row in &sizes {
                for (width, size) in widths.iter_mut().zip(row) {
                    *width = width.max(*size);
                }
            }
            let total: f32 = widths.iter().map(|w| w + 2. * PAD).sum();
            if total > width - 10. {
                continue;
            }
            for (row, sizes) in table.rows.iter().zip(&sizes) {
                for (i, ((cell, size), width)) in row.iter().zip(sizes).zip(&widths).enumerate() {
                    let rest = width - size;
                    let left = match table.align.get(i) {
                        Some(Alignment::Center) => rest / 2.,
                        Some(Alignment::Right) => rest,
                        _ => 0.,
                    };
                    // An empty cell's space goes before the pipe behind it.
                    spaces.push((cell.start, PAD + left));
                    spaces.push((cell.end, PAD + rest - left));
                }
            }
        }
        spaces
    }

    /// Where the cursor goes instead of `at`, a place between hidden
    /// characters, when it comes from `before`.
    pub fn settle(&self, at: usize, before: usize) -> usize {
        let from = self.hidden.partition_point(|h| h.range.end <= at);
        let Some(hidden) = self.hidden.get(from) else {
            return at;
        };
        let Range { start, end } = hidden.range;
        match hidden.kind {
            HiddenKind::Line if start <= at => {
                if at < before && start > 0 {
                    start - 1
                } else {
                    end
                }
            }
            HiddenKind::Inline if start < at => {
                if at < before {
                    start
                } else {
                    end
                }
            }
            // The start of the line looks the same as the start of its text.
            HiddenKind::Prefix if start <= at => {
                if at + 1 == before && start > 0 {
                    start - 1
                } else {
                    end
                }
            }
            _ => at,
        }
    }

    /// The other side of hidden characters at `at`, so that the next step is
    /// one the user can see.
    pub fn skip(&self, mut at: usize, forward: bool) -> usize {
        let inline = |h: &&Hidden| h.kind == HiddenKind::Inline;
        loop {
            let mut hidden = self.hidden.iter().filter(inline);
            let next = if forward {
                hidden.find(|h| h.range.start == at).map(|h| h.range.end)
            } else {
                hidden.find(|h| h.range.end == at).map(|h| h.range.start)
            };
            match next {
                Some(next) => at = next,
                None => return at,
            }
        }
    }

    /// What the Backspace key at `at` deletes, if it isn't just the character
    /// before.
    pub fn backspace(&self, text: &str, at: usize) -> Option<Range<usize>> {
        let before = |at| self.hidden.iter().find(|h: &&Hidden| h.range.end == at);
        match before(at) {
            Some(h) if h.kind == HiddenKind::Prefix => return Some(h.range.clone()),
            // Without the fence the rest of the text would turn into code.
            Some(h) if h.kind == HiddenKind::Line => return Some(at..at),
            _ => {}
        }
        let end = self.skip(at, false);
        let start = text[..end].char_indices().next_back()?.0;
        let mut range = start..end;
        // The last character between two marks takes them along.
        loop {
            let left = self.skip(range.start, false);
            let right = self.skip(range.end, true);
            if left == range.start || right == range.end {
                break;
            }
            range = left..right;
        }
        (end != at || range != (start..end)).then_some(range)
    }

    /// A selection with both or none of the marks that belong together: one
    /// can't see which of them are selected. With `whole`, also the marks
    /// around a text that is selected completely.
    pub fn balance(&self, mut sel: Range<usize>, whole: bool) -> Range<usize> {
        // Nested marks may need several rounds; each moves an end only once
        // over a mark.
        for _ in 0..8 {
            let old = sel.clone();
            for (before, behind) in &self.pairs {
                let has = |r: &Range<usize>| sel.start <= r.start && r.end <= sel.end;
                match (has(before), has(behind)) {
                    (true, false) if sel.end == behind.start => sel.end = behind.end,
                    (true, false) if sel.start == before.start && sel.end > before.end => {
                        sel.start = before.end;
                    }
                    (false, true) if sel.start == before.end => sel.start = before.start,
                    (false, true) if sel.end == behind.end && sel.start < behind.start => {
                        sel.end = behind.start;
                    }
                    (false, false)
                        if whole && sel.start == before.end && sel.end == behind.start =>
                    {
                        sel = before.start..behind.end;
                    }
                    _ => {}
                }
            }
            if sel == old {
                break;
            }
        }
        sel
    }

    /// Marks like `marker` within a selection, but not at both of its ends:
    /// a new pair around the selection replaces them.
    pub fn marks_inside(&self, text: &str, sel: &Range<usize>, marker: &str) -> Vec<Range<usize>> {
        let mut marks = Vec::new();
        for (before, behind) in &self.pairs {
            let inside = sel.start <= before.start && behind.end <= sel.end;
            let all = sel.start == before.start && behind.end == sel.end;
            if inside && !all && &text[before.clone()] == marker {
                marks.extend([before.clone(), behind.clone()]);
            }
        }
        marks.sort_by_key(|m| m.start);
        marks
    }

    /// Takes a look away from the selection when a pair of `marker` is around
    /// more than it. Without a selection: from all of it, or at its end, the
    /// cursor only leaves it.
    pub fn unmark(
        &self,
        text: &mut String,
        sel: Range<usize>,
        marker: &str,
    ) -> Option<Range<usize>> {
        let (before, behind) = self.pairs.iter().find(|(before, behind)| {
            before.end <= sel.start && sel.end <= behind.start && &text[before.clone()] == marker
        })?;
        let mut sel = sel;
        let cursor = sel.is_empty().then_some(sel.start);
        if let Some(at) = cursor {
            if at == behind.start {
                return Some(behind.end..behind.end);
            }
            sel = before.end..behind.start;
        }
        // Marks have to be right at the words.
        let rest = &text[sel.end..behind.start];
        let blank = rest.len() - rest.trim_start().len();
        if blank == rest.len() {
            text.replace_range(behind.clone(), "");
        } else {
            text.insert_str(sel.end + blank, marker);
        }
        let first = text[before.end..sel.start].trim_end().len();
        let moved = if first == 0 {
            text.replace_range(before.clone(), "");
            -(marker.len() as isize)
        } else {
            text.insert_str(before.end + first, marker);
            marker.len() as isize
        };
        let shift = |at: usize| at.saturating_add_signed(moved);
        Some(match cursor {
            Some(at) => shift(at)..shift(at),
            None => shift(sel.start)..shift(sel.end),
        })
    }

    /// The target of the link at `at`.
    pub fn link(&self, at: usize) -> Option<&str> {
        self.links
            .iter()
            .find(|(r, _)| r.contains(&at))
            .map(|(_, url)| url.as_str())
    }
}

/// Behind the newline of the line at `at`
fn line_end(text: &str, at: usize) -> usize {
    text[at..].find('\n').map_or(text.len(), |i| at + i + 1)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The text without what is hidden or painted over
    fn seen(text: &str) -> String {
        let live = Live::new(text, true);
        text.char_indices()
            .filter(|(i, _)| {
                let look = &live.looks[live.map[*i] as usize];
                !look.hidden && !look.clear
            })
            .map(|(_, c)| c)
            .collect()
    }

    #[test]
    fn hides_marks() {
        assert_eq!(seen("a **b** *c* ***d*** ~~e~~ `f`"), "a b c d e f");
        assert_eq!(seen("**bold *both* ä**"), "bold both ä");
        assert_eq!(
            seen("[a](http://b \"c\") ![d](e.png) <http://f>"),
            "a d http://f"
        );
        assert_eq!(seen("# T\n## U ##\nx"), "T\nU\nx");
        assert_eq!(seen("Title\n=====\nx"), "Title\nx");
        assert_eq!(seen("a \\*b\\*"), "a *b*");
        assert_eq!(seen("- a\n- [x] b\n1. c"), "a\n b\n1. c");
        assert_eq!(seen("```rust\nlet a;\n```\nx"), "let a;\nx");
        assert_eq!(seen("| a | b |\n|---|---|\n| 1 | 2 |"), " a  b \n 1  2 ");
        assert_eq!(seen("> a\n> b"), " a\n b");
        assert_eq!(seen("> [!TIP]\n> b"), " \n b");
        assert_eq!(seen("> [!TIP] a\n> b"), " [!TIP] a\n b");
    }

    #[test]
    fn unfinished_marks_stay_visible() {
        for text in ["**b", "a\n-", "```rs\nx", "# ", "[a](", "****", "-"] {
            assert_eq!(seen(text), text);
        }
    }

    #[test]
    fn cursor_skips_marks() {
        let live = Live::new("a **b** c", true);
        assert_eq!(live.settle(3, 2), 4);
        assert_eq!(live.settle(6, 7), 5);
        assert_eq!(live.settle(4, 0), 4);
        assert_eq!(live.skip(2, true), 4);
        assert_eq!(live.skip(7, false), 5);
        assert_eq!(live.skip(1, true), 1);
        let live = Live::new("x\n\n# T", true);
        assert_eq!(live.settle(3, 2), 5);
        assert_eq!(live.settle(4, 5), 2);
    }

    #[test]
    fn backspace_deletes_what_is_seen() {
        let delete = |text: &str, at| Live::new(text, true).backspace(text, at);
        assert_eq!(delete("a **bc** d", 8), Some(5..6));
        assert_eq!(delete("a **b** d", 5), Some(2..7));
        assert_eq!(delete("a ***b*** d", 6), Some(2..9));
        assert_eq!(delete("# T", 2), Some(0..2));
        assert_eq!(delete("- [ ] T", 6), Some(0..6));
        assert_eq!(delete("> [!TIP]\n> b", 8), Some(0..8));
        assert_eq!(delete("a **bc** d", 6), None);
        assert_eq!(delete("```\na\n```", 4), Some(4..4));
        assert_eq!(delete("ab", 2), None);
        assert_eq!(delete("", 0), None);
    }

    #[test]
    fn selections_keep_marks_together() {
        let balance = |text: &str, sel, whole| Live::new(text, true).balance(sel, whole);
        assert_eq!(balance("a **bc** d", 2..6, false), 2..8);
        assert_eq!(balance("a **bc** d", 4..8, false), 2..8);
        assert_eq!(balance("a **bc** d", 2..5, false), 4..5);
        assert_eq!(balance("a **bc** d", 5..8, false), 5..6);
        assert_eq!(balance("a **bc** d", 4..6, false), 4..6);
        assert_eq!(balance("a **bc** d", 4..6, true), 2..8);
        assert_eq!(balance("a ***bc*** d", 5..7, true), 2..10);
        let live = Live::new("a **b** c", true);
        assert_eq!(live.marks_inside("a **b** c", &(0..9), "**"), [2..4, 5..7]);
        assert!(live.marks_inside("a **b** c", &(2..7), "**").is_empty());
    }

    #[test]
    fn unmarks_a_part() {
        let unmark = |text: &str, sel| {
            let mut new = text.to_string();
            let sel = Live::new(text, true).unmark(&mut new, sel, "**")?;
            Some((new.clone(), new[sel].to_string()))
        };
        let result = |text: &str, sel: &str| Some((text.to_string(), sel.to_string()));
        assert_eq!(unmark("**a b c**", 2..3), result("a **b c**", "a"));
        assert_eq!(unmark("**a b c**", 4..5), result("**a** b **c**", "b"));
        assert_eq!(unmark("**a b c**", 6..7), result("**a b** c", "c"));
        assert_eq!(unmark("**a b c**", 2..7), result("a b c", "a b c"));
        assert_eq!(unmark("**a b c**", 4..4), result("a b c", ""));
        assert_eq!(unmark("**a b c**", 7..7), result("**a b c**", ""));
        assert_eq!(unmark("a b", 0..1), None);
    }

    #[test]
    fn odd_input_does_not_panic() {
        let parts = [
            "",
            "|",
            "- ",
            "- [ ]",
            "```",
            "> ",
            "[",
            "![",
            "<!--",
            "# ",
            "\n",
            "**",
            "`",
            "~~",
            "ä",
            "---",
            "a | b",
            "[!TIP]",
            "> [!NOTE]\n",
            "\t",
            "\\",
            "1. ",
            "===",
            "\r",
            "|-|",
        ];
        for a in parts {
            for b in parts {
                for c in parts {
                    for text in [format!("{a}{b}{c}"), format!("{a}\n{b}\n{c}\n")] {
                        let live = Live::new(&text, true);
                        for h in &live.hidden {
                            assert!(text.get(h.range.clone()).is_some(), "{text:?}");
                        }
                        for (at, _) in text.char_indices() {
                            assert!(text.is_char_boundary(live.settle(at, at + 1)));
                            live.backspace(&text, at);
                            for whole in [false, true] {
                                let sel = live.balance(at..text.len(), whole);
                                assert!(text.get(sel).is_some(), "{text:?}");
                            }
                        }
                    }
                }
            }
        }
    }
}

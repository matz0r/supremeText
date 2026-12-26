//! The rendered view of GitHub Flavored Markdown: tables, task lists,
//! strikethrough, bare links, alerts and footnotes besides the basics. The
//! text is parsed into blocks once per change and drawn each frame.

use crate::highlight::{self, Look};
use crate::style;
use eframe::egui::{
    self, Align, Color32, FontFamily, FontId, Margin, Rect, Sense, Stroke, StrokeKind, TextFormat,
    Ui, UiBuilder, pos2,
    text::LayoutJob,
    text_selection::{LabelSelectionState, text_cursor_state::byte_index_from_char_index},
    vec2,
};
use pulldown_cmark::{
    Alignment, BlockQuoteKind, CodeBlockKind, Event, Options, Parser, Tag, TagEnd,
};
use std::ops::Range;
use std::path::Path;

const BODY: f32 = 15.;
const MAX_WIDTH: f32 = 860.;

#[derive(Clone, Default, PartialEq, Debug)]
struct Mark {
    bold: bool,
    italic: bool,
    strike: bool,
    code: bool,
    /// Raw HTML, shown as it is
    html: bool,
    link: Option<String>,
}

/// Text with marks for its parts (lengths in bytes)
#[derive(Default, PartialEq, Debug)]
struct Inline {
    text: String,
    parts: Vec<(usize, Mark)>,
}

impl Inline {
    fn push(&mut self, text: &str, mark: &Mark) {
        self.text.push_str(text);
        match self.parts.last_mut() {
            Some((len, last)) if last == mark => *len += text.len(),
            _ => self.parts.push((text.len(), mark.clone())),
        }
    }
}

#[derive(PartialEq, Debug)]
struct Item {
    /// Checked, and where the `[ ]` is in the text
    task: Option<(bool, Range<usize>)>,
    blocks: Vec<Block>,
}

#[derive(PartialEq, Debug)]
enum Block {
    Text(Inline),
    Heading(usize, Inline),
    Code {
        text: String,
        looks: Vec<(usize, Look)>,
    },
    Quote(Option<BlockQuoteKind>, Vec<Block>),
    List {
        start: Option<u64>,
        items: Vec<Item>,
    },
    Table {
        align: Vec<Alignment>,
        /// The first row is the header
        rows: Vec<Vec<Inline>>,
    },
    Image {
        url: String,
        alt: String,
    },
    Footnote(String, Vec<Block>),
    Rule,
}

pub struct Preview {
    revision: u64,
    dark: bool,
    blocks: Vec<Block>,
}

impl Preview {
    pub fn new(text: &str, revision: u64, dark: bool) -> Self {
        Self {
            revision,
            dark,
            blocks: parse(text, dark),
        }
    }

    pub fn is_for(&self, revision: u64, dark: bool) -> bool {
        self.revision == revision && self.dark == dark
    }

    /// Draws the read-only document. Relative links and images start at `folder`.
    pub fn show(&self, ui: &mut Ui, folder: Option<&Path>, scale: f32) {
        let mut view = View {
            scale,
            folder,
            next_table: 0,
        };
        ui.set_max_width(ui.available_width().min(MAX_WIDTH));
        view.blocks(ui, &self.blocks);
    }
}

/// Ticks or clears the task at `range` of the text.
pub fn toggle_task(text: &mut String, range: Range<usize>) {
    let new = match text.get(range.clone()) {
        Some("[ ]") => "[x]",
        Some("[x]" | "[X]") => "[ ]",
        _ => return,
    };
    text.replace_range(range, new);
}

fn parse(text: &str, dark: bool) -> Vec<Block> {
    let options = Options::ENABLE_TABLES
        | Options::ENABLE_FOOTNOTES
        | Options::ENABLE_STRIKETHROUGH
        | Options::ENABLE_TASKLISTS
        | Options::ENABLE_GFM;
    let mut events = Parser::new_ext(text, options).into_offset_iter();
    let mut builder = Builder { dark };
    builder.blocks(&mut events, None)
}

struct Builder {
    dark: bool,
}

type Events<'a, 'b> = &'a mut dyn Iterator<Item = (Event<'b>, Range<usize>)>;

impl Builder {
    /// The blocks up to `end`. Text directly in list items ("tight" lists)
    /// becomes a block too.
    fn blocks(&mut self, events: Events, end: Option<TagEnd>) -> Vec<Block> {
        self.item(events, end).blocks
    }

    fn item(&mut self, events: Events, end: Option<TagEnd>) -> Item {
        let mut out = Vec::new();
        let mut task = None;
        let mut loose = Run::default();
        while let Some((event, range)) = events.next() {
            let block = match event {
                Event::End(tag) if Some(tag) == end => break,
                Event::TaskListMarker(checked) => {
                    task = Some((checked, range));
                    continue;
                }
                Event::Start(Tag::Paragraph) => {
                    loose.finish(&mut out);
                    self.run(events, TagEnd::Paragraph).finish(&mut out);
                    continue;
                }
                Event::Start(Tag::Heading { level, .. }) => {
                    let run = self.run(events, TagEnd::Heading(level));
                    Block::Heading(level as usize, run.into_inline())
                }
                Event::Start(Tag::CodeBlock(kind)) => {
                    let mut text = String::new();
                    for (event, _) in &mut *events {
                        match event {
                            Event::Text(t) => text.push_str(&t),
                            _ => break,
                        }
                    }
                    let text = text.trim_end_matches('\n').to_string();
                    let language = match &kind {
                        CodeBlockKind::Fenced(info) => info.split([' ', ',']).next().unwrap_or(""),
                        CodeBlockKind::Indented => "",
                    };
                    let syntax = highlight::syntax_for_language(language);
                    let looks = highlight::highlight(&text, syntax, self.dark);
                    Block::Code { text, looks }
                }
                Event::Start(Tag::BlockQuote(kind)) => {
                    Block::Quote(kind, self.blocks(events, Some(TagEnd::BlockQuote(kind))))
                }
                Event::Start(Tag::List(start)) => {
                    let mut items = Vec::new();
                    while let Some((Event::Start(Tag::Item), _)) = events.next() {
                        items.push(self.item(events, Some(TagEnd::Item)));
                    }
                    Block::List { start, items }
                }
                Event::Start(Tag::Table(align)) => self.table(events, align),
                Event::Start(Tag::FootnoteDefinition(name)) => Block::Footnote(
                    name.to_string(),
                    self.blocks(events, Some(TagEnd::FootnoteDefinition)),
                ),
                Event::Start(Tag::HtmlBlock) => {
                    let mut run = Run::default();
                    let html = Mark {
                        html: true,
                        ..Mark::default()
                    };
                    for (event, _) in &mut *events {
                        match event {
                            Event::Html(t) | Event::Text(t) => run.inline.push(&t, &html),
                            _ => break,
                        }
                    }
                    let mut inline = run.into_inline();
                    // Comments are not part of the page.
                    if inline.text.starts_with("<!--") {
                        continue;
                    }
                    let end = inline.text.trim_end().len();
                    inline.text.truncate(end);
                    if let Some(part) = inline.parts.first_mut() {
                        part.0 = end;
                    }
                    Block::Text(inline)
                }
                Event::Rule => Block::Rule,
                event => {
                    self.inline(event, events, &mut loose);
                    continue;
                }
            };
            loose.finish(&mut out);
            out.push(block);
        }
        loose.finish(&mut out);
        Item { task, blocks: out }
    }

    fn run(&mut self, events: Events, end: TagEnd) -> Run {
        let mut run = Run::default();
        while let Some((event, _)) = events.next() {
            if event == Event::End(end) {
                break;
            }
            self.inline(event, events, &mut run);
        }
        run
    }

    fn table(&mut self, events: Events, align: Vec<Alignment>) -> Block {
        let mut rows = Vec::new();
        while let Some((event, _)) = events.next() {
            match event {
                Event::Start(Tag::TableHead | Tag::TableRow) => rows.push(Vec::new()),
                Event::Start(Tag::TableCell) => {
                    let cell = self.run(events, TagEnd::TableCell).into_inline();
                    if let Some(row) = rows.last_mut() {
                        row.push(cell);
                    }
                }
                Event::End(TagEnd::Table) => break,
                _ => {}
            }
        }
        Block::Table { align, rows }
    }

    fn inline(&mut self, event: Event, events: Events, run: &mut Run) {
        let old = run.mark.clone();
        match event {
            Event::Start(Tag::Strong) => run.mark.bold = true,
            Event::Start(Tag::Emphasis) => run.mark.italic = true,
            Event::Start(Tag::Strikethrough) => run.mark.strike = true,
            Event::Start(Tag::Link { dest_url, .. }) => run.mark.link = Some(dest_url.to_string()),
            Event::Start(Tag::Image { dest_url, .. }) => {
                let mut alt = String::new();
                for (event, _) in &mut *events {
                    match event {
                        Event::End(TagEnd::Image) => break,
                        Event::Text(t) | Event::Code(t) => alt.push_str(&t),
                        _ => {}
                    }
                }
                run.image(dest_url.to_string(), alt);
                return;
            }
            Event::End(
                TagEnd::Strong | TagEnd::Emphasis | TagEnd::Strikethrough | TagEnd::Link,
            ) => {
                if let Some(mark) = run.stack.pop() {
                    run.mark = mark;
                }
                return;
            }
            Event::Text(text) => {
                run.text(&text);
                return;
            }
            Event::Code(text) => {
                let mark = Mark { code: true, ..old };
                run.inline.push(&text, &mark);
                return;
            }
            Event::InlineHtml(html) => {
                let tag = html.to_ascii_lowercase();
                if tag.starts_with("<br") {
                    run.inline.push("\n", &old);
                } else {
                    run.inline.push(&html, &Mark { html: true, ..old });
                }
                return;
            }
            Event::FootnoteReference(name) => {
                run.inline.push(&format!("[{name}]"), &old);
                return;
            }
            Event::SoftBreak => {
                run.inline.push(" ", &old);
                return;
            }
            Event::HardBreak => {
                run.inline.push("\n", &old);
                return;
            }
            _ => return,
        }
        run.stack.push(old);
    }
}

/// Text while it is parsed. An image splits it: the parts before and the
/// image are kept in `done`.
#[derive(Default)]
struct Run {
    inline: Inline,
    mark: Mark,
    stack: Vec<Mark>,
    done: Vec<Block>,
}

impl Run {
    /// Adds text; web addresses in it become links.
    fn text(&mut self, text: &str) {
        let mut rest = text;
        while self.mark.link.is_none()
            && let Some(range) = bare_link(rest)
        {
            self.inline.push(&rest[..range.start], &self.mark);
            let url = &rest[range.clone()];
            let target = if url.starts_with("www.") {
                format!("http://{url}")
            } else {
                url.into()
            };
            let mark = Mark {
                link: Some(target),
                ..self.mark.clone()
            };
            self.inline.push(url, &mark);
            rest = &rest[range.end..];
        }
        if !rest.is_empty() {
            self.inline.push(rest, &self.mark);
        }
    }

    fn image(&mut self, url: String, alt: String) {
        self.flush();
        self.done.push(Block::Image { url, alt });
    }

    fn flush(&mut self) {
        let inline = std::mem::take(&mut self.inline);
        if !inline.text.trim().is_empty() {
            self.done.push(Block::Text(inline));
        }
    }

    fn finish(&mut self, out: &mut Vec<Block>) {
        self.flush();
        out.append(&mut self.done);
    }

    /// For headings and table cells, which only hold text: images are
    /// replaced by links to them.
    fn into_inline(mut self) -> Inline {
        if self.done.is_empty() {
            return self.inline;
        }
        self.flush();
        let mut all = Inline::default();
        for block in self.done {
            match block {
                Block::Text(inline) => {
                    let mut at = 0;
                    for (len, mark) in inline.parts {
                        all.push(&inline.text[at..at + len], &mark);
                        at += len;
                    }
                }
                Block::Image { url, alt } => {
                    let mark = Mark {
                        link: Some(url),
                        ..Mark::default()
                    };
                    all.push(if alt.is_empty() { "image" } else { &alt }, &mark);
                }
                _ => {}
            }
        }
        all
    }
}

/// The first web address in a text, without punctuation after it.
pub fn bare_link(text: &str) -> Option<Range<usize>> {
    let mut from = 0;
    loop {
        let start = from
            + ["https://", "http://", "www."]
                .iter()
                .filter_map(|s| text[from..].find(s))
                .min()?;
        let end = text[start..]
            .find(|c: char| c.is_whitespace() || c == '<')
            .map_or(text.len(), |i| start + i);
        let mut url = &text[start..end];
        loop {
            let trimmed =
                url.trim_end_matches(['?', '!', '.', ',', ':', '*', '_', '~', '\'', '"', ';']);
            // A closing bracket belongs to it only if it was opened in it.
            let extra = trimmed.ends_with(')')
                && trimmed.matches(')').count() > trimmed.matches('(').count();
            let next = if extra {
                &trimmed[..trimmed.len() - 1]
            } else {
                trimmed
            };
            if next == url {
                break;
            }
            url = next;
        }
        let at_word = text[..start]
            .chars()
            .next_back()
            .is_some_and(|c| c.is_alphanumeric() || c == '/');
        let name = url
            .trim_start_matches("https://")
            .trim_start_matches("http://");
        let name = name.trim_start_matches("www.");
        if !at_word && name.starts_with(|c: char| c.is_alphanumeric() || c == '[') {
            return Some(start..start + url.len());
        }
        from = start + 1;
        while !text.is_char_boundary(from) {
            from += 1;
        }
    }
}

struct View<'a> {
    scale: f32,
    folder: Option<&'a Path>,
    next_table: usize,
}

impl View<'_> {
    fn blocks(&mut self, ui: &mut Ui, blocks: &[Block]) {
        ui.spacing_mut().item_spacing = vec2(6., 10.);
        for block in blocks {
            self.block(ui, block);
        }
    }

    fn block(&mut self, ui: &mut Ui, block: &Block) {
        match block {
            Block::Text(inline) => self.inline(ui, inline, BODY, Align::Min, false),
            Block::Heading(level, inline) => {
                let size = [28., 23., 19., 17., 15., 14.][(level - 1).min(5)];
                ui.add_space(6.);
                self.inline(ui, inline, size, Align::Min, true);
                if *level <= 2 {
                    let rect = ui.available_rect_before_wrap();
                    let y = rect.top() - 4.;
                    ui.painter().hline(
                        rect.x_range(),
                        y,
                        ui.visuals().widgets.noninteractive.bg_stroke,
                    );
                    ui.add_space(4.);
                }
            }
            Block::Code { text, looks } => {
                let font = FontId::monospace((BODY - 1.5) * self.scale);
                let color = ui.visuals().text_color();
                let job = code_job(text, looks.iter().copied(), &font, color, None);
                egui::Frame::new()
                    .fill(ui.visuals().faint_bg_color)
                    .corner_radius(6)
                    .inner_margin(Margin::same(10))
                    .show(ui, |ui| {
                        ui.set_width(ui.available_width());
                        ui.add(egui::Label::new(job).wrap());
                    });
            }
            Block::Quote(kind, blocks) => {
                let (color, title) = match kind {
                    None => (ui.visuals().weak_text_color(), None),
                    Some(kind) => {
                        let (color, title) = alert(*kind, ui.visuals().dark_mode);
                        (color, Some(title))
                    }
                };
                let shown = egui::Frame::new()
                    .inner_margin(Margin {
                        left: 16,
                        right: 0,
                        top: 2,
                        bottom: 2,
                    })
                    .show(ui, |ui| {
                        ui.set_width(ui.available_width());
                        ui.spacing_mut().item_spacing.y = 10.;
                        if let Some(title) = title {
                            let font = FontId::new(BODY * self.scale, style::bold());
                            ui.label(egui::RichText::new(title).font(font).color(color));
                        } else {
                            ui.visuals_mut().override_text_color = Some(color);
                        }
                        self.blocks(ui, blocks);
                    });
                let mut bar = shown.response.rect;
                bar.set_width(4.);
                ui.painter().rect_filled(bar, 2., color);
            }
            Block::List { start, items } => {
                let width = if start.is_some() { 30. } else { 22. };
                for (i, item) in items.iter().enumerate() {
                    // Items are closer together than paragraphs.
                    if i > 0 {
                        ui.add_space(-6.);
                    }
                    let number = start.map(|s| s + i as u64);
                    self.item(ui, item, number, width * self.scale);
                }
            }
            Block::Table { align, rows } => self.table(ui, align, rows),
            Block::Image { url, alt } => self.image(ui, url, alt),
            Block::Footnote(name, blocks) => {
                ui.horizontal_top(|ui| {
                    ui.label(
                        egui::RichText::new(format!("[{name}]"))
                            .size(BODY * self.scale)
                            .weak(),
                    );
                    ui.vertical(|ui| self.blocks(ui, blocks));
                });
            }
            Block::Rule => {
                let (rect, _) =
                    ui.allocate_exact_size(vec2(ui.available_width(), 9.), Sense::hover());
                let color = ui.visuals().widgets.noninteractive.bg_stroke.color;
                ui.painter()
                    .hline(rect.x_range(), rect.center().y, Stroke::new(2., color));
            }
        }
    }

    fn item(&mut self, ui: &mut Ui, item: &Item, number: Option<u64>, width: f32) {
        let area = ui.available_rect_before_wrap();
        let line = ui.fonts_mut(|f| f.row_height(&FontId::proportional(BODY * self.scale)));
        let mark = Rect::from_min_size(area.min, vec2(width, line));
        let color = ui.visuals().text_color();
        if let Some((checked, _)) = &item.task {
            let rect = Rect::from_center_size(mark.center() - vec2(3., 0.), vec2(15., 15.));
            paint_task_box(ui, rect, *checked);
        } else if let Some(number) = number {
            ui.painter().text(
                mark.right_top() - vec2(7., 0.),
                egui::Align2::RIGHT_TOP,
                format!("{number}."),
                FontId::proportional(BODY * self.scale),
                color,
            );
        } else {
            let center = pos2(mark.right() - 12., mark.center().y);
            ui.painter().circle_filled(center, 2.5, color);
        }
        let content = Rect::from_min_max(pos2(area.left() + width, area.top()), area.max);
        let shown = ui.scope_builder(UiBuilder::new().max_rect(content), |ui| {
            ui.set_min_height(line);
            self.blocks(ui, &item.blocks);
        });
        // scope_builder at a given place doesn't move on by itself
        ui.advance_cursor_after_rect(shown.response.rect.union(mark));
    }

    /// Columns are as wide as their text if that fits, else they share the
    /// width; a table too wide even then scrolls sideways.
    fn table(&mut self, ui: &mut Ui, align: &[Alignment], rows: &[Vec<Inline>]) {
        const PAD: f32 = 9.;
        const MIN: f32 = 60.;
        let columns = align.len();
        if columns == 0 {
            return;
        }
        let mut natural = vec![0f32; columns];
        for (r, row) in rows.iter().enumerate() {
            for (c, cell) in row.iter().enumerate().take(columns) {
                let mut job = self.job(ui, cell, BODY, r == 0);
                job.wrap.max_width = f32::INFINITY;
                let width = ui.fonts_mut(|f| f.layout_job(job)).size().x.ceil() + 1.;
                natural[c] = natural[c].max(width);
            }
        }
        let available = ui.available_width() - columns as f32 * 2. * PAD - 1.;
        let widths = share(&natural, available, MIN);
        let total: f32 = widths.iter().sum::<f32>() + columns as f32 * 2. * PAD;
        self.next_table += 1;
        let border = ui.visuals().widgets.noninteractive.bg_stroke;
        egui::ScrollArea::horizontal()
            .id_salt(("table", self.next_table))
            .auto_shrink([false, true])
            .show(ui, |ui| {
                ui.spacing_mut().item_spacing.y = 0.;
                for (r, row) in rows.iter().enumerate() {
                    let top = ui.cursor().min;
                    let background = ui.painter().add(egui::Shape::Noop);
                    let mut height =
                        ui.fonts_mut(|f| f.row_height(&FontId::proportional(BODY * self.scale)));
                    let mut left = top.x + PAD;
                    for (c, cell) in row.iter().enumerate().take(columns) {
                        let rect = Rect::from_min_size(
                            pos2(left, top.y + 5.),
                            vec2(widths[c], f32::INFINITY),
                        );
                        let align = match align[c] {
                            Alignment::Center => Align::Center,
                            Alignment::Right => Align::Max,
                            _ => Align::Min,
                        };
                        let mut ui = ui.new_child(
                            UiBuilder::new()
                                .max_rect(rect)
                                .layout(egui::Layout::top_down(align)),
                        );
                        self.inline(&mut ui, cell, BODY, align, r == 0);
                        height = height.max(ui.min_rect().height());
                        left += widths[c] + 2. * PAD;
                    }
                    let (rect, _) =
                        ui.allocate_exact_size(vec2(total, height + 10.), Sense::hover());
                    if r % 2 == 0 && r > 0 {
                        let fill = ui.visuals().faint_bg_color;
                        ui.painter()
                            .set(background, egui::Shape::rect_filled(rect, 0., fill));
                    }
                    let painter = ui.painter();
                    painter.rect_stroke(rect, 0., border, StrokeKind::Middle);
                    let mut x = rect.left();
                    for width in &widths[..columns - 1] {
                        x += width + 2. * PAD;
                        painter.vline(x, rect.y_range(), border);
                    }
                }
                ui.add_space(4.);
            });
    }

    fn image(&mut self, ui: &mut Ui, url: &str, alt: &str) {
        // Pictures from the web are not loaded: opening a file should not
        // contact servers it names.
        let file = local_file(url, self.folder).filter(|p| p.is_file());
        match file {
            Some(file) => {
                let slashes = if cfg!(windows) { "file:///" } else { "file://" };
                let uri = format!("{slashes}{}", file.display());
                ui.add(
                    egui::Image::from_uri(uri)
                        .max_width(ui.available_width())
                        .fit_to_original_size(1.)
                        .alt_text(alt),
                )
                .on_hover_text(if alt.is_empty() { url } else { alt });
            }
            None => {
                let mark = Mark {
                    link: Some(url.into()),
                    ..Mark::default()
                };
                let mut inline = Inline::default();
                let label = if alt.is_empty() { url } else { alt };
                inline.push(&format!("Image: {label}"), &mark);
                self.inline(ui, &inline, BODY, Align::Min, false);
            }
        }
    }

    fn job(&self, ui: &Ui, inline: &Inline, size: f32, bold: bool) -> LayoutJob {
        let visuals = ui.visuals();
        let text_color = visuals.text_color();
        let mut job = LayoutJob::default();
        let mut at = 0;
        for (len, mark) in &inline.parts {
            let color = if mark.link.is_some() {
                style::link(ui)
            } else if mark.html {
                visuals.weak_text_color()
            } else if bold {
                visuals.strong_text_color()
            } else {
                text_color
            };
            let (size, family) = if mark.code || mark.html {
                (size * 0.9, FontFamily::Monospace)
            } else if mark.bold || bold {
                (size, style::bold())
            } else {
                (size, FontFamily::Proportional)
            };
            let format = TextFormat {
                font_id: FontId::new(size * self.scale, family),
                color,
                italics: mark.italic,
                background: if mark.code {
                    visuals.widgets.inactive.bg_fill
                } else {
                    Color32::TRANSPARENT
                },
                strikethrough: if mark.strike {
                    Stroke::new(1., color)
                } else {
                    Stroke::NONE
                },
                valign: Align::Center,
                ..Default::default()
            };
            job.append(&inline.text[at..at + len], 0., format);
            at += len;
        }
        job
    }

    /// Text that wraps, can be selected, and whose links can be clicked.
    fn inline(&mut self, ui: &mut Ui, inline: &Inline, size: f32, align: Align, bold: bool) {
        let job = self.job(ui, inline, size, bold);
        let has_links = inline.parts.iter().any(|(_, m)| m.link.is_some());
        let mut label = egui::Label::new(job).wrap().halign(align);
        if has_links {
            label = label.sense(Sense::click());
        }
        let (pos, galley, response) = label.layout_in_ui(ui);
        let link = response.hover_pos().filter(|_| has_links).and_then(|p| {
            let row = galley.rows.iter().find(|r| {
                r.rect_without_leading_space()
                    .translate(pos.to_vec2())
                    .contains(p)
            });
            row?;
            let cursor = galley.cursor_from_pos(p - pos);
            let byte = byte_index_from_char_index(&inline.text, cursor.index).0;
            let mut end = 0;
            let mut parts = inline.parts.iter();
            parts
                .find(|(len, _)| {
                    end += len;
                    byte < end
                })
                .and_then(|(_, m)| m.link.as_deref())
        });
        LabelSelectionState::label_text_selection(
            ui,
            &response,
            pos,
            galley.clone(),
            ui.visuals().text_color(),
            Stroke::NONE,
        );
        if let Some(link) = link {
            ui.set_cursor_icon(egui::CursorIcon::PointingHand);
            let clicked = response.clicked();
            response.on_hover_text(link);
            if clicked {
                open_link(ui, link, self.folder);
            }
        }
    }
}

/// The box of a task; true if it was clicked.
pub fn task_box(ui: &Ui, rect: Rect, id: egui::Id, checked: bool) -> bool {
    let response = ui
        .interact(rect, id, Sense::click())
        .on_hover_cursor(egui::CursorIcon::PointingHand);
    paint_task_box(ui, rect, checked);
    response.clicked()
}

fn paint_task_box(ui: &Ui, rect: Rect, checked: bool) {
    if checked {
        ui.painter().rect_filled(rect, 3., style::accent(ui));
        let c = rect.center();
        let ink = Stroke::new(2., ui.visuals().extreme_bg_color);
        let points = vec![c + vec2(-4., 0.), c + vec2(-1., 3.), c + vec2(4., -3.)];
        ui.painter().add(egui::Shape::line(points, ink));
    } else {
        let border = Stroke::new(1.5, ui.visuals().weak_text_color());
        ui.painter()
            .rect_stroke(rect, 3., border, StrokeKind::Inside);
    }
}

/// Opens web and mail links in the browser. Links to files only if they
/// are documents next to this one: never start a program from a text.
pub fn open_link(ui: &Ui, link: &str, folder: Option<&Path>) {
    if ["http://", "https://", "mailto:"]
        .iter()
        .any(|s| link.starts_with(s))
    {
        ui.ctx().open_url(egui::OpenUrl::new_tab(link));
    } else if let Some(file) = local_file(link, folder).filter(|f| f.is_file()) {
        ui.ctx().data_mut(|d| d.insert_temp(open_request(), file));
    }
}

/// Where a clicked link to a file is left for the app, which opens it as text.
pub fn open_request() -> egui::Id {
    egui::Id::unique("markdown-open")
}

fn local_file(url: &str, folder: Option<&Path>) -> Option<std::path::PathBuf> {
    if url.contains("://") || url.starts_with('#') || url.starts_with("data:") {
        return None;
    }
    let path = url.split(['#', '?']).next()?;
    let path = percent_decode(path)?;
    Some(folder?.join(path))
}

fn percent_decode(text: &str) -> Option<String> {
    let mut out = Vec::new();
    let mut bytes = text.bytes();
    while let Some(b) = bytes.next() {
        if b == b'%' {
            let digits = [bytes.next()?, bytes.next()?];
            let digits = std::str::from_utf8(&digits).ok()?;
            out.push(u8::from_str_radix(digits, 16).ok()?);
        } else {
            out.push(b);
        }
    }
    String::from_utf8(out).ok()
}

/// The color and title of a quote that starts with `[!TIP]` or the like
pub fn alert(kind: BlockQuoteKind, dark: bool) -> (Color32, &'static str) {
    let (dark_color, light_color, title) = match kind {
        BlockQuoteKind::Note => (0x58a6ff, 0x0969da, "Note"),
        BlockQuoteKind::Tip => (0x56d364, 0x1a7f37, "Tip"),
        BlockQuoteKind::Important => (0xbc8cff, 0x8250df, "Important"),
        BlockQuoteKind::Warning => (0xe3b341, 0x9a6700, "Warning"),
        BlockQuoteKind::Caution => (0xff7b72, 0xcf222e, "Caution"),
    };
    let c: u32 = if dark { dark_color } else { light_color };
    let color = Color32::from_rgb((c >> 16) as u8, (c >> 8) as u8, c as u8);
    (color, title)
}

/// Widths for columns that want `natural`: narrow columns get what they
/// want, the others share the rest, but not less than `min`.
fn share(natural: &[f32], available: f32, min: f32) -> Vec<f32> {
    let mut widths = natural.to_vec();
    let mut open: Vec<usize> = (0..natural.len()).collect();
    let mut left = available;
    loop {
        let equal = (left / open.len().max(1) as f32).max(min);
        let (fit, wide): (Vec<_>, Vec<_>) = open.iter().partition(|&&i| natural[i] <= equal);
        if fit.is_empty() || wide.is_empty() {
            for i in wide {
                widths[i] = equal;
            }
            return widths;
        }
        left -= fit.iter().map(|&i| natural[i]).sum::<f32>();
        open = wide;
    }
}

/// Text in the colors of its syntax.
pub fn code_job(
    text: &str,
    looks: impl Iterator<Item = (usize, Look)>,
    font: &FontId,
    normal: Color32,
    line_height: Option<f32>,
) -> LayoutJob {
    if text.is_empty() {
        // Still one row, as high as the others
        let mut job = LayoutJob::simple_singleline(String::new(), font.clone(), normal);
        for section in &mut job.sections {
            section.format.line_height = line_height;
        }
        return job;
    }
    let mut job = LayoutJob::default();
    let mut at = 0;
    for (len, look) in looks {
        let color = look.color.unwrap_or(normal);
        let format = TextFormat {
            italics: look.italics,
            underline: if look.underline {
                Stroke::new(1., color)
            } else {
                Stroke::NONE
            },
            line_height,
            ..TextFormat::simple(font.clone(), color)
        };
        job.append(&text[at..at + len], 0., format);
        at += len;
    }
    job
}

#[cfg(test)]
mod tests {
    use super::*;

    fn blocks(text: &str) -> Vec<Block> {
        parse(text, true)
    }

    fn text(block: &Block) -> &Inline {
        match block {
            Block::Text(inline) | Block::Heading(_, inline) => inline,
            other => panic!("{other:?}"),
        }
    }

    #[test]
    fn inline_marks() {
        let all = blocks("a **b *c*** ~~d~~ `e` [f](http://g)");
        let inline = text(&all[0]);
        assert_eq!(inline.text, "a b c d e f");
        let marked = |find: &str| {
            let at = inline.text.find(find).unwrap();
            let mut end = 0;
            let part = inline.parts.iter().find(|(len, _)| {
                end += len;
                at < end
            });
            part.unwrap().1.clone()
        };
        assert!(marked("b").bold && !marked("b").italic);
        assert!(marked("c").bold && marked("c").italic);
        assert!(marked("d").strike && !marked("d").bold);
        assert!(marked("e").code);
        assert_eq!(marked("f").link.as_deref(), Some("http://g"));
        assert_eq!(marked("a"), Mark::default());
    }

    #[test]
    fn tasks_know_their_place_and_toggle() {
        let mut source = "- [ ] ä\n- [x] b\n  - c\n".to_string();
        let all = blocks(&source);
        let Block::List { start: None, items } = &all[0] else {
            panic!("{all:?}");
        };
        let (checked, range) = items[1].task.clone().unwrap();
        assert!(checked && !items[0].task.as_ref().unwrap().0);
        assert_eq!(items[1].blocks.len(), 2);
        toggle_task(&mut source, range);
        assert_eq!(source, "- [ ] ä\n- [ ] b\n  - c\n");
        toggle_task(&mut source, items[0].task.clone().unwrap().1);
        assert_eq!(source, "- [x] ä\n- [ ] b\n  - c\n");
        toggle_task(&mut source, 900..903);
    }

    #[test]
    fn tables_quotes_and_images() {
        let all =
            blocks("| a | b |\n|---|:-:|\n| 1 | x<br>y |\n\n> [!WARNING]\n> hi\n\nx ![i](p.png) y");
        let Block::Table { align, rows } = &all[0] else {
            panic!("{all:?}");
        };
        assert_eq!(align[1], Alignment::Center);
        assert_eq!(rows.len(), 2);
        assert_eq!(rows[1][1].text, "x\ny");
        assert!(matches!(&all[1], Block::Quote(Some(BlockQuoteKind::Warning), b) if b.len() == 1));
        assert_eq!(text(&all[2]).text, "x ");
        assert!(matches!(&all[3], Block::Image { url, .. } if url == "p.png"));
        assert_eq!(text(&all[4]).text, " y");
    }

    #[test]
    fn finds_bare_links() {
        let link = |t: &'static str| bare_link(t).map(|r| &t[r]);
        assert_eq!(link("see https://a.b/c."), Some("https://a.b/c"));
        assert_eq!(link("(www.a.b/x_(y))"), Some("www.a.b/x_(y)"));
        assert_eq!(link("https:// ä http://ü.de, x"), Some("http://ü.de"));
        assert_eq!(link("awww. nothing"), None);
        assert_eq!(link("xhttp://a"), None);
    }

    #[test]
    fn shares_widths() {
        assert_eq!(share(&[50., 80.], 500., 60.), [50., 80.]);
        assert_eq!(share(&[50., 900., 900.], 450., 60.), [50., 200., 200.]);
        assert_eq!(share(&[900., 900.], 50., 60.), [60., 60.]);
    }

    #[test]
    fn local_files_only() {
        let folder = Some(Path::new("/d"));
        assert_eq!(local_file("a%20b.md#x", folder), Some("/d/a b.md".into()));
        assert_eq!(local_file("https://a/b", folder), None);
        assert_eq!(local_file("#top", folder), None);
        assert_eq!(local_file("a", None), None);
        assert_eq!(local_file("50%", folder), None);
    }

    #[test]
    fn odd_input_does_not_panic() {
        for text in [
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
            "[^1]: x\n\n[^1]",
            "<div>\n\n</div>",
        ] {
            blocks(text);
        }
    }
}

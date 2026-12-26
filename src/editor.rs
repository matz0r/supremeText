//! One open text as the panes show it: the text field with colors, line
//! numbers and matches, or the Markdown preview.

use crate::document::{self, Document};
use crate::edit::{self, Markup, Selection};
use crate::highlight::{self, Highlighter, Syntax};
use crate::live::{self, Live, Paint};
use crate::markdown::{self, Preview};
use crate::style;
use eframe::egui::{
    self, Color32, FontId, Key, Margin, Rect, Shape, TextEdit, Ui,
    text::{CCursor, CCursorRange, LayoutJob},
    text_edit::TextEditState,
    util::undoer::{Settings, Undoer},
    vec2,
};
use std::cell::RefCell;
use std::ops::Range;
use std::time::{Duration, Instant};

const FONT: f32 = 14.;
const LINE_HEIGHT: f32 = 20.;

#[derive(Clone, Copy)]
pub struct View {
    pub text_size: u16,
    pub wrap: bool,
    pub minimap: bool,
    pub numbers: bool,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Mode {
    Raw,
    Edit,
    Read,
}

pub struct Editor {
    pub doc: Document,
    pub syntax: Syntax,
    highlighter: Option<Highlighter>,
    /// Laid out for the text with this hash, theme, and width if formatted;
    /// `None`: outdated
    job: Option<(JobKey, LayoutJob)>,
    /// Formatting of the text with this hash and theme
    live: Option<((u64, bool), Live)>,
    /// Markdown is shown formatted while editing
    is_live: bool,
    /// When the colors of a long text were last brought up to date
    colored: Instant,
    preview: Option<Preview>,
    /// Width of the text without word wrap, from the last frame
    width: f32,
    minimap_scroll: Option<f32>,
    /// Bring the cursor into view in the next frame
    pub scroll_to_cursor: bool,
    /// Line and column of the cursor, from 1, and selected characters
    pub position: (usize, usize, usize),
}

type JobKey = (u64, bool, Option<u32>, u16);

/// Matches of the search, in characters
pub struct Matches<'a> {
    pub ranges: &'a [Range<usize>],
}

impl Editor {
    pub fn new(ctx: &egui::Context, doc: Document) -> Self {
        let id = Self::field_id(doc.id);
        let mut state = TextEditState::load(ctx, id).unwrap_or_default();
        if state.cursor.char_range().is_none() {
            state
                .cursor
                .set_char_range(Some(CCursorRange::one(CCursor::new(0))));
        }
        // Each undo step is a copy of the text.
        if doc.text.len() > 256 * 1024 {
            state.set_undoer(Undoer::with_settings(Settings {
                max_undos: 20,
                ..Default::default()
            }));
        }
        state.store(ctx, id);
        Self {
            syntax: syntax(&doc),
            doc,
            highlighter: None,
            job: None,
            live: None,
            is_live: false,
            colored: Instant::now(),
            preview: None,
            width: 0.,
            minimap_scroll: None,
            scroll_to_cursor: false,
            position: (1, 1, 0),
        }
    }

    pub fn field_id(id: u64) -> egui::Id {
        egui::Id::unique(("editor", id))
    }

    pub fn id(&self) -> egui::Id {
        Self::field_id(self.doc.id)
    }

    /// The file name changed, and maybe with it the syntax.
    pub fn renamed(&mut self) {
        self.syntax = syntax(&self.doc);
    }

    /// Selected bytes
    pub fn selection(&self, ctx: &egui::Context) -> Selection {
        let range = TextEditState::load(ctx, self.id())
            .and_then(|s| s.cursor.char_range())
            .map_or(0..0, |r| {
                let r = r.as_sorted_char_range();
                r.start.0..r.end.0
            });
        edit::byte_of(&self.doc.text, range.start)..edit::byte_of(&self.doc.text, range.end)
    }

    pub fn select(&mut self, ctx: &egui::Context, sel: Selection) {
        let mut state = TextEditState::load(ctx, self.id()).unwrap_or_default();
        state.cursor.set_char_range(Some(self.cursor_range(&sel)));
        state.store(ctx, self.id());
        self.scroll_to_cursor = true;
    }

    fn cursor_range(&self, sel: &Selection) -> CCursorRange {
        let char_of = |byte| CCursor::new(edit::char_of(&self.doc.text, byte));
        CCursorRange::two(char_of(sel.start), char_of(sel.end))
    }

    /// Changes the text as one step for Undo.
    pub fn change(
        &mut self,
        ctx: &egui::Context,
        change: impl FnOnce(&mut String, Selection) -> Selection,
    ) {
        let sel = self.selection(ctx);
        let mut state = TextEditState::load(ctx, self.id()).unwrap_or_default();
        let mut undoer = state.undoer();
        undoer.add_undo(&(self.cursor_range(&sel), self.doc.text.clone()));
        let sel = change(&mut self.doc.text, sel);
        let range = self.cursor_range(&sel);
        undoer.add_undo(&(range, self.doc.text.clone()));
        state.set_undoer(undoer);
        state.cursor.set_char_range(Some(range));
        state.store(ctx, self.id());
        self.scroll_to_cursor = true;
        self.doc.touched();
    }

    pub fn markup(&mut self, ctx: &egui::Context, markup: Markup) {
        if self.is_live {
            let dark = ctx.global_style().visuals.dark_mode;
            let sel = self.selection(ctx);
            let live = live_for(&mut self.live, &self.doc.text, dark);
            let mut sel = live.balance(sel, false);
            let marks = markup.marker().map_or(Vec::new(), |marker| {
                live.marks_inside(&self.doc.text, &sel, marker)
            });
            self.change(ctx, |text, _| {
                for mark in marks.into_iter().rev() {
                    sel.end -= mark.len();
                    text.replace_range(mark, "");
                }
                if let Some(marker) = markup.marker()
                    && let Some(sel) = Live::new(text, dark).unmark(text, sel.clone(), marker)
                {
                    return sel;
                }
                edit::markup(text, sel, markup)
            });
        } else {
            self.change(ctx, |text, sel| edit::markup(text, sel, markup));
        }
        ctx.memory_mut(|m| m.request_focus(self.id()));
    }

    /// Keys that would stop at, or delete, characters that can't be seen.
    fn live_keys(&mut self, ui: &Ui) {
        let ctx = ui.ctx();
        if !ctx.memory(|m| m.has_focus(self.id())) {
            return;
        }
        let dark = ui.visuals().dark_mode;
        let (typed, cut) = ctx.input(|i| {
            let is = |f: fn(&egui::Event) -> bool| i.events.iter().any(f);
            (
                is(|e| matches!(e, egui::Event::Text(_) | egui::Event::Paste(_))),
                is(|e| matches!(e, egui::Event::Cut)),
            )
        });
        let (left, right, backspace, delete) = ctx.input(|i| {
            let down = |key| i.key_pressed(key) && !i.modifiers.alt;
            (
                down(Key::ArrowLeft),
                down(Key::ArrowRight),
                down(Key::Backspace),
                down(Key::Delete),
            )
        });
        if !(left || right || backspace || delete || typed || cut) {
            return;
        }
        let live = live_for(&mut self.live, &self.doc.text, dark);
        let Some(mut state) = TextEditState::load(ctx, Self::field_id(self.doc.id)) else {
            return;
        };
        let Some(mut range) = state.cursor.char_range() else {
            return;
        };
        let text = &self.doc.text;
        let at = edit::byte_of(text, range.primary.index.0);
        if backspace && range.is_empty() {
            if let Some(range) = live.backspace(text, at)
                && pressed(ctx, Keys::NONE, Key::Backspace)
            {
                self.change(ctx, |text, _| {
                    text.replace_range(range.clone(), "");
                    range.start..range.start
                });
            }
            return;
        }
        if (backspace || delete || typed || cut) && !range.is_empty() {
            let old = range.as_sorted_char_range();
            let old = edit::byte_of(text, old.start.0)..edit::byte_of(text, old.end.0);
            let new = live.balance(old, !typed);
            let range = self.cursor_range(&new);
            state.cursor.set_char_range(Some(range));
            state.store(ctx, self.id());
            return;
        }
        if !(left || right || delete) {
            return;
        }
        let new = live.skip(at, right || delete);
        if new != at {
            let empty = range.is_empty();
            range.primary = CCursor::new(edit::char_of(text, new));
            if empty {
                range.secondary = range.primary;
            }
            state.cursor.set_char_range(Some(range));
            state.store(ctx, Self::field_id(self.doc.id));
        }
    }

    /// Key commands the text field doesn't have, while it has the focus.
    fn keys(&mut self, ui: &Ui) {
        const NONE: Keys = Keys::NONE;
        const SHIFT: Keys = Keys::SHIFT;
        const CTRL: Keys = Keys::CTRL;
        const CTRL_SHIFT: Keys = Keys::CTRL_SHIFT;
        let ctx = ui.ctx();
        if !ctx.memory(|m| m.has_focus(self.id())) {
            return;
        }
        let markdown = self.doc.is_markdown();
        if pressed(ctx, NONE, Key::Tab) {
            self.change(ctx, edit::indent);
        }
        if pressed(ctx, SHIFT, Key::Tab) {
            self.change(ctx, edit::unindent);
        }
        if pressed(ctx, NONE, Key::Enter) {
            self.change(ctx, |t, s| edit::new_line(t, s, markdown));
        }
        if pressed(ctx, CTRL_SHIFT, Key::D) {
            self.change(ctx, edit::duplicate_lines);
        }
        if pressed(ctx, CTRL_SHIFT, Key::K) {
            self.change(ctx, edit::delete_lines);
        }
        if pressed(ctx, CTRL_SHIFT, Key::ArrowUp) {
            self.change(ctx, |t, s| edit::move_lines(t, s, true));
        }
        if pressed(ctx, CTRL_SHIFT, Key::ArrowDown) {
            self.change(ctx, |t, s| edit::move_lines(t, s, false));
        }
        // On many keyboards the slash needs Shift.
        if (pressed(ctx, CTRL, Key::Slash) || pressed(ctx, CTRL_SHIFT, Key::Slash))
            && let Some(token) = edit::line_comment(&self.syntax.name)
        {
            self.change(ctx, |t, s| edit::toggle_comment(t, s, token));
        }
        if markdown {
            for (key, markup) in [
                (Key::B, Markup::Bold),
                (Key::I, Markup::Italic),
                (Key::K, Markup::Link),
            ] {
                if pressed(ctx, CTRL, key) {
                    self.markup(ctx, markup);
                }
            }
        }
    }

    pub fn can_format(&self) -> bool {
        self.doc.is_formatted() && self.doc.text.len() <= live::MAX_TEXT
    }

    pub fn mode(&self, default_raw: bool) -> Mode {
        if self.doc.in_reading_mode() {
            Mode::Read
        } else if self.doc.raw.unwrap_or(default_raw) || !self.can_format() {
            Mode::Raw
        } else {
            Mode::Edit
        }
    }

    pub fn set_mode(&mut self, mode: Mode) {
        self.doc.preview = mode == Mode::Read;
        if !self.doc.preview {
            self.doc.raw = Some(mode == Mode::Raw);
        }
    }

    pub fn show(&mut self, ui: &mut Ui, view: View, default_raw: bool, matches: Option<Matches>) {
        let mode = self.mode(default_raw);
        if mode == Mode::Read {
            self.show_preview(ui, view.text_size as f32 / 100.);
        } else {
            let is_live = mode == Mode::Edit;
            self.is_live = is_live;
            self.keys(ui);
            if is_live {
                self.live_keys(ui);
            }
            self.show_field(ui, view, is_live, matches);
        }
    }

    fn show_preview(&mut self, ui: &mut Ui, scale: f32) {
        let dark = ui.visuals().dark_mode;
        let revision = self.doc.revision;
        if self
            .preview
            .as_ref()
            .is_none_or(|p| !p.is_for(revision, dark))
        {
            self.preview = Some(Preview::new(&self.doc.text, revision, dark));
        }
        let folder = self.doc.path.as_ref().and_then(|p| p.parent());
        egui::ScrollArea::vertical()
            .id_salt(("preview", self.doc.id))
            .auto_shrink(false)
            .show(ui, |ui| {
                egui::Frame::new()
                    .inner_margin(Margin::symmetric(24, 16))
                    .show(ui, |ui| {
                        let preview = self.preview.as_ref().expect("just made");
                        preview.show(ui, folder, scale);
                    });
            });
    }

    fn show_field(&mut self, ui: &mut Ui, view: View, is_live: bool, matches: Option<Matches>) {
        let id = self.id();
        let dark = ui.visuals().dark_mode;
        let syntax = self.syntax;
        if self
            .highlighter
            .as_ref()
            .is_none_or(|h| !h.matches(syntax, dark))
        {
            self.highlighter = Some(Highlighter::new(syntax, dark));
            self.job = None;
        }
        let Self {
            doc,
            highlighter,
            job,
            live,
            colored,
            ..
        } = self;
        let highlighter = highlighter.as_mut().expect("just made");
        let mut finished = true;
        if !is_live
            && let Some(((hash, ..), _)) = job
            && *hash == document::hash(&doc.text)
            && doc.text.len() <= highlight::MAX_TEXT
        {
            // The rest of a long text, a bit in each frame
            let before = highlighter.is_finished();
            finished = highlighter.parse(&doc.text, Duration::from_millis(25));
            // Laying out a long text takes longer than parsing a bit of it.
            if !before && (finished || colored.elapsed() > Duration::from_millis(500)) {
                *job = None;
                *colored = Instant::now();
            }
        }
        let scale = view.text_size as f32 / 100.;
        let font = FontId::monospace(FONT * scale);
        let number_font = FontId::monospace((FONT - 1.) * scale);
        let line_height = LINE_HEIGHT * scale;
        let color = ui.visuals().text_color();
        // Used by the layouter, and after it for the rest
        let live = RefCell::new(live);
        let wrap = view.wrap;
        let mut layouter = |ui: &Ui, text: &dyn egui::TextBuffer, width: f32| {
            let text = text.as_str();
            let key = (
                document::hash(text),
                dark,
                is_live.then_some(width.to_bits()),
                view.text_size,
            );
            if job.as_ref().is_none_or(|(k, _)| *k != key) {
                let new = if is_live {
                    live_for(&mut live.borrow_mut(), text, dark).job(ui, text, width, scale)
                } else if text.len() > highlight::MAX_TEXT {
                    let all = std::iter::once((text.len(), highlight::Look::default()));
                    markdown::code_job(text, all, &font, color, Some(line_height))
                } else {
                    highlighter.set_text(text);
                    finished &= highlighter.parse(text, Duration::from_millis(8));
                    let looks = highlighter.spans();
                    markdown::code_job(text, looks, &font, color, Some(line_height))
                };
                *job = Some((key, new));
            }
            let (_, job) = job.as_ref().expect("just made");
            let mut job = job.clone();
            job.keep_trailing_whitespace = true;
            job.wrap.max_width = if wrap { width } else { f32::INFINITY };
            ui.fonts_mut(|f| f.layout_job(job))
        };

        let left = if view.numbers {
            let digits = (doc.text.matches('\n').count() + 1).max(100).ilog10() + 1;
            let digit = ui.fonts_mut(|f| f.glyph_width(&number_font, '0'));
            (digits as f32 * digit + 26.).min(120.) as i8
        } else if is_live {
            24
        } else {
            14
        };
        let margin = Margin {
            left,
            right: 14,
            top: 6,
            bottom: 6,
        };
        let area = if wrap {
            egui::ScrollArea::vertical()
        } else {
            egui::ScrollArea::both()
        };
        let area = area.id_salt(("text", doc.id)).auto_shrink(false);
        let bounds = ui.available_rect_before_wrap();
        let map_width = if view.minimap {
            (bounds.width() * 0.12).clamp(0., 92.)
        } else {
            0.
        };
        let mut area = area
            .max_width(bounds.width() - map_width)
            .min_scrolled_width(0.);
        if let Some(offset) = self.minimap_scroll.take() {
            area = area.vertical_scroll_offset(offset);
        }
        let last_width = self.width;
        let scroll = std::mem::take(&mut self.scroll_to_cursor);
        // The text field drops its selection while it doesn't have the focus,
        // but the Markdown buttons and the search need it.
        let selection = (!ui.memory(|m| m.owns_ime_events(id)))
            .then(|| TextEditState::load(ui.ctx(), id)?.cursor.char_range())
            .flatten();
        let before = TextEditState::load(ui.ctx(), id)
            .and_then(|s| s.cursor.char_range())
            .map_or(0, |r| r.primary.index.0);
        let folder = doc
            .path
            .as_ref()
            .and_then(|p| p.parent().map(|p| p.to_owned()));
        let mut toggled = None;
        let shown = area.show_viewport(ui, |ui, viewport| {
            let back = ui.painter().add(Shape::Noop);
            let min_width = if wrap {
                viewport.width()
            } else {
                viewport
                    .width()
                    .max(last_width + margin.leftf() + margin.rightf() + 2.)
            };
            let mut output = TextEdit::multiline(&mut doc.text)
                .id(id)
                .frame(egui::Frame::new().inner_margin(margin))
                .desired_width(f32::INFINITY)
                .min_size(vec2(min_width, viewport.height()))
                .cursor_at_end(false)
                .lock_focus(true)
                .layouter(&mut layouter)
                .show(ui);
            if output.response.response.changed() {
                doc.touched();
            }
            if let Some(selection) = selection
                && output.state.cursor.char_range() == Some(CCursorRange::one(selection.primary))
                && !output.response.response.is_pointer_button_down_on()
                && !output.response.response.changed()
            {
                output.state.cursor.set_char_range(Some(selection));
                output.state.clone().store(ui.ctx(), id);
            }
            let mut live = live.borrow_mut();
            let live = is_live.then(|| live_for(&mut live, &doc.text, dark));
            if let Some(live) = live
                && let Some(mut range) = output.state.cursor.char_range()
            {
                let at = edit::byte_of(&doc.text, range.primary.index.0);
                let settled = live.settle(at, edit::byte_of(&doc.text, before));
                if settled != at {
                    let empty = range.is_empty();
                    range.primary = CCursor::new(edit::char_of(&doc.text, settled));
                    if empty {
                        range.secondary = range.primary;
                    }
                    output.state.cursor.set_char_range(Some(range));
                    output.state.clone().store(ui.ctx(), id);
                    ui.ctx().request_repaint();
                }
                // Links open with Ctrl: a plain click places the cursor.
                let response = &output.response.response;
                if let Some(pointer) = response.hover_pos()
                    && ui.input(|i| i.modifiers.command)
                {
                    let over = output.galley.cursor_from_pos(pointer - output.galley_pos);
                    if let Some(link) = live.link(edit::byte_of(&doc.text, over.index.0)) {
                        ui.set_cursor_icon(egui::CursorIcon::PointingHand);
                        if response.clicked() {
                            markdown::open_link(ui, link, folder.as_deref());
                        }
                    }
                }
            }
            let galley = &output.galley;
            let origin = output.galley_pos.to_vec2();
            let clip = ui.clip_rect();
            let cursor = output.state.cursor.range(galley);
            let mut under = Vec::new();

            if let Some(cursor) = cursor {
                let at = galley.pos_from_cursor(cursor.primary).translate(origin);
                if scroll {
                    // With some lines around it
                    ui.scroll_to_rect(at.expand2(vec2(40., 4. * line_height)), None);
                }
                if ui.memory(|m| m.has_focus(id)) {
                    let line = Rect::from_x_y_ranges(clip.x_range(), at.y_range());
                    under.push(Shape::rect_filled(line, 0., line_color(ui)));
                }
            }
            // Rows on screen: line numbers, and which characters they show
            let current = cursor.map_or(0, |c| {
                let until = c.primary.index.0;
                1 + doc.text.chars().take(until).filter(|&c| c == '\n').count()
            });
            let mut numbers = Vec::new();
            let mut visible: Option<Range<usize>> = None;
            let (mut line, mut first, mut index) = (1, true, 0);
            for row in &galley.rows {
                let end = index + row.char_count_including_newline().0;
                let y = row.rect().y_range();
                if y.min + origin.y > clip.bottom() {
                    break;
                }
                if y.max + origin.y >= clip.top() {
                    if view.numbers && first {
                        numbers.push((line, y.center() + origin.y));
                    }
                    visible = Some(visible.map_or(index, |v| v.start)..end);
                }
                first = row.ends_with_newline;
                line += first as usize;
                index = end;
            }
            if let (Some(live), Some(visible)) = (live, &visible) {
                toggled = paint_live(ui, live, scale, galley, origin, visible, &mut under);
            }
            if let (Some(matches), Some(visible)) = (matches, visible) {
                let selected = cursor.map(|c| c.as_sorted_char_range());
                let from = matches.ranges.partition_point(|m| m.end < visible.start);
                for m in matches.ranges[from..]
                    .iter()
                    .take_while(|m| m.start < visible.end)
                    .take(2000)
                {
                    let start = galley.pos_from_cursor(CCursor::new(m.start));
                    let mut end = galley.pos_from_cursor(CCursor::new(m.end));
                    if end.top() != start.top() {
                        end = start.with_max_x(galley.rect.right());
                    }
                    let rect = start.union(end).translate(origin);
                    let is_current = selected
                        .as_ref()
                        .is_some_and(|s| (s.start.0..s.end.0) == *m);
                    let color =
                        style::accent(ui).gamma_multiply(if is_current { 0.6 } else { 0.25 });
                    under.push(Shape::rect_filled(rect, 2., color));
                }
            }
            ui.painter().set(back, Shape::Vec(under));

            // The line numbers stay in place when the text scrolls sideways.
            let column = Rect::from_min_max(
                clip.min,
                egui::pos2(clip.left() + margin.leftf() - 8., clip.bottom()),
            );
            if view.numbers && !wrap {
                ui.painter()
                    .rect_filled(column, 0., ui.visuals().extreme_bg_color);
            }
            for (line, y) in numbers {
                let color = if line == current {
                    ui.visuals().text_color()
                } else {
                    ui.visuals().weak_text_color().gamma_multiply(0.7)
                };
                ui.painter().text(
                    egui::pos2(column.right() - 6., y),
                    egui::Align2::RIGHT_CENTER,
                    line,
                    number_font.clone(),
                    color,
                );
            }
            let position = cursor.map_or((1, 1, 0), |c| {
                let at = c.primary.index.0;
                let column = doc
                    .text
                    .chars()
                    .take(at)
                    .fold(1, |column, c| if c == '\n' { 1 } else { column + 1 });
                let sel = c.as_sorted_char_range();
                (current, column, sel.end.0 - sel.start.0)
            });
            (output.galley, position)
        });
        let (galley, position) = shown.inner;
        let width = galley.size().x;
        if map_width > 0. && bounds.height() > 0. {
            let rect = bounds.with_min_x(bounds.right() - map_width);
            self.minimap_scroll = crate::minimap::show(
                ui,
                rect,
                &galley,
                shown.state.clamped_offset().y,
                shown.content_size.y,
                shown.inner_rect.height(),
            );
        }
        if let Some(range) = toggled {
            self.change(ui.ctx(), |text, sel| {
                markdown::toggle_task(text, range);
                sel
            });
            self.scroll_to_cursor = false;
        }
        self.position = position;
        if (width - self.width).abs() > 0.5 {
            self.width = width;
            if !wrap {
                ui.ctx().request_repaint();
            }
        }
        if !finished {
            ui.ctx().request_repaint();
        }
    }
}

fn live_for<'a>(live: &'a mut Option<((u64, bool), Live)>, text: &str, dark: bool) -> &'a Live {
    let key = (document::hash(text), dark);
    if live.as_ref().is_none_or(|(k, _)| *k != key) {
        *live = Some((key, Live::new(text, dark)));
    }
    &live.as_ref().expect("just made").1
}

/// Paints what stands for Markdown marks, as far as it is on screen
/// (characters `visible`): below the text into `under`, the rest right away.
/// Returns the place of a task's `[ ]` if its box was clicked.
fn paint_live(
    ui: &Ui,
    live: &Live,
    scale: f32,
    galley: &egui::Galley,
    origin: egui::Vec2,
    visible: &Range<usize>,
    under: &mut Vec<Shape>,
) -> Option<Range<usize>> {
    let mut toggled = None;
    let text = galley.text();
    let mut bars: Vec<(Rect, Color32)> = Vec::new();
    let dark = ui.visuals().dark_mode;
    let border = ui.visuals().widgets.noninteractive.bg_stroke;
    let weak = ui.visuals().weak_text_color();
    let start = edit::byte_of(text, visible.start);
    let end = edit::byte_of(text, visible.end);
    let place = |byte: usize| {
        let cursor =
            CCursor::new(visible.start + text[start..byte.clamp(start, end)].chars().count());
        galley.pos_from_cursor(cursor).translate(origin)
    };
    let left = origin.x;
    let right = ui.clip_rect().right() - 16.;
    for (range, paint) in &live.paint {
        if range.start > end {
            break;
        }
        if range.end < start {
            continue;
        }
        let from = place(range.start);
        let to = place(range.end);
        match paint {
            Paint::Bullet => {
                let center = egui::pos2(from.left() + 5., from.center().y);
                ui.painter()
                    .circle_filled(center, 2.5, ui.visuals().text_color());
            }
            Paint::Task(checked) => {
                let middle = egui::pos2((from.left() + to.left()) / 2., from.center().y);
                let rect = Rect::from_center_size(middle, vec2(15., 15.));
                let task = ui.scope_id().with(("live-task", range.start));
                if markdown::task_box(ui, rect, task, *checked) {
                    toggled = Some(range.clone());
                }
            }
            Paint::Quote(kind) => {
                let color = kind.map_or(weak, |k| markdown::alert(k, dark).0);
                let bar = Rect::from_min_size(from.min, vec2(4., from.height()));
                // One bar for all lines of a quote
                let above = bars.iter_mut().rev().find(|(b, c)| {
                    *c == color && b.left() == bar.left() && (b.bottom() - bar.top()).abs() < 2.
                });
                match above {
                    Some((above, _)) => above.max.y = bar.bottom(),
                    None => bars.push((bar, color)),
                }
            }
            Paint::Alert(kind) => {
                let (color, title) = markdown::alert(*kind, dark);
                let font = FontId::new(live::BODY * scale, style::bold());
                let at = from.left_center();
                ui.painter()
                    .text(at, egui::Align2::LEFT_CENTER, title, font, color);
            }
            Paint::InlineCode => {
                let fill = ui.visuals().widgets.inactive.bg_fill;
                for row in &galley.rows {
                    let row = row.rect().translate(origin);
                    let y = row.center().y;
                    if y < from.top() || y > to.bottom() {
                        continue;
                    }
                    let first = from.y_range().contains(y);
                    let last = to.y_range().contains(y);
                    let x = if first { from.left() } else { row.left() }..=if last {
                        to.left()
                    } else {
                        row.right()
                    };
                    if x.end() > x.start() {
                        let height = (from.height() * 0.8)
                            .min(row.height() - 4.)
                            .min(live::BODY * scale * 1.3);
                        let y = y - height / 2. ..=y + height / 2.;
                        let rect = Rect::from_x_y_ranges(x, y).expand2(vec2(2., 0.));
                        under.push(Shape::rect_filled(rect, 3., fill));
                    }
                }
            }
            Paint::Rule => {
                let color = egui::Stroke::new(2., border.color);
                ui.painter().hline(left..=right, from.center().y, color);
            }
            Paint::Code => {
                // The range ends behind the last line.
                let last = place(range.end - 1);
                let rect = Rect::from_min_max(
                    egui::pos2(left - 10., from.top() - live::FENCE),
                    egui::pos2(right, last.bottom() + live::FENCE),
                );
                let fill = ui.visuals().faint_bg_color;
                under.push(Shape::rect_filled(rect, 6., fill));
            }
            Paint::Row { pipes, index } => {
                // A row over several lines has no straight borders.
                if from.top() != to.top() {
                    continue;
                }
                let x = |pipe: usize| place(pipe).left() + 2.;
                let blank = |range: Range<usize>| text[range].trim().is_empty();
                let mut rect = Rect::from_min_max(from.min, to.max);
                if let Some(&pipe) = pipes.first()
                    && blank(range.start..pipe)
                {
                    rect.min.x = x(pipe);
                } else {
                    rect.min.x -= 8.;
                }
                if *index == 0 {
                    // Over the hidden line below the header
                    rect.max.y += 1.;
                }
                if let Some(&pipe) = pipes.last()
                    && blank(pipe + 1..range.end)
                {
                    rect.max.x = x(pipe);
                }
                if *index > 0 && index % 2 == 0 {
                    let fill = ui.visuals().faint_bg_color;
                    under.push(Shape::rect_filled(rect, 0., fill));
                }
                let painter = ui.painter();
                if *index == 0 {
                    painter.hline(rect.x_range(), rect.top(), border);
                }
                painter.hline(rect.x_range(), rect.bottom(), border);
                for x in [rect.left(), rect.right()] {
                    painter.vline(x, rect.y_range(), border);
                }
                for &pipe in pipes {
                    painter.vline(x(pipe), rect.y_range(), border);
                }
            }
        }
    }
    for (bar, color) in bars {
        ui.painter().rect_filled(bar, 2., color);
    }
    toggled
}

fn syntax(doc: &Document) -> Syntax {
    match &doc.path {
        Some(path) => highlight::syntax_for(Some(path), &doc.text),
        None => highlight::syntax_for_language("md"),
    }
}

fn line_color(ui: &Ui) -> Color32 {
    if ui.visuals().dark_mode {
        Color32::from_rgb(0x31, 0x32, 0x2b)
    } else {
        Color32::from_rgb(0xef, 0xf0, 0xee)
    }
}

/// Modifier keys, all of them: Ctrl+Alt is AltGr on Windows and must not
/// count as Ctrl.
#[derive(Clone, Copy)]
pub struct Keys {
    ctrl: bool,
    shift: bool,
}

impl Keys {
    pub const NONE: Self = Self {
        ctrl: false,
        shift: false,
    };
    pub const SHIFT: Self = Self {
        shift: true,
        ..Self::NONE
    };
    pub const CTRL: Self = Self {
        ctrl: true,
        ..Self::NONE
    };
    pub const CTRL_SHIFT: Self = Self {
        ctrl: true,
        shift: true,
    };
}

/// Whether the key was pressed with exactly these modifiers. Takes the key,
/// so nothing else reacts to it.
pub fn pressed(ctx: &egui::Context, keys: Keys, wanted: Key) -> bool {
    ctx.input_mut(|i| {
        let before = i.events.len();
        i.events.retain(|event| {
            !matches!(event, egui::Event::Key { key, pressed: true, modifiers: m, .. }
                if *key == wanted && m.command == keys.ctrl && m.shift == keys.shift && !m.alt)
        });
        i.events.len() < before
    })
}

#[test]
fn minimap_scrolls_live_text_and_numbers_toggle_independently() {
    use egui::{Event, pos2};
    let ctx = egui::Context::default();
    style::setup(&ctx);
    let mut doc = Document::new(1);
    doc.text = "A line of text\n".repeat(200);
    let mut editor = Editor::new(&ctx, doc);
    let mut frame = |numbers, minimap, events| {
        let input = egui::RawInput {
            screen_rect: Some(Rect::from_min_size(pos2(0., 0.), vec2(600., 400.))),
            events,
            ..Default::default()
        };
        let mut output = ctx.run_ui(input, |ui| {
            editor.show(
                ui,
                View {
                    text_size: 100,
                    wrap: true,
                    numbers,
                    minimap,
                },
                false,
                None,
            );
        });
        output.textures_delta.clear();
        let lines: Vec<usize> = output
            .shapes
            .iter()
            .filter_map(|s| match &s.shape {
                Shape::Text(t) => t.galley.text().parse().ok(),
                _ => None,
            })
            .collect();
        let map = output.shapes.iter().any(|s| matches!(&s.shape, Shape::Mesh(m) if !m.vertices.is_empty() && s.clip_rect.left() > 500.));
        assert_eq!(map, minimap);
        lines
    };
    assert!(frame(false, true, vec![]).is_empty());
    assert_eq!(frame(true, false, vec![]).first(), Some(&1));
    frame(true, true, vec![]);
    let button = |pressed| Event::PointerButton {
        pos: pos2(570., 300.),
        button: egui::PointerButton::Primary,
        pressed,
        modifiers: egui::Modifiers::NONE,
    };
    frame(true, true, vec![button(true), button(false)]);
    let lines = frame(true, true, vec![]);
    assert!(lines.contains(&150), "{lines:?}");
    frame(true, true, vec![button(true)]);
    frame(true, true, vec![Event::PointerMoved(pos2(570., 0.))]);
    assert_eq!(frame(true, true, vec![]).first(), Some(&1));
}

#[test]
fn markdown_modes_preserve_text_and_the_last_editing_mode() {
    let ctx = egui::Context::default();
    let mut doc = Document::new(1);
    doc.text = "# Heading\n- [ ] Task".into();
    let mut editor = Editor::new(&ctx, doc);
    assert_eq!(editor.mode(false), Mode::Edit);
    assert_eq!(editor.mode(true), Mode::Raw);
    for mode in [Mode::Raw, Mode::Edit] {
        editor.set_mode(mode);
        editor.set_mode(Mode::Read);
        assert_eq!(editor.mode(false), Mode::Read);
        editor.doc.preview = false;
        assert_eq!(editor.mode(mode == Mode::Edit), mode);
        assert_eq!(editor.doc.text, "# Heading\n- [ ] Task");
        assert!(!editor.doc.dirty);
    }
    editor.doc.text = "a".repeat(live::MAX_TEXT + 1);
    assert_eq!(editor.mode(false), Mode::Raw);
}

#[test]
fn text_size_updates_open_documents_in_all_modes() {
    let ctx = egui::Context::default();
    style::setup(&ctx);
    let mut doc = Document::new(1);
    doc.text = "Sample text".into();
    let mut editor = Editor::new(&ctx, doc);
    for mode in [Mode::Raw, Mode::Edit, Mode::Read] {
        editor.set_mode(mode);
        let mut size = |text_size| {
            let mut output = ctx.run_ui(Default::default(), |ui| {
                editor.show(
                    ui,
                    View {
                        text_size,
                        wrap: true,
                        numbers: false,
                        minimap: false,
                    },
                    false,
                    None,
                );
            });
            output.textures_delta.clear();
            output
                .shapes
                .iter()
                .find_map(|s| match &s.shape {
                    Shape::Text(t) if t.galley.text() == "Sample text" => Some(t.galley.size().y),
                    _ => None,
                })
                .expect("document text")
        };
        let normal = size(100);
        assert!(size(150) > normal, "{mode:?}");
        assert_eq!(size(100), normal);
    }
}

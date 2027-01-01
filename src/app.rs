//! The window: toolbar, the lists of open files, the two panes, and what
//! happens to files (opening, saving, closing, moving between the panes).

use crate::document::{Conflict, Document};
use crate::edit::Markup;
use crate::editor::{self, Editor, Keys, Matches, Mode, pressed};
use crate::find::Find;
use crate::instance::Instance;
use crate::session::{self, Saved, Session};
use crate::{config, install, markdown, style, update};
use eframe::egui::{
    self, Align, Color32, CornerRadius, FontId, Key, Layout, Margin, Rect, RichText, Sense, Stroke,
    Ui, UiBuilder, pos2, vec2,
};
use std::hash::{DefaultHasher, Hash, Hasher};
use std::path::{Path, PathBuf};
use std::sync::mpsc::{Receiver, channel};
use std::time::{Duration, Instant};

pub const NAMES: [&str; 2] = ["LEFT", "RIGHT"];
const ROW: f32 = 26.;
const HEADER: f32 = 32.;
/// How often the shown files are checked for changes by other programs
const DISK_INTERVAL: Duration = Duration::from_secs(2);
/// The session is saved this long after a change
const SESSION_DELAY: Duration = Duration::from_secs(2);

#[derive(Default)]
struct Pane {
    editors: Vec<Editor>,
    active: Option<u64>,
}

impl Pane {
    fn index(&self, id: u64) -> Option<usize> {
        self.editors.iter().position(|e| e.doc.id == id)
    }

    fn active(&mut self) -> Option<&mut Editor> {
        let id = self.active?;
        self.editors.iter_mut().find(|e| e.doc.id == id)
    }
}

/// The Markdown buttons in the toolbar
const MARKUP: [(egui::ImageSource<'static>, Markup, &str); 10] = [
    (style::HEADING, Markup::Heading, "Heading: #, ##, ###, none"),
    (style::BOLD, Markup::Bold, "Bold (Ctrl+B)"),
    (style::ITALIC, Markup::Italic, "Italic (Ctrl+I)"),
    (style::STRIKE, Markup::Strike, "Strikethrough"),
    (
        style::CODE,
        Markup::Code,
        "Code, or a code block for several lines",
    ),
    (style::LINK, Markup::Link, "Link (Ctrl+K)"),
    (style::LIST, Markup::List, "List"),
    (style::TASK, Markup::Task, "Task list"),
    (style::QUOTE, Markup::Quote, "Quote"),
    (style::TABLE, Markup::Table, "Table"),
];
const MARKUP_GAP: f32 = 1.;
const MARKUP_WIDTH: f32 = MARKUP.len() as f32 * (style::ICON_BUTTON.x + MARKUP_GAP) - MARKUP_GAP;

/// What the user asked for while the window was drawn; done afterwards.
enum Action {
    TogglePane(usize),
    New(usize),
    Open(usize),
    Activate(u64),
    Save(u64),
    SaveAs(u64),
    /// Replace another program's changes
    Overwrite(u64),
    Reload(u64),
    Close(u64),
    /// Close without saving
    Discard(u64),
    SaveAndClose(u64),
    Move {
        id: u64,
        pane: usize,
        /// Place in the list as it is now
        index: usize,
    },
    CopyPath(u64),
    Markup(u64, Markup),
}

/// A file dialog's result
enum Picked {
    Open(usize, Vec<PathBuf>),
    Save { id: u64, path: PathBuf, close: bool },
}

/// A file in the lists being dragged
struct Dragged(u64);

pub struct App {
    panes: [Pane; 2],
    /// The pane used last: new files open there
    focused: usize,
    /// In single-pane mode only the focused pane is visible.
    single_pane: bool,
    next_id: u64,
    split: f32,
    list_split: f32,
    view: editor::View,
    saved_text_size: u16,
    default_raw: bool,
    actions: Vec<Action>,
    find: Find,
    /// The "Go to line" field
    goto: Option<String>,
    /// Asks whether to save this text before closing it
    closing: Option<u64>,
    dialog: Option<Receiver<Option<Picked>>>,
    errors: Vec<String>,

    /// The text whose field had the focus in the last frame
    editing: Option<u64>,
    /// Give this text's field the focus
    focus_editor: bool,
    window_focused: bool,
    window_title: String,
    disk_checked: Instant,

    dir: PathBuf,
    /// `None` once another copy has taken over the session
    instance: Option<Instance>,
    opened: Receiver<Vec<PathBuf>>,
    /// Fingerprint of the session as saved, and when to save a newer one
    session_saved: u64,
    session_due: Option<Instant>,

    offer_install: bool,
    /// Running from the installed copy: the only one that offers updates
    update_eligible: bool,
    update: update::Settings,
    updating: bool,
    update_rx: Option<Receiver<update::Msg>>,
}

impl App {
    pub fn new(
        ctx: &egui::Context,
        mut instance: Instance,
        dir: PathBuf,
        files: Vec<PathBuf>,
    ) -> Self {
        let update_eligible = update::eligible();
        let opened = instance.listen(ctx);
        let settings = config::read();
        let text_size = config::value(&settings, "text-size")
            .and_then(|v| v.parse::<u16>().ok())
            .unwrap_or(100)
            .clamp(75, 200);
        let mut app = Self {
            panes: Default::default(),
            focused: 0,
            single_pane: false,
            next_id: 1,
            split: 0.5,
            list_split: 0.5,
            default_raw: config::value(&settings, "markdown-marks") == Some("yes"),
            saved_text_size: text_size,
            view: editor::View {
                text_size,
                wrap: config::value(&settings, "word-wrap") != Some("no"),
                minimap: config::value(&settings, "minimap") != Some("no"),
                numbers: config::value(&settings, "line-numbers") != Some("no"),
            },
            actions: Vec::new(),
            find: Find::default(),
            goto: None,
            closing: None,
            dialog: None,
            errors: Vec::new(),
            editing: None,
            focus_editor: true,
            window_focused: true,
            window_title: String::new(),
            disk_checked: Instant::now(),
            dir,
            instance: Some(instance),
            opened,
            session_saved: 0,
            session_due: None,
            offer_install: install::available(),
            update_eligible,
            // A downloaded copy neither reads nor changes the update settings.
            update: if update_eligible {
                update::Settings::load()
            } else {
                Default::default()
            },
            updating: false,
            update_rx: None,
        };
        match session::load(&app.dir) {
            Ok(session) => app.restore(ctx, session),
            Err(e) => app.errors.push(e),
        }
        for file in files {
            app.open_file(ctx, app.focused, file);
        }
        app.session_saved = app.fingerprint();
        if app.update_eligible
            && app.update.check
            && update::due(app.update.last_check, update::now())
        {
            app.update_rx = Some(update::check(ctx));
        }
        app
    }

    fn restore(&mut self, ctx: &egui::Context, session: Session) {
        self.next_id = session.next_id.max(1);
        self.focused = session.focused.min(1);
        self.single_pane = session.single_pane;
        self.list_split = session.list_split.unwrap_or(0.5).clamp(0.15, 0.85);
        self.split = session.split.unwrap_or(0.5).clamp(0.15, 0.85);
        for (pane, saved) in self.panes.iter_mut().zip(session.panes) {
            for saved in saved.documents {
                self.next_id = self.next_id.max(saved.id + 1);
                match saved.restore() {
                    Ok(doc) => pane.editors.push(Editor::new(ctx, doc)),
                    Err(e) => self.errors.push(e),
                }
            }
            pane.active = saved
                .active
                .filter(|&id| pane.index(id).is_some())
                .or(pane.editors.first().map(|e| e.doc.id));
        }
    }

    fn session(&self) -> Session {
        Session {
            panes: [0, 1].map(|i| session::Pane {
                documents: self.panes[i]
                    .editors
                    .iter()
                    .map(|e| Saved::new(&e.doc))
                    .collect(),
                active: self.panes[i].active,
            }),
            focused: self.focused,
            single_pane: self.single_pane,
            next_id: self.next_id,
            split: Some(self.split),
            list_split: Some(self.list_split),
        }
    }

    /// Changes with anything the session holds.
    fn fingerprint(&self) -> u64 {
        let mut hasher = DefaultHasher::new();
        for pane in &self.panes {
            pane.active.hash(&mut hasher);
            pane.editors.len().hash(&mut hasher);
            for Editor { doc, .. } in &pane.editors {
                (doc.id, &doc.path, doc.revision, doc.dirty).hash(&mut hasher);
                (doc.preview, doc.raw, doc.conflict.is_some(), doc.stamp).hash(&mut hasher);
            }
        }
        (self.focused, self.next_id, self.split.to_bits()).hash(&mut hasher);
        self.list_split.to_bits().hash(&mut hasher);
        self.single_pane.hash(&mut hasher);
        hasher.finish()
    }

    fn save_session(&mut self) -> Result<(), String> {
        self.session_due = None;
        if self.instance.is_none() {
            return Ok(());
        }
        session::save(&self.dir, &self.session())?;
        self.session_saved = self.fingerprint();
        Ok(())
    }

    fn editor(&mut self, id: u64) -> Option<&mut Editor> {
        let editors = self.panes.iter_mut().flat_map(|p| &mut p.editors);
        editors.into_iter().find(|e| e.doc.id == id)
    }

    fn pane_of(&self, id: u64) -> Option<usize> {
        self.panes.iter().position(|p| p.index(id).is_some())
    }

    fn focus_pane(&mut self, pane: usize) {
        if self.focused != pane {
            self.single_pane = false;
        }
        self.focused = pane;
        self.focus_editor = true;
    }

    fn activate(&mut self, id: u64) {
        let Some(pane) = self.pane_of(id) else {
            return;
        };
        self.panes[pane].active = Some(id);
        self.focus_pane(pane);
        if let Some(editor) = self.editor(id) {
            editor.doc.check_disk();
        }
    }

    fn add(&mut self, ctx: &egui::Context, pane: usize, doc: Document) {
        let id = doc.id;
        // Behind the active file
        let pane = &mut self.panes[pane];
        let at = pane
            .active
            .and_then(|a| pane.index(a))
            .map_or(pane.editors.len(), |i| i + 1);
        pane.editors.insert(at, Editor::new(ctx, doc));
        self.activate(id);
    }

    fn new_id(&mut self) -> u64 {
        self.next_id += 1;
        self.next_id - 1
    }

    /// Opens a file, or shows it where it is already open: two copies would
    /// overwrite each other's changes.
    fn open_file(&mut self, ctx: &egui::Context, pane: usize, path: PathBuf) {
        let same = |doc: &Document| {
            doc.path.as_ref().is_some_and(|p| {
                *p == path
                    || std::fs::canonicalize(p)
                        .is_ok_and(|p| std::fs::canonicalize(&path).is_ok_and(|q| p == q))
            })
        };
        let open = self.panes.iter().flat_map(|p| &p.editors);
        if let Some(id) = open.map(|e| &e.doc).find(|d| same(d)).map(|d| d.id) {
            self.activate(id);
            return;
        }
        let id = self.new_id();
        match Document::open(id, path) {
            Ok(doc) => self.add(ctx, pane, doc),
            Err(e) => self.errors.push(e),
        }
    }

    fn remove(&mut self, ctx: &egui::Context, id: u64) {
        let Some(pane) = self.pane_of(id) else {
            return;
        };
        self.take(pane, id);
        ctx.data_mut(|d| d.remove::<egui::text_edit::TextEditState>(Editor::field_id(id)));
        self.focus_editor = true;
    }

    /// Takes a text out of its pane, which then shows the one next to it.
    fn take(&mut self, pane: usize, id: u64) -> Option<Editor> {
        let pane = &mut self.panes[pane];
        let index = pane.index(id)?;
        let editor = pane.editors.remove(index);
        if pane.active == Some(id) {
            let next = pane.editors.get(index).or(pane.editors.last());
            pane.active = next.map(|e| e.doc.id);
        }
        Some(editor)
    }

    fn act(&mut self, ctx: &egui::Context, action: Action) {
        match action {
            Action::TogglePane(pane) => {
                if self.single_pane {
                    self.focus_pane(pane);
                } else {
                    self.focus_pane(1 - pane);
                    self.single_pane = true;
                }
            }
            Action::New(pane) => {
                let id = self.new_id();
                self.add(ctx, pane, Document::new(id));
            }
            Action::Open(pane) => self.pick_files(ctx, pane),
            Action::Activate(id) => self.activate(id),
            Action::Save(id) => self.save(ctx, id, false),
            Action::SaveAs(id) => self.pick_target(ctx, id, false),
            Action::Overwrite(id) => {
                if let Some(editor) = self.editor(id) {
                    editor.doc.write();
                }
            }
            Action::Reload(id) => {
                if let Some(editor) = self.editor(id) {
                    editor.doc.reload();
                }
            }
            Action::Close(id) => {
                let Some(editor) = self.editor(id) else {
                    return;
                };
                editor.doc.autosave();
                if editor.doc.has_unsaved_text() {
                    self.activate(id);
                    self.closing = Some(id);
                } else {
                    self.remove(ctx, id);
                }
            }
            Action::Discard(id) => self.remove(ctx, id),
            Action::SaveAndClose(id) => self.save(ctx, id, true),
            Action::Move { id, pane, index } => self.move_to(id, pane, index),
            Action::CopyPath(id) => {
                if let Some(path) = self.editor(id).and_then(|e| e.doc.path.as_ref()) {
                    ctx.copy_text(path.display().to_string());
                }
            }
            Action::Markup(id, markup) => {
                if let Some(editor) = self.editor(id) {
                    editor.markup(ctx, markup);
                }
            }
        }
    }

    fn move_to(&mut self, id: u64, pane: usize, mut index: usize) {
        let Some(from) = self.pane_of(id) else {
            return;
        };
        if from == pane && self.panes[pane].index(id).is_some_and(|i| i < index) {
            index -= 1;
        }
        let was_active = self.panes[from].active == Some(id);
        let Some(editor) = self.take(from, id) else {
            return;
        };
        let target = &mut self.panes[pane];
        target
            .editors
            .insert(index.min(target.editors.len()), editor);
        if from != pane {
            self.activate(id);
        } else if was_active {
            target.active = Some(id);
        }
    }

    /// Save by the user. Asks for a name if the text has none.
    fn save(&mut self, ctx: &egui::Context, id: u64, close: bool) {
        let Some(editor) = self.editor(id) else {
            return;
        };
        if editor.doc.path.is_none() {
            self.pick_target(ctx, id, close);
            return;
        }
        if close {
            // Asked right before, with the reason
            editor.doc.write();
        } else {
            editor.doc.save();
        }
        if close && editor.doc.error.is_none() {
            self.remove(ctx, id);
        }
    }

    /// Runs a file dialog in the background; one at a time.
    fn dialog(
        &mut self,
        ctx: &egui::Context,
        show: impl FnOnce(rfd::FileDialog) -> Option<Picked> + Send + 'static,
    ) {
        if self.dialog.is_some() {
            return;
        }
        let mut dialog = rfd::FileDialog::new();
        let folder = self.panes[self.focused]
            .active()
            .and_then(|e| e.doc.path.as_ref()?.parent().map(Path::to_owned));
        if let Some(folder) = folder {
            dialog = dialog.set_directory(folder);
        }
        let (tx, rx) = channel();
        let ctx = ctx.clone();
        std::thread::spawn(move || {
            let _ = tx.send(show(dialog));
            ctx.request_repaint();
        });
        self.dialog = Some(rx);
    }

    fn pick_files(&mut self, ctx: &egui::Context, pane: usize) {
        self.dialog(ctx, move |dialog| {
            let files = dialog.set_title("Open files").pick_files()?;
            Some(Picked::Open(pane, files))
        });
    }

    fn pick_target(&mut self, ctx: &egui::Context, id: u64, close: bool) {
        let Some(doc) = self.editor(id).map(|e| &e.doc) else {
            return;
        };
        let mut name = doc.title();
        if doc.path.is_none() {
            name = name.replace(|c: char| c.is_control() || r#"/\:*?"<>|"#.contains(c), "");
            name = format!("{}.md", name.trim().trim_end_matches('.'));
        }
        self.dialog(ctx, move |dialog| {
            let path = dialog
                .set_title("Save as")
                .set_file_name(name)
                .save_file()?;
            Some(Picked::Save { id, path, close })
        });
    }

    fn poll_dialog(&mut self, ctx: &egui::Context) {
        let Some(result) = self.dialog.as_ref().map(Receiver::try_recv) else {
            return;
        };
        let picked = match result {
            Ok(picked) => picked,
            Err(std::sync::mpsc::TryRecvError::Empty) => return,
            Err(_) => None,
        };
        self.dialog = None;
        match picked {
            Some(Picked::Open(pane, files)) => {
                for file in files {
                    self.open_file(ctx, pane, file);
                }
            }
            Some(Picked::Save { id, path, close }) => {
                if let Some(editor) = self.editor(id) {
                    editor.doc.save_as(path);
                    editor.renamed();
                    if close && editor.doc.error.is_none() {
                        self.remove(ctx, id);
                    }
                }
            }
            None => {}
        }
    }

    fn autosave_all(&mut self) {
        for pane in &mut self.panes {
            for editor in &mut pane.editors {
                editor.doc.autosave();
            }
        }
    }

    /// Saves files when their text or the window loses the focus.
    fn autosave(&mut self, ctx: &egui::Context) {
        let focused = ctx.input(|i| i.focused);
        let editing = ctx.memory(|m| m.focused()).filter(|_| focused);
        let editing = self
            .panes
            .iter()
            .flat_map(|p| &p.editors)
            .find(|e| Some(e.id()) == editing)
            .map(|e| e.doc.id);
        if self.editing != editing
            && let Some(id) = std::mem::replace(&mut self.editing, editing)
            && let Some(editor) = self.editor(id)
        {
            editor.doc.autosave();
        }
        if focused != self.window_focused {
            self.window_focused = focused;
            if focused {
                for editor in self.panes.iter_mut().flat_map(|p| &mut p.editors) {
                    editor.doc.check_disk();
                }
            } else {
                self.autosave_all();
            }
        }
        // Follow changes by other programs in what is on screen.
        if self.disk_checked.elapsed() >= DISK_INTERVAL {
            self.disk_checked = Instant::now();
            for pane in &mut self.panes {
                if let Some(editor) = pane.active() {
                    editor.doc.check_disk();
                }
            }
        }
        if self.panes.iter().any(|p| p.active.is_some()) {
            ctx.request_repaint_after(DISK_INTERVAL);
        }
    }

    fn keep_session(&mut self, ctx: &egui::Context) {
        if self.fingerprint() == self.session_saved {
            self.session_due = None;
            return;
        }
        let due = *self
            .session_due
            .get_or_insert_with(|| Instant::now() + SESSION_DELAY);
        let left = due.saturating_duration_since(Instant::now());
        if left.is_zero() {
            if let Err(e) = self.save_session() {
                eprintln!("supremetext: {e}");
                self.session_due = Some(Instant::now() + 10 * SESSION_DELAY);
            }
        } else {
            ctx.request_repaint_after(left);
        }
    }

    /// Closing keeps everything: files are saved, other texts go into the
    /// session. If that fails the window stays open.
    fn close_window(&mut self, ctx: &egui::Context) {
        if !ctx.input(|i| i.viewport().close_requested()) || self.instance.is_none() {
            return;
        }
        self.autosave_all();
        let unsaved = self
            .panes
            .iter()
            .flat_map(|p| &p.editors)
            .any(|e| e.doc.has_unsaved_text());
        if let Err(e) = self.save_session() {
            eprintln!("supremetext: {e}");
            if unsaved {
                ctx.send_viewport_cmd(egui::ViewportCommand::CancelClose);
                self.errors.push(format!(
                    "There are unsaved texts, and they can't be kept: {e}"
                ));
            }
        }
    }

    fn shortcuts(&mut self, ctx: &egui::Context) {
        const CTRL: Keys = Keys::CTRL;
        const CTRL_SHIFT: Keys = Keys::CTRL_SHIFT;
        let pane = self.focused;
        let active = self.panes[pane].active;
        if pressed(ctx, CTRL, Key::N) {
            self.actions.push(Action::New(pane));
        }
        if pressed(ctx, CTRL, Key::O) {
            self.actions.push(Action::Open(pane));
        }
        for (i, key) in [Key::Num1, Key::Num2].into_iter().enumerate() {
            if pressed(ctx, CTRL, key) {
                self.focus_pane(i);
            }
        }
        if let Some(id) = active {
            if pressed(ctx, CTRL, Key::S) {
                self.actions.push(Action::Save(id));
            }
            if pressed(ctx, CTRL_SHIFT, Key::S) {
                self.actions.push(Action::SaveAs(id));
            }
            if pressed(ctx, CTRL, Key::W) {
                self.actions.push(Action::Close(id));
            }
            if pressed(ctx, CTRL_SHIFT, Key::M) {
                self.toggle_preview(id);
            }
            if pressed(ctx, CTRL, Key::G) {
                self.goto = Some(String::new());
            }
            let search = pressed(ctx, CTRL, Key::F);
            let replace = pressed(ctx, CTRL, Key::H);
            if search || replace {
                self.open_find(ctx, replace);
            }
            for (keys, key, step) in [
                (CTRL, Key::Tab, 1),
                (CTRL, Key::PageDown, 1),
                (CTRL_SHIFT, Key::Tab, -1),
                (CTRL, Key::PageUp, -1),
            ] {
                let editors = &self.panes[pane].editors;
                if pressed(ctx, keys, key)
                    && let Some(i) = self.panes[pane].index(id)
                {
                    let next = (i as isize + step).rem_euclid(editors.len() as isize);
                    self.activate(editors[next as usize].doc.id);
                }
            }
        }
        if self.find.open {
            if pressed(ctx, Keys::NONE, Key::Escape) {
                self.find.open = false;
                self.focus_editor = true;
            }
            for (keys, back) in [(Keys::NONE, false), (Keys::SHIFT, true)] {
                if pressed(ctx, keys, Key::F3) {
                    self.find_next(ctx, back);
                }
            }
        }
    }

    fn toggle_preview(&mut self, id: u64) {
        if let Some(editor) = self.editor(id)
            && editor.doc.is_markdown()
        {
            editor.doc.preview = !editor.doc.preview;
            self.focus_editor = true;
        }
    }

    /// Opens the search with the selected text, if it is within a line.
    fn open_find(&mut self, ctx: &egui::Context, replace: bool) {
        let Some(editor) = self.panes[self.focused].active() else {
            return;
        };
        editor.doc.preview = false;
        let sel = editor.selection(ctx);
        let selected = &editor.doc.text[sel];
        if !selected.is_empty() && !selected.contains('\n') {
            self.find.query = selected.into();
        }
        self.find.open = true;
        self.find.replace = replace;
        self.find.focus = true;
    }

    fn find_next(&mut self, ctx: &egui::Context, back: bool) {
        let Some(editor) = self.panes[self.focused].active() else {
            return;
        };
        let sel = editor.selection(ctx);
        self.find
            .update(editor.doc.id, editor.doc.revision, &editor.doc.text);
        if let Some(found) = self.find.next(&sel, back) {
            editor.select(ctx, found);
        }
    }

    // ---- Install and update, as in iksplorer ----

    /// Installs, then continues in the installed copy.
    fn install(&mut self, ctx: &egui::Context) {
        if let Err(e) = install::install().and_then(|target| self.continue_in(ctx, &target)) {
            self.errors.push(format!("Install failed: {e}"));
        }
    }

    /// Gives the session to the copy at `target` and closes this window.
    fn continue_in(&mut self, ctx: &egui::Context, target: &Path) -> Result<(), String> {
        self.autosave_all();
        self.save_session()?;
        self.instance = None;
        if let Err(e) = install::launch(target) {
            self.instance = Instance::acquire(&self.dir)?;
            if let Some(instance) = &mut self.instance {
                self.opened = instance.listen(ctx);
            }
            return Err(e);
        }
        ctx.send_viewport_cmd(egui::ViewportCommand::Close);
        Ok(())
    }

    /// Handles the result of an update check or installation.
    fn poll_update(&mut self, ctx: &egui::Context) {
        use update::Msg;
        let Some(msg) = self.update_rx.as_ref().and_then(|rx| rx.try_recv().ok()) else {
            return;
        };
        self.update_rx = None;
        let result = match msg {
            Msg::Checked(latest) => {
                self.update.last_check = update::now();
                self.update.latest = latest;
                self.update.save();
                Ok(())
            }
            Msg::Installed => {
                install::installed_exe().and_then(|target| self.continue_in(ctx, &target))
            }
            Msg::Failed(e) => Err(e),
        };
        if let Err(e) = result {
            self.updating = false;
            self.errors.push(format!("Update failed: {e}"));
        }
    }

    /// Settings for the editor and installation.
    fn settings_menu(&mut self, ui: &mut Ui) {
        ui.weak("Text size");
        ui.horizontal(|ui| {
            ui.spacing_mut().slider_width = 150.;
            ui.add(egui::Slider::new(&mut self.view.text_size, 75..=200).suffix("%"));
            if ui.button("Reset").clicked() {
                self.view.text_size = 100;
            }
        });
        ui.separator();
        ui.weak("Updates");
        if self.update_eligible {
            self.update_settings(ui);
        } else {
            ui.label("Only the installed copy checks for updates.");
        }
        ui.separator();
        ui.weak("Desktop integration");
        if self.offer_install {
            let (label, tooltip) = if install::has_installed_copy() {
                (
                    "Update installation",
                    "Replace the installed copy with this version",
                )
            } else {
                (
                    "Install for this user",
                    "Install in your user folder and application menu, \
                     so you can delete this download",
                )
            };
            let button = style::icon_and_text(ui, style::INSTALL, label);
            if ui.add(button).on_hover_text(tooltip).clicked() {
                self.install(ui.ctx());
                ui.close();
            }
        } else if let Ok(path) = install::installed_exe() {
            ui.label(format!("Installed in {}", path.display()));
        }
        ui.separator();
        ui.weak(format!("supremeText {}", env!("CARGO_PKG_VERSION")));
    }

    /// "Check for updates" switch and its status (installed copy only).
    fn update_settings(&mut self, ui: &mut Ui) {
        let changed = ui
            .checkbox(&mut self.update.check, "Check for updates once a day")
            .on_hover_text(
                "Looks for a new version on GitHub when supremeText starts. \
                 Nothing is installed without your click.",
            )
            .changed();
        if changed {
            self.update.save();
            // Turning it on checks right away; off cancels a running check.
            self.update_rx = (self.update.check && !self.updating).then(|| update::check(ui.ctx()));
        }
        if !self.update.check || self.updating {
            return;
        }
        if self.update_rx.is_some() {
            ui.horizontal(|ui| {
                ui.spinner();
                ui.weak("Checking…");
            });
        } else if let Some(version) = self.update.offered() {
            ui.label(format!("Version {version} is available."));
        } else if self.update.last_check > 0 {
            ui.weak("supremeText is up to date.");
        }
    }

    // ---- Drawing ----

    fn toolbar(&mut self, ui: &mut Ui) {
        let in_row = ui.horizontal(|ui| {
            ui.add(egui::Image::new(style::LOGO).fit_to_exact_size(vec2(26., 26.)));
            let pane = self.focused;
            let name = NAMES[pane];
            let tip = |text: &str, keys: &str| format!("{text} in {name} ({keys})");
            if style::icon_button(ui, style::NEW, true, &tip("New text", "Ctrl+N")).clicked() {
                self.actions.push(Action::New(pane));
            }
            if style::icon_button(ui, style::OPEN, true, &tip("Open files", "Ctrl+O")).clicked() {
                self.actions.push(Action::Open(pane));
            }
            let active = self.panes[pane].active;
            if style::icon_button(ui, style::SAVE, active.is_some(), "Save (Ctrl+S)").clicked()
                && let Some(id) = active
            {
                self.actions.push(Action::Save(id));
            }
            ui.separator();
            if style::toggle_button(
                ui,
                style::SEARCH,
                self.find.open,
                "Search (Ctrl+F), replace (Ctrl+H)",
            )
            .clicked()
            {
                if self.find.open {
                    self.find.open = false;
                } else {
                    self.open_find(ui.ctx(), false);
                }
            }
            for (icon, enabled, key, tip) in [
                (
                    style::WRAP,
                    &mut self.view.wrap,
                    "word-wrap",
                    "Wrap long lines",
                ),
                (
                    style::MINIMAP,
                    &mut self.view.minimap,
                    "minimap",
                    "Show minimap",
                ),
                (
                    style::NUMBERS,
                    &mut self.view.numbers,
                    "line-numbers",
                    "Show line numbers",
                ),
            ] {
                if style::toggle_button(ui, icon, *enabled, tip).clicked() {
                    *enabled = !*enabled;
                    let line = format!("{key} = {}", if *enabled { "yes" } else { "no" });
                    if let Err(e) = config::write(&[key], vec![line]) {
                        self.errors.push(e);
                    }
                }
            }
            let left = ui.min_rect().right();
            let right = ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                let settings = style::icon_button(ui, style::SETTINGS, true, "Settings");
                egui::Popup::menu(&settings)
                    .close_behavior(egui::PopupCloseBehavior::CloseOnClickOutside)
                    .show(|ui| self.settings_menu(ui));
                if self.updating {
                    ui.weak("Updating…");
                    ui.spinner();
                } else if let Some(version) = self.update.offered().cloned() {
                    let label = format!("Update to {version}");
                    let button = style::icon_and_text(ui, style::UPDATE, &label);
                    if ui
                        .add(button.fill(style::active(ui).fill))
                        .on_hover_text("Download it from GitHub, install it and restart")
                        .clicked()
                    {
                        self.updating = true;
                        self.update_rx = Some(update::install(ui.ctx(), version));
                    }
                }
                ui.separator();
                style::theme_buttons(ui);
                ui.min_rect().left()
            });
            // Skip both toolbar layouts when the focused document is in Reading mode.
            if self.panes[pane]
                .active()
                .is_some_and(|e| e.doc.in_reading_mode())
            {
                return true;
            }
            // In the middle of the window, or as close to it as there is room
            let row = ui.max_rect();
            let gap = ui.spacing().item_spacing.x;
            let (min, max) = (left + gap, right.inner - gap - MARKUP_WIDTH);
            if min > max {
                return false;
            }
            let x = (row.center().x - MARKUP_WIDTH / 2.).clamp(min, max);
            let rect = Rect::from_min_size(pos2(x, row.top()), vec2(MARKUP_WIDTH, row.height()));
            let layout = Layout::left_to_right(Align::Center);
            self.markup_buttons(&mut ui.new_child(UiBuilder::new().max_rect(rect).layout(layout)));
            true
        });
        // A narrow window with an update offered: a row of their own
        if !in_row.inner {
            ui.horizontal(|ui| {
                ui.add_space((ui.available_width() - MARKUP_WIDTH) / 2.);
                self.markup_buttons(ui);
            });
        }
    }

    /// Formatting controls for the focused pane, disabled for non-Markdown files.
    fn markup_buttons(&mut self, ui: &mut Ui) {
        let id = self.panes[self.focused]
            .active()
            .filter(|e| e.doc.is_markdown())
            .map(|e| e.doc.id);
        if id.is_none() {
            ui.disable();
        }
        ui.spacing_mut().item_spacing.x = MARKUP_GAP;
        for (icon, markup, tip) in MARKUP {
            if style::flat_icon_button(ui, icon, tip).clicked()
                && let Some(id) = id
            {
                self.actions.push(Action::Markup(id, markup));
            }
        }
    }

    fn status_bar(&mut self, ui: &mut Ui) {
        let pane = self.focused;
        ui.horizontal(|ui| {
            ui.spacing_mut().item_spacing.x = 16.;
            let small = |text: String| RichText::new(text).small();
            ui.label(small(NAMES[pane].into()).color(style::accent(ui)));
            let Some(editor) = self.panes[pane].active() else {
                return;
            };
            let (line, column, selected) = editor.position;
            if !editor.doc.in_reading_mode() {
                let mut text = format!("Line {line}, column {column}");
                if selected > 0 {
                    text += &format!(" ({selected} selected)");
                }
                ui.label(small(text));
            }
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                ui.label(small(editor.syntax.name.clone()));
                ui.label(small(editor.doc.format.encoding.name().into()));
                let ending = if editor.doc.format.crlf { "CRLF" } else { "LF" };
                ui.label(small(ending.into()))
                    .on_hover_text("Line endings in the file");
            });
        });
    }

    /// The list of a pane's open files. Files can be dragged within it and
    /// to the other list.
    fn file_list(&mut self, ui: &mut Ui, pane: usize) {
        let area = ui.max_rect();
        let hidden = self.single_pane && pane != self.focused;
        let accent = style::accent(ui);
        ui.spacing_mut().item_spacing = vec2(0., 1.);
        ui.horizontal(|ui| {
            ui.set_height(HEADER - 4.);
            ui.add_space(10.);
            let title = RichText::new(NAMES[pane]).font(FontId::new(12., style::bold()));
            let color = if self.focused == pane {
                accent
            } else {
                ui.visuals().weak_text_color()
            };
            ui.label(title.color(color));
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                ui.add_space(4.);
                if !hidden {
                    let tip = format!("New text in {}", NAMES[pane]);
                    if style::icon_button(ui, style::NEW, true, &tip).clicked() {
                        self.actions.push(Action::New(pane));
                    }
                    ui.add_space(4.);
                }
                let label = if hidden { "Show" } else { "Hide" };
                ui.spacing_mut().button_padding.x = 5.;
                if ui
                    .add_enabled(!self.single_pane || hidden, egui::Button::new(label))
                    .on_hover_text(format!("{label} {} pane and file list", NAMES[pane]))
                    .on_disabled_hover_text("One pane must stay visible")
                    .clicked()
                {
                    self.actions.push(Action::TogglePane(pane));
                }
            });
        });
        if hidden {
            return;
        }

        let dragged = egui::DragAndDrop::payload::<Dragged>(ui.ctx());
        let pointer = ui.input(|i| i.pointer.interact_pos());
        let mut rows = Vec::new();
        egui::ScrollArea::vertical()
            .id_salt(("files", pane))
            .auto_shrink(false)
            .show(ui, |ui| {
                for i in 0..self.panes[pane].editors.len() {
                    rows.push(self.file_row(ui, pane, i, dragged.as_deref()));
                }
                if rows.is_empty() {
                    ui.horizontal(|ui| {
                        ui.add_space(12.);
                        ui.weak("No open files");
                    });
                }
            });

        // Where a dragged file would go
        let (Some(dragged), Some(pointer)) = (dragged, pointer) else {
            return;
        };
        if !area.contains(pointer) {
            return;
        }
        let index = rows
            .iter()
            .position(|r| pointer.y < r.center().y)
            .unwrap_or(rows.len());
        let y = rows
            .get(index)
            .map(|r| r.top())
            .or(rows.last().map(|r| r.bottom()))
            .unwrap_or(area.top() + HEADER);
        let line = area.x_range().shrink(6.);
        ui.painter().hline(line, y, Stroke::new(2., accent));
        if ui.input(|i| i.pointer.any_released()) {
            egui::DragAndDrop::clear_payload(ui.ctx());
            self.actions.push(Action::Move {
                id: dragged.0,
                pane,
                index,
            });
        }
    }

    fn file_row(&mut self, ui: &mut Ui, pane: usize, i: usize, dragged: Option<&Dragged>) -> Rect {
        let editors = &self.panes[pane].editors;
        let doc = &editors[i].doc;
        let id = doc.id;
        let title = doc.title();
        // Files with the same name are told apart by their folder.
        let twin = |e: &&Editor| e.doc.id != id && e.doc.path.is_some() && e.doc.title() == title;
        let folder = self
            .panes
            .iter()
            .flat_map(|p| &p.editors)
            .find(twin)
            .and(doc.path.as_ref())
            .and_then(|p| Some(p.parent()?.file_name()?.to_string_lossy().into_owned()));
        let is_active = self.panes[pane].active == Some(id);
        let untitled = doc.path.is_none();

        let size = vec2(ui.available_width(), ROW);
        let (rect, _) = ui.allocate_exact_size(size, Sense::hover());
        let row = ui.interact(
            rect,
            egui::Id::unique(("file", id)),
            Sense::click_and_drag(),
        );
        let close_rect =
            Rect::from_center_size(pos2(rect.right() - 16., rect.center().y), vec2(20., 20.));
        let close = ui
            .interact(close_rect, egui::Id::unique(("close", id)), Sense::click())
            .on_hover_text("Close (Ctrl+W)");
        let hovered = row.hovered() || close.hovered();
        let visuals = ui.visuals();
        let accent = style::accent(ui);
        let active = style::active(ui);

        let fill = if is_active {
            active.fill
        } else if hovered && dragged.is_none() {
            visuals.widgets.hovered.bg_fill
        } else {
            Color32::TRANSPARENT
        };
        let painter = ui.painter();
        painter.rect_filled(rect.shrink2(vec2(6., 0.)), CornerRadius::same(5), fill);
        let mut color = if is_active {
            active.text
        } else {
            visuals.text_color()
        };
        if dragged.is_some_and(|d| d.0 == id) {
            color = color.gamma_multiply(0.4);
        }
        let mut job = egui::text::LayoutJob::default();
        let format = |size, color, italics| egui::TextFormat {
            italics,
            ..egui::TextFormat::simple(FontId::proportional(size), color)
        };
        job.append(&title, 0., format(14., color, untitled));
        if let Some(folder) = folder {
            let weak = visuals.weak_text_color();
            job.append(&folder, 8., format(12., weak, false));
        }
        job.wrap = egui::text::TextWrapping::truncate_at_width(rect.width() - 44.);
        let galley = ui.fonts_mut(|f| f.layout_job(job));
        let at = pos2(rect.left() + 16., rect.center().y - galley.size().y / 2.);
        painter.galley(at, galley.clone(), color);

        let center = close_rect.center();
        if hovered && dragged.is_none() {
            if close.hovered() {
                painter.rect_filled(close_rect, 4., visuals.widgets.active.bg_fill);
            }
            let stroke = Stroke::new(1.5, visuals.text_color());
            for x in [-4., 4.] {
                painter.line_segment([center + vec2(-x, -4.), center + vec2(x, 4.)], stroke);
            }
        } else if doc.conflict.is_some() || doc.error.is_some() {
            painter.circle_filled(center, 4., visuals.error_fg_color);
        } else if doc.dirty {
            painter.circle_filled(center, 4., accent);
        }

        if row.drag_started() {
            row.dnd_set_drag_payload(Dragged(id));
        }
        if dragged.is_some_and(|d| d.0 == id)
            && let Some(pointer) = ui.input(|i| i.pointer.interact_pos())
        {
            // The name follows the pointer.
            let layer = egui::LayerId::new(egui::Order::Tooltip, egui::Id::unique("dragged-file"));
            let painter = ui.ctx().layer_painter(layer);
            let at = pointer + vec2(12., 4.);
            let back = Rect::from_min_size(at, galley.size()).expand2(vec2(8., 4.));
            painter.rect(
                back,
                5.,
                visuals.window_fill,
                Stroke::new(1., accent),
                egui::StrokeKind::Outside,
            );
            painter.galley_with_override_text_color(at, galley, visuals.text_color());
            ui.ctx().set_cursor_icon(egui::CursorIcon::Grabbing);
        }
        if close.clicked() || row.middle_clicked() {
            self.actions.push(Action::Close(id));
        } else if row.clicked() {
            self.actions.push(Action::Activate(id));
        }
        let path = doc.path.as_ref().map(|p| p.display().to_string());
        let other = 1 - pane;
        row.context_menu(|ui| {
            let mut entry = |ui: &mut Ui, label: &str, action: Action| {
                if ui.button(label).clicked() {
                    self.actions.push(action);
                    ui.close();
                }
            };
            entry(ui, "Save", Action::Save(id));
            entry(ui, "Save as…", Action::SaveAs(id));
            let label = format!("Move to {}", NAMES[other]);
            let index = usize::MAX;
            let to_other = Action::Move {
                id,
                pane: other,
                index,
            };
            entry(ui, &label, to_other);
            if path.is_some() {
                entry(ui, "Copy path", Action::CopyPath(id));
            }
            ui.separator();
            entry(ui, "Close", Action::Close(id));
        });
        if dragged.is_none() {
            row.on_hover_text(path.unwrap_or_else(|| "Not saved in a file yet".into()));
        }
        rect
    }

    fn pane(&mut self, ui: &mut Ui, pane: usize) {
        let rect = ui.max_rect();
        ui.painter()
            .rect_filled(rect, 0., ui.visuals().extreme_bg_color);
        // A press anywhere in the pane makes it the one in use.
        if ui.input(|i| i.pointer.any_pressed())
            && ui.rect_contains_pointer(rect)
            && self.focused != pane
        {
            self.focused = pane;
        }
        ui.spacing_mut().item_spacing = vec2(6., 0.);
        self.pane_header(ui, pane);
        let is_focused = self.focused == pane;
        let show_find = is_focused && self.find.open;
        let Some(editor) = self.panes[pane].active() else {
            self.empty_pane(ui, pane);
            return;
        };
        let id = editor.doc.id;
        Self::notice(ui, &editor.doc, &mut self.actions);
        let searching = show_find && !editor.doc.in_reading_mode();
        if searching {
            Self::find_bar(ui, &mut self.find, editor);
        }
        let matches = searching.then_some(Matches {
            ranges: &self.find.chars,
        });
        editor.show(ui, self.view, self.default_raw, matches);
        // The Tab key and commands of the search must not change the text.
        if is_focused && self.focus_editor && !self.find.focus {
            self.focus_editor = false;
            if !editor.doc.in_reading_mode() {
                ui.memory_mut(|m| m.request_focus(Editor::field_id(id)));
            }
        }
    }

    fn pane_header(&mut self, ui: &mut Ui, pane: usize) {
        let frame = egui::Frame::new()
            .fill(ui.visuals().panel_fill)
            .inner_margin(Margin::symmetric(10, 3));
        let is_focused = self.focused == pane;
        let shown = frame.show(ui, |ui| {
            ui.set_width(ui.available_width());
            ui.spacing_mut().interact_size.y = HEADER - 6.;
            ui.horizontal(|ui| {
                ui.set_height(HEADER - 6.);
                let accent = style::accent(ui);
                let weak = ui.visuals().weak_text_color();
                let title = RichText::new(NAMES[pane]).font(FontId::new(14., style::bold()));
                ui.label(title.color(if is_focused { accent } else { weak }));
                let Some(editor) = self.panes[pane].active() else {
                    return;
                };
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    if editor.doc.is_markdown() {
                        ui.spacing_mut().interact_size.y = 22.;
                        ui.spacing_mut().button_padding.y = 1.;
                        let current = editor.mode(self.default_raw);
                        let compact = ui.available_width() < 260.;
                        let active = style::active(ui);
                        ui.visuals_mut().selection.bg_fill = active.fill;
                        // Right-to-left layout puts Read at the outer edge.
                        for (mode, label, icon, tip) in [
                            (Mode::Read, "Read", style::PREVIEW, "Reading mode (Ctrl+Shift+M)"),
                            (Mode::Edit, "Edit", style::EDIT, "Edit formatted Markdown"),
                            (Mode::Raw, "Raw", style::MARKS, "Edit raw Markdown"),
                        ] {
                            let selected = mode == current;
                            let enabled = mode != Mode::Edit || editor.can_format();
                            let button = if compact {
                                egui::Button::image(egui::Image::new(icon)
                                    .fit_to_exact_size(vec2(16., 16.))
                                    .tint(if selected { active.icon } else { weak }))
                                    .min_size(vec2(24., 22.))
                            } else {
                                egui::Button::new(label).min_size(vec2(46., 22.))
                            };
                            let response = ui.add_enabled(enabled, button.selected(selected))
                                .on_hover_text(tip)
                                .on_disabled_hover_text("Formatted editing is available for .md files and new texts up to 300 KB");
                            if response.clicked() {
                                editor.set_mode(mode);
                                self.focus_editor = true;
                            }
                        }
                    }
                    ui.with_layout(Layout::left_to_right(Align::Center), |ui| {
                        let name = match &editor.doc.path {
                            Some(path) => path.display().to_string(),
                            None => editor.doc.title(),
                        };
                        ui.add(egui::Label::new(RichText::new(name).color(weak)).truncate());
                    });
                });
            });
        });
        let line = shown.response.rect;
        let border = ui.visuals().widgets.noninteractive.bg_stroke;
        ui.painter().hline(line.x_range(), line.bottom(), border);
    }

    fn empty_pane(&mut self, ui: &mut Ui, pane: usize) {
        ui.vertical_centered(|ui| {
            ui.add_space(ui.available_height() * 0.35);
            ui.spacing_mut().item_spacing.y = 8.;
            ui.weak("No file open");
            let new = style::icon_and_text(ui, style::NEW, "New");
            if ui.add(new).clicked() {
                self.actions.push(Action::New(pane));
            }
            let open = style::icon_and_text(ui, style::OPEN, "Open…");
            if ui.add(open).clicked() {
                self.actions.push(Action::Open(pane));
            }
        });
    }

    /// Why a file is not saved, and what can be done about it.
    fn notice(ui: &mut Ui, doc: &Document, actions: &mut Vec<Action>) {
        let text = match (&doc.error, doc.conflict) {
            (Some(error), _) => error.as_str(),
            (_, Some(Conflict::Changed)) => {
                "Another program changed this file, and you have unsaved changes."
            }
            (_, Some(Conflict::Missing)) => "This file no longer exists.",
            _ => return,
        };
        egui::Frame::new()
            .fill(ui.visuals().faint_bg_color)
            .inner_margin(Margin::symmetric(12, 6))
            .show(ui, |ui| {
                ui.set_width(ui.available_width());
                ui.horizontal_wrapped(|ui| {
                    ui.colored_label(ui.visuals().warn_fg_color, text);
                    let mut button = |ui: &mut Ui, label: &str, tip: &str, action: Action| {
                        if ui.button(label).on_hover_text(tip).clicked() {
                            actions.push(action);
                        }
                    };
                    let id = doc.id;
                    if doc.conflict == Some(Conflict::Changed) {
                        let tip = "Drop your changes and show the file as it is now";
                        button(ui, "Reload file", tip, Action::Reload(id));
                        let tip = "Replace the file with your text";
                        button(ui, "Keep mine", tip, Action::Overwrite(id));
                    } else {
                        let tip = "Try to write the file again";
                        button(ui, "Save", tip, Action::Save(id));
                    }
                    button(
                        ui,
                        "Save as…",
                        "Save under another name",
                        Action::SaveAs(id),
                    );
                });
            });
    }

    fn find_bar(ui: &mut Ui, find: &mut Find, editor: &mut Editor) {
        let ctx = ui.ctx().clone();
        let sel = editor.selection(&ctx);
        egui::Frame::new()
            .fill(ui.visuals().panel_fill)
            .inner_margin(Margin::symmetric(10, 5))
            .show(ui, |ui| {
                ui.set_width(ui.available_width());
                ui.spacing_mut().item_spacing = vec2(4., 5.);
                let field = (ui.available_width() - 280.).clamp(90., 340.);
                let (mut next, mut back) = (false, false);
                ui.horizontal(|ui| {
                    let query = ui.add(
                        egui::TextEdit::singleline(&mut find.query)
                            .id(egui::Id::unique("find"))
                            .hint_text("Search")
                            .desired_width(field),
                    );
                    if std::mem::take(&mut find.focus) {
                        query.request_focus();
                        let mut state =
                            egui::TextEdit::load_state(&ctx, query.id).unwrap_or_default();
                        let all = egui::text::CCursorRange::select_all_str(&find.query);
                        state.cursor.set_char_range(Some(all));
                        state.store(&ctx, query.id);
                    }
                    if query.lost_focus() && ui.input(|i| i.key_pressed(Key::Enter)) {
                        back = ui.input(|i| i.modifiers.shift);
                        next = !back;
                        query.request_focus();
                    }
                    let option = |ui: &mut Ui, on: &mut bool, label: &str, tip: &str| {
                        if ui.selectable_label(*on, label).on_hover_text(tip).clicked() {
                            *on = !*on;
                            true
                        } else {
                            false
                        }
                    };
                    let mut changed = query.changed();
                    changed |= option(ui, &mut find.match_case, "Aa", "Match case");
                    changed |= option(ui, &mut find.regex, ".*", "Regular expression");
                    find.update(editor.doc.id, editor.doc.revision, &editor.doc.text);
                    if changed && let Some(found) = find.nearest(&sel) {
                        editor.select(&ctx, found);
                    }
                    let found = !find.bytes.is_empty();
                    ui.add_enabled_ui(found, |ui| {
                        back |= ui
                            .button("‹")
                            .on_hover_text("Previous (Shift+F3)")
                            .clicked();
                        next |= ui.button("›").on_hover_text("Next (F3)").clicked();
                    });
                    let count = match (&find.error, find.current(&editor.selection(&ctx))) {
                        (Some(error), _) => error.clone(),
                        _ if find.query.is_empty() => String::new(),
                        (_, Some(i)) => format!("{i} of {}", find.bytes.len()),
                        _ if !found => "Not found".into(),
                        _ => format!("{} found", find.bytes.len()),
                    };
                    ui.add(egui::Label::new(RichText::new(count).weak()).truncate());
                });
                if (next || back)
                    && let Some(found) = find.next(&sel, back)
                {
                    editor.select(&ctx, found);
                }
                if !find.replace {
                    return;
                }
                ui.horizontal(|ui| {
                    ui.add(
                        egui::TextEdit::singleline(&mut find.replacement)
                            .id(egui::Id::unique("replace"))
                            .hint_text("Replace with")
                            .desired_width(field),
                    );
                    if ui.button("Replace").clicked() {
                        if find.current(&sel).is_some() {
                            editor.change(&ctx, |text, sel| {
                                let new = find.replace_one(text, sel);
                                new.end..new.end
                            });
                            find.update(editor.doc.id, editor.doc.revision, &editor.doc.text);
                        }
                        let sel = editor.selection(&ctx);
                        if let Some(found) = find.nearest(&sel) {
                            editor.select(&ctx, found);
                        }
                    }
                    if ui.button("Replace all").clicked() && !find.bytes.is_empty() {
                        editor.change(&ctx, |text, sel| {
                            *text = find.replace_all(text);
                            let mut at = sel.start.min(text.len());
                            while !text.is_char_boundary(at) {
                                at -= 1;
                            }
                            at..at
                        });
                    }
                });
            });
    }

    fn show_panes(&mut self, ui: &mut Ui) {
        let area = ui.max_rect();
        let middle = (area.left() + area.width() * self.split).round();
        self.dropped_files(ui.ctx(), middle);
        let only = self.single_pane.then_some(self.focused);
        let mut show = |i, x| {
            let rect = Rect::from_x_y_ranges(x, area.y_range());
            ui.scope_builder(UiBuilder::new().id_salt(("pane", i)).max_rect(rect), |ui| {
                ui.set_clip_rect(rect.intersect(ui.clip_rect()));
                self.pane(ui, i);
            });
        };
        if let Some(i) = only {
            show(i, area.left()..=area.right());
            return;
        }
        show(0, area.left()..=middle - 1.);
        show(1, middle + 1.0..=area.right());
        let handle = Rect::from_x_y_ranges(middle - 4.0..=middle + 4.0, area.y_range());
        let response = ui
            .interact(handle, egui::Id::unique("split"), Sense::click_and_drag())
            .on_hover_cursor(egui::CursorIcon::ResizeHorizontal);
        let color = if response.hovered() || response.dragged() {
            style::accent(ui)
        } else {
            ui.visuals().widgets.noninteractive.bg_stroke.color
        };
        ui.painter()
            .vline(middle, area.y_range(), Stroke::new(2., color));
        if response.dragged()
            && let Some(pointer) = response.interact_pointer_pos()
        {
            self.split = ((pointer.x - area.left()) / area.width()).clamp(0.15, 0.85);
        }
        if response.double_clicked() {
            self.split = 0.5;
        }
    }

    /// Files dropped from a file manager open in the pane under the pointer.
    fn dropped_files(&mut self, ctx: &egui::Context, middle: f32) {
        let files = ctx.input(|i| i.raw.dropped_files.clone());
        if files.is_empty() {
            return;
        }
        let pointer = ctx.input(|i| i.pointer.latest_pos());
        let pane = pointer
            .filter(|_| !self.single_pane)
            .map_or(self.focused, |p| (p.x > middle) as usize);
        for file in files {
            self.open_file(ctx, pane, file.path().to_owned());
        }
    }

    fn windows(&mut self, ctx: &egui::Context) {
        if let Some(id) = self.closing {
            self.closing_window(ctx, id);
        } else if self.goto.is_some() {
            self.goto_window(ctx);
        } else if let Some(error) = self.errors.first() {
            let modal = egui::Modal::new(egui::Id::unique("error")).show(ctx, |ui| {
                ui.set_max_width(460.);
                ui.label(error);
                ui.add_space(6.);
                ui.button("OK").clicked()
            });
            if modal.inner || modal.should_close() {
                self.errors.remove(0);
            }
        }
    }

    fn closing_window(&mut self, ctx: &egui::Context, id: u64) {
        let Some(doc) = self.editor(id).map(|e| &e.doc) else {
            self.closing = None;
            return;
        };
        let (title, conflict) = (doc.title(), doc.conflict);
        let mut action = None;
        let modal = egui::Modal::new(egui::Id::unique("closing")).show(ctx, |ui| {
            ui.set_max_width(460.);
            ui.heading(format!("Save “{title}” before closing?"));
            ui.add_space(4.);
            ui.label(match conflict {
                Some(Conflict::Changed) => {
                    "Another program changed this file. Saving replaces those changes."
                }
                Some(Conflict::Missing) => "The file no longer exists. Saving creates it again.",
                None => "Without saving, the text is lost.",
            });
            ui.add_space(8.);
            let mut cancel = false;
            ui.horizontal(|ui| {
                if ui.button("Save").clicked() {
                    action = Some(Action::SaveAndClose(id));
                }
                if ui.button("Don't save").clicked() {
                    action = Some(Action::Discard(id));
                }
                cancel = ui.button("Cancel").clicked();
            });
            cancel
        });
        if action.is_some() || modal.inner || modal.should_close() {
            self.closing = None;
            self.focus_editor = true;
        }
        self.actions.extend(action);
    }

    fn goto_window(&mut self, ctx: &egui::Context) {
        let Some(text) = &mut self.goto else {
            return;
        };
        let modal = egui::Modal::new(egui::Id::unique("goto")).show(ctx, |ui| {
            ui.label("Go to line");
            let field = ui.add(egui::TextEdit::singleline(text).desired_width(160.));
            let enter = field.lost_focus() && ui.input(|i| i.key_pressed(Key::Enter));
            field.request_focus();
            enter
        });
        let line = text.trim().parse::<usize>().ok();
        if modal.inner
            && let Some(line) = line
            && let Some(editor) = self.panes[self.focused].active()
        {
            let text = &editor.doc.text;
            let at = match line.saturating_sub(2) {
                _ if line <= 1 => 0,
                n => text
                    .match_indices('\n')
                    .nth(n)
                    .map_or(text.len(), |(i, _)| i + 1),
            };
            editor.doc.preview = false;
            editor.select(ctx, at..at);
        }
        if modal.inner || modal.should_close() {
            self.goto = None;
            self.focus_editor = true;
        }
    }

    fn title(&mut self, ctx: &egui::Context) {
        let title = match self.panes[self.focused].active() {
            Some(editor) => format!("{} - supremeText", editor.doc.title()),
            None => "supremeText".into(),
        };
        if self.window_title != title {
            self.window_title.clone_from(&title);
            ctx.send_viewport_cmd(egui::ViewportCommand::Title(title));
        }
    }
}

/// A hidden pane keeps just its header. Otherwise reserve at least one row per list.
fn split_file_lists(ui: &mut Ui, fraction: &mut f32, hidden: Option<usize>) -> [Rect; 2] {
    let area = ui.max_rect();
    if let Some(hidden) = hidden {
        let y = if hidden == 0 {
            area.top() + HEADER
        } else {
            area.bottom() - HEADER
        };
        ui.painter().hline(
            area.x_range(),
            y,
            ui.visuals().widgets.noninteractive.bg_stroke,
        );
        return [
            Rect::from_x_y_ranges(area.x_range(), area.top()..=y),
            Rect::from_x_y_ranges(area.x_range(), y..=area.bottom()),
        ];
    }
    let height = area.height().max(1.);
    let minimum = ((HEADER + ROW + 4.) / height).clamp(0.15, 0.5);
    let center = |ratio: f32| (area.top() + height * ratio.clamp(minimum, 1. - minimum)).round();
    let y = center(*fraction);
    let handle = Rect::from_x_y_ranges(area.x_range(), y - 4.0..=y + 4.0);
    let response = ui
        .interact(
            handle,
            egui::Id::unique("list_split"),
            Sense::click_and_drag(),
        )
        .on_hover_and_drag_cursor(egui::CursorIcon::ResizeVertical);
    if response.double_clicked() {
        *fraction = 0.5;
    } else if response.dragged()
        && let Some(pointer) = response.interact_pointer_pos()
    {
        *fraction = ((pointer.y - area.top()) / height).clamp(minimum, 1. - minimum);
    }
    let y = center(*fraction);
    let stroke = if response.hovered() || response.dragged() {
        Stroke::new(2., style::accent(ui))
    } else {
        ui.visuals().widgets.noninteractive.bg_stroke
    };
    ui.painter().hline(area.x_range(), y, stroke);
    [
        Rect::from_x_y_ranges(area.x_range(), area.top()..=y - 4.),
        Rect::from_x_y_ranges(area.x_range(), y + 4.0..=area.bottom()),
    ]
}

impl eframe::App for App {
    fn ui(&mut self, ui: &mut Ui, _frame: &mut eframe::Frame) {
        let ctx = ui.ctx().clone();
        self.poll_update(&ctx);
        self.poll_dialog(&ctx);
        while let Ok(files) = self.opened.try_recv() {
            for file in files {
                self.open_file(&ctx, self.focused, file);
            }
            ctx.send_viewport_cmd(egui::ViewportCommand::Minimized(false));
            ctx.send_viewport_cmd(egui::ViewportCommand::Focus);
        }
        if self.closing.is_none() && self.goto.is_none() && self.errors.is_empty() {
            self.shortcuts(&ctx);
        }

        let fill = ui.visuals().panel_fill;
        let bar = |margin| egui::Frame::new().fill(fill).inner_margin(margin);
        egui::Panel::top("toolbar")
            .frame(bar(Margin::symmetric(8, 5)))
            .show(ui, |ui| self.toolbar(ui));
        // Apply the slider live, but write only once the drag ends.
        if self.saved_text_size != self.view.text_size && !ctx.input(|i| i.pointer.any_down()) {
            self.saved_text_size = self.view.text_size;
            let line = format!("text-size = {}", self.view.text_size);
            if let Err(e) = config::write(&["text-size"], vec![line]) {
                self.errors.push(e);
            }
        }
        egui::Panel::bottom("status")
            .frame(bar(Margin::symmetric(12, 0)))
            .show(ui, |ui| self.status_bar(ui));
        egui::Panel::left("files")
            .resizable(true)
            .default_size(220.)
            .size_range(140.0..=480.)
            .frame(bar(Margin::ZERO))
            .show(ui, |ui| {
                let area = ui.max_rect();
                let hidden = self.single_pane.then_some(1 - self.focused);
                let lists = split_file_lists(ui, &mut self.list_split, hidden);
                for (i, rect) in lists.into_iter().enumerate() {
                    ui.scope_builder(UiBuilder::new().id_salt(("list", i)).max_rect(rect), |ui| {
                        ui.set_clip_rect(rect.intersect(ui.clip_rect()));
                        self.file_list(ui, i);
                    });
                }
                ui.expand_to_include_rect(area);
            });
        egui::CentralPanel::no_frame().show(ui, |ui| self.show_panes(ui));
        self.windows(&ctx);

        // A link to a file was clicked in a preview.
        let link = ctx.data_mut(|d| d.remove_temp::<PathBuf>(markdown::open_request()));
        if let Some(file) = link {
            self.open_file(&ctx, self.focused, file);
        }
        if !self.actions.is_empty() {
            for action in std::mem::take(&mut self.actions) {
                self.act(&ctx, action);
            }
            ctx.request_repaint();
        }
        if self.instance.is_some() {
            self.autosave(&ctx);
            self.keep_session(&ctx);
            self.close_window(&ctx);
        }
        self.title(&ctx);
        // Drops outside of the lists do nothing.
        if ctx.input(|i| i.pointer.any_released()) {
            egui::DragAndDrop::clear_payload(&ctx);
        }
    }
}

#[test]
fn hidden_list_keeps_only_its_header_and_preserves_the_split() {
    let ctx = egui::Context::default();
    let mut fraction = 0.3;
    for hidden in [Some(0), Some(1), None] {
        let mut output = ctx.run_ui(Default::default(), |ui| {
            let area = ui.max_rect();
            let lists = split_file_lists(ui, &mut fraction, hidden);
            if let Some(i) = hidden {
                assert_eq!(lists[i].height(), HEADER);
                assert_eq!(lists[1 - i].height(), area.height() - HEADER);
            } else {
                assert_eq!(lists[0].height() + 4., (area.height() * 0.3).round());
            }
        });
        output.textures_delta.clear();
        assert_eq!(fraction, 0.3);
    }
}

#[test]
fn resize_and_reset_file_lists() {
    use egui::Event;
    let ctx = egui::Context::default();
    let mut fraction = 0.5;
    let mut frame = |events| {
        let input = egui::RawInput {
            screen_rect: Some(Rect::from_min_size(pos2(0., 0.), vec2(220., 600.))),
            events,
            ..Default::default()
        };
        let mut output = ctx.run_ui(input, |ui| {
            split_file_lists(ui, &mut fraction, None);
        });
        output.textures_delta.clear();
        fraction
    };
    let button = |y, pressed| Event::PointerButton {
        pos: pos2(100., y),
        button: egui::PointerButton::Primary,
        pressed,
        modifiers: egui::Modifiers::NONE,
    };
    frame(vec![]);
    frame(vec![button(300., true)]);
    frame(vec![Event::PointerMoved(pos2(100., 150.))]);
    assert_eq!(frame(vec![button(150., false)]), 0.25);
    for _ in 0..2 {
        frame(vec![button(150., true), button(150., false)]);
    }
    assert_eq!(frame(vec![]), 0.5);
}

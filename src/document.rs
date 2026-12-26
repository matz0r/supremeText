//! An open text: its file, if it has one, encoding and line endings, and
//! what changed in memory or on disk since it was read or saved.

use pulldown_cmark::{Event, Options, Parser};
use std::hash::{DefaultHasher, Hash, Hasher};
use std::io::ErrorKind;
use std::path::{Path, PathBuf};
use std::time::UNIX_EPOCH;

/// The editor lays out the whole text, so there is a limit to what is usable.
const MAX_FILE: u64 = 32 * 1024 * 1024;

#[derive(Clone, Copy, PartialEq, Debug, serde::Serialize, serde::Deserialize)]
pub enum Encoding {
    Utf8,
    Utf8Bom,
    Utf16Le,
    Utf16Be,
    /// Anything that isn't valid UTF-8. Every byte has a character, so
    /// saving gives back the same bytes.
    Windows1252,
}

impl Encoding {
    pub fn name(self) -> &'static str {
        match self {
            Self::Utf8 => "UTF-8",
            Self::Utf8Bom => "UTF-8 with BOM",
            Self::Utf16Le => "UTF-16 LE",
            Self::Utf16Be => "UTF-16 BE",
            Self::Windows1252 => "Windows 1252",
        }
    }
}

/// How a text is written to its file.
#[derive(Clone, Copy, PartialEq, Debug, serde::Serialize, serde::Deserialize)]
pub struct Format {
    pub encoding: Encoding,
    /// Lines end with CR LF; in memory it is always LF.
    pub crlf: bool,
}

impl Format {
    pub fn new() -> Self {
        Self {
            encoding: Encoding::Utf8,
            crlf: cfg!(windows),
        }
    }
}

fn decode(bytes: &[u8]) -> Result<(String, Format), String> {
    let utf16 = |bytes: &[u8], unit: fn([u8; 2]) -> u16| {
        let units = bytes.chunks(2).map(|c| match c {
            [a, b] => Ok(unit([*a, *b])),
            _ => Err("The file is cut off: it has half a UTF-16 character.".to_string()),
        });
        String::from_utf16(&units.collect::<Result<Vec<_>, _>>()?)
            .map_err(|_| "The file is not valid UTF-16 text.".to_string())
    };
    let (text, encoding) = match bytes {
        [0xEF, 0xBB, 0xBF, rest @ ..] if std::str::from_utf8(rest).is_ok() => (
            String::from_utf8_lossy(rest).into_owned(),
            Encoding::Utf8Bom,
        ),
        [0xFF, 0xFE, rest @ ..] => (utf16(rest, u16::from_le_bytes)?, Encoding::Utf16Le),
        [0xFE, 0xFF, rest @ ..] => (utf16(rest, u16::from_be_bytes)?, Encoding::Utf16Be),
        _ if bytes.contains(&0) => return Err("This is not a text file.".into()),
        _ => match std::str::from_utf8(bytes) {
            Ok(text) => (text.to_string(), Encoding::Utf8),
            Err(_) => (
                encoding_rs::WINDOWS_1252
                    .decode_without_bom_handling(bytes)
                    .0
                    .into_owned(),
                Encoding::Windows1252,
            ),
        },
    };
    // Mixed line endings: the more frequent one wins when saving.
    let crlf = text.matches("\r\n").count();
    let lf = text.matches('\n').count() - crlf;
    let format = Format {
        encoding,
        crlf: if crlf + lf == 0 {
            Format::new().crlf
        } else {
            crlf > lf
        },
    };
    let text = if crlf > 0 {
        text.replace("\r\n", "\n")
    } else {
        text
    };
    Ok((text, format))
}

/// The bytes of the file. A text with characters Windows 1252 doesn't have
/// becomes UTF-8, which `format` then says.
fn encode(text: &str, format: &mut Format) -> Vec<u8> {
    let converted;
    let text = if format.crlf {
        converted = text.replace('\n', "\r\n");
        &converted
    } else {
        text
    };
    let utf16 = |bom: [u8; 2], bytes: fn(u16) -> [u8; 2]| {
        let mut out = bom.to_vec();
        out.extend(text.encode_utf16().flat_map(bytes));
        out
    };
    match format.encoding {
        Encoding::Utf8 => text.as_bytes().to_vec(),
        Encoding::Utf8Bom => [b"\xEF\xBB\xBF", text.as_bytes()].concat(),
        Encoding::Utf16Le => utf16([0xFF, 0xFE], u16::to_le_bytes),
        Encoding::Utf16Be => utf16([0xFE, 0xFF], u16::to_be_bytes),
        Encoding::Windows1252 => {
            let (bytes, _, unmappable) = encoding_rs::WINDOWS_1252.encode(text);
            if unmappable {
                format.encoding = Encoding::Utf8;
                text.as_bytes().to_vec()
            } else {
                bytes.into_owned()
            }
        }
    }
}

/// Modification time in nanoseconds and size: a change means another program
/// wrote the file.
pub type Stamp = (u64, u64);

fn stamp(path: &Path) -> std::io::Result<Stamp> {
    let meta = std::fs::metadata(path)?;
    let time = meta
        .modified()
        .ok()
        .and_then(|t| t.duration_since(UNIX_EPOCH).ok())
        .map_or(0, |d| d.as_nanos() as u64);
    Ok((time, meta.len()))
}

pub fn hash(text: &str) -> u64 {
    let mut hasher = DefaultHasher::new();
    text.hash(&mut hasher);
    hasher.finish()
}

fn read(path: &Path) -> Result<(String, Format, Stamp), String> {
    let error = |e: std::io::Error| format!("Can't open {}: {e}", path.display());
    let meta = std::fs::metadata(path).map_err(error)?;
    if meta.is_dir() {
        return Err(format!("{} is a folder.", path.display()));
    }
    // Reading a pipe or device could block forever.
    if !meta.is_file() {
        return Err(format!("{} is not a regular file.", path.display()));
    }
    if meta.len() > MAX_FILE {
        return Err(format!("{} is larger than 32 MB.", path.display()));
    }
    // The stamp first: a write in between shows as a change later.
    let stamp = stamp(path).map_err(error)?;
    let bytes = std::fs::read(path).map_err(error)?;
    let (text, format) =
        decode(&bytes).map_err(|e| format!("Can't open {}: {e}", path.display()))?;
    Ok((text, format, stamp))
}

/// Why a file is not saved automatically.
#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Conflict {
    /// Another program changed the file, and there are changes here too
    Changed,
    /// The file was deleted or renamed
    Missing,
}

pub struct Document {
    pub id: u64,
    pub path: Option<PathBuf>,
    pub text: String,
    pub format: Format,
    /// Hash of the text in the file; of an empty text without a file
    saved: u64,
    pub stamp: Option<Stamp>,
    pub dirty: bool,
    /// Counts up with each change of the text
    pub revision: u64,
    pub conflict: Option<Conflict>,
    /// The last save failed
    pub error: Option<String>,
    /// Show the rendered Markdown instead of the editor
    pub preview: bool,
    /// None uses the configured default until an editing mode is chosen.
    pub raw: Option<bool>,
}

impl Document {
    pub fn new(id: u64) -> Self {
        Self {
            id,
            path: None,
            text: String::new(),
            format: Format::new(),
            saved: hash(""),
            stamp: None,
            dirty: false,
            revision: 0,
            conflict: None,
            error: None,
            preview: false,
            raw: None,
        }
    }

    pub fn open(id: u64, path: PathBuf) -> Result<Self, String> {
        let (text, format, stamp) = read(&path)?;
        Ok(Self {
            path: Some(path),
            saved: hash(&text),
            text,
            format,
            stamp: Some(stamp),
            ..Self::new(id)
        })
    }

    /// Unsaved text from the last session. The file may have changed since.
    pub fn restore(
        id: u64,
        path: Option<PathBuf>,
        text: String,
        format: Format,
        stamp: Option<Stamp>,
    ) -> Self {
        let mut doc = Self {
            text,
            format,
            stamp,
            dirty: true,
            ..Self::new(id)
        };
        // Only the stamp is known of the file's text; if it is still the
        // same, so is the text.
        if let Some(path) = &path {
            match read(path) {
                Ok((text, _, now)) => {
                    doc.saved = hash(&text);
                    if doc.stamp != Some(now) && doc.saved != hash(&doc.text) {
                        doc.conflict = Some(Conflict::Changed);
                    } else {
                        doc.stamp = Some(now);
                    }
                }
                Err(_) => doc.conflict = Some(Conflict::Missing),
            }
        }
        doc.path = path;
        doc.touched();
        doc
    }

    /// Call after each change of `text`.
    pub fn touched(&mut self) {
        self.revision += 1;
        self.dirty = hash(&self.text) != self.saved;
    }

    /// File name, or the first words of a text without a file.
    pub fn title(&self) -> String {
        if let Some(path) = &self.path {
            return path.file_name().map_or_else(
                || path.display().to_string(),
                |n| n.to_string_lossy().into(),
            );
        }
        let line = self.text.lines().find(|l| !l.trim().is_empty());
        // Without Markdown marks
        let mut title = String::new();
        for event in Parser::new_ext(line.unwrap_or_default(), Options::ENABLE_STRIKETHROUGH) {
            if let Event::Text(text) | Event::Code(text) = event {
                title.push_str(&text);
            }
        }
        let title: String = title.trim().chars().take(40).collect();
        if title.is_empty() {
            "untitled".into()
        } else {
            title
        }
    }

    /// Whether closing it would lose text.
    pub fn has_unsaved_text(&self) -> bool {
        self.dirty || (self.conflict == Some(Conflict::Missing) && !self.text.is_empty())
    }

    /// Markdown files, and new texts until they have a name.
    /// Whether it may be shown formatted while editing: only `.md` files and
    /// texts without a file, as formatting takes time with each change.
    pub fn is_formatted(&self) -> bool {
        self.path.as_ref().is_none_or(|path| {
            path.extension()
                .is_some_and(|e| e.eq_ignore_ascii_case("md"))
        })
    }

    pub fn in_reading_mode(&self) -> bool {
        self.preview && self.is_markdown()
    }

    pub fn is_markdown(&self) -> bool {
        let Some(path) = &self.path else {
            return true;
        };
        path.extension().and_then(|e| e.to_str()).is_some_and(|e| {
            ["md", "markdown", "mdown", "mkd", "mdx"].contains(&e.to_ascii_lowercase().as_str())
        })
    }

    /// Looks whether another program changed or deleted the file. Takes over
    /// its text if there are no changes here.
    pub fn check_disk(&mut self) {
        let Some(path) = self.path.clone() else {
            return;
        };
        match stamp(&path) {
            Err(e) if e.kind() == ErrorKind::NotFound => {
                self.conflict = Some(Conflict::Missing);
            }
            // Not readable right now, such as a network drive that is away.
            Err(_) => {}
            Ok(now) if Some(now) == self.stamp => {
                if self.conflict == Some(Conflict::Missing) {
                    self.conflict = None;
                }
            }
            Ok(_) => match read(&path) {
                Ok((text, format, now)) => {
                    let on_disk = hash(&text);
                    if on_disk == self.saved || on_disk == hash(&self.text) {
                        // Only touched, or the same change was made there.
                        self.saved = on_disk;
                        self.stamp = Some(now);
                        self.conflict = None;
                        self.dirty = hash(&self.text) != self.saved;
                    } else if self.dirty {
                        self.conflict = Some(Conflict::Changed);
                    } else {
                        self.take_over(text, format, now);
                    }
                }
                Err(e) => {
                    self.conflict = Some(Conflict::Changed);
                    self.error = Some(e);
                }
            },
        }
    }

    fn take_over(&mut self, text: String, format: Format, stamp: Stamp) {
        self.saved = hash(&text);
        self.text = text;
        self.format = format;
        self.stamp = Some(stamp);
        self.conflict = None;
        self.error = None;
        self.touched();
    }

    /// Drops the changes here and reads the file again.
    pub fn reload(&mut self) {
        let Some(path) = &self.path else {
            return;
        };
        match read(path) {
            Ok((text, format, stamp)) => self.take_over(text, format, stamp),
            Err(e) => self.error = Some(e),
        }
    }

    /// Saves changes if the file still exists and only this program changed
    /// it.
    pub fn autosave(&mut self) {
        if self.path.is_none() || !self.dirty {
            return;
        }
        self.check_disk();
        if self.dirty && self.conflict.is_none() {
            self.write();
        }
    }

    /// Save by the user: also creates a missing file, but never replaces
    /// another program's changes; the pane offers that.
    pub fn save(&mut self) {
        self.check_disk();
        if self.conflict != Some(Conflict::Changed) {
            self.write();
        }
    }

    pub fn save_as(&mut self, path: PathBuf) {
        let before = (self.path.replace(path), self.stamp, self.conflict);
        self.write();
        if self.error.is_some() {
            (self.path, self.stamp, self.conflict) = before;
        }
    }

    /// Writes the file whatever is in it. In place, which keeps links,
    /// permissions and the owner.
    pub fn write(&mut self) {
        let Some(path) = self.path.clone() else {
            return;
        };
        let mut format = self.format;
        let bytes = encode(&self.text, &mut format);
        match std::fs::write(&path, bytes).and_then(|()| stamp(&path)) {
            Ok(stamp) => {
                self.format = format;
                self.saved = hash(&self.text);
                self.stamp = Some(stamp);
                self.dirty = false;
                self.conflict = None;
                self.error = None;
            }
            Err(e) => self.error = Some(format!("Can't save {}: {e}", path.display())),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    struct Folder(PathBuf);

    impl Folder {
        fn new(name: &str) -> Self {
            let dir =
                std::env::temp_dir().join(format!("supremetext-{name}-{}", std::process::id()));
            std::fs::create_dir_all(&dir).unwrap();
            Self(dir)
        }

        fn file(&self, name: &str, bytes: &[u8]) -> PathBuf {
            let path = self.0.join(name);
            std::fs::write(&path, bytes).unwrap();
            path
        }
    }

    impl Drop for Folder {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }

    fn edit(doc: &mut Document, text: &str) {
        doc.text = text.into();
        doc.touched();
    }

    #[test]
    fn encodings_round_trip() {
        let utf16le = b"\xFF\xFEa\0\r\0\n\0\xE4\0";
        let utf16be = b"\xFE\xFF\0a\0\n\0\xE4";
        for (bytes, encoding, crlf, text) in [
            (&b"a\n\xC3\xA4\n"[..], Encoding::Utf8, false, "a\nä\n"),
            (b"\xEF\xBB\xBFa\r\nb", Encoding::Utf8Bom, true, "a\nb"),
            (utf16le, Encoding::Utf16Le, true, "a\nä"),
            (utf16be, Encoding::Utf16Be, false, "a\nä"),
            (
                b"a\n\xE4\n\x81\x80",
                Encoding::Windows1252,
                false,
                "a\nä\n\u{81}€",
            ),
        ] {
            let (decoded, mut format) = decode(bytes).unwrap();
            assert_eq!(decoded, text);
            assert_eq!(format, Format { encoding, crlf });
            assert_eq!(encode(&decoded, &mut format), bytes);
        }
        assert!(decode(b"PNG\0\x01").is_err());
        assert!(decode(b"\xFF\xFEa").is_err());
    }

    #[test]
    fn unknown_characters_turn_windows_1252_into_utf8() {
        let (_, mut format) = decode(b"\xE4\n").unwrap();
        assert_eq!(encode("ä→\n", &mut format), "ä→\n".as_bytes());
        assert_eq!(format.encoding, Encoding::Utf8);
    }

    #[test]
    fn autosave_only_writes_existing_files() {
        let dir = Folder::new("autosave");
        let mut new = Document::new(1);
        edit(&mut new, "text");
        new.autosave();
        assert!(new.dirty && new.error.is_none());

        let path = dir.file("a.txt", b"one\r\n");
        let mut doc = Document::open(2, path.clone()).unwrap();
        edit(&mut doc, "one\ntwo\n");
        assert!(doc.dirty);
        doc.autosave();
        assert!(!doc.dirty);
        assert_eq!(std::fs::read(&path).unwrap(), b"one\r\ntwo\r\n");

        std::fs::remove_file(&path).unwrap();
        edit(&mut doc, "three\n");
        doc.autosave();
        assert_eq!(doc.conflict, Some(Conflict::Missing));
        assert!(!path.exists());
        doc.save();
        assert!(path.exists() && !doc.dirty && doc.conflict.is_none());
    }

    #[test]
    fn never_overwrites_changes_of_others() {
        let dir = Folder::new("conflict");
        let path = dir.file("a.txt", b"one\n");
        let mut doc = Document::open(1, path.clone()).unwrap();
        // No changes here: takes over the file's text.
        dir.file("a.txt", b"other text\n");
        doc.check_disk();
        assert_eq!((doc.text.as_str(), doc.dirty), ("other text\n", false));

        edit(&mut doc, "mine\n");
        dir.file("a.txt", b"theirs, longer\n");
        doc.autosave();
        doc.save();
        assert_eq!(doc.conflict, Some(Conflict::Changed));
        assert_eq!(std::fs::read(&path).unwrap(), b"theirs, longer\n");
        doc.write();
        assert_eq!(std::fs::read(&path).unwrap(), b"mine\n");
        assert_eq!(doc.conflict, None);
    }

    #[test]
    fn undoing_a_change_is_clean_again() {
        let dir = Folder::new("clean");
        let mut doc = Document::open(1, dir.file("a", b"x")).unwrap();
        edit(&mut doc, "xy");
        assert!(doc.dirty);
        edit(&mut doc, "x");
        assert!(!doc.dirty);
    }

    #[test]
    fn restored_text_knows_about_changes_since() {
        let dir = Folder::new("restore");
        let path = dir.file("a", b"old");
        let doc = Document::open(1, path.clone()).unwrap();
        let restore = || {
            let format = doc.format;
            Document::restore(1, Some(path.clone()), "mine".into(), format, doc.stamp)
        };
        let same = restore();
        assert!(same.dirty && same.conflict.is_none());
        dir.file("a", b"changed by others");
        assert_eq!(restore().conflict, Some(Conflict::Changed));
        std::fs::remove_file(&path).unwrap();
        assert_eq!(restore().conflict, Some(Conflict::Missing));
    }

    #[test]
    fn failed_save_as_keeps_the_old_file() {
        let dir = Folder::new("saveas");
        let mut doc = Document::new(1);
        edit(&mut doc, "x");
        doc.save_as(dir.0.join("missing/folder/a"));
        assert!(doc.error.is_some() && doc.path.is_none() && doc.dirty);
        doc.save_as(dir.0.join("a.md"));
        assert!(doc.error.is_none() && doc.is_markdown() && !doc.dirty);
    }

    #[test]
    fn only_md_and_new_texts_are_formatted() {
        let mut doc = Document::new(1);
        assert!(doc.is_formatted());
        for (name, expected) in [
            ("a.md", true),
            ("A.MD", true),
            ("a.markdown", false),
            ("a.mdx", false),
            ("a.txt", false),
            ("md", false),
        ] {
            doc.path = Some(name.into());
            assert_eq!(doc.is_formatted(), expected, "{name}");
        }
    }

    #[test]
    fn titles() {
        let mut doc = Document::new(1);
        assert_eq!(doc.title(), "untitled");
        edit(&mut doc, "\n # Shopping list\nmilk");
        assert_eq!(doc.title(), "Shopping list");
        edit(&mut doc, "- a **bold** `word`");
        assert_eq!(doc.title(), "a bold word");
    }
}

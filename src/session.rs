//! What is open, saved in `<config dir>/supremetext/session.json` a moment after
//! each change and on exit: files by their path, and unsaved text with its
//! content, so closing the window never loses anything.

use crate::document::{Document, Format, Stamp};
use std::ffi::OsString;
use std::path::{Path, PathBuf};

const FILE: &str = "session.json";

#[derive(serde::Serialize, serde::Deserialize, Default, PartialEq, Debug)]
pub struct Session {
    pub panes: [Pane; 2],
    /// Which pane new files go to
    #[serde(default)]
    pub focused: usize,
    #[serde(default)]
    pub single_pane: bool,
    /// Ids are never reused: scroll and cursor positions are kept by id.
    #[serde(default)]
    pub next_id: u64,
    /// Width of the left pane, as a part of both
    pub split: Option<f32>,
    /// Fraction of sidebar height used by the LEFT file list
    pub list_split: Option<f32>,
}

#[derive(serde::Serialize, serde::Deserialize, Default, PartialEq, Debug)]
pub struct Pane {
    pub documents: Vec<Saved>,
    pub active: Option<u64>,
}

#[derive(serde::Serialize, serde::Deserialize, PartialEq, Debug)]
pub struct Saved {
    pub id: u64,
    pub path: Option<FilePath>,
    /// Only what is not in the file
    pub text: Option<String>,
    pub format: Format,
    pub stamp: Option<Stamp>,
    #[serde(default)]
    pub preview: bool,
    pub raw: Option<bool>,
}

/// Linux file names need not be UTF-8; those are stored as bytes.
#[derive(serde::Serialize, serde::Deserialize, PartialEq, Debug)]
#[serde(untagged)]
pub enum FilePath {
    Text(String),
    Raw(OsString),
}

impl Saved {
    pub fn new(doc: &Document) -> Self {
        Self {
            id: doc.id,
            path: doc.path.as_ref().map(|p| match p.to_str() {
                Some(text) => FilePath::Text(text.into()),
                None => FilePath::Raw(p.into()),
            }),
            text: (doc.path.is_none() || doc.has_unsaved_text()).then(|| doc.text.clone()),
            format: doc.format,
            stamp: doc.stamp,
            preview: doc.preview,
            raw: doc.raw,
        }
    }

    /// The document again; an error if its file can't be opened anymore.
    pub fn restore(self) -> Result<Document, String> {
        let path = self.path.map(|p| match p {
            FilePath::Text(text) => PathBuf::from(text),
            FilePath::Raw(raw) => PathBuf::from(raw),
        });
        let mut doc = match (self.text, path) {
            (Some(text), path) => Document::restore(self.id, path, text, self.format, self.stamp),
            (None, Some(path)) => Document::open(self.id, path)?,
            (None, None) => Document::new(self.id),
        };
        doc.preview = self.preview;
        doc.raw = self.raw;
        Ok(doc)
    }
}

/// The saved session. One that can't be read is kept as `session.bad.json`.
pub fn load(dir: &Path) -> Result<Session, String> {
    let file = dir.join(FILE);
    let text = match std::fs::read_to_string(&file) {
        Ok(text) => text,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(Session::default()),
        Err(e) => return Err(format!("Can't read {}: {e}", file.display())),
    };
    serde_json::from_str(&text).map_err(|e| {
        let kept = dir.join("session.bad.json");
        let _ = std::fs::copy(&file, &kept);
        format!(
            "Can't read the last session ({e}). It is kept in {}.",
            kept.display()
        )
    })
}

pub fn save(dir: &Path, session: &Session) -> Result<(), String> {
    let file = dir.join(FILE);
    serde_json::to_string(session)
        .map_err(std::io::Error::from)
        .and_then(|text| crate::config::write_file(&file, &text))
        .map_err(|e| format!("Can't save {}: {e}", file.display()))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn unsaved_text_survives() {
        let dir = std::env::temp_dir().join(format!("supremetext-session-{}", std::process::id()));
        assert_eq!(load(&dir).unwrap(), Session::default());
        let mut doc = Document::new(7);
        doc.raw = Some(true);
        doc.preview = true;
        doc.text = "not saved\nä".into();
        doc.touched();
        let mut session = Session {
            next_id: 8,
            single_pane: true,
            list_split: Some(0.3),
            ..Default::default()
        };
        session.panes[1].documents.push(Saved::new(&doc));
        session.panes[1].active = Some(7);
        save(&dir, &session).unwrap();
        let mut loaded = load(&dir).unwrap();
        assert_eq!(loaded, session);
        let restored = loaded.panes[1].documents.remove(0).restore().unwrap();
        assert_eq!(restored.text, doc.text);
        assert_eq!(restored.raw, Some(true));
        assert!(restored.in_reading_mode());
        assert!(restored.dirty);

        std::fs::write(dir.join(FILE), "{broken").unwrap();
        assert!(load(&dir).is_err());
        assert!(dir.join("session.bad.json").exists());
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[cfg(unix)]
    #[test]
    fn keeps_file_names_that_are_not_utf8() {
        use std::os::unix::ffi::OsStringExt;
        let path = PathBuf::from(OsString::from_vec(b"/x/\xE4.txt".to_vec()));
        let mut doc = Document::new(1);
        doc.path = Some(path);
        let saved = Saved::new(&doc);
        let json = serde_json::to_string(&saved).unwrap();
        assert_eq!(serde_json::from_str::<Saved>(&json).unwrap(), saved);
    }
}

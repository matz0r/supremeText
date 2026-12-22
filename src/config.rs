//! Settings in `<config dir>/supremetext/config` (usually ~/.config/supremetext/config,
//! on Windows %APPDATA%\supremetext\config): a text file with one `key = value`
//! setting per line, as
//!
//! ```text
//! update-check = yes
//! word-wrap = no
//! ```
//!
//! Each part of the program writes only its own keys; other lines, also
//! ones it doesn't know, are kept as they are.

use std::path::{Path, PathBuf};

/// The folder of the config file and the session, `supremetext` in %APPDATA% on
/// Windows, else in $XDG_CONFIG_HOME or ~/.config.
pub fn dir() -> Option<PathBuf> {
    let absolute = |name| {
        std::env::var_os(name)
            .map(PathBuf::from)
            .filter(|d| d.is_absolute())
    };
    let base = if cfg!(windows) {
        absolute("APPDATA")
    } else {
        absolute("XDG_CONFIG_HOME").or_else(|| absolute("HOME").map(|h| h.join(".config")))
    };
    base.map(|d| d.join("supremetext"))
}

fn file() -> Option<PathBuf> {
    dir().map(|d| d.join("config"))
}

/// The config file's text; empty if there is none.
pub fn read() -> String {
    file()
        .and_then(|f| std::fs::read_to_string(f).ok())
        .unwrap_or_default()
}

/// The values of the lines with `key`, trimmed at the start.
pub fn values<'a>(text: &'a str, key: &'a str) -> impl Iterator<Item = &'a str> {
    text.lines().filter_map(move |line| {
        let (k, value) = line.split_once('=')?;
        (k.trim() == key).then(|| value.trim_start())
    })
}

/// The first value of `key`, trimmed.
pub fn value<'a>(text: &'a str, key: &'a str) -> Option<&'a str> {
    values(text, key).next().map(str::trim)
}

/// Replaces the lines of `keys` in the config file with `lines` and saves it.
pub fn write(keys: &[&str], lines: Vec<String>) -> Result<(), String> {
    let file = file().ok_or("Can't find the user's config folder.")?;
    write_to(&file, keys, lines)
}

fn write_to(file: &Path, keys: &[&str], lines: Vec<String>) -> Result<(), String> {
    let old = std::fs::read_to_string(file).unwrap_or_default();
    let text = replace(&old, keys, lines);
    write_file(file, &text).map_err(|e| format!("Can't save {}: {e}", file.display()))
}

/// `old` without the lines of `keys`, then `lines`. A new file starts with
/// a comment.
fn replace(old: &str, keys: &[&str], lines: Vec<String>) -> String {
    let mut kept: Vec<String> = old
        .lines()
        .filter(|line| {
            line.split_once('=')
                .is_none_or(|(key, _)| !keys.contains(&key.trim()))
        })
        .map(str::to_string)
        .collect();
    if kept.is_empty() {
        kept.push("# supremeText settings: key = value, one per line".into());
    }
    kept.extend(lines);
    kept.join("\n") + "\n"
}

/// Replaces `file` in one step, so a crash leaves the old or the new one.
pub fn write_file(file: &Path, text: &str) -> std::io::Result<()> {
    std::fs::create_dir_all(file.parent().expect("path has a parent"))?;
    let staged = file.with_extension("new");
    let mut out = std::fs::File::create(&staged)?;
    std::io::Write::write_all(&mut out, text.as_bytes())?;
    out.sync_all()?;
    drop(out);
    std::fs::rename(&staged, file)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn keeps_other_lines() {
        let old = "# mine\nword-wrap = yes\nother = 1\n";
        let new = replace(old, &["word-wrap"], vec!["word-wrap = no".into()]);
        assert_eq!(new, "# mine\nother = 1\nword-wrap = no\n");
        assert_eq!(value(&new, "word-wrap"), Some("no"));
        assert_eq!(value(&new, "missing"), None);
    }
}

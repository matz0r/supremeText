//! Linux: installs to ~/.local/bin/supremetext, with a menu entry (also offered
//! in "Open with" for text files) and icon below $XDG_DATA_HOME.
use std::path::{Path, PathBuf};

const DESKTOP_FILE: &str = "applications/supremetext.desktop";
const ICON_FILE: &str = "icons/hicolor/scalable/apps/supremetext.svg";
const ICON_SVG: &[u8] = include_bytes!("../../assets/icon.svg");
const MIME_TYPES: &str = "text/plain;text/markdown;text/css;text/csv;text/html;text/javascript;\
text/x-python;text/x-csrc;text/x-chdr;text/x-c++src;text/rust;text/x-log;text/xml;\
application/json;application/xml;application/x-yaml;application/yaml;application/toml;\
application/x-shellscript;application/x-php;application/sql;";

fn data_dir() -> Result<PathBuf, String> {
    std::env::var_os("XDG_DATA_HOME")
        .map(PathBuf::from)
        .filter(|p| p.is_absolute())
        .or_else(|| std::env::var_os("HOME").map(|h| PathBuf::from(h).join(".local/share")))
        .ok_or_else(|| "Can't find the user data folder.".into())
}

pub(super) fn exe_path() -> Result<PathBuf, String> {
    let home = std::env::var_os("HOME").ok_or("$HOME is not set.")?;
    Ok(PathBuf::from(home).join(".local/bin/supremetext"))
}

pub(super) fn integration_exists() -> bool {
    data_dir().is_ok_and(|dir| dir.join(DESKTOP_FILE).is_file() && dir.join(ICON_FILE).is_file())
}

pub(super) fn integrate(target: &Path) -> Result<(), String> {
    let data = data_dir()?;
    let desktop = data.join(DESKTOP_FILE);
    let icon = data.join(ICON_FILE);
    for path in [&desktop, &icon] {
        std::fs::create_dir_all(path.parent().unwrap()).map_err(|e| e.to_string())?;
    }
    std::fs::write(&icon, ICON_SVG).map_err(|e| format!("Can't write the icon: {e}"))?;
    let entry = format!(
        "[Desktop Entry]\nName=supremeText\nComment=Edit text files\n\
         Exec={} %F\nIcon=supremetext\nType=Application\nCategories=Utility;TextEditor;Development;\n\
         MimeType={MIME_TYPES}\nStartupWMClass=supremetext\nStartupNotify=true\n",
        exec_quote(&target.to_string_lossy())
    );
    std::fs::write(&desktop, entry).map_err(|e| format!("Can't write the menu entry: {e}"))?;
    refresh_icon_cache(&data.join("icons/hicolor"));
    // Makes "Open with" pick up the MimeType list; harmless if missing.
    let _ = std::process::Command::new("update-desktop-database")
        .arg(data.join("applications"))
        .output();
    Ok(())
}

/// Menus and taskbars (GTK) trust an existing icon-theme.cache and don't see
/// an icon added after it was made: rebuild it, or remove it if that fails,
/// so they look in the folders again.
fn refresh_icon_cache(theme: &Path) {
    let cache = theme.join("icon-theme.cache");
    if !cache.exists() {
        return;
    }
    let rebuilt = std::process::Command::new("gtk-update-icon-cache")
        .args(["-f", "-t", "-q"])
        .arg(theme)
        .status()
        .is_ok_and(|s| s.success());
    if !rebuilt {
        let _ = std::fs::remove_file(cache);
    }
}

/// Quotes a path for a desktop entry's Exec key: quoted-argument escaping
/// first, then the general string escaping of the value.
fn exec_quote(s: &str) -> String {
    let mut out = String::from("\"");
    for c in s.chars() {
        match c {
            '"' | '`' | '$' => out.push_str(&format!("\\{c}")),
            '\\' => out.push_str("\\\\\\\\"),
            '%' => out.push_str("%%"),
            _ => out.push(c),
        }
    }
    out.push('"');
    out
}

#[cfg(test)]
mod tests {
    #[test]
    fn exec_quote_escapes() {
        assert_eq!(super::exec_quote("/home/a b/x"), "\"/home/a b/x\"");
        assert_eq!(super::exec_quote("/a$\"%"), "\"/a\\$\\\"%%\"");
    }
}

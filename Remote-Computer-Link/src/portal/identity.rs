//! Who the link is to the desktop portal: the application id its dialog and
//! its stored permission belong to.
//!
//! The rules:
//!
//! 1. **The id is [`APP_ID`]**, registered with the portal's host registry
//!    before any other portal call.
//! 2. **The id is a desktop entry's**: the portal names an application by
//!    the basename of its `.desktop` file, so the link writes
//!    `~/.local/share/applications/<id>.desktop` (or under `$XDG_DATA_HOME`)
//!    where it is missing ([`entry`]): hidden from menus, and starting the
//!    link where it is.

use std::path::{Path, PathBuf};

/// The link's application id: rule 1.
pub const APP_ID: &str = "network.diverge.RemoteComputerLink";

/// Where the desktop entry is, from `$XDG_DATA_HOME` and the home
/// directory: rule 2.
pub fn entry_path(data_home: Option<&str>, home: Option<&Path>) -> Option<PathBuf> {
    let data = match data_home.filter(|data| data.starts_with('/')).map(PathBuf::from) {
        Some(data) => data,
        None => home?.join(".local").join("share"),
    };
    Some(data.join("applications").join(format!("{APP_ID}.desktop")))
}

/// The desktop entry of the link at `program`: rule 2.
pub fn entry(program: &Path) -> String {
    format!(
        "[Desktop Entry]\nType=Application\nName=Remote-Computer link\nComment=Lets Remote-Computer's users use this computer, by its shell and its screen\nExec={}\nTerminal=true\nNoDisplay=true\n",
        quoted(&program.to_string_lossy())
    )
}

/// An argument of an `Exec` line, quoted as the desktop entry
/// specification says, where it must be.
fn quoted(argument: &str) -> String {
    let plain = !argument.is_empty() && argument.chars().all(|character| character.is_ascii_alphanumeric() || "/._-+".contains(character));
    if plain {
        return argument.to_string();
    }
    let mut quoted = String::from("\"");
    for character in argument.chars() {
        if matches!(character, '"' | '`' | '$' | '\\') {
            quoted.push('\\');
        }
        // A `%` is a field code unless doubled.
        if character == '%' {
            quoted.push('%');
        }
        quoted.push(character);
    }
    quoted.push('"');
    quoted
}

/// Write the desktop entry where it is missing: rule 2.
pub fn write_entry(path: &Path, program: &Path) -> std::io::Result<()> {
    if path.exists() {
        return Ok(());
    }
    if let Some(folder) = path.parent() {
        std::fs::create_dir_all(folder)?;
    }
    std::fs::write(path, entry(program))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_entry_is_the_ids_and_starts_the_link() {
        let home = Path::new("/home/ann");
        assert_eq!(entry_path(None, Some(home)), Some(PathBuf::from("/home/ann/.local/share/applications/network.diverge.RemoteComputerLink.desktop")));
        assert_eq!(entry_path(Some("/data"), Some(home)), Some(PathBuf::from("/data/applications/network.diverge.RemoteComputerLink.desktop")));
        let entry = entry(Path::new("/home/ann/bin/diverge-remote-computer-link"));
        assert!(entry.starts_with("[Desktop Entry]\n") && entry.contains("\nNoDisplay=true\n") && entry.contains("\nExec=/home/ann/bin/diverge-remote-computer-link\n"), "{entry}");
        assert_eq!(quoted("/opt/my link/$x\"%"), "\"/opt/my link/\\$x\\\"%%\"");
    }
}

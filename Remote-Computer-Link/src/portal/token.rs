//! The portal's restore token: the computer's own approval, remembered.
//!
//! The rules:
//!
//! 1. **It is kept in one file**: `diverge-remote-computer-link/restore-token` in
//!    `$XDG_STATE_HOME`, or in `~/.local/state` where that is not set
//!    ([`path`]). It is the link's only file that outlives it, and holds
//!    nothing of any caller's.
//! 2. **Only its owner reads it**: it is written with mode 0600, through a
//!    file of its own that then takes its place, so it is never seen half
//!    written.
//! 3. **A token is used once**: the one the portal answers after each start
//!    is saved over the last ([`save`]); one that cannot be read is none, and
//!    the person is asked again.

use std::path::{Path, PathBuf};

/// Where the token is kept, from `$XDG_STATE_HOME` and the home directory:
/// rule 1. A relative `$XDG_STATE_HOME` is not one, as the specification
/// says.
pub fn path(state_home: Option<&str>, home: Option<&Path>) -> Option<PathBuf> {
    let state = match state_home.filter(|state| state.starts_with('/')).map(PathBuf::from) {
        Some(state) => state,
        None => home?.join(".local").join("state"),
    };
    Some(state.join("diverge-remote-computer-link").join("restore-token"))
}

/// The token kept at `path`, where there is one: rule 3.
pub fn read(path: &Path) -> Option<String> {
    let token = std::fs::read_to_string(path).ok()?;
    let token = token.trim();
    (!token.is_empty()).then(|| token.to_string())
}

/// Keep `token` at `path`: rules 2 and 3.
pub fn save(path: &Path, token: &str) -> std::io::Result<()> {
    let folder = path.parent().ok_or_else(|| std::io::Error::other("the token's path has no folder"))?;
    std::fs::create_dir_all(folder)?;
    let fresh = path.with_extension("new");
    let _ = std::fs::remove_file(&fresh);
    let mut options = std::fs::OpenOptions::new();
    options.write(true).create_new(true);
    #[cfg(unix)]
    std::os::unix::fs::OpenOptionsExt::mode(&mut options, 0o600);
    let mut file = options.open(&fresh)?;
    std::io::Write::write_all(&mut file, token.as_bytes())?;
    file.sync_all()?;
    drop(file);
    std::fs::rename(&fresh, path)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_token_is_kept_in_the_state_folder() {
        let home = Path::new("/home/ann");
        assert_eq!(path(Some("/var/state"), Some(home)), Some(PathBuf::from("/var/state/diverge-remote-computer-link/restore-token")));
        assert_eq!(path(None, Some(home)), Some(PathBuf::from("/home/ann/.local/state/diverge-remote-computer-link/restore-token")));
        // A relative one is not one.
        assert_eq!(path(Some("state"), Some(home)), Some(PathBuf::from("/home/ann/.local/state/diverge-remote-computer-link/restore-token")));
        assert_eq!(path(None, None), None);
    }

    #[test]
    fn a_token_is_saved_read_and_replaced() {
        let folder = std::env::temp_dir().join(format!("diverge-remote-computer-link-token-test-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&folder);
        let path = folder.join("diverge-remote-computer-link").join("restore-token");
        assert_eq!(read(&path), None);
        save(&path, "first-token").expect("saved");
        assert_eq!(read(&path).as_deref(), Some("first-token"));
        save(&path, "second-token").expect("saved over");
        assert_eq!(read(&path).as_deref(), Some("second-token"));
        // Only its owner reads it.
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt as _;
            assert_eq!(std::fs::metadata(&path).expect("the file").permissions().mode() & 0o777, 0o600);
        }
        // An empty one is none.
        std::fs::write(&path, "  \n").expect("emptied");
        assert_eq!(read(&path), None);
        std::fs::remove_dir_all(&folder).expect("removed");
    }
}

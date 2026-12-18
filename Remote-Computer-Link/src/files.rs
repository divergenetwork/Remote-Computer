//! The link's own temporary folder, where its shell commands' files are
//! made, and how it is cleared away.
//!
//! The rules:
//!
//! 1. **Each running link has a folder of its own**: `diverge-remote-computer-link/`
//!    in the system's temporary folder, then the link's process id. In it is
//!    the file [`HELD`], which the link holds locked for its whole life.
//! 2. **A link removes its folder when it ends** ([`remove`]): on Ctrl+C,
//!    its window closed, the computer shutting down or the user logging off,
//!    a `SIGTERM` or `SIGHUP`, and a key refused.
//! 3. **A link clears what ended links left** as it starts ([`own`]): a
//!    folder whose [`HELD`] it can lock is one whose link is gone, however it
//!    ended, and is removed, with anything else that is no running link's.
//!    A folder another link holds is left alone.

use std::fs::{File, TryLockError};
use std::path::{Path, PathBuf};

/// The file each running link holds locked: rule 1.
const HELD: &str = "held";

/// The folder every link's own folder is in.
fn root() -> PathBuf {
    std::env::temp_dir().join("diverge-remote-computer-link")
}

/// This link's own folder, made, with the file that says it is running held
/// for as long as the returned file is open (or the process lives); and
/// what ended links left, removed: rules 1 and 3.
pub fn own() -> std::io::Result<(PathBuf, File)> {
    let root = root();
    std::fs::create_dir_all(&root)?;
    tidy(&root);
    let folder = root.join(std::process::id().to_string());
    // A folder of a link that had this process id before, and ended.
    let _ = std::fs::remove_dir_all(&folder);
    std::fs::create_dir_all(&folder)?;
    let held = File::create(folder.join(HELD))?;
    held.lock()?;
    Ok((folder, held))
}

/// Remove everything in `root` that no running link holds: rule 3.
fn tidy(root: &Path) {
    let Ok(entries) = std::fs::read_dir(root) else { return };
    for entry in entries.flatten() {
        let path = entry.path();
        if !path.is_dir() {
            let _ = std::fs::remove_file(&path);
            continue;
        }
        let running = match File::open(path.join(HELD)) {
            Ok(held) => match held.try_lock() {
                Ok(()) => false,
                Err(TryLockError::WouldBlock) => true,
                // A lock that cannot be asked of this file system: the
                // folder is left, in case its link runs.
                Err(TryLockError::Error(_)) => true,
            },
            // On Windows a file another process has locked may not even be
            // opened; a folder with no such file is no running link's.
            Err(error) => error.kind() != std::io::ErrorKind::NotFound,
        };
        if !running {
            let _ = std::fs::remove_dir_all(&path);
        }
    }
}

/// Remove this link's own folder, as it ends: rule 2. A file a command still
/// has open may stay, on Windows; the next link to start removes it.
pub fn remove(folder: &Path) {
    let _ = std::fs::remove_dir_all(folder);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_folder_is_cleared_only_when_its_link_is_gone() {
        let root = std::env::temp_dir().join(format!("diverge-remote-computer-link-files-test-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        // A running link's folder, an ended link's, one of no link's, and a
        // loose file.
        let (running, ended, nobodys) = (root.join("1"), root.join("2"), root.join("3"));
        for folder in [&running, &ended, &nobodys] {
            std::fs::create_dir_all(folder).expect("a folder");
        }
        let held = File::create(running.join(HELD)).expect("held");
        held.lock().expect("locked");
        File::create(ended.join(HELD)).expect("held, and let go");
        std::fs::write(nobodys.join("output-1.txt"), "x").expect("a file");
        std::fs::write(root.join("output-old.txt"), "x").expect("a file");
        tidy(&root);
        let left: Vec<_> = std::fs::read_dir(&root).expect("the root").flatten().map(|entry| entry.file_name().to_string_lossy().into_owned()).collect();
        assert_eq!(left, ["1"]);
        drop(held);
        tidy(&root);
        assert_eq!(std::fs::read_dir(&root).expect("the root").count(), 0);
        std::fs::remove_dir_all(&root).expect("removed");
    }
}

//! Shell commands, run for the link's users: bash on Linux and macOS,
//! PowerShell on Windows.
//!
//! Each call runs one command in a shell of its own, and what a shell would
//! have kept from one command to the next is kept here instead, in memory,
//! for the link's life.
//!
//! The rules:
//!
//! 1. **A channel is a user's own** (the protocol's rule 4): the same channel
//!    of two users is two shells, and two channels of one user are two
//!    shells.
//! 2. **The working directory is kept**, as the command left it: a `cd`
//!    holds for the channel's next command, however the command ended,
//!    except where it was killed. A channel's first command runs in the
//!    home directory of the person running the link; a kept directory that
//!    is gone is the home directory again, and the output says so.
//! 3. **The environment is kept**, as the command left it: an `export` (or
//!    `$env:NAME = ...`) holds, and so does an `unset` (or `Remove-Item
//!    env:NAME`). It is kept as its difference from the link's own
//!    environment. Nothing else is kept: a function, an alias, a variable
//!    that is not exported, a process left running.
//! 4. **A channel runs one command at a time**, in the order they came;
//!    channels run beside each other. A command waits for its channel at
//!    most its `lock_timeout_seconds`, and past that is not run.
//! 5. **The output is stdout and stderr together, in the order written**,
//!    through one file and not a pipe, so a process the command leaves
//!    running does not hold the call open. One longer than [`SHOWN`]
//!    characters keeps its first [`HEAD`] and its last [`TAIL`], with a line
//!    between saying how much was cut, and the whole of it is left in its
//!    file, which that line names.
//! 6. **A timeout kills everything the command started**, and not the shell
//!    alone: its process group on Linux and macOS, its process tree on
//!    Windows. What is kept is then as it was before the command.
//! 7. **A command that fails is not the link's failure**: its output and
//!    exit code are the answer. The answer is an error only where the
//!    command could not be run at all.

use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::io::{Read as _, Seek as _, SeekFrom};
use std::path::{Path, PathBuf};
use std::process::Stdio;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, PoisonError};
use std::time::Duration;

use remote_computer_protocol::{Outcome, Shelled};
use tokio::sync::Mutex;

/// How long a command may run at most, in seconds: an hour.
const LONGEST: u64 = 3600;

/// How many characters of a command's output are answered at most.
pub const SHOWN: usize = 30_000;

/// Of an output that is longer, how many of its first characters are
/// answered.
pub const HEAD: usize = 10_000;

/// And how many of its last, where a build says what went wrong.
pub const TAIL: usize = 20_000;

/// The variables a shell sets for itself, which are no part of what a
/// command left.
#[cfg(unix)]
const VOLATILE: &[&str] = &["PWD", "OLDPWD", "SHLVL", "_"];

/// The variables PowerShell sets for itself, which are no part of what a
/// command left.
#[cfg(windows)]
const VOLATILE: &[&str] = &["PSModulePath"];

/// What every command is run with, so that nothing waits for a person at a
/// terminal that is not there.
const FIXED: [(&str, &str); 3] = [("GIT_TERMINAL_PROMPT", "0"), ("GH_PROMPT_DISABLED", "1"), ("GIT_PAGER", "cat")];

/// What `bash -c` runs: the command, its first argument, evaluated, with a
/// trap that records how it left the shell, in the folder that is its second
/// argument. The rules:
///
/// 1. The command is an argument, and is spliced into nothing: no character
///    in it can end a quotation here.
/// 2. The trap is on the shell's exit, so it records after a failure and
///    after an `exit`, and the command's own status is the shell's.
/// 3. The directory is recorded with every link in it followed. The
///    environment is every exported variable, as `NAME=VALUE` ended by a
///    NUL, written with bash's own builtins, so a value may hold anything.
/// 4. The command sees no argument: `$#` is `0`.
#[cfg(unix)]
const BASH: &str = r#"__link_state=$2
trap '__link_status=$?; trap - EXIT; IFS=$'"'"' \t\n'"'"'; { pwd -P >"$__link_state/cwd"; for __link_name in $(compgen -e); do printf "%s=%s\0" "$__link_name" "${!__link_name}"; done >"$__link_state/env"; } 2>/dev/null; exit "$__link_status"' EXIT
__link_command=$1
shift 2
eval "$__link_command"
"#;

/// What `sh -c` runs where there is no bash: [`BASH`]'s rules, but the
/// environment is written by `awk`, which a POSIX system has. Where its
/// `awk` cannot write a NUL, the environment is not kept, and the directory
/// still is.
#[cfg(unix)]
const SH: &str = r#"__link_state=$2
trap '__link_status=$?; trap - EXIT; { pwd -P >"$__link_state/cwd"; awk '"'"'BEGIN { for (name in ENVIRON) printf "%s=%s%c", name, ENVIRON[name], 0 }'"'"' >"$__link_state/env"; } 2>/dev/null; exit "$__link_status"' EXIT
__link_command=$1
shift 2
eval "$__link_command"
"#;

/// What PowerShell runs, with `{STATE}` the folder of the run's files, as a
/// single-quoted literal. The rules:
///
/// 1. The command is read from the file `command` in that folder, and is
///    spliced into nothing: it is made a script block and run in the
///    wrapper's own scope (dot-sourced), so a `cd` or `$env:NAME = ...` is
///    the wrapper's to record.
/// 2. Its output is UTF-8, with no byte-order mark, and no progress bars.
/// 3. The `finally` records how it left the shell after a failure, an error
///    that stops it, and an `exit`: the directory, as a file system path,
///    then the environment, every variable as `NAME=VALUE` ended by a NUL.
/// 4. Its status is that of its last command: `0` where that succeeded;
///    otherwise the exit code of the last program it ran, or `1`. An `exit`
///    is its own status.
#[cfg(windows)]
const POWERSHELL: &str = r#"$ProgressPreference = 'SilentlyContinue'
$__link_utf8 = New-Object System.Text.UTF8Encoding $false
try { [Console]::OutputEncoding = $__link_utf8 } catch {}
$OutputEncoding = $__link_utf8
$__link_state = {STATE}
$__link_status = 0
try {
    $global:LASTEXITCODE = 0
    $__link_ok = $true
    $__link_command = [System.IO.File]::ReadAllText([System.IO.Path]::Combine($__link_state, 'command'), $__link_utf8)
    . ([ScriptBlock]::Create($__link_command + "`n" + '$__link_ok = $?'))
    if (-not $__link_ok) { $__link_status = if ($global:LASTEXITCODE) { $global:LASTEXITCODE } else { 1 } }
} catch {
    [Console]::Error.WriteLine(($_ | Out-String).TrimEnd())
    $__link_status = 1
} finally {
    try {
        [System.IO.File]::WriteAllText([System.IO.Path]::Combine($__link_state, 'cwd'), (Get-Location -PSProvider FileSystem).ProviderPath, $__link_utf8)
        $__link_env = foreach ($__link_entry in [Environment]::GetEnvironmentVariables().GetEnumerator()) { [string]$__link_entry.Key + '=' + [string]$__link_entry.Value + [char]0 }
        [System.IO.File]::WriteAllText([System.IO.Path]::Combine($__link_state, 'env'), (-join $__link_env), $__link_utf8)
    } catch {}
}
exit $__link_status
"#;

/// A number for each run, for the names of its files.
static COUNT: AtomicU64 = AtomicU64::new(0);

/// An environment: each variable's value, by its name.
type Env = BTreeMap<String, String>;

/// The exported environment kept, as its difference from the link's own:
/// rule 3.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
struct Kept {
    /// The variables a command set, or changed.
    set: Env,
    /// The variables of the link's own a command unset.
    unset: BTreeSet<String>,
}

/// What is kept of one channel: rules 2 and 3.
#[derive(Debug, Default)]
struct Channel {
    /// The directory its last command left, where one did.
    directory: Option<PathBuf>,
    /// The environment its commands left.
    kept: Kept,
}

/// Each channel, by its user and its number.
type Channels = HashMap<(String, u16), Arc<Mutex<Channel>>>;

/// Every user's channels, and what every command starts from.
pub struct Shells {
    /// Each channel, by its user and its number, made when it is first
    /// named. Its lock is its queue (rule 4): a tokio mutex is granted in
    /// the order it was asked for.
    channels: std::sync::Mutex<Channels>,
    /// The environment every command starts from.
    base: Env,
    /// Where a channel's first command runs.
    home: PathBuf,
    /// Where the files of runs are made.
    folder: PathBuf,
}

impl Shells {
    /// The shells of a link that has run none yet, with its runs' files in
    /// `folder`.
    pub fn new(folder: PathBuf) -> Shells {
        let inherited = std::env::vars_os().filter_map(|(name, value)| Some((name.into_string().ok()?, value.into_string().ok()?)));
        let home = std::env::home_dir().filter(|home| home.is_dir()).or_else(|| std::env::current_dir().ok()).unwrap_or_else(|| PathBuf::from("/"));
        Shells { channels: std::sync::Mutex::default(), base: base_of(inherited), home, folder }
    }

    /// The channel `channel` of `user`.
    fn channel(&self, user: &str, channel: u16) -> Arc<Mutex<Channel>> {
        self.channels.lock().unwrap_or_else(PoisonError::into_inner).entry((user.to_string(), channel)).or_default().clone()
    }

    /// Run `command` on `user`'s channel `channel`, for `timeout_seconds` at
    /// most (from 1 to an hour), once the channel is free, waiting for it
    /// `lock_timeout_seconds` at most (from 1 to an hour); and answer how it
    /// went.
    pub async fn run(&self, user: &str, channel: u16, command: &str, timeout_seconds: u64, lock_timeout_seconds: u64) -> Outcome {
        match self.shell(user, channel, command, timeout_seconds, lock_timeout_seconds).await {
            Ok(shelled) => Outcome::Shell(shelled),
            Err(why) => Outcome::Error(why),
        }
    }

    /// [`Shells::run`], with its failure as a sentence.
    async fn shell(&self, user: &str, channel: u16, command: &str, timeout_seconds: u64, lock_timeout_seconds: u64) -> Result<Shelled, String> {
        if command.trim().is_empty() {
            return Err("The command is empty, so nothing was run.".to_string());
        }
        let seconds = timeout_seconds.clamp(1, LONGEST);
        // Rule 4.
        let wait = lock_timeout_seconds.clamp(1, LONGEST);
        let number = channel;
        let channel = self.channel(user, channel);
        let Ok(mut channel) = tokio::time::timeout(Duration::from_secs(wait), channel.lock()).await else {
            return Err(format!("channel {number} was still running another command after {wait} seconds, so this one was not run: wait longer with `lock_timeout_seconds`, or run it on another channel"));
        };
        // Rule 2.
        let (before, gone) = match &channel.directory {
            Some(kept) if kept.is_dir() => (kept.clone(), None),
            gone => (self.home.clone(), gone.clone()),
        };
        let ran = run(command, &before, &applied(&self.base, &channel.kept), Duration::from_secs(seconds), &self.folder).await?;
        let after = ran.directory.clone().unwrap_or_else(|| before.clone());
        if let Some(recorded) = &ran.env {
            channel.kept = difference(&self.base, recorded);
        }
        channel.directory = Some(after.clone());
        drop(channel);
        // Rule 5.
        let path = ran.output.clone();
        let (mut output, was_cut) = tokio::task::spawn_blocking(move || shown(&path))
            .await
            .map_err(|error| error.to_string())
            .and_then(|shown| shown.map_err(|error| error.to_string()))
            .map_err(|error| format!("The command ran, and its output could not be read: {error}."))?;
        if !was_cut {
            let _ = tokio::fs::remove_file(&ran.output).await;
        }
        if let Some(gone) = gone {
            if !output.is_empty() && !output.ends_with('\n') {
                output.push('\n');
            }
            output.push_str(&format!("[the working directory {} is gone, so the command ran in {}]\n", gone.display(), before.display()));
        }
        Ok(Shelled { output, exit_code: ran.exit, directory: after.to_string_lossy().into_owned(), timed_out: ran.timed_out })
    }
}

/// The environment every command starts from, `inherited` being the link's
/// own: that, with [`FIXED`] laid over it.
fn base_of(inherited: impl Iterator<Item = (String, String)>) -> Env {
    let mut base: Env = inherited.collect();
    base.extend(FIXED.iter().map(|(name, value)| (name.to_string(), value.to_string())));
    base
}

/// The environment a command is run with: `base`, with what was `kept` laid
/// over it.
fn applied(base: &Env, kept: &Kept) -> Env {
    let mut environment = base.clone();
    environment.retain(|name, _| !kept.unset.contains(name));
    environment.extend(kept.set.iter().map(|(name, value)| (name.clone(), value.clone())));
    environment
}

/// What is kept of the environment a command left, `recorded`: how it
/// differs from `base`. What the shell sets for itself is no part of it.
fn difference(base: &Env, recorded: &Env) -> Kept {
    let kept = |name: &String| !VOLATILE.contains(&name.as_str());
    Kept {
        set: recorded.iter().filter(|(name, value)| kept(name) && base.get(*name) != Some(*value)).map(|(name, value)| (name.clone(), value.clone())).collect(),
        unset: base.keys().filter(|name| kept(name) && !recorded.contains_key(*name)).cloned().collect(),
    }
}

/// The environment the wrapper recorded, read: `NAME=VALUE`, each ended by a
/// NUL. `None` for one that was not written to its end. A name that is
/// empty, as Windows' hidden `=C:` variables read, is left out.
fn recorded(bytes: &[u8]) -> Option<Env> {
    let bytes = bytes.strip_prefix(b"\xEF\xBB\xBF").unwrap_or(bytes);
    let whole = bytes.strip_suffix(&[0])?;
    Some(
        whole
            .split(|byte| *byte == 0)
            .filter_map(|variable| {
                let at = variable.iter().position(|byte| *byte == b'=').filter(|at| *at > 0)?;
                Some((String::from_utf8_lossy(&variable[..at]).into_owned(), String::from_utf8_lossy(&variable[at + 1..]).into_owned()))
            })
            .collect(),
    )
}

/// The first [`HEAD`] characters of `text` and its last [`TAIL`], where it
/// is longer than [`SHOWN`]. `None` for one that is answered whole.
pub fn cut(text: &str) -> Option<(&str, &str)> {
    if text.chars().count() <= SHOWN {
        return None;
    }
    let head = text.char_indices().nth(HEAD).map_or(text.len(), |(at, _)| at);
    let tail = text.char_indices().rev().nth(TAIL - 1).map_or(0, |(at, _)| at);
    Some((&text[..head], &text[tail..]))
}

/// The line that stands where the middle of an output was cut. `cut` is how
/// much of it is not shown, and `whole` how much there is.
fn marker(cut: &str, whole: &str, path: &Path) -> String {
    format!("\n[... {cut} of the middle of the output are cut: it is {whole} in all, and the whole of it is in {} ...]\n", path.display())
}

/// The output in the file at `path`, as it is answered, and whether it was
/// cut. A file of any size is read in the memory of what is answered.
fn shown(path: &Path) -> std::io::Result<(String, bool)> {
    let mut file = std::fs::File::open(path)?;
    let bytes = file.metadata()?.len();
    // Every character is four bytes at most.
    if bytes <= (4 * SHOWN) as u64 {
        let mut whole = Vec::new();
        file.read_to_end(&mut whole)?;
        let whole = whole.strip_prefix(b"\xEF\xBB\xBF").unwrap_or(&whole);
        let text = String::from_utf8_lossy(whole);
        return Ok(match cut(&text) {
            Some((head, tail)) => {
                let characters = text.chars().count();
                let cut = format!("{} characters", characters - HEAD - TAIL);
                (format!("{head}{}{tail}", marker(&cut, &format!("{characters} characters"), path)), true)
            }
            None => (text.into_owned(), false),
        });
    }
    let mut first = vec![0; 4 * HEAD];
    file.read_exact(&mut first)?;
    let mut last = vec![0; 4 * TAIL];
    file.seek(SeekFrom::End(-((4 * TAIL) as i64)))?;
    file.read_exact(&mut last)?;
    let first = first.strip_prefix(b"\xEF\xBB\xBF").unwrap_or(&first);
    let (first, last) = (String::from_utf8_lossy(first), String::from_utf8_lossy(&last));
    let head = first.char_indices().nth(HEAD).map_or(first.len(), |(at, _)| at);
    let tail = last.char_indices().rev().nth(TAIL - 1).map_or(0, |(at, _)| at);
    let shown = (head + last.len() - tail) as u64;
    let cut = format!("about {} bytes", bytes.saturating_sub(shown));
    Ok((format!("{}{}{}", &first[..head], marker(&cut, &format!("{bytes} bytes"), path), &last[tail..]), true))
}

/// The processes a command runs as, killed where the run is given up before
/// it ends: rule 6.
struct Tree {
    /// The shell's process id, which on Linux and macOS is its group's.
    id: Option<u32>,
    /// Whether the run has not ended yet.
    running: bool,
}

impl Tree {
    /// Kill every process of the command.
    fn kill(&self) {
        #[cfg(unix)]
        if let Some(id) = self.id.and_then(|id| i32::try_from(id).ok()).filter(|id| *id > 1) {
            // SAFETY: `kill` takes two integers and touches no memory. The
            // group is this run's own: its shell was started as the leader
            // of a new one, and is not reaped yet.
            unsafe {
                libc::kill(-id, libc::SIGKILL);
            }
        }
        #[cfg(windows)]
        if let Some(id) = self.id {
            use std::os::windows::process::CommandExt as _;
            /// No console window for `taskkill`.
            const CREATE_NO_WINDOW: u32 = 0x0800_0000;
            let _ = std::process::Command::new("taskkill").args(["/T", "/F", "/PID", &id.to_string()]).stdin(Stdio::null()).stdout(Stdio::null()).stderr(Stdio::null()).creation_flags(CREATE_NO_WINDOW).status();
        }
    }
}

impl Drop for Tree {
    /// A run that is dropped before it ended leaves nothing running.
    fn drop(&mut self) {
        if self.running {
            self.kill();
        }
    }
}

/// What one run came to.
struct Ran {
    /// Its exit status, where it exited: not where it was killed.
    exit: Option<i32>,
    /// Whether it ran out of time, and was killed.
    timed_out: bool,
    /// The directory it left the shell in, where that was recorded.
    directory: Option<PathBuf>,
    /// The exported environment it left, where that was recorded.
    env: Option<Env>,
    /// The file its output is in.
    output: PathBuf,
}

/// How every shell is run: in `directory`, with `env` and no other, nothing
/// to read, and both of its outputs to the one file `output` (rule 5).
fn configure(process: &mut tokio::process::Command, directory: &Path, env: &Env, output: &std::fs::File) -> std::io::Result<()> {
    process.current_dir(directory).env_clear().envs(env).stdin(Stdio::null()).stdout(output.try_clone()?).stderr(output.try_clone()?).kill_on_drop(true);
    Ok(())
}

/// The shell process that runs `command` in `directory`, with `env`,
/// recording into `state`. bash, or `sh` where there is no bash.
#[cfg(unix)]
async fn spawn(command: &str, state: &Path, directory: &Path, env: &Env, output: &std::fs::File) -> std::io::Result<tokio::process::Child> {
    let mut last = None;
    for (shell, wrapper) in [("bash", BASH), ("sh", SH)] {
        let mut process = tokio::process::Command::new(shell);
        process.arg("-c").arg(wrapper).arg(shell).arg(command).arg(state);
        configure(&mut process, directory, env, output)?;
        // A group of its own, so that everything it starts is killed with
        // it.
        process.process_group(0);
        match process.spawn() {
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => last = Some(error),
            spawned => return spawned,
        }
    }
    Err(last.unwrap_or_else(|| std::io::Error::from(std::io::ErrorKind::NotFound)))
}

/// The shell process that runs `command` in `directory`, with `env`,
/// recording into `state`: Windows PowerShell.
#[cfg(windows)]
async fn spawn(command: &str, state: &Path, directory: &Path, env: &Env, output: &std::fs::File) -> std::io::Result<tokio::process::Child> {
    use base64::Engine as _;
    tokio::fs::write(state.join("command"), command).await?;
    let literal = format!("'{}'", state.to_string_lossy().replace('\'', "''"));
    let wrapper = POWERSHELL.replace("{STATE}", &literal);
    // As `-EncodedCommand`, UTF-16 in base64, so that no character of the
    // wrapper is a quotation for the command line to undo.
    let utf16: Vec<u8> = wrapper.encode_utf16().flat_map(u16::to_le_bytes).collect();
    let encoded = base64::engine::general_purpose::STANDARD.encode(utf16);
    let mut process = tokio::process::Command::new("powershell.exe");
    process.args(["-NoLogo", "-NoProfile", "-NonInteractive", "-ExecutionPolicy", "Bypass", "-EncodedCommand", &encoded]);
    configure(&mut process, directory, env, output)?;
    process.spawn()
}

/// Run `command` in a fresh shell, in the directory `directory`, with the
/// environment `env` and no other, for `timeout` at most. Its files are made
/// in `folder`.
async fn run(command: &str, directory: &Path, env: &Env, timeout: Duration, folder: &Path) -> Result<Ran, String> {
    let failed = |what: &str, error: std::io::Error| format!("{what}: {error}.");
    let number = COUNT.fetch_add(1, Ordering::Relaxed);
    let state = folder.join(format!("state-{}-{number}", std::process::id()));
    tokio::fs::create_dir_all(&state).await.map_err(|error| failed("The folder for the command's files could not be made", error))?;
    let output = folder.join(format!("output-{}-{number}.txt", std::process::id()));
    // One file for both, so that what the command wrote is in the order it
    // wrote it. A file, and not a pipe: rule 5.
    let file = std::fs::File::create(&output).map_err(|error| failed("The file for the command's output could not be made", error))?;
    let spawned = spawn(command, &state, directory, env, &file).await;
    drop(file);
    let mut child = match spawned {
        Ok(child) => child,
        Err(error) => {
            let _ = tokio::fs::remove_dir_all(&state).await;
            let _ = tokio::fs::remove_file(&output).await;
            return Err(failed("The shell could not be started", error));
        }
    };
    let mut tree = Tree { id: child.id(), running: true };
    let (exit, timed_out) = match tokio::time::timeout(timeout, child.wait()).await {
        Ok(status) => (status.map_err(|error| failed("The command could not be waited for", error))?.code(), false),
        Err(_) => {
            tree.kill();
            let _ = child.start_kill();
            let _ = child.wait().await;
            (None, true)
        }
    };
    tree.running = false;
    // What the wrapper recorded. One that was killed recorded nothing, or
    // not to its end.
    let (mut left_in, mut left_with) = (None, None);
    if !timed_out {
        left_in = tokio::fs::read(state.join("cwd")).await.ok().map(|bytes| String::from_utf8_lossy(bytes.strip_prefix(b"\xEF\xBB\xBF").unwrap_or(&bytes)).trim_end_matches(['\r', '\n']).to_string()).map(PathBuf::from).filter(|directory| directory.is_absolute());
        left_with = tokio::fs::read(state.join("env")).await.ok().and_then(|bytes| recorded(&bytes));
    }
    let _ = tokio::fs::remove_dir_all(&state).await;
    Ok(Ran { exit, timed_out, directory: left_in, env: left_with, output })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn env(variables: &[(&str, &str)]) -> Env {
        variables.iter().map(|(name, value)| (name.to_string(), value.to_string())).collect()
    }

    #[test]
    fn a_long_output_keeps_its_two_ends() {
        assert_eq!(cut("short"), None);
        assert_eq!(cut(&"x".repeat(SHOWN)), None);
        let long = format!("{}{}{}", "a".repeat(HEAD), "m".repeat(5), "z".repeat(TAIL));
        assert_eq!(cut(&long), Some(("a".repeat(HEAD).as_str(), "z".repeat(TAIL).as_str())));
        // Characters of several bytes are never cut through.
        let wide = "é".repeat(SHOWN + 10);
        let (head, tail) = cut(&wide).expect("it is cut");
        assert_eq!((head.chars().count(), tail.chars().count()), (HEAD, TAIL));
    }

    #[test]
    fn an_output_of_any_size_is_answered_in_the_memory_of_what_is_shown() {
        let folder = std::env::temp_dir().join(format!("remote-computer-link-shown-{}", std::process::id()));
        std::fs::create_dir_all(&folder).expect("a folder");
        let path = folder.join("output");
        std::fs::write(&path, "all of it\n").expect("a file");
        assert_eq!(shown(&path).expect("read"), ("all of it\n".to_string(), false));
        // A little longer than is shown: the marker says how much was cut.
        let some = format!("{}{}{}", "a".repeat(HEAD), "m".repeat(7), "z".repeat(TAIL));
        std::fs::write(&path, &some).expect("a file");
        let (text, was_cut) = shown(&path).expect("read");
        assert!(was_cut && text.starts_with(&"a".repeat(HEAD)) && text.ends_with(&"z".repeat(TAIL)) && !text.contains("mmm"));
        assert!(text.contains("7 characters of the middle of the output are cut") && text.contains(&format!("{} characters in all", SHOWN + 7)), "{}", &text[HEAD..HEAD + 200]);
        // Far longer than is read whole.
        let long = format!("first\n{}last\n", "middle\n".repeat(100_000));
        std::fs::write(&path, &long).expect("a file");
        let (text, was_cut) = shown(&path).expect("read");
        assert!(was_cut && text.starts_with("first\nmiddle\n") && text.ends_with("middle\nlast\n"), "{}", text.len());
        assert!(text.contains(&format!("it is {} bytes in all", long.len())) && text.chars().count() < SHOWN + 400);
        std::fs::remove_dir_all(&folder).expect("removed");
    }

    #[test]
    fn the_environment_is_kept_as_its_difference() {
        let base = env(&[("PATH", "/bin"), ("HOME", "/root"), ("GONE", "x")]);
        let left = env(&[("PATH", "/bin:/work/bin"), ("HOME", "/root"), ("NEW", "a b\n\"c\"")]);
        let kept = difference(&base, &left);
        assert_eq!(kept, Kept { set: env(&[("PATH", "/bin:/work/bin"), ("NEW", "a b\n\"c\"")]), unset: ["GONE".to_string()].into() });
        assert_eq!(applied(&base, &kept), left);
        assert_eq!(difference(&base, &base), Kept::default());
    }

    #[test]
    fn the_recorded_environment_is_read() {
        assert_eq!(recorded(b"A=1\0B=x=y\nz\0EMPTY=\0=C:=C:\\x\0"), Some(env(&[("A", "1"), ("B", "x=y\nz"), ("EMPTY", "")])));
        assert_eq!(recorded(b"\xEF\xBB\xBFA=1\0"), Some(env(&[("A", "1")])));
        // One not written to its end is none.
        assert_eq!(recorded(b"A=1\0B=x"), None);
        assert_eq!(recorded(b""), None);
    }

    /// The tests that run the platform's shell itself.
    mod runs {
        use super::*;

        /// Shells of a test's own, in a folder of its own, and that folder
        /// with a `sub` in it.
        fn fresh(name: &str) -> (Shells, PathBuf) {
            let folder = std::env::temp_dir().join(format!("remote-computer-link-test-{}-{name}", std::process::id()));
            let _ = std::fs::remove_dir_all(&folder);
            std::fs::create_dir_all(folder.join("sub")).expect("a folder");
            let folder = folder.canonicalize().expect("the folder");
            // `canonicalize` on Windows says `\\?\C:\...`, which a shell
            // does not.
            let folder = PathBuf::from(folder.to_string_lossy().trim_start_matches(r"\\?\"));
            (Shells::new(folder.join(".files")), folder)
        }

        async fn go(shells: &Shells, user: &str, channel: u16, command: &str, seconds: u64) -> Shelled {
            match shells.run(user, channel, command, seconds, 60).await {
                Outcome::Shell(shelled) => shelled,
                other => panic!("{command}: {other:?}"),
            }
        }

        /// A command that changes directory, in this platform's shell.
        fn cd(directory: &Path) -> String {
            format!("cd '{}'", directory.display())
        }

        #[cfg(windows)]
        const SET: &str = "$env:LINK_TEST_KEPT = 'a b \"c\"'";
        #[cfg(unix)]
        const SET: &str = "export LINK_TEST_KEPT='a b \"c\"'";
        #[cfg(windows)]
        const SHOW: &str = "if ($env:LINK_TEST_KEPT) { $env:LINK_TEST_KEPT } else { 'none' }; (Get-Location).Path";
        #[cfg(unix)]
        const SHOW: &str = "echo \"${LINK_TEST_KEPT-none}\"; pwd -P";
        #[cfg(windows)]
        const SLEEP: &str = "Write-Output started; Start-Sleep 30; Write-Output unreached";
        #[cfg(unix)]
        const SLEEP: &str = "echo started; sleep 30; echo unreached";

        #[tokio::test]
        async fn a_channel_keeps_its_directory_and_environment_and_no_other_sees_them() {
            let (shells, folder) = fresh("kept");
            let sub = folder.join("sub");
            let shelled = go(&shells, "agent Fred", 1, &cd(&sub), 60).await;
            assert_eq!((shelled.exit_code, shelled.timed_out, shelled.directory.as_str()), (Some(0), false, sub.to_string_lossy().as_ref()), "{shelled:?}");
            let shelled = go(&shells, "agent Fred", 1, SET, 60).await;
            assert_eq!(shelled.exit_code, Some(0), "{shelled:?}");
            // The channel's next command has both.
            let shelled = go(&shells, "agent Fred", 1, SHOW, 60).await;
            assert_eq!(shelled.output.replace("\r\n", "\n"), format!("a b \"c\"\n{}\n", sub.display()));
            // Another channel of the user, and the same channel of another
            // user, have neither.
            let home = std::env::home_dir().expect("a home directory");
            for (user, channel) in [("agent Fred", 2), ("person Ann", 1)] {
                let shelled = go(&shells, user, channel, SHOW, 60).await;
                assert_eq!(shelled.output.replace("\r\n", "\n"), format!("none\n{}\n", home.display()), "{user} {channel}");
            }
            std::fs::remove_dir_all(&folder).expect("removed");
        }

        #[tokio::test]
        async fn a_failure_is_the_commands_and_its_output_is_in_order() {
            let (shells, folder) = fresh("failure");
            #[cfg(windows)]
            let command = "Write-Output out; cmd /c 'echo err 1>&2'; Write-Output again; cmd /c exit 3";
            #[cfg(unix)]
            let command = "echo out; echo err >&2; echo again; exit 3";
            let shelled = go(&shells, "u", 0, command, 60).await;
            assert_eq!((shelled.exit_code, shelled.output.replace("\r\n", "\n").replace(" \n", "\n")), (Some(3), "out\nerr\nagain\n".to_string()));
            // A command that is not one is an error of the shell's, answered
            // as output.
            let shelled = go(&shells, "u", 0, "this-command-does-not-exist-anywhere", 60).await;
            assert!(shelled.exit_code != Some(0) && !shelled.output.is_empty(), "{shelled:?}");
            std::fs::remove_dir_all(&folder).expect("removed");
        }

        #[tokio::test]
        async fn a_command_that_waits_too_long_for_its_channel_is_not_run() {
            let (shells, _folder) = fresh("lock");
            let shells = Arc::new(shells);
            let holding = tokio::spawn({
                let shells = shells.clone();
                async move { shells.run("u", 4, SLEEP, 3, 60).await }
            });
            tokio::time::sleep(Duration::from_millis(500)).await;
            match shells.run("u", 4, SHOW, 60, 1).await {
                Outcome::Error(why) => assert!(why.contains("channel 4") && why.contains("lock_timeout_seconds"), "{why}"),
                other => panic!("it ran: {other:?}"),
            }
            // Another user's channel 4 is free.
            go(&shells, "v", 4, SHOW, 60).await;
            let _ = holding.await;
        }

        #[tokio::test]
        async fn a_timeout_kills_the_command_and_keeps_what_was_kept() {
            let (shells, folder) = fresh("timeout");
            let sub = folder.join("sub");
            go(&shells, "u", 0, &cd(&sub), 60).await;
            let began = std::time::Instant::now();
            let shelled = go(&shells, "u", 0, &format!("{}; {SLEEP}", cd(&folder)), 2).await;
            assert!(began.elapsed() < Duration::from_secs(20), "{:?}", began.elapsed());
            assert_eq!((shelled.exit_code, shelled.timed_out), (None, true), "{shelled:?}");
            assert!(shelled.output.contains("started") && !shelled.output.contains("unreached"), "{shelled:?}");
            // The killed command's `cd` is not kept.
            assert_eq!(shelled.directory, sub.to_string_lossy());
            std::fs::remove_dir_all(&folder).ok();
        }

        #[tokio::test]
        async fn an_empty_command_is_refused() {
            let (shells, folder) = fresh("empty");
            assert!(matches!(shells.run("u", 0, "  \n", 60, 60).await, Outcome::Error(_)));
            std::fs::remove_dir_all(&folder).ok();
        }
    }
}

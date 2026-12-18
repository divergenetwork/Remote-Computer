//! Shell commands, run for the link's users: bash on Linux and macOS,
//! PowerShell on Windows.
//!
//! Each command runs once, in a shell of its own. What a shell would keep
//! from one command to the next, its directory and its environment, the
//! command carries in and its answer carries out (the protocol's rule 5);
//! the link keeps nothing between commands.
//!
//! The rules:
//!
//! 1. **Commands run beside each other**: nothing in the link orders them,
//!    or knows whose shell or channel one is.
//! 2. **A command starts in its directory**, or the home directory of the
//!    person running the link where it names none. A directory that is gone
//!    is the home directory, and the output says so.
//! 3. **A command starts with the link's own environment and its changes**:
//!    a variable with a value is set, and one with none is taken away.
//! 4. **Its answer is where it ended**: the directory it left (with every
//!    link followed), and its environment, as changes from the link's own
//!    (an `export` or `$env:NAME = ...` is a value, an `unset` or
//!    `Remove-Item env:NAME` is none). Nothing else is kept: a function, an
//!    alias, a variable that is not exported, a process left running.
//! 5. **The output is stdout and stderr together, in the order written**,
//!    through one file and not a pipe, so a process the command leaves
//!    running does not hold the call open. One longer than [`SHOWN`]
//!    characters keeps its first [`HEAD`] and its last [`TAIL`], with a line
//!    between saying how much was cut, and the whole of it is left in its
//!    file, which that line names; any other output file is removed once its
//!    answer is made.
//! 6. **A timeout kills everything the command started**, and not the shell
//!    alone: its process group on Linux and macOS, its process tree on
//!    Windows. Its answer is then the directory and environment it started
//!    with.
//! 7. **A command that fails is not the link's failure**: its output and
//!    exit code are the answer. The answer is an error only where the
//!    command could not be run at all.

use std::collections::BTreeMap;
use std::io::{Read as _, Seek as _, SeekFrom};
use std::path::{Path, PathBuf};
use std::process::Stdio;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::Duration;

use remote_computer_protocol::{Environment, Outcome, Shelled};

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
/// command left: `PSExecutionPolicyPreference` is set by the
/// `-ExecutionPolicy` the link starts it with.
#[cfg(windows)]
const VOLATILE: &[&str] = &["PSModulePath", "PSExecutionPolicyPreference"];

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

/// What every command starts from.
pub struct Shells {
    /// The link's own environment, which every command's changes are laid
    /// over and measured from.
    base: Env,
    /// Where a command runs that names no directory.
    home: PathBuf,
    /// Where the files of runs are made.
    folder: PathBuf,
}

impl Shells {
    /// What commands start from, with their files in `folder`.
    pub fn new(folder: PathBuf) -> Shells {
        let inherited = std::env::vars_os().filter_map(|(name, value)| Some((name.into_string().ok()?, value.into_string().ok()?)));
        let home = std::env::home_dir().filter(|home| home.is_dir()).or_else(|| std::env::current_dir().ok()).unwrap_or_else(|| PathBuf::from("/"));
        Shells { base: base_of(inherited), home, folder }
    }

    /// Run `command` once, in `directory`, with `environment`, for
    /// `timeout_seconds` at most (from 1 to an hour), and answer how it went.
    pub async fn run(&self, command: &str, timeout_seconds: u64, directory: Option<&str>, environment: &Environment) -> Outcome {
        match self.shell(command, timeout_seconds, directory, environment).await {
            Ok(shelled) => Outcome::Shell(shelled),
            Err(why) => Outcome::Error(why),
        }
    }

    /// [`Shells::run`], with its failure as a sentence.
    async fn shell(&self, command: &str, timeout_seconds: u64, directory: Option<&str>, environment: &Environment) -> Result<Shelled, String> {
        if command.trim().is_empty() {
            return Err("The command is empty, so nothing was run.".to_string());
        }
        let seconds = timeout_seconds.clamp(1, LONGEST);
        // Rule 2.
        let (before, gone) = match directory.map(PathBuf::from) {
            None => (self.home.clone(), None),
            Some(asked) if asked.is_absolute() && asked.is_dir() => (asked, None),
            Some(gone) => (self.home.clone(), Some(gone)),
        };
        // Rule 3.
        let started = applied(&self.base, environment);
        let ran = run(command, &before, &started, Duration::from_secs(seconds), &self.folder).await?;
        // Rules 4 and 6: what it left, or what it started with.
        let after = ran.directory.clone().unwrap_or_else(|| before.clone());
        let left = difference(&self.base, ran.env.as_ref().unwrap_or(&started));
        // Rule 5.
        let path = ran.output.clone();
        let read = tokio::task::spawn_blocking(move || shown(&path)).await.map_err(|error| error.to_string()).and_then(|shown| shown.map_err(|error| error.to_string()));
        let (mut output, was_cut) = match read {
            Ok(read) => read,
            Err(error) => {
                let _ = tokio::fs::remove_file(&ran.output).await;
                return Err(format!("The command ran, and its output could not be read: {error}."));
            }
        };
        if !was_cut {
            let _ = tokio::fs::remove_file(&ran.output).await;
        }
        if let Some(gone) = gone {
            if !output.is_empty() && !output.ends_with('\n') {
                output.push('\n');
            }
            output.push_str(&format!("[the working directory {} is gone, so the command ran in {}]\n", gone.display(), before.display()));
        }
        Ok(Shelled { output, exit_code: ran.exit, directory: after.to_string_lossy().into_owned(), environment: left, timed_out: ran.timed_out })
    }
}

/// Whether two variables' names are one: of any case on Windows, whose
/// names are.
fn same(one: &str, other: &str) -> bool {
    if cfg!(windows) { one.eq_ignore_ascii_case(other) } else { one == other }
}

/// The environment every command starts from, `inherited` being the link's
/// own: that, with [`FIXED`] laid over it.
fn base_of(inherited: impl Iterator<Item = (String, String)>) -> Env {
    let mut base: Env = inherited.collect();
    base.extend(FIXED.iter().map(|(name, value)| (name.to_string(), value.to_string())));
    base
}

/// The environment a command is run with: `base`, with `changes` laid over
/// it (rule 3).
fn applied(base: &Env, changes: &Environment) -> Env {
    let mut environment = base.clone();
    environment.retain(|name, _| !changes.keys().any(|changed| same(changed, name)));
    environment.extend(changes.iter().filter_map(|(name, value)| Some((name.clone(), value.clone()?))));
    environment
}

/// The environment a command left, `recorded`, as changes from `base`
/// (rule 4). What the shell sets for itself is no part of it.
fn difference(base: &Env, recorded: &Env) -> Environment {
    let kept = |name: &str| !VOLATILE.iter().any(|volatile| same(volatile, name));
    let in_base = |name: &str| base.iter().find(|(had, _)| same(had, name)).map(|(_, value)| value);
    let set = recorded.iter().filter(|(name, value)| kept(name) && in_base(name) != Some(*value)).map(|(name, value)| (name.clone(), Some(value.clone())));
    let unset = base.keys().filter(|name| kept(name) && !recorded.keys().any(|left| same(left, name))).map(|name| (name.clone(), None));
    set.chain(unset).collect()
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
        let folder = std::env::temp_dir().join(format!("diverge-remote-computer-link-shown-{}", std::process::id()));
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
    fn the_environment_is_its_changes_from_the_links() {
        let base = env(&[("PATH", "/bin"), ("HOME", "/root"), ("GONE", "x")]);
        let left = env(&[("PATH", "/bin:/work/bin"), ("HOME", "/root"), ("NEW", "a b\n\"c\"")]);
        let changes = difference(&base, &left);
        assert_eq!(changes, Environment::from([("PATH".into(), Some("/bin:/work/bin".into())), ("NEW".into(), Some("a b\n\"c\"".into())), ("GONE".into(), None)]));
        assert_eq!(applied(&base, &changes), left);
        assert_eq!(difference(&base, &base), Environment::new());
        // A change to one the link has not, taken away, is nothing.
        assert_eq!(applied(&base, &Environment::from([("NEVER".into(), None)])), base);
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
            let folder = std::env::temp_dir().join(format!("diverge-remote-computer-link-test-{}-{name}", std::process::id()));
            let _ = std::fs::remove_dir_all(&folder);
            std::fs::create_dir_all(folder.join("sub")).expect("a folder");
            let folder = folder.canonicalize().expect("the folder");
            // `canonicalize` on Windows says `\\?\C:\...`, which a shell
            // does not.
            let folder = PathBuf::from(folder.to_string_lossy().trim_start_matches(r"\\?\"));
            (Shells::new(folder.join(".files")), folder)
        }

        async fn go(shells: &Shells, command: &str, seconds: u64, directory: Option<&str>, environment: &Environment) -> Shelled {
            match shells.run(command, seconds, directory, environment).await {
                Outcome::Shell(shelled) => shelled,
                other => panic!("{command}: {other:?}"),
            }
        }

        /// A command that changes directory, in this platform's shell.
        fn cd(directory: &Path) -> String {
            format!("cd '{}'", directory.display())
        }

        /// What a shell says, with Windows' line ends as Linux's.
        fn lines(output: &str) -> String {
            output.replace("\r\n", "\n")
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
        async fn a_command_answers_where_it_ended_and_the_next_starts_there() {
            let (shells, folder) = fresh("carried");
            let sub = folder.join("sub");
            let first = go(&shells, &format!("{}; {SET}", cd(&sub)), 60, None, &Environment::new()).await;
            assert_eq!((first.exit_code, first.timed_out, first.directory.as_str()), (Some(0), false, sub.to_string_lossy().as_ref()), "{first:?}");
            assert_eq!(first.environment.get("LINK_TEST_KEPT"), Some(&Some("a b \"c\"".to_string())), "{:?}", first.environment);
            // Fed into the next command, they are where it starts.
            let next = go(&shells, SHOW, 60, Some(&first.directory), &first.environment).await;
            assert_eq!(lines(&next.output), format!("a b \"c\"\n{}\n", sub.display()));
            assert_eq!((next.directory.as_str(), &next.environment), (first.directory.as_str(), &first.environment));
            // A command carrying neither starts at home, with the link's own.
            let home = std::env::home_dir().expect("a home directory");
            let fresh = go(&shells, SHOW, 60, None, &Environment::new()).await;
            assert_eq!(lines(&fresh.output), format!("none\n{}\n", home.display()));
            assert_eq!(fresh.environment, Environment::new(), "a command that changes nothing answers no changes");
            std::fs::remove_dir_all(&folder).expect("removed");
        }

        #[tokio::test]
        async fn a_variable_taken_away_is_gone_in_the_next_command() {
            let (shells, folder) = fresh("removed");
            let carried = Environment::from([("LINK_TEST_KEPT".to_string(), Some("here".to_string()))]);
            let shown = go(&shells, SHOW, 60, Some(&folder.to_string_lossy()), &carried).await;
            assert!(lines(&shown.output).starts_with("here\n"), "{shown:?}");
            let taken = Environment::from([("LINK_TEST_KEPT".to_string(), None)]);
            let shown = go(&shells, SHOW, 60, Some(&folder.to_string_lossy()), &taken).await;
            assert!(lines(&shown.output).starts_with("none\n"), "{shown:?}");
            // A variable of the link's own, taken away, is answered taken.
            let taken = Environment::from([("GIT_PAGER".to_string(), None)]);
            let shown = go(&shells, "echo ok", 60, None, &taken).await;
            assert_eq!(shown.environment, taken);
            std::fs::remove_dir_all(&folder).expect("removed");
        }

        #[tokio::test]
        async fn a_failure_is_the_commands_and_its_output_is_in_order() {
            let (shells, folder) = fresh("failure");
            #[cfg(windows)]
            let command = "Write-Output out; cmd /c 'echo err 1>&2'; Write-Output again; cmd /c exit 3";
            #[cfg(unix)]
            let command = "echo out; echo err >&2; echo again; exit 3";
            let shelled = go(&shells, command, 60, None, &Environment::new()).await;
            assert_eq!((shelled.exit_code, lines(&shelled.output).replace(" \n", "\n")), (Some(3), "out\nerr\nagain\n".to_string()));
            // A command that is not one is an error of the shell's, answered
            // as output.
            let shelled = go(&shells, "this-command-does-not-exist-anywhere", 60, None, &Environment::new()).await;
            assert!(shelled.exit_code != Some(0) && !shelled.output.is_empty(), "{shelled:?}");
            std::fs::remove_dir_all(&folder).expect("removed");
        }

        #[tokio::test]
        async fn a_killed_command_answers_what_it_started_with() {
            let (shells, folder) = fresh("timeout");
            let sub = folder.join("sub");
            let carried = Environment::from([("LINK_TEST_KEPT".to_string(), Some("before".to_string()))]);
            let began = std::time::Instant::now();
            let shelled = go(&shells, &format!("{}; {SET}; {SLEEP}", cd(&folder)), 2, Some(&sub.to_string_lossy()), &carried).await;
            assert!(began.elapsed() < Duration::from_secs(20), "{:?}", began.elapsed());
            assert_eq!((shelled.exit_code, shelled.timed_out), (None, true), "{shelled:?}");
            assert!(shelled.output.contains("started") && !shelled.output.contains("unreached"), "{shelled:?}");
            // Neither its `cd` nor its variable is answered.
            assert_eq!((shelled.directory.as_str(), &shelled.environment), (sub.to_string_lossy().as_ref(), &carried));
            std::fs::remove_dir_all(&folder).ok();
        }

        #[tokio::test]
        async fn a_gone_directory_is_home_and_said() {
            let (shells, folder) = fresh("gone");
            let gone = folder.join("gone");
            let home = std::env::home_dir().expect("a home directory");
            let shelled = go(&shells, SHOW, 60, Some(&gone.to_string_lossy()), &Environment::new()).await;
            assert_eq!(shelled.directory, home.to_string_lossy());
            assert!(shelled.output.contains("is gone, so the command ran in") && shelled.output.contains(&*gone.to_string_lossy()), "{shelled:?}");
            std::fs::remove_dir_all(&folder).ok();
        }

        #[tokio::test]
        async fn no_output_file_is_left_but_a_cut_ones() {
            let (shells, folder) = fresh("files");
            go(&shells, SHOW, 60, None, &Environment::new()).await;
            #[cfg(windows)]
            let long = "1..20000 | ForEach-Object { 'line ' + $_ }";
            #[cfg(unix)]
            let long = "seq 1 20000 | sed 's/^/line /'";
            let cut = go(&shells, long, 60, None, &Environment::new()).await;
            assert!(cut.output.contains("of the middle of the output are cut"), "{}", cut.output.len());
            let left: Vec<_> = std::fs::read_dir(folder.join(".files")).expect("the files").filter_map(Result::ok).map(|entry| entry.file_name()).collect();
            assert_eq!(left.len(), 1, "only the cut output is left: {left:?}");
            assert!(cut.output.contains(&*left[0].to_string_lossy()));
            std::fs::remove_dir_all(&folder).ok();
        }

        #[tokio::test]
        async fn an_empty_command_is_refused() {
            let (shells, folder) = fresh("empty");
            assert!(matches!(shells.run("  \n", 60, None, &Environment::new()).await, Outcome::Error(_)));
            std::fs::remove_dir_all(&folder).ok();
        }
    }
}

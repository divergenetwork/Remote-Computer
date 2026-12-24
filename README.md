# Remote-Computer

**Agents and people use real computers, by shell and by screen**, as a
tool for [Diverge](https://github.com/divergenetwork/Diverge).

Run a small program, the link, on a computer, and the agents allowed to
use it, this civilization's and those accounts hold, get its shell and its screen: commands, screenshots,
the mouse and the keyboard. The computer needs no open port: the link
dials out.

| folder | what it is |
|---|---|
| [`Remote-Computer`](Remote-Computer) | the tool agents use the computers with |
| [`Remote-Computer-Admin`](Remote-Computer-Admin) | the tool that links computers, and says who may use which |
| [`Remote-Computer-Link`](Remote-Computer-Link) | the program run on a computer, released for Windows, macOS and Linux |
| [`Remote-Computer-Protocol`](Remote-Computer-Protocol) | what the tool and the link say to each other |

## Setting up the link

The link is the program a computer runs to be used through Remote-Computer. It needs the computer's
address and key, which Remote-Computer-Admin's `add_computer` answers, and which Remote-Computer's
request for the computer's link repeats. Whoever has the key can link a computer in this one's place:
keep it where only you can read it.

The link prints everything its users do, as they do it. It does what it is asked without asking you.
Stopping it ends their access.

### 1. Install it

The link is one program, `diverge-remote-computer-link`, released for each system:

| system | download |
|---|---|
| Windows, x86-64 | [diverge-remote-computer-link-windows-x86_64.zip](https://github.com/divergenetwork/Remote-Computer/releases/download/link-v1.0.0/diverge-remote-computer-link-windows-x86_64.zip) |
| Windows, ARM | [diverge-remote-computer-link-windows-aarch64.zip](https://github.com/divergenetwork/Remote-Computer/releases/download/link-v1.0.0/diverge-remote-computer-link-windows-aarch64.zip) |
| macOS, Apple silicon | [diverge-remote-computer-link-macos-aarch64.tar.gz](https://github.com/divergenetwork/Remote-Computer/releases/download/link-v1.0.0/diverge-remote-computer-link-macos-aarch64.tar.gz) |
| macOS, Intel | [diverge-remote-computer-link-macos-x86_64.tar.gz](https://github.com/divergenetwork/Remote-Computer/releases/download/link-v1.0.0/diverge-remote-computer-link-macos-x86_64.tar.gz) |
| Linux, x86-64 | [diverge-remote-computer-link-linux-x86_64.tar.gz](https://github.com/divergenetwork/Remote-Computer/releases/download/link-v1.0.0/diverge-remote-computer-link-linux-x86_64.tar.gz) |
| Linux, ARM | [diverge-remote-computer-link-linux-aarch64.tar.gz](https://github.com/divergenetwork/Remote-Computer/releases/download/link-v1.0.0/diverge-remote-computer-link-linux-aarch64.tar.gz) |

These are link 1.0.0, the one the current Remote-Computer hands out. An older Remote-Computer hands out
the link made for it, in the downloads its `add_computer` and its requests give: use those. Each archive
has a checksum beside it, at the same address with `.sha256` added.

**Windows**, in PowerShell, as yourself (on ARM, `aarch64` in place of `x86_64`):

```powershell
$dir = "$env:LOCALAPPDATA\Remote-Computer"
New-Item -ItemType Directory -Force $dir | Out-Null
Invoke-WebRequest -Uri 'https://github.com/divergenetwork/Remote-Computer/releases/download/link-v1.0.0/diverge-remote-computer-link-windows-x86_64.zip' -OutFile "$dir\link.zip"
Expand-Archive "$dir\link.zip" -DestinationPath $dir -Force
Remove-Item "$dir\link.zip"
```

The program is then `$env:LOCALAPPDATA\Remote-Computer\diverge-remote-computer-link.exe`.

**macOS and Linux**, as yourself, with the system and architecture from the table in place, as
`macos-aarch64` or `linux-x86_64`:

```bash
mkdir -p ~/.local/bin
curl -fsSL 'https://github.com/divergenetwork/Remote-Computer/releases/download/link-v1.0.0/diverge-remote-computer-link-<system>-<architecture>.tar.gz' | tar -xz -C ~/.local/bin
xattr -d com.apple.quarantine ~/.local/bin/diverge-remote-computer-link 2>/dev/null   # macOS only
```

The program is then `~/.local/bin/diverge-remote-computer-link`.

### 2. Try it by hand

```bash
~/.local/bin/diverge-remote-computer-link --url <address> --key <key>
```

On Windows: `& "$env:LOCALAPPDATA\Remote-Computer\diverge-remote-computer-link.exe" --url <address> --key <key>`.
It connects, says so, and stays connected until you stop it with Ctrl+C. If it says its key was refused,
the key is wrong or the computer was removed.

### 3. Start it with the computer

Every way below runs the link as you, in your own session, once you log in: a program that runs before
anyone logs in, or as another user, cannot see or work your screen. The shell works either way.

The address and the key go in a file only you can read, never on the command line, where other users of
the computer could see them.

#### Windows: a task at log on

A Windows service runs where it cannot see the desktop, so the link runs as a scheduled task when you log
on. In PowerShell, as yourself, with the link installed as in step 1:

```powershell
$dir = "$env:LOCALAPPDATA\Remote-Computer"
[Environment]::SetEnvironmentVariable('REMOTE_COMPUTER_URL', '<address>', 'User')
[Environment]::SetEnvironmentVariable('REMOTE_COMPUTER_KEY', '<key>', 'User')
$action = New-ScheduledTaskAction -Execute "$dir\diverge-remote-computer-link.exe"
$trigger = New-ScheduledTaskTrigger -AtLogOn -User $env:USERNAME
$settings = New-ScheduledTaskSettingsSet -ExecutionTimeLimit ([TimeSpan]::Zero) -RestartCount 999 -RestartInterval (New-TimeSpan -Minutes 1) -AllowStartIfOnBatteries -DontStopIfGoingOnBatteries
Register-ScheduledTask -TaskName 'Remote-Computer link' -Action $action -Trigger $trigger -Settings $settings
Start-ScheduledTask -TaskName 'Remote-Computer link'
```

The link's window opens at every log on and shows what its users do. Closing it ends their access until
you log on again, or run `Start-ScheduledTask -TaskName 'Remote-Computer link'`.

To remove it: `Unregister-ScheduledTask -TaskName 'Remote-Computer link' -Confirm:$false`.

#### macOS: a LaunchAgent

With the link installed as in step 1:

```bash
mkdir -p ~/Library/LaunchAgents ~/Library/Logs
```

Write `~/Library/LaunchAgents/network.diverge.remote-computer-link.plist`, with your user name, address
and key in place:

```xml
<?xml version="1.0" encoding="UTF-8"?>
<!DOCTYPE plist PUBLIC "-//Apple//DTD PLIST 1.0//EN" "http://www.apple.com/DTDs/PropertyList-1.0.dtd">
<plist version="1.0">
<dict>
  <key>Label</key><string>network.diverge.remote-computer-link</string>
  <key>ProgramArguments</key><array><string>/Users/<you>/.local/bin/diverge-remote-computer-link</string></array>
  <key>EnvironmentVariables</key>
  <dict>
    <key>REMOTE_COMPUTER_URL</key><string><address></string>
    <key>REMOTE_COMPUTER_KEY</key><string><key></string>
  </dict>
  <key>RunAtLoad</key><true/>
  <key>KeepAlive</key><dict><key>SuccessfulExit</key><false/></dict>
  <key>ThrottleInterval</key><integer>60</integer>
  <key>StandardOutPath</key><string>/Users/<you>/Library/Logs/diverge-remote-computer-link.log</string>
  <key>StandardErrorPath</key><string>/Users/<you>/Library/Logs/diverge-remote-computer-link.log</string>
</dict>
</plist>
```

```bash
chmod 600 ~/Library/LaunchAgents/network.diverge.remote-computer-link.plist
launchctl bootstrap gui/$(id -u) ~/Library/LaunchAgents/network.diverge.remote-computer-link.plist
```

Then, in System Settings, Privacy & Security, allow `diverge-remote-computer-link` under both Screen Recording and
Accessibility (add it with + from `~/.local/bin` if it is not listed), and restart it:
`launchctl kickstart -k gui/$(id -u)/network.diverge.remote-computer-link`. Without both, the shell works
and the screen does not. What it does is in `~/Library/Logs/diverge-remote-computer-link.log`.

To remove it: `launchctl bootout gui/$(id -u)/network.diverge.remote-computer-link`, and delete the file.

#### Linux

With the link installed as in step 1, put the address and key in place, as yourself:

```bash
mkdir -p ~/.config/remote-computer
printf 'REMOTE_COMPUTER_URL=%s\nREMOTE_COMPUTER_KEY=%s\n' '<address>' '<key>' > ~/.config/remote-computer/link.env
chmod 600 ~/.config/remote-computer/link.env
```

The link needs glibc 2.39 or newer (Ubuntu 24.04 and later), with PipeWire and D-Bus, which every desktop
has. On X11 the screen works as it is. On GNOME's or KDE's Wayland, the first time the screen is used the
desktop asks, on the computer's own screen, to allow remote control and screen sharing: approve it once,
and it is remembered. On any other Wayland desktop only the shell works.

##### systemd

Write `~/.config/systemd/user/diverge-remote-computer-link.service`:

```ini
[Unit]
Description=Remote-Computer link
PartOf=graphical-session.target
After=graphical-session.target

[Service]
EnvironmentFile=%h/.config/remote-computer/link.env
ExecStart=%h/.local/bin/diverge-remote-computer-link
Restart=on-failure
RestartSec=10
# 1 is a refused key: starting again would be refused again.
RestartPreventExitStatus=1

[Install]
WantedBy=graphical-session.target
```

```bash
systemctl --user daemon-reload
systemctl --user enable --now diverge-remote-computer-link
journalctl --user -u diverge-remote-computer-link -f     # what it does
```

It starts with your desktop session. For a computer with no desktop, whose shell alone is used, start it
with the computer instead: put `WantedBy=default.target` in place of `graphical-session.target`, leave out
`PartOf` and `After`, and run `sudo loginctl enable-linger $USER`.

To remove it: `systemctl --user disable --now diverge-remote-computer-link`, and delete the file.

##### OpenRC

OpenRC starts services as root, before anyone logs in, so this one runs as you and reaches your screen on
X11 through `DISPLAY`. On Wayland, use your desktop's autostart (below) instead. Write
`/etc/init.d/diverge-remote-computer-link`, with your user name in place:

```sh
#!/sbin/openrc-run
description="Remote-Computer link"
command="/home/<you>/.local/bin/diverge-remote-computer-link"
command_user="<you>"
command_background=true
pidfile="/run/${RC_SVCNAME}.pid"
output_log="/var/log/${RC_SVCNAME}.log"
error_log="/var/log/${RC_SVCNAME}.log"

depend() {
    need net
    after display-manager
}

start_pre() {
    set -a
    . /home/<you>/.config/remote-computer/link.env
    set +a
    export HOME=/home/<you> DISPLAY="${DISPLAY:-:0}" XAUTHORITY="${XAUTHORITY:-/home/<you>/.Xauthority}"
}
```

```bash
sudo chmod 755 /etc/init.d/diverge-remote-computer-link
sudo rc-update add diverge-remote-computer-link default
sudo rc-service diverge-remote-computer-link start
```

What it does is in `/var/log/diverge-remote-computer-link.log`. To remove it:
`sudo rc-update del diverge-remote-computer-link default`, stop it, and delete the file.

##### Any desktop: autostart

Every desktop that follows the XDG autostart standard starts the link when you log in, Wayland included.
Write `~/.config/autostart/diverge-remote-computer-link.desktop`:

```ini
[Desktop Entry]
Type=Application
Name=Remote-Computer link
Exec=sh -c 'set -a; . "$HOME/.config/remote-computer/link.env"; exec "$HOME/.local/bin/diverge-remote-computer-link"'
X-GNOME-Autostart-enabled=true
```

To remove it, delete the file.

## Releasing

Three workflows, each run by hand from Actions:

| workflow | releases | tagged |
|---|---|---|
| `release-remote-computer-admin` | the image `diverge/remote-computer-admin` | its `Cargo.toml` version, and `latest` |
| `release-remote-computer` | the image `diverge/remote-computer` | its `Cargo.toml` version, and `latest` |
| `release-link` | the link's six archives, as a GitHub release | `link-v` and `Remote-Computer-Link/Cargo.toml`'s version |

The two images name each other, so they go in this order:

1. **Remote-Computer-Admin.** It finds Remote-Computer by the registry tag of its own version, so
   the two are always released as one version: `version` is the same in
   `Remote-Computer-Admin/Cargo.toml` and `Remote-Computer/Cargo.toml`, and a test fails where it is
   not. It hands out the link named by `link!()` in `Remote-Computer-Protocol/src/lib.rs`, which is
   the link's version.
2. **Remote-Computer**, once the admin's digest is written in `ADMIN_DIGEST`
   (`Remote-Computer/src/trust.rs`): it takes administration from that image alone.
3. **The link**, whenever it is ready. The admin points at `link-v<version>` and never at `latest`,
   so a link release changes nothing for an admin already out. A new link reaches users with a new
   release of the admin that names it, and so a new Remote-Computer trusting that admin.

## License

[MIT](LICENSE), © Objective Artificial Intelligence, Inc.

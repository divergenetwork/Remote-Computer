---
{
  "type": "tool",
  "name": "remote-computer",
  "description": "Agents and accounts use real computers, by shell and by screen, through a small program run on each.",
  "schema": {
    "$schema": "https://json-schema.org/draft/2020-12/schema",
    "title": "Arguments",
    "description": "Remote-Computer takes no arguments: `{}`. Any member is refused.",
    "type": "object",
    "additionalProperties": false
  },
  "memory": 268435456,
  "disk": 268435456,
  "mode": "lazy",
  "scope": "template",
  "api": true
}
---
# Remote-Computer

Your agents, and the people you allow, use real computers: they run commands in a shell, take
screenshots, and work the mouse and the keyboard. A small program, the link, runs on each computer
and dials out to Remote-Computer, so the computer needs no open port.

Remote-Computer-Admin is its other half: it adds computers and says who may use each. Use the same
version of both.

## Before you start

- A provider that offers `expose`. Remote-Computer's API is published there at a public URL, and every
  link connects to it.
- An agent to give Remote-Computer-Admin to, or your own account, to add computers and allow users
  (see Remote-Computer-Admin).

## Setting it up

1. Read the digest of the version you want:

   ```bash
   curl -s https://registry.diverge.network/namespaces/diverge/repositories/remote-computer/tags/1.0.0
   # {"name":"1.0.0","digest":"sha256:…",…}
   ```

2. Make its template, exposing its API on your provider. It takes no arguments.

   ```bash
   diverge run tools templates create '{
     "image": {"digest": "<digest>", "references": [{"registry": "registry.diverge.network", "name": "diverge/remote-computer"}]},
     "extra_memory": 0, "extra_disk": 0,
     "arguments": {},
     "expose": [{"door": "api", "provider": {"issuer": "<provider issuer>", "subject": "<provider subject>"}}]
   }'
   # {"created":"<template id>"}
   ```

3. Give it to each agent that is to use computers:

   ```bash
   diverge run agents edit '{"agent":{"name":"<agent>"},"patch":[{"op":"add","path":"/tools/<template id>","value":{}}]}'
   ```

Every agent that has it shares one Remote-Computer, with the same computers.

**Accounts** use it too. An account whose roles grant `connect` over tools reaching Remote-Computer
(for example `{"tools":{"actions":["connect"],"within":"any"}}`) can call its tools with
`diverge run tools connect call-tool`. Administrators always can.

## Linking a computer

Remote-Computer-Admin's `add_computer` answers everything for this: the computer's key, shown once,
and the download for each system. On the computer:

1. Download the link for its system and unpack it.
2. Start it, and keep it running for as long as the computer is to be used:

   ```bash
   remote-computer-link --url <address> --key <key>
   ```

   On Windows, `.emote-computer-link.exe`. The variables `REMOTE_COMPUTER_URL` and
   `REMOTE_COMPUTER_KEY` work in place of the flags.

The link prints everything its users do, as they do it. It does what it is asked without asking you:
closing it ends their access.

- **Windows**: nothing more.
- **macOS**: the system asks to allow Screen Recording and Accessibility for the terminal the link runs
  in. Allow both, or the screen does not work. A link downloaded through a browser may be blocked until
  you allow it in System Settings, Privacy & Security.
- **Linux on X11**: nothing more.
- **Linux on Wayland**, GNOME or KDE: the first time the screen is used, the desktop asks on the
  computer's own screen to allow remote control and screen sharing. The link prints that it is waiting,
  and waits five minutes. Approve it once; it is remembered.
- **Other Wayland desktops**: only the shell works. The link says so as it starts.
- **Linux** needs glibc 2.39 or newer (Ubuntu 24.04 and later), with PipeWire and D-Bus.

## Using it

An agent that has Remote-Computer gains these tools:

- `list_computers`: the computers it may use, whether each is online, its system, and who is using its
  screen.
- `shell`: runs a command (bash on Linux and macOS, PowerShell on Windows). The directory and the
  variables it sets carry over to that agent's next command in the same channel. Many users can use a
  computer's shell at once, each in their own channels.
- `acquire_use_computer_lock` and `release_use_computer_lock`: take and give back a computer's screen,
  mouse and keyboard, which one user has at a time.
- `use_computer`: screenshots, zooms, clicks, typing, keys and scrolling, as Claude's computer-use tool
  has them, for the user holding the lock.

A lock lasts 10 minutes, counted again from the end of each `use_computer`. A lock not used for that
long goes to the next user waiting.

Nobody may use a new computer until Remote-Computer-Admin allows them.

## What it is allowed to do

- **Read its own record**: the agents that have it, and the address its API is published at.
- **List the roles and the accounts**, to know which accounts may use it.
- **Read the agents that have it**, for their tags, which its rules can name.
- **Take orders from one Remote-Computer-Admin only**: the release it was made with. Any other tool
  calling its API is refused.

The people and agents you allow have the computer's shell and screen as fully as whoever runs the link.
Allow only those you would let sit at it.

## What it keeps

The computers, who may use each, and each user's shell directories and variables, for as long as
Remote-Computer's template exists. A computer's key is never kept: lose it, and remove the computer and
add it again. Who holds a screen is forgotten when Remote-Computer stops.

## If it does not work

- **`add_computer` says Remote-Computer's API is not exposed**: its template has no `expose`. Make it
  again as in step 2, and give the new one to your agents in place of the old.
- **The link says its key was refused**: the key is wrong, or the computer was removed. Check the key,
  or add the computer again.
- **A computer shows as offline**: its link is not running, or cannot reach the address. Start it again.
- **`use_computer` is refused**: another user holds the lock. It says who, and for how long.
- **A user cannot see a computer**: no rule allows them, or a forbid rule names them. Check with
  Remote-Computer-Admin's `list_computers`.

## Source

https://github.com/divergenetwork/Remote-Computer

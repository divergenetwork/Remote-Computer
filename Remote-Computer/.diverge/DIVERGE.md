---
{
  "type": "tool",
  "name": "remote-computer",
  "description": "Agents and accounts use real computers, by shell and by screen, through a small program run on each.",
  "schema": {
    "$schema": "https://json-schema.org/draft/2020-12/schema",
    "title": "Arguments",
    "description": "Whom Remote-Computer asks to start a computer's link, while it is not\nrunning.",
    "type": "object",
    "properties": {
      "requests": {
        "description": "Whom Remote-Computer asks to start a computer's link while it is\nnot running: the request holds the address and the computer's key,\nwhich let whoever has them link a computer in that one's place.\nWith every list empty, nobody is asked.",
        "$ref": "#/$defs/Requests"
      }
    },
    "additionalProperties": false,
    "required": [
      "requests"
    ],
    "examples": [
      {
        "requests": {
          "accounts": {
            "identities": [
              {
                "issuer": "https://identity.diverge.network",
                "subject": "ronald.admin"
              }
            ],
            "tags": []
          },
          "agents": {
            "instances": [],
            "tags": []
          },
          "tools": {
            "instances": [],
            "tags": []
          }
        }
      }
    ],
    "$defs": {
      "Requests": {
        "description": "Some accounts, agents and tools. Every member is required.",
        "type": "object",
        "properties": {
          "accounts": {
            "description": "The accounts: people, and programs that act as one.",
            "$ref": "#/$defs/Accounts"
          },
          "agents": {
            "description": "The agents.",
            "$ref": "#/$defs/Agents"
          },
          "tools": {
            "description": "The tools.",
            "$ref": "#/$defs/Tools"
          }
        },
        "additionalProperties": false,
        "required": [
          "accounts",
          "agents",
          "tools"
        ]
      },
      "Accounts": {
        "description": "Some accounts. Both lists are required, and may be empty.",
        "type": "object",
        "properties": {
          "identities": {
            "description": "These accounts.",
            "type": "array",
            "items": {
              "$ref": "#/$defs/Peer"
            }
          },
          "tags": {
            "description": "The accounts that carry any one of these tags.",
            "type": "array",
            "items": {
              "type": "string"
            }
          }
        },
        "additionalProperties": false,
        "required": [
          "identities",
          "tags"
        ]
      },
      "Peer": {
        "description": "The identity the other end's token established: its issuer and its\nsubject, as its [`Authenticator`](super::Authenticator) verified\nthem.\n\nThe one identity of every party: a civilization's account, a provider a\ncivilization is connected to, a civilization a provider serves. On the wire, as\nJSON, `{\"issuer\": …, \"subject\": …}`.",
        "type": "object",
        "properties": {
          "issuer": {
            "description": "The token's `iss`.",
            "type": "string"
          },
          "subject": {
            "description": "The token's `sub`.",
            "type": "string"
          }
        },
        "required": [
          "issuer",
          "subject"
        ]
      },
      "Agents": {
        "description": "Some agents. Both lists are required, and may be empty.",
        "type": "object",
        "properties": {
          "instances": {
            "description": "These agents.",
            "type": "array",
            "items": {
              "$ref": "#/$defs/ExactAgent"
            }
          },
          "tags": {
            "description": "The agents that carry any one of these tags.",
            "type": "array",
            "items": {
              "type": "string"
            }
          }
        },
        "additionalProperties": false,
        "required": [
          "instances",
          "tags"
        ]
      },
      "ExactAgent": {
        "description": "One agent, by the template it was made from and its number among\nevery agent the civilization ever made from that template. The pair is\ngiven to nothing else ever, so one that is deleted is named by\nnothing after. No other member decodes.",
        "type": "object",
        "properties": {
          "template": {
            "description": "The template the agent was made from, by id.",
            "type": "string"
          },
          "index": {
            "description": "The agent's number among all agents the civilization ever made\nfrom that template.",
            "type": "integer",
            "format": "uint64",
            "minimum": 0
          }
        },
        "additionalProperties": false,
        "required": [
          "template",
          "index"
        ]
      },
      "Tools": {
        "description": "Some tools. Both lists are required, and may be empty.",
        "type": "object",
        "properties": {
          "instances": {
            "description": "These tools.",
            "type": "array",
            "items": {
              "$ref": "#/$defs/Tool"
            }
          },
          "tags": {
            "description": "The tools that carry any one of these tags.",
            "type": "array",
            "items": {
              "type": "string"
            }
          }
        },
        "additionalProperties": false,
        "required": [
          "instances",
          "tags"
        ]
      },
      "Tool": {
        "description": "One tool.",
        "type": "object",
        "properties": {
          "template": {
            "description": "Its tool template, by id.",
            "type": "string"
          },
          "owner": {
            "description": "The agent whose own it is. Absent for a shared tool, which is no\none agent's.",
            "anyOf": [
              {
                "$ref": "#/$defs/ExactAgent"
              },
              {
                "type": "null"
              }
            ]
          }
        },
        "additionalProperties": false,
        "required": [
          "template"
        ]
      }
    }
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
version of both: this one takes orders from no other.

## Before you start

- A provider that offers `expose`. Remote-Computer's API is published there at a public URL, and every
  link connects to it.
- An agent to give Remote-Computer-Admin to, to add computers and allow users (see
  Remote-Computer-Admin).

## Setting it up

Make a tool template, and attach it to each agent that is to use computers, or list it in the `tools` of
an agent template:

```json
{
  "image": {"digest": "sha256:<this image's digest>",
            "references": [{"registry": "registry.diverge.network", "name": "diverge/remote-computer"}]},
  "extra_memory": 0,
  "extra_disk": 0,
  "arguments": {"requests": {"accounts": {"identities": [{"issuer": "<your issuer>", "subject": "<your subject>"}],
                                          "tags": []},
                             "agents": {"instances": [], "tags": []},
                             "tools": {"instances": [], "tags": []}}},
  "expose": [{"door": "api", "provider": {"issuer": "<provider issuer>", "subject": "<provider subject>"}}],
  "authorizer": "admin"
}
```

Every agent that has it shares one Remote-Computer, with the same computers.

**`requests`** is the one argument, and it is required: who is asked to start a computer's link while it is
not running. All three members and both lists of each are required, and a list may be empty:

| member | its lists |
|---|---|
| `accounts` | `identities`, each `{"issuer": "…", "subject": "…"}`, and `tags` |
| `agents` | `instances`, each `{"template": "<agent template id>", "index": 1}`, and `tags` |
| `tools` | `instances`, each `{"template": "<tool template id>"}` for a shared tool, with `"owner": {"template": "<agent template id>", "index": 1}` for one agent's own, and `tags` |

- **Whoever either list names is asked**: those listed, and those that carry any one of the tags. With
  every list empty, nobody is.
- **The request holds the computer's key.** Whoever receives it can link a computer of their own in that
  computer's place, and so see the commands and the screen actions its users send. Name only the people
  who set the computers up. Whoever may give out a tag you name decides with you.
- **`expose`** publishes its API, which every link connects to. Without it, no computer can be added.
- **`authorizer`** must allow what Remote-Computer needs: see
  [What it is allowed to do](#what-it-is-allowed-to-do).

Then make Remote-Computer-Admin's template, with this template's id as its argument. This is version 1.0.4, the
only one that this Remote-Computer takes orders from:

```json
{
  "image": {"digest": "sha256:61fdbc4fac3bdb029e6688d4a1042fe67d8a8fa43e5e36f397f41561f80f0d5f",
            "references": [{"registry": "registry.diverge.network", "name": "diverge/remote-computer-admin"}]},
  "extra_memory": 0,
  "extra_disk": 0,
  "arguments": {"remote_computer": "<Remote-Computer's tool template id>"},
  "authorizer": "admin"
}
```

Attach it only to an agent you trust with every computer. Its `authorizer` must allow `tools/api` on this
Remote-Computer.

## Linking a computer

Remote-Computer-Admin's `add_computer` answers what a computer needs: the link to download for its
system, and the command that starts it with the computer's address and key. On the computer, download
the link, unpack it, and start it:

```bash
diverge-remote-computer-link --url <address> --key <key>
```

Set it up to start by itself with the computer, as a task on Windows, a LaunchAgent on macOS, or a
systemd or OpenRC service on Linux:
[setting up the link](https://github.com/divergenetwork/Remote-Computer#setting-up-the-link). The same
page says what macOS and Wayland ask of you the first time the screen is used.

The link prints everything its users do, as they do it. It does what it is asked without asking you:
stopping it ends their access.

**While a computer's link is not connected**, for more than a minute, whoever `requests` names gets a
request for it. It says when the link was last connected, or that it never was, and holds the downloads,
the command with the key, the setup page, and a link to the log of whoever added the computer, to ask
them to remove it if it is no longer used. It needs no answer, and is withdrawn as soon as the link
connects.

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

What its template's `authorizer` allows. It makes these requests, and gives a justification with each:

| request | what for |
|---|---|
| `tools/get`, of itself | to know which agents have it, and the address its API is published at |
| `agents/list` and `agents/get`, of the agents that have it | for their tags, which a rule can name |
| `requests/create`, of whom `requests` names | to ask for a computer's link to be started |

`"admin"` allows them, and everything else on your civilization. To allow it only these, name an
authorizer tool of yours that does. With `"none"` no computer can be added, nobody is asked to start a
link, and no rule for a tag works.

- **If the authorizer refuses to let it ask for a link**, it does not ask again until it next starts.
  Remote-Computer-Admin's `list_computers` says so.
- **It takes orders from one Remote-Computer-Admin only**: the release it was made with. Any other tool
  calling its API is refused.

The people and agents you allow have the computer's shell and screen as fully as whoever runs the link.
Allow only those you would let sit at it.

## What it keeps

The computers, each with its key and who added it, who may use each, and each user's shell directories
and variables, for as long as Remote-Computer's template exists. A computer's key is shown only to
whoever adds it and to whom `requests` names. Who holds a screen is forgotten when Remote-Computer
stops.

## If it does not work

- **`add_computer` says Remote-Computer's API is not exposed**: its template has no `expose`. Make it
  again with one, give the new one to your agents in place of the old, and make Remote-Computer-Admin's
  template again with its id.
- **"this Remote-Computer is not authorized to…"**: its template's `authorizer` does not allow that
  request. Allow it.
- **The link says its key was refused**: the key is wrong, or the computer was removed. Check the key,
  or add the computer again.
- **A computer shows as offline**: its link is not running, or cannot reach the address. Start it again.
- **`use_computer` is refused**: another user holds the lock. It says who, and for how long.
- **A user cannot see a computer**: no rule allows them, or a forbid rule names them. Check with
  Remote-Computer-Admin's `list_computers`.

## Source

https://github.com/divergenetwork/Remote-Computer

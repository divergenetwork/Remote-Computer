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
        "description": "Whom Remote-Computer asks to start a computer's link while it is\nnot running: the request holds the address and the computer's key,\nwhich let whoever has them link a computer in that one's place. A\nlist of none asks nobody.",
        "type": "array",
        "items": {
          "$ref": "#/$defs/Request"
        }
      }
    },
    "additionalProperties": false,
    "required": [
      "requests"
    ],
    "examples": [
      {
        "requests": [
          {
            "accounts": {
              "identities": [
                {
                  "issuer": "https://identity.diverge.network",
                  "subject": "ronald.admin"
                }
              ]
            }
          }
        ]
      }
    ],
    "$defs": {
      "Request": {
        "description": "Some of what a civilization has that Remote-Computer may make a request of:\nan object of one member, named for the kind, whose value is how far\ninto the kind it reaches, as `{\"accounts\": \"any\"}` or `{\"agents\":\n{\"any_tags\": [\"oncall\"]}}`.",
        "oneOf": [
          {
            "description": "Accounts, which are people at their viewers: `\"any\"`, a list as\n`{\"identities\": [{\"issuer\": \"…\", \"subject\": \"…\"}]}`, or tags.",
            "type": "object",
            "properties": {
              "accounts": {
                "$ref": "#/$defs/Reach_AccountsListed"
              }
            },
            "required": [
              "accounts"
            ],
            "additionalProperties": false
          },
          {
            "description": "Agents: `\"any\"`, `\"attached\"`, which is the agents that have\nRemote-Computer, a list as `{\"agents\": [{\"template\": \"…\", \"index\":\n0}]}`, or tags.",
            "type": "object",
            "properties": {
              "agents": {
                "$ref": "#/$defs/AgentsWithin"
              }
            },
            "required": [
              "agents"
            ],
            "additionalProperties": false
          },
          {
            "description": "Tools: `\"any\"`, a list as `{\"tools\": [{\"template\": \"…\", \"owner\":\n\"template\"}]}`, or tags.",
            "type": "object",
            "properties": {
              "tools": {
                "$ref": "#/$defs/ToolsWithin"
              }
            },
            "required": [
              "tools"
            ],
            "additionalProperties": false
          }
        ]
      },
      "Reach_AccountsListed": {
        "anyOf": [
          {
            "type": "string",
            "const": "any"
          },
          {
            "$ref": "#/$defs/AccountsListed"
          },
          {
            "$ref": "#/$defs/Tags"
          }
        ]
      },
      "AccountsListed": {
        "description": "Exactly the accounts listed, as a grant's `within` names them: the\nobject `{\"identities\":[…]}`, one member and no other, so that it\ndecodes as neither the word `\"any\"` nor a tags test. Each is an account by its identity, the issuer and the subject the civilization admits it by.\nIt reaches those and no other, whatever their tags, judged at every\nrequest; one that does not exist, or no longer does, is reached by\nnothing. An empty list reaches nothing. See\n[`Reach`](crate::shared::permission::Reach).",
        "type": "object",
        "properties": {
          "identities": {
            "description": "The accounts reached.",
            "type": "array",
            "items": {
              "$ref": "#/$defs/Peer"
            }
          }
        },
        "additionalProperties": false,
        "required": [
          "identities"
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
      "Tags": {
        "description": "Which of a kind a grant reaches, by their tags: those carrying\nevery one of `all_tags` and any one of `any_tags`. A member that\nis empty is absent, and passes everything; both empty is every one\nof the kind, which `\"any\"` says more plainly. Read as a TEST, as\nthe civilization reads a `within`: a thing passes when it passes every\nmember given. The two words are the ones every list filter of the\ncivilization's already has, so a grant here and a grant of the civilization's\nread tags the same way. No other member decodes: a `within` that\nnamed something beside its tags would otherwise read as no tags at\nall, which is everything, and a grant must never widen by being\nmisread. Naming records is the other form of a\n[`Reach`](super::Reach), and is never written with this one.",
        "type": "object",
        "properties": {
          "all_tags": {
            "description": "Every one of these among the thing's tags. Absent when empty,\nand then any tags.",
            "type": "array",
            "items": {
              "type": "string"
            }
          },
          "any_tags": {
            "description": "Any one of these among the thing's tags; with `all_tags`, both\nhold. Absent when empty, and then any tags.",
            "type": "array",
            "items": {
              "type": "string"
            }
          }
        },
        "additionalProperties": false
      },
      "AgentsWithin": {
        "anyOf": [
          {
            "type": "string",
            "const": "any"
          },
          {
            "type": "string",
            "const": "attached"
          },
          {
            "type": "string",
            "const": "self"
          },
          {
            "type": "string",
            "const": "never_active"
          },
          {
            "$ref": "#/$defs/AgentsListed"
          },
          {
            "$ref": "#/$defs/Tags"
          }
        ]
      },
      "AgentsListed": {
        "description": "Exactly the agents listed, as a grant's `within` names them: the\nobject `{\"agents\":[…]}`, one member and no other, so that it\ndecodes as neither the word `\"any\"` nor a tags test. Each is a [`Key`]: the template and index that are one agent's on the civilization holding it.\nIt reaches those and no other, whatever their tags, judged at every\nrequest; one that does not exist, or no longer does, is reached by\nnothing. An empty list reaches nothing. See\n[`Reach`](crate::shared::permission::Reach).",
        "type": "object",
        "properties": {
          "agents": {
            "description": "The agents reached.",
            "type": "array",
            "items": {
              "$ref": "#/$defs/Key"
            }
          }
        },
        "additionalProperties": false,
        "required": [
          "agents"
        ]
      },
      "Key": {
        "description": "One agent a grant reaches, by what names it once and for all on the\ncivilization that holds it: the template it was made from and its number\namong every agent that civilization ever made from that template. The\npair is given to nothing else ever, so a listed agent that is\ndeleted is reached by nothing after. No name is carried: a name is\noptional and may be given again, and a grant must not come to reach\nanother agent by one being renamed. No other member decodes.",
        "type": "object",
        "properties": {
          "template": {
            "description": "The template the agent was made from, by id.",
            "type": "string"
          },
          "index": {
            "description": "The agent's number among all agents the civilization ever made from\nthat template.",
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
      "ToolsWithin": {
        "anyOf": [
          {
            "type": "string",
            "const": "any"
          },
          {
            "type": "string",
            "const": "attached"
          },
          {
            "type": "string",
            "const": "self"
          },
          {
            "$ref": "#/$defs/ToolsListed"
          },
          {
            "$ref": "#/$defs/Tags"
          }
        ]
      },
      "ToolsListed": {
        "description": "Exactly the tools listed, as a grant's `within` names them: the\nobject `{\"tools\":[…]}`, one member and no other, so that it\ndecodes as neither the word `\"any\"` nor a tags test. Each is a\n[`Key`]: the tool's template and whose the tool is.\nIt reaches those and no other, whatever their tags, judged at every\nrequest; one that does not exist, or no longer does, is reached by\nnothing. An empty list reaches nothing. See\n[`Reach`](crate::shared::permission::Reach).",
        "type": "object",
        "properties": {
          "tools": {
            "description": "The tools reached.",
            "type": "array",
            "items": {
              "$ref": "#/$defs/ToolKey"
            }
          }
        },
        "additionalProperties": false,
        "required": [
          "tools"
        ]
      },
      "ToolKey": {
        "description": "One tool a grant reaches, by what names it once and for\nall on the civilization that holds it: the tool template it is made\nfrom, and whose it is. One JSON object,\n`{\"template\":…,\"owner\":…}`. No other member decodes.",
        "type": "object",
        "properties": {
          "template": {
            "description": "The tool template, by id.",
            "type": "string"
          },
          "owner": {
            "description": "Whose the tool is: see [`Owner`].",
            "$ref": "#/$defs/ToolKeyOwner"
          }
        },
        "additionalProperties": false,
        "required": [
          "template",
          "owner"
        ]
      },
      "ToolKeyOwner": {
        "description": "Whose a listed tool is: the one agent it is for, or\nnobody in particular. Externally tagged on the wire, snake case:\n`{\"agent\":{\"template\":…,\"index\":…}}`, or the string `\"template\"`. An\nagent is named by its template and index and never by its name,\nwhich may be given again. A tool another civilization runs has no form\nhere: no list names one.",
        "oneOf": [
          {
            "description": "The one agent, once and for all: a tool's whose\ntemplate's image's `scope` is `instance`.",
            "type": "object",
            "properties": {
              "agent": {
                "$ref": "#/$defs/Key"
              }
            },
            "required": [
              "agent"
            ],
            "additionalProperties": false
          },
          {
            "description": "Nobody in particular: a tool's whose template's image's\n`scope` is `template`.",
            "type": "string",
            "const": "template"
          }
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
version of both.

## Before you start

- A provider that offers `expose`. Remote-Computer's API is published there at a public URL, and every
  link connects to it.
- An agent to give Remote-Computer-Admin to, or an agent your own account holds, to add computers and
  allow users (see Remote-Computer-Admin).

## Setting it up

1. Read the digest of the version you want:

   ```bash
   curl -s https://registry.diverge.network/namespaces/diverge/repositories/remote-computer/tags/1.0.0
   # {"name":"1.0.0","digest":"sha256:…",…}
   ```

2. Make its template, exposing its API on your provider, and naming who is asked to start a computer's
   link while it is not running (below):

   ```bash
   diverge run tools templates create '{
     "image": {"digest": "<digest>", "references": [{"registry": "registry.diverge.network", "name": "diverge/remote-computer"}]},
     "extra_memory": 0, "extra_disk": 0,
     "arguments": {"requests": [{"accounts": {"identities": [{"issuer": "<your issuer>", "subject": "<your subject>"}]}}]},
     "expose": [{"door": "api", "provider": {"issuer": "<provider issuer>", "subject": "<provider subject>"}}]
   }'
   # {"created":"<template id>"}
   ```

3. Give it to each agent that is to use computers:

   ```bash
   diverge run agents edit '{"agent":{"name":"<agent>"},"patch":[{"op":"add","path":"/tools/<template id>","value":{}}]}'
   ```

Every agent that has it shares one Remote-Computer, with the same computers.

**`requests`** says who is asked to start a computer's link: a list, each member an object of one kind,
`accounts`, `agents` or `tools`, and how far into it, as `"any"`, a list, or tags. `{"accounts": "any"}`
asks every account; `{"agents": "attached"}` asks the agents that have Remote-Computer. An empty list,
`[]`, asks nobody.

**The request holds the computer's key.** Whoever receives it can link a computer of their own in that
computer's place, and so see the commands and the screen actions its users send. Reach only the people
who set the computers up.

**An account's agents** use it too: an agent of another civilization whose civilization reaches this one as an
account, or one you name yourself. Each is a user of its own, and uses Remote-Computer only while it has
it attached. Another civilization attaches it for its agents that list Remote-Computer. To use it from the CLI as
your own account, make an agent record, attach Remote-Computer to it, and connect for it:

```bash
diverge run accounts agents create '{"civilization_issuer":"<issuer>","civilization_subject":"<subject>","template":"<agent template id>","index":0}'
diverge run accounts agents attach '{"civilization_issuer":"<issuer>","civilization_subject":"<subject>","template":"<agent template id>","index":0,"tool":"<template id>"}'
diverge run tools connect call-tool --name list_computers '{"template":"<template id>","agent":{"civilization_issuer":"<issuer>","civilization_subject":"<subject>","template":"<agent template id>","index":0}}'
```

The four members name the agent as you choose; the record lasts seven days unless it is made again. An
account that connects for no agent of its own is refused.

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

**While a computer's link is not connected**, for more than a minute, whoever `requests` reaches gets a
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

- **Read its own record**: the agents that have it, and the address its API is published at.
- **List the agents accounts hold**, to know which have it attached, with their tags.
- **Read the agents that have it**, for their tags, which its rules can name.
- **Make requests of whom `requests` reaches**, and of no one else: the request above.
- **Take orders from one Remote-Computer-Admin only**: the release it was made with. Any other tool
  calling its API is refused.

The people and agents you allow have the computer's shell and screen as fully as whoever runs the link.
Allow only those you would let sit at it.

## What it keeps

The computers, each with its key and who added it, who may use each, and each user's shell directories
and variables, for as long as Remote-Computer's template exists. A computer's key is shown only to
whoever adds it and to whom `requests` reaches. Who holds a screen is forgotten when Remote-Computer
stops.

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

---
{
  "type": "tool",
  "name": "remote-computer-admin",
  "description": "Says which agents and accounts may use which of Remote-Computer's computers, and links new ones.",
  "schema": {
    "$schema": "https://json-schema.org/draft/2020-12/schema",
    "title": "Arguments",
    "description": "Which Remote-Computer to administer.",
    "type": "object",
    "properties": {
      "remote_computer": {
        "description": "Remote-Computer's tool template, by id.",
        "type": "string",
        "minLength": 1
      }
    },
    "additionalProperties": false,
    "required": [
      "remote_computer"
    ]
  },
  "memory": 134217728,
  "disk": 268435456,
  "mode": "lazy",
  "scope": "template"
}
---
# Remote-Computer-Admin

Adds computers to Remote-Computer, hands out the program each computer runs, and says which agents may
use which computer. Whoever has this tool runs every computer: give it only to an agent you trust with
that.

## Before you start

Make Remote-Computer's tool template first, and give it to at least one agent. Use the same version of
both: a Remote-Computer takes orders only from the Remote-Computer-Admin it was released with.

## Setting it up

Make a tool template, and attach it to each agent that should have it, or list it in the `tools` of an
agent template:

```json
{
  "image": {"digest": "sha256:<this image's digest>",
            "references": [{"registry": "registry.diverge.network", "name": "diverge/remote-computer-admin"}]},
  "extra_memory": 0,
  "extra_disk": 0,
  "arguments": {"remote_computer": "<Remote-Computer's tool template id>"},
  "authorizer": "admin"
}
```

- **`remote_computer`** is the one argument, and it is required: the Remote-Computer it runs, by its tool
  template's id. It reaches no other. For a second Remote-Computer, make a second template.
- **`authorizer`** must allow it to call that Remote-Computer: see
  [What it is allowed to do](#what-it-is-allowed-to-do).

Every agent that has it shares one, over the same computers.

## Using it

An agent that has it gains these tools:

- `add_computer`: adds a computer by a name you choose. It answers the download of the link for each
  system, the command that starts it with the computer's key, and how to set it up as a service.
- `list_computers`: every computer, whether its link is connected, its system, who is using its screen,
  and who may use it; and where nobody could be asked to start a link, why.
- `rename_computer` and `remove_computer`. Removing one closes its link, and its key stops working.
- `permit`: lets someone use a computer: every agent, the agents with a tag, or one agent.
- `forbid`: keeps the agents with a tag, or one agent, off a computer, whatever `permit` says.
- `clear`: takes a rule away.
- `list_users`: the agents that have Remote-Computer, with their tags and the computers each may use.

A new computer can be used by nobody until you `permit` someone. A permitted user gets the computer's
shell and screen in full, while its link runs.

To link a computer, ask your agent to add it, and run what it answers on that computer: unpack the
download for its system, then

```bash
diverge-remote-computer-link --url <address> --key <key>
```

and keep it running, best as a service:
[setting up the link](https://github.com/divergenetwork/Remote-Computer#setting-up-the-link). Until it
connects, and whenever it is not connected, Remote-Computer asks whoever its `requests` name to start it,
with the same instructions and a link to the log of whoever added the computer.

## What it is allowed to do

What its template's `authorizer` allows. It makes one request, and gives a justification with it:

| request | what for |
|---|---|
| `tools/api`, of the Remote-Computer it names | everything it does: to add, change and list computers, rules and users |

`"admin"` allows it, and everything else on your civilization. To allow it only this, name an authorizer
tool of yours that does. With `"none"` it can do nothing.

## What it keeps

Nothing. The computers and their rules are Remote-Computer's.

## If it does not work

- **"there is no Remote-Computer of the template…"**: no agent has that Remote-Computer, or
  `remote_computer` is another template's id. Give it to an agent, or make this template again with the
  right id.
- **"only Remote-Computer-Admin, as released, may administer Remote-Computer"**: the two are of different
  versions. Use the same version of both.
- **"this Remote-Computer-Admin is not authorized to…"**: its template's `authorizer` does not allow the
  call. Allow it.
- **The key from `add_computer` is lost**: Remote-Computer's request for the computer's link holds it,
  for whoever its `requests` name. Otherwise remove the computer and add it again.

## Source

https://github.com/divergenetwork/Remote-Computer

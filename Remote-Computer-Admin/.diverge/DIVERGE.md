---
{
  "type": "tool",
  "name": "remote-computer-admin",
  "description": "Says which agents and accounts may use which of Remote-Computer's computers, and links new ones.",
  "schema": {
    "$schema": "https://json-schema.org/draft/2020-12/schema",
    "title": "Arguments",
    "description": "Remote-Computer-Admin takes no arguments: `{}`. Any member is refused.",
    "type": "object",
    "additionalProperties": false
  },
  "memory": 134217728,
  "disk": 268435456,
  "mode": "lazy",
  "scope": "template"
}
---
# Remote-Computer-Admin

Adds computers to Remote-Computer, hands out the program each computer runs, and says which agents may
use which computer: this civilization's agents, and the agents accounts hold. Whoever has this tool runs every
computer: give it only to an agent you trust with that, or keep it for an agent your own account holds.

## Before you start

Remote-Computer must be set up first, and given to at least one agent: this tool works with the
Remote-Computer of its own version, and finds it there. Use the same version of both.

## Setting it up

It takes no arguments.

```bash
curl -s https://registry.diverge.network/namespaces/diverge/repositories/remote-computer-admin/tags/1.0.0
# {"name":"1.0.0","digest":"sha256:…",…}

diverge run tools templates create '{
  "image": {"digest": "<digest>", "references": [{"registry": "registry.diverge.network", "name": "diverge/remote-computer-admin"}]},
  "extra_memory": 0, "extra_disk": 0,
  "arguments": {}
}'
# {"created":"<template id>"}

diverge run agents edit '{"agent":{"name":"<agent>"},"patch":[{"op":"add","path":"/tools/<template id>","value":{}}]}'
```

Every agent that has it shares one, over the same computers. An agent your own account holds can use it
too, with it attached: make the agent record and attach it as Remote-Computer's page shows, then connect
for that agent with `diverge run tools connect call-tool`. An account that connects for no agent of its
own is refused.

## Using it

An agent that has it gains these tools:

- `add_computer`: adds a computer by a name you choose. It answers the download of the link for each
  system, the command that starts it with the computer's key, and how to set it up as a service.
- `list_computers`: every computer, whether its link is connected, its system, who is using its screen,
  and who may use it.
- `rename_computer` and `remove_computer`. Removing one closes its link, and its key stops working.
- `permit`: lets someone use a computer: every agent, every account agent, the agents or the account
  agents with a tag, one agent, one account agent, or every agent one account holds.
- `forbid`: keeps the agents or the account agents with a tag, one agent, one account agent, or every agent
  one account holds, off a computer, whatever `permit` says.
- `clear`: takes a rule away.
- `list_users`: the agents that have Remote-Computer and the agents accounts hold with it attached, with
  their tags and the computers each may use.

A new computer can be used by nobody until you `permit` someone. A permitted user gets the computer's
shell and screen in full, while its link runs.

To link a computer, ask your agent to add it, and run what it answers on that computer: unpack the
download for its system, then

```bash
diverge-remote-computer-link --url <address> --key <key>
```

and keep it running, best as a service:
[setting up the link](https://github.com/divergenetwork/Remote-Computer#setting-up-the-link). Until it
connects, and whenever it is not connected, Remote-Computer asks whoever its `requests` reach to start it,
with the same instructions and a link to the log of whoever added the computer.

## What it is allowed to do

- **List the tools**, to find Remote-Computer.
- **Call Remote-Computer's API**, to add, change and list computers and rules. Remote-Computer takes
  this from the one Remote-Computer-Admin it was released with, and refuses any other.

## What it keeps

Which Remote-Computer it works with, found the first time it is used. The computers and their rules are
Remote-Computer's.

## If it does not work

- **"there is no Remote-Computer 1.0.0 running"**: give Remote-Computer of the same version to an agent,
  then try again.
- **The key from `add_computer` is lost**: Remote-Computer's request for the computer's link holds it,
  for whoever its `requests` reach. Otherwise remove the computer and add it again.

## Source

https://github.com/divergenetwork/Remote-Computer

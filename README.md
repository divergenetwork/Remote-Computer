# Remote-Computer

**Agents and people use real computers, by shell and by screen**, as a
tool for [Diverge](https://github.com/divergenetwork/Diverge).

Run a small program, the link, on a computer, and the agents and accounts
allowed to use it get its shell and its screen: commands, screenshots,
the mouse and the keyboard. The computer needs no open port: the link
dials out.

| folder | what it is |
|---|---|
| [`Remote-Computer`](Remote-Computer) | the tool agents and accounts use the computers with |
| [`Remote-Computer-Admin`](Remote-Computer-Admin) | the tool that links computers, and says who may use which |
| [`Remote-Computer-Link`](Remote-Computer-Link) | the program run on a computer, released for Windows, macOS and Linux |
| [`Remote-Computer-Protocol`](Remote-Computer-Protocol) | what the tool and the link say to each other |

## Releasing

Three workflows, each run by hand from Actions:

| workflow | releases | tagged |
|---|---|---|
| `release-remote-computer-admin` | the image `diverge/remote-computer-admin` | its `Cargo.toml` version, and `latest` |
| `release-remote-computer` | the image `diverge/remote-computer` | its `Cargo.toml` version, and `latest` |
| `release-link` | the link's six archives, as a GitHub release | `link-v` and `Remote-Computer-Link/Cargo.toml`'s version |

The two images name each other, so they go in this order:

1. **Remote-Computer-Admin.** It finds Remote-Computer by the registry tag of `VERSION` in
   `Remote-Computer-Admin/src/remote.rs`, which is Remote-Computer's version, and hands out the link
   named by `link!()` in `Remote-Computer-Admin/src/tools.rs`, which is the link's version.
2. **Remote-Computer**, once the admin's digest is written in `ADMIN_DIGEST`
   (`Remote-Computer/src/trust.rs`): it takes administration from that image alone.
3. **The link**, whenever it is ready. The admin points at `link-v<version>` and never at `latest`,
   so a link release changes nothing for an admin already out. A new link reaches users with a new
   release of the admin that names it, and so a new Remote-Computer trusting that admin.

## License

[MIT](LICENSE), © Objective Artificial Intelligence, Inc.

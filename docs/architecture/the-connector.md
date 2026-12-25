# The connector

moi's connector lets a Claude or ChatGPT session use moi: read the server, plan changes, make them and, when the user allows it, run anything as root. Each session holds a grant that says what it may do, on which server and until when; what is risky waits for the user's approval on their phone. A test server that moi builds itself lets a session run a whole check of moi as if it were on the real server.

## Tiers

Every command of the command line has a row in one table, `mcp::tiers::TABLE`, keyed by its path (`route remove`): what the command is to a session.

| Tier | What a grant may do with it |
|---|---|
| read | A `read` grant runs it. It changes nothing |
| write | A `write` grant runs it at once. It changes only what moi keeps and cleans up itself |
| waits | A `write` grant asks for it, and it waits for the user's approval, or goes through inside a write window the user opened |
| not a tool | Never offered: `uninstall` (it removes the connector), `recovery-card` (it prints what rebuilds the server), `notes` (an editor), and what systemd, sshd, the ACME client or a shell runs |

A command that waits says why, in the words of the approval page: it removes something, data goes for good, it reaches root, it can let the internet in or lock the user out, a secret is typed, it sends something out, or it changes who may come in. Inside a write window, root, secrets and data gone for good still ask: the other reasons go through.

`tests/suite/mcp.rs` walks clap's tree and fails on a command with no row and on a row that names no command, so a new command cannot reach a session before someone decides its tier. `moi mcp commands` prints the table.

**Flags.** The table is per command; some flags change what a command line is:

- `--dry-run` makes any command read only.
- `doctor --fix` is write; `context share --list` is read and `--revoke` write.
- A flag that names a file moi would read as root (every `--…-file`, `--ssh-keys`), installs programs (`--binaries`) or reads credentials (`--github-token-from`) is refused: a secret is typed on the approval page instead, and a session can never point moi at a file of the server.
- A flag that reaches root (`--dotfiles`, `--host-shell`, `--host-shell-key`, `--release`) makes the command wait as root; one that sends the server's pushes somewhere else (`--ntfy-url`, `--ntfy-server`, `--kuma-updates-url`) waits as sending out; `--router-port` waits as the firewall.

**Why per command and not per change.** A grant is a promise about what a session can do before it does it; a table that a person can read and a test can hold is that promise. moi's own runtime rules stay underneath: what moi did not make is removed only after a question (CLAUDE.md, product pillars), and a session's answer to such a question against its default makes the run wait for the user like any command that waits.

**moi.toml's runnable settings** (`[checks.custom] run`, heal actions' `run` and `compose_up`, services' `exec` checks) have no command that edits them, so only `exec` reaches them.

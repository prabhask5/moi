# The connector

moi's connector lets a Claude or ChatGPT session use moi: read the server, plan changes, make them and, when the user allows it, run anything as root. Each session holds a grant that says what it may do, on which server and until when; what is risky waits for the user's approval on their phone. A test server that moi builds itself lets a session run a whole check of moi as if it were on the real server.

**Tiers.** Every command of the command line has a row in one table, `mcp::tiers::TABLE`, keyed by its path (`route remove`): what the command is to a session.

| Tier | What a grant may do with it |
|---|---|
| read | A `read` grant runs it. It changes nothing |
| write | A `write` grant runs it at once. It changes only what moi keeps and cleans up itself |
| waits | A `write` grant asks for it, and it waits for the user's approval, or goes through inside a write window the user opened |
| not a tool | Never offered: `uninstall` (it removes the connector), `recovery-card` (it prints what rebuilds the server), `notes` (an editor), and what systemd, sshd, the ACME client or a shell runs |

A command that waits says why, in the words of the approval page: it removes something, data goes for good, it reaches root, it can let the internet in or lock the user out, a secret is typed, it sends something out, or it changes who may come in. Inside a write window, root, secrets and data gone for good still ask: the other reasons go through.

`tests/suite/mcp.rs` walks clap's tree and fails on a command with no row and on a row that names no command, so a new command cannot reach a session before someone decides its tier. `moi mcp commands` prints the table.

Some flags change what a command line is (the table is per command): is per command; some flags change what a command line is:

- `--dry-run` makes any command read only.
- `--config`, `--secrets`, `--help` and `--version` are refused: moi's own configuration is the one used, and `moi_commands` tells what each command takes.
- `doctor --fix` is write; `context share --list` is read and `--revoke` write.
- A flag that names a file moi would read as root (every `--…-file`, `--ssh-keys`), installs programs (`--binaries`) or reads credentials (`--github-token-from`) is refused: a secret is typed on the approval page instead, and a session can never point moi at a file of the server.
- A flag that reaches root (`--dotfiles`, `--host-shell`, `--host-shell-key`, `--release`) makes the command wait as root; one that sends the server's pushes somewhere else (`--ntfy-url`, `--ntfy-server`, `--kuma-updates-url`) waits as sending out; `--router-port` waits as the firewall.

**Why per command and not per change.** A grant is a promise about what a session can do before it does it; a table that a person can read and a test can hold is that promise. moi's own runtime rules stay underneath: what moi did not make is removed only after a question (CLAUDE.md, product pillars), and a session's yes to a question moi asks with no as its default makes the run wait for the user like any command that waits.

**moi.toml's runnable settings** (`[checks.custom] run`, heal actions' `run` and `compose_up`, services' `exec` checks) have no command that edits them, so only `exec` reaches them.

**Plans.** A change is always a plan first, then the apply of that exact plan (`mcp::plan`). The plan is the command itself, run as at the terminal on a host that changes nothing (`host::dry::DryHost`):

- **Reads are real.** Files, programs that only read (a list in `host/dry.rs`), Docker's and every other API's `GET`: what the plan sees is the server as it is.
- **Writes are kept, not made.** A file written is kept in memory, so that what the command reads back is what it wrote; a removal, a directory, a link or a mode is written down. A program that is not on the list of those that only read is not run, and is written down with its command line (secrets masked). A request that is not a read is not sent; it is written down with its method and address (never its body or headers, which can hold a secret) and answered as the other side answers one it accepted. Waits take no time: the clock moves on past them.
- **What writes past the host works on a copy.** `moi.db` opens as a copy in memory; the history commits nothing; a database staged for a backup is not staged. `Host::planning` is how those few places tell.
- **The daemon is not asked.** Its socket is not there for a plan, so the command does its work in the plan itself.

A plan holds the changes the command announced (`talk::changed`: what, before → after, why, the undo), what it would have done underneath, its output, each question it asked and a digest of all of that. Where a plan made up the answer of a request it did not send, what follows can stand on that made-up answer: if the command then fails, the plan stops short there and says so (`partial`), with the changes before it and the output marked where the made-up part begins.

**Questions.** Every question the terminal would ask comes back: its id, its text as the terminal shows it, its choices and its default. The id is the question's subject and its prompt hashed, so it stays the same when other answers change what it says in between. A question with no answer is answered by its default, which is what Enter gives at the terminal; a session plans again with its answers. `--yes` answers moi's own questions, as at the terminal; what moi still asks with `--yes` given (about what it did not make) is asked with no as its default, and a session's yes to it makes the plan wait for the user. A secret is never answered by a plan: the plan says which ones are asked, and they are typed on the approval page.

**Tied to the server.** The apply makes the plan again with the same answers. A different digest means something it would change is not as it was (another session, the user at the terminal, the daemon): nothing is applied, and the plan as it is now is given instead. Otherwise the command runs on the machine (`host::answering::AnsweringHost`), each question answered as in the plan and each secret by what was typed on the approval page; a question the plan did not ask finds nobody there. Its changes go in `moi log` as the session's: `by` is `<session>: moi route add`.

**Why the command itself.** A plan made by a model of each command would be a second copy of moi to keep true. Running the command is what the terminal would do, and the plan is only as wrong as the list of programs that read: a program not on it is written down rather than run, which errs on the side of a plan that says too much.

**One change at a time.** A command whose row writes or waits takes moi's change lock (`/run/moi-change.lock`, `mcp::lock`) for as long as it runs, at the terminal and from a session alike, and writes who holds it next to it (`/run/moi-change.who`). Another waits up to a minute, then says who holds it. A command run inside another (`moi init` runs `moi devbox up`) shares its lock. A plan takes none: the apply does.

**Where it keeps things.** Everything is in `moi.db` (migration "the connector"), and nothing that grants or proves anything is kept as itself: tokens, authorization codes, the cookie of a page and WebAuthn challenges as their SHA-256, the PIN as its Argon2id hash.

| Table | What it holds |
|---|---|
| `mcp_clients` | Apps that signed up through OAuth: Claude, ChatGPT, others |
| `mcp_grants` | A grant's name, its client, its level (read, plan, write, exec), its server, until when, when it ended |
| `mcp_tokens`, `mcp_codes` | Access and refresh tokens and authorization codes, hashed, each tied to a grant |
| `mcp_plans` | A plan, its digest, its grant, until when |
| `mcp_approvals` | The plan it is for, how it was sent, the answer, the reason, when |
| `mcp_windows` | Root and write windows: grant, kind, from, until, closed and why |
| `mcp_jobs` | Applies and exec commands that run long: their output so far and how they ended |
| `mcp_calls` | Every call, reads too: kept 90 days |
| `passkeys` | The user's passkeys for moi's pages |
| `mcp_secrets` | The PIN's hash and its tries, the one-time setup link's hash |
| `mcp_sessions`, `mcp_challenges` | Signed-in pages and WebAuthn challenges, hashed |

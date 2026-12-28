# Performance

Speed is a product requirement. `budgets.toml` is the authority for the numbers; `tests/perf/run.py` measures every metric on the release build against the atlas fixture, and `standards run budgets` (the suite `budgets` in CI) holds them to it. A metric over its budget fails when the commit the change starts from, measured on the same machine, does better: a slow runner is never what fails.

**Budgets** (keys in `budgets.toml`): `moi --version` 10 ms; binary size 19 MB, built for size (`opt-level = "s"`: every command measures the same as with 3, and the binary is a third smaller; 2 MB of it are what lets an error be caught where it happens, § Daemon; the app's own files are 1 MB of it); `resources` + `storage` check cycle 50 ms; `services` check 200 ms (36 containers, 7 swarm services; network and engine are the fixture's); snapshot cold 2 s, warm (nothing changed) 500 ms; `moi context` 200 ms; `moi audit` without directory sizing 10 s; daemon idle RSS 30 MB and idle CPU 0.5 %; moi's app: its page served in 10 ms, the state its pages are drawn from made for the first time in 1 s and given again in 20 ms, moi-app holding 20 MB (the sizes of its files are held by `tests/suite/web.rs`; § The app, Limits).

**How they are measured.** Timings are the best of several runs (5 for `--version`, 3 for the rest; the cold snapshot is the first run into a throwaway overlay). The daemon's two are Linux only (read from `/proc`; elsewhere they are left out): `moi daemon` runs on the fixture, gets 10 s for its first checks and boot job, then is left alone for `MOI_BUDGET_DAEMON_SECONDS` (default 60). The fixture's clock stands still, so nothing new becomes due and a longer wait would measure the same sleep. RSS is the peak (`VmHWM`), CPU is `utime + stime` over wall time.

**Rules that keep them.**
- No subprocess per check or per container: Docker through the Engine API (one `containers/json`, inspects in parallel threads), kernel data from `/proc` and `/sys`.
- Snapshot collectors run in parallel on plain threads; file capture is incremental through a `(size, mtime, inode) → sha256` cache, so an unchanged file is not read.
- One long-running daemon sleeping on a channel; no process per check, no async runtime (§ Daemon).
- Directory sizing (`du`) runs only under `nice -n 19 ionice -c3` and never on the check path; without `nice`/`ionice` there is no sizing.

**A job's time limit.** A thread cannot be stopped from outside, so a limit is a report and then a restart: a check its own timeout plus a minute; the daily job and a snapshot 30 minutes; boot and verify 20; a heal rule 15; the firewall 5; the look at Cloudflare 10; backups and drills none (they take as long as the data is big). At the limit the daemon logs a warning once; at twice the limit it logs an error and exits, and systemd (`Restart=always`) starts a fresh one.

**`state.history_keep`.** After the daily snapshot, commits older than the limit are folded into one: the state as of the last of them, dated like it, saying how many snapshots it stands for. Newer commits keep everything but their ids. The newest commit is never folded, and nothing happens while fewer than two commits are that old. Unreachable objects and the reflog are deleted so the space really comes back.

Code: `budgets.toml`, `tests/perf/run.py`, `src/daemon.rs` (`Work::limit`), `src/state/history.rs`, `src/snapshot/files.rs`. Tests: `tests/suite/hardening.rs`.

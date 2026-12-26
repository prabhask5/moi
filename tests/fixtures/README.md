# Test fixtures

Tests never touch the real system. They run against **fixture hosts** through `host::FixtureHost`.

```
hosts/<name>/
  root/            # a fake filesystem root: proc/, sys/, etc/, var/, opt/, home/ … (only what tests need)
  docker/          # Docker Engine API responses: GET paths -> JSON files (containers/json.json, containers/<id>/json.json, …)
  commands/        # canned outputs of external commands: <key>.out, optional <key>.err and <key>.exit, <key>.cmd for humans
  clock            # fixed "now" (RFC 3339); 2026-01-01T00:00:00Z if absent
  modes            # "mode uid gid /path" lines for what git cannot store (0600 files, owners); everything else is root:root
  secrets          # every secret value planted in this fixture (used by no-leak tests)
expected/<name>/   # golden outputs (snapshot tree, CONTEXT.md, audit.md, check messages, config-check)
```

How `FixtureHost` behaves:

- **Files** are read from `root/`; absolute symlinks and `..` resolve inside it. The fixture is read-only: a test that writes gives the host an overlay directory (`with_overlay`, under `CARGO_TARGET_TMPDIR`) that shadows `root/`.
- **Commands** never run. A `.cmd` file (or `add_command` line) ending in `...` answers every command line that starts like it; `add_command_then` queues answers given in order; `add_command_failing` cans a failure with what it says on stderr; `on_command` calls a hook when a command runs; `environment_of` and `inputs` say what a command was given. The key of a command line (program and arguments joined by single spaces) is its 64-bit FNV-1a hash in hex, `FixtureHost::command_key`. Running a command with no canned output fails with the exact file name to add, so the easy way to add one is to run the test once. Put the command line in `<key>.cmd` so the directory stays readable. Tests can also can outputs in memory (`add_command`). The environment is empty but for `HOME=/root`; `set_env` adds to it, and `set_env("HOME", "")` is a service without a home. `converse_with` answers a program moi talks to while it runs (tmux in control mode); with `MOI_FIXTURE_TMUX` set to a tmux, the shell of the app is a real one, with its home and its socket in the test's own directory.
- **Network**: what the `net` file says (below); without one, nothing resolves and every connection is refused. A test can instead install a handler (`set_http`) that answers every raw HTTP request itself. Fixture connections also play the TLS layer: `https://` works without certificates. **Randomness** is a fixed sequence.
- **The terminal** (`Host::ask`) answers what a test queued with `answer(text)`; with nothing queued the question times out (in virtual time). `inputs()` lists what commands were given on standard input.
- **Watches** (`Host::watch`) hear what a test says changed (`file_changed(path)`); `watched()` lists the directories covered.
- **Clock** is fixed and moves with `advance`/`set_now` — and, per thread, with everything that "waits": `Host::sleep`, a `net` stage that takes time, a timeout that expires. Nothing really waits, so timings are exact. **Environment** is empty unless set. **Journal** entries are collected in memory.

The fake Docker engine (`docker/`, absent = no Docker on this host):

- `GET /x/y?query` is answered from `docker/x/y.json`, the query ignored (`/containers/json` → `containers/json.json`, `/networks` → `networks.json`). Containers can be addressed by id, id prefix or name; their files live under `containers/<full id>/`.
- `GET /events` streams the lines of `events.jsonl` and closes.
- `exec` is answered from `exec/<container name>/<key>.out` (+ `.err`, `.exit`; `.cmd` for humans), keyed like `commands/` by the command line. What an exec is sent on its standard input, and every `POST` body, is recorded (`FixtureHost::docker_sent`).
- `GET /containers/<c>/logs` returns `containers/<id>/logs.txt` as stdout and `logs.err` as stderr.
- `GET /services?status=true` adds `ServiceStatus` to `services.json`: every wanted replica running, unless `service-status.json` (`{"name": "running/wanted"}`) says otherwise.
- `fail` lists requests the engine refuses: `METHOD /path-prefix status message` per line.
- Anything else (`POST`, `DELETE`) is accepted with 204 and changes nothing. Every request is recorded (`docker_requests()`), and a test can replace an answer with `set_docker(path, json)`, or have one replaced once a request comes with `set_docker_after("POST /containers/x/restart", path, json)` (a restart that fixes what it restarted).

### `net`

One line per fact; a case's lines replace the host's lines about the same thing.

```
dns  <name> <ip>|-|timeout [took=<s>]              # `-`: no such name
tcp  <ip>:<port> ok|refused|timeout|tls-timeout|reset|silent|slow [connect=<s>] [tls=<s>] [first=<s>] [rest=<s>]
tcp  <ip>:<port> tls-error <message to the end of the line>
http <Host header><target> <status>[,<status>…] [body to the end of the line]      # `-` as status removes the line
```

`reset` drops the connection when asked something, `silent` never answers, `slow` starts an answer and never finishes it. `first` is the time until the response starts, `rest` until it is complete; seconds have up to six decimals. Several statuses are given in turn, the last one from then on (`502,200`: fails once). An address that only `http` lines mention accepts connections; a URL nobody listed answers 404.

### Cases

`FixtureHost::with_case(dir)` layers a *case* over a fixture host: a directory with the same layout in which
every part is optional. Files in its `root/`, `commands/` and `docker/` shadow the host's; lines in its `modes`,
`mtimes`, `statvfs` and `net` override the host's; its `clock` replaces the host's. Three more files only make sense in
a case or need saying explicitly:

- `statvfs` — `/mount blocks free available inodes inodes-free` per filesystem (what `statvfs` reports). In a case,
  `/mount -` takes the filesystem away and `/mount error` makes asking about it fail.
- A file a test removes after writing it stays gone even though the fixture below still has it (until the test writes it again). The fixture's own files cannot be removed without that first write.
- `absent` — host paths that do not exist in this case (a disk that dropped off the bus). A test can create them again in its overlay; what the fixture had below them stays gone.
- `unwritable` — paths below which writes fail.
- `commands/<key>.missing` — the tool is not installed; `commands/<key>.timeout` — it never finishes.

The check cases (`tests/check-cases/`) are cases over `atlas`.

## `cases/self-test-running`

A case over `atlas` for the self-test jobs: both disks report a SMART self-test in progress
(`smartctl --json -c -l selftest`: ATA self-test status `0xf6`, NVMe current operation 1), so the jobs start none.

### smartctl outputs

atlas's `smartctl --json` outputs (the storage check's read with and without `-n standby,3`, the self-test
jobs' `-c -l selftest` probe and `-t short|long`) and those of the storage check cases follow smartmontools 7.4's
JSON layout key for key, as its `ataprint.cpp`, `nvmeprint.cpp` and `smartctl.cpp` write it: a SATA HDD behind a
USB bridge (`-d sat`) and an NVMe SSD; a disk in standby (exit 3, only `device` and the information message
`Device is in STANDBY mode, exit(3)`); a self-test running; a failed extended test (`Completed: read failure`,
exit 128). Serials are `FAKESERIAL…`. They were written from the source, not captured from a disk.

## Servers made by a test

`tests/common/server.rs` makes a server from a description instead of a directory: `Build::debian()` is a Debian 13 machine over `minimal` with dpkg's records (what `owned(package, path, text)` adds is a package's file), the files, scripts and command outputs a test names, and a Docker engine that holds exactly the containers, networks, images, swarm services, volumes and build cache the test lists. `named(name)` gives the eleven the shared network and the cleanup are held to: `shared` (the proxy on a bridge most apps share), `two` (two candidate networks), `none`, `overlay` (Dokploy's), `recreated` (a container that came back off the network), `zero` (a swarm service at 0 replicas with its image, volume and network), `rollback` (the images Dokploy rolls back to), `cron` (a nightly cron job with the script only it starts, and two weekly ones cron stopped running), `service` (a hand-written service and a timer), `stopped` (a stopped container with a volume), `jobs` (a cron job, timer or unit for each reason a job can no longer work, and three that run fine). `expected/clean/<name>.txt` is the cleanup's list on each, with what was looked at and is never offered. *Why not directories:* each differs from the next by a few containers, and the description beside the test says which.

## `minimal`

A server with nothing on it: hostname `myserver.lan`, timezone link, an empty `/etc/moi/moi.toml`, and `cases/` with config files for the `moi config check` tests (`full` valid with secrets, `bad` with one error of each kind, `open-secrets` whose `secrets.toml` is world-readable because `modes` does not list it).

## `docker`

A small Docker host for the client tests: a compose stack (`web`, `db`), a stopped container sharing `web`'s network namespace (`container:<id>`), a swarm service `api` with its task container, bridge and overlay networks, a named and an anonymous volume, events, exec outputs and logs. All tokens are `FAKE…`.

- **Modes and owners**: git stores neither. Fixture files are 0644 (0755 when executable), directories 0755, everything `root:root`, unless `modes` says otherwise. A `.gitkeep` keeps an otherwise empty directory in git and is invisible to the host.

## `fedora`, `rocky`, `arch`, `opensuse`

One small server of each other family, **recorded from a real container** of its image by `tests/fixtures/record.sh <name>` (Docker; run it again when a format changes, then review the diff). Each is the image after what an owner does: `tree` installed by choice (not on Arch, whose image has no package lists to install from), `bash` held at its version, one configuration file of a package changed, `/etc/myapp.conf` written by hand, an empty `/etc/moi/moi.toml`. What is kept is what moi reads and nothing else:

- `/etc/os-release` and the package manager's configuration, repositories and locks;
- the package manager's own records, cut down to a handful of packages (the script's `KEEP` list) so the fixture stays small: `rpmdb.sqlite` with those rows only (Fedora, Rocky), `libdnf5/packages.toml` (Fedora), dnf 4's `history.sqlite` (Rocky), `pacman/local/<package>/` (Arch), `zypp/AutoInstalled` and the output of `rpm -qa --qf …` as a canned command, since Leap's RPM database is not SQLite (openSUSE);
- the files in `/etc` of those packages, so that the audit has something to compare (none over 16 KB: `/etc/services` and its like are left out).

No file of a container's own making is kept (`resolv.conf`, `hosts`, `hostname`, shadow files). Their goldens are `expected/<name>/{doctor.txt,packages.txt,audit.md,restore-dry-run.txt,screen.txt}` (`tests/suite/systems.rs`).

## `atlas`

An invented homelab, the server of `examples/homelab.toml`, with the legacy scripts a server grows before moi.
Nothing in it is anybody's: the user (`alex`), the user's own apps (`shelfmark`, `stencil`, `compass-ui`,
`dokploy-beacon`), the addresses and the disks are made up, and every token, key, password and domain is fake
(`FAKE…`, `example.com`). The apps anybody can run (Jellyfin, Outline, Supabase and the rest) keep their names:
they are what the tests are about. A new fixture, case or test does the same (ARCHITECTURE.md § Testing).
It has the filesystem (`/etc` with the custom units, cron jobs and firewall rule files, dpkg state, the legacy
scripts with fake push tokens that match the Kuma database, a stale `backup.sh.bak` holding another token, a
user's dotfiles, the `/mnt/storage` layout, a compose file per stack), the canned outputs of the read-only tools
snapshots run (incl. Incus), the Docker engine state (34 containers in 13 compose stacks plus the standalone
`dokploy-traefik`, 7 Dokploy swarm services with their task containers, `container:<id>` network modes) and
Uptime Kuma's `kuma.db` with 21 monitors (one whose last message is `[object Object]`).
It reproduces the situations the code has to handle: Dokploy swarm
services and task containers, `container:<id>` network modes, socket-activated ssh, host-firewall.service with rules files,
an Incus loop mount, read-only and log bind mounts, fungible media, a stale `backup.sh.bak` with a push token, a Kuma
`kuma.db` with the 21 monitors (one with last message `[object Object]`), a modified `resolved.conf`.

`mtimes` (optional) gives fixture files a modification time (`<RFC 3339> /path` per line); every other fixture file is 30 days older than the clock.

`secrets` lists every secret value planted in the fixture (one per line); no-leak tests check output against it. Add a line whenever a fixture gains a `FAKE…` credential.

`expected/atlas/CONTEXT.md` is the golden context file (after an audit) and `expected/atlas/audit.md` the golden audit of this host. `expected/atlas/snapshot/` is the golden stable tree of a snapshot of this host (without `files/`, which the manifest pins by hash).

Golden files are regenerated with `MOI_UPDATE_GOLDEN=1 cargo test` and reviewed in the PR diff.

## `tests/fakes/cloudflare.rs`

A fake Cloudflare API for the `moi ssh`, `moi cloudflare` and devbox DNS tests (served on the fixture host's network as
`api.cloudflare.com`): an account with the zone `example.com` and its DNS records, tunnels with their rules and
connectors, a Zero Trust organisation with Access applications, reusable policies and sign-in methods, R2 (buckets,
an account that has not switched it on, the numbers its analytics give), and a token
whose permissions can be taken away one by one (`State::lacks`). Like the real API it answers a token without the
Access permission an empty list, refuses a write with an empty body as invalid, and refuses rules without a last
catch-all. `fail` makes one request fail, `overwrite` plays another writer of a tunnel's rules. Every id and secret
is made at run time and starts with `FAKE`. `fixtures/expected/ssh/` and `expected/cloudflare/` hold the goldens.

## `expected/proxy/`

What moi writes into a reverse proxy (`tests/suite/proxy.rs`): `moi.yml`, its whole file in Traefik's watched directory for
four routes of every kind, and `npm-refuse.conf` and `npm-only.conf`, the custom nginx configuration of an entry in
Nginx Proxy Manager. A real Traefik 3 and a real Nginx Proxy Manager take these shapes in `tests/proxy_it.rs`.

## `expected/devbox/`

Golden files of devbox itself, copied from its repository (`tests/fixtures/setup/` there): `moi devbox`
must print what `devbox` prints. `expected/devbox/moi/` holds what is moi's own (the plan with moi's firewall step,
`doctor` with the firewall check that a moi host runs, the snapshot, context and audit pieces). The tests put
devbox's own fakes (`devbox_core::fake`: programs and an Incus in memory) behind a fixture host with
`FixtureHost::set_programs` and `set_unix`; the files stay the fixture host's.

## `homepage/`

`services.yaml` files of Homepage, for `tests/suite/homepage.rs` and `tests/homepage_it.rs`: each is read, gets a card,
another address and a card less, and is compared byte for byte.

- `docs-*`: from Homepage's documentation (`docs/configs/services.md`) and its skeleton file, v2.9.1.
- `public-*`: the first groups of public configurations under the MIT licence, for the habits of real files
  (variables with and without quotes, spaces at line ends, widgets indented by four, mappings on one line):
  MountainGod2/homepage-config, Morzomb/All-jellyfin-media-server, GEXIMUZ/GexZ-LabZ-Homepage,
  juergenbarth/homelab, theappfoundryco/personal-homelab-server. Domains are `example.com`, addresses
  `192.0.2.x`, and every key or password is a variable, empty, or a `FAKE-…` text.
- `trap-*`: made for one trap each: two spaces without extra indentation, Windows line endings, a last line
  without an end, long comments and two cards and groups of one name, cards with only a name beside quoted
  names, a block of text, an empty list and groups three deep.

`expected/homepage-first/` and `expected/homepage-first-drives/` are the first configuration for two servers,
`expected/homepage-first-shared/` the one moi installs (no port, the shared network, weather for a place);
`tests/it/services.sh` starts a real Homepage from the first of them.

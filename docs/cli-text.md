# What moi says

Every string moi says to the owner, area by area: each question, statement, step, plan line,
summary line and error (`Error::Usage`), as it was in 0.9.9 and as it is now. This was the review of
0.9.10 ("every question and every step explained, every change shown"); a later change to a question,
a step or a message updates its line here (ARCHITECTURE.md § How moi talks).

- **Where**: the file and line on `main` at 0.9.9 (commit 47a692f); a string that is new says so.
- **Fails**: which of the three requirements the old text failed: **1** every change is explained,
  for someone who self-hosts without moi's context; **2** every step the owner takes elsewhere is
  exact (addresses, clicks, values, the check afterwards, what to do when it fails); **3** every
  change is shown, before → after and why, during the run, at its end and in `moi log`. `—`: it met them.
- **Now**: the new text, shortened with … where it is long. Questions are `talk::Question`s, shown
  by their parts (Now, If yes, If no, Undo); steps are `talk::Steps`; a change is a `talk::Change`,
  shown as it happens, in the summary at the end of the run and in `moi log`.

What the owner sees as a whole is in the goldens: `tests/fixtures/expected/init-look/` (`moi init` at 40
and 100 columns, with and without colour), `tests/fixtures/expected/atlas/monitors-plan.txt`,
`tests/fixtures/expected/ssh/up-fresh.txt`, and the restore and doctor goldens of every system.

## Contents

- [moi init: the start, the overview and the steps](#moi-init-the-start-the-overview-and-the-steps)
- [moi init: passwords and keys, and one group at a time](#moi-init-passwords-and-keys-and-one-group-at-a-time)
- [moi init monitors and moi monitors](#moi-init-monitors-and-moi-monitors)
- [moi init: AdGuard Home, Homepage and Beszel](#moi-init-adguard-home-homepage-and-beszel)
- [Cloudflare, routes, the certificate, the proxy and sharing](#cloudflare-routes-the-certificate-the-proxy-and-sharing)
- [The tunnel connector](#the-tunnel-connector)
- [moi ssh, moi devbox (moi's part), moi firewall and moi secret](#moi-ssh-moi-devbox-mois-part-moi-firewall-and-moi-secret)
- [Backup, restore, uninstall, clean, audit, doctor, status and the screen](#backup-restore-uninstall-clean-audit-doctor-status-and-the-screen)
- [From the later QA pass](#from-the-later-qa-pass)
- [From QA pass 2 (0.9.11)](#from-qa-pass-2-0911)
- [From devbox-core 0.9.12](#from-devbox-core-0912)
- [From devbox-core 0.9.13](#from-devbox-core-0913)
- [A repair moi makes by itself (QA pass 2, section B)](#a-repair-moi-makes-by-itself-qa-pass-2-section-b)
- [From QA pass 4 (0.9.13)](#from-qa-pass-4-0913)
- [0.9.14: no docker monitors, and no logic for one tool](#0914-no-docker-monitors-and-no-logic-for-one-tool)
- [0.9.15: the fifth pass over a real server](#0915-the-fifth-pass-over-a-real-server)

## moi init: the start, the overview and the steps

### moi init — the start (src/cli.rs)

| Where | Before | Fails | Now |
|---|---|---|---|
| src/cli.rs:2629 | `{config} is there. What it holds:` | 1 | `{config} is there. Each group of it (the word in brackets is its name; ✓ set, • to do):` then one line per group, cut to the width (`--verbose`: every line) |
| src/cli.rs:2633 | `  {group title}: {line}` — one line per thing, so a group stood twice (`the public domain and the ending of names in the house:` ×2) | 1 | `  {title} [{key}]: {line}; {line}` — each group once |
| src/cli.rs:2643 | `Missing:` | 1 | removed: each group is a step (`── n of N · Title ──`) showing its own lines and `to do:` lines when entered; a missing public domain is a • line and asked without being named |
| src/cli.rs:2651 | `Change a group as well? Its name (server, network, …), or Enter to go on:` | 1 | Question "Change a group as well?" Now: what each holds is above, a group not named does not change. Typed: the groups named are asked again, then one line per group `server: what moi checks on this machine: its disks, mounts and containers` … If empty: only what is missing is asked. Prompt `Group names, or Enter to go on:` |
| src/cli.rs:2625 | `` `{x}` is not a group of moi init: server, network, … `` | 1 | `` `{x}` is not a group of moi init, so nothing was asked. The groups: `` + one line per group with what it is |
| src/cli.rs:2669 | `wrote /etc/moi/moi.toml and /etc/moi/secrets.toml` | 3 | Changes (Place::Server): `/etc/moi/moi.toml: none → moi's configuration, written from what runs here…`, `/etc/moi/secrets.toml: none → a file only root can read…`, each firewall rules file; why: the first `moi init`; undo: `moi undo <code>` takes the file away again (into moi's archive) |
| src/cli.rs:2677 | `found: 2 disks, 3 data roots, Docker, Uptime Kuma at …` | 1 | `moi found on this server: 2 disks, 3 directories with data, Docker, Uptime Kuma at ….` |
| src/cli.rs:2681 | `no SMART check for {device}: {why}` | 1 | `{device} is not checked for disk health (SMART): {why}.` |
| src/cli.rs:2706 | `first snapshot: N files in /var/lib/moi/state` | 3 | Change: `the history of this server in /var/lib/moi/state: none → a first snapshot: N files of its setup`; undo: `moi uninstall` asks whether the history goes |
| src/cli.rs:2709 | `moi.service installed and started (… daemon)` | 1, 3 | Change (in `init::install_service`): `the service moi.service (/etc/systemd/system/moi.service): none → enabled at boot and running: … daemon`; why: what the service does; undo `moi uninstall` |
| src/cli.rs:2712 | `not checked, because they did not answer (their probes are comments in [checks.services]):` | 1 | `These apps did not answer when moi asked them just now, so moi does not ask them whether they are well yet (their lines in [checks.services] of /etc/moi/moi.toml start with #; take it away once they answer):` |
| src/cli.rs:2748 | `left open:` | — | unchanged (every line under it now names the command that goes on) |
| src/cli.rs:2754 | `next:` + `moi audit …`, `less …/CONTEXT.md`, `moi monitors sync --dry-run …` | 1 | adds `moi   how the server is, at a glance`; `less …   this server, described for an AI assistant` |
| src/cli.rs:2562 | `and {path} would be written` (dry run) | 3 | `would change {path}: none → the firewall's rules as they are now…` (`Change::would`), the same for moi.toml, secrets.toml and moi.service |
| src/cli.rs:2564 | `and `moi init` would then ask about: server, network, …` | 1 | `and `moi init` would then ask about:` + one line per group with what it is |

### moi init — the server group (src/init/groups.rs, src/init.rs)

| Where | Before | Fails | Now |
|---|---|---|---|
| src/init/groups.rs:378 | `This server has, and moi.toml does not:` + list | 1 | Question "What this server has that moi does not check yet"; Now: the list; If yes: added to moi.toml, checked from the next round, problems on the screen and in Kuma; If no: unchecked, a failing disk or stopped container is not noticed, asked again; Undo: `moi undo` lists it once it is done, with the code that undoes it |
| src/init/groups.rs:382 | `Take them into moi.toml?` | 1 | `Check them? [Y/n]` |
| src/init/groups.rs:388 | `N settings added` | 3 | Change: `the checks in /etc/moi/moi.toml: not checked: … → checked` |
| src/init/groups.rs:372, 391 | `N things of this server are not in moi.toml: `moi init` …` | 1 | `N things of this server not checked yet (…list…): `moi init server` at a terminal asks` |
| src/init.rs:386 (additions) | `[checks.resources] is not enabled` | 1 | `the check of processor, memory and temperature is off ([checks.resources])` |
| src/init.rs:389 | `[checks.storage] is not enabled` | 1 | `the check of disks and how full they are is off ([checks.storage])` |
| src/init.rs:395 | `checks.storage.disks: { device = …, type = … } is not checked` | 1 | `the disk /dev/sda is not checked for health (SMART)` |
| src/init.rs:402 | `checks.storage.mounts: "/mnt/x" is not checked` | 1 | `the mount /mnt/x is not watched for space` |
| src/init.rs:409 | `[checks.services] is not enabled (containers are running here)` | 1 | `containers run here, and the check that they keep running is off ([checks.services])` |
| groups.rs server_look | `atlas: checks resources, storage; N mounts and M probes watched` | 1 | `atlas: moi checks processor, memory and temperature, disks, containers; N mounts watched for space and M apps asked whether they are well` |
| src/init/observed.rs:93 | `[That is not it: …]On which port is AdGuard Home's web page? (Enter to skip):` | 1 | Question "The port of AdGuard Home's web page"; Now: it runs in <container>, its owner chooses the port, not on 80, 3000 or 8080 (or: that is not it: …); Typed: moi asks it there and checks it there from now on; If empty: not checked yet, its line is a comment; prompt `Port:` |
| src/init.rs:622 | `The login you sign in to Uptime Kuma's web page with (…). Uptime Kuma username (Enter to skip):` | 1 | Question "Your login to Uptime Kuma"; Now: Kuma runs at <url>, moi signs in to keep the monitors (or: Kuma refused the login just typed (why)); Typed: the username, no two-factor, password next; If empty: no login kept, `moi monitors sync` asks; Undo: `moi init monitors` |
| src/init.rs:632 | `Uptime Kuma password (not shown as you type):` | 1 | Secret question "The password of <user> in Uptime Kuma": tried at once, kept in secrets.toml (root only) |
| src/init.rs:537 | `systemctl … failed: …` | — | unchanged |
| src/init.rs:544 | `moi is not installed where a service can start it: …` | — | unchanged |
| src/init/edit.rs:191 | `{config} was left as it was: with the change moi would not accept it (…)` | 1 | `{config} was left as it was, because with this change it would not load (…); nothing else changed. `moi config check` says what the file holds now` |

### moi init — the shared network (src/init/groups.rs, src/network.rs)

| Where | Before | Fails | Now |
|---|---|---|---|
| src/init/groups.rs:600 | `Your containers share `web` (the proxy, whoami, …). Use it?` | 1 | Question "The Docker network your apps share: web"; Now: the reverse proxy, whoami, … are on it; If yes: the proxy reaches every app on it by name, apps get names at home through it, what moi installs joins it, nothing changes now; If no: moi offers its own network `moi`; Undo `moi init network`; `Use web? [Y/n]` |
| src/init/groups.rs:607–611 | `Several networks could be the one your containers share:` + list + `Which one? Its number or name [1]:` | 1 | Question "Which Docker network your apps share" with the numbered list in Now; If empty: the first; prompt `Its number or name [1]:` |
| src/init/groups.rs:711/714 | `No bridge network is shared by your containers (…). Use the network `moi` that is there? / Create one named `moi`?` | 1 | Question "A Docker network for your apps to share"; Now: why; If yes: moi makes a bridge network `moi`, the proxy joins, apps offered next, no container restarts; If no: nothing shared, no names at home; Undo: `moi undo` lists it once it is done, with the code that undoes it; `Make moi? [Y/n]` (or "Use moi?") |
| src/init/groups.rs:633 | `made the network {name}` | 3 | Change (network::create): `Docker network moi: none → a bridge network, marked as moi's, that the proxy and the apps share`; undo `moi undo <code>` removes the network moi again, once nothing is on it |
| src/init/groups.rs:635 | `{name} is not a bridge network: the server cannot reach containers on it, so it cannot be the shared one` | 1 | … `` `moi init network` chooses another`` |
| src/init/groups.rs:643 | `no shared network is chosen: `moi init` asks which` | 1 | `no Docker network is chosen for your proxy and apps to share, so no app gets a name at home: `moi init network` at a terminal asks which` |
| (new) | — | 3 | Change: `the shared network (network.shared in /etc/moi/moi.toml): none → web` |
| src/init/groups.rs:653 | `put {name} on {shared}` | 3 | Change (network::connect): `container traefik: not on web → on web as well`, why, undo `moi undo <code>` takes the container traefik off the network web again |
| src/init/groups.rs:665 | `Left as they are (they publish no port and are on their own project's network only): …` | 1 | `Left alone, because whoever set them up kept them private (…): …. `moi route list` shows them, and how to give one a name at home.` |
| src/init/groups.rs:674–676 | `These have a web page and are not on web: supabase-pooler` + `Connect them to web? moi connects them again whenever they are recreated.` | 1 | Question "Apps with a web page that are not on web"; Now: one line each `wiki (image requarks/wiki): a web page on port 3000; on wiki_default` (a known app by its name); If yes: connected as well, nothing restarts, the proxy reaches it, a name at home like wiki.home, reconnected when made again, its name in network.connect; If no: proxy does not reach them, no name at home; say no for a container that only serves programs or is private on purpose; Undo: `moi undo` lists it once it is done, with the code that undoes it; `Connect it/them to web? [Y/n]` |
| src/init/groups.rs:682 | `{c} could not be connected: {e}` | 1 | `{c} could not be connected to web ({e}): the proxy does not reach it. `moi init network` tries again.` |
| src/init/groups.rs:690 | `connected: …` | 3 | Changes: one per container (network::connect), and `the containers moi keeps on web (network.connect in …): … → …` |
| src/init/groups.rs:691 | `To make it permanent without moi, add to each one's compose file:` | 1 | `moi keeps them connected. To have Docker do it without moi, add these lines to each one's compose file:` |
| src/init/groups.rs:697 | `not on web, with a web page: …: `moi init` connects them` | 1 | `… have a web page and are not on web, so the proxy does not reach them and they have no name at home: `moi init network` at a terminal asks to connect them` |
| groups.rs network_look | `no shared network is chosen` / `not on web, with a web page: …` | 1 | `no Docker network is chosen for your proxy and apps to share` / `wiki has a web page and is not on web, so the proxy does not reach it` |
| src/network.rs:321 | `the shared network {n} is gone, and moi did not make it` | 1 | `…, so it does not make it again: the proxy no longer reaches the apps on it by name. `moi init network` chooses or makes another` |
| src/network.rs:337 | `{c} could not be put on {n}: {e}` | 1 | `{c} could not be put back on {n} ({e}): the proxy does not reach it until it is; `moi init network` tries again` |
| src/network.rs (daemon's job, keep) | only `network: put X back on web` in the journal | 3 | Change per reconnection: `container X: not on web → on web as well; because the reverse proxy reaches the apps through web, and it had been made again without it` (or moi installed it / you said yes in `moi init`); network made again: Change `Docker network web` |
| src/network.rs compose_lines | `X: started without compose; give it `--network web` where it is started` | 1 | `X: started without compose: add `--network web` to the `docker run` that starts it` |
| § 4.2 | a pooler (Supavisor) counted as a web page | — | `apps::STORES` (Kind::Store): ClickHouse, Dragonfly, etcd, InfluxDB, KeyDB, MariaDB, Memcached, MongoDB, MySQL, PgBouncer, Pgpool-II, PostgreSQL, Redis, Supavisor, Valkey; `network::page` and init's probes consult it |

### moi init — the names of your apps (domain) (src/init/groups.rs)

| Where | Before | Fails | Now |
|---|---|---|---|
| groups.rs GROUPS | title `the public domain and the ending of names in the house` | 1 | `the names of your apps` |
| src/init/groups.rs:443 | `Every app with a web page gets a name on your home network, like jellyfin.home. What should these names end in (home, lan, internal or a word of yours)? [home]:` | 1 | Question "What the names of your apps at home end in"; Now: names at home only, today .home; Typed: home/lan/internal/your word, apps renamed within minutes, old names stop working; If empty: .home; Undo `moi init domain`; `Ending [home]:` |
| src/init/groups.rs:452 | `the ending `x` …` | 1 | `the ending `x` …: nothing was changed. Choose another, like home or lan: `moi init domain`` |
| src/init/groups.rs:454 | `names at home end in .lan` | 3 | Change: `the ending of names at home (routes.ending in …): .home → .lan: like jellyfin.lan` |
| src/init/groups.rs:463 | `Is there a domain of yours at Cloudflare for names that are reached from outside? Type it (like example.org; Enter for none):` | 1 | Question "A domain for names reached from outside your home"; Now: no public domain, apps reached at home only (or: names made in d); Typed: a domain at Cloudflare; nothing becomes public now; `moi route add <container>` gives one; catch-all asked next; `none` for none; If empty: none, not asked again; Undo `moi init domain`; `Your domain:` — asked in every run until answered |
| src/init/groups.rs:479 | `` `x` is not a domain: write it like example.org `` | 1 | `` `x` is not a domain name, so nothing was changed: type it as it is at Cloudflare, like example.com (`moi init domain`) `` |
| src/init/groups.rs:495 | `X is public in d: take it away first, on this server: moi route remove X` | 1 | `X is public in d, so the domain was not changed: people reach it there. Take it away first, on this server: …` |
| src/init/groups.rs:511 | `public names are made in d: `moi route add <container>` gives an app one` | 1, 3 | Change `the public domain (cloudflare.domain in …): none → d: public names are made in it` + `Nothing of yours is public because of this: no app has a public name in d yet, and no record at Cloudflare was made for one. `moi route add <container>` gives one app a public name, after asking who may open it.` |
| src/init/groups.rs:516 | `no public domain: nothing gets a public name` | 3 | Change `the public domain …: d → none: your apps are reached at home only` |
| src/init/groups.rs:534 | `kept: *.d has a record that is not moi's (…). Names in d without a record of their own go where it says, not to this server` | 1 | `Kept as it is: the catch-all record *.d at Cloudflare is not moi's (…). Every name in d without a record of its own goes where that record says, not to this server.` |
| src/init/groups.rs:536 | `*.d is not moi's: `moi init domain` … asks whether moi's record replaces it` | 1 | `the catch-all record *.d is not moi's: `moi init domain` on this server, at a terminal, asks whether moi's takes its place` |
| src/init/groups.rs:540 | `*.d has no record yet (…): `moi init` at a terminal makes it` | 1 | `the catch-all record *.d is not made yet (…): `moi init domain` on this server, at a terminal, makes it` |
| groups.rs domain_look | `no public domain` (under set, so never asked) | 1 | missing: `whether you have a domain for names reached from outside your home (none is set)`; set after a no: `no public domain, as you chose: your apps are reached at home only` |
| groups.rs domain_look | `public names are made in d` / `*.d leads to this server` / `*.d is a record of somebody else's, kept` / `*.d has no record that leads to this server` | 1 | `public names are made in d, one for each app you choose` / `the catch-all record *.d leads to this server` / `… is not moi's, and stays as it is` / `… does not lead to this server` |
| (new) | — | — | leave_open: `whether you have a domain for names reached from outside: `moi init domain` at a terminal, or `--domain example.com` (`--domain none` for none)` |

### moi init — the copy off this server, backups (src/init/groups.rs)

| Where | Before | Fails | Now |
|---|---|---|---|
| src/init/groups.rs:329 | `R2 was not set up: {e}\n`moi cloudflare r2` takes it up again.` | 1 | `The copy at Cloudflare R2 was not set up ({e}). The rest of `moi init` goes on; `moi cloudflare r2` tries again.` |
| src/init/groups.rs:334 | `the copy of the backups off this server: `moi cloudflare r2`, once backups are on` | 1 | `no copy of the backups off this server: once backups are on (`moi init backup`), `moi cloudflare r2` keeps one at Cloudflare R2` |
| src/init/groups.rs:747–751 | `What makes this server this server, to be kept every night:` + paths + `and a dump of every database. Media and downloads are never backed up.` | 1 | in the Question's Now |
| src/init/groups.rs:756 | `Where does the nightly archive go? Enter for X, `no` for no backups:` | 1 | Question "Nightly backups of this server"; Now: nothing backed up (or where they go); what is kept; Typed: a directory, every night at <schedule>, best on another disk, waits for its mount, R2 copy next; If empty: X; `no`: none, nothing kept if the disk fails; Undo `moi init backup`; `Where does the archive go? [X]:` |
| src/init/groups.rs:743/767 | `backups are not switched on: `moi init --backup-dir <directory>`, or `moi init` at a terminal` | 1 | `nothing on this server is backed up: `moi init --backup-dir <directory>`, or `moi init backup` at a terminal` |
| src/init/groups.rs:771 | `X is not a path from the root: backups were not switched on` | 1 | `X is not a directory from the root, so backups were not changed: type it like /mnt/backup/moi (`moi init backup`)` |
| src/init/groups.rs:793 | `backups are on: every night to X` | 3 | Change `backups ([backup] in …): none → every night at <schedule> to X (waits for /mnt to be mounted): <paths> and every database`; `no` while on: Change → off |
| groups.rs backup_look | `backups are not switched on` | 1 | `nothing on this server is backed up` |

### moi init — the screen at login (src/init/groups.rs)

| Where | Before | Fails | Now |
|---|---|---|---|
| src/init/groups.rs:830 (login::question) | `moi can greet you with its own screen when you log in…\nThis turns off the system's own text (…)\n`moi uninstall` puts it back.\nShow it at login? [Y/n]` | 1 | Question "moi's screen when you log in"; Now: the system's own text; If yes: moi writes /etc/profile.d/moi.sh, whoever logs in sees moi's screen + what it turns off here (from login::question); If no: the system's text stays, not asked again; Undo `moi init login` / `moi uninstall` |
| src/init/groups.rs:841 | `moi greets you at the next login; `moi` shows the same screen at any time` | 3 | Change `/etc/profile.d/moi.sh: the system's own text at login → moi's screen at every login` |
| src/init/groups.rs:846 | lines of login::remove | 3 | Change `/etc/profile.d/moi.sh: moi's screen → the system's own text again`; a file not put back: `not put back as it was: …` |
| src/init/groups.rs:853 | `whether moi's screen is shown at login: `moi init --login-screen`, or `moi init` at a terminal` | 1 | `whether moi's screen greets you at login: `moi init --login-screen`, or `moi init login` at a terminal` |

### moi init — the cleanup (src/init/groups.rs)

| Where | Before | Fails | Now |
|---|---|---|---|
| src/init/groups.rs:888 | `the check X does not run: {e}` | 1 | `moi's check X does not run yet ({e}), so nothing left over on this server is offered for removal now.` |
| src/init/groups.rs:893 | `the cleanup was not offered, because a check of moi's does not run yet: `moi clean` later` | 1 | `what is left over on this server was not offered for removal, because a check of moi's does not run yet: `moi clean` once `moi check` runs` |
| src/init/groups.rs:898 | `N things could not be removed: `moi clean` says why` | 1 | `… `moi clean` says why and asks again` |
| src/init/groups.rs:909 | `N things are left over (size): `moi clean` shows them and asks` | 1 | `N things are left over on this server, nobody's (size); nothing was removed: `moi clean` at a terminal shows them and asks` |
| src/init/groups.rs:922 | `May the daemon clear Docker's build cache, untagged images and finished task containers every week? It never touches an image an app could go back to.` | 1 | Question "Docker's leftovers, every week"; Now: what Docker keeps; If yes: removed every week (<schedule>), never an image a container could go back to, a volume or a running container; If no: nothing without you, `moi clean`; Undo `moi init cleanup`; nothing removed is kept |
| (new) | — | 3 | Change `Docker's leftovers (clean.weekly in …): → cleared every week / only when you say so` |
| src/init/groups.rs:925 | `whether the daemon may clear Docker's leftovers every week: `moi init --weekly-clean`, …` | 1 | `whether moi may clear Docker's leftovers every week: `moi init --weekly-clean`, or `moi init cleanup` at a terminal` |
| src/init/groups.rs:933 | `Backups are not switched on, so nothing that holds data is offered for removal.` | 1 | `Backups are off, so nothing left over that holds data is offered for removal: only what a backup has a copy of is.` |
| src/init/groups.rs:936 | `A full backup first: only what is backed up is offered for removal.` | — | `… only what a backup has a copy of is offered for removal.` |
| src/init/groups.rs:949 | `backup finished` | — | `The backup finished.` |
| src/init/groups.rs:951 | `The backup did not succeed (…), so nothing that holds data is offered for removal.` | 1 | `… `moi backup` tries again and says more.` |

### AdGuard Home's answers and the server's own DNS (src/house.rs), used by `moi init adguard` and the daemon

| Where | Before | Fails | Now |
|---|---|---|---|
| src/house.rs:235 | `AdGuard Home no longer answers X with A` | 3 | Change (Place::AdGuard) `DNS rewrite X: devices at home that ask for X get A → gone`; why: the address changed / nothing of moi's is called X |
| src/house.rs:252 | `AdGuard Home answers X with A` | 1, 3 | Change `DNS rewrite X: none → devices at home that ask for X get A, this server`; why: names at home end in .home / X stays at home on the way |
| src/house.rs:265 | `AdGuard Home answers X with A (it said B before; a copy is in the archive)` | 3 | Change with before B, after A, copy = the archive file, undo: `moi undo <code>` puts AdGuard Home's rewrite of X back to B |
| src/house.rs:274 | `kept: AdGuard Home answers X with B` | — | unchanged |
| own_dns (house.rs ~500) | `this server asks 9.9.9.9 and 1.1.1.1 itself (…/moi.conf)`, `/etc/resolv.conf leads to …` | 3 | Changes `/etc/systemd/resolved.conf.d/moi.conf` and `the link /etc/resolv.conf` with why and undo; nothing returned to print |
| code_put (house.rs ~400) | `code.home leads to https://…` | 3 | Change (Place::Proxy) `route code.home` |
| other problems (house.rs:193–282, 348–354) | unchanged | — | unchanged |

### moi init: the look (spec § 3.6)

| Where | Before | Fails | Now |
|---|---|---|---|
| src/init/groups.rs `step` | (none: groups were asked one after another with no frame) | 1, 2 | `── 3 of 9 · Title ──` (talk::step_header), the group's set lines, `to do: …` lines, its questions, then one line `✓ Title: what changed` or `· Title: nothing changed` (talk::step_done) |
| src/init/groups.rs `overview` | `  the server [server]: line; line; …` (all lines of every group) | 1 | `  ✓ The server [server]: first line…` / `  • Backups [backup]: what is to do…`, one per group, cut to the width; `--verbose` prints every line |
| src/cli.rs `next:` | fixed columns, 100+ wide | 3 | side by side where it fits, else the command and under it what it does |
| src/cli.rs unanswered, `left open:`, `next:` | no blank line before | — | a blank line before each, every statement wrapped to the width (`Session::tell`) |
| src/routes/lan.rs (route list) | `supabase-pooler: it publishes no port …` / `dokploy-postgres…: no web page was found on its ports` | 2 | `supabase-pooler: it is Supavisor, Supabase's pooler in front of its database: it has no web page` (apps::STORES) |

## moi init: passwords and keys, and one group at a time

### moi init — passwords and keys (src/init/credentials.rs, new)

| Where | Before | Fails | Now |
|---|---|---|---|
| new | (no such step: a stored token was tried group by group, each group for its own permissions) | 1, 2 | step 1 `── 1 of N · Passwords and keys moi keeps ──`: every credential, its state and every use with its group |
| new | — | 1 | `The Cloudflare API token` / `The R2 access keys` / `The Uptime Kuma login` / `The AdGuard Home login` / `The Beszel login` / `The healthchecks.io ping address` / `The mail service's key` (bold) |
| new | — | 1 | uses: `- this server's tunnel and its connector (moi-tunnel.service), which bring your public names here [domain; also moi route add, moi ssh up]`, `- the DNS records of your public names (the catch-all record, ssh., devbox.) [domain; …]`, `- the sign-in in front of your public names (Cloudflare Access), so that only you open what is yours [domain; …]`, `- moi's R2 buckets: the copy of the backups, and the links for AI chats [r2; also moi cloudflare r2]`, `- reading R2's usage, to stay inside Cloudflare's free limits [r2; also moi backup]`; R2 keys: `the copy of the backups in moi's R2 bucket: written every night, read to restore [r2; …]`, `the links to this server's description for AI chats [r2; also moi context share]`; Kuma: `making and keeping Uptime Kuma's monitors of your apps, checks and backups [monitors; …]`, `where alerts go, the watchdog and the status page in Uptime Kuma [monitors; …]`; AdGuard: `the names of your apps at home (like jellyfin.home), kept as DNS rewrites in AdGuard Home [adguard; also moi route]`; Beszel: `adding this server and the devbox to Beszel's graphs [beszel; also moi devbox up]`; ping: `the watchdog: Uptime Kuma pings it every minute, and healthchecks.io tells you when the whole server is down [monitors]`; mail: `sending alerts by email, through Uptime Kuma's email notification [monitors; also moi monitors test]` |
| new | — | 1 | states: `✓ stored, tested just now: it may do all this run needs it for (domain, r2)[; it lacks …, which this run does not need]`, `! stored, tested just now: the token lacks … (for domain), and … (for r2)`, `! stored, and it does not work: …`, `✓ stored; nothing this run sets up uses it, so it was not tested`, `· not stored: asked for when you say yes to what needs it, from step N (domain) on`, `· not stored, and nothing on this server uses it yet`, `! not stored, and what this server uses needs it (domain, r2)`, `· not stored yet: made or asked for in step N (group)`, `· not used on this server`, `! <setting> refers to <secret>, which is not stored`, `✓ stored, tested just now: Uptime Kuma takes it` / `! stored, and Uptime Kuma did not take it: …; step N (monitors) asks for a new one`, `✓ stored, tested just now: healthchecks.io answers it` / `! … does not answer it: …`, `✓ stored; tried when moi signs in to AdGuard Home[, in step N (adguard)]`, same for Beszel, `✓ stored; tried by every night's backup and by \`moi context share\``, mail: `· never on this server: Uptime Kuma keeps it in its email notification[, which step N (monitors) sets up]; \`moi monitors test\` sends a test through it` |
| src/cli.rs:2607 (`secret::ask_for_missing` before the overview) | `The secret NAME (for …)` … `nothing is stored, and the command stops: … refers to NAME and cannot be read without it.` | 1 | asked in this step, after the list: If empty `nothing is stored, and <groups> stay open: what uses it cannot work without it.` |
| new | — | 1 | `Left out, and what stays open because of it: the Cloudflare API token: domain, r2; NAME: monitors.` |
| new | — | 3 | closing line `✓ Passwords and keys moi keeps: what was typed is stored` or `· …: nothing changed` |
| new | — | 1 | left open: `the Cloudflare API token does not yet do what domain, r2 need: \`moi init domain r2\` at a terminal shows how to give it that` |

### The token question (src/cloudflare/token.rs)

| Where | Before | Fails | Now |
|---|---|---|---|
| src/cloudflare/token.rs:120 | `the token lacks A, and B` (only what the current step needed; R2 and Analytics kept back in `later`) | 1 | `the token lacks A (for domain), and B (for r2)`; what the run does not need is said too: `; it also lacks C (for r2), which this run does not need` (`Trial::why_not_for`) |
| src/cloudflare/token.rs:192 | `{why}.\n<howto>(Changing the permissions of a token you have works too: then type the same one.)\nCloudflare API token (not shown as you type):` | 1, 2 | stored and lacking: Question "The Cloudflare API token moi has", Steps "At Cloudflare: give the token moi has N more permissions (its value stays the same)" (exactly the run's missing rows; "not Roll: Roll makes a new value…"; Then: `press Enter at the question below: moi keeps the value it has and tests the token again, on everything this run needs it for.`), `Or, instead:` a new token for the run; Now `{why}. The token moi has: <its name, or how to find it>. It may: …. But the token lacks … (for domain) …`; prompt `Cloudflare API token (Enter: test the one moi has again; skip: leave it for now):`; If empty `moi tests the token it has again, and asks again while it still lacks something: after an Edit at Cloudflare its value is the same, so nothing needs typing.`; asked again (Now starts `Tested again just now:`) until good or `skip` |
| src/cloudflare/token.rs:192 | (same) | 1, 2 | nothing stored: Question "A Cloudflare API token for moi", Steps "At Cloudflare: make an API token called “moi (atlas): r2”" (or “moi (atlas)” for all), If empty `nothing is stored and nothing changes at Cloudflare; what needs the token is left open, and moi says which.` |
| src/cloudflare/token.rs:88 | `Open this link: it is Cloudflare's "Create Token" page with the permissions filled in. … Continue → Create Token` | 2 | `1. Open the page "My Profile → API Tokens": https://dash.cloudflare.com/profile/api-tokens 2. Click Create token. Token name: moi (atlas): r2. Then, below the templates, click Start from scratch. 3. Under Permissions, make one row for each of these … 5. Click Continue to summary, then Create token …` (labels checked against developers.cloudflare.com, 2026-12); `Or, instead:` the link with only the run's permissions, named after the run |
| new | — | 1 | the typed token stored: change `secret cloudflare_api_token in /etc/moi/secrets.toml: none / the token before (not shown) → the token typed (not shown); because the token typed passed moi's trial; undo: \`moi secret set cloudflare_api_token\` puts another value in its place` |

### moi init <group> (src/cli.rs, src/init/groups.rs)

| Where | Before | Fails | Now |
|---|---|---|---|
| src/cli.rs:591 | `Groups to ask about again, also what is set: server, network, … (what \`moi init\` asks for at a terminal, typed here)` | 1 | `Groups to set up, and nothing else (also what is set is asked again): server, network, …; without any, everything missing` |
| new | (named groups ran with every missing group) | 1 | end of run: `still missing: r2, monitors: moi init` (`--json`: `still_missing`) |
| new | — | 1 | a group another named group needs first: `Beszel needs this first (no Docker network is chosen for your proxy and apps to share): moi asks only that, and nothing else of this group (\`moi init network\` asks all of it).` |
| new | (a no to connecting was asked again every run) | 1, 3 | under what is set: `not connected: supabase-pooler, as you chose`; change `the containers moi leaves off homelab, as you chose (in moi's database /var/lib/moi/moi.db): none → supabase-pooler; because you said no to connecting them; undo: \`moi init network\` asks about them again` |

## moi init monitors and moi monitors

### moi init monitors — what is set and missing (src/init/monitors.rs `standing`)

| Where | Before | Fails | Now |
|---|---|---|---|
| src/init/monitors.rs:150 | `Uptime Kuma runs here and is not set up` | 1 | `Uptime Kuma runs here, and moi makes no monitors in it yet` |
| src/init/monitors.rs:152 | `no Uptime Kuma: nobody is told when something breaks` | — | unchanged |
| src/init/monitors.rs:159 | `Uptime Kuma at {place}, signed in as {user}` | — | unchanged |
| src/init/monitors.rs:162 | `no Uptime Kuma login: moi cannot make its monitors` | 1 | `no Uptime Kuma login: moi cannot make or keep its monitors` |
| src/init/monitors.rs:169-171 | `alerts go to …` / `alerts go through …` | — | unchanged |
| src/init/monitors.rs:177-181 | `a watchdog at healthchecks.io` / `no watchdog, as you chose` / `no watchdog: … nobody is told` | — | unchanged |
| src/init/monitors.rs:185 | ``the status page `moi` `` | 1 | `the status page /status/moi in Uptime Kuma` |
| src/init/monitors.rs:186 | `whether there is a status page` | 1 | `whether Uptime Kuma shows a status page (one page of how this server is, for whoever has its address)` |

### moi init monitors — Uptime Kuma: use the one that runs, or install one

| Where | Before | Fails | Now |
|---|---|---|---|
| src/init/monitors.rs:291 | `An Uptime Kuma is there (the container X) and does not run: moi installs no second one.` | 1 | `Uptime Kuma is installed here (the container X) but is not running. moi uses the one you have and installs no second one.` |
| src/init/monitors.rs:293 | open: `… does not run: start it, then `moi init`` | 2 | open: ``Uptime Kuma (the container X) is stopped, so moi made no monitors: start it (`docker start X`), then `moi init monitors` `` |
| src/init/monitors.rs:297 | `Uptime Kuma runs here ({url}). May moi make its monitors there? [Y/n]` | 1 | Question "Uptime Kuma at {url}"; Now: runs on this server (in the container X) and has no monitors of moi's; If yes: moi signs in and makes its monitors (checks, containers, backups…), yours stay, it asks before touching one of yours; If no: no monitors, nobody told, `moi status` and the screen say so, `moi init monitors` asks again; Undo: `moi uninstall` offers to delete every monitor moi makes (each carries the tag `moi`), `moi monitors list` names each, and `moi monitors manual` with its name makes one yours. Prompt `May moi make its monitors there? [Y/n]` |
| src/init/monitors.rs:301-302 | (silent `s.set`) | 3 | Change (Server) `/etc/moi/moi.toml [monitors.kuma] container/url: none → …`; why "you said yes to making monitors in the Uptime Kuma that runs here" |
| src/init/monitors.rs:308 | open: ``… not set up: `moi init` at a terminal asks`` | 1 | ``Uptime Kuma runs here and moi makes no monitors in it yet: `moi init monitors` at a terminal asks`` |
| src/init/monitors.rs:318 | `An Uptime Kuma is there (the container X) and has no address moi can reach: moi installs no second one.` | 1 | `Uptime Kuma runs here (the container X), but moi cannot reach it: it has no address on a network of this server's. moi installs no second one.` |
| src/init/monitors.rs:320 | open: `… put it on the shared network, then `moi init`` | 2 | ``… cannot be reached by moi: connect it to the shared network (`docker network connect <network> X`), then `moi init monitors` `` |
| src/init/monitors.rs:325 | open: `no Uptime Kuma: … (it is installed on the shared network, which `moi init` asks for first)` | 1 | ``no Uptime Kuma: …. It is installed on the network your apps share, which `moi init network` sets first`` |
| src/init/monitors.rs:331 | `moi's Uptime Kuma in … did not answer the last time: it is started again and waited for` | — | unchanged |
| src/init/monitors.rs:336 | open: ``no Uptime Kuma: …: `moi init` installs it`` | 1 | ``…: `moi init monitors` installs it`` |
| src/init/monitors.rs:340 | `No Uptime Kuma runs here. It is what watches this server's checks and tells you when one fails.\nInstall it (image:version, in dir, on the network N)? [Y/n]` | 1 | Question "Uptime Kuma, installed by moi"; Now: none runs, nothing watches checks, containers or backups from outside them; If yes: moi writes {dir}/compose.yaml, starts uptime-kuma (image:version) on the network N, data in {dir}/data (backed up nightly), makes its first user and moi's monitors; If no: nothing installed, `moi status`, `moi audit`, the screen say so; Undo: `moi uninstall` asks whether to remove the apps moi installed, data last |
| src/init/monitors.rs:349 | `No Uptime Kuma, so …. … until you run `moi init` again.` | 1 | ``… until you run `moi init monitors` again.`` |
| src/init/monitors.rs:353 | open: ``…: `moi init` at a terminal installs it`` | 1 | ``…: `moi init monitors` at a terminal installs it`` |
| src/init/monitors.rs:358 | task `installing Uptime Kuma` | — | unchanged |
| src/init/monitors.rs:368 | (silent `s.set`) | 3 | Change (Server) `/etc/moi/moi.toml [monitors.kuma] container: none → uptime-kuma`; why "you said yes to installing Uptime Kuma" |
| src/init/monitors.rs:370 | `installed Uptime Kuma {version} in {dir}` | 1, 3 | Change (Server) `the container uptime-kuma: none → Uptime Kuma {version}, data in {dir}/data` with why and undo (src/monitors/install.rs) |
| src/init/monitors.rs:379 | `{dir} is backed up with the rest every night` | 1 | `Uptime Kuma's monitors and history are part of this server: they are backed up with the rest each night` |
| src/init/monitors.rs:390 | open: `Uptime Kuma's container has no address now: `moi init` once it runs` | 1 | ``Uptime Kuma's container has no address now (it is not running): `moi init monitors` once it runs`` |

### moi init monitors — the login

| Where | Before | Fails | Now |
|---|---|---|---|
| src/init/monitors.rs:398 | `Uptime Kuma is new and needs its first user. moi makes the password. The user's name [admin]:` | 1 | Question "Uptime Kuma's first user"; Now: Kuma at {url} is new and has no user, whoever opens it first could make one; Typed: moi makes the user with a long random password, shows it once, keeps both (name in moi.toml, password in secrets.toml as kuma_password); If empty: admin; Undo: none needed: the user is Uptime Kuma's first and yours, when you change its password there, `moi secret set kuma_password` gives moi the new one. Prompt `The user's name [admin]:` |
| src/init/monitors.rs:401 | open: `Uptime Kuma has no user yet: `moi init` at a terminal makes one` | 1 | ``Uptime Kuma has no user yet, and anyone who opens its page could make one: `moi init monitors` at a terminal makes it`` |
| (new) | — | 3 | task `making Uptime Kuma's first user`; Change (Kuma) `the user {user}: none → signs in with the password shown below, kept in secrets.toml as kuma_password` |
| src/init/monitors.rs:408 | `Uptime Kuma's user is X. Its password, shown this once (it is kept in … as kuma_password):\n  P` | 2 | `Uptime Kuma's user is X. Its password, shown this once (sign in at {url} with it; it is also kept in … as kuma_password):\n  P` |
| src/init/monitors.rs:417 | open: `Uptime Kuma does not answer ({why}): `moi init` once it does` | 1 | ``Uptime Kuma at {url} does not answer ({why}): `moi init monitors` once it does`` |
| src/init/monitors.rs:428 | ``Uptime Kuma refuses the login moi has ({why}): `moi monitors sync` asks for the new one`` | 1 | ``Uptime Kuma refuses the login moi has ({why}), so moi's monitors are not kept right: `moi monitors sync` at a terminal asks for the new one`` |
| src/init/monitors.rs:430 / 444 | ``no Uptime Kuma login: `moi monitors sync` asks for it`` | 1 | ``moi has no Uptime Kuma login, so it made no monitors: `moi monitors sync` at a terminal asks for it`` |
| src/init/monitors.rs:435 | `Uptime Kuma refuses the login moi has ({why}).` | 1, 2 | Steps "Signing in to Uptime Kuma" (`monitors::login_steps`): the username and password you sign in with at {url}; forgot it: `docker exec -it {container} bash`, then `npm run reset-password`; careful: two-factor sign-in; then Question::text "Uptime Kuma's username" and Question::secret "Uptime Kuma's password" (`monitors::sign_in`), the try inside task `signing in to Uptime Kuma` |
| src/init/monitors.rs:440 | `Uptime Kuma login kept: the username in moi.toml, the password in secrets.toml` | 3 | Change (Server) `Uptime Kuma's login, kept by moi: none → user X in /etc/moi/moi.toml, its password in /etc/moi/secrets.toml (kuma_password)`; why "you typed it, and Uptime Kuma accepted it"; undo ``moi secret unset kuma_password`` |

### moi init monitors — where alerts go

| Where | Before | Fails | Now |
|---|---|---|---|
| src/init/monitors.rs:471 | open: `nobody is told…: Uptime Kuma could not be asked ({why})` | 1 | ``…: Uptime Kuma could not be asked which alerts it has ({why}): `moi init monitors` once it answers`` |
| src/init/monitors.rs:495-506 | `How should this server tell you when something is wrong?` + numbered list + `Uptime Kuma already has these, which moi can use…` + `Your answer, or several with commas [3]:` | 1 | Question "Where this server's alerts go" via `talk::ask_choice`: options `Email`, `Phone`, `Both: email and phone`, `Not now`, then each of Kuma's own `"Name" (type), as it is in Uptime Kuma`; Now: what each way is (Email through a mail service you have, tested; Phone: a push to the free ntfy app on a topic moi makes, tested; a notification in Kuma used as it is) and where alerts go now; If empty: both; Undo: `moi init monitors` asks again, moi's notifications stay in Kuma until deleted there |
| src/init/monitors.rs:513 | `{…}: `moi init --alerts email|phone|both|none`, or `moi init` at a terminal` | 1 | ``…: `moi init monitors --alerts email|phone|both|none`, or `moi init monitors` at a terminal`` |
| src/init/monitors.rs:519 | `Uptime Kuma has no notification named "X"` | 2 | `Uptime Kuma has no notification named "X" (it has: …). Give the name as Uptime Kuma shows it under Settings, Notifications` |
| src/init/monitors.rs:539 | ``an alert could not be set up, so … that way: `moi init` asks again`` | 1 | ``…: `moi init monitors` asks again`` |
| src/init/monitors.rs:552 | ``Not now: …. … until you choose: `moi init`.`` | 1 | ``… until you choose: `moi init monitors`.`` |
| src/init/monitors.rs:556 | (silent `s.set` notifications = []) | 3 | Change (Server) `[monitors.kuma] notifications: … → none: moi no longer sets them`; why "you said not now" |
| src/init/monitors.rs:557 | `moi's monitors keep the notifications they have in Uptime Kuma until you take them off there.` | — | unchanged |
| src/init/monitors.rs:563-564 | `every monitor of moi's alerts through: …` | 3 | Change (Server) `[monitors.kuma] notifications: before → after`; why "your answer to where alerts go: every monitor of moi's alerts through these" (the summary says it, not a second line) |
| src/init/monitors.rs:572 | `Should monitors made in Uptime Kuma from now on, by you or by other tools, get these too (Kuma's "Default enabled")? The monitors that are there keep what they have. [y/N]` | 1, 2 | Question "Alerts on monitors made from now on"; Now: N alerts through …, monitors others make get no notification unless ticked; If yes: "Default enabled" on for each, monitors there keep theirs; If no: a monitor you make alerts nobody until ticked; Undo: `moi undo` lists it once it is done, with the code that undoes it. Prompt `Turn on "Default enabled" for them? [y/N]` |
| src/init/monitors.rs:578 | `default for new monitors: …` | 3 | Change (Kuma) per notification `the notification "X": Default enabled: off → Default enabled: on` |
| src/init/monitors.rs:580 | `could not make them the default for new monitors: {why}` | 1 | `Uptime Kuma did not turn on "Default enabled": {why}. New monitors get no alerts until you tick them on each.` |
| src/init/monitors.rs:615 | task `sending a test {what}` | — | unchanged |
| src/init/monitors.rs:621 | `Uptime Kuma could not send the test {what}: {why}` | — | unchanged |
| src/init/monitors.rs:625 | `A test {what} went to {to}. Did it arrive? [Y/n]` | 1 | Question "The test {what} to {to}"; Now: Kuma just sent it, the way it will send an alert; If yes: saved in Kuma, every monitor of moi's alerts through it; If no: nothing saved, moi asks again, {what to look at}. Prompt `Did it arrive? [Y/n]` |

### moi init monitors — email

| Where | Before | Fails | Now |
|---|---|---|---|
| src/init/monitors.rs:638-643 | `Email. Which mail service sends it?` + list + `Your answer [1]:` | 1 | Question "The mail service that sends alerts" via `ask_choice` (Resend, Brevo, SMTP2GO, Mailjet, Gmail, `Another mail server: you give its name, port and login`); Now/If yes/Undo; prompt `Which one sends them?` |
| src/init/monitors.rs:657 | `{name}: {host}, port {port}.` | 2 | Steps "At {service}: what moi needs to send alerts by email": why (costs and free tier, page), `Sign in at {service} (make an account if you have none).`, the service's own steps, `Make the {key} there …:` with the page on its own line, careful `Copy it as soon as it is shown.`; check: a test email, asked whether it arrived; fails: spam folder, verified sender |
| src/init/monitors.rs:660 / 693 | `Send from (the address alerts come from):` | 1 | Question::text "The sender of alerts"; Now: the service sends only from an address (or domain) verified there; prompt `Send from:` |
| src/init/monitors.rs:670 | `The {key}, made at {page}\n(not shown as you type):` | 2 | Question::secret "{service}'s login for its mail server" (Gmail: app password; Resend: user `resend`, the API key), Now names the page, If yes: kept in Kuma's notification; Undo: none from moi: the key is yours, made at {service}, deleted there, it stops working at once, and moi keeps it nowhere |
| src/init/monitors.rs:672 / 697 | `Send to (where you read mail):` | 1 | Question::text "Where alerts go"; prompt `Send to:` |
| src/init/monitors.rs:678 | `The mail server's name:` | 1 | Question::text "Your mail server", `Its name (smtp.example.com):` |
| src/init/monitors.rs:683 | `Its port (465 for TLS from the start, 587 for STARTTLS) [465]:` | 1 | Question::text "The port of {host}"; Now: 465 TLS from the start, 587 STARTTLS; `Its port [465]:` |
| src/init/monitors.rs:687 | `The login at it:` | 1 | Question::text "Your login at {host}", `The login:` |
| src/init/monitors.rs:689 | `The password for it (not shown as you type):` | 1 | Question::secret "The password for {user} at {host}", `Paste it:` |
| src/init/monitors.rs:704 | `That is not an email address.` | 1 | `That is not an email address (it has no @): no email is set up.` |
| src/init/monitors.rs:710 | `Look in the spam folder, and check that the sender is verified at the mail service.` | 1 | `No email set up: look in the spam folder, and check that the sender is verified at the mail service.` |
| (new) | — | 3 | Change (Kuma) `the notification "Email (moi)": none (or moi's as it was) → email from A to B through host:port`; why "you chose email, and the test arrived"; undo: `moi undo <code>` deletes Uptime Kuma's notification "Email (moi)" again (where moi's was there before: `moi init monitors` sets it again as you want it) |

### moi init monitors — the phone (ntfy)

| Where | Before | Fails | Now |
|---|---|---|---|
| src/init/monitors.rs:729 | `The phone, through the ntfy app. Its server (Enter for https://ntfy.sh, or the address of your own):` | 1 | Question::text "The ntfy server that sends pushes to the phone", `Its address [https://ntfy.sh]:` |
| src/init/monitors.rs:738 | `That is not an address: it starts with https://` | 1 | `That is not an address (it starts with https://): no phone alerts are set up.` |
| src/init/monitors.rs:743 | `An access token for it (Enter for none; not shown as you type):` | 1 | Question::secret "An access token for {server}", `Paste it (Enter for none):` |
| src/init/monitors.rs:760-765 | `Subscribe to this topic in the ntfy app on your phone (the + button, "Subscribe to topic"):` / `  server … (tick "Use another server")` / `or open {address} on the phone, or scan this:` | 2 | Steps "On your phone: this server's alerts in the ntfy app": why (free app, a topic nobody can guess), `Install the app ntfy: from Google Play or F-Droid on Android, from the App Store on an iPhone.`, `Open it, tap + to add a topic, and type this topic:` + topic on its own line, (own server) `Tick "Use another server" and type this server:` + server, `Tap Subscribe.`, careful `Keep the topic to yourself.`; instead (Android): `ntfy://host/topic` on its own line; QR of that link; `(In a browser, {address} shows the topic's pushes too.)` |
| src/init/monitors.rs:769 | `Whoever knows the topic's name can read these alerts: it is not shown again, and it is not the one devbox uses.` | 2 | in the careful step: `whoever knows the topic's name can read these alerts and send to it: do not share it or post a screenshot of it. It is not shown again` |
| src/init/monitors.rs:771 | `Enter when the phone is subscribed:` | 1 | Question::text "The phone"; Now: the topic waits for a phone; prompt unchanged |
| (new) | — | 3 | Change (Kuma) `the notification "Phone (moi)": none → a push through {server} to the topic this server has (not shown)`; why "you chose the phone, and the test push arrived" |

### moi init monitors — the watchdog

| Where | Before | Fails | Now |
|---|---|---|---|
| src/init/monitors.rs:800 | `Uptime Kuma already pings a watchdog at healthchecks.io: it is left as it is.` | 1 | Question "The monitor "{theirs}" in Uptime Kuma" / `Let moi take it over?` (default yes; see [From the later QA pass](#from-the-later-qa-pass)) |
| src/init/monitors.rs:802 | (silent `s.set` expect_watchdog) | 3 | Change (Server) `[monitors.healthchecks] expect_watchdog`; why "Uptime Kuma has a watchdog monitor of yours: moi warns when it is paused or gone" |
| src/init/monitors.rs:809 | `{file} is empty: no watchdog was set up` | 2 | ``{file} is empty: no watchdog was set up. Put the ping address of your healthchecks.io check in it (https://hc-ping.com/…), or run `moi init monitors` at a terminal`` |
| src/init/monitors.rs:812 | `the watchdog's ping address does not work: {why}` | 2 | `the watchdog's ping address in {file} does not work: {why}. Copy it again from the check at healthchecks.io` |
| src/init/monitors.rs:817-818 | `A watchdog. When this server or Uptime Kuma itself is down, Uptime Kuma tells nobody.` / `Healthchecks.io can: …` | 2 | Steps "At healthchecks.io: a check that tells you when this server goes quiet": why; `Sign up, or sign in, at healthchecks.io:` + https://healthchecks.io; pricing page on its own line; `On the Checks page of your project, add a check, and give it the Name {server}.`; `Set its schedule: Period 1 minute, Grace Time 5 minutes.`; Integrations; careful `Copy the check's ping address: it starts with https://hc-ping.com/ …` |
| src/init/monitors.rs:823 / 843 | `The ping address (Enter for no watchdog; not shown as you type):` / `That one does not work: {why}.\n…` | 1 | Question::secret "The watchdog's ping address"; If empty: no watchdog, nobody told; on retry Now: `the last one does not work: {why}`; prompt `Paste it (Enter for no watchdog):` |
| src/init/monitors.rs:828 | open: ``no watchdog: `moi init` asks again`` | 1 | ``no watchdog: `moi init monitors` asks again`` |
| src/init/monitors.rs:851 | open: `no watchdog: on this server, at a terminal, moi init monitors asks for its ping address` | 1 | ``no watchdog: `moi init monitors` at a terminal asks for its ping address from healthchecks.io`` |
| src/init/monitors.rs:856 | `No watchdog: when this server or Uptime Kuma is down, nobody is told.` | — | unchanged |
| src/init/monitors.rs:862-863 | (silent secret and config writes) | 3 | Changes (Server) `/etc/moi/secrets.toml healthchecks_ping_url: none → the ping address (not shown)`, undo ``moi secret unset healthchecks_ping_url``; `[monitors.healthchecks] ping_url, expect_watchdog` |
| src/init/monitors.rs:867 | `The watchdog's address works. moi makes the monitor "…" that pings it every minute.\nIt alerts only if email or the phone is turned on for the check at healthchecks.io (Integrations).` | — | wording: `It tells you only if an email or phone is on for the check at healthchecks.io (Integrations).` |

### moi init monitors — making the monitors

| Where | Before | Fails | Now |
|---|---|---|---|
| src/init/monitors.rs:884 / 915 | ``moi's monitors were not made ({why}): `moi monitors sync` `` | 1 | ``…: `moi monitors sync` `` |
| src/init/monitors.rs:902 | task `monitors` | — | unchanged |
| src/init/monitors.rs:912 | ``some monitors wait for you: `moi monitors sync` says which, and asks`` | 1 | ``some monitors wait for you (one failed, or one of yours watches what moi's would): `moi monitors sync` says which, and asks`` |
| (the sync) | the plan was not shown | 1, 3 | every change the sync makes is a Change (see moi monitors sync) |

### moi init monitors — the status page

| Where | Before | Fails | Now |
|---|---|---|---|
| src/init/monitors.rs:933 | ``the status page was not looked at ({why}): `moi init` `` | 1 | ``…: `moi init monitors` `` |
| src/init/monitors.rs:939 | ``Uptime Kuma has a status page `moi`: it is left as it is.`` | 1 | `Uptime Kuma has a status page at /status/moi: moi leaves it as it is.` |
| src/init/monitors.rs:950 | `Make a status page: one page that shows how this server is, … (/status/moi in Uptime Kuma)? [y/N]` | 1 | Question "A status page"; Now: none, how the server is shows only behind Kuma's sign-in; If yes: {url}/status/moi, every monitor of moi's, grouped, to anyone with the address, yours from then on; If no: none, `moi init monitors --status-page` later; Undo: `moi undo` lists it once it is done, with the code that undoes it; `moi uninstall` also offers to remove it |
| src/init/monitors.rs:963 | ``whether there is a status page: `moi init --status-page`, or `moi init` at a terminal`` | 1 | ``…: `moi init monitors --status-page`, or `moi init monitors` at a terminal`` |
| src/init/monitors.rs:970-973 | `Its title [T]:` / `A line under the title (Enter for none):` / `A line at the bottom (Enter for none):` | 1 | Question::text "The status page's title" / "A line under the title" / "A line at the bottom of the page" with If yes where it shows |
| src/init/monitors.rs:991 | `made the status page "T" (/status/moi in Uptime Kuma). It is yours from here: moi never changes it.` | 3 | Change (Kuma) `the status page /status/moi: none → "T", …`; why "you said yes to a status page"; undo: `moi undo <code>` deletes the status page /status/moi again |
| src/init/monitors.rs:999 | ``the status page could not be made ({why}): `moi init` `` | 1 | ``…: `moi init monitors` `` |
| src/init/monitors.rs:1014 | `{name} was not made: a public name takes a public domain (`moi init domain` on this server) and an Uptime Kuma in a container moi knows.` | 1 | `… needs a public domain (…) and an Uptime Kuma in a container on this server.` |
| src/init/monitors.rs:1025 | `Give the page a public name, open to anyone? Only the page is reached through it, never Uptime Kuma's sign-in. [y/N]` | 1 | Question "A public name for the status page"; Now: no name on the internet, {domain} is your public domain; If yes: anyone reaches it at status.{domain} (asked next), through Cloudflare, only the page, never the sign-in or settings; If no: reached only where Kuma is; Undo ``moi route remove status.{domain}``. Prompt `Give it one? [y/N]` |
| src/init/monitors.rs:1030 | `The name [status.{domain}]:` | 1 | Question::text "The status page's public name", same prompt |
| src/init/monitors.rs:1063 | ``https://{name} is the status page, for anyone (`moi route test {name}`); nothing else …`` | 1 | ``https://{name} is the status page, for anyone; nothing else of Uptime Kuma is reached through it. `moi route test {name}` checks it from outside.`` |
| src/init/monitors.rs:1067 | `{name} has no route yet: {why}` | — | unchanged |
| src/init/monitors.rs:1069 | open: ``the status page's public name: `moi route add …` `` | 1 | ``the status page's public name {name}: `moi route add …` `` |

### moi monitors sync (src/monitors.rs plan, src/monitors/apply.rs, src/cli.rs)

| Where | Before | Fails | Now |
|---|---|---|---|
| src/monitors.rs:810-830 (render) | table `ACTION  MONITOR  TYPE  DETAIL` (`create  Dozzle  docker  container dozzle on docker host local`) | 1 | dry run: one `Change::would` line per step: `would change monitor "Dozzle": no monitor → docker monitor: container dozzle on docker host local; because the container dozzle is set to restart when it stops, so it should always run: this tells you when it does not`; a real run prints no table: each step is a Change (Kuma) recorded as it is made, in the summary and `moi log`, the daemon's job the same (src/monitors/apply.rs) |
| src/monitors.rs:595-648 (update details) | `name atlas: dozzle → Dozzle`, `interval 120 → 60`, `docker host → local` | 1 | before/after per setting, why per setting: name `moi's names have no server name in them: every monitor moi makes is this server's`; others `moi's monitors …; a change made in Uptime Kuma to a monitor of moi's is put back (`moi monitors manual {id}` makes it yours to change)`; `docker host {have} → {want}` |
| src/monitors.rs:657-668 (create details) | `expects a push every Ns`, `container X on docker host Y`, … | 1 | unchanged detail, plus why: what reports there (the check X, every backup, the weekly backup drill (a test restore), every snapshot, the container is set to restart, Dokploy's service, a public name, the devbox, its DNS record, the watchdog) |
| src/monitors.rs:742 | `made in an earlier run that lost Uptime Kuma's answer: finished now` | 1 | Change `monitor "X": without moi's tag → tagged `moi`: moi's; because an earlier run made it and lost Uptime Kuma's answer before it could mark it as moi's` |
| src/monitors.rs:774 | `check:storage is switched off` | 1 | `the check storage is switched off` (the owner keys named in words through `monitors::what`: the backup, the backup drill, the snapshot, the devbox, the devbox's DNS record, the public name X) |
| src/monitors.rs:779 | `the container X has been gone for 7 days` | QA pass 3, M | as a Change: `paused → gone; because you removed the container X: it has not been on this server for 7 days of moi looking, so it is not coming back` |
| (pause/resume) | `pause  X  docker  the container X is gone` | 1 | Change `watching → paused; because the container X has been gone for 10 minutes…` / `paused → watching; because the container X is back` |
| src/monitors.rs:498 | `Uptime Kuma already has "X", which moi did not make. It {why}. moi makes its own in any case, because only moi can feed it.\nReplace it (its history goes), or keep it as yours beside moi's? [r/K]` | 1 | Question "The monitor "X" in Uptime Kuma" via `ask_choice` (`Keep it as yours`, `Replace it with moi's`; `r` still picks replace); Now: a {kind} monitor moi did not make, it {has the name / checks the same}, moi wants its own for {what}, because {why}; If yes: a copy with every setting to /var/lib/moi/archive/kuma, deleted with its history, moi's takes its place; If no: stays, tag `manual`, never asked again (push: moi's made beside it, only moi sends it reports); Undo: ``moi monitors managed {id}``, or the copy in the archive |
| src/monitors.rs:503 | the same without "beside" `[r/K]` | 1 | as above |
| src/monitors.rs:878 | detail `kept as yours: tagged `manual`` | 1, 3 | Change `monitor "X": not moi's, never asked about → tagged `manual`: yours; because you said keep it` |
| (replace) | `replace  X …` | 1, 3 | Change `monitor "X": a {kind} monitor somebody made → deleted; moi's "X" in its place; because you said replace it…`, copy: `the old one is in /var/lib/moi/archive/kuma/…` |
| src/monitors.rs:908 | `beside the one of that name you keep` | 1 | Change after: `{kind} monitor: beside the one of that name you keep`; why `only moi can send its reports to a monitor, so moi's is made beside the one you keep; …` |
| (export) | (silent) | 3 | Change (Server) `the copy /var/lib/moi/archive/kuma/export-…json: none → every monitor and notification Uptime Kuma had before moi's first change` |
| src/cli.rs:1882 | `failed: {monitor}: {error}` | — | unchanged (the monitor named as moi names it: `failed: AdGuard Home: …`) |
| src/cli.rs:1885-1888 | `not asked: "X" (push) is not moi's and has the name moi's would have: replace it, or keep it as yours? (for check:backup)` | 1 | ``not asked: "X" (push) is not moi's and has the name moi's would have: replace it with moi's monitor for the backup, or keep it as yours? Nothing is made for it until `moi monitors sync` at a terminal has asked you.`` (dry run: `would ask: …` without the last sentence) |
| src/cli.rs:1896 / 1899 | `note: …` / `warning: …` | — | unchanged |
| src/cli.rs:1904 | `{n} changes (dry run: nothing was changed)` | — | unchanged |
| src/monitors/apply.rs:51-59 | `N created, N updated, …, N kept as yours` / `nothing to do: every monitor of moi's is as moi wants it` | — | unchanged (a contract with the daemon's log and the screen); the summary of changes follows it |
| src/monitors/apply.rs:167 | `Uptime Kuma has no docker host "local" and its container does not mount /var/run/docker.sock: …` | — | unchanged |
| src/monitors.rs:1058 | `monitors are not configured: on this server, moi init monitors sets up Uptime Kuma (…)` | 1 | ``monitors are not configured: `moi init monitors` on this server sets up Uptime Kuma (it uses the one that runs, or installs one)`` |
| src/monitors.rs:1077 | ``monitors are not configured: `moi init` sets Uptime Kuma up (its group is `monitors`)`` | 1 | ``monitors are not configured: `moi init monitors` on this server sets up Uptime Kuma`` |
| src/monitors.rs:1088 | `changing monitors needs an Uptime Kuma login: on this server, at a terminal, moi init monitors asks for it and tries it (…)` | 1 | ``changing monitors needs an Uptime Kuma login: `moi init monitors` on this server, at a terminal, asks for it and tries it (`moi monitors sync --dry-run` works without)`` |
| src/monitors.rs:1064 / 1069 / 1082 | `cannot find Uptime Kuma's database: …` / `cannot read … (read-only): is it Uptime Kuma's database?` / `cannot find where Uptime Kuma answers: …` | — | unchanged |
| src/monitors.rs:795 | warning `no active healthchecks.io watchdog monitor: nothing will notice if Uptime Kuma or this server stops` | — | unchanged |
| (container names) | `Adguard`, `Qbittorrent`, `Sabnzbd`, `Bookorbit`, `Supabase Db`, `Cloudflare Ddns` | 1 | `AdGuard Home`, `qBittorrent`, `SABnzbd`, `BookOrbit`, `Supabase Database` (Auth, Storage, REST, API Gateway… by image, `apps::part`), `Cloudflare DDNS` (DB, DNS, DDNS, API, UI, VPN kept in capitals); renamed in place |

### moi monitors list (src/cli.rs)

| Where | Before | Fails | Now |
|---|---|---|---|
| src/cli.rs:1974 | `moi's ({owner})` | 1 | `moi's, for {what}` (`moi's, for the container jellyfin`) |
| src/cli.rs:1975 | `a copy of moi's ({owner}): left alone` | 1 | `a copy of moi's for {what}: moi leaves it alone` |
| src/cli.rs:1976 | `yours (manual)` | 1 | ``yours (tag `manual`)`` |
| src/cli.rs:1977 | `somebody else's (watchdog)` | — | unchanged |
| src/cli.rs:1979 | ``somebody else's, in the way of moi's: `moi monitors sync` asks`` | 1 | ``somebody else's, where moi wants one: `moi monitors sync` asks`` |
| src/cli.rs:1981 | `somebody else's` | — | unchanged |

### moi monitors manual / managed (src/cli.rs)

| Where | Before | Fails | Now |
|---|---|---|---|
| src/cli.rs:1810 | ``Uptime Kuma has no monitor "X" (`moi monitors list` shows them; an id works too)`` | — | unchanged |
| src/cli.rs:1814-1818 | `Uptime Kuma has N monitors named "X":\n  4  X (push)\n…Which one? Its id:` | 1 | Question "Uptime Kuma has N monitors named "X"" via `ask_choice`, options `id 4: a push monitor`; If yes: the one chosen is the one this command changes |
| src/cli.rs:1824 | `N monitors are named "X": say which by its id (…)` | — | unchanged |
| src/cli.rs:2003 | `"X" is not a monitor of moi's: there is nothing to take over` | 1 | ``"X" is not a monitor of moi's: it is yours already, and moi does not change it. `moi monitors list` shows whose each monitor is`` |
| src/cli.rs:2010 | `"X" is a push monitor that only moi feeds ({owner}): taken over it would go silent, … pause it in Uptime Kuma: …` | 1, 2 | `"X" is a push monitor: only moi sends it reports (from {what}), so as yours it would go silent, or moi would make a second one. To be without its alerts, pause it in Uptime Kuma (Pause, on the monitor's page): moi leaves a monitor you paused as it is` |
| src/cli.rs:2018 | ``"X" is yours now (tag `manual`): moi no longer changes it and makes none for what it checks. `moi monitors managed {id}` gives it back`` | 3 | ``"X" is yours now (tag `manual`): moi no longer changes it, and makes no other monitor for what it watches. Change or delete it in Uptime Kuma as you like. `moi monitors managed {id}` gives it back to moi`` + Change (Kuma) `monitor "X": moi's, for {what} (tag `moi`) → yours (tag `manual`): moi no longer changes it`, undo ``moi monitors managed {id}`` |
| src/cli.rs:2024 | ``"X" does not have the tag `manual`: there is nothing to give back`` | 1 | ``"X" does not have the tag `manual`, so there is nothing to give back to moi. `moi monitors list` shows whose each monitor is`` |
| src/cli.rs:2033 | ``"X" is moi's again ({owner}): the next `moi monitors sync` puts it right, with its history`` | 1, 3 | ``"X" is moi's again, for {what}: the next `moi monitors sync` (or the service, within minutes) puts its settings back to moi's, and it keeps its history`` + Change (Kuma) `yours (tag `manual`) → moi's again, for {what} (tag `moi`)`, undo ``moi monitors manual {id}`` |
| src/cli.rs:2037 | ``"X" no longer has the tag `manual`. moi did not make it: where it is in the way of a monitor of moi's, `moi monitors sync` asks what to do with it`` | 1, 3 | ``"X" no longer has the tag `manual`. moi did not make it, so it stays yours; if it watches the same thing as a monitor moi wants, `moi monitors sync` asks whether moi's replaces it`` + Change |

### moi monitors test (src/cli.rs)

| Where | Before | Fails | Now |
|---|---|---|---|
| src/cli.rs:1913 | ``{…}: no notification is chosen for moi's monitors. `moi init` asks how this server should tell you`` | 1 | ``{…}: no place for alerts (an email address, a phone) is chosen for moi's monitors. `moi init monitors` on this server asks how it should tell you`` |
| src/cli.rs:1925-1927 | `sent    X (place)` / `failed  X (place): why` | — | unchanged |
| src/cli.rs:1934 | `Uptime Kuma sent a test through every place moi's alerts go: look whether each arrived` | 2 | ``… look whether each arrived (an email can take a minute, and may be in the spam folder). One that did not arrive: `moi init monitors` on this server sets it up again`` |
| src/cli.rs:1939 | ``{failed} of {n} could not be sent: `moi init monitors` on this server sets them up again`` | 1 | ``{failed} of {n} could not be sent, so alerts would not arrive that way either: `moi init monitors` on this server sets them up again`` |

## moi init: AdGuard Home, Homepage and Beszel

### moi init adguard (src/init/adguard.rs)

| Where | Before | Fails | Now |
|---|---|---|---|
| src/init/adguard.rs:81 | `AdGuard Home runs here (the container X) and moi does not use it yet` | 1 | `AdGuard Home runs here (the container X), and moi has not put your apps' names into it yet` |
| src/init/adguard.rs:89 | `no AdGuard Home: names like jellyfin.home lead nowhere in the house` | 1 | `… lead nowhere on the devices at home` |
| src/init/adguard.rs:95 | `AdGuard Home does not run: the house has no DNS server` | 1 | `AdGuard Home does not run: devices at home that use it get no names, not even jellyfin.home` |
| src/init/adguard.rs:101 | `no login for AdGuard Home that works: moi cannot keep its names there` | 1 | `no login to AdGuard Home that works: moi cannot keep your apps' names in it` |
| src/init/adguard.rs:107 | `AdGuard Home does not send names that end in .home to this server` | 1 | `… to this server (its DNS rewrites)` |
| src/init/adguard.rs:61-66 (devices_words) | `the router hands out X as the DNS server` / `only devices set by hand use it, as you chose` | 1 | `your router hands out X as the DNS server, so every device at home uses AdGuard Home` / `only devices whose DNS server you set to X by hand use AdGuard Home, as you chose` |
| src/init/adguard.rs:126 | `AdGuard Home: this server's address … could not be read (`ip route` shows no default route)` | 1 | `… (`ip route` shows no default route, the way out to the router): `moi init adguard` once the network is up` |
| src/init/adguard.rs:141-146 | `AdGuard Home runs here (the container X). May moi put the names of this server into it (two rewrites …)? Nothing else of it is changed.` | 1 | Question "AdGuard Home in the container X"; Now: it has none of moi's rewrites, jellyfin.home gets no answer; If yes: signs in (asks login), adds *.home and home → 192.168.1.10 (Filters → DNS rewrites), block lists/settings/other rewrites stay; If no: left exactly as it is, asked again; Undo: `moi uninstall` asks, or delete them in Filters → DNS rewrites. `Use it? [Y/n]` |
| src/init/adguard.rs:150 | `AdGuard Home runs here and moi does not use it yet: `moi init` at a terminal asks` | 1 | `AdGuard Home runs here (the container X) and moi has not put your apps' names into it: `moi init adguard` at a terminal asks` |
| src/init/adguard.rs:164,182 | `no AdGuard Home: names in the house lead nowhere: `moi init` (at a terminal) installs it` | 1 | `no AdGuard Home: names like jellyfin.home lead nowhere on the devices at home: `moi init adguard` (at a terminal) installs it` |
| src/init/adguard.rs:168-174 | `No AdGuard Home runs here. It is the DNS server for your house … Install it (image:version, in DIR)?` | 1 | Question "AdGuard Home, the DNS server for your home"; Now: none runs, devices ask the router, none knows jellyfin.home; If yes: Compose project in /opt/services/adguard, first user with moi's password, DNS on <address>:53, page http://<address>:8085, AdGuard DNS filter; devices not changed yet; If no: nothing installed, asked again; Undo: `moi uninstall` asks whether it goes, with its data, and nothing else of moi's goes without its own yes. `Install it? [Y/n]` |
| (new) after install | — | 3 | Change (Server) `AdGuard Home in /opt/services/adguard`: none → the container … runs image:version from compose.yaml, data in conf/work; undo |
| src/init/adguard.rs:195 | `{why}` (install failed) | — | unchanged, through `tell` |
| src/init/adguard.rs:203 | `AdGuard Home is new and needs its first user. moi makes the password. The user's name [admin]:` | 1 | Question::text "The first user of the new AdGuard Home"; Now: no user, anybody at home could set it up; Typed: the name you sign in with at http://<address>:8085, password shown once next; If empty: admin. `User name [admin]:` |
| src/init/adguard.rs:208 | `AdGuard Home has no user yet: `moi init` at a terminal makes one` | 1 | `AdGuard Home is installed and has no user yet, so anybody at home who opens its page could set it up: `moi init adguard` at a terminal makes one (or `--adguard-user`)` |
| src/init/adguard.rs:223 | `port 53 on X is taken by …: AdGuard Home said "…". Free it, then `moi init` goes on from here` | 1 | `port 53 on X is taken by …, and AdGuard Home answers DNS only on port 53 (it said "…"). Stop what holds it, then `moi init adguard` goes on from here` |
| src/init/adguard.rs:232-237 | `systemd-resolved holds port 53 (…), which AdGuard Home needs. Shall moi switch its listener off? The server then asks 9.9.9.9 and 1.1.1.1 itself; `moi uninstall` puts it back.` | 1 | Question "Port 53 on this server, which AdGuard Home needs"; Now: systemd-resolved listens on 53 (holders), programs ask it via /etc/resolv.conf, AdGuard Home cannot answer; If yes: writes /etc/systemd/resolved.conf.d/moi.conf (DNSStubListener=no, DNS=9.9.9.9 1.1.1.1), restarts systemd-resolved, /etc/resolv.conf leads to the upstream servers, this server asks 9.9.9.9 and 1.1.1.1 itself; If no: installed and answers no DNS, `--free-port-53` later; Undo: `moi uninstall`, or by hand: delete the file, point /etc/resolv.conf at stub-resolv.conf, restart. `Switch systemd-resolved's listener off? [Y/n]` (the changes themselves are recorded by house::own_dns) |
| src/init/adguard.rs:239 | `AdGuard Home is installed and not set up: systemd-resolved holds port 53 (`moi init --free-port-53`, …)` | 1 | `AdGuard Home is installed and answers no DNS: systemd-resolved holds port 53. `moi init adguard --free-port-53` (or … at a terminal) switches its listener off` |
| src/init/adguard.rs:250 | `AdGuard Home is installed and not set up: {why}` | 1 | `AdGuard Home is installed and not set up yet ({why}): `moi init adguard` goes on from here` |
| (new) after setup | — | 3 | Changes (AdGuard) `AdGuard Home's first-time setup`: open setup page → user, DNS on <address>:53, page :8085; `AdGuard Home's settings`: its defaults → Quad9 (HTTPS) and 1.1.1.1, DNSSEC, AdGuard DNS filter daily, statistics a day, query log 90 days; undo: `moi uninstall` asks whether AdGuard Home goes, with its user and settings (the settings themselves are yours to change on its page) |
| src/init/adguard.rs:255 | `installed AdGuard Home v… in DIR; its page is http://…\nIts user is admin. Its password, shown this once (it is kept in … as adguard_password):` | 1, 3 | the install is a Change; then `AdGuard Home's page is http://<address>:8085. Sign in as admin with this password, shown this once (moi keeps it in /etc/moi/secrets.toml as adguard_password):` |
| src/init/adguard.rs:284 | `DIR is there and holds something moi did not write: moi installs nothing over it. … run `moi init` again` | 1 | `DIR is there and holds files moi did not write, so moi installs nothing over them. Start the AdGuard Home they belong to, or move the directory away; then `moi init adguard`` |
| src/init/adguard.rs:316 | `AdGuard Home was started and does not answer yet (…): `moi init` goes on …` | 1 | `… `moi init adguard` goes on from here once it does` |
| src/init/adguard.rs:334,338 | `AdGuard Home does not answer (…): `moi init` once it does` / `… still shows its first-time setup: finish it on its page, then `moi init`` | 1 | names the container; `finish it on its page (it asks for a user and the ports), then `moi init adguard`` |
| src/init/adguard.rs:353 | `AdGuard Home refused the login moi has.` | 1 | moved into the login question's Now |
| src/init/adguard.rs:358 | `moi signs in to AdGuard Home (the container X) to keep this server's names there. It asks once and keeps the login as a secret.\nThe user's name [admin]:` | 1 | Question::text "Your login to AdGuard Home (the container X)"; Now: it wants a login and moi has none (or: refused the one moi has); Typed: the user, tried once (lockout after five), kept in moi.toml/secrets.toml, used only for the rewrites; Undo: `moi init adguard`. `User name [admin]:` |
| src/init/adguard.rs:378 | `Its password (not shown as you type):` | 1 | Question::secret "The password of <user> in AdGuard Home"; Typed: signed in once, kept if taken; If empty: nothing kept, asked again. `Password: (not shown as you type)` |
| src/init/adguard.rs:381 | `no login for AdGuard Home: `moi init` at a terminal asks for it (or `--adguard-user` and `--adguard-password-file`)` | 1 | `no login to AdGuard Home, so moi cannot keep your apps' names in it: `moi init adguard` at a terminal asks (or `--adguard-user` with `--adguard-password-file`)` |
| src/init/adguard.rs:391 | `AdGuard Home login kept: the username in moi.toml, the password in secrets.toml` | 3 | Change (Server) `moi's login to AdGuard Home (adguard.username in /etc/moi/moi.toml, adguard_password in /etc/moi/secrets.toml)`: none → the user, password only root reads; why: you typed it and AdGuard Home took it / moi made this user; undo `moi init adguard`, `moi secret unset …` |
| src/init/adguard.rs:403-404 | `{e}` / `AdGuard Home: {e}. `moi init` asks again` | 1 | `{e}. Nothing was kept.` / `… `moi init adguard` asks again` |
| src/init/adguard.rs:416 | `the server's own DNS servers: {why}` | 1 | `this server may ask AdGuard Home for its own names, and then cannot start or pull images while AdGuard Home is down: {why}` |
| src/init/adguard.rs:427,431 | `This server asks itself for names (/etc/resolv.conf). Give it public DNS servers (…) where its network is set up: …` | 1 | names the address it lists, where the network is set up (netplan, NetworkManager, /etc/network/interfaces), that moi does not change those files; leave_open names the two servers |
| src/init/adguard.rs:452 | `the firewall (X) lets DNS (port 53) in from 192.168.1.0/24` | 3 | Change (Server) `the firewall (X)`: closed to the home network → open to <cidr>, for AdGuard Home; undo `moi firewall close 53 --from …` and `53/udp` |
| src/init/adguard.rs:458 | `the firewall (X) does not let port 53 in from N yet: {e}. `moi firewall open …`` | 1 | `… does not let DNS in from N yet, so devices at home cannot reach AdGuard Home ({e}): `moi firewall open 53 --from N` and …` |
| src/init/adguard.rs:472 | `DIR is backed up with the rest every night` | 3 | Change (Server) `backup.paths in /etc/moi/moi.toml`: none → DIR backed up nightly; why; undo |
| src/init/adguard.rs:487-491 | `AdGuard Home answers X with Y, and moi did not make that rewrite. Shall <address> (this server) take its place? A copy is kept in the archive. [y/N]` (raw host.ask) | 1 | Question "The DNS rewrite X in AdGuard Home"; Now: it answers X with Y, not moi's; If yes: copy in /var/lib/moi/archive/house, deleted, X → <address> in its place; If no: stays, names don't reach your apps; Undo: `moi undo` lists it once it is done, with the code that undoes it (it puts X → Y back). `Put this server in its place? [y/N]` (the change is recorded by house::sync_with) |
| src/init/adguard.rs:519 | `AdGuard Home hands out the addresses in the house already: left as it is.` | 1 | `AdGuard Home hands out the addresses at home already, and itself as the DNS server: nothing to change.` |
| src/init/adguard.rs:523 | `From now on the house depends on this server for DNS … Give devices no second, public DNS server beside it …` | 1 | moved into the Now of the next question |
| src/init/adguard.rs:529 | `How shall the devices in the house come to use it?\n  1  The router … (recommended …)\n  2 …\n  3  Not now …\n[1/2/3] (1):` (typed menu) | 1 | `talk::ask_choice` with Question "How the devices at home come to use AdGuard Home"; Now: answers on <address>:53, devices still ask the router's DNS, the dependency and the no-second-server warning; If yes: what Router and AdGuard-hands-out each do; If no: (Not now) nothing changes; Undo per way. Options `The router hands out <address> (best)` / `AdGuard Home hands out the addresses` / `Not now`, prompt `Which way?` |
| src/init/adguard.rs:540 | `how the devices in the house come to use AdGuard Home: `moi init` at a terminal asks (or …)` | 1 | `how the devices at home come to use AdGuard Home: `moi init adguard` at a terminal asks (or `--adguard-devices router\|dhcp\|none`)` |
| src/init/adguard.rs:547-553 | `On your router's page: open http://… and sign in …\nThere, in the DHCP settings …, set the DNS server to\n    X\nand no second one, and save. …` then `Press Enter when it is set (or type `later`):` (raw host.ask) | 2 | `talk::Steps` "On your router: hand out AdGuard Home as the DNS server": Why; 1. open the router's page (address on its own line: http://<gateway>), login on the sticker; 2. find the DHCP server settings (LAN, Local network, Network, DHCP, Advanced; DNS server / Primary DNS / DNS 1); 3. type <address>, second one empty (Careful: the LAN/DHCP DNS, not WAN/Internet); 4. Save/Apply (router may restart); 5. come back and press Enter. Then: moi waits a minute for a device to ask (switch a phone's Wi-Fi off and on; Dashboard → Top clients at http://<address>:8085). If not: leases, step 3 again, `--adguard-devices dhcp`. Then Question::text "Once it is saved", `Enter when it is done, or type later:` |
| src/init/adguard.rs:566 | `Only devices whose DNS server you set to X by hand use AdGuard Home.` | 1 | `… use AdGuard Home. `moi init adguard` asks again.` |
| src/init/adguard.rs:599-600 | `It works: … asks AdGuard Home.` / `No device has asked AdGuard Home yet. That is no fault by itself: … AdGuard Home's page (…) lists the devices that ask.` | 2 | unchanged success; failure: `No device has asked AdGuard Home yet. That is no fault by itself:` + the steps' "If not", and a leave_open: switch a phone's Wi-Fi, then the Dashboard (http://…:8085), Top clients |
| src/init/adguard.rs:610-611 | `moi cannot propose a range … switch DHCP on in AdGuard Home's page, under Settings → DHCP settings.` | 1 | names the page address: `Switch DHCP on in AdGuard Home's page yourself: http://<address>:8085, Settings → DHCP settings.` |
| src/init/adguard.rs:619-620 | `Another DHCP server answers on eth0: the router's, usually. … Switch DHCP off on your router's page (…), save, then press Enter here (or type `later`):` (raw host.ask) | 2 | `Another DHCP server answers on eth0: the router's, usually. It has to go first.` + Steps "On your router: switch its DHCP server off" (Why; router page on its own line; find DHCP settings; Careful: switch off only now, right before AdGuard Home's; come back). Then: moi asks the network again. If not: second DHCP setting (Wi-Fi, guest, mesh app), how to go back. Then the Enter question |
| src/init/adguard.rs:624,630,635,647,659 | `AdGuard Home does not hand out addresses: … `moi init --adguard-devices dhcp` …` | 1 | `AdGuard Home hands out no addresses: … `moi init adguard --adguard-devices dhcp` …` |
| src/init/adguard.rs:629 | `Another DHCP server answers on eth0, so AdGuard Home's was not switched on. Switch DHCP off first, on your router's page …` | 1 | `Another DHCP server still answers on eth0, so AdGuard Home's was not switched on: two of them hand out addresses that clash. Switch the router's DHCP server off first (on your router's page …).` |
| src/init/adguard.rs:634 | `Whether another DHCP server answers … could not be found out (…)` | — | reworded `moi could not find out whether …` |
| src/init/adguard.rs:640-644 | `AdGuard Home would hand out A to B on eth0 (router G, mask M, for a day each), and X as the DNS server. Switch it on?` | 1 | Question "AdGuard Home as the DHCP server at home"; Now: no DHCP server answers, AdGuard Home's is off; If yes: A to B, a day each, router, mask, itself as DNS, firewall lets UDP 67 in; If no: none handed out, switch the router's on again if you switched it off; Undo: `moi undo` lists it once it is done, with the code that undoes it, then switch the router's DHCP server on again. `Switch it on? [Y/n]` |
| src/init/adguard.rs:654 | `AdGuard Home hands out A to B, and itself as the DNS server.` | 3 | Change (AdGuard) `AdGuard Home's DHCP server on eth0`: off → on: hands out A to B …; undo |

### moi init homepage (src/init/homepage.rs, src/homepage/*)

| Where | Before | Fails | Now |
|---|---|---|---|
| src/init/homepage.rs:46 (QUESTION), :99 | `Would you like Homepage, a page that shows your apps?` | 1 | Question "Homepage, a page that shows your apps"; Now: Homepage runs in the container X (moi has not touched it / keeps cards in it), or one is here and stopped, or none runs; If yes: cards added to its services.yaml in group "Services", come and go with names, copy kept before a card goes, no other card changes — or: installed in /opt/services/homepage (page http://homepage.home), weather, the cards; If no: none installed/read, or (when on) its cards and install are asked about next; Undo: `moi init homepage` and answer no. `Would you like it? [Y/n]` (still never answered by `--yes`) |
| src/init/homepage.rs:47 (HOW), :106 | `whether you want Homepage …: `moi init --homepage` says yes, `--no-homepage` no` | 1 | `…: `moi init homepage` at a terminal asks; `--homepage` says yes, `--no-homepage` no` |
| src/init/homepage.rs:62 | `moi cannot write its cards into Homepage: {why}` | 1 | `…, so it does not follow your apps: {why}` |
| src/init/homepage.rs:67,73 | `Homepage is to be switched off` / `on` | 1 | `… (--no-homepage)` / `… (--homepage)` |
| src/init/homepage.rs:119 | `Homepage runs in Docker, which does not answer here: `moi init` once it does` | 1 | `… `moi init homepage` once it does` |
| src/init/homepage.rs:126 | `Homepage runs here (the container X): it is used where it is, with its own setup. moi adds a card …` | 1 | `Homepage runs here (the container X): moi uses it where it is, with its own settings, and adds a card for every app with a name at home. No other card changes.` |
| src/init/homepage.rs:134 | `A Homepage is there (the container X) and does not run: moi installs no second one. Its cards come once it runs.` | 1 | `… Your apps' cards come once you start it (`docker start X`).` |
| (new) | — | 3 | Change (Server) `homepage.enabled in /etc/moi/moi.toml`: off → on (and on → off when turned off); why: flag/`--yes`/answer; undo |
| src/init/homepage.rs:155 | `no Homepage yet: it is installed on the shared network, which `moi init` asks for first (`moi init`, then `network`)` | 1 | `no Homepage yet: moi installs it on the Docker network your proxy and apps share, and none is chosen. `moi init network` chooses one, then `moi init homepage`` |
| src/init/homepage.rs:202 | `installed Homepage in DIR, on the network web; its files are yours to edit` | 3 | Change (Server) `Homepage in /opt/services/homepage`: none → the container homepage runs on the network …, settings in config/, yours to edit; undo |
| src/init/homepage.rs:210 | `DIR is backed up with the rest every night` | 3 | Change (Server) `backup.paths in …` |
| src/init/homepage.rs:244 | `Weather on the page? Type a town's name (…), or `name,latitude,longitude`. Enter for none:` | 1 | Question::text "The weather on the new Homepage"; Typed: a town (open-meteo.com asked once, then by Homepage), or coordinates; If empty: no weather; Undo: none needed: Enter puts no weather on the page, and the weather is a widget of Homepage's, yours to change. `Town, or Enter for none:` |
| src/init/homepage.rs:257,260 | `weather for P (lat, lon)` / `{why}: no weather for it` | 1 | `The page shows the weather for P (lat, lon).` / `{why}: no weather for it. Type another, or Enter for none.` |
| src/init/homepage.rs:309-310 | `moi cannot write its cards into Homepage: {why}` | 1 | leave_open adds `. `moi init homepage` tries again` |
| src/init/homepage.rs:314-317 | summary line `Homepage cards: added …` + `Homepage (the container X) shows N apps; a card follows …, and `moi route edit <name> --homepage no` is how an app gets none` | 1, 3 | cards are Changes; `Homepage (the container X) shows N apps. A card follows its app's name at home; `moi route edit <name> --homepage no` takes one away for good.` |
| src/init/homepage.rs:338 | `moi wrote N cards into Homepage (…). Remove them? (The file as it is now is kept in moi's archive.)` | 1 | Question "The cards moi wrote into Homepage"; Now: shows N cards of moi's: list; If yes: copy of services.yaml in /var/lib/moi/archive/homepage, these cards out, yours stay; If no: they stay, yours from now on; Undo: `moi undo` lists it once it is done, with the code that undoes it, or `moi init homepage`, answered yes, adds moi's cards again. `Remove them? [Y/n]` |
| src/init/homepage.rs:349 | `Homepage stays on: whether the cards moi wrote go was not answered (`--homepage-cards remove` or `keep`)` | 1 | `Homepage stays on, because …: `moi init --no-homepage --homepage-cards remove` (or `keep`)` |
| src/init/homepage.rs:354 | `removed from Homepage: the cards of …` | 3 | each removed card is a Change (Homepage) with its copy and undo |
| src/init/homepage.rs:356 | `the cards moi wrote stay in Homepage, and are yours from now on` | — | capitalised sentence |
| src/init/homepage.rs:361 | `moi installed this Homepage (DIR). Remove it too? (Its files go into moi's archive, not away.)` | 1 | Question "The Homepage moi installed in /opt/services/homepage"; Now: runs in the container homepage; If yes: `docker compose down`, the directory moved into /var/lib/moi/archive/homepage, nothing deleted, page at home stops; If no: stays, yours; Undo: `moi undo` lists it once it is done, with the code that undoes it. `Remove it too? [y/N]` |
| src/init/homepage.rs:372 (install::remove lines) | `stopped and removed the containers of DIR` / `moved DIR to …` | 3 | Change (Server) `Homepage in /opt/services/homepage`: the container ran → gone; copy = the archive path; undo |
| src/init/homepage.rs:375 | `Homepage stays installed in DIR, and is yours from now on` | — | sentence with a full stop |
| src/init/homepage.rs:386 | `no Homepage: moi installs none, adds no card and touches none that is there. …` | — | `No Homepage: … none that is here. …` |
| src/homepage/cards.rs:284-296 (Synced::summary) | `Homepage cards: added X; removed Y; gave its name's address to Z` / `Homepage: moi cannot write its cards: {why}` | 3 | each card is a Change (Homepage) `card X` recorded in `cards::write` — by `moi init`, `moi route …` and the daemon's look at the names alike: added (why: the container has the name X at home; after: a card in the group Services of <file>, opening http://X; undo `moi route edit X --homepage no`), removed (before; copy = the archived services.yaml; undo: `moi undo <code>` puts <file> back from the copy moi kept), given its address (before another address → opens http://X, undo `moi route edit X --homepage no`). `summary()` now only says the problem: `moi cannot write its cards into Homepage, so its page does not follow your apps' names: {why}` |
| src/homepage/install.rs:96-98 (allow) | `Homepage answers to A, B now, and to no other name` | 3 | Change (Homepage) `the names Homepage answers to (HOMEPAGE_ALLOWED_HOSTS in /opt/services/homepage/compose.yaml)`: old list → new list; Homepage started again with them; returns `None` |
| src/homepage/install.rs:124 | `DIR is there and holds something moi did not write: … run `moi init` again` | 1 | `DIR is there and holds files moi did not write, so moi installs nothing over them. Start the Homepage they belong to, or move the directory away; then `moi init homepage`` |
| src/homepage/install.rs:153 | `Homepage was started and does not answer yet (…): `moi init` goes on …` | 1 | `… `moi init homepage` goes on from here once it does` |

### moi init beszel (src/init/beszel.rs, src/beszel*)

| Where | Before | Fails | Now |
|---|---|---|---|
| src/init/beszel.rs:80 | `whether Beszel shows this server over time` | 1 | `whether you want Beszel, graphs of this server's processor, memory, disks and containers over time` |
| src/init/beszel.rs:91 | `no login in Beszel's hub: moi cannot add this server to it` | — | `no login to Beszel's hub: …` |
| src/init/beszel.rs:116 | `Beszel is on. Keep it?` | 1 | Question "Beszel"; Now: the hub in the container X shows this server (and the devbox), the agent runs as moi-metrics-agent.service; If yes: agent and relay removed, then asks about systems and hub; If no: stays; Undo: `moi init beszel`, removed history is gone. `Turn it off? [y/N]` |
| src/init/beszel.rs:47,150-162 | `Would you like Beszel, which shows …?\nA hub runs here … / moi installs its hub (…) and runs Beszel's agent on this server.\nSet it up?` | 1 | Question "Beszel, graphs of this server over time"; Now: hub X runs and this server is not in it / X shares no folder / none runs, plus what Beszel shows; If yes: use X where it is, install agent 0.21.2 as moi-metrics-agent.service (own user, shared folder, no port), sign in, add this server (and the devbox) — or install henrygd/beszel:0.21.2 in /opt/services/beszel on the network, first user, agent, system; If no: nothing installed, asked again; Undo `moi init beszel --no-beszel`. `Set it up? [y/N]` |
| src/init/beszel.rs:170 | `whether Beszel shows this server over time: `moi init beszel` at a terminal asks` | 1 | `whether you want Beszel, graphs of this server over time: `moi init beszel` at a terminal asks (or `--beszel`)` |
| src/init/beszel.rs:177-178 | `The hub in the container X does not run: moi installs no second one.` / `… start it, then `moi init beszel`` | 1 | adds `Start it (`docker start X`), then `moi init beszel`.` |
| src/init/beszel.rs:188,196 | `The hub in the container X shares no folder with this server (…). To give it one, moi would have to edit its compose file, which moi never does.` + `Install a hub of moi's own beside it instead?` | 1 | Question "A hub of moi's own beside the one in the container X"; Now: the folder explanation, moi does not edit your compose file; If yes: installs its own hub in /opt/services/beszel, the old keeps running unless removed next; If no: how to give X the volume `./beszel_socket:/beszel_socket`; Undo `moi init beszel --no-beszel --beszel-remove all` removes moi's hub again. `Install one? [y/N]` |
| src/init/beszel.rs:199 | `Beszel: give the hub … the volume … or take a hub of moi's own (`--beszel-own-hub`); then `moi init beszel`` | 1 | `… in its compose file and start it again, then `moi init beszel`; or a hub of moi's own: `moi init beszel --beszel-own-hub`` |
| src/init/beszel.rs:206-211 | `Remove the old hub's container X? Its data directory stays where it is; …` | 1 | Question "The old hub's container X"; Now: runs there, not moi's; If yes: stopped and removed, data stays, not moved; If no: two hubs; Undo: `moi undo` lists it once it is done, with the code that undoes it. `Remove it? [y/N]` (never by `--yes`) |
| src/init/beszel.rs:214-215,218 | `removed the container X` / `… could not be removed …` / `The hub in the container X stays as it is.` | 3 | Change (Server) `the container X`: Beszel's hub, not moi's → gone; others sentences |
| (new) | — | 3 | Change (Server) `beszel.enabled in /etc/moi/moi.toml`: off → on (hub X) and on → off when turned off |
| src/init/beszel.rs:238 | `Beszel's hub is installed on the shared network, which `moi init` asks for first: then `moi init beszel`` | 1 | `no Beszel yet: moi installs its hub on the Docker network your proxy and apps share, and none is chosen. `moi init network` chooses one, then `moi init beszel`` |
| src/init/beszel.rs:252 | `Beszel: {why}` | 1 | `no Beszel yet: {why}. `moi init beszel` tries again` |
| src/init/beszel.rs:256,265 | `installed Beszel's hub V in DIR` / `DIR is backed up …` | 3 | Changes (Server) `Beszel's hub in /opt/services/beszel` and `backup.paths in …` |
| src/init/beszel.rs:301 | `Beszel's hub is new and needs its first user. moi makes the password. Your email address, which is the login:` | 1 | Question::text "The first user of Beszel's new hub"; Now: no user, anybody at home could make one; Typed: becomes the first user/admin and your login at http://<container>.home, password made and shown once; If empty: no user, asked again; Undo: none needed: the user is yours, and `moi init beszel` asks for its login again when you change it on the hub's page. `Your email address:` |
| src/init/beszel.rs:304,310 | `Beszel's hub has no user yet: …` | 1 | `Beszel's hub has no user yet, so anybody at home who opens its page could make one: `moi init beszel` at a terminal asks for your email address (or `--beszel-email`)` |
| (new) | — | 3 | Change (Beszel) `the hub's first user <address>`: none → its admin; and (Server) `moi's login to Beszel's hub (beszel.email in …, beszel_password in …)` |
| src/init/beszel.rs:314 | `Beszel's login is A. Its password, shown this once (it is kept in … as beszel_password):` | 1 | `Sign in to Beszel (at home: http://<container>.home) as A with this password, shown this once (moi keeps it in … as beszel_password):` |
| src/init/beszel.rs:296,323,333 | `…: `moi init beszel` once it …` | 1 | `moi init beszel` |
| src/init/beszel.rs:340 | `Beszel's hub does not take the login moi has (why).` | 1 | moved into the login question's Now |
| src/init/beszel.rs:345 | `Beszel's hub does not take the login moi has: `moi init beszel` …` / `no login in Beszel's hub: …` | 1 | `…, so moi cannot keep this server in it: `moi init beszel` at a terminal asks for the new one` / `no login to Beszel's hub, so moi cannot add this server to it: …` |
| (new) before the login | — | 2 | Steps "If you do not have your login to Beszel's hub at hand": `docker exec <container> /beszel superuser upsert you@example.com <a new password>`; the admin page http://<container>.home/_/ on its own line; Careful: users collection, your own user, not the superuser; come back. Then/If not. (Beszel docs, User accounts) |
| src/init/beszel.rs:350 | `The hub has users already: moi signs in as one of them, to add this server. The email address of your login in Beszel:` | 1 | Question::text "Your login to Beszel's hub"; Now: has users and moi has no login (or refused: why); Typed: tried, kept only if taken (moi.toml/secrets.toml), used for systems only; Undo `moi init beszel`. `Email address:` |
| src/init/beszel.rs:363 | `Its password (not shown as you type; kept in secrets.toml):` | 1 | Question::secret "The password of A in Beszel", `Password: (not shown as you type)` |
| src/init/beszel.rs:354,366,378 | `no login in Beszel's hub: `moi init beszel`` | 1 | `no login to Beszel's hub, so moi cannot add this server to it: `moi init beszel` (at a terminal) asks (again)` |
| src/init/beszel.rs:373 | `Beszel's login kept: the address in moi.toml, the password in secrets.toml` | 3 | the login Change |
| src/init/beszel.rs:416 | pools sentence | — | `…: `moi` shows a disk that is asleep.` |
| src/init/beszel.rs:423 | `The devbox gets Beszel's agent now, with the hub's key (`moi devbox up`). This wakes the VM.` | 1 | `… moi runs `moi devbox up`, which wakes the devbox if it sleeps.` |
| src/init/beszel.rs:431-432 | `Beszel is not whole yet: {problem}.` / `Beszel: {problem}: `moi init beszel` goes on from here` | 1 | `Beszel does not work yet: {problem}.` / `… `moi init beszel` goes on from here` |
| src/init/beszel.rs:441 | `Beszel shows this server now (hub and agent).` | 1 | `Beszel shows this server now (hub and agent work).` |
| src/init/beszel.rs:456 | `X was not made: a public name takes a public domain (`moi init domain` …).` | 1 | `X was not made: a public name needs a public domain, and none is set. `moi init domain` sets one.` |
| src/init/beszel.rs:466-467 | `Also reach it from outside your home? Under a public name, behind Cloudflare's sign-in, for you alone.` | 1 | Question "Beszel from outside your home"; Now: reached at home only, at http://<container>.home; If yes: a public name in example.com (asked next), Cloudflare's sign-in for your address alone, then the record and the route to the container; If no: home only, asked again; Undo `moi route remove <the name>`. `Reach it from outside? [y/N]` |
| src/init/beszel.rs:475 | `The name [metrics.example.com]:` | 1 | Question::text "Beszel's public name", `Name [metrics.example.com]:` |
| src/init/beszel.rs:522 | `https://X is Beszel, for you alone (`moi route test X`).` | 1 | `Open https://X: Cloudflare asks for your email address first, then Beszel for its login. `moi route test X` follows the name to Beszel and says where it stops.` |
| src/init/beszel.rs:526-527 | `X has no route yet: {why}` / `Beszel's public name: `moi route add …`` | 1 | `X was not made: {why}` / `Beszel's public name X was not made: `moi route add …`` |
| src/init/beszel.rs:546 | `X is gone: Beszel is no longer reached under it.` | 3 | removed (the route's removal is recorded by `routes::public::remove`) |
| src/init/beszel.rs:550-551 | `X is still there (…).` / `Beszel's old public name: `moi route remove X`` | 1 | `X still leads to Beszel (…).` / `Beszel's old public name X still leads to it: `moi route remove X`` |
| src/init/beszel.rs:567 | `Remove this server and the devbox from the hub? Everything the hub recorded of them goes with them.` | 1 | Question "This server (and the devbox) in Beszel's hub"; Now: the hub in X shows myserver (and the devbox) with what it recorded; If yes: systems removed with their history; If no: they stay, shown as down; Undo: none for the history, `moi init beszel` adds them again. `Remove them from the hub? [y/N]` |
| src/init/beszel.rs:584 | `Beszel is not turned off yet (…): `moi init beszel --no-beszel`` | 1 | `sudo …` |
| src/init/beszel.rs:595-597 | `moi installed this hub (DIR). Remove it too, with everything it recorded?` | 1 | Question "The hub moi installed in /opt/services/beszel"; Now: runs in X from DIR; If yes: container removed, DIR deleted with what it recorded and its users; If no: stays, yours; Undo: none for the history, a new empty hub. `Remove it too? [y/N]` |
| src/init/beszel.rs:602 | `removed Beszel's hub and DIR` | 3 | Change (Server) `Beszel's hub in /opt/services/beszel`: the container with what it recorded → gone |
| src/init/beszel.rs:605 | `Beszel's hub is still there ({why})` | 1 | `… ({why}): `moi init beszel --no-beszel --beszel-remove all`` |
| src/init/beszel.rs:615 | `Beszel is off: moi runs no agent and no relay for it any more.` | 3 | the `beszel.enabled` Change (on → off: moi runs no agent and no relay for Beszel) |
| src/beszel.rs:226 | `the hub has another key than before: the server's agent gets it` | 1 | `Beszel's hub has another key than before (its key file was made again): the agent on this server gets the new one now` |
| src/beszel.rs:254,286 | `the system X added to the hub` | 3 | Change (Beszel) `system X`: none → in the hub, asked every minute through <socket>; why: shows this server / the devbox beside it; undo `moi init beszel --no-beszel --beszel-remove systems` removes it, with its history |
| src/beszel.rs:296,387,422 | `the relay to the devbox's agent removed[: there is no devbox]` | 3 | Change (Server) `the relay moi-metrics-relay.socket`: listening → gone; why: no devbox any more / `moi devbox down` / Beszel turned off |
| src/beszel.rs:303,397,417 | `the system X removed from the hub[, with its history]` | 3 | Change (Beszel) `system X`: in the hub with everything it recorded → gone; why; undo |
| src/beszel.rs:335 | `the devbox sleeps: its system X paused in the hub` | 3 | Change (Beszel) `system X`: <status>: asked every minute → paused; why: the devbox sleeps; recorded also when the daemon's job `metrics` does it |
| src/beszel.rs:346 | `the devbox is awake: its system X resumed in the hub` | 3 | Change (Beszel) `system X`: paused while the devbox slept → pending; why: awake again and moi paused it |
| src/beszel.rs:426 | `moi-metrics-agent.service removed, with its program and its user` | 3 | Change (Server) `the service moi-metrics-agent.service (/etc/systemd/system/…)`: running as moi-metrics → gone, with its program and its user |
| src/beszel/agent.rs:217 | `Beszel's agent V installed in DIR` | 3 | Change (Server) `Beszel's agent in <dir>`: none → release V, downloaded and checked |
| src/beszel/agent.rs:221 | `the user moi-metrics made: the agent runs as it` | 3 | Change (Server) `the user moi-metrics`: none → a user without a login or a password, for the agent alone |
| src/beszel/agent.rs:239,243 | `moi-metrics-agent.service changed and restarted` / `started` | 3 | Change (Server) `the service moi-metrics-agent.service (…)`: (running with other settings →) enabled at boot and running, answering the hub at <socket>; why: Beszel on / key or drives changed; or stopped → running |
| src/beszel/agent.rs:247 | `<old dir> removed` | 3 | Change (Server) `<old dir>`: an older release → gone |
| src/beszel/relay.rs:98,102 | `moi-metrics-relay.socket listens for the hub and passes it on to A` / `… started` | 3 | Change (Server) `the relay moi-metrics-relay.socket (…socket, …service)`: none (or another address) → listening at <socket>, passing on to the devbox's agent at A, no port opened; or stopped → listening |

## Cloudflare, routes, the certificate, the proxy and sharing

### The Cloudflare API token (src/cloudflare/token.rs) — asked by `moi route add`, `moi init domain`, `moi cloudflare r2`, `moi ssh up`

| Where | Before | Fails | Now |
|---|---|---|---|
| token.rs:88 (`howto`) | `Open this link: it is Cloudflare's "Create Token" page with the permissions filled in.\n  <link>\nCheck that all of these are there … then Continue → Create Token:` + rows | 2 | Steps "At Cloudflare: an API token for moi": Open the page "My Profile → API Tokens" (address on its own line); Click Create token, then start from scratch (no template); name `moi (<server>)`; one step per permission row in Cloudflare's own three menus; Zone Resources / Account Resources; Careful: the value is shown only once. Instead: the prefilled link on its own line ("it is long: on a phone, copy all of it") |
| token.rs:192 (`ask`) | `{why}.\n<howto>(Changing the permissions of a token you have works too: then type the same one.)\nCloudflare API token (not shown as you type):` | 1, 2 | `token::request`: Question "The Cloudflare API token" — Now: which token moi has (by its name when Cloudflare tells it, else "made from moi's link it is called “moi (<server>)”") and what it may do, and what it lacks; when it lacks something, Steps to add the permission to THAT token: ⋯ next to it → Edit (Careful: not Roll, which makes a new value; Edit keeps it) → + Add more → the row → Continue to summary → Update token; Instead: a new token by the steps above. Prompt `Cloudflare API token (Enter keeps the one moi has):` — Enter re-checks the stored token; a typed one is tried before it is stored |
| token.rs:201 | `Cloudflare does not accept it` | — | `… still does not work: Cloudflare does not accept it` in Now of the next try |
| token.rs:231 (`write_section`) | (silent) | 3 | Change (Server): `[cloudflare] in /etc/moi/moi.toml: none → domain = example.com, the token as the secret …` |
| (store) | (silent) | 3 | Change (Server): `secret cloudflare_api_token in secrets.toml: … → the token typed (not shown)`; undo `moi secret unset …` |

### moi cloudflare status (src/cloudflare.rs)

| Where | Before | Fails | Now |
|---|---|---|---|
| cloudflare.rs:540 | `moi has nothing at Cloudflare (`moi ssh up` makes this server's tunnel, `moi cloudflare r2` its buckets)` | 1 | `moi has nothing at Cloudflare yet: `moi ssh up` makes this server's tunnel for SSH, `moi route add` a public name for an app, `moi cloudflare r2` the buckets for backups and shared links` |
| cloudflare.rs:542 | `Cloudflare account {id}` | 1 | `What moi has in the Cloudflare account {id}` |
| cloudflare.rs (lacks lines) | `· the API token will need … (moi's buckets)` | 2 | `· the API token will need … (for moi's R2 buckets)` and, when anything is lacking, `To add a permission and keep the token's value: https://dash.cloudflare.com/profile/api-tokens → ⋯ next to the token → Edit → + Add more → Continue to summary → Update token` |
| cloudflare.rs:396 | `there is no API token (secret …) to look at moi's pieces with` | 1 | names `moi route add` / `moi cloudflare r2`, which ask for it |
| daily look (cloudflare::keep) | `report.fixed` lines only | 3 | each piece put right is also a Change (Cloudflare) with before → after, why "the daily look found it …" (pieces.rs records them centrally: tunnel, rules, records, Access applications, policies, one-time PIN) |

### The catch-all record (src/routes/wildcard.rs) — `moi init domain`

| Where | Before | Fails | Now |
|---|---|---|---|
| wildcard.rs:93 | `*.example.com has a record already, and not moi's: …\nEvery name in example.com without a record of its own goes where it says. Replace it with one to this server? (A copy is kept.) [y/N]` | 1 | Question "The catch-all record *.example.com (the DNS record for every name in example.com that has none of its own)"; Now: the names in use that go through it (here: books, notes, …) and where the record points; If yes: the same names go to <proxy> through this server's tunnel; tunnel first, then the record is changed in place, no moment without an answer; If no: nothing changes, `moi route add` names still work through records of their own; Undo: `moi init domain`, answered with `none`, takes moi's record away and puts the old one back: it is saved in /var/lib/moi/archive/routes/<t>-wildcard/record-0.json first (the path is kept in `Wildcard.kept` and `remove` makes it again). Prompt `Change it? [y/N]` |
| wildcard.rs:122, 132, 152, 167, 168 | `the record that was there is kept in …`, `tunnel moi-atlas created`, `rules example.com and *.example.com → …`, `DNS record *.example.com → the tunnel (proxied)`, `… leads to the tunnel now (it was …)` | 3 | Changes (Cloudflare): tunnel `none → made (id …)`; one per rule `rule for example.com in the tunnel moi-atlas: none → example.com → https://127.0.0.1:443`; `DNS record *.example.com: CNAME … → CNAME → the tunnel moi-atlas (proxied through Cloudflare)` with the copy; (Server) the connector's program, token file and service |
| wildcard.rs:197 | `DNS record *.example.com deleted` | 3 | Change with before; and, when moi replaced another's, the previous record is made again (a Change of its own) |
| groups.rs domain_look (new) | — (the question was put again every time the group was named) | 1 | `*.example.com is yours, as you said on Nov 26; moi leaves it. `moi init domain --ask-catch-all` asks again`: a no said at a terminal is kept with its day, said once in the group's look, and the flag that asks again is named |
| cli.rs `--ask-catch-all` (new) | — | — | help: `Ask again whether moi's catch-all record at Cloudflare takes the place of the one you said stays yours` |
| wildcard.rs:58, 62, 74 | `the record … needs a Cloudflare API token`, `the token sees no zone for …: add the domain to Cloudflare first` | 2 | say what is missing, that nothing was changed, and the command that goes on; adding a domain is Steps (Domains → Onboard a domain) |

### moi route add / edit / remove (src/routes/public.rs, src/cli.rs)

| Where | Before | Fails | Now |
|---|---|---|---|
| public.rs:95 (`ask`) | `{question} [{default}]:` free text | 1 | every value is a Question with Now / Typed / If empty, prompt on its own line (`Its container:`, `Domain (like example.com):`, `Its public name:`, `Port:`, `E-mail:`, `Path (`none` for none):`, `Paths (a space between them, `none` for none):`, `Paths (`none`: every path):`) |
| public.rs:193 | `Containers with a web page:\n…\nWhich one gets a public name?` | 1 | Question "Which app gets a public name" with the list in Now |
| public.rs:319 | `Who may open it: only me …, or anyone? me/anyone` | 1 | `ask_choice`: "1. Me: only you, after Cloudflare's sign-in (a code e-mailed to you) / 2. Anyone: everybody on the internet; only the app's own login protects it" |
| public.rs:453 | `…\nGive it a public name all the same, or keep it at home only? [p/H]` | 1 | Question "A public name for BookOrbit, which serves video" (Now: Cloudflare's terms) with `ask_choice` "1. Home only: no public name (Enter) / 2. Public name all the same" |
| public.rs:480 | `At home, shall AdGuard Home answer {name} …` | 1 | yes/no Question with Now / If yes (certificate from Let's Encrypt) / If no / Undo `moi route edit` |
| public.rs:533 | `{name} is answered in the proxy by a route moi did not make:\n    {what}\nShall moi's route answer in its place? [y/N]` | 1 | Question "{name} in the reverse proxy <proxy>"; If yes: copy into /var/lib/moi/archive/routes, moi's comes first; If no; Undo `moi route remove {name}` + the copy; prompt `Let moi's route answer in its place? [y/N]` |
| public.rs:540, 575 | `…; nothing was changed. `moi route add` at a terminal asks …` | 1 | `…, and nothing was changed: `moi route add` at a terminal on this server asks whether moi's replaces it` |
| public.rs:567 | `{name} is set up at Cloudflare already, and not by moi:\n…\nReplace it with moi's? (A copy is kept; …) [y/N]` | 1 | Question "{name} at Cloudflare": Now: the record / application / rule there; If yes: moi's sign-in first, record changed in place, copies first; If no; Undo: `moi route remove` + the copies; prompt `Replace them with moi's? [y/N]` |
| cli.rs:3916 | plan lines, then `Make it? [y/N]` | 1 | Question "The public name {name}": Now (does not lead here, reached at home only); If yes: the plan lines as bullets; If no; Undo `moi route remove {name}` (route in the proxy first); prompt `Make it? [y/N]` |
| public.rs:114 / cli.rs:3918 | `nothing was changed` | 1 | `Nothing was changed: what is there stays as it is, and no public name was made.` |
| public.rs:599–634 (plan lines) | `only … opens it, after a one-time PIN from Cloudflare Access …`, `anyone opens it: … its own sign-in`, `open to everybody, without Access in front …`, `at Cloudflare: the record … whose rules … lead to the proxy`, `moi's route answers in place of …` | 1 | plain words: `after a sign-in at Cloudflare with a code e-mailed there (Cloudflare Access: …)`, `anyone on the internet opens it: … its own login`, `open to everybody, with no sign-in in front and no line in Cloudflare Access's log`, `the DNS record … to this server's tunnel …, which sends every name in … to the reverse proxy here (…)`, `moi's route in the reverse proxy answers in place of …` |
| public.rs:767–992, cli.rs:3970 | `done   …` lines (tunnel created, policy, Access application, rules, CNAME, route in the proxy, deleted / replaced (as it was: …)), `next: `moi route test …`` | 3 | one Change each (Cloudflare / Proxy) with before → after, why "you said yes to the public name …", copy path for what was replaced; `{name} is made. `moi route test {name}` follows it from the internet to the container and says where it stops, if it does.` |
| public.rs:861 | `… the name is off the air until moi's stands` | 1 | `… the name answers nobody for a moment, until moi's stands` |
| public.rs:970 | `the proxy does not answer for {name}: …` | 1 | `the reverse proxy does not answer for {name}: …`; what this run had made is undone, each undo a Change |
| public.rs:1019–1064 (remove) | `route … taken out of the proxy`, `DNS record of … deleted`, `Access application … deleted`, `the tunnel's rules … removed` | 3 | Changes with before; failures still `NOT undone (…)` |
| public.rs:203–415 (stops) | `there is no container …`, `` `x` is not a host name``, `… is a name of moi's already: …`, `` `x` is not a port``, `` `x` is neither `me` nor `anyone` ``, `the token sees no zone …` | 1 | each says that nothing was changed and the command or value that goes on |
| cli.rs:4027–4037 (`route edit` at home) | `Its name on the LAN, the first part (Enter keeps it):`, `The port of its page …`, `Switch its name on or off? on/off …`, `Show it on Homepage? yes/no …` | 1 | Questions "The name of {container} at home" (Now / Typed / If empty / Undo), "The port of {container}'s page"; on/off and Homepage are `ask_choice` with "Keep it as it is" first |
| cli.rs:4044 | `nothing to change: …` | 1 | `nothing was said to change, so nothing was changed: give …` |
| cli.rs:4072 | `{container} is on {on} from now on ([network] connect)` | 1 | `{container} stays on {on}: the daemon connects it again whenever it is made anew (written as [network] connect)` |
| cli.rs:4082 | `{name} is a name on the LAN, which …: `moi route edit {name} --off` switches it off` | 1 | `{name} is a name at home, which its container has as long as it is there, so nothing was changed: …` |
| lan.rs:630–651 | `{c} is {new}.home from now on`, `the page of {c} is on port {p}`, `{c} has no name on the LAN any more`, `{c} gets its name on the LAN` | 1 | `{c} is to be {new}.home at home: its route in the reverse proxy changes now`, `the reverse proxy is to send {c}'s visitors to its port {p}`, `{c} is to have no name at home: its route goes from the reverse proxy now (`moi route edit … --on` gives it back)`, `{c} is to have its name at home again: its route is written now`; the route itself is a Change (Proxy) |
| lan.rs:680, 682 | `{name} is shown on Homepage: moi keeps a card for it` / `… keeps no card for it` | 1 | `{name} is to be shown on Homepage: moi makes its card now and keeps it (… --homepage no takes it away)` / `{name} is not to be shown …: moi takes its card away now and makes none again (… --homepage yes brings it back)` |
| lan.rs:464 (daemon) | `kept.repaired` line only | 3 | also a Change (Proxy) with the copy; LAN routes added / changed / removed and container network connects by the daemon are Changes too |
| routes.rs:281–297 (Nginx Proxy Manager login) | `{why}\nmoi writes its routes into Nginx Proxy Manager … Users → Add User …\nThat user's e-mail address (Enter to stop):`, `Its password (not shown as you type):` | 2 | Steps "In Nginx Proxy Manager: a user for moi" (open its admin page on its own line; Click Users at the top, then Add User …; permission Proxy Hosts: Manage); Question text for the e-mail, `Question::secret` "Password:"; the login is tried before it is stored; Changes for the secret and `[routes]` |
| routes.rs:344 | `{why} `moi route list` at a terminal asks for it` | 2 | `{why} Nothing was changed: `moi route list` at a terminal on this server asks for a login and shows how to make one` |
| routes.rs:490, 509 | `no name can be written: {why}`, `no names yet` | 1 | `no name can be written into the reverse proxy: {why}`, `no names yet: the daemon gives every container with a web page a name at home within five minutes, and `moi route add <container>` gives one a public name` |
| routes.rs (list) | `open to everybody, without Access in front and without a line in its log:` | 1 | `open to everybody, with no sign-in in front (Cloudflare Access) and no line in its log:` |
| cli.rs (clap) | route doc comments | 1 | `moi route add --help` explains each flag plainly (who, health, public, block, only, keyword, video, at-home, domain) |

### moi cloudflare r2 (src/cloudflare/r2/setup.rs, src/cloudflare/r2.rs)

| Where | Before | Fails | Now |
|---|---|---|---|
| setup.rs:171–178 (from init, no token) | `Back up off this server to Cloudflare R2, or share context through it? moi's Cloudflare token comes first: …` | 1 | `A copy of the backups off this server, and links to its description for AI chats, are kept in Cloudflare R2, which moi reaches with a Cloudflare API token it does not have yet: `moi cloudflare r2` on this server asks for the token, shows how to make it, then asks about these two. Nothing was changed.` |
| setup.rs:199 | `Back up off this server to Cloudflare R2? …` | 1 | Question "A copy of the backups off this server, in Cloudflare R2": Now (kept in <dir> only); If yes (bucket, restic, password, guard); If no; Undo `moi uninstall` asks |
| setup.rs:205 | `This server backs up to the R2 bucket {old}, which moi did not make. Back up to a bucket of moi's own instead? …` | 1 | Question "The copy of the backups off this server, in the R2 bucket {old}"; Undo: `moi undo` lists it once it is done, with the code that undoes it: it puts /etc/moi/moi.toml back as it was, with [backup.offsite] as it said before |
| setup.rs:223 | `Share context through R2? …` | 1 | Question "Links to this server's description for AI chats (`moi context share`)", prompt `Make the bucket for them? [y/N]` |
| setup.rs:354–365 | `R2 is not switched on …:\n  {OVERVIEW}\nThere, go through Cloudflare's checkout …\nPress Enter when it is on:` | 2 | Steps "At Cloudflare: switch R2 on for your account" (prices page and R2 Overview each on their own line; the checkout); Question prompt `Press Enter when R2 is on (`stop` stops here):`; without a terminal `R2 is not switched on …, so nothing was changed.` + the Steps |
| setup.rs:374 | `the API token lacks …: add it to the token (Cloudflare dashboard → My Profile → API Tokens → Edit) …` | 2 | `token::add_permissions` Steps (⋯ → Edit, not Roll; + Add more; Continue to summary → Update token) |
| setup.rs:409 | `made the bucket {name}` | 3 | Change (Cloudflare) `R2 bucket {name}: none → made, private, empty`; undo `moi uninstall` asks, with its size; inside a task "Making the bucket {name}" |
| setup.rs:415–432 | `The account already has a bucket {name} …\nAnother name for moi's bucket [{other}]:` | 1 | Question "A name for moi's {role} bucket" (Now: taken; If empty: it is {other}); prompt `Its name:` |
| r2.rs:36 / setup.rs:452 (S3 keys) | `Open {OVERVIEW} … Account Details → API Tokens → Manage → Create API token, with Permissions … Specify bucket(s) …` | 2 | Steps "At Cloudflare: S3 keys for …": open "R2 Object Storage → Overview" (own line); Manage next to API Tokens; Create Account API token (why not a User one); name, Object Read & Write, these buckets only, TTL; Careful: the Secret Access Key is shown once |
| setup.rs:486, 487 | `Access Key ID (not shown as you type):`, `Secret Access Key (not shown as you type):` | 1 | Access Key ID is `Question::text` (shown), Secret Access Key `Question::secret`; trial inside a task "Trying the keys on every bucket"; Changes for both secrets |
| setup.rs:476, 484, 496 | `Nobody is here to type them …`, `the keys were not typed: …`, `the keys do not work (…): nothing was written to moi.toml` | 1 | `… so nothing was written to moi.toml: make them again as above, then `moi cloudflare r2`` etc. |
| setup.rs:314, 320 | `Backups go off this server into …`, `` `moi context share` gives links from …`` | 3 | the config sections are Changes (Server) with before → after; the sentences say from when |
| setup.rs:243 | `there is no room for a second copy inside the guard's limit …` | 1 | `there is no room for a second copy within the limit moi keeps under Cloudflare's free amount …` |
| setup.rs:551 | `The bucket {} holds {size}: … Type its name to delete it, or press Enter to keep it:` | 1 | Question "The old bucket {old}" (Now: size and history; Typed: deleted with its keys, [backup.offsite.previous] goes; If empty: kept; Undo: none); prompt `Type its name to delete it (Enter keeps it):` |
| setup.rs:556, 569, 581 | `{old} was kept (…)`, `{old} and the {n} objects in it were deleted. …`, `That is not its name.` | 1, 3 | `{old} was kept, and nothing was changed: `moi cloudflare r2` at a terminal asks about it again.`; deletion is a Change (Cloudflare) with `{size} in {n} objects` before, and `[backup.offsite.previous]` removal a Change (Server); `That is not its name ({old}), so nothing was deleted.` |

### moi certificate (src/certificate.rs) — also by the daemon

| Where | Before | Fails | Now |
|---|---|---|---|
| certificate.rs:531 | `a certificate from Let's Encrypt for …, until …, in …` | 3 | Change (Proxy) `certificate in Traefik (dokploy-traefik): for … until … → from Let's Encrypt for …, until … (proved with a TXT record _acme-challenge at Cloudflare, removed again)`, why fresh / due / forced; the daemon's renewal records it too |
| certificate.rs:548 | `the certificate for … taken out of the proxy` | 3 | Change with before |
| certificate.rs:500, 507 | `a certificate for … needs the Cloudflare API token …` | 1 | names the token's missing permission and `moi init domain` |
| certificate.rs:263 | CAA text | 2 | wording only (the record's fields still in one line; its dashboard address is still inline — not yet Steps) |

### moi context share, the first time (src/context/share/setup.rs)

| Where | Before | Fails | Now |
|---|---|---|---|
| setup.rs:104–124 | `Sharing needs a private bucket …\nCloudflare R2: type your account ID (…)\n…\nAccount ID or address:` | 1, 2 | Question "Where the bucket for shared links is" (Now: what share does, that it has no bucket and moi no token; Typed: account ID from R2 Object Storage → Overview / https:// address); prompt `Account ID or address:` |
| setup.rs:132 | `The bucket's region [us-east-1]:` | 1 | Question "The bucket's region", prompt `Region:` |
| setup.rs:138–142 | `Create the bucket if there is none yet: Cloudflare dashboard → R2 Object Storage → Create bucket …\nBucket name [{usual}]:` | 2 | Steps "At Cloudflare: a private bucket" (Overview on its own line; Create bucket …; Careful: leave it private); prompt `Bucket name:` |
| setup.rs:157–165 | `Now its keys. …\nAccess Key ID (not shown as you type):` | 1, 2 | the R2 key Steps; ID shown, Secret `Question::secret`; Changes for the secrets and `[context.share]` |
| setup.rs:173 | `The keys work, but there is no bucket … Create it and press Enter, or type another name:` | 1 | Question "The bucket {b}", prompt `Another name, or Enter once it is made:` |
| setup.rs:184, 189 | `there is no bucket …: nothing was stored`, `the keys do not work …: nothing was stored` | 1 | `…, so nothing was stored: make it/them, then `moi context share` again` |

### The tunnel's connector (src/cloudflare/tunnel.rs) — `moi ssh up`, `moi route add`, `moi init domain`

| Where | Before | Fails | Now |
|---|---|---|---|
| tunnel.rs:152, 172, 190, 195 | `cloudflared … installed in …`, `moi-tunnel.service started/restarted with N edge connections`, `… removed` | 3 | Changes (Server): the program, `/etc/moi/tunnel-token` (root only), `service moi-tunnel.service: none → cloudflared … enabled at boot and running, N connections to Cloudflare`, the old version removed; undo `moi uninstall`. `up` returns no lines any more |

### The reverse proxy (src/proxy/*.rs)

| Where | Before | Fails | Now |
|---|---|---|---|
| npm.rs:53 | `{name} does not publish its port 81 on this machine, so its API cannot be asked` | 1 | `{name} does not publish its admin port 81 on this server, so moi cannot reach its API to write routes: publish it (ports: - "81:81" in its compose file) and run this again` |
| traefik.rs:73 | `{inside}, which {name}'s file provider watches, is not mounted from this machine` | 1 | `{inside}, the directory {name} reads routes from (its file provider), is not mounted from this server, so moi has nowhere to write its routes: mount it …` |
| traefik.rs:88 | `{file} is there and is not moi's` | 1 | `{file} is there and moi did not write it, so moi leaves it as it is and writes no routes: move it away if nothing uses it` |

## The tunnel connector

### the connector (`moi init domain`, `moi route add`, `moi ssh up`, `moi cloudflare status`)

| Where | Before | Fails | Now |
|---|---|---|---|
| src/cloudflare/tunnel.rs:202 | `{SERVICE} has no connection to Cloudflare after {CONNECT} s ({why}): journalctl -u {SERVICE}. Nothing leads to it yet; `moi ssh up` again goes on from here, `moi ssh down` removes it` | 1, 2, 3 | `moi's tunnel connector (moi-tunnel.service) is not connected to Cloudflare after 60 seconds, so moi changed no DNS record, tunnel rule or sign-in at Cloudflare: your names lead where they did before.` / `Why: {cause}.` / `What moi-tunnel.service wrote last (journalctl -u moi-tunnel.service -n 15):` + the 15 lines, indented / `` `systemctl status moi-tunnel.service` shows how it is now. Once it is put right, run the same command again: moi takes a free port for it by itself.`` |
| src/cloudflare/tunnel.rs:181 | `{SERVICE} did not connect to Cloudflare within {CONNECT} s as it was to be ({why}): it runs as before again. journalctl -u {SERVICE}` | 1, 3 | the message above, with `Why: with cloudflared {version} {cause}; it runs as it did before again.` |
| src/cloudflare/tunnel.rs:105 | `no edge connections` (a cause) | 1 | `it runs, but has no connection to Cloudflare: this server may not reach Cloudflare (outgoing port 7844), or the tunnel's secret is no longer the tunnel's` |
| new | — | — | cause: `another cloudflared on this server holds the port moi's connector reports on: cloudflared.service` (another program: `another program (NAME) on this server holds …: UNIT`, or `process PID` without a unit) |
| new | — | — | cause after a move: `…: cloudflared.service; moi moved it from port 20241 to 20242, and there {cause}` |
| new | — | — | cause: `moi-tunnel.service is not running: it stopped, or it stops again right after it starts` |
| new | — | — | cause: `it does not answer on 127.0.0.1:PORT, where it says whether it is connected ({error})` |
| new | — | — | no journal: `moi-tunnel.service wrote nothing to the journal (journalctl -u moi-tunnel.service -n 15).` |
| new | — | — | every port held: `every port from 20241 to 20260 on this server is held by another program (`sudo ss -ltnp` shows which), so moi's tunnel connector has none left to report on whether it is connected. Stop one of them, then run this command again` |
| new | — | — | wait on a terminal: `waiting for the tunnel to connect to Cloudflare…`, explained `no name is pointed at the tunnel before its connector is connected`; fails as `another program holds its port` / `not connected` |
| src/cloudflare/tunnel.rs:118–139 | the plan's lines (download, secret, start, restart, the service) | — | unchanged; new line: `the connector reports on port 20242 from now on, not 20241: another cloudflared on this server holds the port moi's connector reports on: cloudflared.service` |
| new (Change, Server) | — | — | `the port moi-tunnel.service reports on (in /etc/systemd/system/moi-tunnel.service)`: `127.0.0.1:20241 → 127.0.0.1:20242: the next free port`, why `another cloudflared … : cloudflared.service, so moi's connector could not start there`, undo `none needed: the port is moi's to choose, and `moi check ssh` reads the new one` |
| new (Change, Server; `tunnel::repair`) | — | — | `service moi-tunnel.service`: `running, not connected → started again`, why `it was not connected to Cloudflare`, undo `none needed: it is the same connector, started again` |

### `moi init` (the domain group's look)

| Where | Before | Fails | Now |
|---|---|---|---|
| new (src/init/groups.rs, `domain_look`) | — | — | `• …: moi's tunnel connector (moi-tunnel.service) is not connected to Cloudflare, so no public name reaches this server: {cause}` (first to-do of the group) |

### `moi config check`

| Where | Before | Fails | Now |
|---|---|---|---|
| src/config/schema.rs:1391 | `must be address:port, like 127.0.0.1:20241` (error for `[cloudflare] metrics`) | 3 | the key is no longer read; it loads with the warning `cloudflare.metrics: is not used any more: moi picks a free port for its tunnel connector by itself (this line can go)` |

## moi ssh, moi devbox (moi's part), moi firewall and moi secret

### moi ssh up (src/ssh.rs, cli.rs `ssh`)

| Where | Before | Fails | Now |
|---|---|---|---|
| src/ssh.rs:86 | `SSH from anywhere is not set up on this server: `moi ssh up`` | — | `… : `moi ssh up`` |
| src/ssh.rs:199-200 | `fn yes`: `host.ask(question, 600 s)` | 1 | removed: every yes/no is a `Question` through `talk::ask_yes_no` |
| src/ssh.rs:245 | `token::ask(…)` | — | `token::request(…)` (the alias `token::ask` is gone) |
| src/ssh.rs:252-255 | STOP token: `{why}. `moi ssh up` at a terminal asks for the token and shows where it is made, with these permissions: …` | 2 | same, with `moi ssh up`; the token question itself (cloudflare area) carries the Steps |
| src/ssh.rs:262 | `the token sees no zone: add your domain to Cloudflare first` | 2 | `the Cloudflare API token sees no domain: add your domain to Cloudflare first (https://dash.cloudflare.com → Add a domain), then `moi ssh up`` |
| src/ssh.rs:290 | ok token: `the API token may do what moi needs in X` | — | `the Cloudflare API token may do what moi needs in X` |
| src/ssh.rs:292 | `X is in another Cloudflare account …: `moi ssh down` first …` | — | `… `moi ssh down` first …` |
| src/ssh.rs:302 | `the Zero Trust organisation cannot be looked at: {e}` | 1 | `Cloudflare's Zero Trust (where the sign-in in front of the name lives) cannot be looked at: {e}` |
| src/ssh.rs:304-307 (organisation_steps) | text steps + `Then `moi ssh up` again` | 2 | STOP `This Cloudflare account has no Zero Trust organisation yet: make it, then run `moi ssh up` again.` + Steps "At Cloudflare: make the account's Zero Trust organisation (free, a few minutes)": Why; 1. Open https://dash.cloudflare.com/ (own line); 2. account → Zero Trust; 3. team name (e.g. atlas → atlas.cloudflareaccess.com); 4. Careful: Free plan, payment details asked and not charged; 5. finish onboarding; Then / If not. Shared with `moi route add` (routes/public.rs) |
| src/ssh.rs:309-312 | `{steps}Press Enter when it is done (moi looks again), or type `no` to stop: ` (30 min) | 1, 2 | Question::text "Cloudflare Zero Trust, for the sign-in in front of the name", after the Steps; Now: no organisation, nothing changed so far; If empty: moi asks Cloudflare again; typing no stops. `Press Enter when it is done, or type no to stop` |
| src/ssh.rs:330-335 | `X is in use, by something moi did not make:\n{list}\nReplace it with moi's tunnel and sign-in? What is there is deleted at Cloudflare. [y/N] ` | 1 | Question "X is in use at Cloudflare, by something moi did not make"; Now: each thing; If yes: moi's tunnel and sign-in first, then deletes/changes what is listed; If no: nothing changes, another name works at once (`moi ssh up --hostname ssh-atlas.example.com`); Undo: `moi ssh down --rollback <archive>` puts back each thing replaced, as Cloudflare had it (kept in its record.json), and made over an SSH connection and not confirmed, it comes back by itself; `moi ssh down` alone removes moi's and puts nothing back. `Replace it with moi's? [y/N]` |
| src/ssh.rs:338-341 | change name: `… replaced, as you said, once moi's own works:` | — | `… once moi's own way in works:` |
| src/ssh.rs:351-357 | STOP name: `… Another name works at once: `moi ssh up --hostname …`` | — | `moi ssh up --hostname …` |
| src/ssh.rs:369-374 | `create the tunnel X, this server's own, beside whatever else the account has` | 1 | `create the tunnel X: a connection this server makes out to Cloudflare, so that SSH reaches it with no port open on your router; other tunnels of the account stay as they are` |
| src/ssh.rs:397-401 | connector: `{todo}; then wait for its connection to Cloudflare` | 1 | `the tunnel's secret in /etc/moi/tunnel-token (root only); moi-tunnel.service: a host service, started at boot, under a user of its own; then wait until it is connected to Cloudflare` |
| src/ssh.rs:411-419 | `Your email address: the only one that may sign in at Cloudflare Access (a one-time PIN is sent to it): ` | 1 | Question::text "Who may pass the sign-in in front of X"; Now: only this address passes, Cloudflare e-mails it a code; If empty: STOP, asked again. `Your e-mail address` |
| src/ssh.rs:422-427 | STOP access: `moi does not know yet whose email address may sign in: `moi ssh up` at a terminal asks for it once` | — | `moi does not know yet whose e-mail address may pass the sign-in: `moi ssh up` at a terminal asks for it once` |
| src/ssh.rs:473-499 | access: `… only X signs in, by a one-time PIN sent there, for a month`; `the one-time PIN switched on as a way to sign in`; `sshd trusts its short-lived certificates (…)` | 1 | `only X passes, with a code Cloudflare e-mails there at each sign-in (once a month)`; `sign-in by a code sent by e-mail (one-time PIN) switched on for the account`; `sshd trusts the short-lived certificates of the terminal in the browser (…; sshd is reloaded, open sessions stay)`; alias: `where X logs in as me, a second name made for the account owner` |
| src/ssh.rs:513-515 | rule: `X: name → ssh://localhost:22 (exact names before wildcards, …)` | 1 | `the tunnel's rule name → ssh://localhost:22: connections for name go to this server's SSH (the tunnel's other rules stay)`; ok: `the tunnel's rule name → …` |
| src/ssh.rs:522-536 | dns: `CNAME X → T, proxied` / `a proxied CNAME X → T, last: …` / `the CNAME X points at T again (it is …)` | 1 | `DNS record X → the tunnel T, proxied` / `the DNS record X → the tunnel T (a proxied CNAME), made last: the name leads nowhere before the sign-in stands` / `the DNS record X leads to the tunnel T again (it is …)` |
| src/ssh.rs:542 | `afterwards: the tunnel is asked for https://X/ from outside` | 1 | `afterwards: moi connects to https://X/ from outside, as a computer would` |
| src/ssh.rs:550-552 | `write [ssh] to moi.toml; snapshot, CONTEXT.md…` | — | `write [ssh] into moi.toml; snapshot and CONTEXT.md…` |
| src/ssh.rs:686-690 | `could not be asked (`sshd -T`): check that passwords and root logins are off` | 2 | `sshd could not be asked how it is set (`sudo sshd -T` failed): check by hand that `passwordauthentication no` and `permitrootlogin prohibit-password` are in its output` |
| src/ssh.rs:694 | `public keys only, no root login with a password` | — | `keys only: no password logins, no root login with a password` |
| src/ssh.rs:700 (needs_passwords) | `not turned off: no key may log in as X yet: on this server, moi ssh connect prints the lines for your computer` | 2 | `… no key may log in as X yet, and without passwords nobody could: on this server, moi ssh connect prints the command for your computer; run it there, then the line it ends with here, then moi ssh up again` |
| src/ssh.rs:707-713 | `turn password logins off, for every user (…): keys only from then on` | 1 | `turn password logins off for every user (…; sshd is reloaded, open sessions stay): from then on only a computer whose key is let in (`moi ssh authorize`) logs in` |
| (new) apply | `done   …` lines from the apply | 1, 3 | Changes: Cloudflare (tunnel, Access policy/app, sign-in method, rules, DNS record — recorded by cloudflare::pieces under `pieces::because`), what was replaced with copy …/record.json and undo; Server: user name alias (useradd), sshd files 00-moi-access.conf + CA, sshd keys-only, [ssh] in moi.toml, the rollback timer |
| (new) apply | the wait for the connector | 3 | ui task "Connecting this server to Cloudflare's tunnel" ended with ok/why; `tunnel::connect` then `tunnel::wait_connected` before the sign-in, rule and record (its error is the tunnel's plain-words message) |
| src/ssh.rs:325-326 | `; for the backups' bucket it will also need …` (`trial.later`) | — | same words, from `trial.missing()` less what `Scope::Ssh` needs; the token asked through `token::request_for(…, &[Scope::Ssh])` |
| src/ssh.rs:1076 | `nothing waits for confirmation` | 1 | `nothing waits for confirmation: no change made over SSH is pending` |
| src/ssh.rs:1085-1087 | `the rollback timer could not be stopped: on this server, now, sudo systemctl stop …` | — | unchanged meaning, `sudo` kept |
| src/ssh.rs:1090 | `kept: the change is permanent (its record is in DIR)` | 3 | `kept: the change stays as it is` + Change (Server) the rollback timer: armed → stopped |
| src/ssh.rs over-SSH | `not changing the way in through itself without a way back: systemd-run could not schedule the rollback. Nothing was changed` | 1 | `nothing was changed: you are connected through the way in this changes, and moi changes it only with a way back, but systemd-run could not schedule the automatic rollback. Run `moi ssh up` at the server's own console instead` |
| src/ssh.rs (up over SSH) | `Now open a NEW connection … within 5 minutes. Without it, everything is put back as it was.` | — | same, with `moi ssh confirm`; Change (Server) the rollback timer moi-ssh-rollback: armed for 5 minutes |
| src/ssh.rs:1109 | `… `moi ssh up` again goes on from here; `moi ssh down` removes what was made so far` | — | ``moi ssh up` again goes on from where this stopped; `moi ssh down` removes what was made so far` |
| cli.rs:3622ff (ssh up) | `Apply this plan? [y/N] ` | 1 | Question "The plan above"; Now/If yes/If no/Undo (`moi ssh down`). `Apply it? [y/N]` |
| cli.rs (ssh up) | handshake check | 3 | inside ui task "Connecting to https://X/ from outside" |

### moi ssh down / rollback (src/ssh.rs)

| Where | Before | Fails | Now |
|---|---|---|---|
| src/ssh.rs:1125-1194 | `delete the DNS record of X`, `remove the rule of X from the tunnel`, `delete the Access application …`, `remove the user name …`, `delete the tunnel T`, `delete the policy …` (and `would …`) | 1, 3 | Changes (Cloudflare / Server) with before → gone, why (`you ran `moi ssh down`` or `nothing of moi's goes through this server's tunnel any more`), undo (`moi ssh up` makes it again); dry run: `would change …: … → gone` |
| src/ssh.rs:1199 | `the one-time PIN stays a way to sign in to the account: other applications may have begun to offer it` | 1 | `sign-in by a code sent by e-mail (one-time PIN) stays switched on for the Cloudflare account: other applications of yours may use it` |
| src/ssh.rs:1253 | `the token does not see the zone of X: …` | — | unchanged |
| src/ssh.rs:1263-1269 (asked only at a terminal) | `You are connected through this tunnel: removing it ends this session …\nType the name to go on: ` / `nothing was removed` | 1 | Question::text "You are connected through X, the way in this removes"; Now / If typed / If empty / Undo; `Type X to remove it`; refused: `nothing was removed: this session came in through X, and removing it ends the session. `moi ssh down` at a terminal removes it once X is typed` |
| src/ssh.rs:1283-1296 | `sshd takes keys only (…). Turn password logins on again? [y/N] `; `remove … and reload sshd …`; `sshd stays on keys only: delete … and reload sshd if passwords are to work again` | 1, 2 | Question "Password logins to this server"; Now/If yes/If no/Undo. `Turn password logins on again? [y/N]`; yes: Change (Server) sshd: keys only → passwords accepted; no: `sshd stays on keys only: `sudo rm /etc/ssh/sshd_config.d/00-moi-keys-only.conf`, then `sudo systemctl reload ssh` (sshd on some systems), turn passwords on again` |
| src/ssh.rs:1301 | `remove moi's [ssh] block from moi.toml` | 1 | Change (Server) [ssh] in moi.toml → gone |
| src/ssh.rs:1317 | `DIR holds no record of an `up`` | — | `DIR holds no record of a `moi ssh up`: nothing to put back from there` |
| src/ssh.rs:1332 | `put back {thing}` | 1, 3 | Change (Cloudflare) thing: moi's → put back as it was; because a change made over SSH was not confirmed in time; copy record.json (a rule is recorded by cloudflare::pieces, under the same reason) |
| src/ssh.rs:1370 | `remove … and reload sshd (password logins are as they were)` | 1 | Change (Server) sshd: keys only → passwords accepted, as before |
| cli.rs (ssh down) | token via `secret::ask_and_store` | 1, 2 | `token::request_for(…, &[Scope::Ssh])` (Question with the token Steps) |

### moi ssh connect / authorize / status (src/ssh.rs, cli.rs)

| Where | Before | Fails | Now |
|---|---|---|---|
| src/ssh.rs:1528-1532 | `Run this on each computer (macOS or Linux) … It needs Cloudflare's `cloudflared` there … To undo it on a computer, paste this there: …` | 2 | Steps "On each computer that should reach the server with `ssh atlas`": Why; 1. Install cloudflared (macOS `brew install cloudflared`; Linux: https://pkg.cloudflare.com/ on its own line); 2. paste the whole command; 3. what it writes (one block in ~/.ssh/config, known_hosts file, a key if none) and the undo; 4. the `moi ssh authorize '…'` line on the server; 5. `ssh atlas`. Then: `Done. Connect with: ssh atlas`, browser sign-in (e-mail → Send login code → code from noreply@notify.cloudflare.com → Sign in). If not: `cloudflared: command not found`, `Permission denied (publickey)`, `That account does not have access.`. Instead, On Windows: WSL, or cloudflared's MSI (https://github.com/cloudflare/cloudflared/releases/latest/download/cloudflared-windows-amd64.msi) with ProxyCommand `cloudflared access ssh --hostname %h` |
| src/ssh.rs:1484,1489,1613 | `X is not a public key` … | — | unchanged |
| cli.rs (authorize) | `{label} may now log in as {user}` | 3 | Change (Server) `authorized_keys of {user}`: + {label}; undo `moi ssh authorize` cannot remove: delete the line |
| src/ssh.rs:1790 | `  connector  {version}` | 1 | `  program    {version}` |
| src/ssh.rs:1793 | `  ingress    X → …` | 1 | `  rule       X → …` |
| src/ssh.rs status | `waits for `moi ssh confirm``; `everything moi has at Cloudflare: `moi cloudflare status`` | — | `moi …` |
| src/ssh.rs:1828 | `everything already up to date` | 1 | `everything is already as it should be: nothing to change` |

### moi devbox up / down — moi's part (src/devbox.rs, src/devbox/dns.rs, src/devbox/router.rs, src/devbox/records.rs, cli.rs `devbox`)

| Where | Before | Fails | Now |
|---|---|---|---|
| src/devbox.rs:557 | `moi does this for you with a Cloudflare API token: {why}. `moi devbox up` asks for one …` | — | `moi devbox up` at a terminal asks for one |
| src/devbox.rs (token, none stored) | `secret::ask_until_it_works` with a prompt string | 1, 2 | Question::secret "A Cloudflare API token, for the DNS record X" after `token::new_token` Steps; Now/If typed/If empty/Undo (`moi devbox down`, `moi secret unset cloudflare_api_token`) |
| src/devbox.rs (token stored, lacks DNS) | asked for a new token | 2 | Steps `token::add_permissions` (Edit the token, its value stays), then a choice: `Try the token again (I edited it)` / `Type another token` / `Leave the record to me` |
| src/devbox.rs:569 | DNS replace: `matches!(answer, "y"…)` | 1 | `talk::ask_yes_no` on dns::question |
| src/devbox/dns.rs:197-204 | `\nX has a DNS record that moi did not make: …\n moi can replace it with its own …\nReplace it? [y/N] ` | 1, 2 | Question "X has a DNS record that moi did not make"; Now: what it answers with today; If yes: the changes, daemon keeps it current; If no: the record stays yours, devbox set up all the same; Undo: `moi undo` lists it once it is done, with the code that undoes it: it puts the record back as Cloudflare has it now; `moi devbox down` deletes moi's. `Replace it? [y/N]` |
| src/devbox/dns.rs:223 | `X is in no zone the Cloudflare API token can see` | 2 | `X is in no domain the Cloudflare API token can see: include it in the token's Zone Resources (https://dash.cloudflare.com/profile/api-tokens → ⋯ → Edit)` |
| src/devbox/dns.rs:291 | `left to you: the DNS record of X stays yours …` + `moi keeps it for you once it may replace it: `moi devbox up` …` | — | same with `moi devbox up` at a terminal |
| src/devbox/dns.rs:309 | `warning: the DDNS container C also writes X: two writers fight over the record; take X out of its settings` | 2 | `… two programs would change the same record back and forth; take X out of C's settings (its DOMAINS)` |
| src/devbox/dns.rs:331,340,347 | `created A X → …`, `pointed A X at …`, `deleted … , as you agreed` | 1, 3 | Changes (Cloudflare) DNS record A X: before → after, why (devbox's SSH host name follows this server's address / you said yes to replacing), undo |
| src/devbox/dns.rs:397 (daemon keep_current) | `devbox dns: OLD → NEW` | 3 | Change (Cloudflare) DNS record A X: OLD → NEW; because this server's public address changed (recorded by the daemon); returned line kept (Kuma push message contract) |
| src/devbox/dns.rs:413 | `deleted A X, moi's record` | 1 | Change (Cloudflare) → gone; dry run `would change …` |
| src/devbox.rs:599 | `{left}\n (moi could not ask the router over UPnP: {why})` | 2 | plan line + Steps "On your router: forward TCP port 22 to this server's port P" (router page address on its own line, where to find port forwarding, the rule with Careful, DHCP reservation; Then: from a phone on mobile data; If not: internal address/port, CGNAT) |
| src/devbox.rs:617 | `Your router (A) lets programs open ports (UPnP). Shall moi open port 22 on it for devbox's SSH (to this server's port P) and keep it open? [Y/n] ` | 1 | Question "Port 22 on your router (A), for devbox's SSH"; Now: nothing forwarded, `ssh devbox` and Rex do not reach the server from outside; If yes: forward to this server port P, named on the router, daemon re-opens every 10 minutes; If no: forward it yourself; Undo: `moi devbox up --no-router-port`, `moi devbox down`. `Open it, and keep it open? [Y/n]` |
| src/devbox.rs (no UPnP / theirs) | nothing said (NoUpnp) / `the router forwards port 22 to … today` | 2 | router Steps in the plan |
| src/devbox.rs:643-650 (both keep `devbox up --firewall <ufw\|nftables\|none>` as the other way) | `moi does not manage this server's firewall …\nSwitch it on in moi.toml …, or `devbox up --firewall …`` / INPUT chain | 2 | `no firewall is in charge of this server: … nowhere to let devbox's ports (SSH, the editor) in.\nStart the firewall this system ships, letting SSH in first (`sudo ufw allow OpenSSH`, then `sudo ufw enable`; or `sudo systemctl enable --now firewalld`), then `moi devbox up` again` / `devbox's ports are let in by rules in the INPUT chain … then `moi devbox up` again` |
| src/devbox.rs:701-716 | `Router: {line}` / `Router: {why}. Forward TCP port 22 to A:P (this server) yourself, …` | 1, 2, 3 | Change (Router) port 22 on the router (A): none → forwards to A:P; failure: the reason + router Steps; the UPnP search and open inside ui tasks ("Asking the router whether programs may open its ports (UPnP)", "Opening port 22 on the router") |
| src/devbox.rs:789,804 (down) | `Router: would …` / `DNS: would …` | 1 | the would-lines of the Changes (`would change port 22 on the router …: … → closed`) |
| src/devbox/router.rs:165-169 (daemon keep_open) | `opened again: …` | 3 | Change (Router) recorded by the daemon: `the router had dropped …` |
| src/devbox/router.rs:206-214 | `port 22 on the router (A) closed` / `NOT closed: …` | 1, 3 | Change (Router) forwards → closed; failure kept as text |
| (new) | the public address | 3 | ui task "Asking for this server's public address" (api.ipify.org) |
| src/devbox/records.rs:71 + cli.rs | `moi: X added to backup.paths in moi.toml` | 1, 3 | Change (Server) backup.paths in moi.toml: + X; because devbox's configuration, secrets and keys are part of this server |
| cli.rs (devbox route) | `… that takes the Cloudflare API token `moi devbox up` asks for at a terminal` | — | `moi devbox up` |
| cli.rs (devbox off) | `the devbox integration is switched off ([devbox] enabled = false in moi.toml)` | 2 | `… : set it to true there to use `moi devbox`` |
| cli.rs (devbox down) | token: `secret::ask_and_store(prompt)` | 1, 2 | Question::secret with the token Steps |
| src/devbox.rs (devbox's questions) | `host.ask` / `host.ask_secret` | — | devbox's own text, passed through unchanged (`devbox_question`, UFCS `Host::ask`) |
| src/devbox.rs `under_moi` (new) | devbox's plan: `left to you: route https://X to Y` | 1 | `moi: https://X is a public name of moi's, only for you, to Y (`moi route test X`)`; before one is made `+ moi: make https://X a public name of its own, only for you, to Y, with its monitor`; without a token `… once moi has a Cloudflare API token: `moi devbox up` at a terminal asks for one` |
| src/devbox.rs `under_moi` (new) | devbox's plan: the Kuma push monitor `left to you` | 1 | `+ moi: an Uptime Kuma push monitor "Devbox Updates" (heartbeat interval 26 h), which every update reports to` |
| src/devbox.rs `under_moi` (new) | devbox's plan: `routing left to you` | 1 | `routing: moi's` |
| src/devbox.rs `commands_here` (new) | devbox's plan names `devbox <command>`, `sudo devbox <command>` | 2 | `moi devbox <command>`: the program the owner typed, without sudo |
| src/devbox.rs `run_as` (new) | devbox's errors: `devbox pair: the pairing link expired before a key came: run `devbox pair` again` | 2 | the same through `commands_here`: `moi devbox pair: … run `moi devbox pair` again` |
| everywhere (`sudo moi …`, 450 strings) | `sudo moi init`, `sudo moi doctor --fix`, … | 2 | `moi init`, `moi doctor --fix`: moi starts itself again through sudo (src/elevate.rs), so the command is typed as it is; `tests/talk.rs` `no_command_moi_names_starts_with_sudo` |
| src/screen.rs, the devbox line (new) | `awake` / `asleep` | 1 | `awake: 13 min until it sleeps (last: <devbox's words>)`, `awake: running <what>`, `asleep since 22:14`, then ` · 2 devices: iPhone (devbox, server), Mac (server)` |
| src/screen.rs, a problem (new) | — | 2 | `devbox's SSH has banned <devbox's sentence of the ban>`, command `moi devbox ssh unban <address>`; only for an address that could be the owner's (`yours` or the house's), never a stranger's |

### moi firewall (src/firewall.rs, src/firewall/*, cli.rs `firewall`)

| Where | Before | Fails | Now |
|---|---|---|---|
| cli.rs:2391 | ``X` is not a port: write 8080, 8080/tcp or 53/udp` | — | `… write it as 8080, 8080/tcp or 53/udp` |
| cli.rs:2407-2413 | `{firewall}: {summary} (nothing changed)` + `X is let in` | 1, 3 | change: Change (Server) `the firewall (firewalld, zone public): the ports moi opened for you: nothing let in → lets in tcp 2222 from anywhere; because you asked for it; undo `moi firewall close 2222/tcp``; unchanged: `nothing changed: {summary}`; then `X is let in by {firewall} now` |
| src/firewall/ports.rs:192 | `moi did not open X in F: nothing is closed` | — | unchanged |
| src/firewall/ports.rs:259-262 (left_alone) | `F is in charge …: `moi firewall status` lists it, `moi firewall open/close`` | — | `moi firewall …` |
| src/firewall/ports.rs:279-281 | `no firewall is in charge here: …\nSwitch it on in moi.toml (…), or start the firewall this system ships` | 2 | `no firewall is in charge of this server: … nothing to let a port in through, and nothing keeps one out.\nStart the firewall this system ships, letting SSH in first (`sudo ufw allow OpenSSH`, then `sudo ufw enable`; or `sudo systemctl enable --now firewalld`), then run this again` |
| (new) firewalld/ufw/file `set` | nothing recorded | 3 | Change (Server) for every caller (adguard, devbox, restore, uninstall, open/close): the ports moi opened for O: before → after, why by owner, undo (`moi firewall close/open …`, `moi devbox down/up`, `moi uninstall`); moi's rules file: copy = the saved rules |
| src/firewall/firewalld.rs `fn ask` | (internal name) | — | `fn query` |
| cli.rs:2440 | `the firewall is not managed by moi (firewall.manage = false in moi.toml)` | 1 | `no firewall is in charge of this server: firewalld and ufw do not run, and moi does not manage one (firewall.manage is off)` |
| cli.rs:2445 | `set firewall.manage = true and the rules files in moi.toml first` | 2 | `moi does not manage this server's firewall (firewall.manage is off), so it has no rules to apply or compare. `moi init` writes the rules files from the rules in force when it first runs; then set firewall.manage = true in moi.toml` |
| cli.rs:2525-2526 (apply) | `applied N rules (v4), M rules (v6) to CHAINS` / `previous rules saved in DIR` | 3 | Change (Server) `the firewall's chains CHAINS`: the rules that were in force (saved) → N rules (v4), M rules (v6); because you ran `moi firewall apply`: the rules files …; copy …/archive/firewall/<time>.v4.rules; undo `moi firewall restore <saving>` (both families). `--json` unchanged |
| src/firewall.rs:326-327 | `not applying over SSH without a way back: systemd-run could not schedule the rollback (…). Run this at the console instead` | 1 | `nothing was applied: over SSH moi applies rules only with a way back, and systemd-run could not schedule the automatic rollback (…). Run `moi firewall apply` at the server's own console instead` |
| src/firewall.rs:348-352 | `Rules applied. If you can still read this, type yes within 60 seconds to keep them; otherwise they are rolled back: ` | 1 | Question "The firewall rules just applied, while you are connected over SSH"; Now: in force; the timer moi-firewall-rollback puts the old ones back; If yes: kept, timer stopped; If no: the old rules back at once; Undo: `moi firewall restore <saving>` puts back the rules there were, saved before the apply. `Can you still reach the server, and keep the rules? [y/N]`; an answer after 60 s counts as no; inside ui task "Applying the firewall rules" |
| src/firewall.rs:361 | `not confirmed: the previous rules are back in place` | 1 | `not confirmed within 60 seconds: the firewall rules there were before are back in place, as they were. `moi firewall diff` shows what the rules files would change; `moi firewall apply` tries again` |
| src/firewall.rs:366 | `the rules are applied, but the rollback timer could not be stopped: … or they are rolled back in a minute` | — | `… the timer that would put the old ones back could not be stopped: on this server, now, sudo systemctl stop moi-firewall-rollback.timer, or the old rules come back within a minute` |
| src/firewall.rs:394 | `rules file changed since it was applied (moi firewall apply)` | 2 | `the rules file changed since moi applied it: `moi firewall diff` shows how, `moi firewall apply` puts it in force` |
| src/firewall.rs:395 | `live rules differ from what moi applied (moi firewall diff)` | 2 | `something else changed the rules in force since moi applied them: `moi firewall diff` shows how` |
| src/firewall.rs:396 | `not available (tool not installed)` | 2 | `not available: iptables is not installed (`moi doctor` offers to install it)` |
| src/firewall.rs diff | `… `moi firewall apply` replaces the chains with:` | — | `moi firewall apply` |

### moi secret (src/secret.rs, cli.rs `secret`)

| Where | Before | Fails | Now |
|---|---|---|---|
| src/secret.rs:417 / 597 | prompt `{name} ({what}; not shown as you type): ` with the howto above | 1 | Question::secret "The secret NAME (for SETTING)"; Now: whether secrets.toml has a value; Typed: kept as NAME in /etc/moi/secrets.toml (root only); If empty: nothing stored; Undo: `moi secret unset NAME`; then the howto. `NAME (not shown as you type)` |
| src/secret.rs:400 | `That one does not work: {why}.` | — | kept as the Question's Now on the next try |
| src/secret.rs:424 | `NAME is needed (WHAT): run this again and type it when asked` | 2 | `… or `moi secret set NAME` first` |
| src/secret.rs:472-479 | `Uptime Kuma refuses the login moi has (…).\nUptime Kuma username (Enter to skip): ` | 1 | Question::text "The login moi signs in to Uptime Kuma with" (username), Question::secret (password); success: Change (Server) the Kuma login in secrets.toml/moi.toml |
| src/secret.rs:286 | `missing: used by X — moi secret set NAME` | — | `… — moi secret set NAME` |
| src/secret.rs:593-594 | `no terminal to ask for NAME on: pipe the value with `moi secret set NAME --stdin` …` | — | `moi secret set …` |
| src/secret.rs:599 | `nothing was typed: NAME is unchanged` | — | unchanged |
| cli.rs (set) | `set NAME (not referenced by moi.toml yet)` | 1, 3 | Change (Server) `secret NAME in /etc/moi/secrets.toml`: none / another value → a new value (not shown); because you ran `moi secret set`; undo `moi secret unset NAME`; and, when no setting uses it: `no setting in /etc/moi/moi.toml refers to NAME yet: a setting uses it as "secret:NAME"` |
| cli.rs (unset) | `unset NAME` | 3 | Change (Server) secret NAME: a value (not shown) → gone; undo `moi secret set NAME --from-file <the copy in moi's archive>` |

### sudo (src/elevate.rs)

| Where | Before | Fails | Now |
|---|---|---|---|
| src/elevate.rs:50 | `needs root: sudo ran moi, but not as root; run it as root` | 2 | `needs root: sudo ran moi, but not as root (sudo may be set up to run commands as another user): log in as root (`su -`), then run it again` |
| src/elevate.rs:53 | `needs root: run it as root (there is no sudo on this machine)` | 2 | `needs root: run it as root (there is no sudo on this machine): log in as root (`su -`), then run it again` |

### Not changed, and why

- src/selinux.rs: `moi doctor`'s SELinux report already names the command (`moi doctor --fix`) and never says to turn SELinux off — met the requirements.
- src/upnp.rs: its errors (`the router (A) does not answer: …`) are reasons inside the router lines above; no question or change of its own.
- devbox's own questions, steps and texts in `moi devbox up/down/update/ssh/ntfy` (the Rex app's host-shell key, the "left to you" lines of devbox's plan): devbox's, changed in devbox only.

## Backup, restore, uninstall, clean, audit, doctor, status and the screen

### moi uninstall — the questions about what moi made outside itself (src/uninstall.rs)

Every question now has an "If no" and an "Undo"; the default is always to keep. What moi removes itself (names at home, monitors, notifications, the status page, cards, ports, the apps' containers and data, buckets) is a Change with what it was before and whether a copy remains; what another part of moi removes (public names, records, the tunnel, Beszel, rewrites, the router's port) is said by that part.

| Where | Before | Fails | Now |
|---|---|---|---|
| src/uninstall.rs:168 | `Take the public name {name} away (its route, its DNS record and its sign-in at Cloudflare)? [y/N]` | 1 | "The public name {name}"; Now: answers from anywhere, Cloudflare leads visitors here (signing them in first where you chose that), the reverse proxy {container} sends them to the app; If yes: stops answering, route out of {container}, DNS record and sign-in page (Access application) deleted at Cloudflare, the app keeps running; If no: keeps working as now, nothing keeps it up to date; Undo: `moi route add` (once moi is installed again). `Take it away? [y/N]` |
| src/uninstall.rs:183 | `Take moi's {n} names at home out of the proxy ({list})? [y/N]` | 1 | "moi's {n} names at home"; Now: {list} lead devices at home to their apps through {container}; If yes: they stop answering at home, apps keep running and their own addresses still work; If no: they stay and keep working, nothing adds or removes them; Undo: `moi init` makes them again, as on a new server (where moi itself is gone too, install it first). Each removal a Change (Proxy) `the name X in {container}: X → its app, at home → gone` |
| src/uninstall.rs:200 | `Take {code}, the editor's name at home, out of the proxy? [y/N]` | 1 | "{code}, the devbox editor's name at home"; Now / If yes (devbox and editor keep running, public name untouched) / If no / Undo `moi devbox up` |
| src/uninstall.rs:208 | `Take the certificate for {names} out of the proxy and delete its files? [y/N]` | 1 | "The certificate for {names}"; Now: {container} answers them over HTTPS with it, moi renews it; If yes: browsers warn that {names} is not secure, or do not open it; If no: works until it expires (90 days), nothing renews it; Undo `moi certificate renew` |
| src/uninstall.rs:226 | `Delete the record *.{domain}, which leads every name without a record of its own to this server? [y/N]` | 1 | "The catch-all DNS record *.{domain} at Cloudflare"; Now / If yes (those names stop answering, names with their own record untouched) / If no / Undo `moi init domain` |
| src/uninstall.rs:244 | `Take SSH from anywhere away ({hostname}: the tunnel, its connector, the sign-in and the record)? You are on SSH now: …` | 1 | "SSH to this server from anywhere ({hostname})"; Now: `ssh {hostname}` reaches it through moi's Cloudflare Tunnel (connector moi-tunnel.service) after a one-time code by email; If yes: tunnel, connector, sign-in page (Access application) and DNS record deleted, SSH only where the server's own address can be reached, and the warning about the current SSH session; If no / Undo `moi ssh up` |
| src/uninstall.rs:282 | `Take moi's Cloudflare Tunnel {name} away, with its connector moi-tunnel.service on this server? [y/N]` | 1 | "moi's Cloudflare Tunnel {name}"; Now: there, connector runs, no name leads through it; If yes / If no / Undo `moi init domain` |
| src/uninstall.rs:298 | `the Cloudflare API token is needed to remove what moi made there (secret …)` | 1 | `moi has no Cloudflare API token to remove it with (it was never stored, or was removed): `moi secret set cloudflare_api_token` stores it, then `moi uninstall` again` |
| src/uninstall.rs:325 | `The bucket {name} holds {role} ({size}). Deleting it deletes all of it, the backups' history included.\nType {name} to delete it, or Enter to keep it:` | 1 | "The bucket {name} at Cloudflare R2"; Now: holds this server's {role} ({size}); Typed: deletes the bucket and everything in it, the backups' whole history included, keep it to rebuild from it; If empty: stays with all it holds; Undo: none. `Type {name} to delete it, or Enter to keep it:`. Change (Cloudflare) `the R2 bucket {name}: {role}, N files (size) → gone` |
| src/uninstall.rs:372 | `Delete moi's {n} monitors in Uptime Kuma, with their history? [y/N]` | 1, 3 | "moi's {n} monitors in Uptime Kuma"; Now: {names} watch this server and tell you when something breaks; If yes: deleted with history, your own stay; If no: they stay, those moi reported to turn red, pause or delete them there; Undo `moi monitors sync` (without history). One Change (Kuma) per monitor; the old `deleted N monitors of moi's` line is gone |
| src/uninstall.rs:389 | `Delete the notification "{name}" ({what}) that moi made in Uptime Kuma? [y/N]` | 1, 3 | "The notification "{name}" in Uptime Kuma"; Now: alerts you by email / a push to your phone through it; If yes / If no / Undo `moi init monitors`. Change (Kuma) |
| src/uninstall.rs:401 | `Delete the status page /status/{slug} that moi made? [y/N]` | 1, 3 | "The status page /status/{slug} in Uptime Kuma"; Now / If yes (its address answers that there is no such page) / If no / Undo `moi init monitors`. Change (Kuma) |
| src/uninstall.rs:423 | `Remove Beszel's agent on this server and the relay to the devbox? [y/N]` | 1 | "Beszel's agent on this server, and the relay to the devbox"; Now: the agent (/etc/systemd/system/moi-metrics-agent.service) sends CPU, memory, disks to the hub, the relay passes the devbox's; If yes: hub shows them as down; If no / Undo `moi init beszel` |
| src/uninstall.rs:427 | `Also take this server and the devbox out of the hub, with their history? [y/N]` | 1 | "This server and the devbox in Beszel's hub"; Now / If yes / If no (stay, shown as down, with history) / Undo |
| src/uninstall.rs:441 | `Take the {n} cards moi wrote out of Homepage? [y/N]` | 1, 3 | "moi's {n} cards in your Homepage"; Now: {names}; If yes: out of services.yaml, the rest as you made it; If no / Undo `moi init homepage`. One Change (Homepage) per card |
| src/uninstall.rs:459 | `Take moi's rewrites out of AdGuard Home ({names})? [y/N]` | 1 | "moi's {n} names in your AdGuard Home"; Now: AdGuard Home answers {names} with this server's address (its DNS rewrites); If yes / If no / Undo `moi init adguard` |
| src/uninstall.rs:473 | `Take away the router's port {port} that moi mapped to devbox? [y/N]` | 1 | "Port {port} on your router"; Now: the router sends port {port} from the internet here (asked over UPnP), for SSH to the devbox; If yes / If no / Undo `moi devbox up --router-port` |
| src/uninstall.rs:490 | `Close the ports moi let in through {firewall}: {list}? What needs them stops answering from outside. [y/N]` | 1, 3 | "The ports moi let in through {firewall}"; Now: {port (for whom)} answer from outside; If yes: closed, yours untouched; If no / Undo `moi firewall open <port>`. Change (Server) per owner `open: … → closed` |
| src/uninstall.rs:511 | `Remove {app}, which moi installed in {dir} (its containers)? [y/N]` | 1, 2, 3 | "{app}, which moi installed in {dir}"; Now: what it does for you; If yes: stopped, containers removed, data stays unless the next question; If no; Undo: `moi undo` lists it once it is done, with the code that undoes it. For AdGuard Home the steps on the router come first (talk::Steps "On your router: let it answer names (and hand out addresses) again": the router's page, DNS server back to automatic, DHCP on again (careful: without any DHCP server devices cannot connect), save; check: a site opens on a phone at home; if not: Wi-Fi off and on). A wait (`stopping {app}`) and a Change (Server) |
| src/uninstall.rs:532 | `Delete {dir} too, with everything {app} kept? {means}.\nType {word} to delete it, or Enter to keep it:` | 1, 2, 3 | "{app}'s data in {dir}"; Now: holds everything it kept (what goes with it); Typed: deletes it all; If empty: stays, `docker compose … up -d` starts it again; Undo: none from this server, a backup of moi's holds a copy, and how to install anew. Change (Server) |
| src/uninstall.rs:105 | `kept: what moi made outside itself (nobody at a terminal to ask: run `moi uninstall` at one to remove it)` | 1 | `kept: everything moi made outside itself (names, Cloudflare, monitors, the apps it installed): nobody was at a terminal to answer for each, so all of it stays. `moi uninstall` at a terminal asks about each` |
| src/uninstall.rs (failed) | `{what} (NOT removed: {why})` | — | unchanged |

### moi uninstall — the handler (src/cli.rs `uninstall`)

| Where | Before | Fails | Now |
|---|---|---|---|
| src/cli.rs:2832 | `kept: /etc/moi (your configuration and secrets)` | — | unchanged |
| src/cli.rs:2839 | `Also delete moi's history and archive in {root}? Type the server's name ({name}), or Enter to keep them:` | 1 | "moi's history and archive in {root}"; Now: every snapshot (`moi log`), the archive, the record of every change; Typed: deleted, with the archive's copies; If empty: stays, moi carries on from it; Undo: none from this server, a backup moi made off this server holds a copy of the history (`moi pull` brings it back). `Type the server's name ({name}) to delete them, or Enter to keep them:`. When it goes, the run's summary is shown and not stored (nowhere left to keep it, and the directory is not made again) |
| src/cli.rs:2855 | `nothing of moi was installed` | 1 | `moi was not installed here: nothing was removed.` (only when nothing was removed and nothing recorded) |
| src/cli.rs:2861 | `kept: {line}` / `Nothing moi did not make was touched.` | — | unchanged; removals moi recorded itself are no longer printed twice (they are in the summary) |

### moi pull / moi push (src/cli.rs, src/bundle.rs)

| Where | Before | Fails | Now |
|---|---|---|---|
| src/cli.rs:3055 | `The restic repository's address: on your recovery card, the line "restic repository URL" (for R2 it starts with s3:https://).\nRepository:` | 1 | Text question "Where this server's backups are (the restic repository)"; Now: no configuration yet, moi does not know where the old server's backups are; Typed: downloads the newest copy of moi's state from there, the card's line "restic repository URL", s3:https:// for R2; If empty: nothing downloaded, `moi pull --repository <address>` |
| src/cli.rs:3075 | `The restic repository's password, chosen when it was made: it is on your recovery card.\nRepository password (not shown as you type):` | 1 | Secret question "The backups' password (the restic repository's)"; Now: the backups at {url} are encrypted with it; Typed: used only for this download, not stored, on your recovery card; If empty: nothing downloaded |
| src/cli.rs:3085 | `the repository's password is needed: set RESTIC_PASSWORD or RESTIC_PASSWORD_FILE (and … AWS_…) and run again` | 1 | `the backups cannot be opened without their password, and nothing was downloaded: run `moi pull` again at a terminal and type it (it is on your recovery card), or set RESTIC_PASSWORD (and for R2 the keys AWS_ACCESS_KEY_ID and AWS_SECRET_ACCESS_KEY) before it` |
| src/cli.rs:3097 | `For Cloudflare R2 they are on your recovery card, or made anew:\n<steps>{Access key ID / Secret access key} of the repository (not shown as you type; Enter to skip):` | 1, 2 | Two questions: "The key to the bucket the backups are in: its Access Key ID" (Text: shown as typed), with the steps to make a key (`r2::keys`) shown above it; "The key's Secret Access Key" (Secret). Each: used only for this download, not stored; If empty: moi tries without keys |
| src/cli.rs:3110 | `which repository? Run `moi pull` at a terminal on this machine: …` | 1 | `moi does not know where this server's backups are, and nothing was downloaded: run `moi pull` at a terminal on this machine (it asks …), or `moi pull --repository <address>`` |
| src/cli.rs:3132 | `state bundle of {host} from {time} restored to {dir}` | 1 | `the moi state of {host} from {time} (its configuration, history and records, for `moi restore`) is downloaded to {dir}` (the directory stays last: tests/e2e read it) |
| src/cli.rs:3137 | `next, on this machine: moi restore --dry-run (it takes this bundle, the newest)` | 1 | `next, on this machine: `moi restore --dry-run` shows what a rebuild from it would do, and changes nothing` |
| src/cli.rs:3037 | `state bundle saved off-site` | 1, 3 | `moi's state (configuration, history and records) is saved off this server, for `moi pull` on a new one` and a Change (Cloudflare where moi's R2 bucket, else Server) `moi's state in {the R2 bucket X \| the off-site backup repository}: none → a new copy of /var/lib/moi/state and /etc/moi` |
| src/cli.rs:3038 | `nothing changed since the last push (use --force to push anyway)` | 1 | `nothing was uploaded: moi's state has not changed since the last upload (`moi push --force` uploads it anyway)` |
| src/bundle.rs:62 | `there is no off-site repository to push the state bundle to: … Until then the state directory itself is the only copy` | 1 | `nothing was uploaded: backups have no place off this server yet, so moi's state (…, what a new server is rebuilt from) exists only here. On this server, `moi cloudflare r2 --backup` makes a bucket …` |
| src/bundle.rs:76 | `restic {what} failed ({code}): {said}` | 1 | `the copy of moi's state was not uploaded: restic {what} stopped with exit code {code}: {said}. `moi backup` says whether the off-site backups work` |
| src/bundle.rs:80, 157 | `cannot run restic (is it installed?)` / `(install it first)` | 1 | `cannot run restic (`moi doctor` installs it)` |
| src/bundle.rs:162 | `cannot read the repository: {why}` | 1 | `the backups could not be read, and nothing was downloaded: {why}. Check the address, password and keys on your recovery card, and run `moi pull` again` |
| src/bundle.rs:171 | `this repository holds no state bundle (no snapshot tagged moi-bundle): is it the right repository?` | 1 | `this repository holds no copy of moi's state (no snapshot tagged moi-bundle), and nothing was downloaded: check that the address is the one on your recovery card, and run `moi pull` again` |
| src/bundle.rs:190 | `restic restore failed: {last}{first errors}` | 1 | `the copy of moi's state could not be downloaded completely ({last}){first errors}\n`moi pull` tries again` |

### moi backup (src/cli.rs `backup`, src/backup/*)

| Where | Before | Fails | Now |
|---|---|---|---|
| src/backup/run.rs (the run) | (nothing said about the run directory) | 3 | Change (Server) `the backup {dir}: none → N database dumps and M files, size[, with errors]` |
| src/backup/run.rs (retention) | (old runs removed silently) | 1, 3 | Change (Server) per run removed `the backup {dir}: kept, size → gone; because it is older than 7 days, how long backups are kept on this server; undo: none here: the copies off this server keep older days` |
| src/backup/offsite.rs (upload) | (journal only: `offsite: uploading …`) | 3 | Change (Cloudflare where moi's R2 bucket, else Server) `the backups in {the R2 bucket X}: none → one more snapshot, of N paths (tag T)`; undo names the retention. The retention's `forget` is not recorded: restic does not say whether it forgot anything |
| src/backup/run.rs:262 | `another backup is running` | 1 | `another backup is running now, and only one runs at a time: nothing was changed. `moi status` shows it; run `moi backup` again once it has finished` |
| src/backup/offsite.rs:34 | `off-site backup is not configured: on this server, moi cloudflare r2 --backup …` | 1 | `backups have no place off this server yet, so a lost disk loses them too: on this server, `moi cloudflare r2 --backup` …` |
| src/backup/drill.rs:182 | `backups are not configured: there is nothing to drill` | 1 | `backups are not set up yet, so there is nothing to try a restore from: `moi init backup` sets them up` |
| src/backup/drill.rs:184 | `there is no backup in {dir} yet: run `moi backup` first` | 1 | `there is no backup in {dir} yet, so there is nothing to try a restore from: `moi backup` makes one` |
| src/cli.rs:2918 | guard `backups are not switched on: there is no [backup] section in moi.toml` | 1 | `backups are not switched on yet: `moi init backup` sets them up` (no longer sends the owner to a file) |
| src/cli.rs:2933 | guard `{name} is not running: it cannot be dumped` | 1 | `{name} is not running, so its database cannot be copied: start it first` |
| src/cli.rs (dry run) | (plan and guards only) | 3 | new section `a real run (`moi backup`):` with `Change::would()` lines: the new backup, each old one the retention would remove, the upload |
| src/backup/run.rs log lines (`Dumping …`, `Backup OK`, `ERROR: …`) | — | — | unchanged: the journal, the log file and Kuma's message read them; the terminal's waits come from them (`BackupPhases`) |

### moi restore (src/restore.rs, src/restore/*)

`Run::ask(&str, bool)` is now `Run::confirm(&Question, bool)` and `Run::prompt(&Question)`. Each phase runs inside a wait (`restore: {phase}`, ended ✓ or ✗ with its warnings) and ends with one Change (Server) `restore phase {phase}: as this machine was → N files of the old server's put back, M commands run`, copy `<file>.pre-moi`, undo `moi restore --undo {phase}` puts back what the phase replaced, from the .pre-moi copy next to each file, and undoes what else it did (a phase that did nothing records nothing). In a dry run the same line as `would change …`.

| Where | Before | Fails | Now |
|---|---|---|---|
| src/restore.rs:479 | `  Run phase '{phase}'? [Y/n]` | 1 | "The phase {phase}: {what}"; If yes: moi does it now, asking again before anything that cannot be undone; If no: skipped, nothing in it changes, `moi restore --from {phase}` runs it later; Undo: `moi restore --undo {phase}` puts back what the phase replaced, from the .pre-moi copy next to each file, and undoes what else it did. `Run it? [Y/n]` |
| src/restore.rs:480 | `skipped` | 1 | `skipped: nothing in it was changed` |
| src/restore.rs:469 | `  Rebuild the old server on this other system? [Y/n]` | 1 | "Rebuild {old system} on {this system}"; Now / If yes (as said above: what fits comes back, the rest is listed) / If no / Undo. Same prompt |
| src/restore.rs:470 | `stopped: nothing was changed` | — | `stopped: nothing was changed on this machine` |
| src/restore.rs:111 | `{dir} does not look like a state bundle (no var/lib/moi/state/snapshot in it): give the directory `moi pull` printed` | 1 | `{dir} is not a copy of moi's state from the old server (it has no var/lib/moi/state/snapshot): give the directory `moi pull` printed, or run `moi pull` first` |
| src/restore.rs:428 | `no such phase: {name} (`moi restore --list` shows them)` | — | `there is no phase {name}: `moi restore --list` shows the phases, in order` |
| src/restore.rs:450 | `moi restore does not run here: …` | — | unchanged |
| src/restore.rs:357 | `could not restore {file}: {e}` | 1 | `could not put {file} back: {e}` |
| src/restore.rs:511 | `dry run finished: nothing was changed` | 1 | `dry run finished: nothing was changed. `moi restore` does it, asking before each phase` |
| src/restore.rs:513 | `restore finished with {n} warnings. Log: {LOG}` | 1 | none: `restore finished, with nothing to warn about. Every step is in {LOG}; next, reboot, and after it `moi verify` proves that everything came back`; some: `restore finished with {n} warnings (each said above, with what to do). Every step is in {LOG}; after fixing them, `moi restore --from <phase>` runs a phase again` |
| src/cli.rs:3173 | `no state bundle on this machine yet: on this machine, moi pull brings the newest one …` | 1 | `nothing to rebuild from yet: this machine has no copy of the old server's moi state. On this machine, `moi pull` downloads the newest (…), then `moi restore --dry-run` shows what a rebuild would do` |
| src/cli.rs:3177 | `the newest bundle on this machine: {dir}` | 1 | `rebuilding from the newest copy of the old server's moi state on this machine: {dir}` |
| src/restore/storage.rs:106 | `The old server had mdadm arrays. Assemble them now (only if those disks were moved over)? [y/N]` | 1 | "The old server's RAID arrays (mdadm)"; Now: their disks are listed above only if moved here; If yes: `mdadm --assemble --scan`, nothing erased; If no: `moi restore --only storage` asks again; Undo `moi restore --undo storage` |
| src/restore/storage.rs:114 | `The old server had ZFS pools. Import them (disks moved over)? [y/N]` | 1 | "The old server's ZFS pools ({names})"; If yes: `zpool import -f`, nothing erased; Undo `moi restore --undo storage` |
| src/restore/storage.rs:126 | `Activate LVM volume groups (vgchange -ay)? [Y/n]` | 1 | "The old server's LVM volume groups"; If yes: `vgchange -ay`, volumes appear under /dev; If no: stay inactive, cannot be mounted; Undo `moi restore --undo storage` |
| src/restore/storage.rs:170 | `Network or pooled mount — add this fstab line as it was? [Y/n]` | 1 | "The mount {target} ({fstype}, from {source})"; Now: names no disk here; If yes: makes {target}, adds the old line, mounted at every boot; If no; Undo `moi restore --undo storage` |
| src/restore/storage.rs:179 | `Mount it where it was? [Y/n]` | 1 | "{device}, the old server's {target}"; Now: the very filesystem is here, its disk was moved over; If yes: in fstab by UUID, nothing erased; If no; Undo |
| src/restore/storage.rs:197 | `Device for {target} here (e.g. /dev/sdb1 or UUID=…), 'l' lists the disks, Enter skips:` | 1 | Text "Which disk holds {target} on this machine?"; Now: the old server mounted {source} ({fstype}) there, that filesystem is not here; Typed: a device, UUID= or LABEL=, mounted at every boot, an empty one formatted only after typing FORMAT and its name; If empty: skipped. `Device (or l to list the disks):` |
| src/restore/storage.rs:227 | `{device} has no filesystem. Type  FORMAT {device}  to create {fstype}{label} — THIS ERASES IT — or Enter to skip:` | 1 | Text "Format {device} for {target}"; Now: no filesystem; Typed: empty {fstype}{label}, whatever is on it erased, then mounted; If empty: left as it is; Undo: none. `Type FORMAT {device} to format it:` (never answered by `--yes`) |
| src/restore/storage.rs:243 | `Use it as it is (no formatting)? [y/N]` | 1 | "{device}, which has {current} and not {fstype}"; If yes: mounted as it is, what is on it stays; If no: skipped; Undo |
| src/restore/storage.rs:78 | `could not write /etc/fstab: {e}` | — | `could not add the line to /etc/fstab: {e}` |
| src/restore/storage.rs:264 | `mount -a reported errors: check /etc/fstab` | 1 | ``mount -a` failed for some lines of /etc/fstab: `findmnt --verify` names them; the fstab as it was is /etc/fstab.pre-moi.<time>` |
| src/restore/system.rs:109 | `The old release '{old}' is not this one ('{new}'). Copy the {manager} sources anyway? [y/N]` | 1 | "The old server's {manager} sources (where packages come from)"; Now: release {old} vs {new}; If yes: packages may come from the wrong release; If no: keeps its own; Undo `moi restore --undo packages` |
| src/restore/system.rs:426 | `Recreate {n} missing directories under {root} (with their owners and modes)? [Y/n]` | 1 | "{n} directories of the old server's under {root}"; If yes: made empty with old owners and modes; If no: not made; Undo `moi restore --undo dirs` |
| src/restore/system.rs:593 | `Set the hostname to '{old}' (recommended: names in configs and monitors keep matching)? [Y/n]` | 1 | "This machine's name: {old}, as the old server's"; Now: called {current}; If yes: `hostnamectl set-hostname {old}`; If no: names no longer match; Undo `moi restore --undo config` |
| src/restore/system.rs:612 | `Reload sshd with the restored configuration? (your key must be in ~/.ssh/authorized_keys — …) [Y/n]` | 1 | "SSH with the old server's settings"; Now: back in /etc/ssh and they check out (`sshd -t`); If yes: reloads {unit}, keys-only needs your key (the home phase put it back), this session stays; If no: takes them at the next reboot; Undo `moi restore --undo config` |
| src/restore/system.rs:740 | `Start the enabled custom services and timers now? [Y/n]` | 1 | "The old server's own services and timers"; Now: {units} back and enabled, not running; If yes / If no (start at next boot) / Undo `moi restore --undo systemd` |
| src/restore/system.rs:777 | `Go on restoring cron? [Y/n]` | 1 | "The old server's scheduled jobs (cron), with backup jobs among them"; Now: two machines writing into the same backups damages them; If yes: they run here from now on, switch off the old server's first; If no: `moi restore --only cron` asks again; Undo `moi restore --undo cron` |
| src/restore/apps.rs:114 | `The bucket {b} needs its keys, and the bundle does not have them. … :\n<steps>{what} (not shown as you type):` | 1, 2 | "The key to the bucket {b}: its Access Key ID" (Text, the steps to make a key above it), then "The key's Secret Access Key" (Secret) |
| src/restore/apps.rs:120 | `the keys of the bucket {b} were not typed: restore the data yourself, then go on with --from config` | 1 | `no key to the bucket {b} was typed, so no data came back: `moi restore --from data` asks again` |
| src/restore/apps.rs:168 | `Restore the data to where it was (files that exist are overwritten by the backup's)? [Y/n]` | 1 | "The old server's data, from the backup {snapshot}"; Now: {paths}; If yes: written where it was, existing files overwritten, databases loaded from their dumps; If no: `moi restore --only data` asks again; Undo: none for overwritten files, copy away first |
| src/restore/apps.rs:867 | `Recreate the standalone container '{name}' with the command above? [Y/n]` | 1 | "The container {name}, which ran without Compose"; If yes: made and started as it was; If no: the command stays in {file}; Undo `moi restore --undo docker` |
| src/restore/apps.rs:1138 | `moi.service installed and started ({binary} daemon)` | 3 | removed: `init::install_service` records its own Change |
| src/restore/apps.rs:1139 | `the service was not installed: {e}` | 1 | `moi's service was not installed, so nothing checks or backs up this machine yet: {e}. `moi doctor --fix` installs it` |
| src/restore/apps.rs:1159 | `moi's screen shows at login, as on the old server` (grepped by tests/e2e/whole-rebuild.sh, now greps the summary line) | 3 | Change (Server) `/etc/profile.d/moi.sh: the system's own text at login → moi's screen at every login; because the old server showed moi's screen at login` |
| src/restore/apps.rs:1160 | `moi's screen at login was not set up: {e} (`moi init` asks again)` | — | `… {e}. `moi init login` asks again` |
| src/restore/apps.rs:1214 | `The old server let these ports in: {ports}. {firewall} is in charge here. Open them in it now? Type  yes  to open them:` | 1 | Text "The ports the old server let in: {ports}"; Now: {firewall} is in charge here and they are closed in it; Typed: opened, what answered there answers here; If empty: they stay closed, the commands that open them; Undo `moi firewall close <port>`. `Type yes to open them:` |
| src/restore/apps.rs `reopen_own` | new | `✓ {firewall}: {change}` for each port moi had opened, opened again; `{port} for {owner} was not opened again ({why}): on this server, {command}`; dry run: `[dry-run] opens again in {firewall} what moi had opened: {port} for {owner}, …` |
| src/restore/apps.rs:1219 | `not opened. To open one later, on this server: {commands}` | 1 | `the ports stay closed. To open them later, on this server: {commands}` |
| src/restore/apps.rs:1351 | `Type  yes  to apply the firewall now (the rules in place are saved first; over SSH they come back unless you confirm):` | 1 | Text "The old server's firewall rules ({chains})"; If yes: rules in place saved, old ones applied, over SSH confirmed or put back by themselves; If no: `moi firewall apply` later; Undo: none needed now: the apply's change says the whole command, with its saving, that puts back the rules in place now, and over SSH they come back by themselves unless you confirm. `Type yes to apply them:` (never `--yes`) |
| src/restore/apps.rs:1352 | `not applied: on this server, moi firewall apply when you are ready` | 1 | `the firewall was not changed: on this server, `moi firewall apply` when you are ready` |

### moi clean (src/clean.rs, src/clean/docker.rs)

| Where | Before | Fails | Now |
|---|---|---|---|
| src/clean.rs:514 | `Remove the {n} marked [x] ({size})? y to remove them, Enter to remove nothing, or numbers to mark and unmark (`+7 -3`):` | 1 | Text "The {n} marked [x] above ({size})"; Now: each is left over, nothing uses or starts it, its line says what, size, what starts it, when it last ran; Typed: y: all into one archive first, then removed, what you unmarked is not proposed again; numbers change the marks; If empty: nothing removed; Undo: `moi undo` lists each removal with the code that puts it back from the archive moi makes first (in /var/lib/moi/archive). `y to remove them, or numbers to mark and unmark (+7 -3):` |
| src/clean.rs:529 | `Not understood: `{answer}`.` | 1 | ``{answer}` is neither y nor numbers to mark (such as +7 -3): nothing was changed.` |
| src/clean.rs:535 | `Nothing was removed.` | 1 | `Nothing was removed: everything listed stays as it is.` |
| src/clean.rs:556, 562 | `removed {what}` / `removed {path}` | 3 | Change (Server) `{what}: left over, size → gone; because it was marked in `moi clean` and you said yes; the old one is in {archive}; undo: `moi undo <code>` puts back what {archive} holds, where it was` (data: `because you typed {group}`, undo: none, data is not archived) |
| src/clean.rs:569 | `not removed: {what} ({why})` | — | `not removed, and left as it was: {what} ({why})` |
| src/clean.rs:583 | `Nothing was removed: the archive could not be written ({why}).` | 1 | `Nothing was removed: moi keeps a copy of everything before it removes it, and the archive could not be written ({why}).` |
| src/clean.rs:596 | `{n items} ({size}) hold data and are not put into the archive: {names}.\nType `{group}` to delete them for good, or Enter to keep them:` | 1 | Text "{n items} of {group}, which hold data ({size})"; Now: {names}: nothing uses them, they hold data; Typed: deleted for good, data is not archived (it would fill the disk it frees); If empty: stay; Undo: none from this server, the full backup this run made holds what was backed up. `Type {group} to delete them for good:` |
| src/clean.rs:606 | `kept: {group}` | — | `kept: {group} (nothing of it was removed)` |
| src/clean.rs:609 | `Freed {size}.` | — | `Freed {size} on this server.` |
| src/clean/docker.rs (`tidy`, the weekly job) | (only a count in the journal) | 3 | Change (Server) per item removed `{what}: left over, size → gone; because the weekly cleanup of Docker's leftovers, which you allowed in `moi init``, kept for `moi log` |

### moi doctor (src/system/parts.rs, src/cli.rs `doctor`)

| Where | Before | Fails | Now |
|---|---|---|---|
| src/system/parts.rs:436-440 | `moi would run:` + commands, then `Install {packages} now? [Y/n]` | 1 | "Install {packages}"; Now: {packages} are not installed, and {parts} need them; If yes: moi runs, as root: {the exact commands}; If no: the parts say `missing` until `moi doctor --fix`; Undo: `moi undo` lists it once it is done, with the code that undoes it. `Install them now? [Y/n]` |
| src/system/parts.rs:418 | `moi runs, for the parts in use:` | — | `moi runs, for the parts you use:` |
| src/system/parts.rs:429 | `To install what is missing, run this on this server: moi doctor --fix\n(it runs, as root:)` | 1 | `Nothing was installed. To install what is missing, run this on this server: moi doctor --fix\n(it runs, as root:)` |
| src/system/parts.rs (install) | (the commands only) | 3 | Change (Server) `the packages {names}: not installed → installed by {manager}` |
| src/cli.rs:2264 | `{config} does not load (`moi config check` says why), so no part counts as in use.` | 1 | `{config} does not load, so no part counts as in use: `moi config check` says what is wrong in it.` |
| src/cli.rs:2312 | `firewall.manage = false in {config}: {firewall} is in charge here and keeps the rules.` | 3 | Change (Server) `firewall.manage in {config}: true → false: {firewall} keeps the rules` with why and undo |
| src/cli.rs:2334 | `{secrets}: only root may read it now (it was {mode}).` | 3 | Change (Server) `who may read {secrets}: mode X: other users too → mode Y: only root; undo: `moi undo <code>` gives {secrets} its permissions X back` |
| src/cli.rs:2338 | `{secrets}: could not be closed to other users: {why}` | 1 | `{secrets} holds your secrets and other users may still read it: {why}. `sudo chmod 600 {secrets}` closes it` |
| src/cli.rs:2349 | `moi.service was not running: it is enabled and started now.` | 3 | removed: `init::install_service` records its own Change |
| src/cli.rs:2353 | `moi.service could not be started: {why}` | 1 | `moi.service is not running, so nothing checks or backs up this server, and it could not be started: {why}. `journalctl -u moi.service` says more` |
| src/cli.rs:2365 | `{path}: given the label SELinux's policy has for it.` | 3 | Change (Server) `the SELinux label of {path}: a label the policy does not have for it → the label SELinux's policy has for it (`restorecon`)` |
| src/cli.rs:2369 | `{path}: its label could not be put right: {why}` | 1 | `{path}: SELinux refused moi access to it, and its label could not be put right: {why}. `sudo restorecon -v {path}` tries again` |

### moi's screen at login (src/screen/login.rs; asked by `moi init login`)

| Where | Before | Fails | Now |
|---|---|---|---|
| src/screen/login.rs:94-103 | `moi can greet you with its own screen when you log in: …\nThis turns off the system's own text (…).\nThis adds a line to /etc/zsh/zprofile.\n`moi uninstall` puts it back.\nShow it at login? [Y/n]` (a String that src/init/groups.rs parsed apart) | 1 | `screen::login::question` returns the `talk::Question` itself: "moi's screen when you log in"; Now: the system's own text ({the scripts and files found here}); If yes: moi writes /etc/profile.d/moi.sh, whoever logs in first sees moi's screen; the system's own text is turned off ({…}); a line is added to /etc/zsh/zprofile so that zsh shows it; If no: keeps the system's text, not asked again; Undo: `moi init login` and no puts it back as it was (moi wrote down what it turned off), `moi uninstall` too. `login_question` in groups.rs only calls it |
| src/screen/login.rs:239 | `could not put back {paths}: see the record in /etc/profile.d/moi.sh` | 1 | `could not put back {paths}, so /etc/profile.d/moi.sh stays: it holds the record of what moi turned off. `moi uninstall` tries again` |
| src/screen/login.rs:243 | `could not remove /etc/profile.d/moi.sh: {e}` | 1 | `the system's own text is back, but /etc/profile.d/moi.sh could not be removed: {e}. `sudo rm /etc/profile.d/moi.sh` removes it` |
| src/init.rs (uninstall) | `removed moi's screen from the login; the system's own text is back` | 1 | Change (Server) `moi's screen at login: shown when you log in, in place of the system's own text → the system's own text at login is back, as it was before moi; because you asked for moi to be uninstalled; undo: `moi init` makes it again, as it makes it on a new server (where moi itself is gone too, install it first)` |

### The daemon: heals and the tasks after a boot (src/heal.rs, src/daemon/jobs.rs, src/daemon.rs)

| Where | Before | Fails | Now |
|---|---|---|---|
| src/heal.rs (`fire`) | (journal: `heal {rule}: {why}`) | 3 | a Change (Server) for each action that worked, why `the heal rule {rule}: {why}`: `the container C: not on the network N → connected to N` (undo `moi undo <code>` takes the container C off the network N again), `the containers …: running, with the fault → restarted`, `` `{command}`: ran ``, `the network card {if}: hung: it sent nothing → reset (`ethtool -r`, like pulling its cable for a moment): it sends again`, `the Compose project in {dir}: not all of its containers running → brought up` (undo `moi undo <code>` stops the containers of {dir} again) |
| src/heal.rs:169 | `cannot run ethtool (is it installed?): {e}` | 1 | `cannot run ethtool (`moi doctor` installs it): {e}` |
| src/daemon/jobs.rs (boot) | `{n} stacks started` | 3 | each stack a Change (the Compose project, why: after a boot, the stacks of `boot.compose_up`); the message for the monitor is unchanged |
| src/daemon/jobs.rs (boot) | `left stopped, as they were before the boot: {dirs}` | QA pass 3, PP | a stack the owner stopped came back at every boot |
| src/boot.rs | `boot: the stack in {dir} is stopped, so moi leaves it stopped after a boot; `moi doctor` asks whether to take it off what moi brings up` | QA pass 3, PP | `moi status` says a stopped stack of the boot list |
| src/boot.rs | question "The stack in {dir}: Take it out of what moi brings up at boot?" (Now / If yes / If no / Undo `moi boot add {dir}`) | QA pass 3, PP | asked once in `moi doctor`; nobody edits `[boot]` by hand |
| src/monitors.rs | delete reason `you removed the public name {name} (`moi route remove`), so its monitor goes with it` | QA pass 3, M | said "is switched off" of a name that was not |
| src/daemon/jobs.rs (routes) | push `the proxy answers for it` / the route's problem | QA pass 3, M | the monitor of a name behind the sign-in with no health path |
| src/cli.rs (firewall apply) | `nothing to change, and nothing was changed: the managed chains are what the rules files say` | QA pass 3, CC | an apply with nothing to change recorded a change |
| src/firewall.rs | undo `moi firewall restore {saving}` | QA pass 3, CC | was `sudo iptables-restore …` and `sudo ip6tables-restore …` |
| src/cli.rs (firewall apply) | change after: `{n} rules (v4), {n} rules (v6); the rules that differ: v4: + rule / - rule …` | QA pass 3, CC | said counts only |
| src/context/share.rs | `{what} failed: HTTP {status} {code}[: {message}] ({what it means for that key and bucket}). `moi context share`, run at a terminal, asks whether to set the links bucket up again: …` | QA pass 3, BB | was `HTTP 401 Unauthorized Unauthorized` and nothing else |
| src/cli.rs (context share) | question "The links bucket of `moi context share`: Set it up again?" | QA pass 3, BB | the fix is a question, not a command to copy |
| src/cli.rs (doctor) | `context share: works (the bucket {bucket} takes its keys)` / `context share: does not work: {why}` | QA pass 3, BB | doctor said nothing of a sharing that failed |
| src/cli.rs (log) | `{local time} ({utc} UTC)` / `{time} UTC`; `moi updated from {a} to {b}`, `devbox updated from {a} to {b} ({notes})` | QA pass 3, G | times said no zone; updates did not read as updates |
| src/daemon.rs | change `moi`: `moi {a}` → `moi {b}`, why "a new release was installed, and the daemon started with it (release notes: …)" | QA pass 3, G | |
| src/cli.rs (status, doctor) | `daemon: runs moi {a}, and moi {b} is installed: `moi doctor --fix` starts it again with {b}` | QA pass 3, H | an old daemon ran on, unsaid |
| install.sh | `moi's daemon restarted: it runs {version} now` | QA pass 3, H | |
| src/routes/test.rs | health stage: `… answers HTTP {s} without a sign-in, with {app}'s publishable key as its monitor sends it`; `… answers HTTP {s}{sends}: {why}, so its monitor is down: `moi route edit {name} {flag} {value}` ({says})`; `…, but its answer does not hold "{word}", so its monitor is down…` | QA pass 3, O | asked without the key; "a monitor holds no key" was wrong once keys were sent; suggested a path that leads nowhere |
| src/cli.rs (init) | `{moi.toml} is there. The group(s) you named:` | QA pass 3, R | a named run printed every group, every key and the parts table first |
| src/homepage/cards.rs | change `card {name}`: a card of yours is {app}'s already…, so moi's second one goes | QA pass 3, N | |
| src/monitors.rs (plan) | undo of putting a monitor right: `moi monitors rename …` for its name, `moi init monitors` for its notifications, else `moi monitors manual "{name}"` hands it to you | QA pass 3, Q | was "in Uptime Kuma, Edit on the monitor…" |
| src/cli.rs (pull), src/bundle.rs | change `{dir}`: none → a copy of the bundle, {size}; the daily job removes it 14 days after…; and its removal, undo `moi pull` brings the newest again | QA pass 3, DD | the download was recorded nowhere |
| src/ssh.rs (status) | `  account    {name}: moi's second name for your account, for the terminal in a browser (…); `moi ssh down` removes it` | QA pass 3, EE | |
| src/restore/system.rs | `{name}: moi's second name for the account whose home is {home}, …: not restored, `moi ssh up` makes it again`; `{a} and {b}: {home}, which they share, put back once` | QA pass 3, EE | one home was restored twice |
| src/restore.rs | phase change why: `… this server is rebuilt as the old one was, and this phase does its part ({what})`; `(1 file)` | QA pass 3, EE | the why was the command |
| src/cli.rs (status) | `devbox: the VM's disk {used} used of {size} ({n}%), {free} free[ ✗ nearly full: …]` | QA pass 3, KK | devbox's words, from its gateway |
| src/dokploy.rs | `Dokploy's: left to Dokploy (it deploys and routes it)` | QA pass 3, L | `moi route list` and `moi clean` for an app Dokploy deployed |
| src/routes/lan.rs | change "route {name}", why `{container}: Dokploy deployed it, and moi leaves Dokploy's apps to Dokploy` | QA pass 3, L | the names moi made for Dokploy's apps are taken away |
| src/monitors.rs | `service {service}: a swarm service: its tasks are replaced on every update, so moi watches none …` | QA pass 3, S | was one line a task, every time |
| src/cloudflare/rivals.rs | `dns: {container} keeps {names} too, which moi keeps; `moi doctor` asks whether to stop it` | QA pass 3, NN | a retired DDNS stack came back with a reboot and fought moi over the catch-all |
| src/cloudflare/rivals.rs | question "{container}, which keeps DNS records: It updates the records moi keeps: stop it and take it out of what moi brings up at boot?" (Undo `moi boot add {dir}`) | QA pass 3, NN | asked once in `moi doctor` |
| src/restore/verify.rs | `{dir} came back with the reboot: it was stopped before` | QA pass 3, NN | a stack the owner stopped came back through its restart policy |
| src/cli.rs (boot) | `{dir}  runs: brought up after a boot` / `stopped by you: left stopped after a boot` / `not running: brought up after the next boot` | QA pass 3, PP | `moi boot` lists the stacks |
| src/daemon/jobs.rs (boot) | `started what Docker gave up on at boot: {names}` | 3 | plus a Change per container `the container {name}: exited, with a start error → started` |
| src/daemon/jobs.rs (`firewall`) | `firewall: {n} rules in {chains}` | 3 | plus a Change `the firewall chains {chains}: none → {n} rules, as configured`, why: after a boot (the kernel keeps no rules across a reboot), or Docker started again and rebuilt its own rules |
| src/daemon.rs:317 | `not a schedule moi can run: "{when}" (job {name})` | 1 | `"{when}", the schedule of the job {name}, is not one moi can read (such as "03:30" or "Sun 04:30"), and the service did not start: `moi config check` says where it is` |
| src/daemon.rs:837 | `the job {job} is stuck: exiting so that systemd restarts moi` | — | unchanged (journal) |

### moi audit (src/audit.rs)

| Where | Before | Fails | Now |
|---|---|---|---|
| src/audit.rs:344 | `no snapshot yet: run `moi snapshot` first (the audit works from it)` | 1 | `moi has not recorded this server's setup yet, and the audit works from that record: `moi snapshot` records it` |

### moi snapshot --push (src/cli.rs `snapshot`)

| Where | Before | Fails | Now |
|---|---|---|---|
| src/cli.rs:1339 | `state bundle saved off-site` | 1 | `moi's state is saved off this server too, for `moi pull` on a new one` (and the Change of the upload) |
| src/cli.rs:1342 | `state bundle: nothing changed since the last push` | 1 | `moi's state off this server is already current: nothing was uploaded` |

### Not changed, read

The screen's lines (src/screen.rs) were read for requirement 1: they meet it, except `the R2 guard refused the upload: {why}` (jargon), whose test is in tests/r2.rs (cloudflare's area): left for the coordinator. `moi status`, `moi verify`, `moi recovery-card`, `moi context`, `moi notes`, `moi config check` and `moi completions` print reports and data, not questions or changes; their text was not changed.

## From the later QA pass

Strings that are new or changed by the fixes of the later QA pass (all new unless **Before** says).

| Where | Before | Fails | Now |
|---|---|---|---|
| src/monitors.rs `NAMES`, `container_title`, `public_title` | `Cloudflare DDNS`, `Dokploy`, `Dokploy Postgres`, a container's name in capital case | 1 | `Devbox DNS Record`; `Docker: Dokploy`, `Docker: Dokploy Postgres`; `Docker: <App>`, on a clash `Docker: <Container> container`; a public name's first part in capital case, the next part added on a clash |
| src/monitors.rs `Gone::question` | — | — | Question "The monitor "{monitor}" in Uptime Kuma": prompt `The container cloudflare-ddns has been gone since 08:31. Delete its monitor now (its history goes), or wait until 7 days are up (Dec 18)?`; Now `moi paused this monitor because {it} is gone. A container that goes may come back …, so moi waits 7 days before it deletes the monitor`; If yes `{it} is gone for good: the monitor is deleted now, with its history`; If no `the monitor stays paused and keeps its history; …`; Enter waits |
| src/monitors.rs `Plan::forget` | — | — | plan step `delete` `{it} is gone for good`, why `you said {it} is gone for good, so there is nothing to wait for` |
| src/monitors.rs `paused_lines` (moi status) | — | QA pass 3, P | ``monitors: the monitor of {it} is paused while {it} is gone; moi deletes it on {day} unless {it} is back (`moi monitors sync` or `moi doctor` at a terminal asks whether to delete it now)``; for a stopped container or a kind switched off ``…is paused while {why}; moi deletes it only after your yes (`moi monitors sync` or `moi doctor` at a terminal asks)`` |
| src/monitors.rs `container_removed` (moi clean) | — | — | Change (Uptime Kuma) `the monitor of {it} (id {id})`; why `moi removed {it} in this cleanup, so it is not coming back: there is nothing to wait 7 days for`; where Kuma is out of reach, after `to be deleted: Uptime Kuma cannot be reached now ({e}), so the daemon's next look deletes it` |
| src/monitors.rs `look_for_foreign` | — | — | `monitors: the push monitor "{monitor}" gets reports moi did not send ("{status}: {message}"): probably the container {c}, which has its push address` |
| src/cli.rs status, src/screen/draw.rs | `daemon: not running` | 1 | ``daemon: not running: nothing reports to Uptime Kuma, and no backups run. `sudo systemctl start moi` starts it``; on the screen `moi's service is stopped: nothing reports to Uptime Kuma, no backups run, and what is below may be old` with `sudo systemctl start moi` |
| src/system/parts.rs (doctor, init overview) | `works` | 1 | `stopped` with `moi's daemon is stopped since {when}: nothing reports to Uptime Kuma, and no backups run` |
| src/init.rs `start_daemon` | — | — | `moi's daemon was stopped{ since …}; it runs again: checks report to Uptime Kuma from now on.`; Change (Server) `moi's daemon (moi.service)` stopped → running; open with `--no-start` or masked |
| src/cli.rs init | — | — | `The cleanup: {why}.` before `still missing` |
| src/init/groups.rs `cleanup_ask` | open: `the cleanup: …` | 1 | the reason in one sentence, ending ``… `moi clean` runs it later`` |
| src/init/adguard.rs | — | — | ` (as moi saw it {age} ago)` after a standing from the daemon's record |
| src/routes/public.rs | — | — | ``the health path {h} does not work through moi's route, so nothing was saved: {what the app answered}. moi's route passes a path on as it is, without another proxy's rewrites, and a monitor that asks it could only be down. {app}'s own health path is {path}: `--health {path}` `` |
| src/routes/lan.rs | — | — | why not: ``{app} answers only to the names in {KEY} ({list}), and {name} is not among them: moi makes no name it would refuse (`moi route list` shows the line to add)``; Steps "In {compose file}: let {app} answer to {name}": the line `{KEY}={list},{name}`, `sudo docker compose --project-directory {dir} up -d {service}`, check: the next look makes the name |
| src/checks/services.rs | `HTTP 400` | 1 | `HTTP 400: {reason}` (breaking: a check message) |
| src/routes/lan.rs swarm | `it is a swarm service's container, whose name changes with every update, and its port is not published on the server` | 1 | `… its port is not published on the server, and the proxy shares no network with the service` |
| src/cloudflare/rivals.rs `question` | — | — | Question "{name}, kept also by {what}" / `Stop and remove {what}, or leave {name} to it?`: Now `{what} keeps {names}, and moi is about to take {name}. The two would undo each other …`; If yes `moi copies its settings to {archive} first, then stops and removes {what}; from then on moi alone keeps {name}`; If no `{name} is left to {what}: moi does not take it, and says so where it would have …`; default no |
| src/cloudflare/rivals.rs `remove` | — | — | Change (Server) `{keeper}` running → stopped and removed, copy in the archive |
| src/cloudflare/rivals.rs `fights` | — | — | `dns: something else changes {name}: probably {who}` / `dns: something else changes {name}, and moi cannot tell what` |
| src/devbox/dns.rs | — | — | `devbox dns: {name} had been changed to {old} by {who}: put back to {address}` |
| src/init/monitors.rs where alerts go | — | — | option `Keep them as they are: {names}` first (default); If no `they keep going through {names}, which work: nothing new is made`; `Not now for email: "Email (moi)" stays as it is and goes on alerting.` |
| src/init/monitors.rs `take_over_watchdog` | `Uptime Kuma already pings a watchdog at healthchecks.io (a monitor of yours): moi leaves it as it is and makes none.` | 1 | Question "The monitor "{theirs}" in Uptime Kuma" / `Let moi take it over?`: Now `"{theirs}" pings a check at healthchecks.io: the watchdog … moi did not make it`; If yes `moi reads the ping address from it and keeps it … renamed "Server Watchdog: Healthchecks.io"`; If no `"{theirs}" stays yours, as it is …`; Undo ``moi monitors manual {id}``; Changes (Server) the secret and `[monitors.healthchecks]`, (Uptime Kuma) yours → moi's, with its history |
| src/devbox/router.rs `Proved::line` | — | — | `port 22 is reached from outside your home: {banner} answers (tried from Cloudflare)`; `port 22: opened on the router, not yet proven ({why})`; `the router took moi's forwarding of port 22 over UPnP, but from outside nothing answers ({why}), so moi removed its forwarding: forward TCP port 22 to {client}:{port} on the router by hand; moi tries it from outside every day` (with devbox's router Steps); `port 22 is forwarded to devbox by a forwarding of yours, which is the one to keep, but from outside nothing answers ({why}): …` |
| src/cloudflare/reach.rs | — | — | Change (Cloudflare) `the Worker moi-{server}-reach`; why `it tries devbox's SSH port from outside your home: a try from inside proves nothing`; `the Cloudflare token lacks Account → Workers Scripts → Edit (for devbox): add it to the token, then moi devbox up` |
| src/cloudflare/token.rs | — | — | permission row `Account → Workers Scripts → Edit` (for `a small Worker that tries devbox's SSH port from outside your home`), group devbox |
| src/uninstall.rs `worker` | — | — | Question "The Worker moi-{server}-reach at Cloudflare" / `Delete it?` |
| src/cli.rs doctor | — | — | `Router: {line}.` |
| src/routes.rs `address_of` | `{name} has no address: is it running?` | 1 | the same, and `{name} is only on overlay networks ({list}), which this server cannot reach` |
| src/routes/test.rs | — | — | container step: `{why}: the proxy reaches it; only this server's own check couldn't` |
| src/routes.rs `health_answers`, src/apps.rs `asks_key` | — | — | `{container} answers HTTP 401 at {path}: this path needs the app's key, and moi never puts an app's key into a monitor`; for Supabase's gateway `Supabase's gateway asks for its key there (401 means it answers, not that it is well); /storage/v1/status needs no key` |
| src/routes/public.rs | — | — | Question "The health path of {name}" / `Use {path} instead?` (default yes): Now `{path} does not work through moi's route: {why}`; If yes `the monitor asks https://{name}{path}, which {app} answers through moi's route without a key`; If no `nothing is saved, and the command stops here.` |
| src/routes/test.rs | `https://{name}{health} answers HTTP 401` | 1 | `https://{name}{health} answers HTTP 401: {why}, and a monitor holds no key, so it can only be down: `moi route edit {name} --health {path}`` |
| src/adguard.rs `look` | `it answered {status}` | 1 | `{address} answered {status}`: where it asked, since another app may answer on AdGuard Home's first-time port |
| src/routes/lan.rs `looked` | `no web page was found on its ports` | 1 | for a known app on the host's network: `{app}'s page answers on none of the ports moi tried ({ports}): it is on the host's network, its own settings do not say where its page is, and none of its processes is seen listening. If it is on another port, on this server: moi route edit {name} --port <port>` |
| src/routes/lan.rs `proven` | — | — | a name's problem (screen, `moi status`, the daemon's log): `it does not answer ({stage}: {why})`, the stage and reason as `moi route test` gives them |
| src/backup/offsite.rs `run` | `skipped: last upload was {age}h ago (minimum {min}h)` | 1 | `not this time: the last upload was {age} h ago; once a day at most, next after {HH:MM}` (`at most once every {min} h` outside 20–24 h) |
| src/cli.rs `BackupPhases` | `✓ Uploading off-site with restic` (also when nothing was uploaded) | 1 | `· Off-site: not this time ({why})` when the upload is not due |
| src/screen/login.rs `question` | — | — | If yes adds `motd-news.timer, which fetches Ubuntu's news for that text, is switched off: nothing would show it.` |
| src/screen/login.rs `install`, `remove` | — | — | Change `timer motd-news.timer`: before `enabled: Ubuntu's news fetched for the login message`, after `disabled and stopped`, undo ``moi init login` and answer no, or `moi uninstall`, switches it on again``; and back: `disabled by moi` → `enabled and started`, undo `moi undo <code>` stops and disables at boot motd-news.timer again |
| src/restore/verify.rs | `failed units: {units}` | 1 | `no failed units (motd-news.service failed: Ubuntu's news for the login message, which moi's screen at login replaces; harmless)`; with others, the same parenthesis after `failed units: {others}` |
| src/audit/config.rs | `{n} custom file(s) in /etc that no package owns and no restore phase puts back — add the ones that matter to `restore.etc_paths`:` | 1 | `… puts back; at a terminal, `moi audit` offers to keep them, by group:`; and `` `{dir}/` ({n} file(s)) is made again by itself, so a restore needs none of it: {who} `` |
| src/audit/etc.rs `offer` | — | — | Question "Custom files in {group}" / `Keep them in the backup?` (default yes): Now `{files}: no package owns them, and a restore would not put them back.`; If yes `they are added to `restore.etc_paths` in moi.toml: the backup keeps them, and a restore puts them back.`; If no `they stay out of the backup, and moi does not ask about them again (the audit still lists them).`; Undo `` `moi audit --forget {group}` `` |
| src/cli.rs `audit`, `audit_forget` | — | — | `{n} file(s) in /etc are kept in the backup from the next one on, and put back by a restore.`; `out of the backup from the next one on: {paths}. `moi audit` at a terminal offers them again`; `nothing under {path} is in `restore.etc_paths`, so nothing changed` |
| src/bundle.rs `recovery_card` | `secret `{name}` in /etc/moi/secrets.toml` | 1 | `secret `{name}``, and under the list: `The values of these secrets are on this server only, in {secrets.toml}, and that file is inside the backup they unlock: keep the values themselves. At a terminal, `moi recovery-card` shows them once.` |
| src/cli.rs `recovery_values` | — | — | Question "The values of the card's secrets" / `Show them now, once?` (default no); Question "Where the card's secrets are kept" / `Are their values kept somewhere that is not this server?` (default no); `Remembered: `moi status` no longer reminds you of the recovery card.`; `You said on {day} that their values are kept somewhere that is not this server.` |
| src/cli.rs `reminders` (`moi status`) | — | — | `recovery card: the values of {names} are on this server only, inside the backup they unlock: `moi recovery-card` shows them once, for a password manager` |
| src/beszel/agent.rs `Blocked::sentence`, `up` | — | — | `{folder} is {drwx------} {owner} {group} ({0700}): the agent (user moi-metrics) cannot reach its socket through it; `moi init beszel` asks to add o+x to {folder} (others may pass through, not list or read it)`, the agent's problem on the screen and in `moi status` |
| src/init/beszel.rs `let_through` | — | — | Question "Beszel's agent and the folder the hub shares" / `Let the agent through?` (default yes, never by `--yes`); Now the sentence above; If yes `Add o+x to {folder} (others may pass through, not list or read it); nothing else of the folder changes.`; If no `nothing is changed, the hub gets no reading from this server, and the screen and `moi status` say so until `moi init beszel` is answered yes.`; Undo `` `moi undo` lists it once it is done, with the code that undoes it ``; without a terminal: the sentence and `` `moi init beszel` at a terminal asks to add o+x to {folder} … `` |
| src/beszel/agent.rs `up` | — | — | Change (Server) `the agent's token for the hub (/etc/moi/beszel-agent-token)`: (another token →) `the system's token in the hub (root only; not shown)`; why: `the agent dials the hub with it, as the hub's own page has an agent do`; then, where only the token changed, `the service moi-metrics-agent.service`: running with the old token → running, `it dials the hub with the new token`. The service's change says `dialing the hub at {url} and answering it at {socket}` where it dials |
| src/beszel.rs `keep` | — | — | `it gives no token for this server's agent to dial it with: {why}`, the hub's problem; the agent then answers on its socket only |
| src/beszel.rs `keep` | — | — | Change (Beszel) `the fingerprint of system {server}`: another machine's → `none: the next agent that dials with the token is taken, and its fingerprint kept`; why: `the agent on this machine is not the one the hub took the token from: this server was rebuilt, or its agent made a new one`; undo: none needed. When the hub refuses: `it refuses this server's agent as another machine, and would not forget the old one: {why}` |
| src/selinux.rs `report` | — | — | `A program in a container may not connect to a program of this server's: that is the policy itself, which no label changes. Beszel's agent dials its hub instead once `moi init beszel` has run with this release.` |
| src/beszel/agent.rs `let_through` | — | — | Change (Server) `{folder}`: `drwx------ (0700)` → `drwx-----x (0701): others may pass through, not list or read it`; why `Beszel's agent (user moi-metrics) could not reach its socket through it, and you said yes`; undo `` `moi undo <code>` gives {folder} its permissions 700 back `` |
| src/beszel/agent.rs `said` | — | — | `the agent cannot make its socket: {permission denied} on {folder}` (from `SSH server failed to start err="remove …: …"`), else `the agent says: {its line}` |
| src/beszel.rs `unread`, `Standing::problem` | `metrics: ok: hub, agent and relay` while the hub had no reading | 1 | `this server's system: no reading: down, the hub cannot reach it; {the agent's words}` / `no reading: up in the hub, but nothing read for {n} minutes` / `no reading: the hub has not reached it in {n} minutes`; `the devbox's system: …` |
| src/beszel.rs `sleep_or_wake` | — | — | `the devbox's system: paused in Beszel while the devbox is awake: somebody paused it there, so moi leaves it; resume it in the hub`; `… while the devbox sleeps, not paused: the hub refused the pause ({why})`; `down, and not paused, because devbox did not say it sleeps: {Incus's word}; the gateway says vm {vm}, phase {phase}` |
| src/beszel.rs `sleep_or_wake` (journal, info) | — | — | `metrics: the devbox sleeps (since 22:14): its system paused in the hub`, or, with no record of a look that saw it awake, `metrics: the devbox sleeps (found asleep at 22:14, when before is not known): …` (sweep 5); `metrics: the devbox is awake: its system resumed in the hub`; once per change: `metrics: the devbox's system is neither paused nor resumed: {Incus's word}; the gateway says …` |
| src/beszel.rs `Standing::parts` | `hub, agent and relay; the devbox sleeps` | 1 | `hub, agent and relay; devbox: asleep, paused in Beszel` |
| src/checks/services.rs (Beszel) | — | 1 | `{server} in Beszel (no reading in Beszel) `, `the devbox in Beszel ({first clause}) `: new entries of the `services` check, from the daemon's look of the last 3 minutes |
| src/routes/recheck.rs `Wrong::line`, src/screen.rs | — | — | problem `{name}: {container} has no page on port {port}, where the name leads: its page answers on port {found}` with `moi route edit {name} --port {found}`; `{name}: its health path {path} does not work through moi's route: {what the app answered}` with `moi route edit {name} --health {path}` or `moi route test {name}` |
| src/cli.rs `not_working` (moi status) | — | — | `routes: {line} (`sudo {command}`)` |
| src/daemon/jobs.rs (journal, warn, once) | — | — | `routes: {line} (`{command}`)` |
| src/cli.rs `recheck_names` (moi doctor) | — | — | `Names: {line}.` then `` `sudo {command}` puts it right (`moi doctor --fix` asks first). `` or `` `moi route test {name}` follows the name and says where it stops. ``; with `--fix` Question "The name {name}" / `Put it right?` (default yes); Now `{why}.`; If yes `` `moi route edit {name} {flag} {value}`: the name leads where its app answers. ``; If no `it stays as it is, and the screen and `moi status` say so. `sudo {command}` does it later.`; Undo `` `moi route edit {name} {flag} <the old value>` ``; `{name} was not put right: {why}` |
| src/ssh.rs `connect_steps` (Windows) | `The command is for a Unix shell: open WSL …` / `Or, for cloudflared on Windows itself …: Cloudflare's installer` | 2 | eight steps: PowerShell and `ssh -V` (Settings → System → Optional features → OpenSSH Client), `winget install --id Cloudflare.cloudflared`, `ssh-keygen -t ed25519`, `notepad $env:USERPROFILE\.ssh\config`, the `Host` block on its own lines, `type …id_ed25519.pub`, `moi ssh authorize '<that whole line>'`, `ssh {alias}` (or WSL) |
| src/context/share/setup.rs (another storage service) | a step list with no step | 2 | Why `moi has steps for Cloudflare R2 only: every other S3-compatible service names its pages its own way, and its own documentation says where they are.`; the bucket with no public access; an access key and secret that may read and write in it; Careful `Leave the bucket private.` |
| src/routes/public.rs (answered at home) | — | — | plan line `then try {app} on the TV at home, at https://{name}: a TV whose app does not accept that certificate shows an error or a blank page, and `moi route edit {name} --at-home cloudflare` switches it back to going through Cloudflare` |
| src/cloudflare/token.rs (the filled link) | `… (it is long: on a phone, copy all of it):` | 2 | `… copy all of it, or type dash.cloudflare.com/profile/api-tokens and make the rows by hand as above):` |
| src/cloudflare/r2.rs `switch_on` | — | 2 | `On a phone it is easier to type dash.cloudflare.com, sign in, and choose Storage & databases → R2 → Overview in its menu.` |
| src/init/monitors.rs `watchdog_steps` | `Open Integrations (at the top) and check that the email or phone you want to be told on is there: that is what tells you.` | 2 | where the phone has moi's ntfy topic: `Open Integrations (at the top), find ntfy and click Add Integration. Topic: {topic}. Server URL: {server}. Priority for "down" events: 5 (max); for "up" events: 3. Click Save Integration: your phone hears from healthchecks.io on the same topic as from Uptime Kuma. Then, on the check's page, make sure ntfy is among the integrations it notifies.` (healthchecks.io's ntfy form, checked 2026-12-12); else as before |
| src/init/adguard.rs `keeps_its_address` | — | — | `This server keeps its address {address}: it is set on the server itself, not handed out by the router.`; `moi could not read whether this server's address {address} is set on it or a lease from the router (`ip -j addr` did not say). If it is a lease, set it on the server first: the router hands out none once its DHCP server is off.`; left open `AdGuard Home hands out no addresses: this server's address {address} is a lease from the router, which it would lose. `moi init adguard --adguard-devices dhcp` once it is set on the server` |
| src/lan.rs `fix_address_steps` | — | — | Steps "On this server: keep the address {address} for good"; Why: a lease, not renewed once the router's DHCP is off, and a reservation on the router does not help; netplan (the file in /etc/netplan, the lines, Careful `sudo netplan try`: the old settings come back after 120 seconds), NetworkManager (one `nmcli connection modify … && nmcli connection up …` line) or systemd-networkd (`Address=`, `Gateway=`, `DNS=`, `networkctl reload`); Then: `ip` asked again; If not: it stays on, nothing changes |
| src/routes/public.rs `take_from_dokploy` | `{name} is served by Dokploy's application {application} ({source}): the name is Dokploy's. Take the domain off the application there, or give this app another name` | the same, and without a terminal `; `moi route add` at a terminal on this server offers to take it off` | the owner can now say yes; Question "{name} in Dokploy" / "Take {name} off the application {application}?" (no by default; `--yes` does not answer it), with Now, If yes, If no and Undo; "Once it is deleted" with the steps; "Once it is deployed" for a compose service; `{name} is still served by Dokploy ({source}): for a compose service, click Deploy on it in Dokploy, then `moi route add` again` |
| src/dokploy.rs `steps` | — | — | Steps "In Dokploy: take {name} off the application {application}": open Dokploy's page, the project, the application's Domains tab, the bin icon and Delete Domain, Deploy for a compose service |
| src/secret.rs `howto("routes.dokploy_api_key")` | — | — | `Dokploy's page → your profile (the menu at the bottom left) → Profile → API/CLI Keys → Generate New Key; any name, no expiry. It acts as you in Dokploy: moi uses it only to delete the one domain you said yes to.` |
| src/routes/public.rs, the monitor's line in the plan | `a monitor in Uptime Kuma on https://{name}{path}` | `… (not tried from this server, which cannot ask {app}: {why})` where the app cannot be asked | a path that could not be tried is saved, and said |
| src/init/monitors.rs `sender_domain` | — | — | Question "An API key of {service}'s, for the domain {domain}" (made at: Resend Full access, Brevo the API key not the SMTP key, SMTP2GO Settings → API Keys with Domains), used in that run and kept nowhere; `{service} names no DNS records for {domain}.`; `{service} could not be asked for the records of {domain}: {why}. Add them as its page shows them.`; `{service} sees every DNS record of {domain} already.`; `moi has no Cloudflare token, so it cannot tell whether {domain} is at Cloudflare: add them where its DNS is kept.`; `{domain} is not among the zones moi's Cloudflare token may change: add them where its DNS is kept.`; Steps "At the DNS of {domain}: the records {service} asks for"; `{service} sees every DNS record of {domain}: it may send from {from}.`; `{service} does not see these yet (DNS can take some minutes; it checks again by itself): …` |
| src/init/monitors.rs `at_cloudflare` | — | — | Question "The domain {domain} at Cloudflare" / "Add them?" with each record (`TYPE name → value (priority N)`, an SPF record's old and new text); `In the way at Cloudflare, left as they are (a name with a CNAME holds nothing else): …`; changes "DNS record TYPE name" and "DNS record TXT {domain} (SPF)" |

### Vendor labels, and where they were checked

Every label moi names on another's page, with the page it was checked against and when. Check them again
there; a label marked *not in the documentation* needs a look at the live page.

| Vendor | Where in moi | Checked against (2026-12-12) | Result |
|---|---|---|---|
| Cloudflare API tokens: Create token, Start from scratch, Continue to summary, My Profile → API Tokens | src/cloudflare/token.rs | developers.cloudflare.com/fundamentals/api/get-started/create-token/ | matches |
| Cloudflare: ⋯ → Roll → Confirm | src/cloudflare/token.rs | developers.cloudflare.com/fundamentals/api/how-to/roll-token/ | was `⋯ → Roll`; Confirm added |
| Cloudflare: ⋯ → Edit → + Add more → Update token | src/cloudflare/token.rs | create-token page says only that a token can be edited | *not in the documentation*: unchanged, to look at on the live page |
| Cloudflare: the token link with `permissionGroupKeys`, `accountId=*`, `zoneId=all`, `name` | src/cloudflare/token.rs `link_for` | developers.cloudflare.com/fundamentals/api/how-to/account-owned-token-template/ | the documented form; no shorter one is documented |
| R2: Storage & databases → R2 → Overview | src/cloudflare/r2.rs, src/context/share/setup.rs, src/secret.rs | developers.cloudflare.com/r2/get-started/ | was `R2 Object Storage → Overview` |
| R2: Manage next to API Tokens / Manage API tokens; Create Account API token; Object Read & Write; Access Key ID, Secret Access Key | src/cloudflare/r2.rs | developers.cloudflare.com/r2/api/tokens/ (and the button the owner saw on 2026-12-11) | the button's second name added; `Expiry (TTL): Forever` is not in the documentation and became "without an end date" |
| R2: the checkout | src/cloudflare/r2.rs | developers.cloudflare.com/r2/get-started/ ("Complete the checkout flow") | matches in substance; no button is named there |
| Resend: smtp.resend.com, user `resend`, the API key as password | src/monitors/alerts.rs | resend.com/docs/send-with-smtp | matches; the button "Create API Key" is *not in the documentation* |
| Brevo: SMTP & API → Generate a new SMTP key; Senders, Domains, IPs | src/monitors/alerts.rs | help.brevo.com (search extracts; the article refused the fetch) | was `+ Generate SMTP key` and `Senders, Domains & Dedicated IPs` |
| SMTP2GO: Sending → SMTP Users (Add SMTP User), Sending → Verified Senders | src/monitors/alerts.rs | support.smtp2go.com | matches |
| Mailjet: account/relay, in-v3.mailjet.com:465 | src/monitors/alerts.rs | dev.mailjet.com/docs/smtp-relay/configuration | matches; "Sender domains & addresses" is *not in the documentation* |
| ntfy: +, Use another server, Subscribe | src/init/monitors.rs | the apps' own text (Android `strings.xml`, iOS `SubscriptionAddView.swift`) | a tick on Android, a switch on iPhone: now said |
| healthchecks.io: Checks, Add Check, Name, Period, Grace Time; Integrations | src/init/monitors.rs | its templates (github.com/healthchecks/healthchecks) | was "add a check"; now Add Check |
| Uptime Kuma: Settings → Notifications, Edit, Delete | src/init/monitors.rs | its `en.json` and components | Delete is inside Edit: was "Delete on it" |
| AdGuard Home: Settings → DHCP settings, Disable DHCP server; Filters → DNS rewrites | src/init/adguard.rs, src/house.rs | its `en.json` | was "Disable DHCP" |
| Dokploy: Profile → API/CLI Keys → Generate New Key; the application's Domains tab, the bin icon, Delete Domain, Deploy | src/secret.rs, src/dokploy.rs | docs.dokploy.com/docs/api, docs.dokploy.com/docs/core/domains (and the API reference: domain.delete, domain.byApplicationId, project.all) | the key's place and the API match; the bin icon and "Delete Domain" are *not in the documentation*: look at the live page |
| Resend, Brevo, SMTP2GO, Mailjet: where an API key for domains is made, and their domain APIs | src/init/monitors.rs `domain_key_at`, src/monitors/sender.rs | resend.com/docs/api-reference/domains; developers.brevo.com/reference/get-domain-configuration; developers.smtp2go.com/reference/view-sender-domains; dev.mailjet.com/openapi (dns, sender) | the APIs match; Resend's permission for domains, SMTP2GO's "Settings → API Keys" and its record names are *not in the documentation*: look at the live page |

## From QA pass 2 (0.9.11)

Strings that are new or changed by the fixes of the second QA pass (all new unless **Before** says).

| Where | Before | Fails | Now |
|---|---|---|---|
| src/monitors/names.rs, src/cli.rs `monitors rename` | — | — | one change (Uptime Kuma) `monitor "{name}"`, its undo ``moi monitors rename {monitor} --default`` (QA pass 3, Q: it was two, and the second's undo was an edit by hand); ``"{name}" is the name of moi's monitor of {other} already (capitals and spaces aside), and nothing was changed: give this one another``; ``"{name}" is not a monitor of moi's, so its name is yours to change in Uptime Kuma: `moi monitors list` shows whose each monitor is``; `a monitor's name cannot be empty, and nothing was changed`; `The monitor of {it} is called "{name}" now.` |
| src/monitors/names.rs `apply` | the name put back | 1 | Question "The monitor "{new}" in Uptime Kuma" / `Keep "{new}" as its name?` (default yes; If no `moi gives it its own name again, "{default}", at this sync.`): Now `you renamed the monitor of {it} in Uptime Kuma: moi named it "{default}"`; without a terminal the name is kept with the change `you renamed it in Uptime Kuma: moi keeps your name`; `Uptime Kuma did not take the new name ({e}): moi keeps it, and the next sync tries again` |
| src/monitors.rs `differences` | `name` | 1 | ``you named it "{name}" with `moi monitors rename` (moi's own name: "{default}")`` |
| src/cli.rs `monitors list` | — | — | `{name} (moi's name: {default})`; `{tag}'s (its tag `{tag}`)`; `containers without a monitor of their own:` then `  {container}: {why}` (a swarm task, no restart policy, `[monitors.kuma] containers` off) |
| src/cli.rs `log` | — | — | ``nothing kept mentions {what}: `moi log` shows everything``; `no history yet: `moi snapshot` records how the server is, and every change moi makes is kept here` |
| src/cli.rs `route list` | — | — | column `STATE` (`works`, `fails`, `not tried yet`); `STATE is what the daemon's look found, {day} {time}.` |
| src/routes/lan.rs | `{name} is answered already by {by}` | 1 | ``{name} is answered already by {by}: `moi route edit {name}` at a terminal asks whether moi's route takes its place``; Question "{full} in the reverse proxy {proxy}" / `Let moi's route answer in its place?`: Now `{full} is answered by a route moi did not make ({source}).`; If yes `moi's route answers {full}, to {container}; the other stays where it is, unanswered, with a copy of {source} in {archive}.`; If no `nothing changes, and {container} has no name at home through moi; the screen keeps saying so.`; Undo ``moi route edit {full} --off` takes moi's route away; the other answers again.`` |
| src/routes/lan.rs | — | — | `{name} stays the name of {container} until its new name works`; `{name} stays the name of {container}, though {why}` |
| src/routes/public.rs, src/apps.rs | — | — | `--health-key`: `{name} is asked with the key its app publishes, read from the app at each sync; …`; `{app} publishes no key moi knows of, so its monitor can send none, and nothing was changed`; the publishable key's question: Now `{health} …` / `That key is public by design: …` |
| src/screen/draw.rs, src/screen.rs (waiting) | — | — | waiting `the monitor of {it} paused, deleted on {day} unless it is back, see` `moi monitors list`; `the recovery card's secrets to keep elsewhere, see` `moi recovery-card`; items joined by `; ` |
| src/screen.rs (problems, house) | — | — | `this server's address {address} is a lease from AdGuard Home, which runs on it: after a restart where AdGuard Home comes up late, nothing at home has an address` with `moi init adguard` |
| src/system.rs `switch_off`, src/screen/login.rs | `disabled and stopped` | 1 | `disabled and stopped, and the failure of motd-news.service forgotten`; on a reinstall: why `moi switched motd-news.timer off, and its last failure still counted as a failed unit (Beszel, `systemctl --failed`)`, after `its failure forgotten: it does not run any more` |
| src/init/groups.rs `still_missing_text` | `still missing: r2, monitors: sudo moi init` | 1 | one group: `still missing: {Heading} (moi init {key}): {what}`; several: `still missing:` then one indented line each |
| src/init/adguard.rs (a rewrite of the owner's) | a to-do | 1 | `a rewrite of yours, {name} → {address}, already sends {every} here: `moi init adguard` asks whether moi keeps it`; Question `Let moi keep it as its own?` (default no): Now `a rewrite of yours, {name} → {address}, already sends {every} here. moi did not make it.`; If yes `nothing changes in AdGuard Home now; moi keeps {name} as its own: …`; If no `it stays yours, exactly as it is, and moi leaves it alone: …`; `kept as yours: AdGuard Home answers {name} with {address}, this server` |
| src/init/adguard.rs (the server's own address) | `… set on the server itself.` | 1 | `This server keeps its address {a}: it is set on the server itself, not a lease from a DHCP server.`; `AdGuard Home hands out the addresses at home already, and itself as the DNS server: nothing to change there.`; without a terminal: ``this server's address {a} is a lease from AdGuard Home's DHCP server, which runs on this server: … `moi init adguard` …`` |
| src/init/monitors.rs `phone_of` | — | — | the watchdog's integration step names the phone's topic: the notification moi made, else the one its monitors use, else the only ntfy notification |
| src/ssh.rs `connect_steps` (Windows) | `type yes when it asks about the key` | 2 | step 6: `Open the file of the server's key in Notepad (say yes if it asks to make it), paste this one line, then save and close Notepad:` `notepad $env:USERPROFILE\.ssh\known_hosts_{alias}` / `{hostname} {key}`; the block has `UserKnownHostsFile` and `StrictHostKeyChecking yes`; Then `Then type `ssh {alias}`. …`, If not names steps 2 and 8 |
| src/cloudflare/token.rs | the same ending as the first way | 2 | the filled link's way: `At Cloudflare: the same page with these permissions filled in`, with its own check and If not |
| src/talk.rs `Steps::instead` | — | — | (debug) `a second way that shares its Then or If not word for word` is refused |
| src/audit/etc.rs `offer` | Now `{files}: no package owns them, and a restore would not put them back.` | 1 | Now `{list}: no package owns them. They are not in the backup, and a restore would not put them back.` / `… They are in the backup already, but a restore does not put them back.` / mixed: `… In the backup already: {a}. Not in the backup: {b}.`; prompt `Keep them in the backup?`, `Let a restore put them back?` or `Keep them in the backup and let a restore put them back?` with its If yes and If no |
| src/audit/etc.rs | — | — | a no: Change `what `moi audit` asks about {group}`, why `your no in `moi audit`: it does not ask about these files again`, undo ``moi audit --forget {group}` and `moi audit` at a terminal asks again``; `--forget`: ``moi audit` at a terminal asks about these again: {paths}`` |
| src/audit/config.rs | — | — | `moi's own, made again on a new server by the part of moi that needs them: {files}` |
| src/cli.rs `init --dry-run` (set up) | `{config} would be:` and a whole new file | 1 | `{config} is there, and `moi init` never writes over it. Each group of it (the word in brackets is its name; ✓ set, • to do):`, the groups, then `a run would ask about: …` and `Nothing changes without your answers to those questions.`, or `Nothing is to do: a run would change nothing.` |
| src/init/groups.rs network | the undo was `take a name out of network.connect in {config}` | 1 | undo: `moi undo` lists it once it is done, with the code that undoes it |
| src/cli.rs doctor, src/devbox/router.rs | — | — | `Router: port 22 reaches devbox: moi forwards it on your router over UPnP; last reached from outside at {time}.` / `… it is forwarded by your router, not moi; …` |
| src/cloudflare/pieces.rs | — | — | a record put back: undo `none needed: moi keeps its own pieces at Cloudflare as it made them, and would put it right again at its next look` |
| src/devbox/dns.rs | `devbox dns: {name} had been changed to {old} by {who}: put back to {address}` | 1 | the same, then `. A change made on purpose cannot be kept while devbox's SSH host is moi's: `moi devbox down` gives it up` |
| src/monitors.rs `clock` (every clock time) | `08:31` | 1 | `08:31 UTC`, or `09:31 (08:31 UTC)` where the server keeps another zone |
| src/devbox.rs `hand_made` | — | — | without a terminal: ``{file}, a file moi did not make, leads {routes} to devbox's editor, which moi's own route does now: `moi devbox up` at a terminal asks whether it goes``; Question "{file} in the reverse proxy {proxy}" / `Move it out of the proxy's folder, into moi's archive?`: Now `{file} is a file moi did not make. It leads {routes} to devbox's editor, which a route of moi's does now.`; If yes `the file goes to {copy}, and the proxy stops answering what it named; moi's routes answer the editor.`; If no `it stays as it is, and moi does not ask about it again.`; Undo `` `moi undo` lists it once it is done, with the code that undoes it `` |
| src/devbox.rs `routing_here` (devbox's status and doctor) | `Routing     left to you`; `routing is left to you` | 1 | ``moi's route https://{code} (`moi route test {code}`)`` |
| src/log.rs, src/cli.rs backup | log lines beside the live region | 3 | on a terminal while the live region is drawn, log lines go to the journal; the off-site step's reason stands in brackets |

## From devbox-core 0.9.12

Strings that are new or changed by taking up devbox's crates at 0.9.12 (all new unless **Before** says).

| Where | Before | Fails | Now |
|---|---|---|---|
| src/devbox.rs `Terminal` (devbox's questions) | `host.ask` / `host.ask_secret`, devbox's text as one line | 1 | devbox's own `talk::Question`s, asked through moi's host as devbox's `talk::Terminal`, only of a person at a terminal (devbox's "Apply?" is a yes or no with its Now, If yes and Undo) |
| src/devbox.rs `routing_here` (devbox's status and doctor) | ``moi's route https://{code} (`moi route test {code}`)`` | 1 | gone: devbox says `Routing     moi's route` and `the route is moi's, which checks it` itself |
| src/devbox.rs `under_moi` | devbox's plan: `routing left to you` → `routing: moi's` | 1 | gone: devbox says `routing by moi` itself; moi's lines about the editor's public name stand in place of devbox's `moi's route: https://{code} to {url}` |
| src/devbox.rs `record_left` | devbox's `left to you: at your DNS provider: an A record for {name} …` | 1 | where moi does not keep the record (`dns = "off"`, no token), the same words, said by moi in place of devbox's `moi's: the DNS record of {name}, which `moi devbox up` sets and moi keeps current` |
| src/devbox.rs `Cx::manager` | ``Or let devbox set up without moi, with a firewall of its own: `devbox up --firewall <ufw\|nftables\|none>` `` | 2 | `Or set devbox up without moi, with a firewall of its own: [devbox] enabled = false in moi.toml, then devbox's own instructions` (no bare `devbox` command in what `moi devbox` prints) |
| src/cli.rs `log` | — | — | after one of devbox's own changes: `kept by devbox, in /var/lib/devbox/changes.jsonl` |
| src/daemon/jobs.rs `daily`, src/screen.rs (lately) | — | — | `devbox updated from {from} to {to}` (`devbox {to} installed` without one before); the job's message ends `; devbox updated from …` |
| src/screen.rs, the devbox line | `awake: 13 min until it sleeps (last: …)`, `awake: running …`, `asleep since 22:14` | 1 | devbox's own line: `awake, nothing: it sleeps at 14:26 UTC, in 13 min; last activity 14:11 UTC, …`, `awake, running: cargo build; …`, `asleep since 13:11 UTC, its memory saved` |
| src/cli.rs `status` | — | — | `devbox: {devbox's line for how the VM is now}` (`--json`: `devbox_now`) |
| src/screen.rs (problems) | — | — | `devbox: the VM's sleeps wrote {N in the last day, about X GiB written}: {devbox's warning}`, command `moi devbox up --idle {twice the idle time}` |
| src/cli.rs `devbox up --idle` (help) | `Idle time before the VM sleeps [default: 15m]` | 1 | `[default: 5m]`, devbox's `config::SLEEP_IDLE` |

## From devbox-core 0.9.13

Strings that are new or changed by taking up devbox's crates at 0.9.13. moi's `talk` is devbox's re-exported (`src/talk.rs`), so every question, step and change moi prints is devbox's code; none of its words changed for it.

| Where | Before | Fails | Now |
|---|---|---|---|
| devbox's `status` SSH line (`moi devbox status`) | `({failures} failed logins, {bans} addresses banned in 24 h; {now} banned now)` | 1 | `…banned in 24 h, none of them ever yours; …` or `…, {n} of them maybe yours; …`, and only a ban that could be the owner's is listed, with `moi devbox ssh unban {address}` |
| devbox's `doctor` ban check | a warning for every ban | 1 | a stranger's ban is fine: `1 address, never yours: a scanner on the internet`; a warning only for a ban that could be the owner's |
| devbox's gateway push of a ban | `SSH: banned {address}`, `… If it is yours, on the server: devbox ssh unban {address}` | 1 | only for an address that could be the owner's: `… A key that is let in came from it before. If it is yours, on the server: moi devbox ssh unban {address}` |

## A repair moi makes by itself (QA pass 2, section B)

A heal rule repairs first, checks again, and tells the owner as they chose (ARCHITECTURE.md § Daemon (Heal rules)). All new unless **Before** says.

| Where | Before | Fails | Now |
|---|---|---|---|
| src/checks/services.rs `run` (the services message, a contract) | the rule's `report` after every repair | 1 | with the default (`tell` unset or `"unfixed"`): nothing for a repair that fixed it; `[{rule}: {did}; {what} still fails, needs a look]` for one that did not; `[{rule}: {did}; {container} is still not on {network}, needs a look]` for a network repair that did not hold. With `tell = "always"` the `report` as before, and the first `up` after it ends in `; {what} healthy again, {n} min after moi {did} at {time}` or `; {what} healthy again; moi {did} at {time} and that did not fix it` |
| src/heal.rs `fire_and_queue` (a report waiting for the services message) | the rule's `report` | 1 | with the default, nothing when it held; `[{rule}: {did}; it did not hold, needs a look]` when it did not |
| src/heal.rs `did` | — | — | `restarted {a} with {b and c}`, `restarted {a}`, `connected {container} to the network {network}`, ``ran `{command}` ``, `brought up the Compose project in {dir}`, `reset the network card {interface}` |
| src/heal.rs `record` (Change, Server) | `the containers {a, b, c}`, before `running, with the fault`, after `restarted` | 1 | one change for each container: `the container {name}`, before how it was (`running, unhealthy`, `exited`), after `restarted, {how it is}`, undo `none needed: a restart keeps its data and settings`; why `{found}; the heal rule {rule} restarts {a}, then {b and c}` |
| src/checks/services.rs `found` (why, in `moi log` and the journal) | `{name} is failing` | 1 | `the services check found {what failed, with its message}`, then `; at {time} it found it well` or `; it has found something failing since {time}` |
| src/cli.rs `status` | — | — | ``repaired by itself: {what} at {time}: moi {did}. `moi log {what}` says why`` until `moi log` has shown it; `--json`: `repaired` |
| src/screen.rs `lately` | `healed: {rule}` | — | `{what} repaired by itself: moi {did}`; `{what}: moi {did}, and it did not fix it`; `healed: {rule}` for a repair the owner was told of |
| src/init/groups.rs `tell_question` (`moi init` server, `moi doctor`) | — | — | Question "The repairs of the rule {rule}" / `Tell you of every one?` (default no): Now `{when}, moi {did} by itself; nothing is chosen yet, so you hear only of a repair that does not fix it`; If yes `your phone hears of every repair: a "down" when it fails, with what moi did, and an "up" once it is well that says what fixed it.`; If no `moi repairs first and checks again, and your phone hears only when that did not fix it, with what moi tried. A repair that worked is in `moi log` with why, and `moi status` says so until you have looked there.`; Undo ``moi init server` asks again.``; to do `how you hear of the repairs of the rule {rule}` (only at a terminal); left open ``how you hear of the repairs of the rule {rule}: `moi init server` at a terminal asks``; Change (Server) `how you hear of the repairs of the rule {rule}`, before `not chosen: only of a repair that does not fix it`, after `of every repair, with an "up" that says what fixed it` or `only of a repair that does not fix it`, why ``you said so in `moi init` `` / `` `moi doctor` `` |

## QA pass 3, the second round: undo, monitors, names answered twice, releases

| Where | Before | Finding | Now |
|---|---|---|---|
| every `Change::undo` in `src/` | `sudo systemctl disable --now …`, `userdel …`, `tar -xzf …`, `docker stop …`, "in Uptime Kuma, …", `cp … .pre-moi` and the like (14 places) | CC | one moi command: the area's own (`moi init <group> --no-…`, `moi boot add`, `moi firewall restore`, `moi route edit … --on`, `moi monitors managed`), else `` `moi undo <code>` `` with a way back kept in `moi.db`; where nothing needs undoing or nothing can, `none needed: …` / `none: …` with why |
| src/undo.rs `Action::describe` | — | CC | what a way back does, in `moi undo`'s list and its question: `puts {path} back from the copy moi kept ({copy})`, `takes {path} away again (into moi's archive)`, `takes the line moi added out of {path} again`, `starts the container {name} again`, `stops the containers of {dir} again (they stay, with their data)`, `removes the user {user} again (its home stays)`, `makes the monitor again in Uptime Kuma from its copy {copy} (its history does not come back)`, `puts the record at Cloudflare back as it was`, `takes AdGuard Home's rewrite of {name} away again`, … |
| src/undo.rs (a change whose way back is not kept yet) | — | CC | `` `moi undo` lists it once it is done, with the code that undoes it `` |
| src/cli.rs `moi undo` | — | CC | a list of what can still be undone, newest first, each with its code, when, what and what undoing it does; `moi undo <code>` asks (Now / If yes / If no / Undo) unless `--yes`; a code used already: `` {code} was undone {when}: what that did is in `moi log`, with its own way back ``; refused without a terminal: `` nothing was undone: `moi undo {code}` at a terminal asks first, or `moi undo {code} --yes` `` |
| src/restore.rs `undo_phase` | each phase's way back was `cp <file>.pre-moi <file>` for each file | EE | question "Undo the rebuild's phase {phase}": Now `the phase {phase} of `moi restore` ran on this machine`; If yes `moi {replaced} file(s) it replaced come back from their .pre-moi copies, {added} it added go into moi's archive; …`; Undo `` `moi restore --only {phase}` does the phase again ``; refused: `` nothing was undone: `moi restore --undo {phase}` at a terminal asks first, or add --yes ``; nothing there: `no rebuild on this machine ran the phase {phase}, or it was undone already: nothing to undo`; every phase's undo is `` `moi restore --undo {phase}` `` |
| src/monitors.rs `differences` | — | T | an update `url none → https://`, why `ntfy refuses Uptime Kuma 1.23's alerts of a monitor without an address, so they never reach your phone; Kuma's own empty address is enough` |
| src/monitors.rs plan (route) | delete reason `the public name {name} is switched off` | M | `you removed {it} with `moi route remove`, so its monitor goes with it`; detail `you removed {it}` |
| src/monitors.rs plan (switched off) | delete, `{it} is switched off` | M | pause: `{why}: the monitor is paused, not deleted, so it keeps its history and does not alert; `moi monitors sync` or `moi doctor` at a terminal asks whether to delete it` |
| src/monitors.rs plan (stopped) | — | M, P | pause: `{it} is stopped and not set to start again: the monitor is paused, not deleted, so it keeps its history and does not alert; it watches again when {it} runs, and moi deletes it only after your yes` |
| src/monitors.rs `Gone::question` (stopped, switched off) | — | P | prompt `{it} is stopped / {why}. Delete its monitor now (its history goes)?`; Now `moi paused this monitor because {why}, so that it does not alert`; If yes `the monitor is deleted now, with its history`; If no `the monitor stays paused and keeps its history; it watches again when {it} {runs again / is switched on again}. moi never deletes it by itself`; Undo `none: the history goes with it; moi makes a new monitor (without the history) when {it} is back` |
| src/monitors.rs `Plan::forget` | why `you said {it} is gone for good, so there is nothing to wait for` | M | `you said yes to deleting it at a terminal: …` |
| src/routes/doubles.rs `Double::line` (routes job, `moi route list`, `moi doctor` without a terminal) | — | V | `` {host} is answered by moi's route and by {file} as well ({who made it}), which leads it to {to}: `moi doctor` at a terminal asks which one stays ``; the same for a label; `moi route list` heads them `answered twice:` |
| src/routes/doubles.rs `ask_label` | — | V | Question "{host}, answered twice in the reverse proxy {proxy}": Now `{host} is answered by moi's route and by the label of {c} ({who}), which leads it to {to}; the proxy answers with one of the two by its own rules, so the name may lead there instead of where moi sends it. moi does not change a container's labels.`; If yes `moi's route for {host} goes first in Traefik (a higher priority): the label stays on the container and answers nothing for {host} while moi's route is there.`; If no (home) `the label alone answers {host}: moi takes its own route away and gives {c} no name at home, as `moi route edit {host} --off` does`, (public) `both stay, and moi does not ask about it again; …`; Undo `` `moi route edit {host} --off` takes moi's route away, so the label alone answers it again; after a no, `moi route edit {host} --on` gives the name back to moi's route `` (public: `` `moi route remove {host}` gives the name up… ``); prompt `Let moi's route for {host} go first?`; after `{host}: moi's route goes first now` |
| src/cloudflare/pieces.rs, src/ssh.rs, src/routes/*.rs, src/cloudflare/*.rs, src/certificate.rs, src/cli.rs (dry runs) | changes without an undo | CC (every change) | each says how to undo it: what moi made for a name, `` `moi route remove {name}` takes it away, with the name `` (`` `moi ssh down` `` for the SSH name); what every name shares, `` `moi uninstall` takes it away once nothing of moi's uses it ``; a piece put back as moi made it, `none needed: moi keeps its own pieces at Cloudflare as it made them, and would put it right again at its next look`; what `moi ssh down` removed, `` `moi ssh up` makes it again ``; a config section moi wrote, `` `moi undo <code>` `` from the text before; a name at home taken away, `` `moi route edit {name} --on` gives {c} its name at home again `` |
| src/monitors.rs plan (create, resume) | changes without an undo | CC (every change) | create: `` `moi monitors manual "{name}"` hands it to you, and moi makes no other in its place ``; resume: `none needed: moi pauses it again by itself if {it} goes` |
| src/undo.rs `taken` | devbox's undo `` `devbox down` takes away what `devbox up` made `` under moi | CC | `` `moi devbox down` takes away what `moi devbox up` made `` |
| src/routes/doubles.rs `who_made` | — | V | `devbox's own route file, from before moi routed devbox's editor`; `the labels of the container {c}, in its compose file or `docker run``; `it says "{its first comment}"`; `moi cannot tell who made it: nothing in it says` |
| src/routes/doubles.rs `ask` | — | V | Question "{host}, answered twice in the reverse proxy": Now `{host} is answered by moi's route and by {file}, a file moi did not make ({who}). It leads {host} to {to}; the proxy answers with one of the two by its own rules, so the name may lead there instead of where moi sends it.`; If yes `{file} goes to {archive}, and moi's route alone answers {host}.`; If no (home) `{file} stays and alone answers {host}: moi takes its own route away and gives {container} no name at home, as `moi route edit {host} --off` does.`, (public) `{file} stays, and moi does not ask about it again; moi's route stays too, …`; Undo `` `moi undo` lists it with the code that puts {file} back after a yes; after a no, `moi route edit {host} --on` gives the name back to moi's route ``; prompt `Keep moi's route, and move {file} into moi's archive?`; after `{file} is in moi's archive now: {copy}` / `{file} was NOT moved: {e}` |
| src/beszel/agent.rs `keep_release` | — | H | Change (Server) `the service moi-metrics-agent.service (…)`: `running {old program}` → `running release {v} ({program})`, why `this release of moi brings Beszel's agent {v}, and the service still ran the one before`; a failure on the screen `moi-metrics-agent.service is not on moi's release of it: {why}` |
| src/beszel/agent.rs `up` (unit change) | why `the hub's key, or the drives and groups the agent reads, are not what the service had` for a new release too | H | `this release of moi brings another release of Beszel's agent` when only the program differs |
| src/ssh.rs status, src/cloudflare.rs, the snapshot | `cloudflared {the version moi downloads}` | H | `cloudflared {the version moi-tunnel.service starts}` |

## From QA pass 4 (0.9.13)

Every string the fourth pass added or changed, by where it is now on this branch. **Before** is the
text it took the place of in the same place, or `new`. What the pass asked of them: times local with
the zone's name, no command with a value to fill in, no `sudo`, a question where moi can act, and
every undo one whole moi command (`tests/talk.rs` parses each). devbox's own strings (`moi devbox …`)
are devbox-core 0.9.15's.

| Where | Before | Now |
|---|---|---|
| src/archive.rs:59 | new | `route files and proxy rules moi replaced` |
| src/archive.rs:64 | new | `the house's DNS and DHCP settings moi replaced` |
| src/archive.rs:66 | new | `files a change of moi's rewrote, kept for `moi undo`` |
| src/archive.rs:152 | new | `SELECT code, action FROM undos WHERE done IS NULL ORDER BY time` |
| src/archive.rs:162 | new | `SELECT what, undo FROM changes WHERE undo LIKE ?1 OR undo LIKE ?2 ORDER BY time` |
| src/archive.rs:191 | new | `{} in {n} {} (`moi archive` lists {}, `moi archive clean` empties it)` |
| src/archive.rs:228 | new | ` `moi archive clean` removes it for good, once you type delete; `--older-than 30d` only what is older, `--dry-run` only shows what would go. ` |
| src/archive.rs:270 | new | `Nothing in moi's archive{older}: nothing to remove.` |
| src/archive.rs:286 | new | `  ({undated} with no date to tell stays.)` |
| src/archive.rs:296 | new | `the archive holds this one, {}, listed above.` |
| src/archive.rs:298 | new | `the archive holds these {n}, {}, listed above.` |
| src/archive.rs:300 | new | `delete typed: each is removed for good, and the undos above stop working.` |
| src/archive.rs:326 | new | `you asked `moi archive clean` and typed delete` |
| src/archive.rs:330 | new | `none: removed for good; this no longer works: {}` |
| src/archive.rs:336 | new | `✓ removed {removed} of {n} from moi's archive, freeing {}` |
| src/archive.rs:350 | new | `  you typed {}, not delete: nothing is removed yet` |
| src/archive.rs:363 | new | `SELECT key, value FROM settings WHERE key LIKE ?1` |
| src/archive.rs:371 | new | `its copy ({path}) was removed for good by `moi archive clean` {at}: there is nothing to put back` |
| src/audit/large.rs:44 | new | `moi asks next whether it is data you could get again.` |
| src/audit/large.rs:46 | new | `{dir} holds {size} and is not in the backup: a broken disk or a lost server loses it.` |
| src/audit/large.rs:47 | new | `it is added to `backup.paths` in {}: the next backup keeps it.` |
| src/audit/large.rs:60 | new | `Is it data you could get again (media, downloads, a cache)?` |
| src/audit/large.rs:61 | new | `it stays out of the backup, the audit keeps listing it as a gap, and moi does not ask about it again.` |
| src/audit/large.rs:65 | new | `it is added to `data.fungible` in {}: the audit no longer counts it as a gap, and the backup leaves it out.` |
| src/audit/large.rs:71 | new | `declared replaceable: not a gap, not backed up` |
| src/audit/large.rs:85 | new | `not asked again; the audit still lists it` |
| src/audit/large.rs:86 | new | ``moi audit --forget {dir}` and `moi audit` at a terminal asks again` |
| src/audit/large.rs:140 | new | `not in it: out of the backup, and a gap in the audit again` |
| src/audit/large.rs:141 | new | ``moi audit` at a terminal asks about it again` |
| src/boot.rs:126 | new | `started outside moi: by you, or by a program of yours` |
| src/boot.rs:129 | new | `running; it is brought up after a boot again` |
| src/boot.rs:130 | new | ``moi boot remove {dir}` keeps it stopped after a boot, and asks whether to stop it now` |
| src/boot.rs:248 | new | `Set its restart policy to no, so that Docker does not start it at boot either?` |
| src/boot.rs:249 | new | `Docker still starts it when it starts, at every boot, whatever moi's list says; `moi boot remove` asks again.` |
| src/boot.rs:252 | new | `their restart policy becomes no; moi keeps the one each had.` |
| src/boot.rs:253 | new | ``moi boot add {dir}` puts their policies back` |
| src/boot.rs:260 | new | `it keeps running now; only the next boot is changed.` |
| src/boot.rs:349 | new | `Docker still starts {} at boot (its restart policy)` |
| src/certificate.rs:607 | `no certificate: no name is answered at home with this server's own address (`moi route edit <name> --at-home direct` mak…` | `no certificate: no name is answered at home with this server's own address (`moi route edit {} --at-home direct` makes {} one that is)` |
| src/certificate.rs:610 | new | `no certificate: no name is answered at home with this server's own address, and there is no public name yet (`moi route add` makes one)` |
| src/checks.rs:316 | new | `INSERT INTO check_results (check_name, at, status, message, duration_ms) VALUES (?1, ?2, ?3, ?4, ?5)` |
| src/checks.rs:328 | new | `DELETE FROM check_results WHERE check_name = ?1 AND id NOT IN (SELECT id FROM check_results WHERE check_name = ?1 ORDER BY id DESC LIMIT ?2)` |
| src/clean.rs:181 | new | `, text.get(..16).unwrap_or(&text).replace('T', ` |
| src/clean.rs:558 | new | `Nothing was removed: moi keeps a copy of everything before it removes it, and the archive could not be written ({why}).` |
| src/clean.rs:610 | new | `not removed, and left as it was: {} ({why})` |
| src/clean.rs:642 | new | `it stays as it is, and moi does not ask about it again (`moi clean` still lists it as kept).` |
| src/clean.rs:646 | new | `moi puts it into an archive in {} first, then removes it{}.` |
| src/clean.rs:666 | new | ``moi undo` lists it with its code afterwards, and `moi undo` with that code puts it back from the archive.` |
| src/clean.rs:651 | new | `{what}: {what starts it}; {why it is here}{, last ran …}. Nothing on this server uses it.` |
| src/clean.rs:671 | new | `you said yes to removing it in `{asked_in}`` |
| src/clean.rs:677 | new | `Removed {} left over, freeing {}: `moi undo` lists how to put each back.` |
| src/clean.rs:761 | `it was marked in `moi clean` and you said yes` | `it was marked in `moi clean` and you said yes` |
| src/clean.rs:794 | `What was removed is in {} (its README says what and how). On this server, sudo tar -tzf {} lists it; sudo tar -xzf {} -C…` | `What was removed is in {} (its README says what is in it): `moi archive` lists it, and {undo} puts it all back.` |
| src/cli.rs:298 | new | `{text} is not an age: a number of hours, days or weeks, as 12h, 30d or 2w` |
| src/cli.rs:1748 | ``moi boot remove <dir>` takes one off; a stack you stop stays stopped after a boot` | ``moi boot remove {}` takes that one off, and so on for each; a stack you stop stays stopped after a boot` |
| src/cli.rs:2165 | new | `{settled} large director(ies) settled: `moi audit` counts them from the next run on.` |
| src/cli.rs:2412 | `nothing changes: [context.share] stays as it is, and sharing fails the same way until it is set up again.` | `moi asks for the bucket and its keys (or makes its own with the Cloudflare token it has), tries them, and writes [context.share]; then it shares` |
| src/cli.rs:3056 | new | `].as_str().filter(\|m\| !m.is_empty()).map(\|m\| format!(` |
| src/cli.rs:3080 | `SELECT job, last_run, last_status FROM schedule_runs ORDER BY job` | `SELECT job, last_run, last_status, last_message, last_duration_ms FROM schedule_runs ORDER BY job` |
| src/cli.rs:3127 | `daemon: not running: {}. `sudo systemctl start moi` starts it` | `daemon: not running: {}. `moi doctor --fix` starts it` |
| src/cli.rs:3485 | new | ` moi's archive holds {} in {} things, past 1 GiB or 5% of its disk: `moi archive` lists them with the undos that need each, and `moi archive clean` removes them for good once you type delete` |
| src/cli.rs:3526 | `context share: works (the bucket {} takes its keys)` | `context share: works (the bucket {} takes its keys)` |
| src/cli.rs:3539 | new | `moi asks for the bucket and its keys (or makes its own with the Cloudflare token it has), tries them, and writes [context.share]` |
| src/cli.rs:3546 | new | `context share: set up again; `moi context share` makes a link` |
| src/cli.rs:3622 | new | `nothing changes: [context.share] stays as it is, and sharing fails the same way until it is set up again.` |
| src/cli.rs:3624 | new | `the bucket {bucket} refuses what [context.share] holds, so no link can be made` |
| src/cli.rs:3625 | new | ``moi log` shows each setting it writes with how it was before, and `moi undo` lists each with the code that puts it back` |
| src/cli.rs:3649 | new | ` Names: {name} is answered by a route moi did not make ({source}): `moi doctor` at a terminal asks once whether moi's route takes its place.` |
| src/cli.rs:3736 | ``moi route edit {} {flag} <the old value>`` | `none needed now: the change it makes says the whole command that puts {} back` |
| src/cli.rs:3846 | ` {} holds your secrets and other users may still read it: {why}. `sudo chmod 600 {}` closes it` | ` {} holds your secrets and other users may still read it: {why}. `moi doctor --fix` tries again` |
| src/cli.rs:3891 | ` {}: SELinux refused moi access to it, and its label could not be put right: {why}. `sudo restorecon -v {}` tries again` | ` {}: SELinux refused moi access to it, and its label could not be put right: {why}. `moi doctor --fix` tries again` |
| src/cli.rs:4920 | `nothing is downloaded; `moi pull --repository <address>` names it on the command line instead.` | `nothing is downloaded; `moi pull` asks again.` |
| src/cli.rs:4990 | `moi does not know where this server's backups are, and nothing was downloaded: run `moi pull` at a terminal on this mach…` | `moi does not know where this server's backups are, and nothing was downloaded: run `moi pull` at a terminal on this machine (it asks for the address on your recovery card, its password and its keys)` |
| src/cli.rs:5149 | new | `moi: monitor not looked at now: {}; the daemon's monitors sync puts it right, and `moi monitors sync` does it now` |
| src/cli.rs:6040 | new | ``moi route edit {} --homepage {}` changes the card of {}` |
| src/cli.rs:6044 | new | `{} has no name at home, so no card: `moi route list` says why` |
| src/cli.rs:6048 | `{} is a public name, and a card in Homepage belongs to an app's name at home; nothing was changed: `moi route list` show…` | `{} is a public name, and a card in Homepage belongs to an app's name at home; nothing was changed: {what}` |
| src/cli.rs:6115 | ``moi route edit <new name> --name {first}`` | `none needed now: the change that renames it says the whole command, with the new name, that gives the old one back` |
| src/cloudflare/r2/setup.rs:384 | `the backups went to the bucket moi did not make (kept under [backup.offsite.previous])` | `the backups went to the bucket moi did not make (kept under [backup.offsite.previous])` |
| src/cloudflare/r2/setup.rs:387 | new | `[context.share] with the bucket {}, which refused its keys` |
| src/cloudflare/r2/setup.rs:760 | `Its keys are still among the secrets in {}: `moi secret list` shows them as unused, `moi secret unset <name>` removes on…` | `Its keys are still among the secrets in {}: `moi secret list` shows them as unused, and `moi doctor` at a terminal asks about each.` |
| src/context/docker.rs:665 | `- **The owner's developer context:** no dotfiles repository is configured (`moi devbox up --dotfiles <git url>`).` | `- **The owner's developer context:** no dotfiles repository is configured (`moi devbox up` at a terminal asks for one).` |
| src/context/sections.rs:540 | `**In charge: {}.** moi applies no rules of its own on this server and closes nothing there; what it needs it opens in th…` | `**In charge: {}.** moi applies no rules of its own on this server and closes nothing there; what it needs it opens in that firewall (`moi firewall status`; `moi firewall open` and `moi firewall close` with the port).` |
| src/context/share/setup.rs:304 | `{before}{gap}# Written by `moi context share`. {section}` | `{base}{gap}# Written by `moi context share`. {section}` |
| src/context/share/setup.rs:328 | `the bucket works and its keys are in {}, but moi cannot add the section to {}: add it by hand {section}` | `the bucket works and its keys are in {}, but {} would not load with [context.share] in it, so it was put back as it was: `moi config check` says why, and `moi context share` asks again` |
| src/daemon.rs:335 | `SELECT last_run, last_status FROM schedule_runs WHERE job = ?1` | `SELECT last_run, last_status, last_message, last_duration_ms FROM schedule_runs WHERE job = ?1` |
| src/daemon/jobs.rs:766 | new | `looked again: {after} of what was not back since the boot is still not, {} back since` |
| src/daemon/jobs.rs:794 | `verify OK: all {} checks passed after boot` | `back after the reboot in {}: all {} checks passed` |
| src/daemon/jobs.rs:798 | new | `verify OK: all {} checks passed after boot` |
| src/firewall.rs:489 | `the rules are applied, but the timer that would put the old ones back could not be stopped: on this server, now, sudo sy…` | `the rules are applied, but the timer that would put the old ones back could not be stopped ({ROLLBACK_UNIT}.timer): the old rules come back when it fires, within a minute, and `moi firewall apply` then applies these agai…` |
| src/init.rs:612 | `moi's daemon is masked, so init leaves it stopped: {STOPPED_MEANS}. `sudo systemctl unmask moi && sudo systemctl start m…` | `moi's daemon is masked and stays stopped, as --no-start said: {STOPPED_MEANS}. `moi init` without --no-start asks whether to start it` |
| src/init.rs:618 | new | `it stays masked and stopped: {STOPPED_MEANS}; `moi init` asks again.` |
| src/init.rs:620 | new | `moi.service is masked: systemd starts it neither now nor at boot, so {STOPPED_MEANS}.` |
| src/init.rs:621 | new | `moi unmasks it and starts it, and it starts at every boot again.` |
| src/init.rs:622 | new | ``moi uninstall` removes the service; nothing in moi masks it again.` |
| src/init.rs:624 | new | `moi's daemon is masked, so it stays stopped: {STOPPED_MEANS}. `moi init` at a terminal asks whether to start it` |
| src/init.rs:640 | new | `moi's daemon runs: checks report to Uptime Kuma from now on.` |
| src/init.rs:643 | new | `moi's daemon is masked and could not be started ({why}): {STOPPED_MEANS}. `moi doctor --fix` tries again` |
| src/init.rs:648 | `moi's daemon stays stopped, as --no-start said: {STOPPED_MEANS}. `sudo systemctl start moi` starts it` | `moi's daemon stays stopped, as --no-start said: {STOPPED_MEANS}. `moi init` without --no-start starts it` |
| src/init/beszel.rs:731 | ``moi route remove <name>` takes it away at once.` | `none needed now: the change that makes the name says the whole command that takes it away` |
| src/init/beszel.rs:747 | ``moi route remove <name>` takes it away at once.` | ``moi route remove {proposed}` takes it away at once (with the name you type, if another)` |
| src/init/groups.rs:728 | `a domain of yours whose DNS is at Cloudflare, like example.com. Nothing becomes public now: an app gets a public name (l…` | `a domain of yours whose DNS is at Cloudflare, like example.com. Nothing becomes public now: an app gets a public name (like jellyfin.example.com) only when you give it one with `moi route add`, which asks which app and w…` |
| src/init/groups.rs:805 | `Nothing of yours is public because of this: no app has a public name in {domain} yet, and no record at Cloudflare was ma…` | `Nothing of yours is public because of this: no app has a public name in {domain} yet, and no record at Cloudflare was made for one. `moi route add` gives one app a public name, after asking which app and who may open it.` |
| src/init/groups.rs:1261 | `nothing on this server is backed up: `moi init --backup-dir <directory>`, or `moi init backup` at a terminal` | `nothing on this server is backed up: `moi init backup` at a terminal asks where the backups go` |
| src/init/groups.rs:1521 | new | `{} of data left over ({}): `moi clean` at a terminal asks, {}with the name of its group typed` |
| src/init/homepage.rs:114 | `Homepage (the container {container}) shows {}` | `Homepage (the container {container}) shows {} of moi's` |
| src/init/homepage.rs:419 | new | ` `moi route edit {} --homepage no` takes its card away for good, and so on for each name.` |
| src/init/homepage.rs:424 | `Homepage (the container {container}) shows {}. A card follows its app's name at home; `moi route edit <name> --homepage …` | `Homepage (the container {container}) shows {} of moi's. A card follows its app's name at home.{away}` |
| src/init/monitors.rs:914 | `none from moi: the key is yours, made at {name}; deleted there, it stops working at once, and `moi secret unset` forgets…` | `none from moi: the key is yours, made at {name}; deleted there, it stops working at once, and moi keeps it nowhere` |
| src/init/monitors.rs:1191 | `none from moi: the key is yours, made at {}; deleted there, it stops working at once, and `moi secret unset` forgets it …` | `none from moi: the key is yours, made at {}; deleted there, it stops working at once, and moi keeps it nowhere` |
| src/init/observed.rs:355 | `# and opens what it needs in it (`moi firewall status`, `moi firewall open <port>`).` | `# and opens what it needs in it (`moi firewall status`; `moi firewall open` with the port).` |
| src/monitors.rs:56 | new | `running (Docker does not count its tasks)` |
| src/monitors.rs:1276 | `monitor "{}" of another type than moi wants in` | `a swarm service's task is renamed at every boot and update, so a docker monitor asks Docker for a container that is gone; the services check counts its tasks and reports here instead` |
| src/monitors.rs:1293 | `"{}" is moi's ({}) and a {} monitor, where moi wants a {} monitor: the type of a monitor cannot be changed in place, so …` | ``moi monitors manual "{}"` hands it to you: moi then keeps it as you set it` |
| src/monitors.rs:1434 | new | `the container behind {it} is stopped and not set to start again: the monitor is paused, not deleted, so it keeps its history and does not alert; it watches again when the container runs` |
| src/monitors/names.rs:88 | new | `the monitor you named was deleted in Uptime Kuma: the one moi makes in its place has moi's name` |
| src/monitors/names.rs:92 | new | ``moi monitors rename "{moi_s}" "{name}"`` |
| src/restore.rs:126 | new | `this machine's own {} ({}{}), which the old server's {}` |
| src/restore.rs:782 | `restore finished with {warnings} warnings (each said above, with what to do). Every step is in {LOG}; after fixing them,…` | `restore finished with {warnings} warnings (each said above, with what to do). Every step is in {LOG}; after fixing them, `moi restore --only {}` runs {} again` |
| src/restore/apps.rs:1416 | ``moi firewall restore <saving>` puts back the rules in place now: the apply names its saving, and over SSH they come bac…` | `none needed now: the apply's change says the whole command, with its saving, that puts back the rules in place now; over SSH they come back by themselves unless you confirm` |
| src/restore/verify.rs:270 | new | `INSERT INTO settings (key, value) VALUES (?1, ?2) ON CONFLICT(key) DO UPDATE SET value = excluded.value` |
| src/restore/verify.rs:558 | `on this server: sudo systemctl start moi, then moi verify again` | ``moi doctor --fix` starts it, then `moi verify` again` |
| src/routes.rs:514 | `no monitor for {}: behind Cloudflare's sign-in, a monitor without a health path would see only the sign-in page, up whet…` | `a push monitor in Uptime Kuma, which the daemon reports to after asking {} through the proxy here every {} minutes: behind Cloudflare's sign-in, a monitor from outside would see only the sign-in page, up whether {} works…` |
| src/routes.rs:962 | `no names yet: the daemon gives every container with a web page a name at home within five minutes, and `moi route add <c…` | `no names yet: the daemon gives every container with a web page a name at home within five minutes, and `moi route add` at a terminal asks which of them gets a public name ` |
| src/routes/lan.rs:554 | `{}'s page answers on none of the ports moi tried ({}): it is on the host's network, its own settings do not say where it…` | `{}'s page answers on none of the ports moi tried ({}): it is on the host's network, its own settings do not say where its page is, and none of its processes is seen listening. If it is on another port, `moi route edit {n…` |
| src/routes/public.rs:407 | `which container gets the name? `moi route add <container>` (`moi route list` shows them)` | `which container gets the name? None here has a web page moi found: `moi route list` says why for each` |
| src/routes/public.rs:445 | `{} cannot get a name: {why}. If its page is on a port moi did not try, `moi route add {} --port <port>` names it` | `{} cannot get a name: {why}. If its page is on a port moi did not try, `moi route add {}` with `--port` and that port names it` |
| src/routes/public.rs:819 | new | `none needed: nothing is saved before your yes, and `moi route remove {name}` takes the name away` |
| src/routes/public.rs:1631 | ``moi route edit {name} --public …` opens them again` | ``moi route edit {name} --public {}` opens them again` |
| src/routes/public.rs:1697 | new | ``moi route add --name {name}` makes it again, with its sign-in and record` |
| src/routes/test.rs:127 | `Cloudflare has no connection to the tunnel (error 1033), though moi-tunnel.service runs: on this server, moi cloudflare …` | `Cloudflare has no connection to the tunnel (error 1033), though moi-tunnel.service runs: `moi cloudflare status` says what is wrong at Cloudflare` |
| src/routes/test.rs:129 | `Cloudflare has no connection to the tunnel (error 1033): moi-tunnel.service does not run. On this server, sudo systemctl…` | `Cloudflare has no connection to the tunnel (error 1033): moi-tunnel.service does not run. `moi ssh up` starts it again, and says why when it cannot` |
| src/screen/login.rs:259 | ``moi init login` and answer no, or `moi uninstall`, switches it on again (`sudo systemctl enable --now {NEWS_TIMER}`)` | ``moi init login` and answer no, or `moi uninstall`, switches it on again` |
| src/screen/login.rs:366 | `the system's own text is back, but {SCRIPT} could not be removed: {e}. `sudo rm {SCRIPT}` removes it` | `the system's own text is back, but {SCRIPT} could not be removed: {e}. `moi init login` and a no tries again` |
| src/secret.rs:238 | new | `the value of {name} could not be read: it stays as it is` |
| src/secret.rs:271 | new | `it stays in secrets.toml, and moi does not ask about it again (`moi secret list` still says unused).` |
| src/secret.rs:273 | new | `{name} is in {}, and nothing in moi's configuration uses it.` |
| src/secret.rs:289 | new | `moi keeps its value in {file}, a file only root reads, then removes it from secrets.toml.` |
| src/secret.rs:292 | new | ``moi secret set {name} --from-file {file}` puts it back from that file.` |
| src/secret.rs:288 | new | `nothing used it, and you said yes in `moi doctor`` |
| src/secret.rs:291 | new | `removed; its value kept in {} (root only)` |
| src/ssh.rs:319 | `which name should SSH to this server go through? Your Cloudflare account has the domains {}: choose with `moi ssh up --h…` | `which name should SSH to this server go through? Your Cloudflare account has the domains {}: choose with {}` |
| src/ssh.rs:1185 | ``moi ssh confirm` stops it (keeping the change); `sudo systemctl stop {ROLLBACK_UNIT}.timer` too` | ``moi ssh confirm` stops it, keeping the change` |
| src/ssh.rs:1240 | `the timer that undoes the change could not be stopped: on this server, now, sudo systemctl stop {ROLLBACK_UNIT}.timer, o…` | `the timer that undoes the change could not be stopped ({ROLLBACK_UNIT}.timer): `moi ssh confirm` tries again; if it cannot, the change is undone when the timer fires, and `moi ssh up` makes it again` |
| src/ssh.rs:1503 | `sshd stays on keys only. `sudo rm {SSHD_DROP_IN}`, then `sudo systemctl reload ssh` (sshd on some systems), turn them on…` | `sshd stays on keys only; `moi ssh down` asks again while moi's setting is there.` |
| src/ssh.rs:1527 | new | `sshd is on keys only: `moi ssh down` at a terminal asks whether to turn password logins on again` |
| src/ssh.rs:1532 | `sshd stays on keys only: `sudo rm {SSHD_DROP_IN}`, then `sudo systemctl reload ssh` (sshd on some systems), turn passwor…` | `sshd stays on keys only: `moi ssh down` asks again whether to turn passwords on` |
| src/ssh.rs:1831 | `It writes one block at the top of ~/.ssh/config (between `# >>> moi ssh {alias}` and `# <<< moi ssh {alias}`) and the se…` | `It writes one block at the top of ~/.ssh/config (between `# >>> moi ssh {alias}` and `# <<< moi ssh {alias}`) and the server's key to {known}; a computer without an SSH key gets one (~/.ssh/id_ed25519). The command at th…` |
| src/ssh.rs:1865 | `On the server, run `moi ssh authorize '<that whole line>'`.` | `On the server, type moi ssh authorize, a space and a single quote ('), paste that whole line, type another single quote and press Enter.` |
| src/ssh.rs:2154 | new | `  account    {name}: another name of your account (the same id and home), not made by moi; `moi ssh down` leaves it ` |
| src/state/db.rs:199 | new | `a job's last run keeps what it said and how long it took` |
| src/uninstall.rs:229 | ``moi route add` gives the app a public name again (once moi is installed again).` | ``moi route add --name {name}` gives the app its public name again (once moi is installed again).` |
| src/ssh.rs:78 | new | `{name} is the second name of {user}'s account that Cloudflare's sign-in logs in as, made by an older moi without its mark: marked, `moi ssh down` knows it as moi's` |
| src/ssh.rs:83 | new | `none needed: the mark is only the account's comment, and `moi ssh down` removes the name with it` |
| src/cli.rs:1282 | `moi: cannot open state database /var/lib/moi/moi.db: …` | `moi's archive is empty: moi has kept nothing on this server yet.` |
| src/ssh.rs:456 | `none needed now: the change that replaces them names the whole command …` | ``moi ssh down --rollback {directory}` puts back each thing replaced, as Cloudflare had it (kept in its record.json); …` |
| src/firewall/input.rs:55 | new | question "The INPUT chain, for {what}" / `Let moi's firewall own INPUT, with these rules?`; Now: `moi's firewall owns the chains {} only, and a port to this server is a rule in INPUT, so moi cannot let {what} in. The rules this server has in INPUT now, which it needs there: {rules}.`; If yes: moi adds INPUT to firewall.chains with those rules in its rules files and applies, rolled back over SSH unless confirmed; If no: {what} stays closed, and `moi doctor` says so; Undo: `moi undo` lists it |
| src/firewall/input.rs:73 | `Add "INPUT" to firewall.chains in moi.toml …` (src/firewall/file.rs, src/devbox.rs) | `for {what}, moi's firewall needs the INPUT chain, where a port to this server is let in, and it does not own it: nothing was changed. `moi doctor --fix` at a terminal shows the rules INPUT has and asks whether moi's firewall may own it{then}` |
| src/firewall/input.rs:142 | new | `# INPUT, as this server had it when moi's firewall took the chain (moi doctor)` (in the rules files) |
| src/firewall/input.rs:158 | new | `{why}` / `moi's firewall does not own INPUT, as before: the rules files and firewall.chains are as they were` |
| src/firewall/input.rs:179 | new | change `the INPUT chain, in firewall.chains in {config}`, undo `moi undo CODE` (firewall.chains and both rules files as they were) |
| src/cli.rs:3640 | new | `firewall: moi's firewall owns INPUT now, with the rules it had: it can let {what} in` |
| src/cli.rs:3650 | new | `firewall: nothing is let in for {what}: moi's firewall does not own the INPUT chain, where a port to this server is let in. `moi doctor --fix` at a terminal shows the rules INPUT has and asks whether moi's firewall may own it` |
| src/init/beszel.rs:440 | `If you do not have your login to Beszel's hub at hand` (steps with `docker exec {container} /beszel superuser upsert you@example.com <a new password>`) | question "If you do not have your login to Beszel's hub at hand" / `Make a superuser of the hub's database now, to set a new password with?`; If yes: `moi asks for your email address and a password of your choice, typed hidden and twice, and makes that superuser in the container {container} itself. The password is never shown and never kept.` |
| src/init/beszel.rs:455 | new | questions "The superuser's email address" / `Email address:`; "The superuser's password" / `Password:` and "…, again" / `Password again:` (hidden) |
| src/init/beszel.rs:463 | new | `That is not an email address: no superuser is made, and moi asks for your login as it is.`; `The two passwords differ: …`; `The hub did not make the superuser ({why, the password left out}): …` |
| src/init/beszel.rs:504 | new | change `a superuser {address} of the hub's database`, after `a superuser, with the password you typed (moi does not keep it)`; `Done: {address} is a superuser of the hub's database.`, then the steps on the hub's admin page |
| src/cli.rs:3710 | `switched off ([context.share] enabled = false in moi.toml)`; `the devbox integration is switched off ([devbox] enabled = false in moi.toml): set it to true there …`; `… then set firewall.manage = true in moi.toml` | `{what} is switched off ({section}.{key} = false), and nothing was changed: `{command}` at a terminal asks whether to switch it on`; question "{what}, switched off" / `Switch it on?`, undo `moi undo CODE` (for sharing CONTEXT.md, the devbox integration, moi's own firewall) |
| src/devbox.rs:1093 | `… Or set devbox up without moi, with a firewall of its own: [devbox] enabled = false in moi.toml, then devbox's own instructions` | the sentence is gone |
| src/devbox.rs:968, src/devbox/dns.rs:286 | `… asks ([devbox] dns = "off" in moi.toml: never)` | `… asks, and Enter there leaves it to you` |
| src/ssh.rs:237 | new | `write the settings this run chose into [ssh] in moi.toml; snapshot and CONTEXT.md` (`moi ssh up --user`, `--browser`/`--no-browser`, `--keys-only`/`--passwords`) |
| src/ssh.rs | `[ssh] browser = false` / `[ssh] keys_only = false` / `[ssh] user` in moi.toml | `moi ssh up --no-browser`, `moi ssh up --passwords`, `moi ssh up --user` |
| src/restore.rs, src/restore/*.rs, src/cli.rs, src/routes/public.rs, src/secret.rs, src/proxy.rs, src/init/monitors.rs, src/pinned.rs | `<phase>`, `<file>.pre-moi`, `<time>`, `<backup>`, `FORMAT <device>`, `<typed>`, `<path>`, `<account ID>`, `<bucket>`, `<network>`, `<url> <sha256>` | said in words, or the value itself |

## 0.9.14: no docker monitors, and no logic for one tool

Every string this release added, changed or removed. **Before** is the text it took the place of, or
`new`; **Now** `removed` where the string is gone with what said it.

| Where | Before | Now |
|---|---|---|
| src/monitors.rs `plan` | new | delete step `moi no longer makes {docker\|push} monitors`; why `moi no longer makes docker monitors: Server Internal Services covers this container` (`… this service`); undo `none: moi no longer makes this kind of monitor; Server Internal Services names {the container x} when it is not running, and its settings are in the archive` |
| src/monitors.rs `plan` | `a swarm service's task is renamed at every boot and update, so a docker monitor asks Docker for a container that is gone; …` | removed (a type change says `moi watches {it} with a {kind} monitor now`) |
| src/monitors.rs `plan` | `container monitors are switched off (monitors.kuma.containers)` | removed |
| src/monitors.rs `wanted_for` | `the container {name} is set to restart when it stops, so it should always run: …`; `Dokploy's service {name} runs here: …` | removed |
| src/monitors.rs `left_out` | `containers get no monitors: [monitors.kuma] containers is off`; `a swarm service: its tasks are replaced on every update, …`; `it is not set to restart when it stops, …` | removed, with `containers without a monitor of their own:` under `moi monitors list` |
| src/monitors.rs `container_removed` | `moi removed {it} in this cleanup, so it is not coming back: …` | removed |
| src/monitors/apply.rs | `Uptime Kuma has no docker host "{name}" and its container does not mount {DOCKER_SOCKET}: …` | removed |
| src/monitors.rs NAMES | `Docker: Dokploy`, `Docker: Dokploy Postgres`, `Docker: <App>` | removed |
| src/config/schema.rs | new | `monitors.kuma.containers is no longer used: Server Internal Services covers every container`; `monitors.kuma.docker_host is no longer used: moi makes no docker monitors, which were its only use`; `routes.dokploy_api_key is no longer used: moi takes no domain off another tool's apps (`moi doctor` offers to remove the secret it names)` |
| src/deployers.rs | `Dokploy's: left to Dokploy (it deploys and routes it)` (src/dokploy.rs) | `deployed by the container {name} (it mounts {socket} and {dir}): left to it`; `deployed in the Swarm by {name}, which runs there with the Docker socket: left to it`; in a route's owner `{name}, which runs in the Swarm with the Docker socket` |
| src/deployers.rs `remade` | new | fungible reasons: `the working directory of the Compose project {project}, which {who} deploys and writes again on a redeploy`; `the working directory of the Swarm service {service}, which {name} deploys and writes again on a redeploy`; `logs of {app}: written again as it runs` |
| src/audit/config.rs | `` `/etc/dokploy/monitoring/` ({n} file(s)) is made again by itself, so a restore needs none of it: Dokploy writes them again when it starts `` | `` written again when {container} starts (seen after 2 boots or more), so a restore needs none of it: `{path}`, … `` |
| src/audit/reboot.rs | `Dokploy redeploys its services only once `dokploy-postgres` is up: both are swarm services and start together` | removed |
| src/audit/coverage.rs | `{n} swarm services: a rebuild needs their definitions back before they can be redeployed (for Dokploy: Dokploy itself and its Postgres data)` | `… redeployed` and, where a deployer runs in the Swarm, ` (for those {name} deploys: {name} itself and its data, its databases dumped)` |
| src/restore/apps.rs | `… — deploy them again from where they were built (Dokploy: open each application and redeploy): {services}` | `… — deploy them again from the container {deployer}, which deployed them: {services}`, or `… — deploy them again from where they were built: {services}` |
| src/routes/lan.rs `whose` | `Dokploy's application {app} ({source})` | `a route of {who} ({source})` |
| src/routes/lan.rs | `Dokploy deployed it, and moi leaves Dokploy's apps to Dokploy` | the reason above |
| src/routes/public.rs `left_to_tool` | `{name} is served by Dokploy's application {application} ({source}): the name is Dokploy's. …` and the question "{name} in Dokploy" / `Take {name} off the application {application}?`, the Dokploy key's question, `Dokploy could not take it off: …`, "Once it is deployed" | `{name} is answered by a route of {who} ({source}), and moi takes nothing off another tool: nothing was changed. Take the domain off the app in that tool, or give this app another name with `moi route add --name``; steps "{name}, answered by another tool" (why, take it off in that tool, or choose another name), question "Once the name is free" / `Enter when it is done, or type later:`; `{name} is still answered by a route of {who} ({source}): once that tool has deployed the app without it, `moi route add` again` |
| src/routes/public.rs | change `domain {name} of the application {} (project {})` with Dokploy's undo | removed |
| src/undo.rs | `gives the domain {name} back to its application in Dokploy`; `moi keeps no Dokploy key: …` | `{code} gave the domain {name} back to the application {app} in Dokploy, through Dokploy's API. Since 0.9.14 moi takes nothing off another tool and gives nothing back, so it can no longer be run: the domain is given back in Dokploy's own page`; in `moi undo`'s list: `can no longer be run` |
| src/secret.rs | the `routes.dokploy_api_key` how-to (Dokploy's page → Profile → API/CLI Keys …) | removed |
| src/audit/coverage.rs | `image **{image}** has no registry digest: built by Dokploy from git, which rebuilds it on redeploy` | `image **{image}** has no registry digest: built on this server for its swarm service; deploy it again from the container {deployer}, which deployed it and builds it again on a redeploy`, or with no deployer `… built on this server for its swarm service, so it cannot be pulled again — keep its build context captured or push it to a registry` |

## 0.9.15: the fifth pass over a real server

Every string this release added, changed or removed, in the format of 0.9.14. **Before** is the
text it took the place of, or `new`; **Now** `removed` where the string is gone.

| Where | Before | Now |
|---|---|---|
| src/checks/services.rs `restarted` | new | in "Server Internal Services": `{name} (restarted once since the last look)`, `{name} (restarted {n} times since the last look)`; a Swarm service `{name} (1 task failed since the last look)`, `({n} tasks failed since the last look)`; after a state where it fails anyway: `{name} (restarting, restarted 2 times since the last look)`, `{name} (swarm 0/1, 2 tasks failed since the last look)` (5P) |
| src/checks/resources.rs | `crashed and restarted: {name}(+{n}) ` in "Server Resources" | removed: the services check says it (5P) |
| src/checks/services.rs `edge` | new | at the end of the message, `; {n} with a monitor of their own`: the public names moi's own monitors ask, left out of the edge section (5T) |
| src/config/schema.rs `warn_retired` | `{section}.{key} is no longer used: {why}` (0.9.14, three settings) | `{file}:{line}:{col}: {key}: is no longer used: {why}; `moi doctor --fix` takes it out, and the daemon does once a day`, for `monitors.kuma.containers` (`Server Internal Services covers every container`), `monitors.kuma.docker_host` (`moi makes no docker monitors, which were its only use`), `routes.dokploy_api_key` (`moi takes no domain off another tool's apps`) and `checks.resources.container_restarts` (`Server Internal Services counts every container's restarts, always`) (5C) |
| src/config/retired.rs `remove` | new | change `the setting {section}.{key} in /etc/moi/moi.toml`: `{key} = {value}` → `gone`; why `` `moi doctor --fix`: moi no longer reads it ({why}) `` or `the daily job: moi no longer reads it ({why})`; undo: `moi undo <code>` puts /etc/moi/moi.toml back from the copy moi kept; the secret only it named is removed with why `{by}: only {section}.{key}, which moi no longer reads, named it` (5C) |
| src/cli.rs `doctor` | new | `The settings moi no longer reads stay in /etc/moi/moi.toml: {e}` |
| src/daemon/jobs.rs `daily` | new | journal warning `cannot take the settings moi no longer reads out of moi.toml: {e}` |
| src/monitors.rs `differences` | new | update reasons for `retry interval {a} → {b}` and `resend {a} → {b}`: `moi's monitor waits {s} seconds again while it is down, never going pending before the next look` (a push monitor) or `moi's monitor looks again after {s} seconds while it fails`, then `, and Uptime Kuma tells you once when it goes down` or `, and Uptime Kuma tells you again every 30 minutes while it stays down, with what fails then` (5R, 5S) |
| src/monitors.rs `differences` | `` … (`moi monitors manual {id}` makes it yours to change) `` | `` a change made in Uptime Kuma to a monitor of moi's is put back (`moi monitors manual '<name>'` makes it yours to change) ``, the monitor's name quoted for the shell (5Q) |
| src/cli.rs `monitors rename --default` | the sync's own reason (`you named it … with moi monitors rename`) | rename reason `you gave it moi's own name back with `moi monitors rename --default`` (5Q) |
| src/homepage/cards.rs `set_right` | new | Question "The card \"{title}\" in {file}": Now `it opens http://{name}, which is {container}'s name at home, and says `container: {other}`, so its dot shows {other}'s state`; If yes `moi sets `container: {container}` in that card, nothing else of it; the file as it was is kept in moi's archive`; If no `the card stays as it is, its dot showing {other}; moi does not ask again`; Undo: `moi undo` lists it once it is done, with the code that undoes it; prompt `Make its status dot show {container}? [Y/n]` (5O) |
| src/homepage/cards.rs `set_right` | new | change (Place::Homepage) `card "{title}" (http://{name})`: `container: {other}` → `container: {container}`; why `you said yes: its status dot showed {other}, not {container}, whose name it opens`; copy the archived file; undo: `moi undo <code>` puts {file} back from the copy moi kept (5O) |
| src/secret.rs `set` | `none → the value typed (not shown)` for a secret replaced | `the old value (not shown) → the value typed (not shown)`, the old value kept in moi's archive; undo: `moi secret set {name} --from-file {file}`; a new one `none: the file had none → …`, undo: `moi secret unset {name}` (5N) |
| src/routes/public.rs `remove`, src/uninstall.rs | undo: `moi route add --name {name}` makes it again, with its sign-in and record | undo: `moi route add {container} --name {name} --port {port} --who me --health /health --public none … --yes` makes it again, with its sign-in and record: every flag that says how the name is now, quoted for the shell; in `moi uninstall`, `… gives the app its public name again, as it is now (once moi is installed again).` (5U) |
| src/routes/lan.rs | the change's way back named `moi route edit {name} --off`, then Docker's own disconnect command | undo: `moi undo <code>` takes the container {container} off the network {network} again |
| src/archive.rs `firewall_saving` | the stored undo text of the apply | what a firewall saving's removal stops: `` `moi firewall restore {saving}` (the firewall's rules as they were before that apply) ``; an undo that is no whole command of moi's is not listed (5F, 5AC) |
| src/clean/docker.rs | new | never offered, `the image {name}`: `moi's: `moi verify` runs it after each boot, to try what [[boot.reach]] names` (5AB) |
| src/network.rs `keep` | `the shared network {network} is gone, and moi did not make it, so it does not make it again: …` | `the shared network {network} is gone, and moi has no record of making it, so it does not make it again: …` (sweep 5) |
| src/clean/files.rs `survey` | new | never offered: `the package {package}`: `moi's: it gives {program}, which moi or devbox runs`; a directory: `moi's own: it holds {stack}, an app moi installed`, `devbox's own` (sweep 6) |
| src/system/made.rs `why` | new | never offered: `the system's: the unit {unit} makes it`, `the system's: a tmpfiles.d rule makes it`, `the system's: systemd keeps the directories of its DynamicUser= services in it`, `the system's: {program}, installed, makes it for itself`, `the system's: the package {package}, installed, is called like it`, `the system's: the packages installed cannot be read here, so whose it is cannot be told` (5J) |
| src/audit/misc.rs `listeners` | review: `{proto} {address} — dnsmasq` | ✓ `{proto} {address} — dnsmasq: incus's, for the network {bridge}, which incus makes with it again (for devbox's VM, `moi devbox up`)` (5H) |
| src/restore/system.rs `config` | `{n} files stay as {system} has them, because they belong to one of its packages or to the system itself (the old server's are in the bundle under snapshot/files): …` | one line per reason: `{n} files of /etc stay as {system} has them: {why} (the old server's are in the bundle under snapshot/files): …` (for one: `1 file of /etc stays as {system} has it: … (the old server's is …)`), the why one of `package configuration nobody changed`, `package files nobody changes`, `package files, which on another system are its packages' own`, `copies package updates left beside a configuration file`, `the system's alternatives, which its packages set`, `what says which release this is`, `the machinery of this system, of another family than the old server's`; and `the packages of this system cannot be read: every file of /etc the snapshot kept is put back, the packages' own among them` (5AA) |
| src/restore.rs, src/restore/apps.rs | restic's time and the restore's own as RFC 3339 (UTC) | the server's local time with its zone's name, `2026-12-18 13:44 EST`; the latest snapshot is the newest by instant (5Z) |
| src/state/history.rs, src/context/docker.rs | `### 2026-11-26 17:00 — …` (UTC, not said) in CONTEXT.md's changelog; the VM's last sleep likewise | local with the zone's name, `### 2026-11-26 12:00 EST — …` (sweep 8) |
| every `talk::Change` (src/cloudflare/pieces.rs, src/network.rs, src/house.rs, src/proxy.rs, src/init/*.rs, src/ssh.rs, src/beszel*.rs, src/cli.rs, …) | `none → …` where a change gave no before | the before as read: `none: the zone had none`, `none: the account had none`, `none: Docker had no network {name}`, `none: AdGuard Home had no rewrite for {name}`, `none: the proxy had no route for {host}`, `none: /etc/passwd had no user {user}`, `none: the hub had no system {name}`, `none: Uptime Kuma was new and had no user`, `none: no such file`, `none: no snapshot of this server yet` (sweep 1) |
| every undo of docs/cli-text.md | a command typed by hand (`docker network rm …`, `sudo …`, "delete it", "Filters → DNS rewrites") | one moi command or none, in the same words as the code: undo: `moi undo <code>` … , `moi undo` lists it once it is done, with the code that undoes it (sweep 2) |

## QA pass 6

| Where | Before | Now |
|---|---|---|
| src/daemon/jobs.rs `Work::Stacks` (6U) | new | the job `stacks` in `moi status`: `every stack of the boot list runs`, `stopped, and left stopped after a boot: {dirs}`, `not renewed: this boot's stacks are not brought up yet`, `not renewed: the machine is going down` |
| src/checks/services.rs `edge`, `run` (6D) | at the end of the message, `; {n} with a monitor of their own`; when down, after the last entry's space: `…(HTTP 502) ; 6 with a monitor of their own` | up: `; {n} have a monitor of their own` (one: `; 1 has a monitor of its own`); down: `Failing: {entries}. {note}.`, the note the paused names and `{n} have a monitor of their own`. Counted: moi's public names, devbox's health address, and the names at home of a container whose public name has its monitor |
| src/devbox.rs `open_pairing` (6J) | new | Change (Server), by the daemon's job cloudflare: `the settings of the public name {code}: open to everybody: /__devbox/health → open to everybody: /__devbox/health, /__devbox/pair/*; because a phone or a computer that pairs with devbox opens the gateway's pairing page, and cannot sign in at Cloudflare first; the page takes a one-time link that is good for ten minutes`; undo: `moi route edit {code} --public none` puts the sign-in back in front of the pairing page. Then the Access application `devbox API (moi)`, with the change every open path's application has |
| src/restore.rs `phase_done`, `step` (6H) | no line for a phase that counted no command and no file | in a rehearsal, `  restore phase {phase}: nothing to change`; or the phase's change line with each step's before and what it does: `would change restore phase data: of the 12 paths the backup holds, on this machine and written over: /etc/moi; … → restic restore {snapshot} --target /: every file the backup holds is written where it was, over the one that is here, and no .pre-moi copy of it is kept, …; because …; undo: none: restic writes over the files that are here and keeps no copy of them; what this machine holds under those paths is copied away before the phase, and a no to its question leaves it` |
| src/restore/apps.rs, src/restore/system.rs (6H) | `[dry-run] …` lines printed by `say` | the same lines through `Run::step`, each with its before (`no /etc/systemd/system/moi.service`, `{n} directories of the old server's are not under {root}`, `the rules this machine runs with now in {chains}, which `moi firewall diff` compares with the old server's`, …) and, where `moi restore --undo` has nothing for it, its undo: `moi ssh down` removes what moi made for SSH from anywhere; undo: `moi devbox down` removes the VM and what devbox set up on this server; undo: none: … for `moi`, `metrics`, the tunnel's connector and the firewall |
| src/screen/draw.rs `sentence` (6V) | `All is well. I've been up 0 minutes.` while a boot settled | `Starting after a reboot ({time}).` · `Starting after a reboot ({time}); still starting: {lines}.` · `Starting after a reboot ({time}): {back} of {total} back.` · `Starting after a reboot ({time}): {back} of {total} back; still starting: {what; what}.` |
| src/screen.rs `services` (6V) | `✗ sites  3 not answering` while a boot settled | `? sites  3 not answering; starting after a reboot ({time})`; the same behind what a ✗ of containers, dns, monitors, firewall, metrics and the tunnel says |
| src/restore/verify.rs `verify`, `render` (6V) | `✗ {what}` and `{n} of {total} checks FAILED` while a boot settled | `? {what}` with `    → starting after a reboot ({time}): it fails when it is not back 10m 0s after the start`, and the last line `{n} of {total} checks passed, {m} still starting after a reboot` |
| src/cli.rs `status` (6V) | new | `starting after a reboot ({time})` · `starting after a reboot ({time}): {back} of {total} back; still starting: {what; what}`, under the daemon's line |
| src/monitors/apply.rs `wait_for_its_start` (6G) | new | on a terminal, as long work: `waiting before changing the monitor "{name}"`, explained by `this Uptime Kuma (before 2.0) started the monitor less than its interval ago: changed before the interval has passed, it keeps a second copy inside that alerts under the old name` |
| src/homepage/cards.rs `set_right` (6F) | never asked for a swarm task's name | `The card "{title}" in {file}` · `Make its status dot show {app}?` · Now: `it opens http://{name}, which is {app}'s name at home, and says `container: {has}`, so its dot shows {has}'s state. {app} runs as a swarm service, whose container has another name after every update` · If yes: `moi replaces `container: {has}` in that card with `siteMonitor: {url}`, so its dot shows whether {app} answers; nothing else of the card changes, and the file as it was is kept in moi's archive` · If no: `the card stays as it is, its dot showing {has}; moi does not ask again` · the change: `container: {has}` → `siteMonitor: {url}` |
| src/ssh.rs `connect` (6I) | the command wrote the block and ended | the command also runs `ssh -G {alias}`; when ssh refuses the file: `ssh does not read ~/.ssh/config with moi's entry in it, so the file was put back as it was. It said:` · ssh's own words · `Take the line ssh names out of ~/.ssh/config, or put it under the Host it is for, then paste this command again.` |
| src/beszel/agent.rs `up` (unit change) (6W) | before `running with other settings`, after `enabled at boot and running: Beszel's agent, dialing the hub at … and answering it at …`, why `the hub's key, or the drives and groups the agent reads, are not what the service had` | before: each setting that differs as it was, `HUB_URL=http://172.20.0.5:8090, EXTRA_FILESYSTEMS=(not set)` (the hub's key as `KEY=ssh-ed25519 …{its last 8}`); after: the same settings as they are, then `; restarted with it`; why, one for each kind that differs, joined by `; `: `the hub is at another address than the one the service dialed` · `the agent dials the hub now, with the token the hub gave it` · `the hub gave no token for the agent to dial it with, so the agent only answers it` · `the hub has another key than the one the service let in` · `the drives mounted on this server besides its own disk are not the ones the service named` · `the groups for Docker's socket and the journal on this system are others` · `the folder the hub shares with this server is another` · `this release of moi writes the service otherwise`. A service made for the first time says what it said |
| src/audit/config.rs `section` (6C) | — | in the full report (`audit.md`), ok: `changes by itself (in 3 snapshots in a row, with nothing else and no command in between), so its changes are out of the history and the backup holds it as before: {files}. `moi audit --forget {file}` puts its changes into the history again` |
| src/cli.rs `audit_forget` (6C) | — | for a file that changes by itself: `in the history again from the next snapshot on: {files}`; `--json` gains `in_history_again: [files]` then; Change (Server) `the history of {files}`: `out of the history: it changed by itself, in several snapshots in a row` → `every change of it is an entry again, from the next snapshot on`, why `you ran `moi audit --forget` for it`, undo: none needed: a file that changes by itself again is taken out again after as many snapshots |
| src/monitors.rs `differences` (6E) | `Uptime Kuma tells you again every {n} minutes while it stays down, with what fails then` for every Kuma | for a push monitor in a Kuma of before 2.0: `Uptime Kuma {version} tells you once when it goes down and not again while it stays down, whatever this is set to: Uptime Kuma 2 tells again every {n} minutes, with what fails then, and `moi doctor --fix` at a terminal offers the move to Uptime Kuma 2`; Kuma 2: as it was |
| src/cli.rs `doctor`, src/monitors/upgrade.rs `alerts` (6E) | — | `Uptime Kuma {version}: it tells you again every 30 minutes while a monitor of several things stays down, with what fails then.` (2.x); for 1.x without a terminal, without `--fix`, or after a no: `Uptime Kuma {version}: it tells you once when a monitor moi reports to goes down, and never again while it stays down. `moi init monitors` at a terminal offers the move to Uptime Kuma {pinned}` |
| src/monitors/upgrade.rs `question` (6E) | — | Question "Uptime Kuma {version} in the container {name}" / `Move it to Uptime Kuma {pinned}?` (default no): Now `it tells you once … Uptime Kuma 2 tells again, every 30 minutes for a monitor of several things. Its data is in {dir}, its compose file is {file} (`image: {image}`)`; If yes `a full backup first` (or `no backup first, because none is set up on this server (`moi init backup`)`) `; then moi stops Uptime Kuma, copies {dir} whole into its archive, keeps the compose file there too, sets `image: louislam/uptime-kuma:{pinned}` in it and starts Uptime Kuma, which then moves its own database to the new form: minutes for a few monitors, hours for many with long histories, and it answers nobody meanwhile. moi waits, signs in and checks that every monitor and notification is there. The move is one way: Uptime Kuma 2's database cannot be opened by 1.x, so the copy in moi's archive is the only way back`; If no `Uptime Kuma stays at {version}: it tells you once …. `moi doctor --fix` does not ask again; `moi init monitors` does`; undo: `moi undo <code>`, one command, which moi prints when the move is done: it stops Uptime Kuma, puts {dir} and the compose file back as the archive holds them and starts the old Uptime Kuma; what Uptime Kuma 2 recorded since then is kept beside the copy, not in the old one |
| src/monitors/upgrade.rs `offer`, `make` (6E) | — | not movable: `Uptime Kuma {version}: it tells you once …. moi does not move it to Uptime Kuma 2: {why}. Move it the way it was installed (set its image to louislam/uptime-kuma:{pinned} after a copy of its data), and moi goes on with it as it is`; dry run: `[dry-run] `moi init monitors` would ask, and change nothing before a yes:` + the question; tasks `backing up before the move`, `copying Uptime Kuma's data into moi's archive`, `waiting for Uptime Kuma 2 to move its database` (`Uptime Kuma rewrites its whole history once and answers nobody until it is done; it cannot be hurried and must not be stopped`); Change (Kuma) `Uptime Kuma in the container {name}`: `{version} (`image: {image}` in {file})` → ``image: louislam/uptime-kuma:{pinned}`, and its database moved to the new form by Uptime Kuma itself`, why `you said yes to the move: Uptime Kuma 2 tells again of a monitor that stays down`, with the copy and its `moi undo {code}`; done: `Uptime Kuma {version} runs with all {n} monitors and {m} notifications. … The copy of the old one is {archive}`; stopped: `The move to Uptime Kuma {pinned} stopped: {why}` |

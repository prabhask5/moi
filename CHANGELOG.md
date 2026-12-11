# Changelog

What changed in each release of moi, as the owner of a server sees it. Breaking changes come first:
whatever another tool or a script reads from moi, and settings that moi no longer takes.

## 0.9.9

Everything since 0.3.10, on the way to 1.0: moi now sets up and keeps the pieces of a home server
itself (Uptime Kuma, AdGuard Home, Homepage, Beszel, names for every app, a Cloudflare tunnel), asks
for all of it in `moi init`, and takes all of it away again in `moi uninstall`.

### Breaking

- **`moi ssh connect`'s command ends with the line that lets the computer in**: it uses the
  computer's SSH key, makes one (`~/.ssh/id_ed25519`) where there is none, and prints
  `sudo moi ssh authorize '<that key>'` with the key written out, to run on the server. A script that
  compared its whole output sees two more lines after `Done. Connect with: ssh <alias>`.
- **Messages that tell the owner what to do are commands to type**, with every value filled in and
  where to run them: `config check` (also its `--json` messages) names `sudo moi secret set <key>`
  for a secret that is not defined and `sudo moi doctor --fix` for a `secrets.toml` others may read;
  `moi route list` (also its `--json` `why`) names `sudo moi route edit <app> --port <the port>` with
  the app and the port written out for two apps that claim one port;
  `moi verify`'s hints name the container, unit, timer, mount or port; the screen's waiting items
  give the restart, the upgrade and the `moi init` group; `moi status` ends a part that does not
  work with `sudo moi doctor --fix` where moi can install what it lacks.
- **Migration and adoption are gone.** moi makes its own pieces and removes the old ones; nothing
  detects, converts or takes over an older setup. Journal tags are `moi-check-*`, and
  `moi init --dry-run --json` is `{ok, written: false, found, config, files}`. `moi devbox up
  --adopt-dns` is gone: a record that is not moi's is asked about.
- **Monitors.** moi owns its monitors (tag `moi` and an owner key) and nobody else's. `moi monitors
  sync` lost `--update`, `--prune`, `--prune-orphans` and `--yes`; the `monitor` keys of the check
  sections, `[checks.backup]`, `[ssh] monitor`, `[devbox] monitor` and `updates_monitor`, and
  `[monitors] orphan_after` are no longer read. Monitor names are fixed. `backup.drill` defaults to
  `Sun 05:30`.
- **Cloudflare.** One API token for everything (`[cloudflare] api_token`). `account_id` and
  `api_token` under `[backup.offsite.r2_guard]` are no longer used, and a guarded server without
  `[cloudflare] api_token` refuses to upload until it has one. `moi cloudflare status --json` has
  pieces of kind `bucket` and `free limits`. CONTEXT.md's SSH lines and `snapshot/ssh/access.json`
  describe moi's own tunnel (`moi-tunnel.service`).
- **devbox.** `moi devbox up` lost `--routing` and `--traefik-file`: the editor's name is one of
  moi's routes.
- **Output that other tools read.** `moi firewall status --json` gains `in_charge` and `opened`;
  `moi doctor` gains the firewall's and SELinux's lines and a part for each feature (names, AdGuard
  Home, Homepage, Beszel, the tunnel); `moi init` on a configured server prints how each group stands
  (`--json`: `groups`, `open`); `moi audit` gains "What a cleanup would offer" and "What moi made";
  `moi config check --json` gains `adguard`; the sentence for a missing restic names its package.
- **`moi uninstall`** asks about everything moi made outside itself, where it used to leave all of it.

### New

- **`moi init <group>`** asks one group again by its name (`moi init beszel`), as typing it at the
  prompt does; **`moi doctor --fix`** does at once what loses nothing and needs no decision (what a
  part in use lacks, `moi.service`, `secrets.toml`'s mode, SELinux labels) and asks before the rest.
- **devbox 0.9.10** (its crates): `moi devbox doctor --fix` runs devbox's own fixes (what loses
  nothing at once, the rest after a question), and devbox's doctor checks that `~/dotfiles` in the VM
  is its repository's default branch as on GitHub. As before: `moi devbox up --cleanup on|off` sets devbox's cleanup after
  closed terminals, and `--host-shell` / `--no-host-shell` (with `--host-shell-key` and
  `--host-user`) the server's own shell through the gateway, which the Rex app reaches as
  `ssh host@<SSH host>`; without a flag each stays as it is. `moi` and `moi status` say when it is
  on, read from devbox's own file. Its keys and the gateway's key are backed up, the restore puts
  it back on, and the cleanup never offers the owner's Rex server or devbox's block in
  `authorized_keys`. devbox's new health sentences reach the screen as `devbox: …`, unchanged.
- **`moi`** alone, and at login after a yes, shows the server on one screen: problems first, vitals
  with their last day, disks, services, what happened lately and what waits for you.
- **`moi init` asks for everything**, in groups, and every question has a flag for scripts: the
  shared Docker network, backups, Uptime Kuma (installed where none runs), where alerts go (email,
  phone or both, each tested at once) with the watchdog and a status page, Homepage, AdGuard Home,
  the names at home and a public domain, Beszel, the screen at login and a weekly cleanup.
- **Names for every app** (`moi route`): one at home for each container with a web page, written into
  Traefik or Nginx Proxy Manager and answered by AdGuard Home, and public names after a yes, behind
  Cloudflare Access. `moi route test` follows a name to its container. A certificate from Let's
  Encrypt for the names answered at home (`moi certificate`).
- **AdGuard Home** used where it runs, or installed; how the devices of the house come to use it.
- **Homepage**, with a card for every name at home.
- **Beszel**: a hub used where it runs, or moi's own, the agent on the server and in the devbox.
- **Uptime Kuma** installed by moi where none runs; email and phone alerts, tested; a status page.
- **SSH from anywhere** (`moi ssh`) through moi's own Cloudflare tunnel and Access.
- **moi's own R2 buckets** for backups and shared context (`moi cloudflare r2`), with the one token.
- **Every supported system**: Debian, Ubuntu, Fedora, Rocky Linux, Arch and openSUSE, with
  firewalld or ufw used where they run and SELinux left on; `moi doctor` says what works here and
  installs what is missing after a yes. A rebuild may cross to another system.
- **The cleanup** (`moi clean`): what is left over and nobody's, removed after a full backup and a
  question, everything but data into an archive first.
- **devbox**: devbox-core 0.9, the router's port by UPnP, `code.<ending>` at home.
- A network card that hangs is reset.

### Better

- `moi restore` brings back the connector of moi's tunnel made for the public names alone, as `[ssh]`'s
  was: the unit came back without cloudflared and its secret, and the names led nowhere until the
  daemon's daily look.
- `moi uninstall` asks about moi's Cloudflare Tunnel and its connector where they were made for the
  public names alone: they were left behind, the connector restarting for ever.
- `moi restore` puts every SQLite database back in its place (Uptime Kuma's, Beszel's, any app's that
  keeps one, and moi's own record of what it made, without which the rebuilt server took its own
  names at home for somebody else's): the off-site backup held each as its consistent copy beside moi's state, which no
  restore took back, so a rebuilt server's apps started without their data.
- `moi restore` sets the screen at login up for the new machine and says again what only the owner
  can do at the router; `moi verify` holds moi's own pieces to what the daemon saw since the boot.
- The screen folds healthy lines of lesser weight past 35 lines; devbox's gateway is asked once a
  minute, not after every job.
- A disk without SMART is not a problem; a virtual machine that is asleep is not a missing mount.
- Brevo's and SMTP2GO's settings are asked for as their own pages name them.

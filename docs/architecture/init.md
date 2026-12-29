# Init

`moi init` is where everything is asked, the first time and every time after: nobody edits `moi.toml` to set moi up or to change it. `src/init/groups.rs` is the frame; `src/init/edit.rs` writes the answers; `src/init/keys.rs` is the table of where every key comes from.

**The groups and their order.** The questions come in groups, each a `Group` in `groups::GROUPS` with two functions of one shape: `look` says what is set and what is missing, `ask` asks and writes. A group fills in its own entry and touches no other. The order is "what everything else needs comes first":

| # | Group | Why here |
|---|---|---|
| 1 | the system | nothing before it; every other group needs to know which parts of moi work here (§ The system: the overview and the offer to install) |
| 2 | the server | what the machine shows (discovery, § Config) is what the other groups propose from |
| 3 | the shared network | the proxy and everything moi installs later join it (§ The shared network) |
| 4 | the public domain and the ending of names in the house | names need the network on which the proxy reaches what gets one (§ Routes: the ending, the domain and its wildcard record) |
| 5 | Cloudflare | its token is for the domain's zone |
| 6 | the off-site repository | Cloudflare's token makes the bucket |
| 7 | backups | need the server's paths, and end in the off-site repository |
| 8 | notifications and Uptime Kuma | the checks and backups before it are what gets monitors (§ Alerts: every question of the group) |
| 9 | AdGuard Home | needs the network, the ending of names, and monitors for what it installs |
| 10 | Homepage | its cards link to the names (§ Homepage cards: the question, what a yes installs, what a later no asks) |
| 11 | Beszel | needs the network, a name and a card |
| 12 | the screen at login | shows the service's facts, so it comes after the service runs |
| 13 | the cleanup | last: moi's own tools are proven; one question for each thing that is nobody's and still works (§ Cleanup) |

Groups 1 to 11 are asked before the first snapshot and before `moi.service` starts, so the daemon's first cycle runs with the configuration as the user left it; 12 and 13 need the service and come after it. On a first run the configuration discovery writes (§ Config, Discovery) is on disk before the first question, and every answer is an edit of it: a run that is interrupted leaves a configuration that loads.

- **How a run looks.** Each group that is asked is a step: a header `── 3 of 9 · Title ──` (`talk::step_header`), the group's own lines (what is set, and `to do:` for what is missing), its questions, each standing apart, and one closing line (`talk::step_done`): `✓ Title: what changed` or `· Title: nothing changed`. Only the steps of this run are counted. A later run starts with the parts table and then one short line for each group, `✓` when it is all set and `•` when something is to do, cut to the width of the terminal; `--verbose` prints every line of every group instead. A run that names its groups (`moi init domain`) shows only those groups' lines and, in the step of passwords and keys, only the ones those groups use, without the parts table: the whole picture is plain `moi init`'s. The long lines of a group are shown only when its step is entered, so the user reads what a group holds when it is asked about, not twenty lines before. *Why:* a first run asks about a dozen things; with each group a step with a number, the user knows how far they are, and the closing line says what the step did without scrolling back. The goldens under `tests/fixtures/expected/init-look/` hold a first and a second run at 40 and at 100 columns, without colour and with it.
- **Each group syncs before it is judged** (`groups::fresh`). The daemon's records can be old or missing (a daemon that was stopped, a first run), so a group the run enters does its own sync first, the daemon's work for it: AdGuard Home's rewrites (`house::sync`), Homepage's cards (`homepage::cards::keep`), Beszel's systems (`beszel::keep`), and says what it did. A standing that still rests on a daemon record says how old it is ("as moi saw it 2 hours ago").
- **Init ends with the daemon running** (`init::daemon`, `init::start_daemon`). The parts table says `works` or `stopped since 14:02` for moi's service, and what stopped means: nothing reports to Uptime Kuma and no backups run. A stopped daemon is started before the run's last steps and the change is recorded; one that is masked, or `--no-start`, is left stopped and said among what is left open. The screen and `moi status` show a stopped daemon as a problem with `sudo systemctl start moi`. *Why:* with a daemon that is stopped, every group can be fine while no monitor is fed.
- **An app moi installs** (Uptime Kuma, AdGuard Home, Homepage, Beszel's hub, Traefik) is a Compose project started through `compose::up`. When that fails and an image of the project is not on the server, the download is what failed, and it is tried again after 10 and after 30 seconds; what failed with every image there is said at once. *Why asked of Docker and not read from the error:* a registry fails in many words, and a missing image is one fact. *Why at all:* registries reset a connection now and then, and a first setup would end without one of its apps.
- **The cleanup says what it left** in one plain sentence at the end ("The cleanup: …"): a check that was not proven, so nothing was asked about (`moi clean` once `moi check` runs); or, where nobody was asked, that what is left over and nobody's goes with the daily cleanup and `moi clean` shows it. What still works and was not asked about is left open, with `moi doctor`.
- **Alerts that work stay** (`init/monitors.rs`). When the notifications moi's monitors use exist in Kuma, the first answer is to keep them, and Enter takes it. An empty answer to the email's or the phone's question is "not now" for that way: one line says so, the notification moi had for it stays where it was, and it is no failure (a failure is a test that did not arrive).
- **A later run** shows, group by group, what is set and what is missing, asks only the groups that miss something, and then asks once whether a group should be changed (its name: `server`, `network`, `domain`, `backup`, `monitors`, `beszel`, `login`, `cleanup`). A group that was not asked changes nothing; a "no" changes nothing. A configuration with no `moi.service` yet (written by hand, or brought back by a restore) gets its first snapshot and the service.
- **A group named on the command line** (`moi init domain`, `moi init r2 monitors`): the run sets up those groups and nothing else, and does not ask whether to change another. A named group that needs another first (`adguard` and `beszel` need the shared network: `Group::first`) gets that group as a step too, which asks only the one thing that is missing of it (the choice of the network, not the containers to connect), and says so. Groups still missing something are named at the end in one line with the command that sets them up: `still missing: r2, monitors: moi init` (`--json`: `still_missing`). *Why:* a run that names one group and goes on to others asks what the user did not ask for.
- **A no is remembered.** A container the user said no to connecting to the shared network is kept in moi's database (the `settings` key `init.not_connected`, read only by `groups::not_connected`), shown under what is set as `not connected: <name>, as you chose`, left out of what is missing, not connected by `--yes`, and asked about again only when the group `network` is named; a later yes takes it off the list.
- **Passwords and keys first** (`src/init/credentials.rs`). After the overview and before any group, step 1 lists every password and key moi keeps (the Cloudflare token, the R2 access keys, the Uptime Kuma, AdGuard Home and Beszel logins, the healthchecks.io ping address, the mail service's key), each with everything it is used for across moi, each use with its group (`[domain; also moi route add, moi ssh up]`), and its state: `✓` stored and tested good enough for this run, `!` what is wrong or missing, `·` not used or set up by a later step. The Cloudflare token is tested for what this run needs (`token::Scope`): `moi init <group>` for that group's permissions only, `moi init` for every group it sets up or keeps using (public names in a domain, backups that go to R2 even when the group `r2` is not asked). What it lacks is put right here, once, before a group needs it: first the steps to edit the token moi has (named, exactly the missing permissions, "not Roll"), with Enter testing the stored value again for as long as the user likes (`skip` leaves it), then, instead, a new token from a link with only this run's permissions, named `moi (<server>): <group>` or `moi (<server>)` for all. Every secret `moi.toml` refers to that is not stored is asked for here too. What is left out is said at once with the groups it leaves open, and again under `left open:`. The Kuma login and the ping address are tried; the AdGuard Home and Beszel logins are tried when their step signs in, and the R2 keys by every night's backup. *Why:* a token whose missing permissions come up one group at a time is edited more than once, and one found too late has the night's backup refused.
- **`--yes`** asks nothing and takes every question's default: the one network the proxy and the apps share, a network named `moi` where there is none, the containers that are off it connected. What has no default that is right on any server stays open and is said at the end under `left open:` with the command that goes on: where backups go (`--backup-dir DIR`), which of several networks (`--network NAME`), a login for Uptime Kuma, the screen at login (`--login-screen`: what the user sees at every login changes only after their own yes). *A question about removing something moi did not make is never answered by `--yes`:* what is nobody's and still works is only counted and left open, for `moi doctor` at a terminal to ask about.
- **Without a terminal** (and without `--yes`) nothing is asked and nothing is changed: the standing is printed and everything missing is `left open:`. `--json` is the same, with the groups' standing and the open points in the document.
- **Secrets** are asked without echo, tried where a trial is possible, and stored in `secrets.toml` with a `secret:NAME` reference in `moi.toml` (§ Config, "A secret is asked for by the command that needs it"). A secret has no default, so `--yes` leaves it open.

**Changing a setting.** `init::edit` changes `moi.toml` as text: `set` replaces a value where it stands, turns a commented proposal of the key into the live line, or adds the key after the section's last one (a new section goes to the end of the file); `append` adds one entry to a list and keeps the comments in it; `uncomment` switches a proposed section on. Everything else in the file stays byte for byte, comments included. `edit::write` loads the result before it keeps it and puts the old text back when it no longer loads. *Why text and not a parsed document written back:* the file `init` writes is half comments (what each probe is, why a chain is not managed), and they are the user's documentation.

**Where each key comes from.** Every key of `moi.toml` is in `init::keys::KEYS` with its source: *found* (discovery reads it off the machine), *asked* (a group asks), *a command* (the command that needs it sets it), *default* (right on any server; changed only to tune), or *no question yet*. `tests/suite/init_asks.rs` asks the schema for every key it accepts and fails when one is missing from the table, when the table names a key the schema does not have, and when the table below is not the one the code prints.

"No question yet" is the honest remainder of "nobody edits a file": lists that are empty by default and that only an owner with something of their own fills (custom checks, own heal rules, `boot.reach` probes, extra paths to capture). They work without being set; a question for each belongs to the step that owns the area.

<!-- keys:begin -->
| Table | Keys | Where from | |
|---|---|---|---|
| `adguard` | `password` | asked (adguard) | made by moi for one it installs; of one that was there, asked for once, tried and kept as a secret |
| `adguard` | `username` | asked (adguard) | tried with the password |
| `audit.placement` | `bulk` | default | names that mean bulk data |
| `audit.placement` | `hot` | default | names that mean data in constant use |
| `updates` | `moi` | `moi update --auto` | on by itself |
| `updates` | `time`, `major` | default |  |
| `updates` | `watch` | `moi updates watch` |  |
| `archive` | `keep`, `max_size` | default |  |
| `backup` | `databases` | default | `auto`: every database container |
| `backup` | `drill`, `exclude`, `keep_local`, `max_local`, `schedule` | default |  |
| `backup` | `enabled` | asked (backup) | on with the section |
| `backup` | `local_dir` | asked (backup) | proposed: a removable disk, else a data disk |
| `backup.offsite` | `check_subset`, `max_repo`, `min_interval`, `pack_size`, `prune_on`, `tag` | default |  |
| `backup.offsite` | `enabled`, `env`, `password`, `repository` | asked (r2) | the off-site repository |
| `backup.offsite.keep` | `daily`, `monthly`, `weekly` | default |  |
| `backup.offsite` | `previous` | `moi cloudflare r2` | what the section said while it named a bucket moi did not make, kept until that bucket is decided about |
| `backup.offsite.r2_guard` | `enabled` | asked (r2) | the off-site repository |
| `backup.offsite.r2_guard` | `max_class_a`, `max_class_b`, `max_storage` | default |  |
| `backup` | `paths` | asked (backup) | proposed: the compose projects and what containers keep outside them |
| `backup` | `require_mount` | asked (backup) | the mount `local_dir` is on, where that is not `/` |
| `backup` | `special_users` | nothing by default; no question yet | a database image whose dump user moi cannot read off the container |
| `backup` | `volumes` | default | `auto`: every named volume that is neither a database's nor fungible |
| `beszel` | `container` | asked (beszel) | the hub's container: one that runs, or the one moi installs |
| `beszel` | `email` | asked (beszel) | moi's login in the hub |
| `beszel` | `enabled` | asked (beszel) | would you like Beszel |
| `beszel` | `password` | asked (beszel) | made by moi for a new hub, else asked for; tried and kept as a secret |
| `boot` | `compose_up` | found on the machine (server) | the compose projects that run |
| `boot` | `leave` | nothing by default; no question yet | the stacks you took off what moi brings up (`moi boot remove`) |
| `boot.reach[]` | `host`, `image`, `name`, `network`, `port` | nothing by default; no question yet | a probe from inside a network |
| `boot` | `verify_after` | default |  |
| `boot` | `verify_monitor` | nothing by default; no question yet | a monitor of the user's own for the check after a boot |
| `boot` | `wait_for_mounts` | found on the machine (server) | the mounts those projects bind from |
| `capture` | `compose_search`, `etc_exclude`, `home_files`, `max_file`, `prune_dirs`, `script_dirs`, `tree_depth` | default |  |
| `capture` | `data_roots` | found on the machine (server) |  |
| `capture` | `extra` | nothing by default; no question yet | a file outside `/etc` to keep in the history |
| `checks.custom[]` | `enabled`, `interval`, `monitor`, `name`, `run`, `timeout` | nothing by default; no question yet | a check of the user's own |
| `checks` | `default_interval` | default |  |
| `checks.edge` | `also` | nothing by default; no question yet | a public address no router names |
| `checks.edge` | `enabled` | found on the machine (server) | on where Traefik has public routers |
| `checks.edge` | `entrypoints`, `ok_status`, `proxy_error_window`, `public_retry_after` | default |  |
| `checks.edge` | `exclude` | nothing by default; no question yet | a public name that is not to be asked |
| `checks.edge` | `firewall_required` | nothing by default; no question yet | a rule that must be in `DOCKER-USER` |
| `checks.edge` | `lan_hosts` | nothing by default; no question yet | a name the proxy answers for on the LAN only |
| `checks.edge` | `monitor` | nothing by default; no question yet | a monitor of its own for the sites |
| `checks.edge` | `paths` | nothing by default; no question yet | another path than `/` for a site |
| `checks.edge` | `proxy_container` | found on the machine (server) |  |
| `checks.edge` | `public_urls` | found on the machine (server) | `traefik`: read from its routers |
| `checks.resources` | `cpu_limit`, `cpu_sustain_runs`, `interval`, `mem_limit`, `oom_window`, `sustain_runs`, `swap_limit`, `temp_limit`, `timeout` | default |  |
| `checks.resources` | `enabled` | found on the machine (server) | on with the section, always written |
| `checks.services` | `enabled` | found on the machine (server) | on where Docker runs |
| `checks.services.exec[]` | `cmd`, `container`, `expect`, `name` | found on the machine (server) | the probes of what runs here |
| `checks.services.http[]` | `api_key` | nothing by default; no question yet | a key an app wants before it says how it is |
| `checks.services.http[]` | `host`, `name`, `path`, `target` | found on the machine (server) | the probes of what runs here |
| `checks.services.http[]` | `trouble` | nothing by default; no question yet | what an app's answer says when it is not well |
| `checks.services` | `ignore` | nothing by default; no question yet | a container that may be stopped |
| `checks.services` | `interval` | default |  |
| `checks.services` | `network` | default | the first network a container shares |
| `checks.services` | `timeout` | default | 4 minutes where a rule waits for a container |
| `checks.storage` | `allowed_bad_sectors`, `disk_limit`, `inode_limit`, `interval`, `kernel_error_window`, `nvme_wear_limit`, `smart_max_asleep`, `timeout` | default |  |
| `checks.storage.disks[]` | `device`, `type` | found on the machine (server) |  |
| `checks.storage.disks[]` | `temp_max` | found on the machine (server) | by the kind of disk |
| `checks.storage` | `enabled` | found on the machine (server) | on with the section, always written |
| `checks.storage` | `mounts` | found on the machine (server) |  |
| `checks.storage.self_test` | `long`, `short` | default |  |
| `checks.storage` | `writable` | found on the machine (server) | the removable disks |
| `cloudflare` | `api_token` | `moi ssh up`, `moi devbox up` | asked for, tried and kept as a secret |
| `cloudflare` | `domain` | asked (domain) | the domain public names are made in; `moi ssh up` sets it too |
| `context` | `claude_pointer` | default |  |
| `context` | `copies` | nothing by default; no question yet | a copy of CONTEXT.md another user can read |
| `context.share` | `access_key_id`, `endpoint`, `secret_access_key` | `moi context share` | asked for, tried and kept as a secret |
| `context.share` | `bucket`, `default_ttl`, `max_ttl`, `notify`, `region` | default |  |
| `context.share` | `enabled` | `moi context share` | on with the section |
| `data` | `fungible` | found on the machine (server) | what looks like media or downloads |
| `data` | `fungible_reason` | found on the machine (server) | devbox's VM |
| `devbox` | `dns` | default |  |
| `devbox` | `enabled` | found on the machine (server) | `auto`: on where devbox is set up, which `moi devbox up` does |
| `firewall` | `chains` | found on the machine (server) | the chains that hold rules of the user's |
| `firewall` | `manage` | found on the machine (server) | on where they do |
| `firewall` | `rules_v4`, `rules_v6` | default |  |
| `heal[].action` | `compose_up`, `network_connect`, `run` | nothing by default; no question yet | a rule of another kind |
| `heal[].action` | `reset_network`, `restart`, `then_restart`, `wait_healthy` | found on the machine (server) | the rules init writes: a stack in a container's network, a network card that hangs |
| `heal[]` | `check`, `report`, `report_cooldown`, `report_failed`, `report_stdout` | nothing by default; no question yet | a rule of another kind |
| `heal[]` | `cooldown`, `name` | found on the machine (server) | the rules init writes: a stack in a container's network, a network card that hangs |
| `heal[]` | `tell` | nothing by default; no question yet | read and without effect: only a repair that does not fix it is an alert |
| `heal[].when` | `docker_event`, `path_changed` | nothing by default; no question yet | a rule of another kind |
| `heal[].when` | `failing`, `network_hang` | found on the machine (server) | the rules init writes: a stack in a container's network, a network card that hangs |
| `homepage` | `enabled` | asked (homepage) | whether moi keeps a card in Homepage for every name at home |
| `app` | `enabled` | asked (app) | the app, at a public name of its own |
| `app` | `hostname` | asked (app) | its public name: server.<cloudflare.domain>, or what you type |
| `app` | `listen` | default | it listens on this machine only, behind moi's tunnel |
| `app` | `pages` | asked (app) | the whole server, or only what the connector needs |
| `app` | `signed_in` | default | 30 days: a device not used for that long signs in again |
| `app` | `terminal_lock` | default | 15 minutes away, and Terminal asks for the passkey again |
| `app` | `demo` | default | off: every page on an invented server, at `/demo`, for whoever can reach moi's address |
| `mcp` | `approval_ttl` | default | an hour: then an approval nobody answered runs out |
| `mcp` | `enabled` | asked (mcp) | the connector for Claude and ChatGPT |
| `mcp.grant_days` | `exec`, `plan`, `read`, `write` | default |  |
| `mcp` | `plan_ttl` | default | 15 minutes: then a plan is made again |
| `mcp` | `windows` | default | 1, 4 and 12 hours |
| `monitors.healthchecks` | `expect_watchdog` | asked (monitors) | on with a watchdog, moi's or one that is there |
| `monitors.healthchecks` | `ping_url` | asked (monitors) | hidden, tried, kept as a secret; asked only when none works; Enter: no watchdog, or the stored one stays |
| `monitors.kuma` | `container` | found on the machine (monitors) | the Kuma container, asked for its address each time; moi's own when it installed one |
| `monitors.kuma` | `enabled` | found on the machine (monitors) | on where Uptime Kuma runs |
| `monitors.kuma` | `freshness` | default |  |
| `monitors.kuma` | `group` | default | no group |
| `monitors.kuma` | `notifications` | asked (monitors) | email, phone, both or ones Kuma has; not now: nobody is told |
| `monitors.kuma` | `password` | asked (monitors) | hidden, tried, kept as a secret; `moi monitors sync` asks too |
| `monitors.kuma` | `push_base` | default | Kuma's own address |
| `monitors.kuma` | `url` | found on the machine (monitors) | a Kuma whose address stays (a published port, another machine) |
| `monitors.kuma` | `username` | asked (monitors) | tried with the password |
| `network` | `connect` | asked (network) | the containers with a web page the user said belong on it |
| `network` | `shared` | asked (network) | proposed: the bridge network the proxy and most web pages share |
| `restore` | `etc_paths` | `moi audit` | a file in `/etc` to put back that moi would not |
| `restore` | `restore_modified_conffiles` | default |  |
| `routes` | `ending` | asked (domain) | what names on the home network end in |
| `routes` | `npm_password` | `moi route` | asked for, tried and kept as a secret |
| `routes` | `npm_user` | `moi route` | the user of Nginx Proxy Manager moi logs in as |
| `server` | `name` | found on the machine (server) | the host name |
| `server` | `timezone` | default | the machine's own |
| `ssh` | `alias`, `hostname`, `user` | `moi ssh up` |  |
| `ssh` | `enabled` | `moi ssh up` | on with the section |
| `ssh` | `keys_only` | default |  |
| `state` | `dir` | default |  |
| `state` | `history_keep` | default | everything is kept |
<!-- keys:end -->

**A dry run on a set-up server takes the real run's path**: the groups as the real run shows them and which a run would ask about (`--json`: `groups`, `would_ask`), never a whole new `moi.toml`, which is shown only where there is none. **What is still missing** names each group, the command that asks it and what it misses, one to a line. A no that is remembered (the shared network's containers, the audit's files) is a change in `moi log`, and its undo is a command, never an edit of a file.

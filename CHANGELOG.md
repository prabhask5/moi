# Changelog

What changed in each release of moi, as the owner of a server sees it. Breaking changes come first:
whatever another tool or a script reads from moi, and settings that moi no longer takes.

## 0.9.18

Fixes from the eighth pass over a real server, on devbox-core 0.9.20.

### Breaking

- **The backup's monitor is no longer down because old local backups add up to more than
  `backup.max_local`.** The oldest go instead, and the run succeeds. It is down only when the
  backup just made is larger than the limit by itself, and the message then reads
  `ERROR: backups exceed {limit}: this one alone is {size}; the biggest in it: …` where it read
  `ERROR: backups exceed {limit}`.
- **`moi backup --dry-run --json` has `biggest` in `plan`**: the five biggest files and
  directories directly under the paths of the backup, each `{path, bytes}`. Nothing else of it
  changed.

### Fixed

- **Past `backup.max_local` the oldest local backups are removed, and the night's backup goes on
  off-site.** Never the one just made, and with an off-site copy never one newer than what that
  copy holds; each removal is a change. `moi backup --dry-run` names the biggest things in the
  backup. A copy `moi pull` brought into the state directory is in no backup: the backups hold it
  already.
- **A lock or a log file that a cron job, a unit or a script mentions is never recorded**, and
  one an earlier version recorded leaves the history without an entry of its own.
- **Replacing an app of yours with moi's own leaves nothing pointing at the container that
  went.** The old container goes first, so moi's own takes its name (`beszel`, `uptime-kuma`,
  `homepage`) and the name at home, the public name, the card, the monitor and the health probe
  go on working. Where the names differ, the probes in `moi.toml`, moi's names and their routes
  are led to moi's own, each as a change; a public name keeps its DNS record and its sign-in. The
  services check does not report the container as failing while it is being replaced, and a probe
  of a container moi removed is taken out instead of failing from then on.
- **The other containers of the old app go with it.** The question names every container of its
  Compose project (for Beszel, its agents on this server too); a yes stops and removes them, and
  the project leaves `boot.compose_up`. Data stays where it is.
- **The block `moi devbox ssh connect` prints says `ok` when the devbox is asleep**, instead of
  waiting on a login that would be held until it wakes (devbox-core 0.9.20).
- **A card of yours in Homepage that shows another container than its name opens is asked about
  also where Homepage reaches no address of the app.** A yes sets the service's name where
  Homepage's `docker.yaml` asks the swarm, and otherwise takes the card's `container:` line off.

## 0.9.17

Fixes from the seventh pass over a real server, on devbox-core 0.9.19.

### Breaking

- **Uptime Kuma tells once when a monitor goes down and once when it is back, whatever its
  version.** Every monitor of moi's has `resendInterval` 0; on Uptime Kuma 2 the three checks of
  several things no longer tell again while they stay down. `moi monitors sync` puts monitors that
  had it otherwise right, as a change.
- **`moi doctor --json` has no `tells_again` in `kuma`.** With it went the question whether an
  Uptime Kuma 1 is moved to 2: moi works with either and moves none.
- **moi's own Beszel hub and moi's own Uptime Kuma publish their port on the server itself**
  (`127.0.0.1:8090`, `127.0.0.1:3001`, or the first port after it that is free). One moi installed
  before gets the two lines in its compose file and is made again from it once, said as a change.
  Beszel's agent dials that port, so its service is no longer rewritten and restarted after every
  boot. `[monitors.kuma] container` is then reached at the port, not at the container's address.
- **The two questions about a Beszel hub without a socket folder are gone** ("Install a hub of
  moi's own beside it instead?", "Remove the old hub's container?"): the one question below is in
  their place. `--beszel-own-hub` now also installs moi's own beside a hub that fits.

### New

- **An app of yours that does not fit moi gets one question: replace it with moi's own?** For
  Beszel's hub, Uptime Kuma, Homepage and AdGuard Home, at a terminal in `moi init <group>` and
  `moi doctor --fix`. It says what does not fit and what that costs, what moi makes again in its
  own and what cannot be moved. A yes installs moi's own and stops and removes the old container;
  its data stays where it is. A no is remembered, and moi works with what the app has. Without a
  terminal, and with `--yes`, nothing is replaced: moi's screen names the command. What "fits"
  means for each app is in ARCHITECTURE.md § An app that was there. New flags: `--kuma-own`,
  `--homepage-own`, `--adguard-own`.
- **`moi --json` has `started`** in its facts: when moi's service started, where it runs.
- **The screen says when devbox's update report goes to an address Uptime Kuma no longer has**, and
  names `moi devbox up`.

### Fixed

- **moi no longer calls its own reports "reports moi did not send".** Two reports at once could
  lose one from moi's record of what it sent; each is now a row of its own.
- **Right after a boot the screen says that moi is taking its first look**, not that its service is
  not doing its work; `moi verify` says of moi's own pieces that they were not looked at yet.
- **A card of yours in Homepage for a swarm service its route reaches by name is asked about**, as
  for any other card that shows another container than its name opens.
- **A file that changed by itself before moi counted such changes is counted from the history**,
  and leaves it after three in a row as any other; a lock file is never recorded.

## 0.9.16

Fixes from the sixth pass over a real server, on devbox-core 0.9.18.

### Breaking

- **`moi config check --json` has `archive` (`keep`, `max_size`) where it had `clean`** (`schedule`,
  `weekly`), and the printed configuration has `[archive]` in place of `[clean]`.
- **The services check's note on names with their own monitor is worded anew** (6D). Up: `…; 6 have
  a monitor of their own` (it was `; 6 with a monitor of their own`); for one, `1 has a monitor of
  its own`. Down, the note is a sentence after what fails, `Failing: traefik-lan:dokploy.home (HTTP
  502). 6 have a monitor of their own.`, where it was `…(HTTP 502) ; 6 with a monitor of their own`;
  the paused names of `public_urls = "traefik"` are in that sentence too. A down message without a
  note is as it was.
- **The command `moi ssh connect` prints asks ssh whether it still reads `~/.ssh/config`** (6I): eight
  lines more in it (a copy of the file, `ssh -G <alias>`, and the file put back with ssh's own words
  when ssh refuses it). The `Host` block itself is as it was.
- **The weekly cleanup is gone: `moi init --weekly-clean`, `[clean] weekly` and `[clean] schedule`.**
  The flag is no longer taken. The two settings are retired: a file that has them still loads and is
  told that the cleanup runs every day, and `moi doctor --fix` or the daemon takes them out. The job
  `clean` is no longer in `moi status`.
- **`moi clean` lists and asks differently.** The list has three headings, by how a thing goes
  (`Goes with the daily cleanup, into moi's archive first`, `Holds data: goes with the daily cleanup
  once an off-site backup holds it`, `Still works: moi asks once whether it goes, at a terminal`),
  no numbers and no `[x]` marks. At a terminal it asks one yes or no, `Remove them now?`, where it
  took `y` or numbers to mark, and no name of a group is typed for data. In `--json` each item of
  `leftovers.items` has `goes` (`daily`, `after-backup`, `asked`), and `leftovers` has `kept_gone`.
  Without a terminal the last line is another.
- **`moi audit` prints gaps only, and its last line changed.** There are no `review` lines. The last
  line is `N gaps, each with the command that closes it — everything looked at is in the full report:
  <path>` (`1 gap, with the command that closes it`, `no gaps`), where it was `N gap(s), M to review —
  full report: <path>`. In `--json` no finding has the level `review`: each is now `gap`, `ok` or
  `info`. The text of many lines changed, because a gap now ends with its command: a directory
  outside the backup reads `` `<path>` (<size>) is not in the backup: `moi data keep <path>` keeps it
  in the backup, `moi data fungible <path>` says it is data that can be had again ``, one line for
  each where there was one count for the section; a container without a restart policy, a disabled
  service, Docker not enabled, what a container wrote inside itself, the custom files in `/etc`, a
  check whose monitor is not made yet (one line for all of them) and devbox's paths each name theirs.
  The section "What a cleanup would offer" is "What the cleanup removes". `audit.md`'s first lines
  say the new marks.
- **Some audit lines that were gaps are no gaps any more**, so `moi audit` may exit 0 where it exited
  1, and the screen's count is lower: a database or configuration directory on an HDD, and a script
  that pushes with a token no monitor has are lines of the full report without a mark, since no one
  command of moi's closes them. In the other direction, "no
  key may log in yet" (`moi ssh connect`), `/var/lib/incus` neither backed up nor declared, and a
  check whose monitor is not made yet (`moi monitors sync`) were `review` and are gaps.
- **A word that must be typed is shown in quotes in its prompt**: `Type "delete" to remove them`,
  `Type "yes" to apply them:`, `Type "FORMAT /dev/sdb" to format it:`, `Type the server's name,
  "atlas", to delete them, or Enter to keep them:`, and the same for an app's or a bucket's name in
  `moi uninstall`, the old bucket in `moi cloudflare r2` and the hostname in `moi ssh down`. Whatever
  answers these prompts for you still types the word without the quotes.
- **The attention list of `CONTEXT.md` keeps up to 340 characters of an audit gap**, where it cut at
  180, so that the command at the end of the line is there.

### New

- **The cleanup runs by itself, every day.** After the night's backup succeeded, the daemon's daily
  job removes what is left over and nobody's. What cannot work any more or is only cache (cron jobs,
  timers and units whose script, path, container, unit or user is gone, with the scripts only they
  start; firewall tools where moi runs the firewall; unused images and networks, the build cache,
  finished task containers; packages nothing needs; big logs and a journal without a limit; copies
  left in `/etc` that nothing reads) goes at once, into moi's archive first where there is something
  to keep. Nothing is asked. Where the last backup failed or is older than a day, the cleanup does
  not run, and the screen says "the cleanup did not run: …; it runs after the next backup that
  succeeds".
- **What holds data goes once an off-site backup holds it.** A stopped container, a volume nothing
  mounts, a VM that is not devbox's, a directory nothing owns: the cleanup hands it to the next
  off-site upload (a container and a VM as an export beside moi's state), as long as it fits under
  nine tenths of `backup.offsite.max_repo`, and the first cleanup after an upload that held it
  removes it. Its undo is one `moi undo <code>`, which restores it from that backup and makes the
  volume, the container or the VM again. Without an off-site backup it stays, and `moi clean` says
  why.
- **What still works is asked about once.** A cron job, a timer or a service that somebody wrote and
  that still runs, a unit that starts containers, an image only built here: `moi doctor`, `moi init`
  and `moi clean` at a terminal ask "Remove it?" the first time it is found. A yes removes it, into
  the archive first; a no keeps it as yours for good. Without a terminal it stays, and the screen
  says "N left over, nobody's, that still work: say whether each stays with `moi doctor`".
- **`moi keep <path|unit|container>`** keeps something left over as yours, so the cleanup leaves it;
  `moi keep --list` shows what you kept. What you put back with the undo of a removal is kept the
  same way, so the next cleanup does not take it again. For a container that runs, `moi keep <name>`
  says that what it wrote inside itself is made again by its image, which closes that gap of the
  audit.
- **`moi data`** lists the paths declared data that can be had again, each with its reason and its
  size. `moi data fungible <path> [--why REASON]` declares one, `moi data keep <path>` puts a
  directory into the backup, `moi data forget <path>` takes either back: each a change with its undo,
  and none an edit of `moi.toml`. `moi init` writes a reason for every path it declares
  (`[data.fungible_reason]`).
- **The archive clears itself.** At the daily job, what was kept more than `archive.keep` ago (14
  days) goes, then the oldest first while the archive holds more than `archive.max_size` (5 GiB).
  Each is a change in `moi log` that names the undo that stops working. `moi archive clean` is as it
  was.
- **The secrets nothing uses go with the daily cleanup**, their values kept in the archive in a file
  only root reads, each undone by `moi secret set NAME --from-file FILE`. One you set again stays.
  `moi doctor` no longer asks about each.
- **How the cleanup tells.** One line under "lately" on the screen, "cleaned up: 4 things, 1.2 GB;
  `moi log clean` lists them"; each removal a change in `moi log` with its undo. The daily job fails,
  and so alerts, only when the cleanup itself could not remove something.
- **`moi clean` does now what the daily cleanup would do**, after one yes. It takes a backup only
  where something that would go is data the last off-site backup does not hold, and else says "No
  backup was needed: the backup of 03:10 holds everything removed here."
- **`moi audit` asks one question about each directory outside the backup, whatever its size**:
  leave it, keep it in the backup, data that can be had again, or, under 200 MB, remove it now with
  a copy in moi's archive. It asked two yes-or-no questions, and only from 200 MB.

### Fixed

- With devbox-core 0.9.18, `moi devbox` says what devbox now says: `moi devbox doctor` has one more
  check, "The VM runs the devbox this host runs" (`vm-devbox` in `--json`).
- **An Uptime Kuma 1.x is said to tell once, and is offered the move to Uptime Kuma 2** (6E). Kuma
  1.23 never repeats the alert of a monitor moi reports to, whatever its resend is; Kuma 2 does.
  `moi doctor` names the version and what its alerts can do; `moi doctor --fix` and `moi init
  monitors` offer the move at a terminal: a full backup, Kuma's data and compose file copied into
  moi's archive, the pinned 2.x image, the wait for Kuma's one-way migration, a check that every
  monitor and notification is there, and one `moi undo <code>` that puts all of it back.
- **A Kuma 2 that was just started or busy no longer leaves moi's first question unanswered** (6E):
  moi waits until Kuma has greeted it.
- **A file an app rewrites by itself no longer fills the history** (6C). A captured file that changed
  in 3 snapshots in a row, alone and with no command in between, or alone 3 times in 7 days with no
  command in the hour before (what an app rewrites once a day), is kept outside the history from the
  next change on: no entry, no "lately" line, no state bundle uploaded for it. The backup holds it as
  before. Taking a file out is a change in `moi log`, with why and its undo, `moi audit --forget
  <path>`, and the audit names it. From then on it is in no entry, alone or with anything else; only
  a command whose change names the file has it recorded once more. Nothing in `/etc/moi` or moi's state
  directory is ever taken out.
- **A devbox that sleeps and wakes is no change of the server** (6C). The snapshot leaves out whether
  Incus holds a machine's memory (`stateful:`), its card on the host (`tap…`), whether a bridge has
  anything plugged in, and the btrfs subvolumes seen through a running machine's own mount.
- **A boot no longer rewrites the service of Beszel's agent, and a change of it says what changed**
  (6W). Drives are named the same whatever order the kernel found the disks and mounts in; a hub that
  publishes its port is dialed on the server, not at its container's address; a hub that gives no
  token for a moment leaves the service as it is. A change names each setting, before and after
  (`HUB_URL=http://172.20.0.5:8090 → HUB_URL=http://172.20.0.7:8090; restarted with it`), where it
  said `running with other settings`.
- **One broken app is one alert** (6D). A container whose public name has its own monitor is that
  monitor's: its name at home no longer fails "Server Internal Services" as well.
- **A computer or phone can pair with devbox through Cloudflare Access** (6J). The editor's public
  name lets `/__devbox/pair/*` through without the sign-in, as it does `/__devbox/health`: the page
  takes a one-time link that is good for ten minutes. On a server that has the name already, the
  daemon's daily look at Cloudflare opens it once, as a change in `moi log`; `moi route list` shows
  the path, and `moi route edit <name> --public none` closes it for good.
- **Your Homepage card for a swarm service's name is asked about** (6F): a card that opens such a
  name (Dokploy's) and shows another container was never compared. `moi init homepage` and `moi
  doctor --fix` ask once, and a yes makes its dot show whether the app answers (`siteMonitor`).
- **A monitor renamed twice in a row leaves no second copy inside Uptime Kuma 1.x** (6G), which
  alerted once more under the old name: such a Kuma keeps a copy of a push monitor that is changed
  within its interval of its last start, so moi waits that interval out first, and says so. Kuma 2
  keeps none and is not waited for.
- **Right after a boot everything says starting, until the start's limit** (6V): the screen's top
  line is "Starting after a reboot (2m 5s): 25 of 26 back; still starting: …", never "All is well"
  beside a ✗; sites, names, the DNS server, monitors, metrics and the tunnel are `?` with "starting
  after a reboot" until ten minutes after the start; `moi verify` shows what is not back as `?` and
  exits 0 until then, and `moi status` says the same line. `moi verify --json` gains `"starting"`
  (a count, and `true` on each such check), only while a boot settles.
- **The latest verification is the boot's verdict** (6B): a `moi verify` that passes, yours or the
  daemon's, replaces what an older boot left, and the "last boot" line says when it was judged. A
  daemon that starts later (after an update of moi) looks again by itself at what a boot left not
  back; a "came back with the reboot" an older release judged is judged again by the containers'
  start times.
- **`moi restore --dry-run` ends every phase with what it would change** (6H): one line, before →
  after, why and the undo, or "nothing to change". `data` names the backup's paths that are on this
  machine and written over, and says that restic keeps no `.pre-moi` copy of them; `dirs`, `ssh`,
  `moi`, `devbox`, `metrics` and `firewall` had no line either.
- **A stack you stopped stays stopped when the server reboots minutes later** (6U). Which stacks of
  `boot.compose_up` run is recorded three seconds after Docker says a container of theirs started
  or stopped, as the service starts, and with every snapshot, a command's included. Before, only the
  daemon's own snapshot recorded it, two quiet minutes after the last change. Nothing is recorded
  while the machine goes down or before a boot's stacks are brought up. `moi status` has the job
  `stacks`.
- **An audit gap that was answered is gone at once.** After an answer in `moi audit`, `moi keep` or a
  `moi data` command the audit runs again, so its report and the screen's "N gaps in `moi audit`" are
  right without waiting for the daily job, and a directory is named once where two sections named it.
- **The audit says what a container wrote inside itself**: "mostly under `/var/cache`", from what
  Docker says the container changed, with the mount point a volume would hold it at.
- **Fine things are no longer listed as something to decide.** Raw database files that a dump covers,
  swarm services and images that a deployer deploys and builds again are ✓. Bulk data on an SSD is
  said only from 1 GiB of real size, where the word in the path alone was enough.
- **Another answer than the word asked for is not a no.** Where a word must be typed, an answer that
  is not it is asked about once more, saying what was typed and what was asked for; Enter still
  keeps everything.
- **Every monitor moi deletes is copied into the archive first**, where only a kind moi no longer
  makes was.

## 0.9.15

Fixes from the fifth pass over a real server, on devbox-core 0.9.17: the last 0.9 before 1.0.0. It
takes out of `moi.toml` the settings 1.0.0 no longer reads.

### Breaking

- **A container that restarts again and again fails "Server Internal Services"** (5P). The services
  check names it, "dozzle (restarted 4 times since the last look)", and a Swarm service with failed
  tasks, "(2 tasks failed since the last look)". The resources check no longer counts restarts, and
  `checks.resources.container_restarts` is no longer used. What matches the services check's
  message by its text sees the new words. A heal rule does not fire on a restart alone.
- **Retired settings go** (5C). `moi doctor --fix`, and the daemon once a day, take out of `moi.toml`
  `monitors.kuma.containers`, `monitors.kuma.docker_host`, `routes.dokploy_api_key` and
  `checks.resources.container_restarts`, with the secret only `dokploy_api_key` named. Each is a
  change in `moi log`, the file as it was kept, and `moi undo <code>` puts it back. 1.0.0 will not
  load a file that has them.
- **Every push monitor is told down once and up again** (5R, 5S). Push monitors have no retries, and
  Kuma waits for them as long as their heartbeat interval, so a recovery is never the silent
  "pending → up". "Server Internal Services", "Server Resources" and "Server Storage" stand for many
  things, and Kuma tells you again every 30 minutes while they are down, so a second failure is not
  silent. The sync puts the retry interval and the resend right on monitors that exist.

### Fixed

- A Swarm task's name at home is keyed and listed by its service, so the daemon's routes job never
  takes moi's own route for somebody else's (5X, 5E).
- "Came back with the reboot" is said only of what was running before the boot and was started by
  it; with no record of before, nothing is said (5D).
- Apps' logs, rotated ones too, a deployer's working directories and an app's data in a folder of
  `/etc` it mounts read-write are left out of the snapshot, the watcher and the audit by one list
  (5L, 5G, 5Y). The backup keeps an app's data through `backup.paths`, and the audit counts it as
  restored. A disk's mount point, or a read-only mount, makes no container a deployer (5B).
- A Swarm service's working directory is what its spec says (its working-dir label, or the folders it
  mounts inside the deployer's), never a folder that only shares its name, such as a deployer's
  monitoring folder for it (5Y).
- Replacing a secret says what was there ("the old value (not shown)"), keeps it in moi's archive,
  and its undo puts it back from there (5N).
- `moi route remove`'s undo is the whole `moi route add` that makes the same name again, quoted for
  the shell (5U).
- A public name with a monitor of its own is left out of the services check's edge section, so it
  alerts once (5T).
- `moi clean` never offers the image moi's own probes use (5AB), nor folders the system made: a
  unit's `StateDirectory=`, tmpfiles, systemd's private folders, a package's own (5J). The screen
  and the audit count the same cleanup (5I).
- The rebuild's config phase puts back only the owner's files of `/etc`: a changed conffile, never a
  package's file as it was, nor another family's machinery; each group says why it stays (5AA).
- `moi ssh up --dry-run` plans nothing on a server where everything is set (5W).
- With devbox-core 0.9.17, `moi devbox` says what devbox now says: a sleep that is near or under
  way with its step ("warning: goes to sleep in 42s …", "saving its memory …; this can't be
  stopped"), what last kept the VM awake, `moi devbox sleep` answered within its deadline and never
  hanging, "sleeps at" and "in N min" from one deadline, a computer's block that keeps a Mac's key
  in its Keychain with an undo block, and `moi devbox doctor` saying only what it asked of a key
  ("the gateway takes this key …; a login … was not tried") (5AN–5AU).
- devbox's SSH ban of a stranger's address, a scanner's, is no problem: not a ✗ on the screen, not
  counted in "I need you". A ban of an address that could be yours stays one, with
  `moi devbox ssh unban <address>` (5AV).
- The restore rehearsal shows restic's time local, with its zone (5Z), and so do the VM's last
  sleep in CONTEXT.md and the history's changelog.
- The archive names `moi firewall restore <saving>` as a firewall saving's way back, and an undo
  that is a command (5F, 5AC).
- incus's own dnsmasq, for its bridge, is known, not a program to review (5H).
- A card of yours in Homepage that opens one of moi's names but names another container is asked
  about once; a yes sets that line, with the file kept (5O).
- `moi monitors rename --default` says the rename made the change, and moi's hints name a monitor,
  not its number (5Q).
- Every change says what was there before it, as read ("none: the zone had none"); and every undo,
  in the code and in docs/cli-text.md, is one moi command or says none.

## 0.9.14

No docker monitors, and no logic for one tool: what another tool deploys is judged by one general
rule.

### Breaking

- **moi makes no docker monitors.** "Server Internal Services" (the services check's push monitor)
  covers every container and every swarm service and names the failing ones. The next sync deletes
  the monitors moi made per container (`Docker: …`) and per swarm service, once each, as changes in
  `moi log` with their settings kept in the archive; **this takes them off the status page too**. A
  monitor you made yours (`moi monitors manual`) stays. `moi monitors list --json` has no
  `containers_left_out` any more, and the list says nothing of containers without a monitor.
- **`[monitors.kuma] containers` and `docker_host` are no longer used**: a file with them still loads,
  and `moi config check` says so. moi's own Uptime Kuma no longer mounts the Docker socket.
- **What another tool deploys is decided by one rule, not by a tool's name.** A deployer is a container
  or Swarm task that mounts the Docker socket and folders, and deploys something: a Compose project
  inside one of its folders is its, and every other Swarm service is its when it runs in the Swarm
  itself. moi leaves that to it (no name at home, no card, no network, no cleanup, no storage
  placement); the reason names the deployer found. A deployer itself is an app like any other (its
  name at home and its card), and so is a Swarm service where no deployer runs in the Swarm. A name
  you gave an app yourself stays, and every database is still dumped.
- **Folders a deployer writes again on a redeploy, and every app's logs folders, are fungible**: left
  out of the backup and the snapshot, never a gap. `capture.etc_exclude` no longer lists
  `/etc/dokploy/…` by default. A file a container writes again each time it starts is named in the
  audit once it was seen after two boots.
- **moi takes no domain off another tool.** `moi route add` on a name another tool's route answers
  says which, and shows the steps to free it or to choose another name; it goes on once the name is
  free. `[routes] dokploy_api_key` still loads, is said to be no longer used, and its secret shows as
  unused (`moi doctor` offers to remove it); an old undo code that gave a domain back says it can no
  longer be run.

## 0.9.13

Fixes from the fourth pass over a real server, on devbox-core 0.9.15. Every time a person reads is
local with the zone's name, no command moi prints has a value to fill in, what the owner stops is not
a failure, and what nobody uses is asked about once.

### Breaking

- **Times a person reads are local with the zone's name** (`12:00 EST`) in `moi status`, the screen,
  `moi log`, the checks' messages, `moi audit`, `moi clean`, `moi context share`, the route lists and
  devbox's lines. UTC is left only in `--json` and the machine's logs.
- **A swarm service moi watches is a push monitor** fed by the services check from its tasks, so a
  task renamed by a boot or an update is no 404; moi's monitor of another type is changed in place,
  with its name and history.
- **A container stopped cleanly is no failure**: its last health result no longer counts, and a public
  name's monitor is paused with it.
- **After a boot, for up to ten minutes, what is not back yet is starting, not down**: checks push
  up with "starting after a reboot", the screen shows ○, and the boot's verification alerts once.
- **`moi doctor`'s parts table says a working part's problems** ("works, 1 problem: …").
- **`moi ssh status --json`** adds `other_names` (another name of the account, not moi's).
- **`moi boot remove` asks** whether the restart policy becomes `no` and whether to stop the stack,
  where it did both.

### New

- `moi archive [clean [--older-than 14d] [--dry-run]]`, and `moi devbox archive`: what was kept
  before something was removed or replaced, and emptying it after `delete` is typed.
- `moi doctor` and `moi init` ask, once each, about every thing left over that nobody uses and
  every secret nothing uses: archived first, each a change with its undo; a no is remembered.
- `moi audit` asks about each large directory outside the backup: keep it, or declare it data that
  can be had again; `--forget` takes either back.
- `moi doctor --fix` asks itself whether to set the links bucket of `moi context share` up again.
- `moi ssh connect` ends with the undo to paste on the computer.
- `moi monitors rename`, `manual` and `managed` find a monitor by moi's own name too.
- Where moi's firewall does not own INPUT, `moi firewall open`, `moi devbox up` and `moi doctor --fix`
  show the rules INPUT has and ask whether moi's firewall may own it, with those rules; a yes applies
  as any firewall change does (rolled back over SSH unless confirmed), and its undo is `moi undo`.
- `moi init beszel`, without the login at hand, offers to make a superuser of the hub's database:
  the address, and a password typed hidden twice, never shown or kept.
- `moi ssh up --user`, `--no-browser` / `--browser`, `--passwords` / `--keys-only` choose what `[ssh]`
  holds; moi writes them into its block.
- Sharing CONTEXT.md, the devbox integration and moi's own firewall, switched off, are asked about
  where a command needs them, and a yes switches them on as a change with its undo.

### Fixed

- Routes to a swarm service stay while a task of it runs; Dokploy's apps are Dokploy's also where
  their networks are ids, and `moi doctor` asks once whether moi's route takes a name's place.
- A yes to setting the links bucket up again does it, and shares.
- A question that waits for the owner is no failure of the routes job.
- `moi clean` goes on when an item is gone before the yes, and says so.
- No message sends the owner to run `sudo` for what moi does.
- A name the owner gave a monitor goes with the monitor.
- A public name behind the sign-in without a health path says its push monitor; after a route
  change moi reads Kuma with its login where Kuma's file cannot be read.
- A container removed while stopped has its monitors looked at within seconds.
- `moi log` shows devbox's own changes with `moi devbox …` commands.
- Restore names what each phase replaces, writes its way back as it goes, and names the phases
  that warned; the distribution's own package sets are the system's.
- The devbox line follows asleep or awake; device names are quoted.
- An undo that puts back several things at once is kept and works (it was never stored); a file
  changed twice in a second keeps both copies, and its undo puts back the right one.
- No message names a setting to edit in moi.toml, or a value to fill in between `<` and `>`.
- Homepage counts the cards of moi's.

## 0.9.12

Fixes from the third pass over a real server, on the way to 1.0.0. moi leaves Dokploy's apps to
Dokploy, keeps a stack the owner stopped stopped, and every change it makes names a moi command as
its undo.

### Breaking

- **`moi log` times say their zone**: `2026-11-26 17:00 UTC`, or `2026-11-26 12:00 (17:00 UTC)`
  where the server keeps another zone. An update of moi or devbox has a line of its own above its change.
- **The apps Dokploy deploys get no name at home, no card and no monitor**; moi's earlier ones go
  as changes. Dokploy itself (its UI, Postgres, Redis, Traefik) is still watched. `moi route list`,
  the audit and `moi monitors list` say they are left to Dokploy.
- **`moi firewall apply` with nothing to change applies nothing**, and its change lists the rules
  that differ; its undo is `moi firewall restore <saving>`.
- **`moi context share` errors** say S3's code and message once, then what a 401, 403 or 404 means
  for which key and bucket; `--list` fails where the bucket cannot be read.
- **A monitor rename is one change**, Uptime Kuma's.
- **moi deletes a monitor only where you removed what it watched** (`moi route remove`, a container
  gone for 7 days) **or after your yes** at a terminal. What the configuration switches off, and a
  container stopped and set not to start again, is paused and asked about in `moi monitors sync`
  and `moi doctor`; `moi status` says which day a gone container's monitor goes.
- **Every undo is one moi command.** Raw commands and "in Uptime Kuma, …" are gone from what moi
  prints and logs; `--json` changes carry the new text.
- **The packages the system's installer put there are no longer "chosen"** in the snapshot, so a
  restore does not try to install them by name.
- **moi's docker, push and DNS monitors get `https://` as their address**, which their ntfy alerts need.
- `moi route list --json` has `doubles`.

### New

- `moi boot [remove <dir> | add <dir>]`, and `boot.leave` in `moi.toml`: after a boot only the
  stacks that ran before it are brought up; a stack can be taken off the list and stopped for good.
- `moi firewall restore <saving>`.
- `moi undo [code] [--yes]`: puts back a change whose undo names its code; alone, lists them.
- `moi restore --undo PHASE`: puts a phase of a rebuild back from its `.pre-moi` copies.
- A name moi routes that another file or label in the proxy answers too is said by the daemon and
  `moi route list`, with who made it, and `moi doctor` asks which one stays: for a file, a yes moves
  it into moi's archive; for a container's label, which moi never changes, a yes lets moi's route go first.
- `moi doctor` asks whether to stop a DNS updater that keeps moi's records too, tries the links
  bucket of `moi context share`, and restarts a daemon that runs another release than the one installed.
- `moi status` says the daemon's release when it is not the one installed, and the devbox VM's own disk.

### Fixed

- Every change moi makes or plans names its undo, Cloudflare's pieces, monitors made and the
  dry runs' lines included; under `moi devbox`, devbox's undos name `moi devbox down`.
- Alerts of a container, push or DNS monitor reached email but not ntfy: Uptime Kuma 1.23's ntfy
  alert needs the monitor's address, and these had none. `moi monitors test` sends without one,
  which is why it reached both.
- An update of Beszel's agent runs at the next look even while the hub does not answer; cloudflared's
  release shown is the one its service starts.
- A removed container's monitor, or one the owner stopped for good, is paused at the first look,
  across a restart of the daemon.
- A public name without a health path keeps a monitor.
- A route moi's took the place of after a yes is never reported as in the way again.
- `moi route test` asks a health path as its monitor does, with the app's key, and suggests only
  what it saw answer.
- A Homepage card of the owner's for the same app (by address or by a container of its Compose
  project) is the app's card: moi's second one goes.
- `moi init <group>` shows that group only.
- The failure of `motd-news.service` an older moi left is forgotten by `moi doctor --fix` and the daemon.
- The installer restarts a running daemon; a restarted daemon remembers what each job did last.
- `moi pull`'s copy is a change, and goes after 14 days, never the newest.
- `moi restore` leaves moi's own Access name for the owner's account to `moi ssh up` and puts a shared
  home back once; `moi ssh status` names that second name.

## 0.9.11

Fixes from the second pass over a real server on 0.9.10. moi keeps what works until its replacement
works, asks only what is missing, says each thing once and in one place, and lets the owner name
moi's monitors.

### Breaking

- **`moi init --dry-run --json` on a set-up server** prints `config` (the file's path), `groups` (how
  each group stands, as the real run reads it) and `would_ask` (the groups a run would ask about).
  It no longer prints a whole new configuration there, so `found`, `files`, `unanswered` and `asks`
  are gone from it. On a server without `moi.toml` the dry run is as before.
- **`moi route list` has a STATE column** (`works`, `fails`, `not tried yet`, as the daemon's last look
  found it) and a line that says when that look was.
- **Every clock time says UTC**: `08:31 UTC`, or `09:31 (08:31 UTC)` where the server keeps another
  zone, as devbox says its times.
- **A heal rule repairs first, then tells** (unless the owner chose otherwise). With a rule's default,
  a repair that fixes it sends nothing to Uptime Kuma: the services message is the one of the check
  after the repair, `All … checks OK`. A repair that does not fix it ends the message with
  `[{rule}: {what moi did}; {what} still fails, needs a look]` instead of the rule's `report`, and a
  network repair that does not hold with `…; {container} is still not on {network}, needs a look]`.
  A rule the owner hears of every time (`tell = "always"`) keeps its report, and the first `up` after
  it ends in `; {what} healthy again, {n} min after moi {did} at {time}`. Monitors and scripts that read
  the services message see these.
- **What `moi init` leaves missing** reads `still missing: Backups (moi init r2): …`, one group to a
  line when there are several. `--json` keeps `still_missing` as it was.

### Added

- **`moi init --ask-catch-all`** asks again whether moi's catch-all record at Cloudflare takes the
  place of the one the owner said stays theirs. Without it, `moi init domain` says in one line
  `*.example.com is yours, as you said on <day>; moi leaves it` and asks nothing.

- **`moi monitors rename <monitor> <name>`** gives one of moi's monitors the owner's own name, in
  place, so its history stays. `<monitor>` is its name, its id or what it is for. The name is kept in
  `moi.db`; one of moi's other names (capitals and spaces aside) is refused; `--default` gives moi's
  name back. A name changed in Uptime Kuma is asked about at a terminal, kept, and never put back by
  the daemon. `moi monitors list` shows both names (`--json`: `default_name`).
- **`moi log [WHAT]`** shows only the entries that mention a name, a container or a monitor.
- **How the owner hears of a heal rule's repairs** is asked by `moi init` (server) and `moi doctor` at
  a terminal, for each rule: every time (a down with what moi did, then an up that says what fixed
  it), or only when it does not fix itself, the default. A repair that worked is in `moi log` (each
  container before and after, what the check found and for how long, and the rule), the screen's
  lately list and `moi status` (`repaired by itself: …`, `--json`: `repaired`) until `moi log` showed
  it.
- **`moi route add|edit --health-key publishable|none`**: the monitor of an app that publishes a key to
  every browser (Supabase's anon key) can send it, read from the app each time and never kept.
- **`moi monitors list`** says whose a tagged monitor of another's is, and which containers get no
  monitor and why (`--json`: `tag`, `containers_left_out`).

### devbox-core 0.9.13

moi takes up devbox's crates at 0.9.13.

- **moi's `talk` is devbox's**, re-exported: one implementation of every question, step and change for
  `moi` and `moi devbox`. moi's host is devbox's terminal, so what devbox changes under `moi devbox`
  goes straight into moi's run. Nothing moi prints changed for it.
- **devbox's SSH bans**: the phone is told of a ban only when the address could be the owner's, with
  `moi devbox ssh unban …`; `moi devbox status` says how many of the day's bans could be ("none of them
  ever yours"), `moi devbox doctor` calls a stranger's ban fine. No push from devbox is ever blank.

### devbox-core 0.9.12

moi takes up devbox's crates at 0.9.12.

- **`moi devbox doctor --fix`, `moi devbox pair` and `moi devbox ssh keys [--host] …`** run moi's own
  `up` wherever devbox runs one for them: the same plan as `moi devbox up`, with moi's route, the DNS
  record moi's daemon keeps, the monitors, the records and the snapshot. Before, a fix ran devbox's
  own `up`, which left the route and the record to the owner.
- **`moi log`** shows the changes devbox made by itself (its daily update) beside moi's, from devbox's
  own file, marked as devbox's (`--json`: `devbox_changes`).
- **The daily job** records devbox's own update, and the screen's lately list says "devbox updated
  from vX to vY".
- **The screen's devbox line and `moi status`** say devbox's own line for how the VM is now, the one
  `moi devbox status --why` begins with (`moi status --json`: `devbox_now`). Where the VM's sleeps of a
  day wrote more than devbox warns about, the warning is a problem on the screen, with the command
  that makes it sleep less often.
- **devbox's defaults** are 5 minutes idle before the VM sleeps and 10 minutes up after a wake;
  `moi devbox up --idle`'s help says devbox's default.
- **devbox's questions** under `moi devbox` are asked only of a person at a terminal, in devbox's
  question layout; nothing is applied without one. `devbox status` and `doctor` say "moi's route" by
  themselves on a server moi set up.

### Fixed

- **A card in Homepage follows a name only once the name works**: its route answers and AdGuard Home
  sends the house to it. Until then the card keeps the name it had, so a renamed app's card never
  leads nowhere.
- A change is kept by the run it belongs to, and named after what made it.
- A gone container's monitor is paused and stays paused until its day; Kuma's database is read with
  its WAL; the screen lists it with the day it goes.
- A health path is offered only where moi saw it answer; `moi doctor` offers the fix that works.
- A second run asks only what is missing: the watchdog, the login screen, `route edit`'s flags, a
  named group, the cleanup.
- A name at home that works is never given up for one moi cannot make, and a rewrite, a name or a
  certificate stays until its replacement works.
- A snapshot no longer records btrfs generations and LVM fill percentages as changes.
- A swarm task gets its port from what routes to it already.
- A name at home answered by a route moi did not make is taken over only after a yes at
  `moi route edit`, with a copy kept.
- The screen shows devbox's whole line, and the recovery card's secrets wait there until they are
  kept elsewhere.
- A unit moi switches off (Ubuntu's `motd-news`, what the cleanup, Beszel, the tunnel and a rival DNS
  updater stop) leaves no failed state behind.
- The watchdog's steps name the phone's ntfy topic also when the phone's notification was made by hand.
- A rewrite of the owner's in AdGuard Home that already sends the names here does the job, and is asked
  about once.
- `moi ssh connect`'s Windows steps pin the server's key as the command does.
- With AdGuard Home handing out addresses, every run says whether this server's own address is set on
  it, and the screen keeps a lease as a problem.
- On a terminal, log lines go to the journal while the live region is drawn.
- `moi audit` says whether the backup holds each group of custom files in `/etc`, never offers moi's
  own files, counts cloud-init's and the software catalogue's state as no gap; a no is a change in
  `moi log`, and `moi audit --forget` takes it back.
- `moi doctor` says whose forwarding brings port 22 to devbox and when it was last reached.
- A DNS record moi put back says that a change made on purpose cannot be kept, and which command gives
  the name up.
- `moi devbox up` offers to move a file of the owner's whose every route leads to devbox's editor into
  moi's archive; `moi devbox status` and `doctor` name moi's route for the editor.

## 0.9.10

Every question and every step explained, every change shown; and six fixes from moving a real server
to 0.9.9. Written for someone who runs their own server without moi's words for its parts, often on a
phone: every question says what is there now, what a yes changes, what a no keeps and how to undo it;
every step at Cloudflare, on the router, a phone or in another app is numbered, with the address on a
line of its own and how moi checks it afterwards; every change moi makes is shown as it happens, at
the end of the run and in `moi log`.

### Breaking

- **Plain output changed almost everywhere.** Every question has the shape `Now / If yes / If no /
  Undo`, with a blank line before it and the prompt on a line of its own; a command that changed
  something ends with `What changed in this run (N changes):`, grouped by where (this server,
  Cloudflare, Uptime Kuma, the reverse proxy, AdGuard Home, Homepage, Beszel, the router), each with
  before → after, why, where the old one is kept and how to undo it. Lines that said what was done
  (`stopped and removed …`, `Homepage cards: added …`, `the tunnel's rules … removed`) are those
  entries now. A script that read them reads the summary, or `moi log --json`. `--json` keeps every
  key it had.
- **`moi init` is a run of steps**: `── 3 of 12 · Backups off this server (R2) ──`, the step's text and
  questions, then one line with what it changed. The overview is one line per group; `--verbose`
  shows every line. Step 1 is the passwords and keys moi keeps.
- **`moi init <group>…` sets up the named groups and nothing else**, and ends with
  `still missing: r2, monitors: sudo moi init` (`--json`: `still_missing`). Before, the missing groups
  were asked as well.
- **`moi log` shows every change moi made**, by any command or by the daemon, next to the snapshots,
  newest first: `2026-12-11 03:00  moi init changed DNS record *.example.com (Cloudflare)` and the
  lines under it. `--json` adds `changes` beside `commits`. Snapshot lines start with `snapshot:`.
- **Monitors are named after the app**: AdGuard Home, qBittorrent, SABnzbd, BookOrbit, and Supabase's
  parts (Supabase Database, Supabase Auth, …); otherwise capital case with DB, DNS, DDNS, API, UI and
  VPN kept as they are written. The next sync renames moi's monitors in place: their history stays.
  `moi monitors sync --dry-run` prints one line per change with its reason, and the `--json` plan has
  `why` for each step.
- **Monitors are renamed again** (from the later QA pass): a container's or swarm service's monitor
  is `Docker: <App>` (`Docker: Dokploy`, `Docker: Dokploy Postgres`); a public name's is named after
  the name's first part in capital case (`media-requests.example.com` → Media Requests), with the next
  part added where that is taken; the push monitor of devbox's record is `Devbox DNS Record` (it was
  `Cloudflare DDNS`). No two of moi's monitors have names that are equal once capitals and spaces are
  left out: a container whose name would be taken is `Docker: <Container> container`. Renames are
  updates in place, history kept. Alerts and status pages matched by name see the new names.
- **The `services` check names why a name at home answers 400**: `HTTP 400: Homepage answers only to
  the names in HOMEPAGE_ALLOWED_HOSTS (…)` where it was `HTTP 400`. Monitors read this message.
- **No command moi names starts with `sudo`**: `moi init`, `moi doctor --fix`, `moi devbox up` and
  the rest are printed as they are typed, because moi starts itself again through sudo where it needs
  root. `moi ssh connect`'s block for a computer changes with it (`moi ssh authorize '…'`). Commands
  that do not raise themselves (`sudo systemctl …`) keep it.
- **`moi devbox` is `devbox`**: the host commands of devbox 0.9.11 are all there with the same flags,
  defaults and `--json`: `moi devbox status --why`, `moi devbox sleep [--yes | --if-idle]`,
  `moi devbox pair [--to devbox|server|both] [--device D] [--name N]`, `moi devbox ssh keys --host`,
  `moi devbox ssh keys remove … --from`, `moi devbox ssh unban <address>`; `moi devbox ssh keys pair`
  is devbox's pair. `--routing`, `--traefik-file`, `--firewall` and `--kuma-monitor` stay out: moi
  does those parts. devbox's plan under moi says what moi does instead of "left to you" (the editor's
  public name, the "Devbox Updates" monitor, `routing: moi's`), and every command in it is `moi devbox …`.
- **`moi status` exits 1** when a record is fought over (put back twice within an hour), when a push
  monitor of moi's gets reports moi did not send, and when the router's port is not reached from
  outside. `--json` adds `paused_monitors` and `fights`.
- **`[cloudflare] metrics` is no longer read**: moi takes a free port for its connector itself
  (20241, else the next free one up to 20260) and keeps it in `moi-tunnel.service`. A file that still
  has the line loads with a warning. `moi config check --json` no longer has `cloudflare.metrics`.

### Changed

From the later QA pass:

- **The sender's domain gets its DNS records**: after the sender, `moi init`'s email asks for an API
  key of the mail service (Mailjet's SMTP login is enough), reads the records it wants, adds them at
  Cloudflare after a question where the domain is there (an SPF record that is there is merged), else
  shows them as steps, and has the service check them.
- **A name Dokploy serves can be taken off it**: `moi route add` for a name one of Dokploy's
  applications holds asks whether to take it off; after a yes and an API key (asked for, tried and
  kept), the domain is deleted through Dokploy's API and recorded with how it was; otherwise the
  steps in Dokploy's page. The proxy is read again, and the name made once it is free.
- **A health path that cannot be asked from this server is saved untried**, and said: only an
  answer that is wrong refuses it (a Dokploy service only on its overlay network was refused).
- **Before the router's DHCP goes off, this server keeps its address**: `moi init adguard` reads
  whether the address is set on the server or a lease (`ip -j addr`), says which, and for a lease
  gives the steps for netplan, NetworkManager or systemd-networkd and asks again before the router is
  touched. A reservation on the router does not count: with its DHCP server off it hands out nothing.
- **The watchdog tells the phone too**: where alerts go to the phone, the steps at healthchecks.io add
  moi's ntfy topic there as its ntfy integration (topic, server, priorities), instead of "check that
  the email or phone is there".
- **Steps that were one sentence**: `moi ssh connect` has real Windows steps (PowerShell, winget,
  the `Host` block for Notepad, the key for `moi ssh authorize`); a storage service other than R2 for
  `moi context share` gets its steps and says moi knows no page of it; a name answered at home says to
  try the app on the TV and how `route edit --at-home cloudflare` switches back; the token link and R2's
  checkout say the short address to type on a phone.
- **Names saved before their checks are asked again**, by the daemon's look and by `moi doctor`: a name
  at home whose page answers on another port than the one saved, and a public name whose app answers
  its saved health path wrongly, are problems on the screen with the `moi route edit` that puts them
  right; `moi doctor --fix` asks about each and runs it after a yes.
- **Beszel: `metrics: ok` is the hub's word.** It now means every system moi added is `up` in the hub
  with a reading from the last 3 minutes. Otherwise the screen, `moi status` and the `services` check
  (and so Uptime Kuma, once) name what is wrong: no reading from this server, with the agent's own
  last error from its journal ("cannot make its socket: permission denied on …"); the devbox's system
  down while it sleeps, or paused while it is awake. Seen on a real server: the agent could not make
  its socket for 21 hours while moi said ok.
- **The agent on the server dials Beszel's hub** with its system's token, which moi has the hub make
  as its own "Add system" dialog does and keeps in `/etc/moi/beszel-agent-token` (root's, given to the
  unit as a credential, never in it). Seen on Fedora with SELinux enforcing: the hub in its container
  may not connect to the agent's socket, so the server's system stayed down. The agent still answers
  on its socket too. `moi doctor` no longer offers `restorecon` for such a refusal, which no label
  changes, and says what helps instead. On a server rebuilt elsewhere, the hub's fingerprint of the old
  machine is forgotten, as its "Reset fingerprint" does, so the new machine's agent is taken.
- **Every folder on the way to the agent's sockets is checked.** One the agent's user cannot pass
  through (the hub's shared folder made `drwx------ root`) is said with its owner and mode, and
  `moi init beszel` asks before it adds `o+x` to it, nothing else; `--yes` never answers that.
- **The screen's devbox line says why**: `awake: 13 min until it sleeps (last: …)`, `awake: running …`
  or `asleep since 22:14`, from the gateway, then the devices let in and where each reaches
  (`2 devices: iPhone (devbox, server), Mac (server)`). An address devbox's SSH banned is a problem
  with `moi devbox ssh unban <address>`.
- **The devbox's system is paused whenever devbox says the VM sleeps**: Incus is asked as `devbox
  status` asks it, whatever the gateway calls it, and the screen's devbox line asks the same. Each
  pause and resume is said in the journal ("the devbox sleeps (since 22:14): its system paused in the
  hub"), and kept in `moi log`; any other answer is said once for each change.
- **A gone container's monitor**: `moi monitors sync` at a terminal asks about each one paused while
  its container is gone ("The container cloudflare-ddns has been gone since 08:31. Delete its monitor
  now (its history goes), or wait until 7 days are up (Dec 18)?"; Enter waits). The daemon never asks.
  `moi status` lists each paused monitor with the day it is deleted. A container `moi clean` removes
  has its monitor deleted in the same step.
- **A public name's health path is proven before it is saved**: `route add`, `route edit` and init's
  public-name step ask it through moi's route (a 2xx, and the keyword where there is one), and on a
  failure say what the app answered and save nothing. The path comes from the table of known apps or
  from the app itself, never from another proxy's file or an old monitor.
- **The router's port is proven from outside.** After opening it over UPnP, moi asks a small Worker in
  your own Cloudflare account to connect to it (a try from inside proves nothing). Until then it is
  "opened on the router, not yet proven". When nothing answers from outside, moi removes its own
  forwarding and shows the one to make by hand, with its exact values; a forwarding of yours is never
  removed. The daemon and `moi doctor` try again once a day; nothing answering is a problem on the
  screen and in `moi status`. The token gains one permission for it: Account → Workers Scripts → Edit
  (`moi devbox up` asks for it). `moi uninstall` asks about the Worker.
- **`moi init` ends with the daemon running**: its overview says `works` or `stopped since …` and what
  that means; a stopped daemon is started (not a masked one, and not with the new `--no-start`). The
  screen and `moi status` show a stopped daemon as a problem with `sudo systemctl start moi`. Each
  group syncs before it is judged (AdGuard Home's rewrites, Homepage's cards, Beszel's systems), and a
  standing that rests on the daemon's record says how old it is. When the cleanup does not run, init
  says why in one sentence, and that `moi clean` runs it later.
- **Homepage's allowed hosts choose its name**: moi reads `HOMEPAGE_ALLOWED_HOSTS` from the running
  container and takes a listed name in the house's ending. Where none fits it makes no name and shows
  the line to add, with its exact value, the compose file and the command that recreates the
  container; moi never edits that file.
- **Another DNS record keeper is asked about first**: before moi takes a record (the catch-all,
  `devbox.`, `ssh.`, a public name), DDNS containers (by image, with the names in their settings), the
  host's ddclient and inadyn, and `cloudflared tunnel route dns` in cron are looked for; the question
  offers to stop and remove it (its settings copied to the archive first) or to leave the name to it.
  The daemon puts back a record somebody else changed and says who; twice within an hour is a problem.
  A push monitor of moi's that gets reports moi did not send is a problem.
- **`moi init monitors` on a server whose alerts already work**: Enter keeps the notifications that
  work; an empty answer is "not now" for that way and no failure; a healthchecks.io watchdog that is
  there can be taken over in place, with its history (the default), or left yours.
  `--watchdog-url-file` is read before that question.
- **`moi route test` asks the container where the proxy reaches it**: on the shared network, never on
  an overlay network this server cannot reach. When only this server's own check fails and the name
  answers from outside, it says "the proxy reaches it; only this server's own check couldn't".
- **`moi audit` offers the custom files in /etc**: at a terminal it asks a group at a time whether to
  keep them in the backup, and adds a yes to `restore.etc_paths` as a change; `moi audit --forget
  <path>` takes them out again. Files a program writes again by itself (Dokploy's
  `/etc/dokploy/monitoring/`) are named and never offered. The audit no longer tells you to edit
  moi.toml.
- **The recovery card can give the values it names**: they are only on this server, inside the
  backup they unlock, so at a terminal `moi recovery-card` offers to show them once for a password
  manager, then asks whether they are kept elsewhere; `moi status` reminds you until it hears a yes.
- **A skipped upload says so**: `moi backup` shows `· Off-site: not this time (the last upload was
  18 h ago; once a day at most, next after 01:00)` instead of a done upload. The log line changed from
  `offsite: skipped: last upload was 18h ago (minimum 20h)`.
- **Ubuntu's login news is no failure**: turning moi's screen at login on switches `motd-news.timer`
  off (a change with its undo; `moi uninstall` switches it on again), and `moi verify` names a failed
  `motd-news.service` as harmless.
- **An app on the host's network is routed to the port it listens on**: its `.home` name and a
  route to it go to a port its own processes listen on (`ss`, matched to the container), the one its
  settings give first (AdGuard Home's `http.address`); the table's port is only a fallback, tried
  before it is used. AdGuard Home on the host's network with its page on 8085 was sent to port 80.
- **A name at home is asked once it is made**: the daemon asks it as `moi route test` does, and a
  name that does not answer is a problem on the screen with why, not a quiet 404.
- **A health path behind the app's key is refused before it is saved**: a path that answers 401 or
  403 through moi's route (`--health /auth/v1/health` for Supabase) can only leave a monitor that is
  down, since moi never puts an app's key into a monitor. `route add` and `route edit` say why and
  offer the known app's path (`/storage/v1/status` for Supabase's gateway), as a question at a
  terminal; `moi route test` says the same of a route saved before.
- **Swarm services get names**: a service whose port is not published is routed to
  `http://<service>:<port>` where the proxy shares an overlay network with it; `moi route add dokploy`
  takes a service's name, and a task's container name stands for its service.

From before:

- **Nothing moves to the tunnel before the connector is connected.** The catch-all record, `moi route
  add` and `moi ssh up` wait up to 60 s for moi's connector to report a connection to Cloudflare, and
  change no record, rule or sign-in when it does not, with the connector's last journal lines and the
  cause (another cloudflared on the port, say). `moi init` and `moi doctor` say when the connector is
  not connected; `moi doctor --fix` moves it to a free port and starts it again.
- **The Cloudflare token is tried for exactly what a run needs** and everything it lacks is said at
  once, each with the group that needs it: `moi init` asks once for every group it sets up (backups
  that go to R2 included), `moi init domain` only for the domain's, `moi init r2` and `moi cloudflare
  r2` only for R2's. The first way offered is editing the token moi has (named; "not Roll"), Enter
  tries it again; a new token from a link with only that run's permissions comes second.
- **One source for the token**: every part of moi finds it the same way, also where it is a stored
  secret with no `[cloudflare]` line, so a backup to R2, `moi verify` and `moi uninstall` no longer
  refuse for want of it. Whenever moi stores the token it writes that line. `docs/sources.md` lists
  where every fact moi reads comes from and the one function that reads it.
- **A database, a pooler or a cache is never taken for a web page** (Postgres, Supavisor, PgBouncer,
  MySQL, MariaDB, Redis, Valkey, MongoDB, …), whatever its ports answer: no `.home` name, and init does
  not offer to connect it. `moi route list` says what it is.
- **A no is remembered**: a container the owner did not want on the shared network stays off it, is
  shown as `not connected: <name>, as you chose`, and is asked about again only by `moi init network`.
- **Choices with options are made with the arrow keys and Enter** on a terminal that can (the default
  highlighted); `y`, `n`, a number or a name still work, and without such a terminal the options are
  numbered. Only passwords, tokens and secret keys are hidden as they are typed.
- **Narrow terminals**: everything is drawn for the width of the terminal at that moment, and reads
  at 40 columns; no line but an address is wider than the terminal.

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

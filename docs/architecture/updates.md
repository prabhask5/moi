# Updates

`src/updates.rs` and `src/updates/` keep the images of containers up to date: which containers, what their registries have, the night's run, one update and its way back. `moi updates` is the command, `updates` the daemon's job, "App Updates" the monitor.

**Which containers.** Those on the list `[updates] watch` of `moi.toml`, which `moi updates watch` and `unwatch` keep, each a change whose undo is the other. A container is on the list by its Compose project and service (`media/radio`), else by its name, so that it stays there when it is made again.

- **What moi manages is on it from the first look,** without a question and said in `moi log`: what moi installed, and the Uptime Kuma, AdGuard Home, Homepage and Beszel hub it works with. Each is put there once (`seeded` in the record), so one the user takes off stays off.
- **What is another's is refused, with whose it is:** a task of the Swarm, what a tool deploys (§ Routes, Deployed by another tool), the tool itself, and a container that mounts something out of the tool's folders (its proxy). So is an image that is one fixed build (a digest), and one built on this server, which no registry has.

**When.** With the nightly backup, right after it (`[updates] time` empty), at 03:30 where there is none, or at the user's own time. The job stays due while a backup, a drill, the start after a boot or its verification runs or is due (`Daemon::later`), and a backup and a drill wait for it. *Why after the backup:* the copy of every app from before the night's changes is on another disk by then. A lock (`/run/moi-updates.lock`) keeps it to one update at a time, whoever starts it; a backup started by hand waits for it.

**What is asked of a registry.** `updates::registry` speaks the API every registry has (the OCI distribution API). `HEAD` on the tag gives its digest, which Docker Hub does not count as a pull; the container's own image says which digests it came with. Where they differ, the registry is asked what the new image says of itself (its labels and environment), so that a step moi does not take is known before anything is loaded: a `docker pull` alone would already move the tag on this server, and the next `docker compose up` of the user's would take the step for them. Tokens are asked for as the registry says, with the login `docker login` left in root's configuration where there is one. A registry that does not answer is no failure of the night's: it is asked again the next.

**How far a step is.** - **The same tag, another image** is taken: that is what the user asked for by naming a tag that moves. Not where the image's version label says a new major version, unless `[updates] major = "take"`. For an app before its first major version, a new minor one is the large step, because that is where its authors may break things; a patch is taken. A label that is the base system's own (Ubuntu's `24.04`) says nothing of the app.
- **A tag that pins a release** (`2.5.13`, two numbers or more) is never changed by moi alone. The newest tag of the same kind is said (the same prefix, as many numbers, the same words after them: no release candidate, no other flavour), and `moi updates bump` takes it after a yes, in the compose file.
- **What moi installed** moves its own pin within its major version by itself. The release in moi's source is only the one a new install starts with.
- **A database's new major version is only said,** whatever the settings: the new one does not read the files of the old, and `bump` refuses it too. Its version is in its image's environment (`PG_MAJOR`, `MYSQL_MAJOR`, MariaDB's version).

**One update.** `updates::apply::update`, in this order:

1. **The image is loaded** while the app still runs. The very image that runs here already (another machine's build was made anew) ends it.
2. **The app stops,** with what lives in its network and the databases of its Compose project.
3. **What it keeps is copied** into moi's archive (`updates/<time>-<container>/`): the folders and volumes the app and those databases write. Not what `moi data` says can be had again, not a folder that another container writes too (films, downloads; named in the change), not a folder too wide to be one app's, and nothing above 10 GiB, which is named in the change. A database above that is not updated by itself. *Why the files and not a dump:* they are complete while nothing writes them, and they go back in seconds, whatever the database's version.
4. **The databases start, and the container is made again with the same settings:** with Compose, `docker compose up -d --no-deps --pull never <service>` in its project with its own files; another container from Docker's description of it, less what came from the old image, so that the new image's own takes its place. Its old one stands aside under another name until the new one has started.
5. **It must be well** within five minutes (longer where its health check is made seldom): its Docker health check, else its address in the app table, else a minute without starting again. What did not answer before the update is not held against the new image.
6. **What lives in its network is made again after it** (`network_mode: service:vpn`): the network it was in is gone with the old container.

What asks the app meanwhile counts it as being replaced (`fit::replacing`), so no check fails and no heal rule starts it. **When a step fails, `put_back` puts everything back:** the compose file, the old image under its tag, the data as it was copied, and what lives in its network. What the app wrote since goes into the archive. That image is never taken again by itself (`refused`); the next one is.

The undo of an update (`undo::Action::Updated`) is the same `put_back`. The old image and the copy stay until the next update of the app succeeds, or the archive clears itself; after that the undo says that they are gone, and changes nothing.

**Who is told.** One line in `moi log` and in the screen's "lately" for each update; the monitor "App Updates" goes down when an app was put back or not updated, once, and up with the next night's run. What waits for the user is on the screen with its command.

**The compose file.** moi changes two things in a compose file of the user's, each after a yes: the image of a service (`bump`), and Watchtower's service taken out. `updates::compose` changes those lines and no other byte, reads the result back, and writes it only when it is the same configuration but for that. A line it cannot read plainly (`image: app:${TAG}`) is the user's to change, and said.

**Watchtower.** A Watchtower that runs is read for what it updates: the containers named on its command line, those with its label where it asks for one (`WATCHTOWER_LABEL_ENABLE`), else all that do not refuse. `moi doctor` asks once whether moi takes that list over, and once all of it is moi's, whether Watchtower goes: its container is removed and its service taken out of the compose file, with an undo that puts both back. A no to either is kept, and nothing else ever reads its label.

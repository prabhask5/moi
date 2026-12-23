# Coverage & reboot audit — atlas
_Generated 2026-11-26 12:00 EST. Read-only findings: ✗ = a gap, with the command that closes it; ✓ = checked and fine; can be had again = data declared so, never backed up; a line without a mark is worth knowing and nothing to do. `moi audit` prints the gaps only, and at a terminal asks about the directories outside the backup and the custom files in /etc it can keep._

## Would it survive a reboot?
- ✓ service **ssh.service** is disabled but started on demand by ssh.socket
- ✓ `/var/lib/incus/storage-pools/default` (a loop image) is mounted at boot by incus-startup.service
- ✓ 10 custom firewall rules: chains INPUT, DOCKER-USER are applied at boot by moi (`firewall.manage`)
- ✓ docker.service is enabled
- docker.service drop-in `10-boot-order.conf`: After=host-firewall.service
- docker.service drop-in `storage.conf`: Environment=DOCKER_TMPDIR=/mnt/storage/docker-tmp
- docker.service drop-in `wait-for-storage.conf`: RequiresMountsFor=/mnt/storage
- ✓ single-node swarm: the manager comes back by itself and restarts its services

## Large data not covered by the backup
- ✗ `/home/alex/projects` (1.2 GB) is not in the backup: `moi data keep /home/alex/projects` keeps it in the backup, `moi data fungible /home/alex/projects` says it is data that can be had again
| Size | Path | Note |
|---|---|---|
| 650 GB | /mnt/storage/media | can be had again (media library — temporary, re-downloadable) |
| 38.0 GB | /var/lib/docker/overlay2 | made again by itself (images/packages/cache) |
| 21.0 GB | /var/lib/incus | can be had again (devbox VM — rebuilt from github.com/example/dotfiles) |
| 9.0 GB | /mnt/storage/backups/2026-11-26_0330 | local backup copies |
| 1.2 GB | /home/alex/projects | ✗ not backed up |
| 700 MB | /home/alex/.cache | made again by itself (cache) |
| 600 MB | /var/lib/docker/image | made again by itself (images/packages/cache) |
| 300 MB | /var/lib/apt/lists | made again by itself (images/packages/cache) |
| 250 MB | /var/lib/private-app/data | ✗ not backed up |

## Docker data a rebuild could lose
- ✓ `/mnt/storage/database/db-data` — bind mount → supabase-db:/var/lib/postgresql/data: raw database files, covered by the dump of supabase-db
- can be had again: `/mnt/storage/media`: media library — temporary, re-downloadable
- ✓ `/opt/services/outline/pgdata` — bind mount → outline-postgres:/var/lib/postgresql: raw database files, covered by the dump of outline-postgres
- ✓ `/opt/yams/config/bookorbit-db` — bind mount → bookorbit-db:/var/lib/postgresql: raw database files, covered by the dump of bookorbit-db
- ✓ `/var/lib/docker/volumes/dokploy-postgres-database/_data` — volume dokploy-postgres-database → swarm service dokploy-postgres: raw database files, covered by the dump of dokploy-postgres
- can be had again: `/var/lib/incus`: devbox VM — rebuilt from github.com/example/dotfiles
- ✗ container **supabase-pooler** has 350 MB written inside the container itself (not in a volume), mostly under `/app/tmp`, `/var/log`: lost when it is recreated. `moi keep supabase-pooler` says its image makes it again and nothing of it is to keep; if it is worth keeping, a volume mounted at `/app/tmp` would hold it
- ✓ image **compass-ui-a5b6:latest** has no registry digest: built on this server for its swarm service; deploy it again from the container dokploy, which deployed it and builds it again on a redeploy
- ✓ image **dokploy-beacon-c7d8:latest** has no registry digest: built on this server for its swarm service; deploy it again from the container dokploy, which deployed it and builds it again on a redeploy
- ✓ image **shelfmark-app-p9q1:latest** has no registry digest: built on this server for its swarm service; deploy it again from the container dokploy, which deployed it and builds it again on a redeploy
- ✓ image **stencil-planner-x7k2:latest** has no registry digest: built on this server for its swarm service; deploy it again from the container dokploy, which deployed it and builds it again on a redeploy
- ✓ 7 swarm services: dokploy deploys them again on a rebuild, from its own data and its databases' dumps

## Configuration a restore would not put back
- ✓ read by your units, cron jobs and scripts, so restored with them: `/etc/docker`, `/etc/host-firewall`, `/etc/ssh`
- ✗ 1 custom file(s) in /etc that no package owns and no restore phase puts back: `moi audit` at a terminal asks, a group at a time, whether the backup keeps them
```
/etc/sysctl.d/99-homelab.conf
```
- ✓ `/etc/systemd/resolved.conf` differs from the version its package ships; it is put back by the restore (in `restore.etc_paths` or another phase)

## Application state outside the usual places
- ✗ `/var/lib/private-app` (251 MB) is not in the backup: `moi data keep /var/lib/private-app` keeps it in the backup, `moi data fungible /var/lib/private-app` says it is data that can be had again
| Path | Size | Config captured | In backup |
|---|---|---|---|
| /var/lib/private-app | 251 MB |  | ✗ |
| /opt/scripts | 2.0 MB | yes | ✓ |
| /opt/services | 400 MB | yes | ✓ |
| /opt/yams | 1.1 GB | yes | ✓ |

## Storage placement
- Docker data root `/var/lib/docker` is on SSD
- **supabase-db** `/etc/postgresql-custom` ← `/mnt/storage/database/db-config`: database/config on HDD
- **supabase-db** `/var/lib/postgresql/data` ← `/mnt/storage/database/db-data`: database/config on HDD
| Container | Disk | Type | Mounted at | Source | Flag |
|---|---|---|---|---|---|
| adguard | SSD | bind | /opt/adguardhome/conf | /opt/services/adguard/conf |  |
| adguard | SSD | bind | /opt/adguardhome/work | /opt/services/adguard/work |  |
| bazarr | SSD | bind | /config | /opt/yams/config/bazarr |  |
| bazarr | HDD | bind | /data | /mnt/storage/media |  |
| bookorbit | HDD | bind | /books | /mnt/storage/media/books |  |
| bookorbit-db | SSD | bind | /var/lib/postgresql | /opt/yams/config/bookorbit-db |  |
| dokploy-traefik | SSD | bind | /etc/dokploy/traefik/dynamic | /etc/dokploy/traefik/dynamic |  |
| gluetun | SSD | bind | /gluetun | /opt/yams/config/gluetun |  |
| homepage | SSD | bind | /app/config | /opt/services/homepage/config |  |
| jellyfin | SSD | bind | /config | /opt/yams/config/jellyfin |  |
| jellyfin | HDD | bind | /data | /mnt/storage/media |  |
| outline | HDD | bind | /var/lib/outline/data | /mnt/storage/outline/data |  |
| outline-postgres | SSD | bind | /var/lib/postgresql | /opt/services/outline/pgdata |  |
| portainer | SSD | bind | /data | /opt/yams/config/portainer |  |
| prowlarr | SSD | bind | /config | /opt/yams/config/prowlarr |  |
| prowlarr | HDD | bind | /data | /mnt/storage/media |  |
| qbittorrent | SSD | bind | /config | /opt/yams/config/qbittorrent |  |
| qbittorrent | HDD | bind | /downloads | /mnt/storage/media/downloads |  |
| radarr | SSD | bind | /config | /opt/yams/config/radarr |  |
| radarr | HDD | bind | /data | /mnt/storage/media |  |
| sabnzbd | SSD | bind | /config | /opt/yams/config/sabnzbd |  |
| sabnzbd | HDD | bind | /downloads | /mnt/storage/media/downloads |  |
| scrutiny | SSD | bind | /opt/scrutiny/config | /opt/services/monitoring/scrutiny/config |  |
| seerr | SSD | bind | /app/config | /opt/services/seerr/config |  |
| sonarr | SSD | bind | /config | /opt/yams/config/sonarr |  |
| sonarr | HDD | bind | /data | /mnt/storage/media |  |
| supabase-db | HDD | bind | /etc/postgresql-custom | /mnt/storage/database/db-config | database/config on HDD |
| supabase-db | HDD | bind | /var/lib/postgresql/data | /mnt/storage/database/db-data | database/config on HDD |
| supabase-storage | HDD | bind | /var/lib/storage | /mnt/storage/database/storage |  |
| uptime-kuma | SSD | bind | /app/data | /opt/services/monitoring/uptime-kuma/data |  |
| dokploy | SSD | bind | /etc/dokploy | /etc/dokploy |  |
| dokploy | SSD | volume | /root/.docker | /var/lib/docker/volumes/dokploy-docker-config/_data |  |
_Flags are keyword-based (`[audit.placement]` hot / bulk): use judgment._

## Secrets written into scripts
- `/opt/scripts/service-check.sh`: SONARR_KEY — captured and restored as it is; move it to `secrets.toml` (moi's checks read `secret:` references)

## Programs listening on the server outside Docker
- ✓ tcp *:53 — AdGuardHome: provided by container adguard (host network)
- ✓ tcp *:8085 — AdGuardHome: provided by container adguard (host network)
- ✓ udp 0.0.0.0:53 — AdGuardHome: provided by container adguard (host network)

## Monitoring integrity
- nobody is told when something breaks: `moi init monitors` asks how this server should tell you
- `/opt/scripts/backup.sh.bak` is a stale copy holding a token no monitor has (…pTok): delete it
- monitor **Server Backup** last received a malformed message (`[object Object]`): whatever feeds it sends an object, not text
- ✗ 4 of moi's checks report to a monitor moi has not made in Uptime Kuma yet: **resources** ("Server Resources"), **storage** ("Server Storage"), **services** ("Server Internal Services"), **backup** ("Server Backup"). `moi monitors sync` makes them

## What the cleanup removes
- ✓ 3 left over that are nobody's: the daily cleanup removes them, what is not data into moi's archive first and what is data once a backup holds it
- 8 left over that are nobody's and still work: `moi doctor` at a terminal asks once whether each stays
```

Goes with the daily cleanup, into moi's archive first (11.1 KB)
  firewall tools moi replaces
    cron job /etc/cron.d/service-check  116 B
          cron runs it: */5 * * * *; it loads firewall rules, which moi applies now
          with /opt/scripts/service-check.sh  9.7 KB
    timer serverstate-snapshot.timer  264 B
          nothing starts it: no target's directory links to it; it loads firewall rules, which moi applies now
    unit host-firewall.service  305 B
          systemd starts it at boot; it loads firewall rules, which moi applies now
          with /usr/local/sbin/host-firewall  718 B

Still works: moi asks once whether it goes, at a terminal (16.8 KB)
  cron jobs
    cron job /etc/cron.d/resource-check  119 B
          cron runs it: */5 * * * *
          with /opt/scripts/resource-check.sh  3.8 KB
    cron job /etc/cron.d/storage-check  116 B
          cron runs it: */5 * * * *
          with /opt/scripts/storage-check.sh  4.3 KB
  timers and units
    path unit traefik-config-guard.path  315 B
          nothing starts it: no target's directory links to it
          with /opt/scripts/traefik-config-guard.py  1.4 KB
  services somebody wrote
    service homelab-services.service  525 B
          nothing starts it: no target's directory links to it; it starts containers or virtual machines
    service serverstate-watch.service  180 B
          nothing starts it: no target's directory links to it; it loads firewall rules, which moi applies now
    service traefik-homelab.service  236 B
          nothing starts it: no target's directory links to it; it starts containers or virtual machines
          with /opt/scripts/traefik-homelab.sh  570 B
    service yams.service  324 B
          nothing starts it: no target's directory links to it; it starts containers or virtual machines
    timer server-backup.timer  635 B
          nothing starts it: no target's directory links to it; it starts containers or virtual machines
          with /opt/scripts/backup.sh  4.3 KB

`moi keep <name>` keeps one of these as yours: the cleanup leaves it from then on.
```

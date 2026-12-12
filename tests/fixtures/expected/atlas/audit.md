# Coverage & reboot audit — atlas
_Generated 2026-11-26 17:00 UTC. Read-only findings: ✗ = gap, review = decide, ✓ = checked and fine, fungible = declared not worth backing up. Close gaps in `/etc/moi/moi.toml` (`[backup]`, `[data] fungible`, `[restore]`) or explain them with `moi notes`._

## Would it survive a reboot?
- ✓ service **ssh.service** is disabled but started on demand by ssh.socket
- ✓ `/var/lib/incus/storage-pools/default` (a loop image) is mounted at boot by incus-startup.service
- ✓ 10 custom firewall rules: chains INPUT, DOCKER-USER are applied at boot by moi (`firewall.manage`)
- ✓ docker.service is enabled
- docker.service drop-in `10-boot-order.conf`: After=host-firewall.service
- docker.service drop-in `storage.conf`: Environment=DOCKER_TMPDIR=/mnt/storage/docker-tmp
- docker.service drop-in `wait-for-storage.conf`: RequiresMountsFor=/mnt/storage
- ✓ single-node swarm: the manager comes back by itself and restarts its services
- Dokploy redeploys its services only once `dokploy-postgres` is up: both are swarm services and start together

## Large data not covered by the backup
- ✗ 2 large directories are outside the backup (see the table)
| Size | Path | Note |
|---|---|---|
| 650 GB | /mnt/storage/media | fungible (media library — temporary, re-downloadable) |
| 38.0 GB | /var/lib/docker/overlay2 | regenerable (images/packages/cache) |
| 21.0 GB | /var/lib/incus | fungible (devbox VM — rebuilt from github.com/example/dotfiles) |
| 9.0 GB | /mnt/storage/backups/2026-11-26_0330 | local backup copies |
| 1.2 GB | /home/alex/projects | ✗ not backed up |
| 700 MB | /home/alex/.cache | regenerable (cache) |
| 600 MB | /var/lib/docker/image | regenerable (images/packages/cache) |
| 300 MB | /var/lib/apt/lists | regenerable (images/packages/cache) |
| 250 MB | /var/lib/private-app/data | ✗ not backed up |

## Docker data a rebuild could lose
- review `/mnt/storage/database/db-data` — bind mount → supabase-db:/var/lib/postgresql/data: raw database files, covered by the dump of supabase-db
- fungible `/mnt/storage/media`: media library — temporary, re-downloadable
- review `/opt/services/outline/pgdata` — bind mount → outline-postgres:/var/lib/postgresql: raw database files, covered by the dump of outline-postgres
- review `/opt/yams/config/bookorbit-db` — bind mount → bookorbit-db:/var/lib/postgresql: raw database files, covered by the dump of bookorbit-db
- review `/var/lib/docker/volumes/dokploy-postgres-database/_data` — volume dokploy-postgres-database → swarm service dokploy-postgres: raw database files, covered by the dump of dokploy-postgres
- fungible `/var/lib/incus`: devbox VM — rebuilt from github.com/example/dotfiles
- ✗ container **supabase-pooler** has 350 MB written inside the container itself (not in a volume): lost when it is recreated
- review image **compass-ui-a5b6:latest** has no registry digest: built by Dokploy from git, which rebuilds it on redeploy
- review image **dokploy-beacon-c7d8:latest** has no registry digest: built by Dokploy from git, which rebuilds it on redeploy
- review image **shelfmark-app-p9q1:latest** has no registry digest: built by Dokploy from git, which rebuilds it on redeploy
- review image **stencil-planner-x7k2:latest** has no registry digest: built by Dokploy from git, which rebuilds it on redeploy
- review 7 swarm services: a rebuild needs their definitions back before they can be redeployed (for Dokploy: Dokploy itself and its Postgres data)

## Configuration a restore would not put back
- ✓ read by your units, cron jobs and scripts, so restored with them: `/etc/docker`, `/etc/dokploy`, `/etc/host-firewall`, `/etc/ssh`
- ✗ 1 custom file(s) in /etc that no package owns and no restore phase puts back; at a terminal, `sudo moi audit` offers to keep them, by group:
```
/etc/sysctl.d/99-homelab.conf
```
- ✓ `/etc/systemd/resolved.conf` differs from the version its package ships; it is put back by the restore (in `restore.etc_paths` or another phase)

## Application state outside the usual places
- ✗ not in the backup: `/var/lib/private-app`
| Path | Size | Config captured | In backup |
|---|---|---|---|
| /var/lib/private-app | 251 MB |  | ✗ |
| /opt/scripts | 2.0 MB | yes | ✓ |
| /opt/services | 400 MB | yes | ✓ |
| /opt/yams | 1.1 GB | yes | ✓ |

## Storage placement
- Docker data root `/var/lib/docker` is on SSD
- review **portainer** `/data` ← `/opt/yams/config/portainer`: bulk data on SSD
- ✗ **supabase-db** `/etc/postgresql-custom` ← `/mnt/storage/database/db-config`: database/config on HDD
- ✗ **supabase-db** `/var/lib/postgresql/data` ← `/mnt/storage/database/db-data`: database/config on HDD
- review **shelfmark-redis-m3n4** `/data` ← `/var/lib/docker/volumes/shelfmark-redis-m3n4-data/_data`: bulk data on SSD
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
| portainer | SSD | bind | /data | /opt/yams/config/portainer | bulk data on SSD |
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
| dokploy-postgres | SSD | volume | /var/lib/postgresql/data | /var/lib/docker/volumes/dokploy-postgres-database/_data |  |
| shelfmark-redis-m3n4 | SSD | volume | /data | /var/lib/docker/volumes/shelfmark-redis-m3n4-data/_data | bulk data on SSD |
| stencil-planner-x7k2 | SSD | volume | /app/data | /var/lib/docker/volumes/stencil-data/_data |  |
_Flags are keyword-based (`[audit.placement]` hot / bulk): use judgment._

## Secrets written into scripts
- review `/opt/scripts/service-check.sh`: SONARR_KEY — captured and restored as it is; move it to `secrets.toml` (moi's checks read `secret:` references)

## Programs listening on the host outside Docker
- ✓ tcp *:53 — AdGuardHome: provided by container adguard (host network)
- ✓ tcp *:8085 — AdGuardHome: provided by container adguard (host network)
- ✓ udp 0.0.0.0:53 — AdGuardHome: provided by container adguard (host network)

## Monitoring integrity
- review nobody is told when something breaks: `moi init` asks how this server should tell you
- review `/opt/scripts/backup.sh.bak` is a stale copy holding a token no monitor has (…pTok): delete it
- review monitor **Server Backup** last received a malformed message (`[object Object]`): whatever feeds it sends an object, not text
- review check **resources** reports to monitor "Server Resources", which moi has not made in Uptime Kuma yet (`moi monitors sync` makes it)
- review check **storage** reports to monitor "Server Storage", which moi has not made in Uptime Kuma yet (`moi monitors sync` makes it)
- review check **services** reports to monitor "Server Internal Services", which moi has not made in Uptime Kuma yet (`moi monitors sync` makes it)
- review check **backup** reports to monitor "Server Backup", which moi has not made in Uptime Kuma yet (`moi monitors sync` makes it)

## What a cleanup would offer
- review 11 left over that are nobody's; removing the 3 marked would free 11.1 KB: `moi clean`
```

Marked for removal (11.1 KB)
  firewall tools moi replaces
    4 [x] cron job /etc/cron.d/service-check  116 B
          cron runs it: */5 * * * *; it loads firewall rules, which moi applies now
          with /opt/scripts/service-check.sh  9.7 KB
    5 [x] timer serverstate-snapshot.timer  264 B
          nothing starts it: no target's directory links to it; it loads firewall rules, which moi applies now
    6 [x] unit host-firewall.service  305 B
          systemd starts it at boot; it loads firewall rules, which moi applies now
          with /usr/local/sbin/host-firewall  718 B

Shown, not marked (16.8 KB)
  cron jobs
    1 [ ] cron job /etc/cron.d/resource-check  119 B
          cron runs it: */5 * * * *
          with /opt/scripts/resource-check.sh  3.8 KB
    2 [ ] cron job /etc/cron.d/storage-check  116 B
          cron runs it: */5 * * * *
          with /opt/scripts/storage-check.sh  4.3 KB
  timers and units
    3 [ ] path unit traefik-config-guard.path  315 B
          nothing starts it: no target's directory links to it
          with /opt/scripts/traefik-config-guard.py  1.4 KB
  services somebody wrote
    7 [ ] service homelab-services.service  525 B
          nothing starts it: no target's directory links to it; it starts containers or virtual machines
    8 [ ] service serverstate-watch.service  180 B
          nothing starts it: no target's directory links to it; it loads firewall rules, which moi applies now
    9 [ ] service traefik-homelab.service  236 B
          nothing starts it: no target's directory links to it; it starts containers or virtual machines
          with /opt/scripts/traefik-homelab.sh  570 B
   10 [ ] service yams.service  324 B
          nothing starts it: no target's directory links to it; it starts containers or virtual machines
   11 [ ] timer server-backup.timer  635 B
          nothing starts it: no target's directory links to it; it starts containers or virtual machines
          with /opt/scripts/backup.sh  4.3 KB
```

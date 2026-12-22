# Coverage & reboot audit — rocky
_Generated 2026-12-09 12:00 UTC. Read-only findings: ✗ = a gap, with the command that closes it; ✓ = checked and fine; can be had again = data declared so, never backed up; a line without a mark is worth knowing and nothing to do. `moi audit` prints the gaps only, and at a terminal asks about the directories outside the backup and the custom files in /etc it can keep._

## Would it survive a reboot?
- ✓ nothing found that would be lost on a reboot

## Large data not covered by the backup
- backups are not configured (`[backup]`), so nothing here is covered

## Docker data a rebuild could lose
- ✓ nothing found

## Configuration a restore would not put back
- ✗ 1 custom file(s) in /etc that no package owns and no restore phase puts back: `moi audit` at a terminal asks, a group at a time, whether the backup keeps them
```
/etc/myapp.conf
```
- ✓ `/etc/dnf/dnf.conf` differs from the version its package ships; the restore puts it back (`restore_modified_conffiles`, showing the diff)
- ✓ `/etc/dnf/plugins/versionlock.list` differs from the version its package ships; the restore puts it back (`restore_modified_conffiles`, showing the diff)
- ✓ `/etc/group` differs from the version its package ships; it is put back by the restore (in `restore.etc_paths` or another phase)
- ✓ `/etc/passwd` differs from the version its package ships; it is put back by the restore (in `restore.etc_paths` or another phase)

## Application state outside the usual places
- ✓ nothing

## Storage placement
- ✓ no containers to place

## Secrets written into scripts
- ✓ none found

## Programs listening on the server outside Docker
- ✓ only the usual (sshd, docker-proxy, systemd)

## Monitoring integrity
- nobody is told when something breaks: `moi init monitors` asks how this server should tell you

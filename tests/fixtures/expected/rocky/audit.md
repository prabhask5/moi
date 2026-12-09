# Coverage & reboot audit — rocky
_Generated 2026-12-09 12:00 UTC. Read-only findings: ✗ = gap, review = decide, ✓ = checked and fine, fungible = declared not worth backing up. Close gaps in `/etc/moi/moi.toml` (`[backup]`, `[data] fungible`, `[restore]`) or explain them with `moi notes`._

## Would it survive a reboot?
- ✓ nothing found that would be lost on a reboot

## Large data not covered by the backup
- directory sizes were not measured (no canned output for `nice -n 19 ionice -c3 du -x -B1 -d 2 /var/lib` in this fixture: add /home/prabhas/code/moi-system/tests/fixtures/hosts/rocky/commands/134f4e2c5e3ffe58.out)

## Docker data a rebuild could lose
- ✓ nothing found

## Configuration a restore would not put back
- ✗ 1 custom file(s) in /etc that no package owns and no restore phase puts back — add the ones that matter to `restore.etc_paths`:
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

## Programs listening on the host outside Docker
- ✓ only the usual (sshd, docker-proxy, systemd)

## Monitoring integrity
- ✓ nothing found

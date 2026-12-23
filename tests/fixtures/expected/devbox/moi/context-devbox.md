The instance **devbox** is a devbox: the user's development machine (VS Code in the browser, coding agents, their repositories), user `dev`. It sleeps when idle and wakes when someone opens it or logs in over SSH; the gateway, a service of this server's own (`devbox-gateway.service`), does the waking.
- **Editor:** `https://code.example.com`.
- **SSH:** `ssh devbox` with plain OpenSSH to `devbox.example.com`: the gateway's own SSH server on port 2222 of this server, which wakes the devbox; the Rex app on the phone comes the same way. Keys let in: dev@laptop (ED25519 SHA256:FAKEkeyFAKEkeyFAKEkey). `moi devbox ssh keys` lists them, adds and removes one (`pair` lets the phone in by a QR code); `moi devbox ssh connect` prints the block that sets up a computer; `moi devbox ssh status` shows the host key computers pin.
- **Sleep:** after 5m idle, stateful (its memory is saved to disk when it sleeps and restored when it wakes).
- **Now:** the devbox's VM is running (gateway phase idle); last put to sleep 2026-09-21 07:26 EDT (idle, took 4.2 s).
- **Health:** ok
- **Deployed:** release `v1.2.0`, gateway `3f9c2d1`, listening on `172.19.0.1:8080` for Traefik. `moi devbox update` installs a newer release (and goes back if it fails); devbox's daily timer does the same.
- **The user's developer context:** no dotfiles repository is configured (`moi devbox up` at a terminal asks for one).
- **Rebuild:** the disk of the devbox's VM is not backed up; `/etc/devbox` is. `moi devbox up` recreates and provisions the devbox's VM from it. Firewall: the gateway's SSH port and its HTTP port (from Traefik's network only) are let in by rules marked `devbox: gateway` in moi's rules file, managed by `moi`.
- **Commands:** `moi devbox status`, `moi devbox doctor`, `moi devbox ssh keys|connect|status`, `moi devbox ntfy show|test|rotate`, `moi devbox update`; change it with `moi devbox up` (never by editing `/etc/devbox` by hand).

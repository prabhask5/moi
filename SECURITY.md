# Security

moi runs as root on a server, holds its secrets and talks to Docker, the firewall and Cloudflare. A weakness in it matters, and a report is welcome.

## Reporting a vulnerability

Report it in private, through GitHub: on [the repository's Security tab](https://github.com/prabhask5/moi/security/advisories/new), choose **Report a vulnerability**. Please do not open a public issue for it.

Say what you found, the version (`moi --version`), the system it runs on, and how to reproduce it. A redacted `moi config check` helps; never send a secret, a token or a whole `CONTEXT.md`.

You get an answer in the advisory itself. A fix is released as a new version, and the advisory is published with it.

## What is covered

The latest release. How moi keeps secrets, what leaves the server and what it depends on are described in [ARCHITECTURE.md § Security](docs/architecture/security.md).

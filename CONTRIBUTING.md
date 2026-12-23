# Contributing

Thank you for looking into moi.

- **A bug or an idea:** open an issue. For a bug, say what you ran, what moi said (`--json` output is easiest to read), and what the server is (`moi doctor` prints it). A vulnerability goes through [SECURITY.md](SECURITY.md) instead.
- **A change:** [docs/development.md](docs/development.md) has the setup and every command. [CLAUDE.md](CLAUDE.md) holds the rules a change follows (for people as much as for AI assistants), and [ARCHITECTURE.md](ARCHITECTURE.md) explains how each area works and why.

Three things to know before you start:

1. Tests never touch the machine they run on. Every access to the system goes through `host::Host`, and a test gives it a fixture server from `tests/fixtures/hosts/`. Never run moi or its tests against your own system.
2. A change comes as a pull request with its test, in `tests/`. CI runs on the pull request, and `ci / required` must pass.
3. Text is part of the product: what moi prints is plain, exact and says what to do next. A new or changed string gets its line in [docs/cli-text.md](docs/cli-text.md).

moi is released under the [MIT license](LICENSE); a contribution is made under the same terms.

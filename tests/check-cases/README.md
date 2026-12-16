# Check cases (ARCHITECTURE.md § Checks)

The messages of `resources`, `storage` and `services` are read by monitors and by people. Each case
pins one of them, byte for byte:

```
check-cases/<check>/<case>/
  host/        # (absent when the case only differs in prev.json) this case's machine state: a fixture *case* layered over hosts/atlas (see ../fixtures/README.md):
               #   root/ (files that differ), commands/ (canned outputs that differ, <key>.missing, <key>.timeout),
               #   docker/ (API answers that differ), statvfs, absent, unwritable
  prev.json    # what the previous run left: {"values": {...}, "sustained": {condition: runs}, "heal": {rule: seconds ago}},
               #   and how the owner chose to be told of a rule's repairs: "tell": {rule: "always" | "unfixed"}
  expected     # two lines: status (up|down), then the exact message
               # (the message may end in a space; only the file's final newline is not part of it)
  README.md    # the condition this case covers
```

Rule: every condition that changes the message has at least one case; `tests/suite/check_cases.rs` lists the
cases each check must have. Never edit an `expected` file to make a test pass: it changes only together
with a change of the message, which is a breaking change and is named as one in the pull request.

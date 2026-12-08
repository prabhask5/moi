# Check message cases (ARCHITECTURE.md § Checks)

One directory per check and case:

```
check-cases/<check>/<case>/
  host/        # (absent when the case only differs in prev.json) this case's machine state: a fixture *case* layered over hosts/cestmoi (see ../fixtures/README.md):
               #   root/ (files that differ), commands/ (canned outputs that differ, <key>.missing, <key>.timeout),
               #   docker/ (API answers that differ), statvfs, absent, unwritable
  prev.json    # what the previous run left: {"values": {...}, "sustained": {condition: runs}, "heal": {rule: seconds ago}}
  expected     # two lines: status (up|down), then the exact message the check pushes
               # (the message may end in a space; only the file's final newline is not part of it)
  README.md    # what the case covers
```

Rule: every branch of `resources`, `storage` and `services` that changes the status or the message has at least
one case; `tests/check_cases.rs` lists the cases each suite must have. Messages compare byte for byte: monitors
and people read them, so an `expected` file changes only with a change of the message that the pull request names.

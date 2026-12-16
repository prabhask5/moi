#!/usr/bin/env bash
# Integration tests must live in tests/ (ARCHITECTURE.md §4). Inline #[cfg(test)] unit tests for pure functions are fine.
set -euo pipefail
cd "$(dirname "$0")/.."
stray=$(git ls-files 2>/dev/null | grep -E '(^|/)(test_[^/]*|[^/]*_test)\.rs$' | grep -v '^tests/' || true)
if [[ -n $stray ]]; then echo "Test files outside tests/ are not run consistently. Move them into tests/:"; echo "$stray"; exit 1; fi
# tests/suite is one test binary: a file in it is compiled and run only if main.rs declares it.
undeclared=$(for f in tests/suite/*.rs; do
  n=$(basename "$f" .rs)
  [[ $n == main ]] || grep -qE "^mod $n;" tests/suite/main.rs || echo "$f"
done)
if [[ -n $undeclared ]]; then echo "Not declared in tests/suite/main.rs, so never run (add a \`mod <name>;\` line):"; echo "$undeclared"; exit 1; fi
echo "ok"

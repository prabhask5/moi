#!/usr/bin/env bash
# Repo hygiene: no implementation leftovers, no scaffolding. Runs in CI on every PR.
# No TODO/FIXME is allowed: what is left to do is an issue, not a comment.
# With PERSONAL_DENYLIST (a CI secret) it also looks for names of a real person or server: scripts/check-personal.py.
set -euo pipefail
cd "$(dirname "$0")/.."
fail=0
problem() { echo "✗ $*"; fail=1; }
files=$(git ls-files)
src=$(echo "$files" | grep -E '\.(rs|sh|py|toml|yml|yaml)$' | grep -v '^scripts/check-hygiene.sh$' | grep -v '^reference/' || true)

# 1. debug and placeholder code
hits=$(echo "$src" | grep '\.rs$' | xargs -r grep -nE '\b(dbg!|todo!|unimplemented!)\(' || true)
[[ -n $hits ]] && problem "debug/placeholder macros:"$'\n'"$hits"

# 2. no TODO/FIXME/XXX/HACK: what is left to do is an issue
hits=$(echo "$src" | xargs -r grep -nE '\b(TODO|FIXME|XXX|HACK)\b' || true)
[[ -n $hits ]] && problem "TODO/FIXME left in the tree (open an issue instead):"$'\n'"$hits"

# 3. stray files: editor/merge/backup leftovers, scratch dirs, OS junk
# (a fixture host's or case's root/ imitates a server's filesystem, where *.bak and *.log files are the point)
hits=$(echo "$files" | grep -vE '^tests/fixtures/(hosts|cases)/[^/]+/root/' | grep -E '(\.orig|\.rej|\.bak|\.swp|~|\.tmp|\.log|\.DS_Store|Thumbs\.db)$|(^|/)(scratch|tmp|spike|notes-wip)/' || true)
[[ -n $hits ]] && problem "stray files:"$'\n'"$hits"

# 4. large files (fixtures should be minimal; binaries never)
while IFS= read -r f; do
  [[ -f $f ]] || continue
  s=$(wc -c <"$f")   # portable (GNU stat -c and BSD stat -f differ)
  (( s > 1048576 )) && problem "file over 1 MB: $f ($((s/1024)) KB)"
done <<<"$files"

# 5. ignored tests must say why
hits=$(echo "$files" | grep '^tests/.*\.rs$' | xargs -r grep -nE '#\[ignore\]' || true)
[[ -n $hits ]] && problem "#[ignore] without a reason — use #[ignore = \"needs MOI_IT services\"]:"$'\n'"$hits"

# 6. no scaffolding, no reference material, no build-time planning documents
grep -rqE 'NotImplemented' src/ && problem "Error::NotImplemented exists — every command must be implemented"
[[ -d reference ]] && problem "reference/ exists — the check messages live in tests/check-cases and ARCHITECTURE.md § Checks"
echo "$files" | grep -E '^(docs|\.claude)/' | grep -vx -e 'docs/development.md' -e 'docs/cli-text.md' | grep -qvx 'docs/sources.md' && problem "docs/ or .claude/ holds more than docs/development.md, docs/cli-text.md and docs/sources.md — README.md is for users; CLAUDE.md, ARCHITECTURE.md, docs/development.md, docs/cli-text.md (every string moi says) and docs/sources.md (where every fact moi reads comes from) for whoever works on moi; there is no other place"
for file in src/*.rs src/*/*.rs; do
  # a module that is only its header comment is a stub
  grep -qvE '^[[:space:]]*(//.*)?$' "$file" || problem "empty module: $file"
done

# 7. nothing of a real person's or server's: tests, examples and comments use invented names (ARCHITECTURE.md § Testing)
python3 scripts/check-personal.py || fail=1

# 8. the crate uploads: crates.io refuses a path with a character Windows can't hold (`:` from a copy of /sys)
list=$(cargo package --list --allow-dirty --quiet 2>/dev/null) || problem "cargo package --list failed: run it to see why"
hits=$(echo "$list" | grep -E '[:*?"<>|\\]' || true)
[[ -n $hits ]] && problem "the crate holds paths crates.io refuses (leave them out with \`exclude\` in Cargo.toml):"$'\n'"$hits"

# 9. no working notes: the code, the docs and the tests describe moi as it is, for any reader. What
# found something (a test round, a finding's code, a pull request), who decided it and what an
# earlier version did are not said. A line that needs one of these words for what it is about
# carries `words-ok: <reason>` and is let through. (A fixture host's root/ imitates a server's
# filesystem and is not read.)
words() { # words <what is wrong> <pattern> [<pattern of what is fine>]
  local hits
  hits=$(git grep -nIE -e "$2" -- . ':!scripts/check-hygiene.sh' ':!tests/fixtures/hosts/*/root/*' ':!tests/fixtures/cases/*/root/*' ':!Cargo.lock' | grep -v 'words-ok: ' || true)
  [[ -n ${3:-} && -n $hits ]] && hits=$(echo "$hits" | grep -vE -e "$3" || true)
  [[ -n $hits ]] && problem "$1:"$'\n'"$hits"
  return 0
}
code='([0-9][A-Z]{1,2}|[A-Z]{1,2})'
words "a test round is named (say what the code does and why)" '\bQA\b|\b[Pp]ass [0-9]|\b[Ss]weep [0-9]|\b(first|second|third|fourth|fifth|sixth) pass\b'
words "a finding's code (say the reason itself)" "(//|^ *#|[^&]# )(.*[^[:alnum:]])?[(\[]$code(, ?$code)*[])]|[(\[][3-9][A-Z]{1,2}\b|\b[3-9]A[A-Z]\b" '\((CI|OK|IP|ID|A|TTL)\)'
words "a pull request's or an issue's number" '(^|[^&[:alnum:]/"'"'"'])#[0-9]{2,4}\b|\b(PR|pull request) #?[0-9]+'
words "where or when something was learnt (say what is true)" "[Ss]een on a real (server|machine)|owner's decision|\b[Oo]wner,? (said|decided|asked for)|[(,] ?20[0-9]{2}-[0-9]{2}-[0-9]{2}[:)]"
words "\"the owner\" (\"you\" in README.md, \"the user\" elsewhere; an owner key or a file's owner is fine)" '\b[Tt]he owner\b|\b[Aa]n owner'"'"'s\b' '\b[Tt]he owner(s|'"'"'s)? (key|keys|of)\b'
words "a version before 1.0.0, or what an older version did" '\b0\.9\.[0-9]+\b|\b(an|the|by an|of an) (older|earlier) (moi|version|release)\b|\bCHANGELOG\b|\b(before|since|until|of|in) v?[0-9]+\.[0-9]+\.[0-9]+\b' '^Cargo\.toml:|[a-z]:0\.9\.[0-9]'

((fail)) && exit 1
echo "ok"

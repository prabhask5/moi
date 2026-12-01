#!/usr/bin/env python3
"""Fail on broken relative links in Markdown files (docs must not rot)."""
import os, re, subprocess, sys

root = os.path.dirname(os.path.dirname(os.path.abspath(__file__)))
try:
    files = subprocess.run(["git", "ls-files", "*.md"], cwd=root, capture_output=True, text=True, check=True).stdout.split()
except Exception:
    files = [os.path.relpath(os.path.join(d, f), root) for d, _, fs in os.walk(root) if "/target" not in d and "/.git" not in d for f in fs if f.endswith(".md")]
bad = []
for f in files:
    text = open(os.path.join(root, f), encoding="utf-8").read()
    text = re.sub(r"```.*?```", "", text, flags=re.S)
    for target in re.findall(r"\]\(([^)\s]+)\)", text):
        if re.match(r"^[a-z]+:", target) or target.startswith("#"):
            continue
        path = target.split("#")[0]
        if path and not os.path.exists(os.path.normpath(os.path.join(root, os.path.dirname(f), path))):
            bad.append(f"{f}: {target}")
# Code cites the guides as `ARCHITECTURE.md § Name` or `§ Name (Topic)` (how moi works), or
# `CLAUDE.md § Name` (the rules): the section, and the bold lead-in, must exist in the file named.
def sections_of(name):
    guide = open(os.path.join(root, name), encoding="utf-8").read()
    found = {}
    for part in re.split(r"^#{2,3} ", guide, flags=re.M)[1:]:
        title, _, body = part.partition("\n")
        found[re.sub(r"^\d+\. ", "", title.strip())] = body
    return found
guides = {name: sections_of(name) for name in ("ARCHITECTURE.md", "CLAUDE.md")}
tracked = subprocess.run(["git", "ls-files"], cwd=root, capture_output=True, text=True).stdout.split("\n")
for f in tracked:
    if not f.endswith((".rs", ".sh", ".py", ".toml", ".yml", ".md")) or f.startswith("tests/fixtures/hosts/") or f == "scripts/check-links.py":
        continue
    try:
        text = open(os.path.join(root, f), encoding="utf-8").read()
    except (OSError, UnicodeDecodeError):
        continue
    for guide, name, topics in re.findall(r"(ARCHITECTURE\.md|CLAUDE\.md) § ([A-Za-z][A-Za-z ]*?)(?: \(([^)]*)\))?(?=[^A-Za-z ]|$)", text):
        sections = guides[guide]
        name = name.strip()
        match = next((s for s in sections if s == name or name.startswith(s)), None)
        if match is None:
            bad.append(f"{f}: {guide} § {name} — no such section")
            continue
        for topic in filter(None, (t.strip() for t in (topics or "").split(","))):
            if f"**{topic}" not in sections[match]:
                bad.append(f"{f}: {guide} § {match} ({topic}) — no such topic in that section")
if bad:
    print("Broken links:\n" + "\n".join(bad))
    sys.exit(1)
print(f"ok ({len(files)} files)")

#!/usr/bin/env python3
"""Every command that changes something, made and undone through the connector (testserver.toml): with a write
grant and with an exec one, approved by the user where it waits; `moi log` has it under the chat's name, its
undo is run as a chat runs it, and the server is then compared with what it was.

    testserver-changes.py PART | a command's path, such as "route add" …

A PART is one of PARTS, by a command's first word; `rest` is every command that is in none of them.
"""
import json
import re
import sys
import time

from testserver import chats, commands, do, moi, moved, phone, ready, server, settled, sh
from tries import OUTSIDE, TRIES

TABLE = commands()
P = phone()
CHATS = chats(P)
PARTS = {
    "names": {"route", "firewall", "ssh", "cloudflare", "certificate", "app", "mcp", "secret"},
    "apps": {"apps", "updates", "adguard"},
}
MADE = [path for path, row in sorted(TABLE.items()) if row["tier"] in ("write", "waits")]


def undos(said):
    """The commands that take the changes back, the last change first; what says that there is none."""
    back, none = [], []
    for text in reversed(said.get("undo") or []):
        command = re.search(r"`moi ([^`]+)`", text)
        if text.startswith("none needed"):
            continue
        if text.startswith("none") or not command:
            none.append(text)
        elif command[1] not in back:
            back.append(command[1])
    return back, none


def undo(chat, code):
    """The undo as a chat comes to send it: with `--yes` where moi says that it asks first, and its questions
    answered with yes. What went wrong, or nothing."""
    plan = chat.plan(code)
    if "--yes" not in code and (plan.error or "add --yes" in str(plan["plan"]["error"]) or code.startswith("undo ")):
        code += " --yes"
        plan = chat.plan(code)
    asked = (plan.get("plan") or {}).get("asked", [])
    said = do(chat, P, code, answers={q["id"]: "yes" for q in asked if q["kind"] == "yes_no"})
    return "" if said.get("state") == "done" or OUTSIDE in str(said.get("output")) else said.words


def one(path, level):
    """One command, there and back. Yields what is wrong."""
    how, chat = TRIES[path], CHATS[level]
    line = ready(how)
    before = server()
    plan = chat.plan(line)
    answers = {q["id"]: how.typed if q["kind"] == "line" else "yes"
               for q in (plan.get("plan") or {}).get("asked", []) if (how.typed and q["kind"] == "line") or (how.agreed and q["kind"] == "yes_no")}
    said = do(chat, P, line, answers=answers)
    if said.get("state") != "done" and not (how.says and how.says in str(said.get("output"))):
        yield f"it ended with {said.words[:600]}"
        return
    made = server()
    back, none = undos(said)
    changes = said.get("changes") or []
    if how.stays:
        if back and path != "undo":
            yield f"it has an undo after all: {back}"
    elif not changes:
        yield f"it changed nothing: {said.get('output', '')[-300:]}"
    elif none := [text for text in none if not (how.loses and how.loses in text)]:
        yield f"no undo, and tries.py does not say why: {none}"
    if changes and chat.name not in moi("log -n 15"):
        yield "`moi log` does not have it under the chat's name"
    for code in back:
        if how.by_hand:
            sh(f"moi {code}")
            continue
        if wrong := undo(chat, code):
            yield f"its undo `moi {code}` ended with {wrong[:600]}"
    if not how.stays:
        if changes and not moved(before, made):
            yield f"it said {[c['what'] for c in changes]}, and nothing of the server moved"
        for what in settled(before, how.apart):
            yield f"after its undo {back}: {what}"


def main():
    wrong, took, only = [], [], sys.argv[1:]
    if only == ["rest"]:
        only = [path for path in MADE if not any(path.split()[0] in part for part in PARTS.values())]
    elif len(only) == 1 and only[0] in PARTS:
        only = [path for path in MADE if path.split()[0] in PARTS[only[0]]]
    for path in only or MADE:
        how = TRIES[path]
        if how.never:
            print(f"  --    moi {how.line}: not made here: {how.never}", flush=True)
            continue
        for level in ("write", "exec"):
            started, found = time.time(), []
            try:
                found = list(one(path, level))
            except Exception as e:  # what goes wrong with one says nothing of the next
                found.append(f"{type(e).__name__}: {str(e)[:900]}")
            if how.last:
                sh(how.last, check=False)
            print(f"  {'FAIL' if found else 'ok  '}  moi {how.line} ({level}, {time.time() - started:.0f} s){f': {how.stays}' if how.stays and not found else ''}", flush=True)
            for what in found:
                print(f"          {what}", flush=True)
            took.append((time.time() - started, f"{path} ({level})"))
            wrong += [f"{path} ({level}): {what[:400]}" for what in found[:4]]
    print("  the slowest:", ", ".join(f"{what} {seconds:.0f} s" for seconds, what in sorted(took, reverse=True)[:8]), flush=True)
    if wrong:
        raise SystemExit("\n    ".join(["what went wrong:", *wrong]))


main()

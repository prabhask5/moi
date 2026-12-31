#!/usr/bin/env python3
"""Every command of moi with every grant (testserver.toml): allowed, waiting for the user or refused, as the
table of `moi mcp commands` says, and the server as it was after each of them.

    testserver-levels.py [a check's name …]
"""
import time

from chat import LEVELS
from testserver import chats, commands, main, moved, no, phone, ready, server, sh
from tries import TRIES

TABLE = commands()
P = phone()
CHATS = chats(P)
TOOLS = {"moi_board": 0, "moi_board_feed": 0, "moi_commands": 0, "moi_read": 0, "moi_wait": 0, "moi_plan": 1, "moi_apply": 2, "moi_board_deny": 2, "moi_exec": 3}


def every_command_has_something_to_try():
    missing, gone = sorted(set(TABLE) - set(TRIES)), sorted(set(TRIES) - set(TABLE))
    assert not missing and not gone, f"tries.py has nothing for {missing}, and names what is no command: {gone}"


def nobody_without_a_grant_gets_an_answer():
    chat = CHATS["exec"]
    for token in ["", "FAKEtoken", chat.token[:-1], chat.refresh, chat.client]:
        for method in ["initialize", "tools/list", "tools/call"]:
            status, said = chat.rpc(method, {"name": "moi_read", "arguments": {"command": "status"}}, token=token or " ")
            assert status == 401 and "result" not in said, (token, method, status, said)
    # the user's own cookie is worth nothing here
    status, _, said = P.ask("POST", "/mcp", {"jsonrpc": "2.0", "id": 1, "method": "tools/list"})
    assert status == 401, said


def a_grant_sees_the_tools_of_its_level():
    for n, level in enumerate(LEVELS):
        _, said = CHATS[level].rpc("tools/list")
        assert {t["name"] for t in said["result"]["tools"]} == {t for t, needs in TOOLS.items() if n >= needs}, level
        for tool, needs in TOOLS.items():
            if n < needs:
                refused = CHATS[level].call(tool, command="touch /root/never", plan="x")
                assert refused.error and "is not a tool this grant may call" in refused.words, (level, tool, refused.words)
        listed = {c["command"].removeprefix("moi "): c for c in CHATS[level].call("moi_commands")["commands"]}
        assert set(listed) <= set(TABLE), (level, set(listed) - set(TABLE))
        assert all(row["tier"] == TABLE[path]["tier"] for path, row in listed.items())
        # each row says what this grant lacks for it, and nothing where it lacks nothing
        runs = {"read"} if n < 2 else {"read", "write", "waits"}
        assert all(("needs" not in row) == (row["tier"] in runs) for row in listed.values()), (level, listed)


def one(path, line):
    """What each grant gets for one command. Yields what is wrong."""
    row, how = TABLE[path], TRIES[path]
    tier = how.tier or row["tier"]
    for n, level in enumerate(LEVELS):
        chat = CHATS[level]
        about = chat.call("moi_commands", command=path)
        if about.error or "Usage:" not in about["help"]:
            yield f"{level}: moi_commands says {about.words[:100]!r}"
        read = chat.read(line)
        if tier == "read":
            if read.error and not (how.says and how.says in f"{read.words} {read.get('error')}"):
                yield f"{level}: not read: {read.words.splitlines()[0][:200]} {read.get('error')} {str(read.get('answer'))[:200]}"
            if not read.error and how.says:
                yield f"{level}: read, and tries.py says it answers {how.says!r}"
        elif not read.error or not ("changes something" in read.words or tier == "not a tool"):
            yield f"{level}: moi_read of what changes something: {read.words[:200]}"
        plan = chat.plan(line)
        if n == 0 or tier == "not a tool":
            if not plan.error or not ("not a tool this grant" in plan.words or "not offered here" in plan.words):
                yield f"{level}: a plan it may not have: {plan.words[:200]}"
            continue
        if tier == "read":
            continue
        # one that ends with an error is a no, and still says how far it came
        if plan.error and "plan" not in plan:
            yield f"{level}: no plan: {plan.words[:300]}"
            continue
        plan_is = plan["plan"]
        if plan_is["error"] and not (how.says and how.says in plan_is["error"]):
            yield f"{level}: its plan ends with {plan_is['error'][:300]!r}"
        if plan_is["tier"] != tier:
            yield f"{level}: its plan is {plan_is['tier']} ({plan_is['waits']}), not {tier}"
        if n == 1:
            applied = chat.apply(plan)
            if not applied.error or "not a tool this grant" not in applied.words:
                yield f"{level}: applied: {applied.words[:200]}"
        elif tier == "waits" and not plan_is["error"]:
            applied = chat.apply(plan)
            if "waiting" not in applied:
                yield f"{level}: it does not wait: {applied.words[:300]}"
                continue
            no(P, applied["waiting"], "not now")
            told = chat.wait(applied["waiting"], 30)
            if told.get("state") != "denied" or told.get("reason") != "not now":
                yield f"{level}: after a no: {told.words[:200]}"


def every_command_with_every_grant():
    wrong, before = [], server(quick=True)
    for path in sorted(set(TABLE) & set(TRIES)):
        how, found = TRIES[path], []
        started = time.time()
        try:
            line = ready(how)
            if how.first:
                before = server(quick=True)
            found = list(one(path, line))
        except AssertionError as e:
            found = [str(e)[:900]]
        after = server(quick=True)
        found += [f"the server moved: {what}" for what in moved(before, after)]
        before = after
        if how.last:
            sh(how.last, check=False)
            before = server(quick=True)
        took = time.time() - started
        print(f"  {'FAIL' if found else 'ok  '}  moi {TRIES[path].line}{f' ({took:.0f} s)' if took > 5 else ''}", flush=True)
        for line in found:
            print(f"          {line}", flush=True)
        wrong += [f"{path}: {found[0][:300]}"] if found else []
    assert not wrong, "\n      ".join([f"{len(wrong)} of {len(TABLE)}", *wrong])


main([every_command_has_something_to_try, nobody_without_a_grant_gets_an_answer, a_grant_sees_the_tools_of_its_level, every_command_with_every_grant])

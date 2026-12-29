#!/usr/bin/env python3
"""What the user answers on the test server (testserver.toml), and what that lets a chat do: a yes, a no, no
answer, a server that changed meanwhile, windows, the end of a grant, and the passcode. The answers come from the
phone (phone.py) through the app's own pages; time passes by moving the clock of one row in moi.db.

    testserver-answers.py [a check's name …]
"""
import json
import shlex
import time

from chat import Chat
from phone import PASSCODE, Phone, good
from testserver import PHONE, db, main, moi, moved, no, page, phone, server, sh, until, yes

P = phone()
WRITE, EXEC = Chat(P, "write", "answers write"), Chat(P, "exec", "answers exec")
PORT = "firewall open 8097"


def asked(chat, line):
    """A plan of `line`, applied: the id of the approval it waits for."""
    plan = chat.plan(line)
    assert not plan.error and plan["plan"]["tier"] == "waits", plan.words
    said = chat.apply(plan)
    assert "waiting" in said, said.words
    return said["waiting"]


def is_open():
    return "8097" in moi("firewall status")


def grant_of(chat):
    return db("SELECT id FROM mcp_grants WHERE client = ?1", chat.client)[0][0]


def closed():
    if is_open():
        moi("firewall close 8097")


def a_yes_makes_exactly_the_plan_once():
    before = server()
    approval = asked(WRITE, PORT)
    assert WRITE.wait(approval, 2)["state"] == "waiting" and not moved(before, server()), "it changed something before the yes"
    # nothing but the passkey's answer for this approval, on this page, is a yes
    shown = page(P, approval)["shown"]
    for proof in (None, P.proof("signin"), P.proof("undo:0000")):
        assert P.ask("POST", "/api/v1/act", {"what": "approve", "about": {"id": approval, "shown": shown}, "proof": proof})[0] == 403, proof
    assert P.tries("approve", {"id": approval, "shown": "FAKE"}, f"approve:{approval}")[0] != 200, "a yes to a plan the page did not show"
    assert not is_open()
    proof = P.proof(f"approve:{approval}")
    body = {"what": "approve", "about": {"id": approval, "shown": shown}, "proof": proof}
    good(P.ask("POST", "/api/v1/act", body))
    said = WRITE.wait(approval)
    assert said["state"] == "done" and said["approved"] and is_open(), said.words
    # the same answer again, and another to what was answered
    assert P.ask("POST", "/api/v1/act", body)[0] == 403
    assert P.ask("GET", f"/api/v1/challenge?purpose=approve%3A{approval}")[0] == 403
    # the plan was used: it is not applied twice
    closed()


def a_no_is_told_with_its_reason():
    before = server()
    approval = asked(WRITE, PORT)
    no(P, approval, "ports stay closed today")
    said = WRITE.wait(approval, 30)
    assert (said["state"], said["reason"]) == ("denied", "ports stay closed today"), said.words
    assert P.ask("GET", f"/api/v1/challenge?purpose=approve%3A{approval}")[0] == 403, "a yes after the no"
    assert not moved(before, server())


def no_answer_in_time_is_a_no():
    before = server()
    approval = asked(WRITE, PORT)
    db("UPDATE mcp_approvals SET until = ?1 WHERE id = ?2", int(time.time()) - 1, approval)
    said = until("the approval ran out", lambda: (s := WRITE.wait(approval, 1)).get("state") == "expired" and s)
    assert "nothing changed" in said.words
    assert P.ask("GET", f"/api/v1/challenge?purpose=approve%3A{approval}")[0] == 403
    # a plan runs out too
    plan = WRITE.plan("boot add /opt/services/homepage")
    db("UPDATE mcp_plans SET until = ?1 WHERE id = ?2", int(time.time()) - 1, plan["plan"]["id"])
    assert WRITE.apply(plan).get("expired") is True
    assert not moved(before, server())


def a_server_that_changed_is_asked_about_anew():
    moi("route add mailpit --name post --yes")
    try:
        approval = asked(WRITE, "route remove post.moi-e2e.test")
        # (its sign-in at Cloudflare goes, so there is less to remove than the plan says)
        moi("route edit post.moi-e2e.test --who anyone --yes")
        first = page(P, approval)["shown"]
        yes(P, approval)
        # nothing was removed, and the page has the plan as it is now
        until("the plan as it is now waits", lambda: page(P, approval)["shown"] != first)
        assert "post.moi-e2e.test" in moi("route list"), "it was removed on an old yes"
        assert P.tries("approve", {"id": approval, "shown": first}, f"approve:{approval}")[0] != 200, "a yes to the old plan"
        yes(P, approval)
        assert WRITE.wait(approval)["state"] == "done" and "post.moi-e2e.test" not in moi("route list")
    finally:
        sh("moi route remove post.moi-e2e.test", check=False)
    # a change that waits for nobody is not made on an old plan either
    plan = WRITE.plan("boot add /opt/services/homepage")
    moi("boot add /opt/services/homepage")
    said = WRITE.apply(plan)
    said = WRITE.wait(said["id"]) if said.get("state") == "waiting" else said
    assert said["state"] == "changed", said.words
    moi("boot remove /opt/services/homepage --json", check=False)


def one_chat_has_nothing_of_another():
    other = Chat(P, "exec", "answers other")
    plan = WRITE.plan("boot add /opt/services/homepage")
    assert "another grant" in other.apply(plan).words
    approval = asked(WRITE, PORT)
    assert "another grant" in other.call("moi_wait", id=approval, seconds=1).words
    no(P, approval)
    P.act("mcp revoke", {"grant": grant_of(other)})


def a_write_window_lets_through_what_the_table_says():
    approval = asked(WRITE, PORT)
    yes(P, approval, hours=1)
    assert WRITE.wait(approval)["state"] == "done" and is_open()
    closed()
    try:
        said = WRITE.apply(WRITE.plan(PORT))
        said = WRITE.wait(said["id"]) if said.get("state") == "waiting" else said
        assert said["state"] == "done" and "write window" in said.words + str(said.get("window")) or said.get("window") is True, said.words
        closed()
        # root, a secret, data, an undo and the user's own answer still ask
        for line in ("ssh authorize 'ssh-ed25519 AAAAC3NzaC1lZDI1NTE5AAAAIFAKEFAKEFAKEFAKEFAKEFAKEFAKEFAKEFAKEFAKEFAK e2e'", "secret set e2e_key",
                     "archive clean", "data fungible /srv/backups", "boot remove /opt/services/owner"):
            no(P, asked(WRITE, line))
        # another chat has none
        no(P, asked(EXEC, PORT))
        # an hour more, and its end
        P.act("window more", {"grant": grant_of(WRITE)}, f"window more:{grant_of(WRITE)}")
    finally:
        P.act("window end", {"grant": grant_of(WRITE), "kind": "writes"})
    no(P, asked(WRITE, PORT))
    # one that ended by its time is as closed
    approval = asked(WRITE, PORT)
    yes(P, approval, hours=1)
    WRITE.wait(approval)
    closed()
    db("UPDATE mcp_windows SET until = ?1 WHERE closed IS NULL", int(time.time()) - 1)
    no(P, asked(WRITE, PORT))


def root_waits_and_a_root_window_opens_it():
    sh("rm -f /root/was-root")
    said = EXEC.call("moi_exec", command="id -u > /root/was-root; echo made")
    assert "waiting" in said and not sh("cat /root/was-root", check=False), said.words
    yes(P, said["waiting"])
    done = EXEC.wait(said["waiting"])
    assert done["state"] == "done" and done["exit"] == 0 and "made" in done["output"] and sh("cat /root/was-root") == "0\n", done.words
    no(P, EXEC.call("moi_exec", command="rm /root/was-root")["waiting"])
    assert sh("cat /root/was-root") == "0\n"
    # only an exec grant gets one, and only from the user
    assert P.tries("window root", {"grant": grant_of(WRITE), "hours": 1}, f"window root:{grant_of(WRITE)}:1")[0] != 200
    assert P.tries("window root", {"grant": grant_of(EXEC), "hours": 1})[0] == 403
    grant = grant_of(EXEC)
    P.act("window root", {"grant": grant, "hours": 1}, f"window root:{grant}:1")
    done = EXEC.call("moi_exec", command="echo out; echo err >&2; exit 7")
    assert done["state"] == "failed" and done["exit"] == 7 and "out" in done["output"] and "err" in done["output"], done.words
    done = EXEC.call("moi_exec", command="cat /etc/hostname", where="container:notes")
    assert done["state"] == "done" and done["output"].strip() == sh("docker inspect -f '{{.Config.Hostname}}' notes").strip(), done.words
    # its own time limit
    done = EXEC.call("moi_exec", command="sleep 60", seconds=2)
    done = EXEC.wait(done["id"]) if done.get("state") == "waiting" else done
    assert done["state"] == "stopped" and "time limit" in done["output"], done.words
    # a command cannot take the server's memory with it
    done = EXEC.call("moi_exec", command="python3 -c 'x = bytearray(2300 * 1024 * 1024); print(len(x))'", seconds=50)
    done = EXEC.wait(done["id"]) if done.get("state") == "waiting" else done
    assert done["state"] == "stopped" and "memory" in done["output"], done.words
    # that was its own limit: nobody is alerted that the server has no memory left
    assert "lack of memory" not in sh("moi check", check=False)
    # the end of the window stops what runs
    running = EXEC.call("moi_exec", command="echo $$ > /root/long-pid; sleep 300", seconds=1800)
    assert running["state"] == "waiting", running.words
    P.act("window end", {"grant": grant, "kind": "root"})
    done = EXEC.wait(running["id"], 60)
    assert done["state"] == "stopped", done.words
    assert not sh("ps -o pid= -p $(cat /root/long-pid)", check=False).strip(), "the command goes on"
    no(P, EXEC.call("moi_exec", command="true")["waiting"])


def a_grant_that_ended_is_worth_nothing():
    chat = Chat(P, "exec", "answers ends")
    grant = grant_of(chat)
    approval = asked(chat, PORT)
    P.act("window root", {"grant": grant, "hours": 1}, f"window root:{grant}:1")
    running = chat.call("moi_exec", command="echo $$ > /root/long-pid; sleep 300", seconds=1800)
    assert running["state"] == "waiting"
    P.act("mcp revoke", {"grant": grant})
    assert chat.rpc("tools/list")[0] == 401
    assert P.ask("POST", "/oauth/token", f"grant_type=refresh_token&refresh_token={chat.refresh}&client_id={chat.client}".encode(),
                 {"content-type": "application/x-www-form-urlencoded"}, signed_in=False)[0] == 400
    until("its command stopped", lambda: not sh("ps -o pid= -p $(cat /root/long-pid)", check=False).strip())
    # what it had asked for is not made any more
    assert P.tries("approve", {"id": approval, "shown": page(P, approval)["shown"]}, f"approve:{approval}")[0] != 200
    assert not is_open()
    # a refresh token used twice ends its grant
    chat = Chat(P, "read", "answers twice")
    old = {"grant_type": "refresh_token", "refresh_token": chat.refresh, "client_id": chat.client}
    chat.take(old)
    assert chat.rpc("ping")[0] == 200
    again = "&".join(f"{k}={v}" for k, v in old.items()).encode()
    assert P.ask("POST", "/oauth/token", again, {"content-type": "application/x-www-form-urlencoded"}, signed_in=False)[0] == 400
    assert chat.rpc("ping")[0] == 401


def the_passcode_does_what_a_passkey_does_and_makes_everybody_wait():
    kept = Phone(file=PHONE)
    guest, other = Phone(kept.at, kept.origin), Phone(kept.at, kept.origin)

    def types(who, digits):
        answer = who.ask("POST", "/api/v1/signin", {"passcode": digits})
        if "set-cookie" in answer[1]:
            who.cookie = answer[1]["set-cookie"].split(";")[0]
        return answer

    def approves(approval, proof):
        return guest.ask("POST", "/api/v1/act", {"what": "approve", "about": {"id": approval, "shown": page(guest, approval)["shown"]}, "proof": proof})

    assert good(types(guest, PASSCODE))["ok"]
    approval = asked(WRITE, PORT)
    said = approves(approval, None)
    assert said[0] == 403 and said[2]["error"]["code"] == "needs_proof", said
    good(approves(approval, {"passcode": PASSCODE}))
    assert WRITE.wait(approval)["state"] == "done" and is_open()
    closed()
    # the wrong ones of everybody count together, and then the right one waits too, for 30 seconds
    for who in (guest, other, guest, other):
        said = types(who, "111111")
        assert said[0] == 403 and said[2]["error"]["code"] == "wrong_passcode", said
    said = types(other, "111111")
    assert said[0] == 429 and 25 <= int(said[1]["retry-after"]) <= 30, said
    assert types(Phone(kept.at, kept.origin), PASSCODE)[0] == 429, "a new browser starts over"
    # a restart forgets nothing, and who is signed in goes on
    sh("systemctl restart moi")
    until("moi answers again", lambda: P.ask("GET", "/api/v1/state")[0] == 200, 60)
    assert types(guest, PASSCODE)[0] == 429
    P.sign_in()
    db("UPDATE mcp_secrets SET locked_until = ?1 WHERE name = 'passcode'", int(time.time()) - 1)
    assert good(types(guest, PASSCODE))["ok"]
    # it starts from nothing again
    assert types(other, "111111")[2]["error"]["code"] == "wrong_passcode"
    assert good(types(other, PASSCODE))["ok"]


def a_session_answers_by_hand():
    def hand(*said):
        out = sh(shlex.join(["python3", "/root/testserver-hand.py", *said])).strip().splitlines()
        return [json.loads(line) for line in out]

    approval = asked(WRITE, PORT)
    assert approval in [a["id"] for a in hand("waiting")]
    hand("no", approval, "not", "by hand")
    said = WRITE.wait(approval)
    assert "not by hand" in said.words and not is_open() and approval not in [a["id"] for a in hand("waiting")], said.words
    approval = asked(WRITE, PORT)
    hand("yes", approval)
    assert WRITE.wait(approval)["state"] == "done" and is_open()
    closed()
    # a token for a grant, and root for it
    given = hand("token", "exec")[0]
    ask = lambda: json.loads(sh(shlex.join([
        "curl", "-sS", given["at"], "-H", f"Host: {given['host']}", "-H", f"Authorization: Bearer {given['token']}", "-H", "Content-Type: application/json",
        "-d", json.dumps({"jsonrpc": "2.0", "id": 1, "method": "tools/call", "params": {"name": "moi_exec", "arguments": {"command": "id -u"}}})])))["result"]["structuredContent"]
    waits = ask()["waiting"]
    hand("no", waits)
    hand("root", "1")
    assert ask()["output"].strip() == "0"


def what_a_chat_did_is_written_down():
    calls = [row[0] for row in db("SELECT outcome FROM mcp_calls ORDER BY at DESC LIMIT 400")]
    for outcome in ("approved by you", "denied by you: ports stay closed today", "ran out unanswered", "you opened root for 1 h", "waits for the user"):
        assert outcome in calls, (outcome, sorted(set(calls)))


main([a_yes_makes_exactly_the_plan_once, a_no_is_told_with_its_reason, no_answer_in_time_is_a_no, a_server_that_changed_is_asked_about_anew,
      one_chat_has_nothing_of_another, a_write_window_lets_through_what_the_table_says, root_waits_and_a_root_window_opens_it,
      a_grant_that_ended_is_worth_nothing, the_passcode_does_what_a_passkey_does_and_makes_everybody_wait, a_session_answers_by_hand, what_a_chat_did_is_written_down])

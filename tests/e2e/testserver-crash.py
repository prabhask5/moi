#!/usr/bin/env python3
"""moi in trouble on the test server (testserver.toml): killed in the middle of a change, a full disk, no Docker,
no Cloudflare, no network at all. Each time what a chat is told is held against what the server is: nothing is
half done without moi saying so, no lock is left, and the same change can be made afterwards.

    testserver-crash.py [a check's name …]

Last, it leaves a change and a command running for the reboot; testserver-after.py looks at what became of them.
"""
import json
import time

from chat import Chat
from testserver import db, do, main, moi, phone, server, settled, sh, until, yes

P = phone()
CHAT = Chat(P, "exec", "crash")
ADD = "route add mailpit --name crash --yes"
NAME = "crash.moi-e2e.test"


def moi_is_back():
    until("moi runs again", lambda: sh("systemctl is-active moi.service", check=False).strip() == "active", 60)
    until("moi answers again", lambda: P.ask("GET", "/api/v1/state")[0] == 200, 60)


def unlocked():
    """Nobody holds moi's change lock: a change at the terminal goes through at once."""
    started = time.time()
    moi("keep moi-e2e-nothing", check=False)
    assert time.time() - started < 30, "a lock was left"


def back_again(before, changes):
    """Take back what the job says it made, the last first; what is still not as it was."""
    import re
    for text in reversed([c["undo"] for c in changes if c.get("undo")]):
        if command := re.search(r"`(moi [^`]+)`", text):
            sh(command[1] + (" --yes" if command[1].startswith("moi undo ") else ""), check=False)
    return settled(before)


def killed_in_the_middle_of_a_change():
    wrong = []
    for made in (0, 1, 2):
        before = server()
        plan = CHAT.plan(ADD)
        assert not plan.error and plan["plan"]["tier"] == "write", plan.words
        # asked without waiting for the answer: it never comes
        import threading
        threading.Thread(target=lambda: quiet(lambda: CHAT.apply(plan)), daemon=True).start()
        job = until("the change began", lambda: db("SELECT id, changes FROM mcp_jobs WHERE state = 'running' AND kind = 'apply'"), 60)[0][0]
        end = time.time() + 60
        while time.time() < end:
            state, changes = db("SELECT state, changes FROM mcp_jobs WHERE id = ?1", job)[0]
            if state != "running" or len(json.loads(changes)) >= made:
                break
        sh("systemctl kill --signal=KILL moi.service", check=False)
        moi_is_back()
        said = CHAT.wait(job, 60)
        if said.get("state") == "done":
            print(f"    after {made}: it had ended before", flush=True)
        elif said.get("state") != "stopped":
            wrong.append(f"after {made} changes the job is {said.get('state')}: {said.words[:300]}")
        unlocked()
        left = back_again(before, said.get("changes") or [])
        # what it had made and not yet written down: moi knows whose it is, says so, and one command ends it
        if left and f"{NAME} was left halfway" in moi("cloudflare status", check=False):
            print(f"    after {made}: moi says that the name was left halfway", flush=True)
            moi(f"route remove {NAME}")
            left = settled(before)
        if left:
            wrong.append(f"after {made} changes, killed: {len(said.get('changes') or [])} are told, and these are left: {left}")
        # the same again is made whole, and goes whole
        whole = do(CHAT, P, ADD)
        if whole.get("state") != "done":
            wrong.append(f"after {made}: the same change again ends with {whole.words[:400]}")
        sh(f"moi route remove {NAME}", check=False)
        if left := settled(before):
            wrong.append(f"after {made}: made again and removed, these are left: {left}")
    assert not wrong, "\n      ".join(wrong)


def quiet(what):
    try:
        what()
    except Exception:  # moi was killed while it answered
        pass


def a_full_disk():
    before = server()
    ran = sh("systemctl show -p MainPID --value moi.service").strip()
    planned = CHAT.plan(ADD)
    assert not planned.error, planned.words
    sh("df --output=avail -B1 / | tail -n 1 | xargs -I{} fallocate -l {} /root/fill || true; dd if=/dev/zero of=/root/fill2 bs=1M || true", check=False)
    try:
        assert int(sh("df --output=avail -B1M / | tail -n 1")) == 0
        late = CHAT.apply(planned)  # planned with room, applied without
        told = [("planned before", late.get("state"), late.words.split("\n")[0][:300])]
        assert late.get("state") not in ("done", "running", "applying"), late.words
        for line in (ADD, "backup", "secret unset kuma_password"):
            plan = CHAT.plan(line)
            if plan.error:
                told.append((line, plan.words.split("\n")[0]))
                continue
            said = CHAT.apply(plan)
            if "waiting" in said:
                yes(P, said["waiting"])
                said = CHAT.wait(said["waiting"], 60)
            told.append((line, said.get("state"), (said.get("output") or said.words).strip().split("\n")[-1][:300]))
        for one in told:
            print("   ", one, flush=True)
        # the daemon is what tells of a full disk: it runs on, and comes up again too
        runs = sh("systemctl show -p MainPID --value moi.service").strip()
        assert runs == ran, f"moi ended on a full disk: it was {ran}, and is {runs}"
        sh("systemctl restart moi.service")
        moi_is_back()
        said = moi("check storage; moi status; moi audit > /dev/null", check=False)
        assert "% full)" in said, f"the check does not say that the disk is full: {said[:600]}"
    finally:
        sh("rm -f /root/fill /root/fill2")
    moi_is_back()
    unlocked()
    assert db("PRAGMA integrity_check") == [("ok",)]
    moi("config check > /dev/null")
    left = settled(before)
    if left:
        sh(f"moi route remove {NAME}", check=False)
    assert not left, left


def without_docker():
    before = server()
    sh("systemctl stop docker.socket docker.service")
    try:
        assert not CHAT.read("status").error
        for line in ("apps restart notes", ADD):
            plan = CHAT.plan(line)
            said = plan if plan.error or plan["plan"]["error"] else do(CHAT, P, line)
            words = f"{said.words} {(said.get('plan') or {}).get('error')} {said.get('output')}"
            assert said.get("state") != "done", f"`moi {line}` says it is done"
            assert "ocker" in words, f"`moi {line}` does not say that Docker is away: {words[:500]}"
    finally:
        sh("systemctl start docker.socket docker.service")
    until("the apps run again", lambda: "notes" in sh("docker ps --format '{{.Names}}'", check=False), 90)
    unlocked()
    assert not (left := settled(before, seconds=120)), left


def without_cloudflare():
    before = server()
    sh("systemctl stop fake-cloudflare.service")
    try:
        plan = CHAT.plan(ADD)
        said = plan if plan.error or plan["plan"]["error"] else do(CHAT, P, ADD)
        words = f"{said.words} {(said.get('plan') or {}).get('error')} {said.get('output')}"
        assert said.get("state") != "done" and "loudflare" in words, words[:600]
    finally:
        sh("systemctl start fake-cloudflare.service")
    until("the stand-in answers", lambda: sh("curl -fsS http://127.0.0.1:8787/client/v4/state", check=False), 30)
    unlocked()
    assert not (left := settled(before)), left


def without_a_network():
    before = server()
    link = sh("ip -o route show default | sed 's/.* dev \\([^ ]*\\).*/\\1/' | head -n 1").strip()
    sh(f"ip link set {link} down")
    try:
        assert not CHAT.read("status").error and not CHAT.read("check").words == ""
        said = do(CHAT, P, "monitors mute notes --for 1h")
        assert said["state"] == "done", said.words
        assert do(CHAT, P, "monitors unmute notes")["state"] == "done"
        plan = CHAT.plan("updates now")
        print("    updates now:", (plan["plan"]["output"] or plan.words).strip().split("\n")[0][:300], flush=True)
    finally:
        sh(f"ip link set {link} up; systemctl restart systemd-networkd NetworkManager", check=False)
    until("the way out is back", lambda: sh("curl -fsS -m 5 $OUTSIDE", check=False), 90)
    unlocked()
    assert not (left := settled(before, seconds=120)), left


def something_runs_when_the_machine_goes():
    grant = db("SELECT id FROM mcp_grants WHERE client = ?1", CHAT.client)[0][0]
    P.act("window root", {"grant": grant, "hours": 1}, f"window root:{grant}:1")
    running = CHAT.call("moi_exec", command="sleep 1700", seconds=1750)
    assert running["state"] == "waiting", running.words
    approval = CHAT.apply(CHAT.plan("firewall open 8096"))["waiting"]
    with open("/root/crash.json", "w") as f:
        json.dump({"chat": CHAT.kept(), "job": running["id"], "approval": approval, "server": server()}, f)


main([killed_in_the_middle_of_a_change, a_full_disk, without_docker, without_cloudflare, without_a_network, something_runs_when_the_machine_goes])

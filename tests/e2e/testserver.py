"""What the checks of the test server share (testserver.toml): the server's terminal, the phone that is let in,
one chat for each grant, what the server is at a moment, and what to try each command with.

Everything a chat does goes through /mcp and everything the user answers through the app's own pages, as from
outside; the terminal only prepares and looks."""
import json
import os
import re
import sqlite3
import subprocess
import sys
import time

from chat import LEVELS, Chat
from phone import Phone, good

PHONE = "/root/phone.json"
DB = "/var/lib/moi/moi.db"
CLOUDFLARE = "http://127.0.0.1:8787/client/v4"
os.environ.setdefault("MOI_CF_API_URL", CLOUDFLARE)


def sh(line, check=True, limit=900):
    done = subprocess.run(["bash", "-o", "pipefail", "-c", line], capture_output=True, text=True, timeout=limit)
    if check and done.returncode != 0:
        raise AssertionError(f"{line}: exit {done.returncode}\n{done.stdout[-2000:]}{done.stderr[-2000:]}")
    return done.stdout


def moi(line, check=True):
    return sh(f"moi {line}", check)


def db(line, *values):
    """One question to moi.db, or one row changed in it to let time pass."""
    with sqlite3.connect(DB, timeout=30) as c:
        return c.execute(line, values).fetchall()


def until(what, is_so, seconds=60):
    end = time.time() + seconds
    while True:
        if seen := is_so():
            return seen
        assert time.time() < end, f"not within {seconds} s: {what}"
        time.sleep(0.5)


# ---- what the server is

def files():
    """The configuration moi or an app writes, by its hash; what apps and logs write all the time is not in it."""
    found = {}
    for line in sh("find /etc /opt /srv /root/.ssh /home -xdev -type f "
                   r"\( -path '/etc/*' -o -name '*.y*ml' -o -name '*.toml' -o -name '*.env' -o -name '*.css' -o -name '*.js' -o -path '*/.ssh/*' \) "
                   "-size -1024k -print0 | sort -z | xargs -0 sha256sum", check=False).splitlines():
        digest, _, path = line.partition("  ")
        found[path] = digest[:12]
    # not by its file, into which cron writes the time
    found["crontab"] = sh("crontab -l", check=False).splitlines()
    # what starts at boot, and all else that is a link
    for line in sh("find /etc -xdev -type l -printf '%p %l\\n'").splitlines():
        path, _, to = line.partition(" ")
        found[path] = f"→ {to}"
    # moi.toml by what it says, each default written out: `demo = false` is what no line of it was
    found.pop("/etc/moi/moi.toml", None)
    found["moi.toml"] = sh("moi config check 2> /dev/null", check=False).splitlines()
    return found


def rows(table, columns):
    """The rows of a table of moi.db, without the time that stands in what moi noted, and what is noted of nothing."""
    return sorted(row for row in (re.sub(r'"at":\d+', '"at":…', " ".join(str(v) for v in row)) for row in db(f"SELECT {columns} FROM {table}")) if not row.endswith((" {}", " []")))


def routes():
    """What moi was told of each name, without what it saw of it since."""
    book = json.loads((db("SELECT value FROM settings WHERE key = 'routes'") or [("{}",)])[0][0])
    names = [{k: v for k, v in name.items() if k != "problem"} for name in book.get("names", [])]
    return {"names": names, **{k: book.get(k) for k in ("off", "on", "labels", "ports")}}


def cloudflare():
    """The account, without what was asked of it and who is connected to it at the moment."""
    account = json.loads(sh(f"curl -fsS {CLOUDFLARE}/state", check=False) or '{"result": {}}')["result"]
    account.pop("requests", None)
    for tunnel in account.get("tunnels", []):
        tunnel.pop("connectors", None)
    return account


def server(quick=False):
    """Everything a command could have changed, a part at a time: what two moments of the server are compared by."""
    is_now = {
        "files": files(),
        "containers": sorted(sh("docker ps -a --format '{{.Names}} {{.Image}} {{.State}}'").splitlines()),
        "volumes": sorted(sh("docker volume ls -q; docker network ls --format '{{.Name}}'").splitlines()),
        "units": sorted(sh("systemctl list-unit-files --state=enabled --no-legend --no-pager | awk '{print $1}'").split()),
        # a container gets another address each time Docker starts it
        "firewall": sorted(re.sub(r"\[\d+:\d+\]|172\.\d+\.\d+\.\d+(?=/32|:)", "", r) for r in sh("iptables-save; ip6tables-save", check=False).splitlines() if r[:1] not in "#*C"),
        "cloudflare": cloudflare(),
        "choices": rows("settings", "key, value"),
        "routes": routes(),
        "grants": rows("mcp_grants WHERE name != 'by hand'", "name, level, ended IS NULL"),
        "devices": rows("app_devices", "name") + rows("app_tokens", "name") + rows("passkeys", "id"),
        "quiet": rows("mutes", "app"),
        "links": rows("context_shares", "*"),
    }
    if not quick:
        monitors = json.loads(moi("monitors list --json", check=False) or '{"monitors": []}')["monitors"]
        # up or down is what Kuma saw, and changes by itself; paused is what somebody did
        is_now["monitors"] = [{**m, "status": m["status"] == "paused"} for m in monitors]
        is_now["names"] = json.loads(moi("route list --json", check=False) or "null")
    return is_now


# what is made again gets another id, at Cloudflare and in Uptime Kuma: what it is counts, not its number
ID = re.compile(r'"(?:id|record|app)": ?"?(?:record|apps|policies)?\d+"?')


def flat(value, at=""):
    if isinstance(value, dict):
        for k, v in value.items():
            yield from flat(v, f"{at}/{k}")
    elif isinstance(value, list):
        for v in value:
            text = json.dumps(v, sort_keys=True) if isinstance(v, (dict, list)) else str(v)
            yield f"{at}: {ID.sub('"id": …', text)}", ""
    else:
        yield at, value


def moved(before, after, apart=()):
    """What is not as it was, a line each; `apart` are patterns of what may be."""
    was, now = dict(flat(before)), dict(flat(after))
    lines = [f"- {k} {was[k]}" for k in was if was[k] != now.get(k, object())] + [f"+ {k} {now[k]}" for k in now if now[k] != was.get(k, object())]
    return sorted(line[:400] for line in lines if not any(re.search(p, line) for p in ALWAYS + tuple(apart)))


def settled(before, apart=(), seconds=45):
    """What is not as it was once the daemon and the apps had time to follow."""
    end = time.time() + seconds
    while (lines := moved(before, server(), apart)) and time.time() < end:
        time.sleep(3)
    return lines


# what the daemon writes down of what it saw, each time it looks
ALWAYS = (r"/choices: ([\w.]*\.(standing|stacks|held|synced|given|pushed|pushed_at|pushes|health|cards|seen|looked)|house|routes|updates|apps\.replacing) ",)


# ---- who is there

def phone():
    p = Phone(file=PHONE)
    if p.ask("GET", "/api/v1/state")[0] == 401:
        p.sign_in()
    return p


def chats(p):
    return {level: Chat(p, level) for level in LEVELS}


def page(p, approval):
    return good(p.ask("GET", f"/api/v1/approval/{approval}"))


def yes(p, approval, **more):
    """The user reads the page and approves with the passkey."""
    return p.act("approve", {"id": approval, "shown": page(p, approval)["shown"], **more}, f"approve:{approval}")


def no(p, approval, reason=None):
    return p.act("deny", {"id": approval, "reason": reason})


def commands():
    """The table, as the binary has it: a new command is in it by itself."""
    return {row["command"].removeprefix("moi ").strip(): row for row in json.loads(moi("mcp commands --json"))["commands"]}


def do(chat, p, line, secrets=None, answers=None):
    """A change as a chat makes it: planned, applied, approved by the user where it waits. Its end."""
    plan = chat.plan(line, **(answers or {}))
    assert not plan.error, (line, plan.words)
    assert plan["plan"]["error"] is None, (line, plan["plan"]["error"], plan["plan"]["output"][-1500:])
    said = chat.apply(plan)
    if "waiting" in said:
        typed = {q["id"]: value for q in plan["plan"]["secrets_asked"] for value in [secrets or "FAKE-typed-value"]}
        yes(p, said["waiting"], **({"secrets": typed} if typed else {}))
        approval = said["waiting"]
        while (said := chat.wait(approval, 0)).get("state") == "waiting":
            again = db("SELECT answer FROM mcp_approvals WHERE id = ?1", approval) == [(None,)]
            assert not again, f"`moi {line}` was approved, and waits again: the server is not as the plan has it"
    elif said.get("state") == "waiting":
        said = chat.wait(said["id"])
    return said


def ready(how):
    """What a command needs is made at the terminal; its line, with what that printed last in place of {}."""
    said = sh(how.first).strip().splitlines() if how.first else []
    assert "{}" not in how.line or said, f"nothing was made for `moi {how.line}`"
    return how.line.replace("{}", said[-1] if said else "")


def main(checks):
    """Run each check, say how long it took, and go on after one that fails: a run says everything it found."""
    only = sys.argv[1:]
    failed = []
    for check in checks:
        name = check.__name__
        if only and name not in only:
            continue
        started = time.time()
        try:
            check()
            print(f"ok    {name} ({time.time() - started:.0f} s)", flush=True)
        except Exception as e:  # every failure is told, whatever kind it is
            import traceback
            where = traceback.extract_tb(e.__traceback__)[-1]
            failed.append(name)
            print(f"FAIL  {name} ({time.time() - started:.0f} s) {os.path.basename(where.filename)}:{where.lineno}: {type(e).__name__}: {e}", flush=True)
    if failed:
        # what moi said of itself: why it ended, and its own errors
        print(sh("journalctl -u moi -u moi-app --no-pager -o cat | grep -i 'panick\\|main process\\|failed\\|cannot\\|error' | tail -n 25 | cut -c1-300", check=False), flush=True)
        raise SystemExit(f"{len(failed)} of the checks failed: {', '.join(failed)}")

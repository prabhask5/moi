#!/usr/bin/env python3
"""The test server used by hand (testserver.toml), by a session that has it with `standards machine up testserver`:
a chat's token for a grant, and the user's answers, given with the phone that is let in. Everything here is made up.

    testserver-hand.py token <read|plan|write|exec>   a token for /mcp, for an hour (and where it is)
    testserver-hand.py waiting                        what waits for the user
    testserver-hand.py yes <approval> [<hours>]       approve it, and open a write window with it
    testserver-hand.py no <approval> [<reason>]       deny it
    testserver-hand.py root <hours>                   open root for the last exec token
    testserver-hand.py device                         sign in one browser more, and print its id
"""
import json
import sys

from chat import Chat
from phone import good
from testserver import moi, no, phone, yes

what, about = sys.argv[1], sys.argv[2:]
p = phone()


def grants():
    return json.loads(moi("mcp grants --json"))["grants"]


if what == "token":
    chat = Chat(p, about[0], "by hand")
    print(json.dumps({"token": chat.token, "level": about[0], "at": f"http://{p.at}/mcp", "host": p.rp}))
elif what == "waiting":
    for need in good(p.ask("GET", "/api/v1/state"))["needs"]:
        if need["kind"] == "approval":
            print(json.dumps(need))
elif what == "yes":
    print(json.dumps(yes(p, about[0], **({"hours": int(about[1])} if about[1:] else {}))))
elif what == "no":
    print(json.dumps(no(p, about[0], " ".join(about[1:]) or None)))
elif what == "root":
    # the newest is first
    grant = next(g["id"] for g in grants() if g["name"] == "by hand" and g["level"] == "exec")
    print(json.dumps(p.act("window root", {"grant": grant, "hours": int(about[0])}, f"window root:{grant}:{about[0]}")))
elif what == "device":
    had = {d["id"] for d in json.loads(moi("app devices --json"))["signed_in"]}
    # a browser of its own: the phone stays signed in as it was
    mine, p.cookie = p.cookie, None
    p.sign_in()
    p.cookie = mine
    p.keep()
    print(*[d["id"] for d in json.loads(moi("app devices --json"))["signed_in"] if d["id"] not in had])
else:
    sys.exit(__doc__)

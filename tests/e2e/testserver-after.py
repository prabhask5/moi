#!/usr/bin/env python3
"""The test server after its reboot (testserver.toml): it is as it was, what ran says that it was stopped, and what
waited for the user still waits (testserver-crash.py left both)."""
import json

from chat import Chat
from testserver import main, moi, no, phone, settled, sh, until

with open("/root/crash.json") as f:
    LEFT = json.load(f)
until("moi runs", lambda: sh("systemctl is-active moi.service moi-app.service", check=False).split() == ["active", "active"], 300)
P = phone()
CHAT = Chat.back(P, LEFT["chat"])


def what_ran_was_stopped_and_says_so():
    said = CHAT.wait(LEFT["job"], 60)
    assert said["state"] == "stopped", said.words
    assert not sh("pgrep -f 'sleep 1700'", check=False).strip()


def what_waited_still_waits():
    assert CHAT.wait(LEFT["approval"], 2)["state"] == "waiting"
    no(P, LEFT["approval"])


def the_server_is_as_it_was():
    # which boot it is, and what moi saw of it, are this boot's
    left = settled(LEFT["server"], (r"/choices: (daemon\.boot_id|boot\.(before|came_back)|verify\.result) ",), seconds=300)
    assert not left, left
    said = moi("verify", check=False)
    assert "✗" not in said, said


main([what_ran_was_stopped_and_says_so, what_waited_still_waits, the_server_is_as_it_was])

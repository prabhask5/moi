"""A chat in software, for the end-to-end machines: it signs up at moi's connector as Claude and ChatGPT do,
is let in by a phone (phone.py), and calls the tools at /mcp."""
import hashlib
import json
import os
import time
import urllib.parse

from phone import b64, good

LEVELS = ["read", "plan", "write", "exec"]
BACK = "http://localhost:6274/callback"
FORM = {"content-type": "application/x-www-form-urlencoded"}


class Answer(dict):
    """What a tool answered: its structured content, with `words` for the model and whether it is an error."""

    def __init__(self, result):
        super().__init__(result.get("structuredContent") or {})
        self.words = "\n".join(c.get("text", "") for c in result.get("content", []))
        self.error = result.get("isError") is True


class Chat:
    def __init__(self, phone, level, name=None):
        self.phone, self.level, self.name = phone, level, name or f"e2e {level}"
        client = good(phone.ask("POST", "/oauth/register", {"client_name": self.name, "redirect_uris": [BACK]}, signed_in=False), 201)["client_id"]
        verifier = b64(os.urandom(48))
        form = {"client_id": client, "redirect_uri": BACK, "response_type": "code", "code_challenge_method": "S256", "state": "e2e",
                "code_challenge": b64(hashlib.sha256(verifier.encode()).digest()), "level": level, "days": "1", "name": self.name}
        go = phone.let_in("grant", {"proof": phone.proof(f"grant:{client}"), "form": form})["go"]
        code = urllib.parse.parse_qs(go.split("?", 1)[1])["code"][0]
        self.client = client
        self.take({"grant_type": "authorization_code", "code": code, "redirect_uri": BACK, "client_id": client, "code_verifier": verifier})

    def kept(self):
        """What makes it the same chat after a reboot (`back`)."""
        return {k: getattr(self, k) for k in ("level", "name", "client", "token", "refresh", "until")}

    @classmethod
    def back(cls, phone, kept):
        chat = cls.__new__(cls)
        chat.phone = phone
        chat.__dict__.update(kept)
        return chat

    def take(self, form):
        got = good(self.phone.ask("POST", "/oauth/token", urllib.parse.urlencode(form).encode(), FORM, signed_in=False))
        self.token, self.refresh, self.until = got["access_token"], got["refresh_token"], time.time() + got["expires_in"] - 60

    def rpc(self, method, params=None, token=None):
        """One request at /mcp: (status, JSON)."""
        if token is None and time.time() > self.until:
            self.take({"grant_type": "refresh_token", "refresh_token": self.refresh, "client_id": self.client})
        status, _, said = self.phone.ask("POST", "/mcp", {"jsonrpc": "2.0", "id": 1, "method": method, "params": params or {}},
                                         {"authorization": f"Bearer {token or self.token}"}, signed_in=False)
        return status, said

    def call(self, tool, **args):
        status, said = self.rpc("tools/call", {"name": tool, "arguments": args})
        assert status == 200 and "result" in said, (tool, args, status, said)
        return Answer(said["result"])

    # ---- as a chat goes about it

    def read(self, command):
        return self.looked(self.call("moi_read", command=command))

    def plan(self, command, **answers):
        return self.looked(self.call("moi_plan", command=command, **({"answers": answers} if answers else {})))

    def looked(self, said):
        """What takes longer than a call goes on under an id."""
        return self.wait(said["id"]) if said.get("state") == "waiting" else said

    def apply(self, plan):
        return self.call("moi_apply", plan=plan["plan"]["id"])

    def wait(self, what, limit=900):
        """The end of an approval, a job or a command, however long it takes; the last answer when it does not come."""
        end = time.time() + limit
        while True:
            said = self.call("moi_wait", id=what, seconds=20)
            if said.get("state") != "waiting" or time.time() > end:
                return said

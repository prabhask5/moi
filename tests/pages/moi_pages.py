"""moi's own pages driven as a person and an app would: a fixture server answered by `moi mcp serve
--here`, Chrome with a virtual passkey, and an MCP client. Shared by the flows and the pictures.
ARCHITECTURE.md § The connector (Testing)."""
import asyncio, base64, hashlib, json, os, secrets, shutil, socket, subprocess, sys, time, urllib.parse, urllib.request
from pathlib import Path

ROOT = Path(__file__).resolve().parents[2]
FIXTURE = ROOT / "tests/fixtures/hosts/atlas"
PHONE = {"viewport": {"width": 390, "height": 844}, "device_scale_factor": 2,
         "user_agent": "Mozilla/5.0 (iPhone; CPU iPhone OS 18_0 like Mac OS X) AppleWebKit/605.1.15 (KHTML, like Gecko) Version/18.0 Mobile/15E148 Safari/604.1"}
COMPUTER = {"viewport": {"width": 1280, "height": 800}, "device_scale_factor": 1,
            "user_agent": "Mozilla/5.0 (Macintosh; Intel Mac OS X 15_0) AppleWebKit/605.1.15 (KHTML, like Gecko) Version/18.0 Safari/605.1.15"}


def free_port():
    s = socket.socket(); s.bind(("127.0.0.1", 0)); port = s.getsockname()[1]; s.close(); return port


class Server:
    """A fixture server with the connector on, answering at http://localhost:<port>."""

    def __init__(self, binary=None, extra_config=""):
        self.binary = binary or os.environ.get("MOI_BIN", str(ROOT / "target/debug/moi"))
        self.overlay = Path(os.environ.get("TMPDIR", "/tmp")) / f"moi-pages-{os.getpid()}-{secrets.token_hex(3)}"
        shutil.rmtree(self.overlay, ignore_errors=True)
        (self.overlay / "etc/moi").mkdir(parents=True)
        config = (FIXTURE / "root/etc/moi/moi.toml").read_text()
        (self.overlay / "etc/moi/moi.toml").write_text(config + '\n[mcp]\nenabled = true\nhostname = "moi.example.com"\n' + extra_config)
        self.port = free_port()
        self.origin = f"http://localhost:{self.port}"
        self.env = dict(os.environ, MOI_ROOT=str(FIXTURE), MOI_ROOT_OVERLAY=str(self.overlay))
        self.proc = subprocess.Popen([self.binary, "mcp", "serve", "--listen", f"127.0.0.1:{self.port}", "--here", self.origin],
                                     env=self.env, stdout=subprocess.PIPE, stderr=subprocess.STDOUT)
        for _ in range(100):
            try:
                urllib.request.urlopen(f"{self.origin}/health", timeout=1); break
            except Exception:
                time.sleep(0.05)

    def moi(self, *args, stdin=None):
        return subprocess.run([self.binary, *args], env=self.env, input=stdin, capture_output=True, text=True)

    def setup_link(self):
        out = self.moi("mcp", "passkey").stdout
        return out.split("/setup/")[1].split()[0]

    def stop(self):
        self.proc.kill()
        shutil.rmtree(self.overlay, ignore_errors=True)


def http(method, url, body=None, headers=None, form=False):
    data = None
    h = dict(headers or {})
    if body is not None:
        if form:
            data = urllib.parse.urlencode(body).encode(); h["Content-Type"] = "application/x-www-form-urlencoded"
        else:
            data = json.dumps(body).encode(); h["Content-Type"] = "application/json"
    req = urllib.request.Request(url, data=data, method=method, headers=h)
    class NoRedirect(urllib.request.HTTPRedirectHandler):
        def redirect_request(self, *a, **k): return None
    opener = urllib.request.build_opener(NoRedirect)
    try:
        r = opener.open(req, timeout=90)
        return r.status, dict(r.headers), r.read()
    except urllib.error.HTTPError as e:
        return e.code, dict(e.headers), e.read()


class App:
    """An MCP client, as Claude or ChatGPT is one: signs up, sends the user to sign in, calls tools."""

    def __init__(self, server, name="Claude"):
        self.s, self.name = server, name
        self.redirect = "https://claude.example/api/mcp/auth_callback"
        status, _, body = http("POST", f"{server.origin}/oauth/register", {"client_name": name, "redirect_uris": [self.redirect]})
        assert status == 201, body
        self.client = json.loads(body)["client_id"]
        self.verifier = base64.urlsafe_b64encode(secrets.token_bytes(48)).rstrip(b"=").decode()
        self.challenge = base64.urlsafe_b64encode(hashlib.sha256(self.verifier.encode()).digest()).rstrip(b"=").decode()
        self.state = secrets.token_hex(8)
        self.token = None
        self.next_id = 1

    def authorize_url(self):
        q = {"response_type": "code", "client_id": self.client, "redirect_uri": self.redirect, "code_challenge": self.challenge,
             "code_challenge_method": "S256", "state": self.state, "scope": "moi"}
        return f"{self.s.origin}/oauth/authorize?" + urllib.parse.urlencode(q)

    def swap(self, redirected):
        q = urllib.parse.parse_qs(urllib.parse.urlparse(redirected).query)
        assert q["state"][0] == self.state
        status, _, body = http("POST", f"{self.s.origin}/oauth/token", {"grant_type": "authorization_code", "code": q["code"][0],
                                "redirect_uri": self.redirect, "client_id": self.client, "code_verifier": self.verifier}, form=True)
        assert status == 200, body
        t = json.loads(body); self.token, self.refresh = t["access_token"], t["refresh_token"]
        return t

    def rpc(self, method, params=None, token=None):
        self.next_id += 1
        status, headers, body = http("POST", f"{self.s.origin}/mcp", {"jsonrpc": "2.0", "id": self.next_id, "method": method, "params": params or {}},
                                     {"Authorization": f"Bearer {token or self.token}", "Accept": "application/json, text/event-stream"})
        return status, headers, (json.loads(body) if body else None)

    def call(self, tool, **args):
        status, _, body = self.rpc("tools/call", {"name": tool, "arguments": args})
        assert status == 200, body
        return body["result"]


async def browser(p, look=PHONE, dark=False, still=False):
    b = await p.chromium.launch(executable_path=os.environ.get("CHROME", "/usr/bin/google-chrome"))
    ctx = await b.new_context(**look, color_scheme="dark" if dark else "light", reduced_motion="reduce" if still else "no-preference")
    page = await ctx.new_page()
    page.errors = []
    page.on("pageerror", lambda e: page.errors.append(str(e)))
    page.on("console", lambda m: page.errors.append(m.text) if m.type == "error" else None)
    cdp = await ctx.new_cdp_session(page)
    await cdp.send("WebAuthn.enable")
    auth = await cdp.send("WebAuthn.addVirtualAuthenticator", {"options": {"protocol": "ctap2", "transport": "internal", "hasResidentKey": True,
                                                                          "hasUserVerification": True, "isUserVerified": True, "automaticPresenceSimulation": True}})
    page.cdp, page.authenticator, page.browser_ = cdp, auth["authenticatorId"], b
    return page

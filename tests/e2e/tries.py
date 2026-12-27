"""What each command is tried with on the test server (testserver.toml), one row for every row of
`moi mcp commands`: a command without one fails the run."""
from dataclasses import dataclass


@dataclass
class Try:
    line: str
    # the tier of this line, where its flags or what it asks make it another than the table's
    tier: str = ""
    # what a command that cannot do its work here says of it
    says: str = ""
    # ---- when it is really made
    # why it is not made here, only planned, asked for and refused
    never: str = ""
    # what must be there for it, by the server's terminal
    first: str = ""
    # what takes away what `first` made
    last: str = ""
    # patterns of what may differ once it is undone, and why
    apart: tuple = ()
    because: str = ""
    # it has no undo, or changes nothing that lasts: why
    stays: str = ""
    # the word typed before something goes for good, as the answer to the question asked last
    typed: str = ""


NO_DEVBOX = "a devbox is a virtual machine of its own, for which this one has no room: devbox's own tests make one"
KEY = "ssh-ed25519 AAAAC3NzaC1lZDI1NTE5AAAAIFAKEFAKEFAKEFAKEFAKEFAKEFAKEFAKEFAKEFAKEFAK e2e"

TRIES = {
    "init": Try("init --yes"),
    "snapshot": Try("snapshot"),
    "log": Try("log"),
    "archive": Try("archive"),
    "archive clean": Try("archive clean"),
    "undo": Try("undo 0000"),
    "diff": Try("diff"),
    "context": Try("context"),
    "context share": Try("context share"),
    "notes": Try("notes"),
    "audit": Try("audit"),
    "clean": Try("clean"),
    "keep": Try("keep /opt/e2e-left"),
    "data": Try("data"),
    "data fungible": Try("data fungible /srv/films"),
    "data keep": Try("data keep /srv/papers"),
    "data forget": Try("data forget /srv/papers"),
    "check": Try("check resources"),
    "monitors": Try("monitors"),
    "monitors sync": Try("monitors sync"),
    "monitors list": Try("monitors list"),
    "monitors test": Try("monitors test"),
    "monitors mute": Try("monitors mute notes --for 1h"),
    "monitors unmute": Try("monitors unmute notes"),
    "monitors pause": Try("monitors pause notes"),
    "monitors resume": Try("monitors resume notes"),
    "monitors manual": Try("monitors manual notes"),
    "monitors managed": Try("monitors managed notes"),
    "monitors rename": Try("monitors rename notes 'My notes'"),
    "backup": Try("backup"),
    "updates": Try("updates"),
    "updates watch": Try("updates watch notes"),
    "updates unwatch": Try("updates unwatch homepage"),
    "updates now": Try("updates now notes"),
    "updates bump": Try("updates bump notes --to 1.28-alpine --yes"),
    "push": Try("push"),
    "pull": Try("pull --repository /srv/repo"),
    "restore": Try("restore"),
    "verify": Try("verify"),
    "boot": Try("boot"),
    "boot add": Try("boot add /opt/services/owner"),
    "boot remove": Try("boot remove /opt/services/owner"),
    "recovery-card": Try("recovery-card"),
    "firewall": Try("firewall"),
    "firewall apply": Try("firewall apply"),
    "firewall diff": Try("firewall diff"),
    "firewall restore": Try("firewall restore latest"),
    "firewall status": Try("firewall status"),
    "firewall open": Try("firewall open 8099"),
    "firewall close": Try("firewall close 8099"),
    "config": Try("config"),
    "config check": Try("config check"),
    "config path": Try("config path"),
    "secret": Try("secret"),
    "secret set": Try("secret set e2e_key"),
    "secret list": Try("secret list"),
    "secret show": Try("secret show kuma_password"),
    "secret unset": Try("secret unset e2e_key"),
    "status": Try("status"),
    "doctor": Try("doctor"),
    "daemon": Try("daemon"),
    "uninstall": Try("uninstall"),
    "ssh": Try("ssh"),
    "ssh up": Try("ssh up --yes"),
    "ssh status": Try("ssh status"),
    "ssh connect": Try("ssh connect"),
    "ssh authorize": Try(f"ssh authorize '{KEY}'"),
    "ssh confirm": Try("ssh confirm"),
    "ssh down": Try("ssh down"),
    "cloudflare": Try("cloudflare"),
    "cloudflare status": Try("cloudflare status"),
    "cloudflare r2": Try("cloudflare r2 --yes"),
    "route": Try("route"),
    "route add": Try("route add notes --yes"),
    "route list": Try("route list"),
    "route edit": Try("route edit notes --homepage off --yes"),
    "route remove": Try("route remove notes"),
    "route test": Try("route test notes"),
    "route proxy": Try("route proxy"),
    "route proxy install": Try("route proxy install --yes"),
    "route proxy remove": Try("route proxy remove"),
    "certificate": Try("certificate"),
    "certificate status": Try("certificate status"),
    "certificate renew": Try("certificate renew"),
    "certificate dns": Try("certificate dns"),
    "devbox": Try("devbox"),
    "devbox up": Try("devbox up --yes"),
    "devbox down": Try("devbox down"),
    "devbox update": Try("devbox update --yes"),
    "devbox status": Try("devbox status"),
    "devbox sleep": Try("devbox sleep --yes"),
    "devbox wake": Try("devbox wake"),
    "devbox doctor": Try("devbox doctor"),
    "devbox passkey": Try("devbox passkey"),
    "devbox ssh": Try("devbox ssh"),
    "devbox ssh keys": Try("devbox ssh keys"),
    "devbox ssh keys add": Try(f"devbox ssh keys add '{KEY}'"),
    "devbox ssh keys remove": Try("devbox ssh keys remove e2e"),
    "devbox ssh status": Try("devbox ssh status"),
    "devbox ssh unban": Try("devbox ssh unban 192.0.2.9"),
    "devbox archive": Try("devbox archive"),
    "devbox archive clean": Try("devbox archive clean"),
    "devbox log": Try("devbox log"),
    "completions": Try("completions bash"),
    "man": Try("man"),
    "screen": Try("screen"),
    "mcp": Try("mcp"),
    "mcp commands": Try("mcp commands"),
    "mcp grants": Try("mcp grants"),
    "mcp revoke": Try("mcp revoke nobody"),
    "mcp passkey": Try("mcp passkey"),
    "mcp pin": Try("mcp pin"),
    "app": Try("app"),
    "app devices": Try("app devices"),
    "app devices test": Try("app devices test nobody"),
    "app devices remove": Try("app devices remove nobody"),
    "app demo": Try("app demo on"),
    "app serve": Try("app serve"),
    "terminal": Try("terminal"),
    "terminal serve": Try("terminal serve"),
    "apps": Try("apps"),
    "apps restart": Try("apps restart notes"),
    "apps start": Try("apps start notes"),
    "apps stop": Try("apps stop notes"),
    "metrics": Try("metrics"),
    "adguard": Try("adguard"),
    "adguard status": Try("adguard status"),
}

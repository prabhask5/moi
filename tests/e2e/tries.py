"""What each command is tried with on the test server (testserver.toml), one row for every row of
`moi mcp commands`: a command without one fails the run."""
import shutil
from dataclasses import dataclass


@dataclass
class Try:
    line: str
    # the tier of this line, where its flags or what it asks make it another than the table's
    tier: str = ""
    # what a command that cannot do its work here says of it
    says: str = ""
    # ---- when it is really made
    # why it is not made here: it is planned, asked for and refused like the others
    never: str = ""
    # what must be there for it, by the server's terminal; the last line it prints takes the place of {}
    first: str = ""
    # what takes away what `first` made
    last: str = ""
    # patterns of what may differ once it is undone, and why
    apart: tuple = ()
    because: str = ""
    # it has no undo, or changes nothing that lasts: why
    stays: str = ""
    # the word typed before something goes for good
    typed: str = ""
    # its yes-or-no questions are answered with yes
    agreed: bool = False
    # what of it moi says cannot be taken back, in moi's words
    loses: str = ""
    # why its undo is the user's, at the terminal
    by_hand: str = ""


GROUP = "requires a subcommand"
NO_DEVBOX = "devbox is not set up on this server"
VM = "a devbox is a virtual machine with 5 GB of memory, and this one has 3: devbox's own suites make one"
KEY = "ssh-ed25519 AAAAC3NzaC1lZDI1NTE5AAAAIFAKEFAKEFAKEFAKEFAKEFAKEFAKEFAKEFAKEFAKEFAK e2e"
MAKES_NONE = "it makes a copy or a reading of what is there: nothing to take back"
# another name each time: what was kept or put back once is the user's from then on
LEFT = """U=e2e-left-$RANDOM.service; printf '[Service]\\nExecStart=/bin/sleep infinity\\n[Install]\\nWantedBy=multi-user.target\\n' > /etc/systemd/system/$U
systemctl daemon-reload; systemctl enable --now $U 2> /dev/null; echo $U"""
LEFT_GOES = "cd /etc/systemd/system; for U in e2e-left-*.service; do systemctl disable --now $U; rm -f $U; done; systemctl daemon-reload"
# the app is watched again, or not, a moment after it was started or stopped
WATCHED = "for _ in $(seq 60); do moi monitors list | grep -i journal | grep -q paused %s break; sleep 2; done"

# the name is in no DNS of the internet, so moi's own look at it from outside finds nothing
OUTSIDE = "the look from outside failed"

TRIES = {
    # ---- the whole
    "init": Try("init --yes", stays="everything is set up here, so it finds nothing to do"),
    "snapshot": Try("snapshot", stays=MAKES_NONE),
    "log": Try("log"),
    "diff": Try("diff"),
    "context": Try("context", stays=MAKES_NONE),
    "context share": Try("context share", says="buckets", never="it uploads to an R2 bucket, which has no stand-in here"),
    "notes": Try("notes"),
    "audit": Try("audit"),
    "status": Try("status"),
    "doctor": Try("doctor"),
    "screen": Try("screen"),
    "daemon": Try("daemon"),
    "uninstall": Try("uninstall"),
    "completions": Try("completions bash"),
    "man": Try("man"),
    "config": Try("config", says=GROUP),
    "config check": Try("config check"),
    "config path": Try("config path"),
    "metrics": Try("metrics"),
    "exposure": Try("exposure"),
    "check": Try("check resources"),
    # ---- what is kept, and what goes
    "archive": Try("archive"),
    "archive clean": Try("archive clean", typed="delete", stays="what the archive held is gone for good, after the word was typed"),
    "undo": Try("undo {} --yes", first="mkdir -p /srv/papers; moi data keep /srv/papers > /dev/null; moi undo --json | python3 -c 'import json, sys; print([u[\"code\"] for u in json.load(sys.stdin)[\"undoable\"] if not u.get(\"done\")][0])'",
                last="moi data forget /srv/papers --json > /dev/null 2>&1 || true; rm -rf /srv/papers", stays="an undo is not undone: the command is run again"),
    "clean": Try("clean", first=LEFT, last=LEFT_GOES, agreed=True, apart=(r"/choices: clean\.(kept|wanted) ",), because="what the user takes back is the user's from then on"),
    "keep": Try("keep {}", first=LEFT, last=LEFT_GOES),
    "data": Try("data"),
    "data fungible": Try("data fungible /srv/films", first="mkdir -p /srv/films", last="rmdir /srv/films"),
    "data keep": Try("data keep /srv/papers", first="mkdir -p /srv/papers", last="rmdir /srv/papers"),
    "data forget": Try("data forget /srv/papers", first="mkdir -p /srv/papers; moi data keep /srv/papers", last="moi data forget /srv/papers; rmdir /srv/papers"),
    # ---- Uptime Kuma
    "monitors": Try("monitors", says=GROUP),
    "monitors sync": Try("monitors sync", stays="every monitor is as moi wants it"),
    "monitors list": Try("monitors list"),
    "monitors test": Try("monitors test", stays="a test alert was sent"),
    "monitors mute": Try("monitors mute notes --for 1h"),
    "monitors unmute": Try("monitors unmute notes", first="moi monitors mute notes", last="moi monitors unmute notes"),
    "monitors pause": Try("monitors pause notes"),
    "monitors resume": Try("monitors resume notes", first="moi monitors pause notes", last="moi monitors resume notes"),
    "monitors manual": Try("monitors manual 'AdGuard DNS'"),
    "monitors managed": Try("monitors managed 'AdGuard DNS'", first="moi monitors manual 'AdGuard DNS'", last="moi monitors managed 'AdGuard DNS'"),
    "monitors rename": Try("monitors rename Journal 'My notes'"),
    # ---- backups
    "backup": Try("backup", stays=MAKES_NONE),
    "push": Try("push", stays=MAKES_NONE),
    "pull": Try("pull --repository /srv/repo", stays="it downloads a copy beside the others"),
    "restore": Try("restore --bundle {} --only cron --yes", last="crontab -r", first="echo '0 5 1 1 * true' | crontab -; moi snapshot > /dev/null; moi push > /dev/null; echo '0 6 1 1 * true' | crontab -; moi pull --repository /srv/repo | sed -n 's/^the moi state of .* is downloaded to \\(.*\\)$/\\1/p'"),
    "verify": Try("verify"),
    "recovery-card": Try("recovery-card"),
    "boot": Try("boot"),
    "boot add": Try("boot add /opt/services/homepage"),
    "boot remove": Try("boot remove /opt/services/owner", tier="waits"),
    # ---- the firewall and the ways in
    "firewall": Try("firewall", says=GROUP),
    "firewall apply": Try("firewall apply", apart=(r"/choices: firewall\.v[46]\.(file|live) ",), because="moi keeps what it applied last, to tell its own rules from others",
                          first="sed -i 's/22,53,80,443/22,53,80,443,8098/' /etc/moi/firewall/rules4.txt", last="sed -i 's/,8098//' /etc/moi/firewall/rules4.txt; moi firewall apply"),
    "firewall diff": Try("firewall diff"),
    "firewall restore": Try("firewall restore {}", first="sed -i 's/22,53,80,443/22,53,80,443,8098/' /etc/moi/firewall/rules4.txt; moi firewall apply | grep -o 'firewall restore [0-9TZ-]*' | tail -n 1 | cut -d' ' -f3",
                            last="sed -i 's/,8098//' /etc/moi/firewall/rules4.txt; moi firewall apply"),
    "firewall status": Try("firewall status"),
    "firewall open": Try("firewall open 8099"),
    "firewall close": Try("firewall close 8099", first="moi firewall open 8099", last="moi firewall close 8099"),
    "secret": Try("secret", says=GROUP),
    "secret set": Try("secret set e2e_key"),
    "secret list": Try("secret list"),
    "secret show": Try("secret show kuma_password"),
    "secret unset": Try("secret unset e2e_key", first="printf FAKE-value | moi secret set e2e_key --stdin", last="moi secret unset e2e_key",
                         by_hand="it reads the value back from a file, and a chat never has moi read one"),
    "ssh": Try("ssh", says=GROUP),
    "ssh up": Try("ssh up --yes", says=OUTSIDE),
    "ssh status": Try("ssh status", says="is not set up on this server"),
    "ssh connect": Try("ssh connect", says="is not set up on this server"),
    "ssh authorize": Try(f"ssh authorize '{KEY}'"),
    "ssh confirm": Try("ssh confirm", stays="no change made over SSH waits for it here: moi's own tests make one"),
    "ssh down": Try("ssh down", first="moi ssh up --yes > /dev/null || true", last="moi ssh down"),
    # ---- names
    "cloudflare": Try("cloudflare", says=GROUP),
    "cloudflare status": Try("cloudflare status"),
    "cloudflare r2": Try("cloudflare r2 --yes", never="it makes R2 buckets, which have no stand-in here"),
    "route": Try("route", says=GROUP),
    "route add": Try("route add mailpit --name dash --yes"),
    "route list": Try("route list"),
    "route edit": Try("route edit journal.moi-e2e.test --keyword nginx --yes"),
    "route remove": Try("route remove post.moi-e2e.test", first="moi route add mailpit --name post --yes", last="moi route remove post.moi-e2e.test", loses="the history goes with it"),
    "route test": Try("route test journal"),
    "route proxy": Try("route proxy", says=GROUP),
    "route proxy install": Try("route proxy install --yes", says="proxy", never="a proxy of the user's runs here, and moi installs its own only where none does"),
    "route proxy remove": Try("route proxy remove", says="proxy", never="there is no proxy of moi's here"),
    "certificate": Try("certificate", says=GROUP),
    "certificate status": Try("certificate status"),
    "certificate renew": Try("certificate renew", never="it asks Let's Encrypt, which has no stand-in here: the integration suite has one"),
    "certificate dns": Try("certificate dns"),
    # ---- devbox
    "devbox": Try("devbox", says=GROUP),
    "devbox up": Try("devbox up --yes", never=VM),
    "devbox down": Try("devbox down", says=NO_DEVBOX, never=VM),
    "devbox update": Try("devbox update --yes", says=NO_DEVBOX, never=VM),
    "devbox status": Try("devbox status", says=NO_DEVBOX),
    "devbox sleep": Try("devbox sleep --yes", says=NO_DEVBOX, never=VM),
    "devbox wake": Try("devbox wake", says=NO_DEVBOX, never=VM),
    "devbox doctor": Try("devbox doctor", says=NO_DEVBOX),
    "devbox passkey": Try("devbox passkey"),
    "devbox ssh": Try("devbox ssh", says=GROUP),
    "devbox ssh keys": Try("devbox ssh keys", says=NO_DEVBOX),
    "devbox ssh keys add": Try(f"devbox ssh keys add '{KEY}'", says=NO_DEVBOX, never=VM),
    "devbox ssh keys remove": Try("devbox ssh keys remove e2e", says=NO_DEVBOX, never=VM),
    "devbox ssh status": Try("devbox ssh status", says=NO_DEVBOX),
    "devbox ssh unban": Try("devbox ssh unban 192.0.2.9", says=NO_DEVBOX, never=VM),
    "devbox archive": Try("devbox archive", says=NO_DEVBOX),
    "devbox archive clean": Try("devbox archive clean", says=NO_DEVBOX, never=VM),
    "devbox log": Try("devbox log", says=NO_DEVBOX),
    # ---- the app and the connector
    "mcp": Try("mcp", says=GROUP),
    "mcp commands": Try("mcp commands"),
    "mcp grants": Try("mcp grants"),
    "mcp revoke": Try("mcp revoke {}", first="python3 /root/testserver-hand.py token read > /dev/null; moi mcp grants --json | python3 -c 'import json, sys; print([g[\"id\"] for g in json.load(sys.stdin)[\"grants\"] if g[\"name\"] == \"by hand\"][-1])'",
                      stays="a grant that ended is not given back: the chat signs in again"),
    "mcp passkey": Try("mcp passkey"),
    "mcp pin": Try("mcp pin"),
    "app": Try("app", says=GROUP),
    "app devices": Try("app devices"),
    "app devices test": Try("app devices test nobody", says="doesn't ring", never="a push goes through Apple's or Google's own service, which has no stand-in here"),
    "app devices remove": Try("app devices remove {}", first="python3 /root/testserver-hand.py device", stays="a device that was signed out signs in again"),
    "app demo": Try("app demo on"),
    "app serve": Try("app serve"),
    "terminal": Try("terminal"),
    "terminal serve": Try("terminal serve"),
    # ---- the apps
    "apps": Try("apps"),
    "apps show": Try("apps show notes"),
    "apps restart": Try("apps restart notes", stays="it runs again"),
    "apps start": Try("apps start notes", first=f"moi apps stop notes; {WATCHED % '&&'}", last=f"moi apps start notes; {WATCHED % '||'}"),
    "apps stop": Try("apps stop notes"),
    "update": Try("update --yes"),
    "updates": Try("updates"),
    "updates watch": Try("updates watch notes"),
    "updates unwatch": Try("updates unwatch homepage"),
    "updates now": Try("updates now homepage"),
    "updates bump": Try("updates bump notes --to 1.28-alpine --yes"),
    "adguard": Try("adguard", says=GROUP),
    "adguard status": Try("adguard status"),
}

# a firewall that is there is used where it is: moi has no rules of its own to apply beside firewalld
if shutil.which("firewall-cmd"):
    THEIRS = "firewalld is in charge of this server's firewall"
    for line in ("firewall apply", "firewall diff", "firewall restore 2026-01-01T000000Z"):
        TRIES[" ".join(line.split()[:2])] = Try(line, says=THEIRS, never=f"{THEIRS}: moi applies none of its own beside it")

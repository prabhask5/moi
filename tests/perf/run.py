#!/usr/bin/env python3
"""Every metric of budgets.toml, measured on the release build against the atlas fixture and printed as
`<metric> <value>` (ARCHITECTURE.md § Performance). `standards run budgets` holds them to their budgets,
as CI does. The daemon's two are read from /proc, so they are measured on Linux only."""

import os
import shutil
import subprocess
import sys
import tempfile
import time
from pathlib import Path

ROOT = Path(__file__).resolve().parents[2]
ATLAS = ROOT / "tests/fixtures/hosts/atlas"
MOI = str(ROOT / "target/release/moi")
SECONDS = float(os.environ.get("MOI_BUDGET_DAEMON_SECONDS", "60"))

# The daemon is measured with every feature on, beside what atlas has, so that every job of it runs.
EVERYTHING = """
[adguard]
username = "admin"
password = "secret:adguard_password"

[beszel]
enabled = true
container = "beszel"
email = "alex@example.com"
password = "secret:beszel_password"

[homepage]
enabled = true

[cloudflare]
domain = "example.com"
api_token = "secret:cloudflare_api_token"

[ssh]
enabled = true
hostname = "ssh.example.com"
"""
SECRETS = """adguard_password = "FAKE-adguard-password"
beszel_password = "FAKE-beszel-password"
cloudflare_api_token = "FAKE-cloudflare-token"
"""


def main() -> None:
    subprocess.run(["cargo", "build", "--release", "--quiet"], cwd=ROOT, check=True)
    print(f"binary_mb {os.path.getsize(MOI) / 1048576:.1f}")
    with tempfile.TemporaryDirectory() as overlay:
        env = {**os.environ, "MOI_ROOT": str(ATLAS), "MOI_ROOT_OVERLAY": overlay}

        def ms(*args: str, best_of: int = 3, any_result: bool = False) -> int:
            """The best time of a command. A check or an audit that finds problems ends with 1."""
            took = []
            for _ in range(best_of):
                began = time.perf_counter_ns()
                done = subprocess.run([MOI, *args], env=env, stdout=subprocess.DEVNULL)
                took.append(time.perf_counter_ns() - began)
                if done.returncode != 0 and not (any_result and done.returncode == 1):
                    sys.exit(f"`moi {' '.join(args)}` ended with {done.returncode}")
            return min(took) // 1_000_000

        print("version_ms", ms("--version", best_of=5))
        print("snapshot_cold_ms", ms("snapshot", "--quiet", best_of=1))
        print("snapshot_warm_ms", ms("snapshot", "--quiet"))
        # (sizes are canned in the fixture: this is the audit without sizing)
        print("audit_ms", ms("audit", "--quiet", best_of=1, any_result=True))
        print("context_ms", ms("context"))
        # smartctl, the journal, the network and the Docker engine are the fixture's
        print("check_resources_storage_ms", ms("check", "resources", any_result=True) + ms("check", "storage", any_result=True))
        print("check_services_ms", ms("check", "services", any_result=True))
        connector(Path(overlay), env)
        if Path("/proc/self/stat").exists():
            daemon(Path(overlay), env)


def connector(overlay: Path, env: dict[str, str]) -> None:
    """moi's own pages, answered by `moi mcp serve --here` on the fixture: what a page costs to make,
    what the phone downloads, and what the process holds while it waits."""
    import socket
    import urllib.request

    etc = overlay / "etc/moi"
    etc.mkdir(parents=True, exist_ok=True)
    config = (ATLAS / "root/etc/moi/moi.toml").read_text()
    (etc / "moi.toml").write_text(config + '\n[mcp]\nenabled = true\nhostname = "moi.example.com"\n')
    with socket.socket() as s:
        s.bind(("127.0.0.1", 0))
        port = s.getsockname()[1]
    origin = f"http://127.0.0.1:{port}"
    proc = subprocess.Popen([MOI, "mcp", "serve", "--listen", f"127.0.0.1:{port}", "--here", origin], env=env, stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL)
    try:
        for _ in range(400):
            try:
                urllib.request.urlopen(f"{origin}/health", timeout=1)
                break
            except OSError:
                time.sleep(0.025)

        def get(path: str) -> bytes:
            with urllib.request.urlopen(origin + path, timeout=5) as r:
                return r.read()

        took = []
        for _ in range(7):
            began = time.perf_counter_ns()
            get("/signin")
            took.append(time.perf_counter_ns() - began)
        print("mcp_page_ms", min(took) // 1_000_000)
        assets = [len(get(f"/assets/{name}")) for name in ("moi.css", "moi.js", "prints.js")]
        print(f"mcp_assets_kb {sum(assets) / 1024:.1f}")
        print(f"mcp_prints_kb {len(get('/assets/prints.bin')) / 1024:.1f}")
        if Path("/proc/self/stat").exists():
            peak = next(x for x in Path(f"/proc/{proc.pid}/status").read_text().splitlines() if x.startswith("VmHWM:"))
            print(f"mcp_rss_mb {int(peak.split()[1]) / 1024:.1f}")
    finally:
        proc.terminate()
        proc.wait()


def daemon(overlay: Path, env: dict[str, str]) -> None:
    """Started on the fixture, left alone, then asked what it cost."""
    etc = overlay / "etc/moi"
    etc.mkdir(parents=True, exist_ok=True)
    for name, more in (("moi.toml", EVERYTHING), ("secrets.toml", SECRETS)):
        shutil.copyfile(ATLAS / "root/etc/moi" / name, etc / name)
        with (etc / name).open("a") as f:
            f.write(more)
    (etc / "secrets.toml").chmod(0o600)
    subprocess.run([MOI, "config", "check"], env=env, stdout=subprocess.DEVNULL, check=True)
    proc = subprocess.Popen([MOI, "daemon"], env=env, stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL)
    try:
        ticks = os.sysconf("SC_CLK_TCK")

        def used() -> float:
            fields = Path(f"/proc/{proc.pid}/stat").read_text().rsplit(") ", 1)[1].split()
            return (int(fields[11]) + int(fields[12])) / ticks  # utime + stime

        time.sleep(10)  # the first checks, the boot job, the first snapshot
        if proc.poll() is not None:
            sys.exit("the daemon did not stay up")
        before, began = used(), time.monotonic()
        time.sleep(SECONDS)
        print(f"daemon_cpu_percent {100 * (used() - before) / (time.monotonic() - began):.2f}")
        peak = next(x for x in Path(f"/proc/{proc.pid}/status").read_text().splitlines() if x.startswith("VmHWM:"))
        print(f"daemon_rss_mb {int(peak.split()[1]) / 1024:.1f}")
    finally:
        proc.terminate()
        proc.wait()


if __name__ == "__main__":
    main()

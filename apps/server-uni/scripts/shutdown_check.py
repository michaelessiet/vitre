"""Shutdown checks for the Uni gateway, started as crates/vitre-sidecar starts the sidecar.

Each case starts the gateway in a process group of its own, with the bootstrap envelope on
stdin and VITRE_READY_SIGNAL=1, waits for the readiness line, finds its Node child, and then:

  term-gateway  SIGTERM to the gateway alone: it must stop its Node child and exit 0.
  term-group    SIGTERM to the whole group, as vitre-sidecar's `terminate` sends it: every
                process must be gone within the 600 ms before vitre-sidecar would SIGKILL.
  child-dies    SIGKILL to the Node child: the gateway must exit non-zero, so that the app's
                supervisor restarts both.

Usage: python3 -I shutdown_check.py GATEWAY_BINARY NODE_ENTRY SCRATCH_DIR
"""

import json
import os
import secrets
import signal
import socket
import subprocess
import sys
import time


def free_port():
    with socket.socket() as s:
        s.bind(("127.0.0.1", 0))
        return s.getsockname()[1]


def processes():
    """pid -> (ppid, pgid) for every process."""
    out = subprocess.run(["ps", "-A", "-o", "pid=,ppid=,pgid="], capture_output=True, text=True).stdout
    table = {}
    for line in out.splitlines():
        parts = line.split()
        if len(parts) == 3:
            table[int(parts[0])] = (int(parts[1]), int(parts[2]))
    return table


def alive(pid):
    try:
        os.kill(pid, 0)
    except ProcessLookupError:
        return False
    # A zombie still answers kill(0); count it as gone.
    stat = subprocess.run(["ps", "-o", "stat=", "-p", str(pid)], capture_output=True, text=True).stdout.strip()
    return stat != "" and not stat.startswith("Z")


def group_members(pgid):
    return [pid for pid, (_, g) in processes().items() if g == pgid and alive(pid)]


def start(gateway, entry, home):
    env = {k: v for k, v in os.environ.items() if not k.startswith("T3CODE_")}
    env["VITRE_READY_SIGNAL"] = "1"
    env["VITRE_GATEWAY_SERVER_ENTRY"] = entry
    envelope = {
        "mode": "desktop",
        "noBrowser": True,
        "port": free_port(),
        "t3Home": home,
        "host": "127.0.0.1",
        "desktopBootstrapToken": secrets.token_hex(24),
        "tailscaleServeEnabled": False,
        "tailscaleServePort": 443,
    }
    proc = subprocess.Popen(
        [gateway, "--bootstrap-fd", "0"],
        stdin=subprocess.PIPE,
        stdout=subprocess.PIPE,
        stderr=subprocess.DEVNULL,
        cwd=os.environ.get("HOME", "/"),
        env=env,
        start_new_session=True,
    )
    proc.stdin.write((json.dumps(envelope) + "\n").encode())
    proc.stdin.close()
    deadline = time.time() + 90
    for raw in proc.stdout:
        if raw == b"VITRE_BACKEND_READY_V1\n":
            break
        if time.time() > deadline:
            raise SystemExit("the gateway was not ready within 90 s")
    else:
        raise SystemExit(f"the gateway exited before it was ready (status {proc.wait()})")
    children = [pid for pid, (ppid, _) in processes().items() if ppid == proc.pid]
    if not children:
        raise SystemExit("the gateway has no Node child")
    # Keep draining stdout so the gateway never blocks on a full pipe.
    subprocess.Popen(["cat"], stdin=proc.stdout, stdout=subprocess.DEVNULL)
    return proc, children[0]


def wait_gone(pids, seconds):
    deadline = time.time() + seconds
    while time.time() < deadline:
        if not any(alive(p) for p in pids):
            return True
        time.sleep(0.01)
    return False


def main():
    gateway, entry, scratch = sys.argv[1:4]
    failures = []

    proc, child = start(gateway, entry, os.path.join(scratch, "term-gateway"))
    started = time.time()
    os.kill(proc.pid, signal.SIGTERM)
    status = proc.wait(timeout=5)
    gone = wait_gone([child], 2)
    took = time.time() - started
    ok = status == 0 and gone and not group_members(proc.pid)
    print(f"[shutdown] term-gateway: gateway exit {status}, Node child gone={gone}, {took * 1000:.0f} ms: {'ok' if ok else 'FAILED'}")
    if not ok:
        failures.append("term-gateway")

    proc, child = start(gateway, entry, os.path.join(scratch, "term-group"))
    started = time.time()
    os.killpg(proc.pid, signal.SIGTERM)
    gone = wait_gone([proc.pid, child] + group_members(proc.pid), 0.6)
    took = time.time() - started
    status = proc.wait(timeout=5)
    ok = gone and not group_members(proc.pid)
    print(f"[shutdown] term-group: all gone within 600 ms={gone} ({took * 1000:.0f} ms), gateway exit {status}: {'ok' if ok else 'FAILED'}")
    if not ok:
        failures.append("term-group")
        try:
            os.killpg(proc.pid, signal.SIGKILL)
        except ProcessLookupError:
            pass

    proc, child = start(gateway, entry, os.path.join(scratch, "child-dies"))
    os.kill(child, signal.SIGKILL)
    status = proc.wait(timeout=10)
    ok = status != 0
    print(f"[shutdown] child-dies: gateway exit {status} after its Node child was killed: {'ok' if ok else 'FAILED'}")
    if not ok:
        failures.append("child-dies")
    try:
        os.killpg(proc.pid, signal.SIGKILL)
    except ProcessLookupError:
        pass

    if failures:
        raise SystemExit(f"shutdown checks failed: {', '.join(failures)}")
    print("[shutdown] PASS")


main()

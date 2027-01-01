"""Non-billable ACP 1 probe for disposable Linux or WSL test users only."""

import argparse
import json
import os
from pathlib import Path
import queue
import re
import subprocess
import tempfile
import threading
import time


def sample(roots, observed):
    rows = {}
    for path in Path("/proc").glob("[0-9]*/stat"):
        try:
            row = path.read_text().rsplit(")", 1)[1].split()
            rows[int(path.parent.name)] = (int(row[1]), int(row[21]), int(row[11]) + int(row[12]), int(row[19]))
        except (OSError, ValueError):
            continue
    own = set(roots) & rows.keys()
    while extra := {pid for pid, row in rows.items() if row[0] in own} - own:
        own.update(extra)
    rss = sum(rows[pid][1] for pid in own) * os.sysconf("SC_PAGE_SIZE") / 2**20
    for pid in own:
        observed[pid, rows[pid][3]] = rows[pid][2]
    cpu = sum(observed.values()) * 1000 / os.sysconf("SC_CLK_TCK")
    return len(own), round(rss, 1), round(cpu)


def read_frames(proc, replies):
    while frame := proc.stdout.readline(2**20):
        try:
            data = json.loads(frame)
        except (ValueError, UnicodeError):
            continue
        if "id" in data and "method" not in data:
            replies.put((time.monotonic(), data))
    replies.put((time.monotonic(), {}))


def measure(command, count, options, environment, workspaces):
    processes, replies, start_times = [], [], []
    peaks = (0, 0, 0)
    observed = {}

    def observe():
        nonlocal peaks
        roots = [proc.pid for proc in processes if proc.poll() is None]
        values = sample(roots, observed)
        peaks = tuple(map(max, zip(values, peaks)))
        return values

    print(" ".join(options), count, flush=True)
    try:
        for i in range(count):
            start_times.append(time.monotonic())
            proc = subprocess.Popen([command, *options], cwd=workspaces[i], env=environment,
                                    stdin=subprocess.PIPE, stdout=subprocess.PIPE, stderr=subprocess.DEVNULL)
            processes.append(proc)
            replies.append(queue.Queue(32))
            threading.Thread(target=read_frames, args=(proc, replies[i]), daemon=True).start()
        for n, method in enumerate(("initialize", "session/list", "session/new"), 1):
            for i, proc in enumerate(processes):
                params = {"protocolVersion": 1, "clientCapabilities": {}} if n == 1 else (
                    {"cwd": str(workspaces[i]), "mcpServers": []} if n == 3 else {})
                request = {"jsonrpc": "2.0", "id": n, "method": method, "params": params}
                proc.stdin.write(json.dumps(request).encode() + b"\n")
                proc.stdin.flush()
            deadline = time.monotonic() + 10
            for i, reply in enumerate(replies):
                while True:
                    observe()
                    try:
                        now, data = reply.get(timeout=0.01)
                        break
                    except queue.Empty:
                        if time.monotonic() >= deadline:
                            print(method, "timeout")
                            return
                if data.get("id") != n:
                    print(method, "EOF or unexpected reply")
                    return
                print(method, round((now - start_times[i]) * 1000), "ms",
                      data.get("error", {}).get("code", "ok"))
                if n == 1:
                    result = data.get("result", {})
                    if result.get("protocolVersion") != 1 or result.get("agentInfo", {}).get("name") != "Antigravity ACP Server":
                        return
                    if count == 1:
                        print(result["agentCapabilities"], [a.get("id") for a in result.get("authMethods", [])])
        time.sleep(0.5)
        initial = observe()
        time.sleep(2)
        idle = observe()
        print("peak / idle (processes, MiB RSS, CPU ms)", peaks, idle, "idle CPU delta ms", idle[2] - initial[2])
    except BrokenPipeError:
        print("pipe closed")
    finally:
        for proc in processes:
            try:
                proc.stdin.close()
            except BrokenPipeError:
                pass
        for proc in processes:
            try:
                print("EOF exit", proc.wait(timeout=4))
            except subprocess.TimeoutExpired:
                proc.kill()
                proc.wait()
                print("EOF timeout")
        print("remaining children", sum(
            Path(f"/proc/{pid}/exe").resolve() == command for pid, _ in observed))


def run(command, root):
    env = {"HOME": str(root), "TMPDIR": str(root), "PATH": "/usr/bin:/bin", "NO_COLOR": "1",
           "AGY_CLI_DISABLE_AUTO_UPDATE": "true"}
    for path in ("one", "two"):
        (root / path).mkdir()
    workspaces = [root / "one", root / "one", root / "two"]

    def cli(*args):
        call = subprocess.run([command, *args], env=env, cwd=workspaces[0], stdin=subprocess.DEVNULL,
                              stdout=subprocess.PIPE, stderr=subprocess.STDOUT, timeout=15)
        print(*args, "exit", call.returncode)
        return call.stdout

    version = cli("--version").strip()
    if not re.fullmatch(rb"[0-9]+\.[0-9]+\.[0-9]+", version):
        raise SystemExit("Unexpected version")
    print(version.decode())
    cli("--help")
    capabilities = cli("acp", "--help")
    cli("server", "--help")
    if b"Status: inactive" not in cli("server", "status") or b"not signed in" not in cli("login", "--status"):
        raise SystemExit("Cannot verify isolation")
    cli("models")
    cli("usage", "--json")
    modes = [["acp"]]
    if b"--process-per-session" in capabilities:
        modes.append(["acp", "--process-per-session"])
    for mode in modes:
        for count in (1, 3):
            measure(command, count, mode, env, workspaces)
    measure(command, 1, ["--server", "acp"], env, workspaces)


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("agy", type=Path)
    args = parser.parse_args()
    if not Path("/proc/self/stat").exists():
        raise SystemExit("Requires Linux or WSL")
    with tempfile.TemporaryDirectory(dir="/tmp") as directory:
        run(args.agy.resolve(strict=True), Path(directory))

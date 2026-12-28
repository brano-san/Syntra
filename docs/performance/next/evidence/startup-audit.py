import argparse
from contextlib import closing
import ctypes as c
from ctypes import wintypes as w
import json
import math
import os
from pathlib import Path
import shutil
import sqlite3
import subprocess
import tempfile
import time
import uuid


class Startup(c.Structure):
    _fields_ = [
        ("size", w.DWORD), ("reserved", w.LPWSTR), ("desktop", w.LPWSTR), ("title", w.LPWSTR),
        ("position_size_chars_fill_flags", w.DWORD * 8), ("show", w.WORD), ("reserved2_len", w.WORD),
        ("reserved2", c.c_void_p), ("standard_handles", w.HANDLE * 3),
    ]


class Process(c.Structure):
    _fields_ = [("handle", w.HANDLE), ("thread", w.HANDLE), ("pid", w.DWORD), ("tid", w.DWORD)]


class Memory(c.Structure):
    _fields_ = [
        ("size", w.DWORD), ("faults", w.DWORD), ("peak", c.c_size_t), ("working_set", c.c_size_t),
        ("pool_and_pagefile", c.c_size_t * 6), ("private", c.c_size_t),
    ]


kernel = c.WinDLL("kernel32", use_last_error=True)
user = c.WinDLL("user32", use_last_error=True)
callback = c.WINFUNCTYPE(w.BOOL, w.HWND, w.LPARAM)
user.CreateDesktopW.restype = w.HANDLE
user.CreateDesktopW.argtypes = [w.LPCWSTR, w.LPCWSTR, c.c_void_p, w.DWORD, w.DWORD, c.c_void_p]
user.EnumDesktopWindows.argtypes = [w.HANDLE, callback, w.LPARAM]
user.GetWindowThreadProcessId.argtypes = [w.HWND, c.POINTER(w.DWORD)]
user.GetClassNameW.argtypes = [w.HWND, w.LPWSTR, c.c_int]
user.IsWindowVisible.argtypes = [w.HWND]
user.PostMessageW.argtypes = [w.HWND, w.UINT, w.WPARAM, w.LPARAM]
user.CloseDesktop.argtypes = [w.HANDLE]
kernel.WaitForSingleObject.argtypes = [w.HANDLE, w.DWORD]
kernel.CloseHandle.argtypes = [w.HANDLE]
kernel.TerminateProcess.argtypes = [w.HANDLE, w.UINT]
kernel.GetExitCodeProcess.argtypes = [w.HANDLE, c.POINTER(w.DWORD)]
kernel.GetProcessTimes.argtypes = [w.HANDLE] + [c.POINTER(c.c_uint64)] * 4
kernel.K32GetProcessMemoryInfo.argtypes = [w.HANDLE, c.POINTER(Memory), w.DWORD]
kernel.CopyFileExW.argtypes = [w.LPCWSTR, w.LPCWSTR, c.c_void_p, c.c_void_p, c.c_void_p, w.DWORD]
kernel.CreateProcessW.argtypes = [
    w.LPCWSTR, w.LPWSTR, c.c_void_p, c.c_void_p, w.BOOL, w.DWORD, c.c_void_p,
    w.LPCWSTR, c.POINTER(Startup), c.POINTER(Process),
]


def checked(ok):
    if not ok:
        raise c.WinError(c.get_last_error())
    return ok


def environment(home, data, bin_dir):
    env = {k: os.environ[k] for k in ("SystemRoot", "SystemDrive", "ComSpec", "PATHEXT", "WINDIR")}
    env.update(PATH=bin_dir, SYNTRA_DATA=data, SYNTRA_DISABLE_WSL_DISCOVERY="1",
               HOME=home, USERPROFILE=home, LOCALAPPDATA=home, APPDATA=home, TMP=home, TEMP=home,
               CODEX_HOME=home / ".codex", CLAUDE_CONFIG_DIR=home / ".claude")
    return c.create_unicode_buffer("".join(f"{k}={env[k]}\0" for k in sorted(env, key=str.upper)))


def process_time(handle):
    times = [c.c_uint64() for _ in range(4)]
    checked(kernel.GetProcessTimes(handle, *(c.byref(t) for t in times)))
    return (times[2].value + times[3].value) / 10**7


def launch(desktop, name, exe, env, icons=False):
    proc = Process()
    info = Startup(size=c.sizeof(Startup), desktop=name)
    hwnd = None

    @callback
    def locate(window, _):
        nonlocal hwnd
        pid = w.DWORD()
        tid = user.GetWindowThreadProcessId(window, c.byref(pid))
        if pid.value == proc.pid:
            cls = c.create_unicode_buffer(64)
            if user.GetClassNameW(window, cls, len(cls)) and cls.value == f"Syntra-{tid}":
                hwnd = window
        return True

    path, cwd = str(exe), str(exe.parent)
    start = time.perf_counter()
    checked(kernel.CreateProcessW(path, None, None, None, False, 0x400, env, cwd, c.byref(info), c.byref(proc)))
    spawned = time.perf_counter()
    checked(kernel.CloseHandle(proc.thread))
    try:
        while not hwnd or not user.IsWindowVisible(hwnd):
            if time.perf_counter() - start > 10 or kernel.WaitForSingleObject(proc.handle, 0) != 258:
                raise RuntimeError(f"No visible Syntra window for PID {proc.pid}")
            if not hwnd:
                c.set_last_error(0)
                if not user.EnumDesktopWindows(desktop, locate, 0) and c.get_last_error():
                    raise c.WinError(c.get_last_error())
            time.sleep(.0005)
        shown = time.perf_counter()
        row = {"visible_ms": (shown - start) * 1000, "spawn_ms": (spawned - start) * 1000,
               "after_spawn_ms": (shown - spawned) * 1000}
        for ms in (360, 2400):
            time.sleep(max(0, shown + ms / 1000 - time.perf_counter()))
            memory = Memory()
            checked(kernel.K32GetProcessMemoryInfo(proc.handle, c.byref(memory), c.sizeof(memory)))
            row[f"ws_{ms}_mib"] = memory.working_set / 2**20
            row[f"private_{ms}_mib"] = memory.private / 2**20
        row["peak_ws_mib"] = memory.peak / 2**20
        io = (c.c_uint64*6)()
        kernel.GetProcessIoCounters.argtypes = [w.HANDLE, c.c_void_p]
        checked(kernel.GetProcessIoCounters(proc.handle, c.byref(io)))
        row["io_read"] = io[3]
        row["io_write"] = io[4]
        if icons:
            user.IsIconic.argtypes = [w.HWND]
            for state in ("idle", "min"):
                if state == "min":
                    checked(user.PostMessageW(hwnd, 0x112, 0xf020, 0))
                    time.sleep(.4)
                    checked(user.IsIconic(hwnd))
                begin = time.perf_counter()
                used = process_time(proc.handle)
                time.sleep(4)
                row[state + "_core_pct"] = 100 * (process_time(proc.handle) - used) / (time.perf_counter() - begin)
                checked(kernel.K32GetProcessMemoryInfo(proc.handle, c.byref(memory), c.sizeof(memory)))
                row[state + "_ws"] = memory.working_set / 2**20
    finally:
        closing_at = time.perf_counter()
        try:
            if kernel.WaitForSingleObject(proc.handle, 0) == 258:
                if not hwnd or not user.PostMessageW(hwnd, 0x0010, 0, 0) or kernel.WaitForSingleObject(proc.handle, 8000):
                    checked(kernel.TerminateProcess(proc.handle, 1))
                    kernel.WaitForSingleObject(proc.handle, 8000)
                    raise RuntimeError(f"Could not close the test window for PID {proc.pid}")
            code = w.DWORD()
            checked(kernel.GetExitCodeProcess(proc.handle, c.byref(code)))
            if code.value:
                raise RuntimeError(f"PID {proc.pid} failed or still running ({code.value})")
        finally:
            checked(kernel.CloseHandle(proc.handle))
    row['shutdown_ms'] = (time.perf_counter() - closing_at)*1e3
    return row


def copy_unbuffered(source, dest):
    checked(kernel.CopyFileExW(str(source), str(dest), None, None, None, 0x1000 | 1))


def seed_icons(seed):
    capsule = Path(__file__).resolve().parents[2] / "crates/syntra/tests/fixtures/capsule.xml"
    ns = 'xmlns:android="http://schemas.android.com/apk/res/android"'
    for i, color in enumerate(("3970d4", "129b86", "9260b2", "b45b32")):
        main = seed / f"Lab-{i}" / "app/src/main"
        res = main / "res"
        for folder in ("drawable", "mipmap-anydpi-v26", "values"):
            (res / folder).mkdir(parents=True)
        shutil.copyfile(capsule, res / "drawable/capsule.xml")
        (main / "AndroidManifest.xml").write_text(
            f'<manifest {ns}><application android:icon="@mipmap/launcher"/></manifest>', encoding="utf8")
        (res / "mipmap-anydpi-v26/launcher.xml").write_text(
            f'<adaptive-icon {ns}><background android:drawable="@color/bg"/>'
            '<foreground android:drawable="@drawable/capsule"/></adaptive-icon>', encoding="utf8")
        (res / "values/colors.xml").write_text(
            f'<resources><color name="bg">#{color}</color></resources>', encoding="utf8")


def run(args, desktop, name, work):
    bin_dir = work / "bin"
    bin_dir.mkdir()
    for provider in ("claude", "codex"):
        shutil.copyfile(args.bin / f"fake-{provider}.exe", bin_dir / f"{provider}.exe")
    seed = work / "seed"
    subprocess.run([args.bin / "syntra-lab.exe", "seed", seed, "--words", "1000000", "--sessions", "24"], check=True)
    if args.icons:
        seed_icons(seed)
    with closing(sqlite3.connect(seed / "syntra.db")) as db:
        if db.execute("PRAGMA wal_checkpoint(TRUNCATE)").fetchone()[0]:
            raise RuntimeError("Seed has uncheckpointed WAL")
    groups = {}
    for trial in range(args.count):
        for profile in (["history", "empty"] if trial % 2 == 0 else ["empty", "history"]):
            with tempfile.TemporaryDirectory(dir=work) as directory:
                home = Path(directory)
                data, exe = home / "data", home / "syntra.exe"
                data.mkdir()
                if profile == "history":
                    copy_unbuffered(seed / "syntra.db", data / "syntra.db")
                if args.reuse_exe:
                    exe = args.bin / "syntra.exe"
                else:
                    copy_unbuffered(args.bin / "syntra.exe", exe)
                env = environment(home, data, bin_dir)
                for phase in ("fresh_data" if args.reuse_exe else "first_copy", "warm"):
                    row = launch(desktop, name, exe, env, phase == 'warm' and profile == 'history')
                    if args.icons and profile == "history":
                        with closing(sqlite3.connect((data / "syntra.db").as_uri() + "?mode=ro", uri=True)) as db:
                            cached = db.execute(
                                "SELECT revision, original, source FROM icons JOIN icon_sources USING(project) ORDER BY project"
                            ).fetchall()
                        if len(cached) != 4 or len({png for _, png, _ in cached}) != 4:
                            raise RuntimeError("Expected four distinct cached icons")
                        if phase == "warm" and cached != first:
                            raise RuntimeError("Unchanged icons were rewritten on restart")
                        first = cached
                    group = f"{profile}.{phase}"
                    groups.setdefault(group, []).append(row)
                    print(json.dumps(dict(group=group, trial=trial + 1, **row)), flush=True)
                with closing(sqlite3.connect((data / "syntra.db").as_uri() + "?mode=ro", uri=True)) as db:
                    count = db.execute("SELECT COUNT(*) FROM sessions").fetchone()[0]
                if count != (24 if profile == "history" else 0):
                    raise RuntimeError(f"Unexpected session count: {count}")
    for group, rows in groups.items():
        stats = {"group": group, "n": len(rows)}
        for key in rows[0]:
            values = sorted(row[key] for row in rows)
            stats[key] = [round(values[math.ceil(q * len(values)) - 1], 3) for q in (.5, .95, 1.)]
        target = 75 if group.endswith("warm") else 200
        stats[f"under_{target}_ms"] = sum(row["visible_ms"] < target for row in rows)
        print(json.dumps(stats))


def main():
    parser = argparse.ArgumentParser(description="Windows Syntra startup and memory on an inactive desktop")
    parser.add_argument("bin", type=Path, help="Cargo profile containing Syntra and syntra-lab binaries")
    parser.add_argument("--count", type=int, default=20, help="Paired trials per profile")
    parser.add_argument("--reuse-exe", action="store_true", help="Run the same executable with each fresh data directory")
    parser.add_argument("--icons", action="store_true", help="Seed four Android launchers and verify unchanged cached icons on restart")
    args = parser.parse_args()
    args.bin = args.bin.resolve(strict=True)
    if args.count < 1:
        parser.error("Expected a positive sample count")
    name = f"SyntraLab-{uuid.uuid4()}"
    desktop = checked(user.CreateDesktopW(name, None, None, 0, 0x01ff, None))
    try:
        with tempfile.TemporaryDirectory(prefix="syntra-startup-") as work:
            run(args, desktop, name, Path(work))
    finally:
        checked(user.CloseDesktop(desktop))


if __name__ == "__main__":
    main()

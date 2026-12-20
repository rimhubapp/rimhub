"""Time how a Windows build opens, from outside the process, so any app can be compared.

    python tools/bench_startup.py --runs 7 --data DIR name=path\\to.exe [name=other.exe ...]

DIR holds `Roaming` and `Local` copies of the apps' folders, so a run never writes to the
player's own. Don't lock the screen while it runs: nothing is drawn then.

Per run, in milliseconds from CreateProcess:
  visible   the main window is shown and not cloaked
  content   80% of the settled window's text and pictures are in place
  ready     content is up and the window's thread answers within 50 ms from then on
  blocked   the longest the window's thread left a message waiting while opening
"""
import argparse
import ctypes as C
from ctypes import wintypes as W
import json
import os
from pathlib import Path
import statistics
import subprocess
import threading
import time

u, g, k = C.WinDLL("user32"), C.WinDLL("gdi32"), C.WinDLL("kernel32")
dwm, ps = C.WinDLL("dwmapi"), C.WinDLL("psapi")
u.SetProcessDpiAwarenessContext(C.c_void_p(-4))
for f in (u.GetDC, g.CreateCompatibleDC, g.CreateCompatibleBitmap, g.SelectObject, k.OpenProcess):
    f.restype = C.c_void_p
PROC = C.WINFUNCTYPE(W.BOOL, W.HWND, W.LPARAM)
GW, GH = 320, 180


class Mem(C.Structure):
    _fields_ = [("cb", W.DWORD), ("faults", W.DWORD)] + [
        (n, C.c_size_t) for n in ("peak_ws", "ws", "a", "b", "c", "d", "pagefile", "peak_pf", "private")]


class Info(C.Structure):
    _fields_ = [("size", W.DWORD), ("w", W.LONG), ("h", W.LONG), ("planes", W.WORD), ("bits", W.WORD),
                ("comp", W.DWORD), ("image", W.DWORD), ("x", W.LONG), ("y", W.LONG), ("used", W.DWORD),
                ("imp", W.DWORD)]


def main_window(pid):
    found = []

    def each(h, _):
        owner = W.DWORD()
        u.GetWindowThreadProcessId(W.HWND(h), C.byref(owner))
        if owner.value == pid and u.IsWindowVisible(W.HWND(h)):
            cloaked, r = W.DWORD(), W.RECT()
            dwm.DwmGetWindowAttribute(W.HWND(h), 14, C.byref(cloaked), 4)
            u.GetWindowRect(W.HWND(h), C.byref(r))
            if not cloaked.value and r.right - r.left > 400 and r.bottom - r.top > 300:
                found.append(h)
        return True

    u.EnumWindows(PROC(each), 0)
    return found[0] if found else None


class Camera:
    """The window as the compositor holds it, shrunk to a small grid: other windows don't matter."""

    def __init__(self, hwnd):
        self.hwnd, self.screen, self.size = hwnd, u.GetDC(None), None
        self.small = self.surface(GW, GH)
        g.SetStretchBltMode(C.c_void_p(self.small[0]), 3)

    def surface(self, w, h):
        dc = g.CreateCompatibleDC(C.c_void_p(self.screen))
        bmp = g.CreateCompatibleBitmap(C.c_void_p(self.screen), w, h)
        g.SelectObject(C.c_void_p(dc), C.c_void_p(bmp))
        return dc, bmp

    def shot(self):
        r = W.RECT()
        u.GetWindowRect(W.HWND(self.hwnd), C.byref(r))
        size = (r.right - r.left, r.bottom - r.top)
        if size != self.size:
            self.size, self.whole = size, self.surface(*size)
        # PW_RENDERFULLCONTENT: what a GPU window last presented too.
        u.PrintWindow(W.HWND(self.hwnd), C.c_void_p(self.whole[0]), 2)
        g.StretchBlt(C.c_void_p(self.small[0]), 0, 0, GW, GH, C.c_void_p(self.whole[0]), 0, 0,
                     *size, 0x00CC0020)
        buf, info = C.create_string_buffer(GW * GH * 4), Info(40, GW, -GH, 1, 32)
        g.GetDIBits(C.c_void_p(self.small[0]), C.c_void_p(self.small[1]), 0, GH, buf, C.byref(info), 0)
        return buf.raw


def close(a, b, i):
    return abs(a[i] - b[i]) + abs(a[i + 1] - b[i + 1]) + abs(a[i + 2] - b[i + 2]) < 24


def settled_at(shots):
    """When 80% of the settled window's text and pictures were in place for good."""
    last = shots[-1][1]
    ink = [i for i in range(0, len(last) - 4, 4) if not close(last, last[4:], i)]
    content = shots[-1][0]
    for at, shot in reversed(shots):
        if sum(close(shot, last, i) for i in ink) < 0.8 * len(ink):
            break
        content = at
    return content


def save(path, shot):
    """A BMP, which needs no library."""
    import struct
    head = struct.pack("<2sIHHI", b"BM", 54 + len(shot), 0, 0, 54)
    path.write_bytes(head + struct.pack("<IiiHHIIiiII", 40, GW, -GH, 1, 32, 0, len(shot), 0, 0, 0, 0) + shot)


def cpu(handle):
    t = [C.c_ulonglong() for _ in range(4)]
    k.GetProcessTimes(C.c_void_p(handle), *[C.byref(x) for x in t])
    return (t[2].value + t[3].value) / 1e4


def run(exe, args, env, settle, idle, log, pictures=None):
    if log:
        env = {**env, "RIMHUB_STARTUP_LOG": str(log)}
    start = time.perf_counter()
    now = lambda: (time.perf_counter() - start) * 1000
    p = subprocess.Popen([exe, *args], env=env, stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL,
                         cwd=env["APPDATA"])
    try:
        hwnd = None
        while not hwnd:
            if p.poll() is not None or now() > 60000:
                raise RuntimeError(f"{exe} opened no window")
            hwnd = main_window(p.pid)
        out = {"visible": now()}
        waits, stop = [], threading.Event()

        def probe():
            answer = C.c_size_t()
            while not stop.is_set():
                asked = now()
                u.SendMessageTimeoutW(W.HWND(hwnd), 0, 0, 0, 0, 20000, C.byref(answer))
                waits.append((asked, now() - asked))
                time.sleep(0.003)

        thread = threading.Thread(target=probe)
        thread.start()
        camera, shots = Camera(hwnd), []
        while now() < out["visible"] + settle * 1000:
            at = now()
            shots.append((at, camera.shot()))
            time.sleep(0.004)
        stop.set()
        thread.join()
        content = settled_at(shots)
        if pictures:
            for at, shot in shots[:: max(1, len(shots) // 60)]:
                save(pictures.with_name(f"{pictures.name}-{at:05.0f}.bmp"), shot)
        out["content"] = content
        slow = [at + wait for at, wait in waits if wait > 50 and at + wait > content]
        out["ready"] = max([content] + [end for end in slow if end < content + 3000])
        out["blocked"] = max(wait for _, wait in waits)
        handle = k.OpenProcess(0x0410, False, p.pid)
        out["cpu_to_settle"] = cpu(handle)
        time.sleep(max(0.0, 12 - now() / 1000))
        before, t0 = cpu(handle), now()
        time.sleep(idle)
        out["idle_cpu_percent"] = 100 * (cpu(handle) - before) / (now() - t0)
        mem = Mem(C.sizeof(Mem))
        ps.GetProcessMemoryInfo(C.c_void_p(handle), C.byref(mem), mem.cb)
        out["private_mb"], out["working_set_mb"] = mem.private / 2**20, mem.ws / 2**20
        out["peak_mb"] = mem.peak_ws / 2**20
        u.PostMessageW(W.HWND(hwnd), 0x10, 0, 0)
        try:
            p.wait(8)
        except subprocess.TimeoutExpired:
            out["close"] = "killed"
        return out
    finally:
        if p.poll() is None:
            p.kill()
            p.wait()


def main():
    ap = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    ap.add_argument("builds", nargs="+", metavar="name=exe")
    ap.add_argument("--data", required=True, type=Path)
    ap.add_argument("--runs", type=int, default=5)
    ap.add_argument("--settle", type=float, default=6, help="seconds watched after the window shows")
    ap.add_argument("--idle", type=float, default=5)
    ap.add_argument("--args", default="", help="passed to every build")
    ap.add_argument("--json", type=Path)
    ap.add_argument("--logs", type=Path, help="keep each run's RIMHUB_STARTUP_LOG here")
    ap.add_argument("--pictures", type=Path, help="keep small pictures of each window opening here")
    a = ap.parse_args()
    data = a.data.resolve()
    env = {**os.environ, "APPDATA": str(data / "Roaming"), "LOCALAPPDATA": str(data / "Local")}
    builds = [b.split("=", 1) for b in a.builds]
    rows = {name: [] for name, _ in builds}
    for folder in filter(None, (a.logs, a.pictures)):
        folder.mkdir(parents=True, exist_ok=True)
    for n in range(a.runs):
        # Turn about, so warming caches and a busy machine favour no build.
        for name, exe in builds if n % 2 == 0 else builds[::-1]:
            log = a.logs.resolve() / f"{name}-{n}.log" if a.logs else None
            rows[name].append(run(str(Path(exe).resolve()), a.args.split(), env, a.settle, a.idle, log,
                                  a.pictures.resolve() / f"{name}-{n}" if a.pictures else None))
    if a.json:
        a.json.write_text(json.dumps(rows, indent=1))
    keys = ["visible", "content", "ready", "blocked", "cpu_to_settle", "idle_cpu_percent",
            "private_mb", "working_set_mb"]
    print(f"{'median (min-max)':18}" + "".join(f"{key:>22}" for key in keys))
    for name, runs in rows.items():
        cells = []
        for key in keys:
            v = [r[key] for r in runs]
            d = 1 if key == "idle_cpu_percent" else 0
            cells.append(f"{statistics.median(v):.{d}f} ({min(v):.{d}f}-{max(v):.{d}f})")
        print(f"{name:18}" + "".join(f"{c:>22}" for c in cells))
    killed = sum("close" in r for runs in rows.values() for r in runs)
    if killed:
        print(f"{killed} runs didn't close within 8 s and were ended")


if __name__ == "__main__":
    main()

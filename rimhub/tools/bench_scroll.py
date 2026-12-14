"""Replay a 60 Hz scroll on the same 2,300-mod fixture for every binary."""
import json
from pathlib import Path
import re
import statistics
import subprocess
import sys
import tempfile


def measure(binary, installed=False):
    frames = []
    with tempfile.TemporaryDirectory() as folder:
        script = Path(folder) / "scroll.json"
        script.write_text(json.dumps([dict(type="scroll", x=395, y=451, dy=-1850, dur=0.9, t=0.1)]))
        for _ in range(3):
            cmd = [str(Path(binary).resolve()), "--scene", "workbench", "--size", "1920x1080",
                   "--scale", "1", "--script", str(script), "--frames", "72", "--fps", "60",
                   "--tree", "NUL" if installed else str(Path(folder) / "tree.json")]
            if installed:
                cmd.append("--installed")
            result = subprocess.run(cmd, capture_output=True, encoding="utf8", errors="replace")
            if result.returncode or "couldn't read the installed mods" in result.stderr:
                raise RuntimeError("Scene or library unavailable")
            timing = re.search(r"animating frames (\d+) \(cpu p50 ([\d.]+) p95 ([\d.]+)", result.stderr)
            late = re.search(r"over budget (\d+) of (\d+) frames", result.stderr)
            if not timing or not late or int(timing[1]) < 40:
                raise RuntimeError("Insufficient animation samples")
            frames.append((float(timing[2]), float(timing[3]), int(late[1]), int(late[2])))
    print(Path(binary).name, "installed" if installed else "synthetic", "animation CPU ms",
          "p50", statistics.median(row[0] for row in frames),
          "p95", statistics.median(row[1] for row in frames),
          "over budget", sum(row[2] for row in frames), "of", sum(row[3] for row in frames))


if __name__ == "__main__":
    for exe in sys.argv[1:]:
        if exe != "--installed":
            measure(exe, "--installed" in sys.argv)

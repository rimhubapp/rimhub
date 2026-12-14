"""Exercise synthetic RimHub workflows and assert visible Rune layout bounds."""
import json
import subprocess
import sys
import tempfile
from pathlib import Path


def controls(node):
    if isinstance(node, dict):
        if "key" in node and "bounds" in node:
            yield node["key"], node
        for child in node.values():
            yield from controls(child)
    elif isinstance(node, list):
        for child in node:
            yield from controls(child)


def check(exe, scene, keys, actions=(), absent=(), size=(1920, 1080)):
    width, height = size
    with tempfile.TemporaryDirectory() as folder:
        tree = Path(folder) / "tree.json"
        cmd = [exe, "--tree", str(tree), "--size", f"{width}x{height}", "--settle"]
        if scene:
            cmd += ["--scene", scene]
        if actions:
            cmd += ["--actions", json.dumps(actions)]
        result = subprocess.run(cmd, capture_output=True, text=True)
        if result.returncode:
            raise RuntimeError(result.stderr[-500:])
        nodes = dict(controls(json.loads(tree.read_text(encoding="utf8"))["accessibility"]))
        for key in keys:
            assert key in nodes, (scene, key)
            x, y, w, h = nodes[key]["bounds"]
            assert min(w, h) > 0 and min(x, y) >= -1, (key, x, y, w, h)
            assert x+w <= width+1 and y+h <= height+1, (key, x, y, w, h)
        for key in absent:
            assert key not in nodes, key
        print(scene or actions[-1]["do"], size, "ok", flush=True)
        return nodes


def main(exe):
    check(exe, "hub", ["hub-discover", "hub-summary", "hub-latest-save"])
    for size in [(1920, 1080), (1550, 720), (900, 560)]:
        check(exe, "timelapse-editor", ["timelapse-transport", "timelapse-scrub",
              "timelapse-export-go", "timelapse-range-card"], size=size)
    for size in [(1920, 1080), (880, 600)]:
        pack = check(exe, None, ["pack-search", "pack-name", "pack-save", "modpack-export-go"],
                     [dict(do="mod_settings_scan"), dict(do="modpack_export_ask")], size=size)
        save, go = (pack[k]["bounds"] for k in ["pack-save", "modpack-export-go"])
        assert save[0]+save[2] <= go[0] or go[0]+go[2] <= save[0]
    check(exe, "assistant-proposal", ["assistant-transcript", "assistant-input", "assistant-send"])
    check(exe, "hub-sources", ["hub-show-discovery", "hub-discovery-first"])
    hub = dict(do="screen", screen="hub")
    check(exe, None, ["hub-summary"], [
        hub, dict(do="hub_workshop", visible=False, first=False)], ["hub-discover"])
    moved = check(exe, None, ["hub-discover", "hub-summary"], [
        hub, dict(do="hub_workshop", visible=True, first=True)])
    assert moved["hub-discover"]["bounds"][0] < moved["hub-summary"]["bounds"][0]
    check(exe, "lists", ["lists-snapshot","lists-profile-capture-from-a-friend","lists-profile-review-from-a-friend"])
    check(exe, "saves-gallery", ["saves-gallery","saves-recording-preview","saves-capture-settings"])
    check(exe, "saves", ["saves-timelapse", "saves-compare"])
    check(exe, None, ["workshop-bookmark", "workshop-recall-0", "workshop-queue-preview"], [
        dict(do="workshop_search", text="storage"), dict(do="workshop_bookmark"),
        dict(do="workshop_select", id="3100000002")])
    check(exe, None, ["workshop-unqueue"], [
        dict(do="workshop_select", id="3100000002"),
        dict(do="workshop_add", id="3100000002", with_requirements=True)])
    first = dict(do="logs_generate", lines=20000)
    check(exe, None, ["logs-review-launch"], [first])
    pinned = check(exe, None, ["logs-pin", "logs-comparison", "logs-frequent"], [
        first, dict(do="logs_pin", on=True), dict(do="logs_pick", log={"recorded": 0})])
    assert pinned["logs-pin"]["name"] == "Clear comparison"
    x, _, w, _ = pinned["logs-frequent"]["bounds"]
    assert x+w <= pinned["logs-comparison"]["bounds"][0]+1
    path = [first, dict(do="logs_filter", text="INFO"),
            dict(do="logs_select_group", at=1), dict(do="logs_source")]
    check(exe, None, ["logs-back", "logs-lines", "logs-detail"], path, ["logs-groups-side"])
    check(exe, None, ["logs-problem-show", "logs-groups-side"],
          path+[dict(do="logs_page", page="errors")], ["logs-lines"])
    check(exe, None, ["logs-history"], [
        first, dict(do="logs_pick", log={"recorded": 1})],
        ["logs-pages", "logs-groups-side", "logs-lines", "logs-overview"])
    check(exe, "logs-problem", ["logs-problem-show", "logs-groups-side"], size=(900, 700))


if __name__ == "__main__":
    main(str(Path(sys.argv[1]).resolve()))

#!/usr/bin/env python3
"""Verify the cargo-packager NSIS signature and write the static updater manifest."""

import argparse
import base64
import datetime
import json
import pathlib
import re
import subprocess
import sys
import tempfile


def public_key(path):
    key = base64.b64decode(path.read_text(encoding="utf-8").strip(), validate=True)
    return key.decode("utf-8").splitlines()[1]


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--dir", required=True, type=pathlib.Path)
    parser.add_argument("--tag", required=True)
    parser.add_argument("--repo", required=True)
    parser.add_argument("--notes", required=True, type=pathlib.Path)
    parser.add_argument("--public-key", required=True, type=pathlib.Path)
    parser.add_argument("--out", required=True, type=pathlib.Path)
    args = parser.parse_args()

    if not re.fullmatch(r"v(?:0|[1-9][0-9]*)\.(?:0|[1-9][0-9]*)\.(?:0|[1-9][0-9]*)", args.tag):
        raise ValueError("Expected a stable version tag (vMAJOR.MINOR.PATCH)")
    if args.repo != "rimhubapp/rimhub":
        raise ValueError("RimHub updates come from rimhubapp/rimhub")

    version = args.tag[1:]
    name = f"rimhub_{version}_x64-setup.exe"
    installer = args.dir / name
    if not 0 < installer.stat().st_size <= 128 * 1024 * 1024:
        raise ValueError("Installer size is outside the updater's limit")
    signature = installer.with_suffix(".exe.sig").read_text(encoding="utf-8").strip()
    decoded = base64.b64decode(signature, validate=True)
    comment = decoded.decode("utf-8").splitlines()[2]
    if not comment.startswith("trusted comment: timestamp:") or not comment.endswith(f"\tfile:{name}"):
        raise ValueError("Signature does not name this version's installer")
    key = public_key(args.public_key)
    test_key = pathlib.Path(__file__).resolve().parents[2] / "rimhub/tests/fixtures/update/test.key.pub"
    if key == public_key(test_key):
        raise ValueError("The test signing key cannot be used for a release")
    with tempfile.TemporaryDirectory() as temp:
        sig_path = pathlib.Path(temp) / "installer.minisig"
        sig_path.write_bytes(decoded)
        subprocess.run(
            ["minisign", "-Vm", str(installer), "-x", str(sig_path), "-P", key],
            check=True,
        )

    manifest = {
        "version": version,
        "notes": args.notes.read_text(encoding="utf-8").strip(),
        "pub_date": datetime.datetime.now(datetime.timezone.utc).isoformat(timespec="seconds"),
        "platforms": {
            "windows-x86_64": {
                "url": f"https://github.com/{args.repo}/releases/download/{args.tag}/{name}",
                "format": "nsis",
                "signature": signature,
            }
        },
    }
    body = (json.dumps(manifest, ensure_ascii=False, indent=2) + "\n").encode("utf-8")
    if len(body) > 256 * 1024:
        raise ValueError("Manifest exceeds the updater's size limit")
    args.out.write_bytes(body)
    print(f"Wrote {args.out} for {args.tag}")


if __name__ == "__main__":
    try:
        main()
    except (OSError, ValueError, IndexError, subprocess.CalledProcessError) as error:
        sys.exit(f"Unable to generate a signed update manifest: {error}")

#!/usr/bin/env python3
"""Downloads the official client mappings for a Minecraft version and verifies the SHA-1.
Usage: fetch_client_mappings.py <version> <out.txt>
"""
import hashlib
import json
import sys
import urllib.request

MANIFEST = "https://piston-meta.mojang.com/mc/game/version_manifest_v2.json"


def fetch(url):
    with urllib.request.urlopen(url, timeout=60) as response:
        return response.read()


def main():
    if len(sys.argv) != 3:
        raise SystemExit("usage: fetch_client_mappings.py <version> <out.txt>")
    version, out = sys.argv[1], sys.argv[2]
    manifest = json.loads(fetch(MANIFEST))
    entry = next((v for v in manifest["versions"] if v["id"] == version), None)
    if entry is None:
        raise SystemExit("version not in manifest: " + version)
    version_json = json.loads(fetch(entry["url"]))
    mappings = version_json["downloads"]["client_mappings"]
    data = fetch(mappings["url"])
    actual = hashlib.sha1(data).hexdigest()
    if actual != mappings["sha1"]:
        raise SystemExit(f"sha1 mismatch: expected {mappings['sha1']}, got {actual}")
    with open(out, "wb") as handle:
        handle.write(data)
    print(f"wrote {len(data)} bytes of client mappings for {version} to {out} (sha1 {actual})")


if __name__ == "__main__":
    main()

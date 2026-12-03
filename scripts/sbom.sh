#!/usr/bin/env bash
# CycloneDX SBOM for every workspace package (ARCHITECTURE §15, supply chain). cargo-cyclonedx
# writes its file next to each manifest, so this collects them under `target/sbom/<package>.cdx.json`
# and leaves nothing behind in the tree.
#
#   scripts/sbom.sh [output-dir]
#
# Needs cargo-cyclonedx 0.5.10: `cargo install cargo-cyclonedx --version 0.5.10 --locked`.
set -euo pipefail

root=$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)
out=${1:-$root/target/sbom}

if ! cargo cyclonedx --version >/dev/null 2>&1; then
    echo "sbom: cargo-cyclonedx missing: cargo install cargo-cyclonedx --version 0.5.10 --locked" >&2
    exit 2
fi

mkdir -p "$out"
cd "$root"

python3 - "$out" <<'PY'
import json
import os
import shutil
import subprocess
import sys

out = sys.argv[1]
meta = json.loads(subprocess.check_output(["cargo", "metadata", "--format-version", "1"]))
members = [package for package in meta["packages"] if package["source"] is None]

for package in members:
    name = package["name"]
    manifest = package["manifest_path"]
    staged = f".sbom-{name}"
    subprocess.run(
        [
            "cargo", "cyclonedx",
            "--manifest-path", manifest,
            "--format", "json",
            "--spec-version", "1.6",
            "--override-filename", staged,
        ],
        check=True,
        stdout=subprocess.DEVNULL,
    )
    produced = os.path.join(os.path.dirname(manifest), f"{staged}.json")
    if not os.path.exists(produced):
        sys.exit(f"sbom: cargo-cyclonedx produced no file for {name}")
    shutil.move(produced, os.path.join(out, f"{name}.cdx.json"))
    print(f"{name}.cdx.json")

# cargo-cyclonedx also drops staged files beside other members; leave the tree as we found it.
for root, dirs, files in os.walk("."):
    if os.path.abspath(root).startswith(os.path.abspath("target")):
        dirs[:] = []
        continue
    for stale in [f for f in files if f.startswith(".sbom-") and f.endswith(".json")]:
        os.remove(os.path.join(root, stale))
PY

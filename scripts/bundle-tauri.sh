#!/usr/bin/env bash
# Build the desktop app's bundles for the host OS (ARCHITECTURE §17, `docs/desktop.md` §9):
#
#   Linux   -> .deb, .rpm, AppImage
#   macOS   -> .dmg (codesign + notarize when APPLE_* is set)
#   Windows -> .msi (Authenticode when the certificate is configured)
#
#   scripts/bundle-tauri.sh [bundles]
#
# The Rust shell needs libgtk-3-dev, libwebkit2gtk-4.1-dev and libayatana-appindicator3-dev; the
# bundler needs tauri-cli (`cargo install tauri-cli --version '^2' --locked`). Prints one path per
# built bundle so CI never guesses where they landed.
set -euo pipefail

root=$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)

case "$(uname -s)" in
Linux) default_bundles="deb,rpm,appimage" ;;
Darwin) default_bundles="dmg" ;;
*)
    echo "bundle-tauri: this host ($(uname -s)) is not a packaging target" >&2
    exit 2
    ;;
esac
bundles=${1:-$default_bundles}

if ! cargo tauri --version >/dev/null 2>&1; then
    echo "bundle-tauri: tauri-cli missing: cargo install tauri-cli --version '^2' --locked" >&2
    exit 2
fi

cd "$root/ui"
npm ci --silent
npm run build

# The installed app must work on its own: the monitor and the CLI ship beside the shell as Tauri
# sidecars (`bundle.externalBin`), so an installed package needs no separate download. A source
# checkout keeps using the headless binaries directly — this copy exists only for the bundler.
triple=$(rustc -vV | sed -n 's/^host: //p')
ext=""
case "$(uname -s)" in
MINGW* | MSYS* | CYGWIN*) ext=".exe" ;;
esac
cargo build --release -p cli -p daemon
mkdir -p binaries
cp "$root/target/release/agenthound$ext" "binaries/agenthound-$triple$ext"
cp "$root/target/release/agenthoundd$ext" "binaries/agenthoundd-$triple$ext"

cargo tauri build --features desktop --bundles "$bundles"

# Bundle paths, whatever the platform put them in.
found=0
while IFS= read -r bundle; do
    echo "$bundle"
    found=1
done < <(find "$root/target/release/bundle" -type f \( -name '*.deb' -o -name '*.rpm' -o -name '*.AppImage' -o -name '*.dmg' -o -name '*.msi' \) 2>/dev/null | sort)
if [ "$found" -eq 0 ]; then
    echo "bundle-tauri: no bundle produced for $bundles" >&2
    exit 1
fi

#!/usr/bin/env bash
# Build the desktop app's bundles for the host OS (ARCHITECTURE §17, `docs/desktop.md` §9):
#
#   Linux   -> .deb, .rpm, AppImage
#   macOS   -> .dmg (codesign + notarize when APPLE_* is set)
#   Windows -> .msi (Authenticode when the certificate is configured)
#
#   scripts/bundle-tauri.sh [bundles]
#
# The Rust shell needs libgtk-3-dev, libwebkit2gtk-4.1-dev and libayatana-appindicator3-dev.
# The Tauri CLI comes from npm (`@tauri-apps/cli`), pinned to the `tauri` crate's own minor, so the
# two versions cannot drift and no `cargo install tauri-cli` is required. Prints one path per built
# bundle so CI never guesses where they landed.
set -euo pipefail

root=$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)

case "$(uname -s)" in
Linux) default_bundles="deb,rpm,appimage" ;;
Darwin) default_bundles="dmg" ;;
MINGW* | MSYS* | CYGWIN*) default_bundles="msi" ;;
*)
    echo "bundle-tauri: this host ($(uname -s)) is not a packaging target" >&2
    exit 2
    ;;
esac
bundles=${1:-$default_bundles}

# The CLI refuses to bundle when `@tauri-apps/api` and the `tauri` crate differ, so both come from
# one number: the crate's version in Cargo.lock.
tauri_version=$(sed -n '/^name = "tauri"$/{n;s/^version = "\(.*\)"$/\1/p;q;}' "$root/Cargo.lock")
if [ -z "$tauri_version" ]; then
    echo "bundle-tauri: no \`tauri\` entry in $root/Cargo.lock" >&2
    exit 1
fi
tauri_minor=${tauri_version%.*}

cd "$root/ui"
npm ci --silent

api_version=$(node -p "require('@tauri-apps/api/package.json').version")
case "$api_version" in
"$tauri_minor".*) ;;
*)
    echo "bundle-tauri: @tauri-apps/api $api_version does not match the tauri crate $tauri_version" >&2
    echo "bundle-tauri: pin \"@tauri-apps/api\" to $tauri_minor.x in ui/package.json" >&2
    exit 1
    ;;
esac

run_tauri() {
    npx --yes "@tauri-apps/cli@$tauri_minor" "$@"
}

# The CLI rewrites ui/Cargo.toml (`tauri-build = { version = "2", features = [] }`) while it
# bundles; restore the original on any exit so a packaging run leaves the tree clean.
manifest="$root/ui/Cargo.toml"
manifest_backup=$(mktemp)
cp "$manifest" "$manifest_backup"
trap 'cp -f "$manifest_backup" "$manifest" 2>/dev/null || true; rm -f "$manifest_backup"' EXIT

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

# A marker so only the bundles this run built are printed: an older run's files sit in the same
# directory and must not be mistaken for this run's artifacts.
marker="$root/target/release/.bundle-start"
touch "$marker"
run_tauri build --features desktop --bundles "$bundles"

found=0
while IFS= read -r bundle; do
    echo "$bundle"
    found=1
done < <(find "$root/target/release/bundle" -type f -newer "$marker" \( -name '*.deb' -o -name '*.rpm' -o -name '*.AppImage' -o -name '*.dmg' -o -name '*.msi' \) 2>/dev/null | sort)
rm -f "$marker"
if [ "$found" -eq 0 ]; then
    echo "bundle-tauri: no bundle produced for $bundles" >&2
    exit 1
fi

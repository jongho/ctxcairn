#!/usr/bin/env bash
# Builds the installers for the current OS, each with both apps: CtxCairn and CtxCairn Preview.
# Arguments go to `tauri build` (--debug, --target <triple>). Prints the installers' paths, one per line, at the end.
#
#   macOS    a .dmg with the two apps side by side (inside the other app, Finder wouldn't find the preview app)
#   Windows  -setup.exe and .msi, which also register the preview app for "Open with"
#   Linux    .deb and .rpm with both; an AppImage holds one app, so it has CtxCairn alone
set -euo pipefail
cd "$(dirname "$0")/.."

tauri="$PWD/node_modules/.bin/tauri"
version="$(node -p 'require("./package.json").version')"
target_dir="${CARGO_TARGET_DIR:-$PWD/target}"
profile=release
triple=""
previous=""
for arg in "$@"; do
  [ "$arg" = --debug ] && profile=debug
  [ "$previous" = --target ] && triple="$arg"
  previous="$arg"
done
built="$target_dir${triple:+/$triple}/$profile"
bundles="$built/bundle"
# Where the config files in this folder look, whatever the profile and target.
staged=target/packaging
rm -rf "$staged" && mkdir -p "$staged"
# Installers of an earlier version must not be taken for this one's.
rm -rf "$bundles"

case "$(uname -s)" in
  Darwin)
    (cd src-preview && "$tauri" build --bundles app "$@")
    "$tauri" build --bundles app "$@"
    root="$staged/dmg"
    mkdir -p "$root" "$bundles/dmg"
    ditto "$bundles/macos/CtxCairn.app" "$root/CtxCairn.app"
    ditto "$bundles/macos/CtxCairn Preview.app" "$root/CtxCairn Preview.app"
    ln -s /Applications "$root/Applications"
    arch="$(uname -m)"
    [ "$triple" = universal-apple-darwin ] && arch=universal
    dmg="$bundles/dmg/CtxCairn_${version}_$arch.dmg"
    hdiutil create -volname CtxCairn -srcfolder "$root" -fs HFS+ -format UDZO -ov "$dmg" >&2
    tar -czf "$bundles/dmg/CtxCairn_${version}_$arch.app.tar.gz" -C "$root" CtxCairn.app "CtxCairn Preview.app"
    ;;
  Linux)
    (cd src-preview && "$tauri" build --no-bundle "$@")
    cp "$built/ctxcairn-preview" "$staged/"
    "$tauri" build --config packaging/linux/tauri.json "$@"
    ;;
  *)
    (cd src-preview && "$tauri" build --no-bundle "$@")
    cp "$built/ctxcairn-preview.exe" "$staged/"
    node packaging/windows/registration.mjs "$staged"
    "$tauri" build --config packaging/windows/tauri.json "$@"
    ;;
esac

find "$bundles" -maxdepth 2 -type f \( -name '*.dmg' -o -name '*.app.tar.gz' -o -name '*.deb' -o -name '*.rpm' -o -name '*.AppImage' -o -name '*-setup.exe' -o -name '*.msi' \)

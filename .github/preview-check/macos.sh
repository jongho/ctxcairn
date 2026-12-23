#!/bin/bash
# Usage: macos.sh <.dmg>
set -u
mount="$(mktemp -d)"
hdiutil attach "$1" -nobrowse -readonly -mountpoint "$mount" >/dev/null
ls -l "$mount"
app="$mount/CtxCairn Preview.app"
here="$(cd "$(dirname "$0")" && pwd)"
out="$RUNNER_TEMP/preview"
work="$RUNNER_TEMP/files"
lsregister=/System/Library/Frameworks/CoreServices.framework/Frameworks/LaunchServices.framework/Support/lsregister
mkdir -p "$out" "$work"
failed=0
check() { if eval "$2"; then echo "PASS $1"; else echo "FAIL $1"; failed=1; fi; }

cp src-tauri/icons/128x128.png "$work/picture.png"
cp src-preview/src/main.rs "$work/code file.rs"
printf 'print("hi")\n' > "$work/한글 이름.py"
printf 'const a: number = 1;\n' > "$work/types.ts"
printf 'a = 1\n' > "$work/conf.toml"
printf 'package main\n' > "$work/main.go"
printf 'plain\n' > "$work/notes.txt"
printf '%%PDF-1.4\n' > "$work/doc.pdf"
printf 'PK\003\004' > "$work/doc.docx"
printf 'x' > "$work/doc.hwp"
# One more file for every extension the app registers, so none takes over a default app unnoticed.
for ext in $(jq -r '.bundle.fileAssociations[].ext[]' src-preview/tauri.macos.conf.json) toml sql ini cfg java tsx diff patch ttf otf md html json yaml xml plist; do
  printf 'x\n' > "$work/any.$ext"
done
files=("$work"/*)
swiftc -o "$RUNNER_TEMP/apps" "$here/apps.swift"

# The build folder's copy may be registered already; only the installed one counts.
"$lsregister" -u "$app" 2>/dev/null
for built in "$PWD"/target/release/bundle/macos "$PWD"/target/*/release/bundle/macos; do "$lsregister" -u "$built/CtxCairn Preview.app" 2>/dev/null; done
"$lsregister" -u "$PWD/target/packaging/dmg/CtxCairn Preview.app" 2>/dev/null
echo "== before"; "$RUNNER_TEMP/apps" "${files[@]}" | tee "$out/before.txt"

echo "== nested in another app, as an installer with one app would leave it"
host="/Applications/CtxCairn Host.app"
mkdir -p "$host/Contents/MacOS" "$host/Contents/Applications"
printf '#!/bin/sh\nsleep 1\n' > "$host/Contents/MacOS/host"; chmod +x "$host/Contents/MacOS/host"
/usr/libexec/PlistBuddy -c 'Add :CFBundleIdentifier string test.example.host' -c 'Add :CFBundleExecutable string host' \
  -c 'Add :CFBundlePackageType string APPL' -c 'Add :CFBundleName string CtxCairn Host' "$host/Contents/Info.plist" >/dev/null
ditto "$app" "$host/Contents/Applications/CtxCairn Preview.app"
sleep 10; "$RUNNER_TEMP/apps" "$work/picture.png" | sed 's/^/copied:   /' | tee "$out/nested.txt"
open "$host"; sleep 8; "$RUNNER_TEMP/apps" "$work/picture.png" | sed 's/^/launched: /' | tee -a "$out/nested.txt"
"$lsregister" -f "$host/Contents/Applications/CtxCairn Preview.app"; sleep 2
"$RUNNER_TEMP/apps" "$work/picture.png" | sed 's/^/registered by path: /' | tee -a "$out/nested.txt"
"$lsregister" -u "$host/Contents/Applications/CtxCairn Preview.app"; "$lsregister" -u "$host"; rm -rf "$host"

echo "== side by side in Applications"
ditto "$app" "/Applications/CtxCairn Preview.app"
sleep 10; "$RUNNER_TEMP/apps" "${files[@]}" > "$out/copied.txt"
grep -q 'preview=/Applications' "$out/copied.txt" && echo "found without registering" || { echo "needs registering"; "$lsregister" -f "/Applications/CtxCairn Preview.app"; sleep 3; }
"$RUNNER_TEMP/apps" "${files[@]}" | tee "$out/after.txt"
grep "preview=no" "$out/after.txt" | cut -f1,2 | sed 's/^/not offered: /'
# macOS takes .ts and .mts for video. Before macOS 26 it knows no type for .toml, .sql, .ini, and
# .cfg; claiming those by extension would take them from TextEdit on the versions that do.
except="ts|mts|plist"
[ "$(sw_vers -productVersion | cut -d. -f1)" -ge 26 ] || except="$except|toml|sql|ini|cfg"
check "offered for every file but the known exceptions" '! grep "preview=no" "$out/after.txt" | cut -f1 | grep -qvE "\.($except)$"'
awk -F'\t' 'NR == FNR { was[$1] = $3; next } was[$1] != "default=none" && was[$1] != $3 { print "taken over: " $1, was[$1], "->", $3 }' "$out/before.txt" "$out/after.txt" | tee "$out/taken.txt"
check "defaults unchanged where there was one" '[ ! -s "$out/taken.txt" ]'

echo "== opening"
log="$out/app.log"; : > "$log"
preview() { open -a "/Applications/CtxCairn Preview.app" --env CTXCAIRN_TRACE=1 --stderr "$log" "$@"; }
preview "$work/picture.png"; sleep 15
check "cold start opens the picture" 'grep -q "file_open picture.png image" "$log"'
check "cold start opens one window" '[ "$(grep -c "preview: window" "$log")" = 1 ]'
screencapture -x "$out/1-picture.png"
open -a "/Applications/CtxCairn Preview.app" "$work/code file.rs" "$work/한글 이름.py"; sleep 6
check "running app opens code" 'grep -q "file_open code file.rs text" "$log"'
check "running app opens a Hangul name" '[ "$(grep -c "\.py text" "$log")" = 1 ]'
open -a "/Applications/CtxCairn Preview.app" "$work/picture.png"; sleep 3
check "an open file is focused, not opened twice" 'grep -q "focus picture.png" "$log"'
check "one process" '[ "$(pgrep -f "CtxCairn Preview.app/Contents/MacOS" | wc -l | tr -d " ")" = 1 ]'
screencapture -x "$out/2-code.png"
pkill -f "CtxCairn Preview.app/Contents/MacOS"; sleep 2
log2="$out/app-empty.log"; : > "$log2"
open -a "/Applications/CtxCairn Preview.app" --env CTXCAIRN_TRACE=1 --stderr "$log2"; sleep 8
check "started alone shows the empty window" 'grep -q "window CtxCairn Preview" "$log2"'
screencapture -x "$out/3-empty.png"
pkill -f "CtxCairn Preview.app/Contents/MacOS"

echo "== documents"
log3="$out/app-doc.log"; : > "$log3"
printf '# Title\n\n![p](picture.png)\n\n```mermaid\ngraph LR\n  A --> B\n```\n' > "$work/doc.md"
printf '{"a":[1,2]}\n' > "$work/data.json"
open -a "/Applications/CtxCairn Preview.app" --env CTXCAIRN_TRACE=1 --stderr "$log3" "$work/data.json"; sleep 6
open -a "/Applications/CtxCairn Preview.app" "$work/doc.md"; sleep 8
check "a document is rendered with its image" 'grep -q "file_open doc.md image" "$log3"'
screencapture -x "$out/4-document.png"
pkill -f "CtxCairn Preview.app/Contents/MacOS"

echo "== handing a file to the main app"
ditto "$mount/CtxCairn.app" /Applications/CtxCairn.app; sleep 8
main="$out/main.log"; : > "$main"
open -b org.zwolf.ctxcairn --env CTXCAIRN_TRACE=1 --stderr "$main" "$work/doc.md"; sleep 20
check "cold start opens the file" 'grep -q "rpc md_render ok" "$main"'
screencapture -x "$out/5-main.png"
open -b org.zwolf.ctxcairn "$work/code file.rs"; sleep 8
check "running main app opens the file" '[ "$(grep -c "rpc local_path ok" "$main")" -ge 2 ]'
screencapture -x "$out/6-main-running.png"
pkill -f "CtxCairn.app/Contents/MacOS"
grep -E "^rpc (open_repo|local_path|md_render|file_open|text_view)" "$main"
echo "== log"; cat "$log" "$log2"
exit $failed

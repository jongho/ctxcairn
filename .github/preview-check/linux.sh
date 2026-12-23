#!/bin/bash
# Usage: linux.sh <.deb>. Installs it and checks the preview app's desktop entry and that files reach it.
set -u
out="$RUNNER_TEMP/preview"; work="$RUNNER_TEMP/files"; mkdir -p "$out" "$work"
failed=0
check() { if eval "$2"; then echo "PASS $1"; else echo "FAIL $1"; failed=1; fi; }
sudo apt-get install -y "$1" xvfb desktop-file-utils imagemagick dbus-x11 libglib2.0-bin >/dev/null
desktop=/usr/share/applications/ctxcairn-preview.desktop
desktop-file-validate "$desktop"
check "desktop entry is valid" 'desktop-file-validate "$desktop"'
for type in image/png application/pdf text/markdown application/json text/plain; do
  check "offered for $type" "gio mime $type | grep -q ctxcairn-preview.desktop"
done
check "icon installed" 'ls /usr/share/icons/hicolor/128x128/apps/ctxcairn-preview.png'
cp src-tauri/icons/128x128.png "$work/picture.png"; cp src-preview/src/main.rs "$work/code file.rs"
printf '# Title\n\n![p](picture.png)\n' > "$work/한글.md"
export log="$out/linux.log" work out CTXCAIRN_TRACE=1 WEBKIT_DISABLE_COMPOSITING_MODE=1
xvfb-run -a -s "-screen 0 1280x900x24" dbus-run-session -- bash -c '
  gio launch /usr/share/applications/ctxcairn-preview.desktop "$work/picture.png" 2>"$log" & sleep 12
  gio launch /usr/share/applications/ctxcairn-preview.desktop "$work/code file.rs" "$work/한글.md" 2>>"$log.2"; sleep 8
  import -window root "$out/linux-1.png"
  pkill ctxcairn-previe; ctxcairn-app "$work/한글.md" 2>"$log.main" & sleep 15; import -window root "$out/linux-2.png"
  timeout 20 ctxcairn-app "$work/code file.rs" 2>"$log.second"; echo "$?" > "$log.second-exit"; sleep 6
  pgrep -c -x ctxcairn-app > "$log.count-file"; import -window root "$out/linux-3.png"
  ctxcairn-app 2>/dev/null & sleep 12; pgrep -c -x ctxcairn-app > "$log.count-plain"; pkill -x ctxcairn-app'
cat "$log"
check "opens a picture" 'grep -q "file_open picture.png image" "$log"'
check "opens code from a second start" 'grep -q "file_open code file.rs text" "$log"'
check "renders a document" 'grep -q "file_open 한글.md image" "$log"'
check "main app opens a file" 'grep -q "rpc md_render ok" "$log.main"'
cat "$log.main" | grep -E "^rpc (open_repo|path_inside|local_path)" | head -20
check "a second start with a file ends" '[ "$(cat "$log.second-exit")" = 0 ]'
check "the running main app opens that file" 'grep -q "rpc path_inside ok" "$log.main"'
check "and no second app stays" '[ "$(cat "$log.count-file")" = 1 ]'
check "a plain second start is a window of its own" '[ "$(cat "$log.count-plain")" = 2 ]'
exit $failed

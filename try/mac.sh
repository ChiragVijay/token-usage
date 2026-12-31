#!/bin/bash
# mac.sh <binary> <name> [old]
B=$1; N=$2; S=shots; mkdir -p $S; export TOKEN_USAGE_DATA_DIR=$RUNNER_TEMP/data-$N; rm -rf "$TOKEN_USAGE_DATA_DIR"; mkdir -p "$TOKEN_USAGE_DATA_DIR"
echo '{"online":false}' > "$TOKEN_USAGE_DATA_DIR/settings.json"; echo '{"x":60,"y":80,"width":700,"height":600}' > "$TOKEN_USAGE_DATA_DIR/window.json"
see(){ sleep 1.2; echo "[$N] $1"; ./probe wins $P; screencapture -x "$S/$N-$((++i))-${1// /-}.png" 2>/dev/null; }
click(){ ./probe click $P $I $1; }
start(){ "$B" $1 > log-$N.txt 2>&1 & P=$!; for t in $(seq 20); do sleep 1; I=$(./probe icon $P) && [ "${I#* }" -lt 40 ] && break; done; echo "[$N] icon at $I"; sleep 2; }
start; see "started"
open -a TextEdit; sleep 3; osascript -e 'tell application "TextEdit" to make new document' >/dev/null 2>&1; sleep 1
if [ "$3" = old ]; then
  ./probe close $P; see "closed"; click; sleep 1; ./probe key $P 125 125 36; see "chose Quick view in the menu"; kill $P; exit 0
fi
see "another app in front"; click; see "click with window open behind"; click; see "second click"
./probe close $P; see "closed"; click; see "click while closed"
./probe click $P 640 700; see "click elsewhere"
click; sleep 1; G=$(./probe wins $P | grep OURS | grep 'h=580' | sed -E 's/.* x=([0-9.-]+) y=([0-9.-]+) .*/\1 \2/'); set -- $G
./probe click $P $(echo "$1+320" | bc) $(echo "$2+554" | bc); see "Open window in quick view"
click right; see "right click"; ./probe key $P 53; click ctrl; see "control click"; ./probe key $P 53; sleep 1; see "menus dismissed"
./probe close $P; sleep 1; click right; sleep 1; ./probe key $P 125 125 36; see "Quick view from the menu while closed"
click; sleep 1; click right; sleep 1; ./probe key $P 125 36; see "Open Token Usage from the menu"
./probe full $P; sleep 3; see "full screen"; ./probe close $P; see "closed from full screen"; click; see "click after full screen"; click; click right; sleep 1; ./probe key $P 125 36; see "reopened after full screen"
click; click right; sleep 1; ./probe key $P 126 36; sleep 2; kill -0 $P 2>/dev/null && { echo "[$N] STILL RUNNING"; see "after quit"; kill $P; } || echo "[$N] quit from the menu ok"
for f in $S/$N-*full-screen.png $S/$N-*after-full*.png; do sips -Z 900 -s format jpeg -s formatOptions 45 $f --out /tmp/x.jpg >/dev/null && echo "IMG $(basename $f) $(base64 -i /tmp/x.jpg | tr -d '\n')"; done
start --tray; see "tray start"; click; see "click after tray start"; kill $P; cat log-$N.txt; exit 0

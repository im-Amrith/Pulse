#!/bin/bash
# Starts Pulse in smoke-test mode, measures it after 8 seconds, then waits for it to exit.
# Memory is Pulse plus the WebKit processes macOS starts for its web view, using `footprint`
# (the number Activity Monitor shows in its Memory column) where available, else resident size.
set -u
EXE="$1"
PULSE_SMOKE_TEST=1 "$EXE" > smoke.log 2>&1 &
PID=$!
sleep 8
total=0
for p in $PID $(pgrep -f 'com.apple.WebKit.(WebContent|Networking|GPU)'); do
  name=$(ps -o comm= -p "$p" | xargs basename)
  # footprint prints a header like "Pulse [123]: 64-bit    Footprint: 45 MB (16384 bytes per page)"
  mb=$(footprint -p "$p" 2>/dev/null | sed -nE 's/.*Footprint: ([0-9.]+) (KB|MB|GB).*/\1 \2/p' | head -1 | awk '{v=$1; if ($2=="KB") v/=1024; if ($2=="GB") v*=1024; print int(v+0.5)}')
  [ -z "$mb" ] && mb=$(( $(ps -o rss= -p "$p") / 1024 ))
  echo "  $name ($p): ${mb} MB"
  total=$(( total + mb ))
done
echo "PULSE_MEMORY total: ${total} MB (Pulse and its WebKit processes)"
wait $PID; code=$?
grep -v '^\s*$' smoke.log | tail -20
grep -q 'PULSE_SMOKE .*"hub":true' smoke.log && grep -q '"window":true' smoke.log && exit 0
echo "Smoke test failed (exit code $code)"; exit 1

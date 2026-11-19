#!/bin/sh
# Mide footprint, CPU en reposo, wake-ups y throughput de una instancia de GerTerm.
# Uso: ./scripts/bench.sh   (con GerTerm abierto)
set -eu
G="${GERTERM:-$(dirname "$0")/../target/release/gerterm}"
PID=$(pgrep -f 'MacOS/gerterm|release/gerterm' | head -1)
[ -n "$PID" ] || { echo "GerTerm no está corriendo"; exit 1; }
echo "== Memoria (footprint)"; footprint "$PID" | grep -E 'Footprint|IOSurface|MALLOC_SMALL'
echo "== CPU / wake-ups en reposo (10 s)"
top -l 2 -s 10 -pid "$PID" -stats pid,cpu,idlew,threads,mem | tail -1
TMP=$(mktemp -d)
seq 1 3000000 > "$TMP/big.txt"
PANE=$("$G" panes | awk 'NR==1{print $1}')
"$G" send --pane "$PANE" "{ time cat $TMP/big.txt; } 2> $TMP/t.txt"
"$G" send --pane "$PANE" "$(printf '\r')"
sleep 8
echo "== Throughput (30 MB con cat)"; cat "$TMP/t.txt"
rm -rf "$TMP"

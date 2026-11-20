#!/bin/sh
# Benchmark rápido sobre una instancia AISLADA (nunca sobre la que tienes abierta).
#   ./scripts/bench.sh
set -eu
H="$(dirname "$0")/vord-test.sh"
"$H" start
trap '"$H" stop >/dev/null' EXIT
sleep 2
"$H" bench

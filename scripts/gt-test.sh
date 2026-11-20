#!/bin/bash
# Arnés de pruebas de GerTerm.
#
# Lanza y controla una instancia AISLADA (config, sesión, socket y PID propios
# en $GT_TEST_DIR). Nunca toca la instancia que el usuario tiene abierta: no
# usa pkill/killall ni el socket por defecto.
#
#   ./scripts/gt-test.sh help
#
# Compatible con el bash 3.2 de macOS.

set -euo pipefail

REPO="$(cd "$(dirname "$0")/.." && pwd)"
BIN="${GT_BIN:-$REPO/target/release/gerterm}"
DIR="${GT_TEST_DIR:-/tmp/gerterm-test-${USER:-user}}"
RESULTS="${GT_RESULTS:-$REPO/test-results}"
export XDG_CONFIG_HOME="$DIR/cfg"
export GERTERM_SOCKET="$DIR/gt.sock"
PIDFILE="$DIR/gerterm.pid"
LOG="$XDG_CONFIG_HOME/gerterm/gerterm.log"

die() { echo "gt-test: $*" >&2; exit 1; }
now_ms() { python3 -I -c 'import time; print(int(time.time()*1000))'; }

pid() {
  [ -f "$PIDFILE" ] || return 1
  local p; p="$(cat "$PIDFILE")"
  kill -0 "$p" 2>/dev/null || return 1
  # Verificar que el PID sigue siendo nuestro binario (y no un PID reciclado).
  ps -o command= -p "$p" | grep -q "$BIN" || return 1
  echo "$p"
}

require_running() { pid >/dev/null || die "la instancia de prueba no está corriendo (usa: start)"; }

cli() { "$BIN" "$@"; }

wait_ping() {
  local i=0
  while [ $i -lt 100 ]; do
    if cli ping >/dev/null 2>&1; then return 0; fi
    sleep 0.1; i=$((i + 1))
  done
  return 1
}

write_config() {
  mkdir -p "$XDG_CONFIG_HOME/gerterm"
  if [ -n "${1:-}" ]; then
    cp "$1" "$XDG_CONFIG_HOME/gerterm/config.toml"
  else
    # Sin sonidos ni rebotes del Dock: las pruebas no deben molestar al usuario.
    cat > "$XDG_CONFIG_HOME/gerterm/config.toml" <<'EOF'
notify_sound = false
notify_bounce = false
scrollback = 5000
EOF
  fi
}

cmd_build() {
  # shellcheck disable=SC1091
  [ -f "$HOME/.cargo/env" ] && . "$HOME/.cargo/env"
  (cd "$REPO" && cargo build --release -p gerterm)
}

cmd_start() {
  local keep=0 config="" open="$REPO"
  while [ $# -gt 0 ]; do
    case "$1" in
      --keep-session) keep=1 ;;
      --config) config="$2"; shift ;;
      --open) open="$2"; shift ;;
      *) die "opción desconocida: $1" ;;
    esac
    shift
  done
  pid >/dev/null && die "ya hay una instancia de prueba (PID $(pid)); usa stop"
  [ -x "$BIN" ] || cmd_build
  if [ $keep -eq 1 ]; then
    rm -f "$PIDFILE" "$GERTERM_SOCKET"
  else
    rm -rf "$DIR"
  fi
  mkdir -p "$DIR" "$RESULTS"
  write_config "$config"
  : > "$DIR/stdout.log"
  local t0; t0="$(now_ms)"
  GERTERM_LOG="${GERTERM_LOG:-debug}" nohup "$BIN" "$open" >>"$DIR/stdout.log" 2>&1 &
  echo $! > "$PIDFILE"
  if ! wait_ping; then
    echo "--- stdout:"; tail -20 "$DIR/stdout.log" || true
    echo "--- log:"; tail -20 "$LOG" 2>/dev/null || true
    die "la instancia no respondió al ping en 10 s"
  fi
  local t1; t1="$(now_ms)"
  echo "PID $(cat "$PIDFILE")  listo en $((t1 - t0)) ms (lanzamiento → ping)"
  grep -E 'primer frame|ventana lista|celda' "$LOG" | tail -3 | sed 's/^/  /' || true
}

cmd_stop() {
  local p
  if ! p="$(pid)"; then
    rm -f "$PIDFILE"; echo "no estaba corriendo"; return 0
  fi
  cli key cmd+q >/dev/null 2>&1 || true
  local i=0
  while kill -0 "$p" 2>/dev/null && [ $i -lt 50 ]; do sleep 0.1; i=$((i + 1)); done
  if kill -0 "$p" 2>/dev/null; then
    echo "no cerró con cmd+q; SIGTERM"; kill -TERM "$p" 2>/dev/null || true; sleep 1
  fi
  if kill -0 "$p" 2>/dev/null; then
    echo "SIGKILL"; kill -KILL "$p" 2>/dev/null || true
  fi
  rm -f "$PIDFILE"
  echo "detenida (PID $p)"
}

cmd_kill9() {
  local p; p="$(pid)" || die "no está corriendo"
  kill -KILL "$p"; rm -f "$PIDFILE"; echo "SIGKILL a $p (simula un crash)"
}

# Métricas de un intervalo: CPU, wake-ups, hilos, memoria, fds, zombis y el
# delta de los contadores internos (`gerterm stats`).
cmd_metrics() {
  require_running
  local secs="${1:-10}" p; p="$(pid)"
  local s0 s1 topline fp fds zomb kids
  s0="$(cli stats)"
  # top da 2 muestras; IDLEW es acumulado desde que arrancó el proceso, así
  # que los wake-ups del intervalo son la diferencia entre ambas.
  topline="$(top -l 2 -s "$secs" -pid "$p" -stats pid,cpu,idlew,threads 2>/dev/null | awk -v p="$p" '$1==p' | tail -2 | tr '\n' ' ')"
  s1="$(cli stats)"
  fp="$(footprint "$p" 2>/dev/null | sed -n 's/.*Footprint: \([0-9.]* [KMG]B\).*/\1/p' | head -1)"
  fds="$(lsof -p "$p" 2>/dev/null | wc -l | tr -d ' ')"
  kids="$(ps -A -o ppid= | awk -v p="$p" '$1==p' | wc -l | tr -d ' ')"
  zomb="$(ps -A -o ppid=,stat= | awk -v p="$p" '$1==p && $2 ~ /Z/' | wc -l | tr -d ' ')"
  S0="$s0" S1="$s1" TOP="$topline" FP="$fp" FDS="$fds" KIDS="$kids" ZOMB="$zomb" SECS="$secs" python3 -I - <<'PY'
import json, os, re
s0, s1 = json.loads(os.environ["S0"]), json.loads(os.environ["S1"])
secs = float(os.environ["SECS"])
top = os.environ["TOP"].split()   # 2 muestras de 4 columnas: pid cpu idlew threads
num = lambda s: int(re.sub(r"\D", "", s) or 0)
if len(top) >= 8:
    cpu = float(top[5])                          # %CPU del intervalo (2.ª muestra)
    idlew = max(0, num(top[6]) - num(top[2]))    # delta de wake-ups en el intervalo
    threads = num(top[7].split("/")[0])
else:
    cpu, idlew, threads = -1.0, -1, -1
d = lambda k: s1.get(k, 0) - s0.get(k, 0)
frames = d("frames")
res = {
    "interval_s": secs,
    "cpu_pct": cpu,
    "idle_wakeups": idlew,
    "idle_wakeups_per_s": round(idlew / secs, 2) if idlew >= 0 else None,
    "threads": threads,
    "footprint": os.environ["FP"],
    "fds": int(os.environ["FDS"]),
    "children": int(os.environ["KIDS"]),
    "zombies": int(os.environ["ZOMB"]),
    "frames": frames,
    "fps": round(frames / secs, 2),
    "avg_frame_build_us": round(d("build_us_total") / frames) if frames else 0,
    "avg_frame_render_us": round(d("render_us_total") / frames) if frames else 0,
    "max_frame_build_us": s1.get("build_us_max"),
    "max_frame_render_us": s1.get("render_us_max"),
    "reactor_poll_wakeups": d("reactor_poll_wakeups"),
    "reactor_ui_wakes": d("reactor_ui_wakes"),
    "reactor_bytes_read": d("reactor_bytes_read"),
    "reactor_agent_checks": d("reactor_agent_checks"),
    "panes_model": s1.get("panes_model"),
    "panes_spawned": s1.get("panes_spawned"),
    "agents": s1.get("agents"),
    "grid_cells_total": s1.get("grid_cells_total"),
    "glyphs_cached": s1.get("glyphs_cached"),
    "atlas_mono": f'{s1.get("atlas_mono_w")}x{s1.get("atlas_mono_h")}',
    "atlas_color_h": s1.get("atlas_color_h"),
    "fonts_loaded": s1.get("fonts_loaded"),
    "occluded": s1.get("occluded"),
    "window_focused": s1.get("window_focused"),
}
print(json.dumps(res, ensure_ascii=False))
PY
}

cmd_footprint() {
  require_running
  footprint "$(pid)" 2>/dev/null | grep -E 'Footprint|IOSurface|MALLOC_SMALL|MALLOC_LARGE|MALLOC_MEDIUM' || true
}

# Escribe un comando en un pane y presiona Enter.
cmd_run() {
  require_running
  [ $# -ge 2 ] || die "uso: run PANE 'comando'"
  local pane="$1"; shift
  cli send --pane "$pane" "$*"
  cli send --pane "$pane" "$(printf '\r')"
}

cmd_panes() { require_running; cli panes; }

# Primer pane del tab visible (útil como destino por defecto).
cmd_first_pane() { require_running; cli panes | awk 'NR==1{print $1}'; }

cmd_snapshot() {
  require_running
  local name="${1:?uso: snapshot NOMBRE}"
  mkdir -p "$RESULTS"
  cli snapshot "$RESULTS/$name.png"
  sips -s format jpeg -Z 1600 "$RESULTS/$name.png" --out "$RESULTS/$name.jpg" >/dev/null
  rm -f "$RESULTS/$name.png"
  echo "$RESULTS/$name.jpg"
}

cmd_log() { tail -n "${1:-40}" "$LOG"; }

# Trae la ventana de prueba al frente (necesario para medir frames: una
# ventana tapada no dibuja nada).
cmd_raise() { require_running; cli raise >/dev/null; sleep 0.5; }

# Abre un tab con el agente falso. Imprime el id del pane.
cmd_fake_agent() {
  require_running
  local args="$*"
  [ -n "$args" ] || args="--cycle working:5,blocked:3,idle:4"
  # GERTERM_AGENT: el shim de python3 de macOS cambia argv[0], así que se
  # identifica al agente por la variable de entorno (igual que un wrapper).
  cli new-tab --command "GERTERM_AGENT=claude exec python3 '$REPO/scripts/fake_agent.py' $args" \
    | python3 -I -c 'import json,sys; print(json.load(sys.stdin)["pane"])'
}

# Registra cambios de estado de los agentes: "epoch_ms pane estado".
cmd_watch_agents() {
  require_running
  local secs="${1:?uso: watch-agents SEGUNDOS ARCHIVO}" out="${2:?uso: watch-agents SEGUNDOS ARCHIVO}"
  : > "$out"
  local end=$(( $(date +%s) + secs )) prev="" cur
  while [ "$(date +%s)" -lt "$end" ]; do
    cur="$(cli agents 2>/dev/null | awk '$3!="activos"{print $1, $3}' | sort)"
    if [ "$cur" != "$prev" ]; then
      local t; t="$(now_ms)"
      echo "$cur" | while read -r p s; do [ -n "$p" ] && echo "$t $p $s"; done >> "$out"
      prev="$cur"
    fi
    sleep 0.1
  done
  echo "$(wc -l < "$out" | tr -d ' ') cambios registrados en $out"
}

# Throughput: `cat` de N MB en un pane; espera a que termine.
cmd_throughput() {
  require_running
  local pane="${1:?uso: throughput PANE [MB]}" mb="${2:-30}"
  local f="$DIR/big-$mb.txt" done_f="$DIR/tp.done" time_f="$DIR/tp.time"
  if [ ! -f "$f" ]; then
    python3 -I -c "
import sys
target = $mb * 1024 * 1024
line = 'GerTerm throughput 0123456789 abcdefghijklmnopqrstuvwxyz ÁÉÍÓÚ ñ ─│╭╮ \x1b[32mverde\x1b[0m\n'
n = target // len(line.encode())
sys.stdout.write(line * n)
" > "$f"
  fi
  rm -f "$done_f" "$time_f"
  local s0; s0="$(cli stats)"
  cmd_run "$pane" "{ time cat '$f'; } 2> '$time_f'; touch '$done_f'"
  local i=0
  while [ ! -f "$done_f" ] && [ $i -lt 1200 ]; do sleep 0.1; i=$((i + 1)); done
  [ -f "$done_f" ] || die "el cat no terminó en 120 s"
  local s1; s1="$(cli stats)"
  echo "archivo: $(du -h "$f" | cut -f1)"
  sed 's/^/  /' "$time_f"
  S0="$s0" S1="$s1" python3 -I -c '
import json, os
a, b = json.loads(os.environ["S0"]), json.loads(os.environ["S1"])
fr = b["frames"] - a["frames"]
bmax, rmax = b["build_us_max"], b["render_us_max"]
rb = b["reactor_bytes_read"] - a["reactor_bytes_read"]
print("  frames durante la prueba: %d  max build %d us  max render %d us  ocluida: %s" % (fr, bmax, rmax, b["occluded"]))
print("  bytes leídos por el reactor: %d" % rb)
'
}

cmd_bench() {
  require_running
  echo "== Reposo (10 s)"; cmd_metrics 10
  echo "== Memoria"; cmd_footprint
  echo "== Throughput (30 MB)"; cmd_throughput "$(cmd_first_pane)" 30
}

cmd_help() {
  cat <<EOF
Arnés de pruebas de GerTerm (instancia aislada en $DIR)

  build                      compila target/release/gerterm
  start [--keep-session] [--config ARCHIVO] [--open CARPETA]
                             lanza una instancia limpia y espera el ping
  stop                       cierra la instancia (cmd+q → SIGTERM → SIGKILL)
  kill9                      SIGKILL a la instancia (simula un crash)
  status                     PID si está corriendo
  cli ARGS...                ejecuta el CLI de gerterm contra la instancia
                             (stats, panes, agents, key, send, new-tab, report…)
  panes | first-pane         lista panes / id del primero
  run PANE 'comando'         escribe el comando en el pane y presiona Enter
  metrics [SEG=10]           CPU, wake-ups, hilos, memoria, fds, zombis y
                             deltas de frames/reactor (JSON en una línea)
  footprint                  desglose de memoria
  snapshot NOMBRE            captura la ventana en test-results/NOMBRE.jpg
  log [N]                    últimas N líneas del log
  raise                      trae la ventana de prueba al frente (para medir frames)
  fake-agent [ARGS]          tab con agente falso (imprime el pane)
  watch-agents SEG ARCHIVO   registra cambios de estado de agentes
  throughput PANE [MB=30]    cat de MB en el pane, tiempo y frames
  bench                      reposo + memoria + throughput
EOF
}

case "${1:-help}" in
  build) shift; cmd_build "$@" ;;
  start) shift; cmd_start "$@" ;;
  stop) cmd_stop ;;
  kill9) cmd_kill9 ;;
  status) if p="$(pid)"; then echo "corriendo (PID $p)"; else echo "detenida"; fi ;;
  pid) pid || exit 1 ;;
  cli) shift; require_running; cli "$@" ;;
  panes) cmd_panes ;;
  first-pane) cmd_first_pane ;;
  run) shift; cmd_run "$@" ;;
  metrics) shift; cmd_metrics "$@" ;;
  footprint) cmd_footprint ;;
  snapshot) shift; cmd_snapshot "$@" ;;
  log) shift; cmd_log "$@" ;;
  raise) cmd_raise ;;
  fake-agent) shift; cmd_fake_agent "$@" ;;
  watch-agents) shift; cmd_watch_agents "$@" ;;
  throughput) shift; cmd_throughput "$@" ;;
  bench) cmd_bench ;;
  help|-h|--help) cmd_help ;;
  *) die "comando desconocido: $1 (usa help)" ;;
esac

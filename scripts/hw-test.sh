#!/bin/bash
# Arnés de pruebas de Heavyweight.
#
# Lanza y controla una instancia AISLADA (config, sesión, socket y PID propios
# en $HEAVYWEIGHT_TEST_DIR). Nunca toca la instancia que el usuario tiene abierta: no
# usa pkill/killall ni el socket por defecto.
#
#   ./scripts/hw-test.sh help
#
# Compatible con el bash 3.2 de macOS.

set -euo pipefail

REPO="$(cd "$(dirname "$0")/.." && pwd)"
BIN="${HEAVYWEIGHT_BIN:-$REPO/target/release/heavyweight}"
DIR="${HEAVYWEIGHT_TEST_DIR:-/tmp/hw-test-${USER:-user}}"
RESULTS="${HEAVYWEIGHT_RESULTS:-$REPO/test-results}"
export XDG_CONFIG_HOME="$DIR/cfg"
export HEAVYWEIGHT_SOCKET="$DIR/gt.sock"
# Las de la instancia del usuario (este shell puede correr dentro de Vord o de Heavyweight): el
# CLI las usaría de respaldo y hablaría con la app real.
unset VORD_SOCKET VORD_PANE_ID HEAVYWEIGHT_PANE_ID
PIDFILE="$DIR/hw.pid"
CFG="$XDG_CONFIG_HOME/heavyweight"
LOG="$CFG/heavyweight.log"

die() { echo "hw-test: $*" >&2; exit 1; }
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

# write_config [ARCHIVO] [CARPETA=$CFG]: config de prueba en CARPETA/config.toml.
write_config() {
  local dest="${2:-$CFG}"
  mkdir -p "$dest"
  if [ -n "${1:-}" ]; then
    cp "$1" "$dest/config.toml"
  else
    # Sin sonidos, rebotes del Dock ni confirmación al salir: las pruebas no deben molestar al usuario.
    cat > "$dest/config.toml" <<'EOF'
notify_sound = false
notify_bounce = false
confirm_quit = false
scrollback = 5000
EOF
  fi
}

cmd_build() {
  # shellcheck disable=SC1091
  [ -f "$HOME/.cargo/env" ] && . "$HOME/.cargo/env"
  (cd "$REPO" && cargo build --release -p heavyweight)
}

cmd_start() {
  local keep=0 config="" open="$REPO" legacy=""
  while [ $# -gt 0 ]; do
    case "$1" in
      --keep-session) keep=1 ;;
      --seed-legacy) legacy="$2"; shift ;;
      --config) config="$2"; shift ;;
      --open) open="$2"; shift ;;
      *) die "opción desconocida: $1" ;;
    esac
    shift
  done
  pid >/dev/null && die "ya hay una instancia de prueba (PID $(pid)); usa stop"
  [ -x "$BIN" ] || cmd_build
  if [ $keep -eq 1 ]; then
    rm -f "$PIDFILE" "$HEAVYWEIGHT_SOCKET"
  else
    rm -rf "$DIR"
  fi
  mkdir -p "$DIR" "$RESULTS"
  if [ -n "$legacy" ]; then
    # Simula una instalación de Vord 1.0: la app debe copiarla a heavyweight/.
    # Con --keep-session no se borra nada (cfg/heavyweight, si existe, impide
    # la migración; un socket escuchando en cfg/vord simula Vord abierto).
    [ -d "$legacy" ] || die "no existe la carpeta $legacy"
    mkdir -p "$XDG_CONFIG_HOME/vord"
    cp -R "$legacy/." "$XDG_CONFIG_HOME/vord/"
    [ -f "$XDG_CONFIG_HOME/vord/config.toml" ] || write_config "" "$XDG_CONFIG_HOME/vord"
  else
    write_config "$config"
  fi
  : > "$DIR/stdout.log"
  local t0; t0="$(now_ms)"
  if [ -n "$open" ]; then
    HEAVYWEIGHT_LOG="${HEAVYWEIGHT_LOG:-debug}" nohup "$BIN" "$open" >>"$DIR/stdout.log" 2>&1 &
  else
    HEAVYWEIGHT_LOG="${HEAVYWEIGHT_LOG:-debug}" nohup "$BIN" >>"$DIR/stdout.log" 2>&1 &
  fi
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
# delta de los contadores internos (`hw stats`).
cmd_metrics() {
  require_running
  local secs="${1:-10}" p; p="$(pid)"
  local s0 s1 topline fp fds zomb kids
  # --reset: los máximos (frame, vuelta del reactor, lock, latencia) pasan a
  # medir solo este intervalo. Los contadores acumulados no cambian.
  s0="$(cli stats --reset)"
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
    "max_reactor_turn_us": s1.get("reactor_turn_us_max"),
    "max_agent_check_us": s1.get("reactor_agent_check_us_max"),
    "max_term_lock_wait_us": s1.get("term_lock_wait_us_max"),
    "input_latency_samples": d("input_latency_samples"),
    "input_latency_p95_us": s1.get("input_latency_us_p95"),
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
    "atlas_resets": d("atlas_resets"),
    "occluded": s1.get("occluded"),
    "screens_asleep": s1.get("screens_asleep"),
    "window_focused": s1.get("window_focused"),
}
print(json.dumps(res, ensure_ascii=False))
PY
}

cmd_footprint() {
  require_running
  # Total y todas las categorías, de mayor a menor memoria sucia (la que cuenta).
  footprint "$(pid)" 2>/dev/null | awk '/Footprint:/ {print} /Dirty +Clean/ {t=1} t {print} /TOTAL/ {t=0}' || true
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
  # HEAVYWEIGHT_AGENT: el shim de python3 de macOS cambia argv[0], así que se
  # identifica al agente por la variable de entorno (igual que un wrapper).
  cli new-tab --command "HEAVYWEIGHT_AGENT=claude exec python3 '$REPO/scripts/fake_agent.py' $args" \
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
line = 'Heavyweight throughput 0123456789 abcdefghijklmnopqrstuvwxyz ÁÉÍÓÚ ñ ─│╭╮ \x1b[32mverde\x1b[0m\n'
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

# Latencia de entrada: con `cat` en el pane (el eco lo hace el kernel, no el
# shell), envía N caracteres por IPC separados por MS ms y lee las muestras de
# `hw stats` (de la escritura al primer frame con la respuesta). El pane pasa a
# estar enfocado; la ventana debe estar visible (`raise`).
cmd_latency() {
  require_running
  local pane="${1:?uso: latency PANE [N=200] [MS=30]}" n="${2:-200}" ms="${3:-30}"
  cli focus --pane "$pane" >/dev/null
  cmd_run "$pane" 'cat > /dev/null'
  sleep 0.8
  local s0 s1
  s0="$(cli stats --reset)"
  PANE="$pane" N="$n" MS="$ms" python3 -I - <<'PY'
import json, os, socket, time
path, pane = os.environ["HEAVYWEIGHT_SOCKET"], int(os.environ["PANE"])
n, ms = int(os.environ["N"]), float(os.environ["MS"])
for i in range(n):
    s = socket.socket(socket.AF_UNIX)
    s.connect(path)
    text = "\r" if i % 40 == 39 else "x"   # líneas cortas
    s.sendall((json.dumps({"cmd": "send_text", "pane": pane, "text": text}) + "\n").encode())
    s.recv(4096)
    s.close()
    time.sleep(ms / 1000)
PY
  sleep 0.5
  s1="$(cli stats)"
  cli send --pane "$pane" "$(printf '\r')" >/dev/null
  cli send --pane "$pane" "$(printf '\004')" >/dev/null   # Ctrl+D: termina el cat
  S0="$s0" S1="$s1" N="$n" python3 -I -c '
import json, os
a, b = json.loads(os.environ["S0"]), json.loads(os.environ["S1"])
ms = lambda us: round(us / 1000, 2)
print(json.dumps({
    "sent": int(os.environ["N"]),
    "samples": b["input_latency_samples"] - a["input_latency_samples"],
    "p50_ms": ms(b["input_latency_us_p50"]),
    "p95_ms": ms(b["input_latency_us_p95"]),
    "max_ms": ms(b["input_latency_us_max"]),
    "max_reactor_turn_us": b.get("reactor_turn_us_max"),
    "max_term_lock_wait_us": b.get("term_lock_wait_us_max"),
    "occluded": b.get("occluded"),
}))'
}

# Memoria real (columna MEM de `top`, sin root) de todos los procesos que
# cuelgan de la instancia, agrupada por comando (login, zsh, python3…).
cmd_tree_mem() {
  require_running
  local p desc args="" d
  p="$(pid)"
  desc="$(ps -A -o pid=,ppid= | python3 -I -c '
import sys
root, kids = int(sys.argv[1]), {}
for line in sys.stdin:
    a = line.split()
    if len(a) == 2:
        kids.setdefault(int(a[1]), []).append(int(a[0]))
out, stack = [], [root]
while stack:
    for c in kids.get(stack.pop(), []):
        out.append(c)
        stack.append(c)
print(" ".join(map(str, out)))' "$p")"
  if [ -z "$desc" ]; then echo '{"procs": 0, "total_mb": 0}'; return 0; fi
  for d in $desc; do args="$args -pid $d"; done
  # shellcheck disable=SC2086
  top -l 1 $args -stats pid,mem,command 2>/dev/null | DESC="$desc" python3 -I -c '
import json, os, re, sys
want = set(os.environ["DESC"].split())
units = {"B": 1 / 1024, "K": 1, "M": 1024, "G": 1024 * 1024}
by, total, n = {}, 0.0, 0
for line in sys.stdin:
    f = line.split(None, 2)
    if len(f) < 3 or f[0] not in want:
        continue
    m = re.match(r"([\d.]+)([BKMG])", f[1])
    if not m:
        continue
    kb = float(m.group(1)) * units[m.group(2)]
    cmd = f[2].strip()
    e = by.setdefault(cmd, {"n": 0, "mb": 0.0})
    e["n"] += 1
    e["mb"] += kb / 1024
    total += kb / 1024
    n += 1
for e in by.values():
    e["mb"] = round(e["mb"], 1)
    e["mb_each"] = round(e["mb"] / e["n"], 2)
print(json.dumps({"procs": n, "total_mb": round(total, 1), "by_command": by}, ensure_ascii=False))'
}

focused_pane() {
  cli panes --json | python3 -I -c 'import json,sys; print([p["pane"] for p in json.load(sys.stdin)["panes"] if p["focused"]][0])'
}

new_tab_pane() {
  cli new-tab --command "$1" | python3 -I -c 'import json,sys; print(json.load(sys.stdin)["pane"])'
}

# Escenario de escala, sobre una instancia recién iniciada: PROYECTOS proyectos,
# cada uno con 2 panes de shell en su primer tab (el inicial y un split) y 2
# agentes falsos en tabs propios: uno que escribe LPS líneas/s ("streaming") y
# otro que alterna idle/blocked ("cycling"). Con 10 proyectos: 40 panes y 20
# agentes. Imprime los ids en JSON.
cmd_scale_setup() {
  require_running
  local projects="${1:-10}" lps="${2:-30}" n a b s c list="" sep=""
  local fa="HEAVYWEIGHT_AGENT=claude exec python3 '$REPO/scripts/fake_agent.py'"
  cmd_raise
  for n in $(seq 1 "$projects"); do
    if [ "$n" -gt 1 ]; then cli key cmd+n >/dev/null; sleep 0.5; fi
    a="$(focused_pane)"
    cli key cmd+d >/dev/null; sleep 0.4
    b="$(focused_pane)"
    s="$(new_tab_pane "$fa --cycle working:36000 --stream $lps")"; sleep 0.3
    c="$(new_tab_pane "$fa --cycle idle:20,blocked:10")"; sleep 0.3
    list="$list$sep{\"shells\": [$a, $b], \"streaming\": $s, \"cycling\": $c}"; sep=", "
  done
  # Esperar a que se detecten todos los agentes (máx. 15 s).
  local i=0 want=$(( projects * 2 ))
  while [ $i -lt 30 ]; do
    [ "$(cli agents --json | python3 -I -c 'import json,sys; print(len(json.load(sys.stdin)["agents"]))')" -ge "$want" ] && break
    sleep 0.5; i=$((i + 1))
  done
  cli panes --json | PROJECTS="[$list]" python3 -I -c '
import json, os, sys
panes = json.load(sys.stdin)["panes"]
print(json.dumps({
    "panes": len(panes),
    "spawned": sum(1 for p in panes if p.get("spawned")),
    "agents": sum(1 for p in panes if p.get("agent")),
    "projects": json.loads(os.environ["PROJECTS"]),
}))'
}

# Soak en segundo plano: cada INTERVALO s toma `metrics 10` (una línea JSON en
# ARCHIVO) y, si se indica PANE_TP, hace un `cat` de 10 MB en ese pane. Pensado
# para lanzarse con nohup; termina sola al cumplirse SEG o si la instancia cae.
cmd_soak() {
  require_running
  local secs="${1:?uso: soak SEG INTERVALO ARCHIVO [PANE_TP]}"
  local every="${2:?uso: soak SEG INTERVALO ARCHIVO [PANE_TP]}"
  local out="${3:?uso: soak SEG INTERVALO ARCHIVO [PANE_TP]}" tp="${4:-}"
  local end=$(( $(date +%s) + secs )) i=0 rest
  : > "$out"
  while [ "$(date +%s)" -lt "$end" ]; do
    i=$((i + 1))
    if ! pid >/dev/null; then
      echo "{\"error\": \"la instancia no está corriendo\", \"iteration\": $i}" >> "$out"
      echo "soak: la instancia cayó en la iteración $i" >&2
      return 1
    fi
    ( cmd_metrics 10 ) >> "$out" || echo "{\"error\": \"metrics falló\", \"iteration\": $i}" >> "$out"
    if [ -n "$tp" ]; then
      ( cmd_throughput "$tp" 10 ) >/dev/null 2>&1 || echo "soak: throughput falló en la iteración $i" >&2
    fi
    rest=$(( every - 12 ))
    if [ "$rest" -gt 0 ]; then sleep "$rest"; fi
  done
  echo "soak: fin, $i muestras en $out"
}

cmd_bench() {
  require_running
  echo "== Reposo (10 s)"; cmd_metrics 10
  echo "== Memoria"; cmd_footprint
  echo "== Throughput (30 MB)"; cmd_throughput "$(cmd_first_pane)" 30
}

cmd_help() {
  cat <<EOF
Arnés de pruebas de Heavyweight (instancia aislada en $DIR)

  build                      compila target/release/heavyweight
  start [--keep-session] [--config ARCHIVO] [--open CARPETA] [--seed-legacy CARPETA]
                             lanza una instancia limpia y espera el ping;
                             --open "" arranca sin carpeta para restaurar la sesión;
                             --seed-legacy copia CARPETA como config de Vord
                             (cfg/vord) para probar la migración
  stop                       cierra la instancia (cmd+q → SIGTERM → SIGKILL)
  kill9                      SIGKILL a la instancia (simula un crash)
  status                     PID si está corriendo
  cli ARGS...                ejecuta el CLI (hw) contra la instancia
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
  latency PANE [N=200] [MS=30]
                             latencia de entrada (envío → frame con el eco), p50/p95/máx
  tree-mem                   memoria real (MEM de top) de los procesos hijos, por comando
  scale-setup [PROY=10] [LPS=30]
                             escenario de escala: 4 panes y 2 agentes falsos por proyecto
  soak SEG INTERVALO ARCHIVO [PANE_TP]
                             metrics cada INTERVALO s durante SEG s (para nohup)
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
  latency) shift; cmd_latency "$@" ;;
  tree-mem) cmd_tree_mem ;;
  scale-setup) shift; cmd_scale_setup "$@" ;;
  soak) shift; cmd_soak "$@" ;;
  bench) cmd_bench ;;
  help|-h|--help) cmd_help ;;
  *) die "comando desconocido: $1 (usa help)" ;;
esac

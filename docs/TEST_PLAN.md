# Plan de pruebas de GerTerm: eficiencia primero

Objetivo: medir con números el consumo de GerTerm (CPU, wake-ups, frames,
memoria, descriptores, hilos) y encontrar bugs. Las pruebas de eficiencia van
primero y tienen umbrales concretos; las funcionales buscan errores visibles.

Lo ejecuta el subagente `gerterm-tester` (`.claude/agents/gerterm-tester.md`)
por bloques. Cada prueba tiene ID, pasos con comandos exactos, qué medir y
criterio de PASS.

---

## 0. Reglas de seguridad (obligatorias)

1. **Nunca tocar la instancia del usuario.** Toda interacción con GerTerm pasa
   por `./scripts/gt-test.sh`, que usa una instancia aislada
   (`/tmp/gerterm-test-$USER`: config, sesión, socket y PID propios).
2. Prohibido: `pkill`, `killall`, `kill` a PIDs que no sean hijos de la
   instancia de prueba, ejecutar `target/release/gerterm` o `gerterm` sin el
   arnés, `open …GerTerm.app`, `scripts/bundle.sh`, tocar `~/.config/gerterm`,
   `~/.claude`, `~/Applications`, hacer commits o push.
3. No modificar código del producto (`crates/`, `assets/`, `scripts/`). Solo se
   escribe en `test-results/`.
4. Portapapeles: antes de usarlo, `pbpaste > /tmp/gerterm-test-$USER/clip.bak`;
   al terminar, `pbcopy < /tmp/gerterm-test-$USER/clip.bak`.
5. Al terminar un bloque (o ante cualquier error que corte la ejecución):
   `./scripts/gt-test.sh stop`.
6. La ventana de prueba aparece en pantalla. `gt-test.sh raise` la trae al
   frente y le quita el foco al usuario: usarlo solo en las pruebas que lo piden.

## 1. Herramientas

| Comando | Para qué |
|---|---|
| `H=./scripts/gt-test.sh` | Alias usado en todo el plan |
| `$H start [--keep-session]` | Instancia limpia (o conservando la sesión). Imprime "listo en X ms" y "primer frame en …" |
| `$H stop` / `$H kill9` | Cierre normal / crash simulado |
| `$H raise` | Ventana al frente. **Una ventana tapada no dibuja**: sin `raise`, las pruebas de frames no valen |
| `$H metrics [SEG]` | JSON de una línea: `cpu_pct`, `idle_wakeups_per_s`, `threads`, `footprint`, `fds`, `children`, `zombies`, `frames`, `fps`, tiempos de frame, contadores del reactor, `occluded` |
| `$H footprint` | Desglose de memoria |
| `$H cli stats` | Contadores internos acumulados |
| `$H cli panes [--json]` | Panes; marcas `*` enfocado, `v` visible, `-` sin lanzar |
| `$H cli agents [--json]` | Agentes y estado (`working`, `blocked`, `idle`, `listo`) |
| `$H cli key "cmd+t cmd+d"` | Ejecuta atajos de la app (no llega al shell) |
| `$H run PANE 'comando'` | Escribe un comando en el pane y Enter |
| `$H cli send --pane P TEXTO` | Bytes crudos al pane (p. ej. `$'\x03'` = Ctrl+C) |
| `$H first-pane` | Id del primer pane |
| `$H fake-agent [--cycle working:5,blocked:3,idle:4] [--log ARCH]` | Tab con agente falso detectado como Claude; imprime el pane |
| `$H watch-agents SEG ARCH` | Registra cambios de estado (`epoch_ms pane estado`) |
| `python3 -I scripts/agent_latency.py FAKE_LOG WATCH_LOG [PANE]` | Latencia de detección |
| `$H throughput PANE [MB]` | `cat` de MB en el pane; tiempo, frames y bytes |
| `$H snapshot NOMBRE` | `test-results/NOMBRE.jpg` (render fuera de pantalla; funciona aunque la ventana esté tapada) |
| `$H log [N]` | Log de la instancia (nivel debug) |

**Ruido de medición:** cada `metrics` hace 2 llamadas IPC, que suman unos 4
`reactor_poll_wakeups` y 1 `reactor_ui_wakes`. Eso es la línea base, no un bug.

**Repeticiones:** en las pruebas de rendimiento se toman 3 mediciones y se
reporta la mediana.

**Atajos útiles** (para `cli key`): `cmd+t` tab, `cmd+w` cerrar, `cmd+d` y
`cmd+shift+d` split, `cmd+1…9` tab N, `cmd+alt+1…9` proyecto N, `cmd+n` nuevo
espacio, `cmd+b` o `ctrl+1` panel lateral, `cmd+shift+a` siguiente agente con
atención, `cmd+=`, `cmd+-` y `cmd+0` fuente, `cmd+k` limpiar, `cmd+a` y `cmd+c`
seleccionar y copiar, `cmd+v` pegar, `shift+pageup` y `cmd+end` scroll,
`cmd+shift+r` recargar config.

## 2. Línea base conocida (MacBook Air M4, Retina)

Medida al preparar el plan; sirve para detectar regresiones.

| Métrica | Valor |
|---|---|
| Reposo, 1 pane | 0 fps, 0,0 % CPU, 0–0,2 wake-ups/s, 5–6 hilos, 58 MB |
| Primer frame (tibio) | 80–120 ms |
| `cat` de 30 MB | 0,18 s |
| Agente falso trabajando, visible, panel expandido | ~14,5 fps, ~2,4 % CPU |
| Agente falso trabajando, panel minimizado | ~10 fps |
| Latencia de detección del agente | mediana 330–410 ms |
| Con dibujo sostenido (agente trabajando a la vista) | ~110 MB: +49 MB de reserva fija del driver de Metal |
| Costo por agente extra | ~1,1 MB (tras reducir la reserva de filas de alacritty) |

**Reserva del driver de Metal:** mientras la ventana se redibuja de forma
periódica (incluso a 1 fps), el driver mantiene ~49 MB (24 bloques de 2 MB,
categoría "Owned physical footprint (unmapped) (graphics)"). No depende de la
resolución, de la cantidad de drawables ni de los fps, y macOS la recupera
~15 s después de que la ventana deja de dibujar. **No es una fuga**: las
pruebas de memoria con agentes se comparan contra el estado con 1 agente
dibujando, no contra el reposo.

## 3. Severidades

- **S1**: crash, pérdida de datos, cuelgue o efecto sobre la instancia del usuario.
- **S2**: umbral de eficiencia superado por más de 2× o bug funcional visible.
- **S3**: umbral superado por menos de 2× o problema menor.
- **OBS**: no falla, pero hay una oportunidad de optimización medible.

---

## Bloque A: Preparación y reposo

### E0.1 Compilación y tests
```sh
H=./scripts/gt-test.sh
$H build 2>&1 | tail -2
. ~/.cargo/env && cargo test 2>&1 | grep -E 'test result|FAILED|panicked'
```
PASS: compila sin errores y todos los tests pasan.

### E1.1 Reposo con 1 pane
```sh
$H start; sleep 3; $H raise; sleep 2
for i in 1 2 3; do $H metrics 10; done
```
PASS (mediana): `frames == 0`, `cpu_pct <= 0.5`, `idle_wakeups_per_s <= 2`, `threads <= 8`, `zombies == 0`, `occluded == false`.

### E1.2 Reposo con ~12 panes en 3 proyectos
```sh
$H cli key "cmd+t cmd+t cmd+d cmd+shift+d"      # proyecto 1: 3 tabs, uno con 3 splits
$H cli key "cmd+n cmd+t cmd+d cmd+t"             # proyecto 2
$H cli key "cmd+n cmd+d cmd+shift+d cmd+t"       # proyecto 3
$H raise; for n in 1 2 3; do $H cli key "cmd+alt+$n"; sleep 0.5; for t in 1 2 3; do $H cli key "cmd+$t"; sleep 0.4; done; done
$H cli panes; sleep 3
for i in 1 2 3; do $H metrics 10; done
```
Medir `panes_spawned` (el recorrido por los tabs los lanza a todos).
PASS: mismos umbrales que E1.1 y `threads` igual a E1.1 (±1). La cantidad de hilos no debe crecer con los panes.

### E1.3 Reposo con la ventana tapada o sin foco
Sin `raise` (y sin interactuar con la ventana de prueba). Si queda al frente, se mide igual y se reporta.
```sh
for i in 1 2 3; do $H metrics 10; done
```
PASS: `frames == 0`, `cpu_pct <= 0.5`. Reportar `occluded` y `window_focused`.

### E1.4 Agente trabajando, visible, panel expandido
```sh
P=$($H fake-agent --cycle working:120); sleep 2; $H raise; sleep 1
for i in 1 2 3; do $H metrics 10; done
```
PASS: `cpu_pct <= 5`, `fps <= 16`. Una fuente de 10 fps (spinner del agente) más el spinner del panel (4 fps) dan ~14 fps esperados.
OBS si `fps > 11`: los dos relojes no se coordinan y podrían compartir frames.

### E1.5 Agente trabajando, panel minimizado
```sh
$H cli key cmd+b; sleep 1; $H raise
for i in 1 2 3; do $H metrics 10; done
$H cli key cmd+b
```
PASS: `fps <= 11` (solo la salida del agente; el rail no tiene spinner).

### E1.6 Agente trabajando en un tab oculto
```sh
$H cli key cmd+1; sleep 1; $H raise          # ver otro tab; el agente sigue en el suyo
for i in 1 2 3; do $H metrics 10; done
```
PASS: `fps <= 4.5` (solo el spinner del panel), `cpu_pct <= 2`, y `reactor_bytes_read > 0` (se sigue parseando).

### E1.7 Toast y temporizadores
```sh
$H cli send --pane $P $'\x03'; sleep 1          # termina el agente falso
$H cli key cmd+shift+a                        # toast "Ningún agente necesita atención"
sleep 4; $H metrics 10
```
PASS: `frames == 0` en los 10 s posteriores a que el toast expira.

### E1.8 Animación del panel
```sh
$H raise; S0=$($H cli stats); $H cli key cmd+b; sleep 1; S1=$($H cli stats)
$H cli key cmd+b; sleep 1; S2=$($H cli stats)
```
Calcular frames = `frames(S1)-frames(S0)` y `frames(S2)-frames(S1)`.
PASS: entre 4 y 15 frames por animación, y 0 frames en un `metrics 5` posterior.

```sh
$H stop
```

## Bloque B: Memoria

### E2.1 Footprint base
```sh
for i in 1 2 3; do $H start; sleep 3; $H raise; sleep 1; $H metrics 3; $H footprint; $H stop; done
```
PASS (mediana): `footprint <= 65 MB`. Reportar IOSurface y MALLOC_SMALL. Este valor (en reposo, sin dibujo sostenido) es el `BASE` del bloque.

### E2.2 Costo por pane
```sh
$H start; sleep 3; $H raise; $H metrics 3            # BASE
for i in $(seq 1 10); do $H cli key cmd+t; sleep 0.4; done
sleep 3; $H metrics 3; $H cli panes
```
PASS: `panes_spawned == 11` y (footprint − BASE) / 10 `<= 2.5 MB` por pane.

### E2.3 Scrollback lleno
```sh
P=$($H first-pane); $H cli key cmd+1; $H raise
$H run $P 'seq 1 20000'; sleep 3; $H metrics 3
```
Calcular el esperado: Δ`grid_cells_total` × 24 bytes.
PASS: Δfootprint `<= 1.3 ×` esperado. Reportar ambos valores.

### E2.4 Cerrar panes devuelve la memoria
Continuar desde E2.3:
```sh
for i in $(seq 1 10); do $H cli key cmd+w; sleep 0.3; done
sleep 4; $H metrics 3; $H cli panes
```
PASS: footprint `<= BASE + 5 MB`, `fds` igual a BASE (±2), `children` igual a la cantidad de panes, `zombies == 0`.

### E2.5 Ciclo abrir/cerrar ×50 (fugas)
```sh
$H metrics 3     # M0
for i in $(seq 1 50); do $H cli key cmd+t; sleep 0.25; P=$($H cli panes --json | python3 -I -c 'import json,sys; print([p["pane"] for p in json.load(sys.stdin)["panes"] if p["focused"]][0])'); $H run $P 'true'; sleep 0.2; $H cli key cmd+w; sleep 0.2; done
sleep 4; $H metrics 3     # M1
```
PASS: Δfootprint `<= 5 MB`, Δ`fds == 0` (±2), `zombies == 0`, `threads` sin cambio.

### E2.6 Estrés del atlas de glifos
```sh
P=$($H first-pane); $H raise
$H run $P "python3 -I -c \"print(''.join(chr(c) for c in range(0x4E00, 0x4E00+6000)))\""
$H run $P "python3 -I -c \"print(''.join(chr(c) for c in range(0x1F300, 0x1F300+500)))\""
sleep 3; $H metrics 3; $H log 200 | grep -iE 'atlas|WARN|ERROR'
```
Reportar `glyphs_cached`, `atlas_mono`, `atlas_color_h`, `fonts_loaded` y Δfootprint.
PASS: sin warnings "atlas lleno", la app sigue respondiendo (`cli ping`) y Δfootprint `<= 60 MB`. OBS si supera 30 MB: el atlas guarda una copia en CPU (shadow), lo que duplica el costo.

### E2.7 Cambios de fuente repetidos
```sh
$H metrics 3     # F0
for i in $(seq 1 10); do $H cli key "cmd+= cmd+= cmd+="; sleep 0.3; $H cli key cmd+0; sleep 0.3; done
sleep 3; $H metrics 3     # F1
```
PASS: Δfootprint `<= 10 MB` (los atlas viejos se liberan).

### E2.8 Diez agentes simultáneos
```sh
for i in $(seq 1 10); do $H fake-agent --cycle working:6,idle:4 >> /tmp/gerterm-test-$USER/agents.txt; done
sleep 5; $H raise; $H cli agents
for i in 1 2 3; do $H metrics 10; done
```
Medir también el footprint con 1 solo agente (`F1`, abrir primero uno, esperar 10 s y tomar `metrics`).
PASS: `agents == 10`, `cpu_pct <= 10`, footprint(10) − `F1` `<= 18 MB` (≤ 2 MB por agente extra) y `reactor_agent_checks` `<= 5` por segundo y por agente (`<= 500` en 10 s con 10 agentes).

```sh
$H stop
```

## Bloque C: Throughput, render y latencia

### E3.1 Throughput visible
```sh
$H start; sleep 3; $H raise; P=$($H first-pane)
for i in 1 2 3; do $H throughput $P 30; done
for i in 1 2 3; do $H throughput $P 100; done
```
PASS (mediana): 30 MB `<= 0.5 s`, 100 MB `<= 1.5 s`; frames `<= 62 × duración + 5` (no más que la frecuencia de la pantalla); `max_frame_build_us <= 8000`.

### E3.2 Salida pesada en un tab oculto
```sh
$H cli key cmd+t; sleep 0.5; Q=$($H cli panes --json | python3 -I -c 'import json,sys; print([p["pane"] for p in json.load(sys.stdin)["panes"] if p["focused"]][0])')
$H cli key cmd+1; sleep 0.5         # volver al tab 1: Q queda oculto
$H throughput $Q 100
```
PASS: tiempo similar a E3.1 (±30 %) y frames cercanos a 0 (`<= 5`).

### E3.3 Dos panes con salida simultánea (equidad)
```sh
$H cli key "cmd+1 cmd+d"; sleep 0.5; $H cli panes
# lanzar en ambos panes visibles, casi a la vez:
$H run A "{ time cat /tmp/gerterm-test-$USER/big-100.txt; } 2> /tmp/gerterm-test-$USER/a.time" &
$H run B "{ time cat /tmp/gerterm-test-$USER/big-100.txt; } 2> /tmp/gerterm-test-$USER/b.time"; wait
sleep 6; cat /tmp/gerterm-test-$USER/a.time /tmp/gerterm-test-$USER/b.time
```
(reemplazar A y B por los ids de los dos panes visibles; generar antes `big-100.txt` con E3.1)
PASS: ambos terminan; la diferencia de tiempos es `<= 50 %`.

### E3.4 Latencia del IPC durante carga
```sh
$H run $P "cat /tmp/gerterm-test-$USER/big-100.txt" &
python3 -I - <<'PY'
import socket, time, os
path = f"/tmp/gerterm-test-{os.environ['USER']}/gt.sock"
lat = []
for _ in range(50):
    t = time.time(); s = socket.socket(socket.AF_UNIX); s.connect(path)
    s.sendall(b'{"cmd":"ping"}\n'); s.recv(100); s.close()
    lat.append((time.time() - t) * 1000); time.sleep(0.02)
lat.sort(); print("ping ms: mediana %.1f  p95 %.1f  max %.1f" % (lat[25], lat[47], lat[-1]))
PY
```
PASS: p95 `<= 50 ms` mientras hay salida pesada.

### E3.5 Pegado grande
```sh
pbpaste > /tmp/gerterm-test-$USER/clip.bak
python3 -I -c "import sys; sys.stdout.write(('linea de prueba ' * 8 + '\n') * 8000)" | pbcopy   # ~1 MB
$H run $P 'cat > /dev/null'; sleep 0.5
$H cli key cmd+v; for i in 1 2 3 4 5; do $H cli ping >/dev/null && echo "ping ok"; sleep 0.5; done
$H cli send --pane $P $'\x04'
pbcopy < /tmp/gerterm-test-$USER/clip.bak
$H cli ping; $H metrics 3
```
PASS: la app responde al ping durante y después; `cpu_pct` vuelve a `<= 0.5` y no hay errores en el log.

### E3.6 Tiempos de frame con pantalla llena
```sh
$H raise; $H run $P 'for i in $(seq 1 400); do printf "\e[3%dm%s\e[0m\n" $((i%8)) "$(printf "%.0s█▌─│ texto ñ " $(seq 1 12))"; done'
sleep 2; $H cli stats | grep -E 'build_us_max|render_us_max|instances_last'
```
PASS: `build_us_max <= 8000` (8 ms) y `instances_last_frame` razonable (reportar el valor).

```sh
$H stop
```

## Bloque D: Arranque y sesión

### E4.1 Arranque tibio ×5
```sh
for i in 1 2 3 4 5; do $H start | tee -a test-results/startup.txt; sleep 1; $H stop >/dev/null; done
grep -E 'listo en|primer frame' test-results/startup.txt
```
PASS (mediana): primer frame `<= 150 ms`; "listo en" (lanzamiento → IPC) `<= 600 ms`.

### E4.2 Restauración con 20 tabs (lanzamiento perezoso)
```sh
$H start; for i in $(seq 1 19); do $H cli key cmd+t; sleep 0.15; done; sleep 3; $H stop
$H start --keep-session; sleep 2
$H cli panes | head -25; $H metrics 3
```
PASS: `panes_model == 20`, `panes_spawned` igual a los panes visibles (1 o pocos), `children == panes_spawned` y primer frame `<= 200 ms`.

### E4.3 Crash y recuperación
```sh
$H cli key "cmd+t cmd+d"; sleep 3      # esperar el guardado (debounce de 2 s)
$H kill9; $H start --keep-session; $H cli panes
```
PASS: la sesión restaurada tiene los panes creados antes del crash (con un máximo de 2 s de cambios perdidos).

### E4.4 Sesión corrupta
```sh
$H stop; echo '{basura' > /tmp/gerterm-test-$USER/cfg/gerterm/session.json
$H start --keep-session; $H cli panes; ls /tmp/gerterm-test-$USER/cfg/gerterm/
```
PASS: arranca con una sesión nueva, existe `session.json.bad` y no crashea.

### E4.5 Config inválida y recarga
```sh
$H stop; mkdir -p /tmp/gerterm-test-$USER-input   # `start` borra el directorio de prueba
printf 'font_size = "grande"\n' > /tmp/gerterm-test-$USER-input/c.toml
$H start --config /tmp/gerterm-test-$USER-input/c.toml; $H cli ping; $H log 50 | grep -i config
printf 'font_size = 18.0\nnotify_sound = false\nnotify_bounce = false\n' > /tmp/gerterm-test-$USER/cfg/gerterm/config.toml
$H cli stats | grep cell_h; $H cli key cmd+shift+r; sleep 1; $H cli stats | grep cell_h
```
PASS: con config inválida arranca con valores por defecto (y lo registra en el log); tras la recarga, `cell_h` aumenta.

### E4.6 Nombre de proyecto automático
```sh
P=$($H first-pane); $H run $P 'cd /tmp'; sleep 1.5; $H cli panes
$H run $P "cd $PWD/crates/gt-ui"; sleep 1.5; $H cli panes
$H run $P 'cd ~'; sleep 1.5; $H cli panes
```
PASS: el proyecto se llama `tmp`, luego `gerterm` (raíz git) y luego `~`.

```sh
$H stop
```

## Bloque E: Agentes

### E5.1 Latencia de detección
```sh
$H start; sleep 2; D=/tmp/gerterm-test-$USER
P=$($H fake-agent --cycle working:4,blocked:3,idle:3 --log $D/fa.log)
$H watch-agents 65 $D/watch.log
python3 -I scripts/agent_latency.py $D/fa.log $D/watch.log $P
```
PASS: 0 transiciones perdidas, mediana `<= 600 ms`, p95 `<= 1000 ms` en los tres estados.

### E5.2 Costo de la detección
```sh
$H metrics 10        # con el agente de E5.1 todavía ciclando
```
PASS: `reactor_agent_checks` `<= 50` en 10 s con un solo agente (como máximo 4–5 por segundo).

### E5.3 Los hooks tienen prioridad
```sh
$H cli send --pane $P $'\x03'; sleep 1
P=$($H fake-agent --cycle working:60); sleep 2; $H cli agents
$H cli report --pane $P --state blocked --agent claude; sleep 1; $H cli agents
sleep 3; $H cli agents                         # sigue blocked aunque la pantalla diga working
$H cli clear --pane $P; sleep 1.5; $H cli agents
```
PASS: tras `report` queda `blocked` aunque la pantalla diga working; tras `clear` vuelve a `working` en `<= 1.5 s`.

### E5.4 "Listo sin ver"
```sh
$H cli send --pane $P $'\x03'; sleep 1
P=$($H fake-agent --cycle working:3,idle:60); sleep 0.5
$H cli key cmd+1                 # mirar otro tab mientras el agente termina
sleep 6; $H cli agents           # debe decir "listo"
$H raise; $H cli key cmd+2; sleep 1; $H cli agents   # al verlo pasa a idle
```
PASS: muestra `listo` mientras no se ve y `idle` después de enfocarlo con la ventana activa.

### E5.5 El agente termina
`fake-agent` usa `exec` (el tab se cierra con el agente), así que aquí se corre dentro de un shell:
```sh
$H cli send --pane $P $'\x03'; sleep 1
$H cli key cmd+t; sleep 0.5; P=$($H cli panes --json | python3 -I -c 'import json,sys; print([p["pane"] for p in json.load(sys.stdin)["panes"] if p["focused"]][0])')
$H run $P "GERTERM_AGENT=claude python3 -I $PWD/scripts/fake_agent.py --cycle working:60"; sleep 2; $H cli agents
$H cli send --pane $P $'\x03'; sleep 1.5; $H cli agents; $H cli panes
```
PASS: el agente desaparece de la lista en `<= 1.5 s` y el pane sigue vivo con su shell.

### E5.6 Saltar al agente que necesita atención
```sh
B=$($H fake-agent --cycle blocked:60); sleep 1; $H cli key cmd+1; sleep 0.5
$H cli key cmd+shift+a; sleep 0.5; $H cli panes
```
PASS: el pane `B` queda con la marca `*` (enfocado).

```sh
$H stop
```

## Bloque F: IPC y ciclo de vida de procesos

### E6.1 a E6.5 Robustez del socket
```sh
$H start; sleep 2
python3 -I - <<'PY'
import socket, os, time, threading
path = f"/tmp/gerterm-test-{os.environ['USER']}/gt.sock"
def req(data, read=True, timeout=2.0):
    s = socket.socket(socket.AF_UNIX); s.settimeout(timeout); s.connect(path); s.sendall(data)
    out = s.recv(65536) if read else b""; s.close(); return out
print("E6.1 malformado:", req(b'{"cmd": nada}\n')[:80])
print("E6.1 comando desconocido:", req(b'{"cmd":"inexistente"}\n')[:80])
print("E6.1 report a pane inexistente:", req(b'{"cmd":"report","pane":999999,"state":"idle"}\n')[:80])
t = time.time()
for _ in range(1000): req(b'{"cmd":"ping"}\n')
print("E6.2 1000 pings: %.1f ms promedio" % ((time.time() - t)))
res = []
def worker():
    for _ in range(20): res.append(b'"ok":true' in req(b'{"cmd":"ping"}\n'))
ts = [threading.Thread(target=worker) for _ in range(50)]
[x.start() for x in ts]; [x.join() for x in ts]
print("E6.3 concurrentes ok:", sum(res), "de", len(res))
# E6.4a cliente que nunca lee: ~8 MB de respuestas pendientes (llena el buffer del socket)
slow = socket.socket(socket.AF_UNIX); slow.connect(path); slow.sendall(b'{"cmd":"list_panes"}\n' * 12000)
time.sleep(1.0)
t = time.time(); req(b'{"cmd":"ping"}\n', timeout=30); print("E6.4a ping con cliente que no lee: %.0f ms" % ((time.time() - t) * 1000)); slow.close()
# E6.4b cliente lento que sí lee: debe recibir todo
s2 = socket.socket(socket.AF_UNIX); s2.connect(path); s2.sendall(b'{"cmd":"list_panes"}\n' * 2000); s2.settimeout(5)
data = b""
while data.count(b"\n") < 2000:
    ch = s2.recv(4096)
    if not ch: break
    data += ch; time.sleep(0.0005)
print("E6.4b respuestas completas:", data.count(b"\n"), "de 2000"); s2.close()
# E6.5 línea gigante sin salto
big = socket.socket(socket.AF_UNIX); big.connect(path)
try:
    big.sendall(b'x' * (2 * 1024 * 1024))
except Exception as e:
    print("E6.5 conexión cerrada por el servidor:", type(e).__name__)
big.close()
print("E6.5 ping después:", req(b'{"cmd":"ping"}\n')[:40])
PY
$H metrics 3
```
PASS:
- **E6.1**: las tres respuestas tienen `"ok":false` y la app sigue viva.
- **E6.2**: 1000 pings en `<= 2 s` (`<= 2 ms` cada uno).
- **E6.3**: 1000 de 1000 respuestas correctas.
- **E6.4a**: el ping con un cliente que no lee tarda `<= 50 ms` (las respuestas nunca bloquean al reactor) y el log muestra que ese cliente se desconectó ("no lee sus respuestas"). Si supera 1 s es S1: un cliente congela todas las terminales.
- **E6.4b**: 2000 de 2000 respuestas completas.
- **E6.5**: el servidor corta o descarta la línea gigante, el ping posterior responde y el footprint no queda +2 MB.

### E7.1 `exit` cierra el pane; sin panes queda el estado vacío
```sh
P=$($H first-pane); $H run $P 'exit'; sleep 1; $H cli panes; $H snapshot e7-vacio
$H cli key cmd+t; sleep 1; $H cli panes
```
PASS: sin panes la app no crashea y muestra el estado vacío; `cmd+t` crea un proyecto y un pane nuevos.

### E7.2 Proceso que ignora SIGHUP
```sh
$H cli key cmd+t; sleep 0.5; P=$($H cli panes --json | python3 -I -c 'import json,sys; print([p["pane"] for p in json.load(sys.stdin)["panes"] if p["focused"]][0])')
$H run $P "bash -c \"trap '' HUP; exec -a gt-hup-test sleep 1000\""; sleep 1
ps -A -o pid=,command= | grep gt-hup-test | grep -v grep
$H cli key cmd+w; sleep 5
ps -A -o pid=,command= | grep gt-hup-test | grep -v grep || echo "sin procesos huérfanos"
$H metrics 3
```
PASS: el proceso desaparece en `<= 4 s` (SIGKILL tras 3 s de gracia) y `zombies == 0`.

### E7.3 Trabajos en segundo plano al cerrar
```sh
$H cli key cmd+t; sleep 0.5; P=$($H cli panes --json | python3 -I -c 'import json,sys; print([p["pane"] for p in json.load(sys.stdin)["panes"] if p["focused"]][0])')
$H run $P 'sleep 777 &'; sleep 0.5; $H cli key cmd+w; sleep 4
ps -A -o command= | grep 'sleep 777' | grep -v grep || echo "sin huérfanos"
```
PASS: no queda `sleep 777` vivo.

```sh
$H stop
```

## Bloque G: Corrección de la terminal (bugs visuales)

Para cada prueba: tomar el snapshot, abrirlo con Read y describir lo que se ve.
Es FAIL si algo está cortado, superpuesto, sin color o desalineado.

```sh
$H start; sleep 2; $H raise; P=$($H first-pane)
```

### E8.1 Colores y atributos
```sh
$H run $P 'clear; for i in $(seq 0 255); do printf "\e[48;5;%dm  " $i; [ $((i%32)) = 31 ] && printf "\e[0m\n"; done; printf "\e[0m\n"; for r in $(seq 0 8 255); do printf "\e[48;2;%d;80;160m " $r; done; printf "\e[0m\n\e[1mnegrita\e[0m \e[3mitálica\e[0m \e[4msubrayado\e[0m \e[9mtachado\e[0m \e[7minverso\e[0m \e[2mtenue\e[0m\n"'
sleep 1; $H snapshot e8-colores
```

### E8.2 Unicode y anchos
```sh
$H run $P 'clear; printf "ascii|\n中文字|\nemoji 🚀🔥|\nfamilia 👨‍👩‍👧|\nbandera 🇨🇱|\ncombinado e\xcc\x81 n\xcc\x83|\nñandú ÁÉÍÓÚ ¿¡|\n"'
sleep 1; $H snapshot e8-unicode
```
Además, combinantes sobre una base sin forma precompuesta:
```sh
$H run $P 'printf "X\xcc\x81Y| q\xcc\x83w|\n"'; sleep 0.5; $H snapshot e8-combinado
```
PASS: las barras `|` quedan alineadas según el ancho real (los CJK y emoji ocupan 2 celdas); los combinados se ven igual que los precompuestos (`é ñ`) y en `X́Y` el acento queda sobre la X, no sobre la Y.

**Limitación conocida (OBS, no FAIL):** la bandera 🇨🇱 (indicadores regionales) y la familia 👨‍👩‍👧 (secuencia ZWJ) se ven como piezas separadas. `alacritty_terminal` pone cada parte en una celda distinta (no agrupa grafemas), así que no se pueden componer al dibujar. La propia Alacritty tiene la misma limitación.

### E8.3 Cajas y bloques
```sh
$H run $P 'clear; printf "╭──────╮ ┌─┬─┐ ╔══╗\n│ hola │ ├─┼─┤ ║  ║\n╰──────╯ └─┴─┘ ╚══╝\n█▀▄▌▐░▒▓ ▖▗▘▙▚▛▜▝▞▟\n"'
sleep 1; $H snapshot e8-cajas
```
PASS: líneas continuas, sin huecos verticales, y esquinas redondeadas.

### E8.4 Apps de pantalla alternativa
```sh
$H run $P 'vim -u NONE -c "set nocompatible" /tmp/gerterm-test-$USER/cfg/gerterm/config.toml'; sleep 1; $H snapshot e8-vim
$H cli send --pane $P $'\x1b:q!\r'; sleep 0.5
$H run $P 'seq 1 500 | less'; sleep 1; $H cli send --pane $P ' '; sleep 0.5; $H snapshot e8-less
$H cli send --pane $P 'q'; sleep 0.5; $H snapshot e8-despues
```
PASS: vim y less se ven completos y, al salir, la pantalla anterior se restaura.

### E8.5 Reflujo al cambiar la fuente
```sh
$H run $P 'clear; seq 1 60'; sleep 0.5
$H cli key "cmd+= cmd+= cmd+="; sleep 1; $H snapshot e8-fuente-grande
$H cli key cmd+0; sleep 1; $H snapshot e8-fuente-normal
```
PASS: el contenido sigue legible, el prompt queda abajo y no hay restos.

### E8.6 Seleccionar todo y copiar
```sh
pbpaste > /tmp/gerterm-test-$USER/clip.bak
$H run $P 'echo MARCA-GT-123'; sleep 0.5; $H cli key "cmd+a cmd+c"; sleep 0.3
pbpaste | grep -c MARCA-GT-123; pbcopy < /tmp/gerterm-test-$USER/clip.bak
```
PASS: imprime un número `>= 1`.

### E8.7 Pegado con bracketed paste (zsh)
```sh
pbpaste > /tmp/gerterm-test-$USER/clip.bak
printf 'echo pegado-uno\necho pegado-dos' | pbcopy
$H run $P 'clear'; $H cli key cmd+v; sleep 0.5; $H snapshot e8-pegado-antes-enter
$H cli send --pane $P $'\r'; sleep 0.5; $H snapshot e8-pegado
pbcopy < /tmp/gerterm-test-$USER/clip.bak
```
PASS: antes de Enter no se ejecutó nada (las dos líneas quedan en el prompt); después de Enter se ejecutan.

### E8.8 Scrollback y limpieza
```sh
$H run $P 'seq 1 3000'; sleep 1; $H cli key shift+pageup; sleep 0.3; $H snapshot e8-scroll-arriba
$H cli key cmd+end; sleep 0.3; L0=$($H cli stats | grep grid_lines_total)
$H cli key cmd+k; sleep 0.5; L1=$($H cli stats | grep grid_lines_total); echo "$L0 → $L1"
```
PASS: el snapshot muestra números anteriores y `grid_lines_total` baja después de `cmd+k`.

### E8.9 Título por OSC
```sh
# zsh reescribe el título en cada prompt: se consulta mientras corre un comando.
$H run $P 'printf "\e]0;mi-titulo-gt\a"; sleep 4'; sleep 1; $H cli panes --json | grep -o '"title":"[^"]*"' | head -3; $H snapshot e8-titulo
```
PASS: el título del pane es `mi-titulo-gt` y la pestaña lo muestra.

```sh
$H stop
```

## Bloque H: Soak (larga duración, bajo costo)

### E10.1 30 minutos de carga mixta
```sh
$H start; sleep 2; $H raise; D=/tmp/gerterm-test-$USER
for c in working:5,idle:7 working:3,blocked:4,idle:5 working:8,idle:2 blocked:6,working:4; do $H fake-agent --cycle $c >> $D/soak-agents.txt; sleep 0.5; done
$H cli key "cmd+n"; sleep 0.5; R=$($H cli panes --json | python3 -I -c 'import json,sys; print([p["pane"] for p in json.load(sys.stdin)["panes"] if p["focused"]][0])')
$H run $R 'while true; do date; sleep 0.5; done'
# El throughput va en otro pane: en R el `cat` quedaría encolado detrás del bucle.
$H cli key cmd+d; sleep 0.5; T=$($H cli panes --json | python3 -I -c 'import json,sys; print([p["pane"] for p in json.load(sys.stdin)["panes"] if p["focused"]][0])')
: > test-results/soak.jsonl
# Una llamada a Bash dura como máximo 10 min: ejecutar el bucle en 3 tandas de 5 iteraciones.
for i in $(seq 1 15); do
  $H metrics 10 >> test-results/soak.jsonl
  $H throughput $T 10 > /dev/null 2>&1 || echo "throughput falló en la iteración $i"
  sleep 100
done
$H cli agents; $H log 400 | grep -E 'ERROR|WARN' | sort | uniq -c | head
```
Analizar `soak.jsonl`: primera muestra contra la última, y la tendencia de `footprint`, `fds`, `threads` y `zombies`.
El historial de las terminales crece durante la prueba (24 B por celda), así que se descuenta:
`Δneto = Δfootprint − Δgrid_cells_total × 24 B`.
PASS: `Δneto <= 10 MB`, sin crecimiento en las últimas 5 muestras (`<= 3 MB` entre la 11 y la 15), Δ`fds == 0` (±2), `threads` estable, `zombies == 0`, `agents == 4` al final y sin errores nuevos en el log. `idle_wakeups_per_s` debe ser estable (sin tendencia).

```sh
$H stop
```

---

## 4. Reporte

Escribir en `test-results/REPORT.md`, agregando una sección por ejecución con
fecha y bloque:

```markdown
## Ejecución AAAA-MM-DD HH:MM — Bloque X

| ID | Resultado | Medido | Umbral | Evidencia |
|----|-----------|--------|--------|-----------|
| E1.1 | PASS | 0 fps, 0,0 % CPU, 1,0 wake/s | 0 fps, ≤0,5 %, ≤2/s | metrics (pegado abajo) |

### Hallazgos (ordenados por severidad)
#### [S2] E6.4 — Un cliente IPC lento bloquea el reactor
- Esperado: ping ≤ 300 ms. Observado: 1 450 ms (mediana de 3).
- Repro: (comandos exactos)
- Evidencia: test-results/e6-…, extracto del log
- Notas: (hipótesis breve, sin modificar código)

### Datos crudos
(salidas JSON de metrics, una por línea)
```

Resultados: **PASS**, **FAIL** (con severidad), **BLOCKED** (no se pudo
ejecutar; explicar por qué) y **OBS**.

## 5. Orden sugerido y duración aproximada

| Bloque | Contenido | Duración |
|---|---|---|
| A | Preparación y reposo | ~10 min |
| B | Memoria | ~15 min |
| C | Throughput, render y latencia | ~10 min |
| D | Arranque y sesión | ~8 min |
| E | Agentes | ~8 min |
| F | IPC y procesos | ~5 min |
| G | Corrección visual | ~10 min |
| H | Soak | ~30 min |

Se pueden lanzar por bloques: "ejecuta los bloques A y B de docs/TEST_PLAN.md".

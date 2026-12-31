# Plan de pruebas de Heavyweight: eficiencia primero

Objetivo: medir con números el consumo de Heavyweight (CPU, wake-ups, frames,
memoria, descriptores, hilos) y encontrar bugs. Las pruebas de eficiencia van
primero y tienen umbrales concretos; las funcionales buscan errores visibles.

Lo ejecuta el subagente `hw-qa` (`.claude/agents/hw-qa.md`)
por bloques (A–X). Cada prueba tiene ID, pasos con comandos exactos, qué medir
y criterio de PASS. Lo que no se puede automatizar está en la sección
"Pruebas manuales", que hace una persona. Las metas de escala del bloque I
vienen de [PLAN_1.0.md](PLAN_1.0.md) §3.

---

## 0. Reglas de seguridad (obligatorias)

1. **Nunca tocar la instancia del usuario.** Toda interacción con Heavyweight pasa
   por `./scripts/hw-test.sh`, que usa una instancia aislada
   (`/tmp/hw-test-$USER`: config, sesión, socket y PID propios).
2. Prohibido: `pkill`, `killall`, `kill` a PIDs que no sean hijos de la
   instancia de prueba, ejecutar `target/release/heavyweight`, `hw` o `vord`
   sin el arnés, `open …Vord.app` u `open …Heavyweight.app`,
   `scripts/bundle.sh`, tocar `~/.config/vord` o `~/.config/heavyweight`,
   `~/.claude`, `/Applications`, hacer commits o push.
3. No modificar código del producto (`crates/`, `assets/`, `scripts/`). Solo se
   escribe en `test-results/`.
4. Portapapeles: antes de usarlo, `pbpaste > /tmp/hw-test-$USER/clip.bak`;
   al terminar, `pbcopy < /tmp/hw-test-$USER/clip.bak`.
5. Al terminar un bloque (o ante cualquier error que corte la ejecución):
   `./scripts/hw-test.sh stop`.
6. La ventana de prueba aparece en pantalla. `hw-test.sh raise` la trae al
   frente y le quita el foco al usuario: usarlo solo en las pruebas que lo piden.

## 1. Herramientas

| Comando | Para qué |
|---|---|
| `H=./scripts/hw-test.sh` | Alias usado en todo el plan |
| `$H start [--keep-session] [--open CARPETA]` | Instancia limpia (o conservando la sesión; `--open ""` arranca sin carpeta para no cambiar la vista restaurada). Imprime "listo en X ms" y "primer frame en …" |
| `$H stop` / `$H kill9` | Cierre normal / crash simulado |
| `$H raise` | Ventana al frente. **Una ventana tapada no dibuja**: sin `raise`, las pruebas de frames no valen |
| `$H metrics [SEG]` | JSON de una línea: `cpu_pct`, `idle_wakeups_per_s`, `threads`, `footprint`, `fds`, `children`, `zombies`, `frames`, `fps`, tiempos de frame, contadores del reactor, `occluded`. Los campos `max_*` (frame, vuelta del reactor, evaluación de agente, espera del lock del `Term`) son el máximo **de ese intervalo** |
| `$H footprint` | Desglose de memoria |
| `$H cli stats` | Contadores internos acumulados. Los `*_max` cuentan desde el último `stats --reset` (que hace cada `metrics`) |
| `$H cli stats --reset` | Muestra los contadores y después pone en cero los máximos y las muestras de latencia |
| `$H latency PANE [N] [MS]` | Corre `cat` en el pane, lo enfoca, envía N caracteres (uno cada MS ms) y da `samples`, `p50_ms`, `p95_ms`, `max_ms`: desde que Heavyweight escribe la tecla hasta que envía a la GPU el frame con el eco (no incluye el vsync del monitor). Si `samples` es 0, la ventana estaba tapada |
| `$H tree-mem` | Memoria real (MEM de `top`, sin root) de los procesos hijos de la instancia, agrupada por comando (`zsh`, `Python`…) |
| `$H scale-setup [PROY] [LPS]` | Sobre una instancia recién iniciada: por proyecto, 2 shells en el primer tab, un agente falso que escribe LPS líneas/s (`streaming`) y otro que alterna idle/blocked (`cycling`). Imprime los ids en JSON |
| `$H soak SEG INTERVALO ARCHIVO [PANE]` | `metrics 10` cada INTERVALO s durante SEG s (una línea JSON por muestra) y, con PANE, un `cat` de 10 MB en ese pane. Pensado para `nohup … &` |
| `$H cli panes [--json]` | Panes; marcas `*` enfocado, `v` visible, `-` sin lanzar |
| `$H cli agents [--json]` | Agentes y estado (`working`, `blocked`, `idle`, `listo`) |
| `$H cli key "cmd+t cmd+d"` | Ejecuta atajos de la app (no llega al shell). Con un campo de texto abierto (renombre de un tab, `cmd+shift+e`), las teclas de edición van al campo: `enter` confirma, `escape` cancela, `backspace`, `alt+backspace`, `left`… |
| `$H cli type TEXTO` | Escribe TEXTO en el campo de texto abierto (renombre de un tab o barra de búsqueda, `cmd+f`). Sin campo abierto no hace nada (no llega al shell). Con la barra de búsqueda, `cli key enter`/`shift+enter` (o `cmd+g`/`cmd+shift+g`) navegan, `cli key alt+cmd+r` alterna el modo regex y `cli key escape` la cierra (y deja seleccionada la actual) |
| `$H run PANE 'comando'` | Escribe un comando en el pane y Enter |
| `$H cli send --pane P TEXTO` | Bytes crudos al pane (p. ej. `$'\x03'` = Ctrl+C) |
| `$H first-pane` | Id del primer pane |
| `$H fake-agent [--cycle working:5,blocked:3,idle:4] [--log ARCH] [--stream LPS]` | Tab con agente falso detectado como Claude; imprime el pane. Con `--stream`, mientras está en working escribe LPS líneas/s que hacen scroll (llenan el scrollback), como Claude Code |
| `$H watch-agents SEG ARCH` | Registra cambios de estado (`epoch_ms pane estado`) |
| `python3 -I scripts/agent_latency.py FAKE_LOG WATCH_LOG [PANE]` | Latencia de detección |
| `$H throughput PANE [MB]` | `cat` de MB en el pane; tiempo, frames y bytes |
| `$H snapshot NOMBRE` | `test-results/NOMBRE.jpg` (render fuera de pantalla; funciona aunque la ventana esté tapada). Cada captura deja ~30 MB en `MALLOC_LARGE` que malloc no devuelve: medir memoria antes de las capturas, o en otra instancia |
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
| Latencia de entrada en reposo (`latency`) | p50 ~0,45 ms, p95 ~0,5 ms |
| Latencia de entrada con un `cat` masivo en un pane visible vecino | p95 ~33 ms (2 frames a 60 Hz) |
| Procesos por pane (MEM de `top`) | solo el shell: `zsh` ~7 MB (depende del `.zshrc` del usuario). Antes de D1 había además un `login` de ~2,6 MB |

**Soak de 4 h (E10.2, 28 de noviembre de 2026):** corrió completo con `caffeinate -dimsu`: 49 muestras y footprint plano en 282 MB desde ~40 min. En la línea base el Mac se suspendió a las 2 h 45 min.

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

> **Tareas:** las pruebas de este bloque corren sin tareas en la sesión. La lista
> de tareas (`⌘L`) y el modal de nueva tarea se miden en el bloque J (J1).

### E0.1 Compilación y tests
```sh
H=./scripts/hw-test.sh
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
El arnés no tiene comando para quitar el foco ni tapar la ventana (`start` la deja al frente). Para probar sin foco o tapada hay que cambiar manualmente a otra ventana; en corrida automática sin `raise` se mide igual (si quedó al frente, la parte sin foco se omite) y se reportan `occluded` y `window_focused`.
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

Con la pantalla del Mac apagada no hay vsync y salen ~400 frames por animación:
enciéndela antes de medir (`caffeinate -u -t 15 &`).

### E1.9 Reposo con la barra de búsqueda abierta
La barra no tiene caret parpadeante ni timers: abierta y con resultados, no
dibuja ni trabaja.
```sh
P=$($H first-pane); $H raise; $H run $P 'seq 1 3000'; sleep 1
$H cli key cmd+f; $H cli type 29; sleep 0.5
for i in 1 2 3; do $H metrics 10; done
$H cli key escape; sleep 0.5; $H metrics 10
```
PASS (mediana), abierta y cerrada: `frames == 0`, `cpu_pct <= 0.5`, `idle_wakeups_per_s <= 2`, `occluded == false`.

### E1.10 Reposo con el modal de configuración abierto
El modal no tiene timers ni animaciones: mientras está abierto no dibuja nada nuevo.
```sh
$H raise; $H cli key 'cmd+,'; sleep 0.5
for i in 1 2 3; do $H metrics 10; done
$H cli key escape; sleep 0.5; $H metrics 10
```
PASS (mediana), abierto y cerrado: `frames == 0`, `cpu_pct <= 0.5`, `idle_wakeups_per_s <= 2`, `occluded == false`.

### E1.11 Reposo con el modo navegación, hints y panel de atajos
Ni el modo navegación (incluida una `g` pendiente) ni los hints ni el panel de atajos usan timers.
```sh
$H raise; $H cli key cmd+j; sleep 0.5
for i in 1 2 3; do $H metrics 10; done
$H cli key f; sleep 0.5
for i in 1 2 3; do $H metrics 10; done
$H cli key "escape ?"; sleep 0.5
for i in 1 2 3; do $H metrics 10; done
$H cli key "escape escape"; sleep 0.5; $H metrics 10
```
PASS (mediana) en los tres estados y al salir: `frames == 0`, `cpu_pct <= 0.5`, `idle_wakeups_per_s <= 2`, `occluded == false`.
Referencia (MacBook Air M4, 1 pane, ventana al frente): modo navegación 0 fps, 0,0 % CPU, 0,1–0,2 wake-ups/s; hints 0 fps, 0,1 wake-ups/s; panel de atajos 0 fps, 0,2–0,3 wake-ups/s.

### E1.12 Reposo con aviso de actualización visible
El indicador de actualización disponible en la barra de título no usa timers ni animaciones.
```sh
$H stop; mkdir -p test-results/input
cat > test-results/input/e1-12-feed.json <<'JSON'
{"tag_name":"v99.0.0","html_url":"https://example.invalid/v99.0.0","assets":[{"name":"Heavyweight-99.0.0-macos-arm64.zip","browser_download_url":"https://example.invalid/Heavyweight-99.0.0-macos-arm64.zip","size":1024}]}
JSON
HEAVYWEIGHT_UPDATE_FEED="file://$PWD/test-results/input/e1-12-feed.json" $H start
sleep 2; $H raise; sleep 2
for i in 1 2 3; do $H metrics 10; done
```
PASS (mediana): `frames == 0`, `cpu_pct <= 0.5`, `idle_wakeups_per_s <= 2`, `threads <= 8`, `zombies == 0`, `occluded == false`.
Referencia: 0 frames, 0,0 % CPU, 0,2 wake-ups/s, 0 zombis.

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
sleep 20; $H metrics 3; $H cli panes     # 20 s: deja que el driver de Metal libere su reserva (§2)
```
PASS: footprint `<= BASE + 5 MB`, `fds` igual a BASE (±2), `children` igual a la cantidad de panes, `zombies == 0`.

### E2.5 Ciclo abrir/cerrar ×50 (fugas)
```sh
sleep 20; $H metrics 3     # M0, sin la reserva de Metal
for i in $(seq 1 50); do $H cli key cmd+t; sleep 0.25; P=$($H cli panes --json | python3 -I -c 'import json,sys; print([p["pane"] for p in json.load(sys.stdin)["panes"] if p["focused"]][0])'); $H run $P 'true'; sleep 0.2; $H cli key cmd+w; sleep 0.2; done
sleep 20; $H metrics 3     # M1
```
PASS: Δfootprint `<= 5 MB`, Δ`fds == 0` (±2), `zombies == 0`, `threads` sin cambio.

### E2.6 Estrés del atlas de glifos
```sh
P=$($H first-pane); $H raise; $H footprint > test-results/e2-6-fp0.txt
$H run $P "python3 -I -c \"print(''.join(chr(c) for c in range(0x4E00, 0x4E00+6000)))\""
$H run $P "python3 -I -c \"print(''.join(chr(c) for c in range(0x1F300, 0x1F300+500)))\""
sleep 3; $H metrics 3; $H log 200 | grep -iE 'atlas|WARN|ERROR'
sleep 30; $H metrics 3; $H footprint > test-results/e2-6-fp1.txt
```
Reportar `glyphs_cached`, `atlas_mono`, `atlas_color_h`, `fonts_loaded` y Δfootprint a los 3 s y a los 33 s.
Comparar `e2-6-fp0.txt` con `e2-6-fp1.txt` y listar las 5 categorías que más crecieron (columna Dirty).
El atlas no tiene copia en CPU: mono 2048×4096 son 8 MB y color 1024×1024, 4 MB.
PASS: sin warnings de glifos omitidos, la app sigue respondiendo (`cli ping`) y Δfootprint a los 33 s `<= 60 MB`. OBS si supera 30 MB.

### E2.7 Cambios de fuente repetidos
En una instancia nueva: con los emoji de E2.6 cargados, cada tamaño nuevo hace
que ImageIO y CoreGraphics decodifiquen y guarden otra vez las imágenes de los
emoji (+11 MB en la primera ronda con 500 emoji, aun con `clear`). Es una caché
del sistema, acotada: la segunda ronda no suma nada.
```sh
$H stop; $H start; sleep 2; $H raise; $H raise; sleep 1
$H metrics 3     # F0
zoom() { for i in $(seq 1 10); do $H cli key "cmd+= cmd+= cmd+="; sleep 0.3; $H cli key cmd+0; sleep 0.3; done; }
zoom; sleep 3; $H metrics 3     # F1
zoom; sleep 3; $H metrics 3     # F2
```
PASS: F1 − F0 `<= 10 MB` (los atlas viejos se liberan) y F2 − F1 `<= 2 MB` (sin fuga por cada cambio de fuente).

### E2.8 Diez agentes simultáneos
```sh
for i in $(seq 1 10); do $H fake-agent --cycle working:6,idle:4 >> /tmp/hw-test-$USER/agents.txt; done
sleep 5; $H raise; $H cli agents
for i in 1 2 3; do $H metrics 10; done
```
Medir también el footprint con 1 solo agente (`F1`, abrir primero uno, esperar 10 s y tomar `metrics`).
PASS: `agents == 10`, `cpu_pct <= 10`, footprint(10) − `F1` `<= 18 MB` (≤ 2 MB por agente extra) y `reactor_agent_checks` `<= 5` por segundo y por agente (`<= 500` en 10 s con 10 agentes).

```sh
$H stop
```

### E2.9 Atlas lleno
Se muestran unos 27 000 ideogramas distintos, de a 1000 por vez para que cada
tanda llegue a dibujarse: no caben en el atlas mono (alto máximo 8192 px), que
debe vaciarse y seguir sin omitir glifos.
```sh
$H start; sleep 2; $H raise; P=$($H first-pane); sleep 1; $H metrics 3     # F0
for i in $(seq 0 26); do
  $H run $P "clear; python3 -I -c \"print(''.join(chr(c) for c in range(0x3400+$i*1000, 0x3400+($i+1)*1000)))\""
  sleep 0.6
done
sleep 30; $H metrics 3; $H cli ping     # F1 (antes de la captura)
$H snapshot e2-9; $H cli stats | grep -E '"atlas_(resets|mono_h)"|"glyphs_cached"'
$H log 300 | grep -iE 'atlas|omitido|WARN|ERROR' | sort | uniq -c
```
PASS: `atlas_resets >= 1`, el log dice `atlas mono lleno: se vació` y no hay `omitido`; en `e2-9` la última tanda se ve completa, sin huecos ni cuadros vacíos; `cli ping` responde; F1 − F0 `<= 60 MB`.

```sh
$H stop
```

### E2.10 Abrir, buscar y cerrar la barra ×50 (opcional)
La barra y su DFA (hasta ~8 MB de caché) se liberan al cerrarla. Sin
snapshots (cada uno deja ~30 MB, ver §1).
```sh
$H stop; $H start; sleep 2; $H raise; P=$($H first-pane)
$H run $P 'clear; for i in $(seq 1 300); do echo "fila $i"; done'; sleep 1
sleep 20; $H metrics 3     # M0
for i in $(seq 1 50); do $H cli key "cmd+f cmd+a"; $H cli type "fila $i"; $H cli key "enter escape"; sleep 0.1; done
sleep 20; $H metrics 3     # M1
```
PASS: footprint de M1 `<= M0 + 1 MB`, `threads <= 8` (en reposo varían entre 5
y 8 por los hilos de macOS, ver §2) y `frames == 0` en M1.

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
PASS (mediana): 30 MB `<= 0.5 s`, 100 MB `<= 1.5 s`; frames `<= 62 × (duración + 0.1) + 5` (no más que la frecuencia de la pantalla; los frames se cuentan en una ventana algo más larga que el `cat`, que incluye arrancarlo y esperar a que termine); `max_frame_build_us <= 8000`.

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
$H run A "{ time cat /tmp/hw-test-$USER/big-100.txt; } 2> /tmp/hw-test-$USER/a.time" &
$H run B "{ time cat /tmp/hw-test-$USER/big-100.txt; } 2> /tmp/hw-test-$USER/b.time"; wait
sleep 6; cat /tmp/hw-test-$USER/a.time /tmp/hw-test-$USER/b.time
```
(reemplazar A y B por los ids de los dos panes visibles; generar antes `big-100.txt` con E3.1)
PASS: ambos terminan; la diferencia de tiempos es `<= 50 %`.

### E3.4 Latencia del IPC durante carga
```sh
$H run $P "cat /tmp/hw-test-$USER/big-100.txt" &
python3 -I - <<'PY'
import socket, time, os
path = f"/tmp/hw-test-{os.environ['USER']}/gt.sock"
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
pbpaste > /tmp/hw-test-$USER/clip.bak
python3 -I -c "import sys; sys.stdout.write(('linea de prueba ' * 8 + '\n') * 8000)" | pbcopy   # ~1 MB
$H cli focus --pane $P          # ⌘V pega en el pane enfocado (tras E3.3 es el split)
$H run $P 'cat > /dev/null'; sleep 0.5
$H cli key cmd+v; for i in 1 2 3 4 5; do $H cli ping >/dev/null && echo "ping ok"; sleep 0.5; done
$H cli send --pane $P $'\x04'
pbcopy < /tmp/hw-test-$USER/clip.bak
$H cli ping; $H metrics 3
```
PASS: la app responde al ping durante y después; `cpu_pct` vuelve a `<= 0.5` y no hay errores en el log.
Si el pegado cae en un zsh en vez del `cat`, zsh tarda minutos en procesar 1 MB
en su editor de línea (~100 % de CPU) y Heavyweight dibuja su salida a la frecuencia de
la pantalla: es correcto, pero invalida la prueba.

### E3.6 Tiempos de frame con pantalla llena
```sh
$H raise; $H cli stats --reset > /dev/null      # los máximos cuentan desde aquí
$H run $P 'for i in $(seq 1 400); do printf "\e[3%dm%s\e[0m\n" $((i%8)) "$(printf "%.0s█▌─│ texto ñ " $(seq 1 12))"; done'
sleep 2; $H cli stats | python3 -I -c 'import json,sys; d=json.load(sys.stdin); print({k: d[k] for k in ("build_us_max", "render_us_max", "instances_last_frame", "reactor_turn_us_max", "term_lock_wait_us_max")})'
```
PASS: `build_us_max <= 8000` (8 ms) y `instances_last_frame` razonable (reportar el valor).

### E3.7 Costo por tecla en la búsqueda con el scrollback lleno
Cada tecla en la barra recorre el scrollback en el hilo de la UI, bajo el lock
del `Term`. El texto va en un archivo para que la línea de comando no coincida
con la consulta. La ventana debe verse: tapada, macOS baja la prioridad del
proceso y la pasada tarda 2–3 veces más.
```sh
python3 -I -c "
import random; random.seed(1)
w = ['alpha','beta','gamma','delta','error','agente','target','release','build','modulo','fila','rust','vord']
open('/tmp/hw-test-$USER/e3-7.txt','w').write(''.join(' '.join(random.choice(w) for _ in range(40))[:196] + '\n' for _ in range(6000)))"
$H raise; $H run $P "clear; cat /tmp/hw-test-$USER/e3-7.txt"; sleep 2
$H cli key cmd+f; $H cli stats --reset > /dev/null
for i in 1 2 3 4 5; do $H cli type q; done; sleep 0.3
$H cli stats | python3 -I -c 'import json,sys; d=json.load(sys.stdin); print({k: d[k] for k in ("find_state", "find_exact", "find_us_max", "build_us_max")})'
$H cli key cmd+a; $H cli type e; sleep 0.3
$H cli stats | python3 -I -c 'import json,sys; d=json.load(sys.stdin); print({k: d[k] for k in ("find_total", "find_exact", "find_us_max")})'
$H cli key escape
```
PASS con `q` (sin coincidencias): `find_state == "none"`, `find_exact == true`,
`find_us_max <= 8000` y `build_us_max <= 8000`. Con `e`: `find_total == 999`,
`find_exact == false` (el tope corta la pasada) y `find_us_max <= 8000`.

### E3.8 Presupuesto de la búsqueda con un scrollback de 20 000 líneas
```sh
$H stop; printf 'scrollback = 20000\n' > test-results/e3-8.toml
$H start --config test-results/e3-8.toml; $H raise; P=$($H first-pane)
python3 -I -c "
import random; random.seed(2)
w = ['alpha','beta','gamma','delta','error','agente','target','release','build','modulo','fila','rust','vord']
open('/tmp/hw-test-$USER/e3-8.txt','w').write(''.join(' '.join(random.choice(w) for _ in range(40))[:196] + '\n' for _ in range(21000)))"
$H run $P "clear; cat /tmp/hw-test-$USER/e3-8.txt"; sleep 3
$H cli key cmd+f; $H cli stats --reset > /dev/null; $H cli type qqq; sleep 0.3
$H cli stats | python3 -I -c 'import json,sys; d=json.load(sys.stdin); print({k: d[k] for k in ("find_state", "find_exact", "find_cells_last", "find_us_max")})'
$H cli ping; $H stop
```
PASS: `find_exact == false` (estado `partial`: la pasada se cortó por el
presupuesto), `find_cells_last <= 1500000 +` columnas del pane,
`find_us_max <= 10000` y la app responde al `ping`.

```sh
$H stop
```

## Bloque D: Arranque y sesión

> **Tareas:** las pruebas de este bloque no tienen tareas. `tasks.json` se lee al
> arrancar y se guarda con la sesión; su reinicio y un archivo ilegible están en
> J6. La migración (E4.8) no copia `tasks.json`: Vord no tenía tareas.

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
$H stop; echo '{basura' > /tmp/hw-test-$USER/cfg/heavyweight/session.json
$H start --keep-session; $H cli panes; ls /tmp/hw-test-$USER/cfg/heavyweight/
```
PASS: arranca con una sesión nueva, existe `session.json.bad` y no crashea.

### E4.5 Config inválida y recarga
```sh
$H stop; mkdir -p test-results/input
printf 'font_size = "grande"\n' > test-results/input/c.toml
$H start --config test-results/input/c.toml; $H cli ping; $H log 50 | grep -i config
printf 'font_size = 18.0\nnotify_sound = false\nnotify_bounce = false\n' > /tmp/hw-test-$USER/cfg/heavyweight/config.toml
$H cli stats | grep cell_h; $H cli key cmd+shift+r; sleep 1; $H cli stats | grep cell_h
```
PASS: con config inválida arranca con valores por defecto (y lo registra en el log); tras la recarga, `cell_h` aumenta.

### E4.6 Nombre de proyecto automático
```sh
P=$($H first-pane); $H run $P 'cd /tmp'; sleep 1.5; $H cli panes
$H run $P "cd $PWD/crates/hw-ui"; sleep 1.5; $H cli panes
$H run $P 'cd ~'; sleep 1.5; $H cli panes
```
PASS: el proyecto se llama `tmp`, luego `heavyweight` (raíz git) y luego `~`.

### E4.7 El nombre manual del tab sobrevive al reinicio
El arnés siempre abre el repo (`--open`): si E4.6 dejó el pane en `~`, al
reiniciar aparece además un proyecto `heavyweight`. Es lo esperado, no un fallo.
```sh
LBL='import json,sys; print([p.get("tab_label") for p in json.load(sys.stdin)["panes"]])'
P=$($H first-pane); $H cli rename-tab --pane $P "API pagos"; sleep 3      # debounce del guardado: 2 s
$H cli panes --json | python3 -I -c "$LBL"
$H stop; $H start --keep-session; sleep 2
$H cli panes --json | python3 -I -c "$LBL"
$H cli rename-tab --pane $($H first-pane); sleep 1                      # sin nombre: vuelve al automático
$H cli panes --json | python3 -I -c "$LBL"
```
PASS: `API pagos` antes y después del reinicio; tras el último `rename-tab`, la etiqueta vuelve a ser automática (la carpeta, p. ej. `heavyweight`).

```sh
$H stop
```

### E4.8 Migración desde Vord 1.0
`start --seed-legacy CARPETA` copia CARPETA a `cfg/vord` y no crea
`cfg/heavyweight`: la app debe copiar la config de Vord al arrancar. La carpeta
de origen vive en `test-results/input` porque `start` borra el directorio de prueba.
```sh
LBL='import json,sys; print([p.get("tab_label") for p in json.load(sys.stdin)["panes"]])'
T=/tmp/hw-test-$USER; S=test-results/input/legacy
$H start; $H cli rename-tab --pane $($H first-pane) "Legado"; sleep 3; $H stop
rm -rf $S; mkdir -p $S/agents
cp $T/cfg/heavyweight/config.toml $T/cfg/heavyweight/session.json $S/
cp assets/manifests/aider.toml $S/agents/mio.toml
echo viejo > $S/vord.log; echo x > $S/session.json.bad; echo x > $S/session.json.tmp
$H start --seed-legacy $S; $H log 50 | grep -E 'copiada|sigue abierta'
ls $T/cfg/heavyweight $T/cfg/heavyweight/agents; ls $T/cfg/vord
diff -r $S $T/cfg/vord && echo "origen intacto"
$H cli panes --json | python3 -I -c "$LBL"
```
PASS: el log dice `configuración copiada de …/cfg/vord` (sin "sigue abierta");
`cfg/heavyweight` tiene `agents/mio.toml`, `config.toml`, `session.json` y
`heavyweight.log`, pero no `vord.log`, `session.json.bad` ni
`session.json.tmp`; `cfg/vord` queda igual que la semilla; el tab se llama
`Legado`; no queda ninguna carpeta `heavyweight.tmp-*` en `cfg/`.

Vord abierto: un socket escuchando en `cfg/vord/vord.sock` lo simula.
```sh
$H stop; rm -rf $T/cfg/heavyweight
python3 -I -c 'import socket,sys,time; s=socket.socket(socket.AF_UNIX); s.bind(sys.argv[1]); s.listen(); time.sleep(20)' $T/cfg/vord/vord.sock &
sleep 0.5; $H start --keep-session --seed-legacy $S; $H log 50 | grep -E 'copiada|sigue abierta'
$H snapshot e4-8-toast; wait; rm -f $T/cfg/vord/vord.sock
$H cli panes --json | python3 -I -c "$LBL"
$H stop; $H start --keep-session; $H log 50 | grep -c 'configuración copiada'
```
PASS: migra igual (tab `Legado`), el log tiene un WARN "la versión anterior
sigue abierta" y la captura muestra el toast "Vord sigue abierto: la sesión
copiada es la de este momento". En el último arranque no vuelve a migrar: el
conteo de líneas "configuración copiada" es 1 (el log empezó de cero con el `rm -rf`).

```sh
$H stop
```

### E4.9 Interruptores del modal
Cada cambio en el modal escribe `config.toml` al instante conservando el resto y se aplica sin recargar todo.
```sh
$H start; sleep 2
C=/tmp/hw-test-$USER/cfg/heavyweight/config.toml
$H cli key 'cmd+,' down down down down down down space cmd+up down down down down down space; sleep 0.5; $H snapshot E4.9-modal
grep -nE '^(resume_agents|confirm_quit)' "$C"
$H cli key space; sleep 0.5; grep -nE '^confirm_quit' "$C"

printf 'font_size = \n' >> "$C"
$H cli key cmd+shift+r; sleep 0.3
$H cli key escape 'cmd+,'; sleep 0.5; $H snapshot E4.9-error
cp "$C" "$C.err"
$H cli key space; sleep 0.5; diff -u "$C.err" "$C"
grep -v '^font_size = $' "$C.err" > "$C" && rm -f "$C.err"
$H cli key escape 'cmd+,'; sleep 0.5; $H snapshot E4.9-sin-error
$H cli key escape
$H log 50 | grep -iE 'recargada|WARN|ERROR' || true
```
PASS: tras la primera tanda, `resume_agents = true` (insertada, no estaba) y
`confirm_quit = true` (cambió de `false` en la config inicial del arnés); tras el
segundo `space`, `confirm_quit = false`; el resto de `config.toml` no cambia;
`E4.9-modal` muestra la sección General con el foco en «Confirmar al salir». En
el segundo bloque, `cmd+shift+r` dentro del modal no recarga la config; tras
cerrar y reabrir (`escape`, `cmd+,`), `E4.9-error` muestra la franja con el
número de línea, `space` no cambia el archivo (`diff` sin diferencias) y, al
quitar la línea inválida y reabrir, la franja desaparece en `E4.9-sin-error`; el
log no tiene "Configuración recargada" ni errores.

```sh
$H stop
```

### E4.10 Reanudar chats de Claude
Usa un `claude` falso y un shell que lo pone primero en el `PATH` (sin leer `.zshrc`), para no lanzar el Claude real.
```sh
UUID=550e8400-e29b-41d4-a716-446655440000; BIN=$PWD/target/release/heavyweight
FK=/tmp/hw-test-fake-$USER; rm -rf $FK; mkdir -p $FK
printf '#!/bin/sh\necho "FAKE-CLAUDE $*" >> %s/claude.log\necho "FAKE-CLAUDE $*"\n' $FK > $FK/claude
printf '#!/bin/sh\nPATH=%s:$PATH exec /bin/zsh -f "$@"\n' $FK > $FK/zsh
chmod +x $FK/claude $FK/zsh
printf 'notify_sound = false\nnotify_bounce = false\nconfirm_quit = false\nresume_agents = true\nshell = "%s/zsh"\n' $FK > $FK/config.toml
RES='import json,sys; s=json.load(open(sys.argv[1])); print([m.get("resume") for w in s["workspaces"] for t in w["tabs"] for m in t["panes"].values()])'
SJ=/tmp/hw-test-$USER/cfg/heavyweight/session.json
hook() { env -u VORD_SOCKET -u VORD_PANE_ID HEAVYWEIGHT_SOCKET=/tmp/hw-test-$USER/gt.sock \
         HEAVYWEIGHT_PANE_ID=$P $BIN hook "$1" <<< "{\"session_id\":\"$UUID\",\"cwd\":\"$PWD\"}"; }

# 1. Registrar: un proceso en primer plano (como Claude) y el hook UserPromptSubmit.
$H start --config $FK/config.toml; P=$($H first-pane)
$H run $P 'sleep 600'; sleep 1; hook prompt; sleep 3
python3 -I -c "$RES" $SJ

# 2. Reanudar al abrir.
$H stop; $H start --keep-session --config $FK/config.toml; sleep 3
cat $FK/claude.log; $H panes; python3 -I -c "$RES" $SJ

# 3. Olvidar con SessionEnd (/exit, /clear).
P=$($H first-pane); $H run $P 'sleep 600'; sleep 1; hook prompt; sleep 3; hook end; sleep 3
python3 -I -c "$RES" $SJ

# 4. Con la opción apagada no se reanuda.
hook prompt; sleep 3; $H stop
sed 's/resume_agents = true/resume_agents = false/' $FK/config.toml > $FK/off.toml
: > $FK/claude.log; $H start --keep-session --config $FK/off.toml; sleep 3; cat $FK/claude.log
```
PASS: (1) el `resume` del pane tiene `agent = "claude"`, el `UUID` y el `cwd`;
(2) `claude.log` tiene `FAKE-CLAUDE --resume <UUID>`, el pane sigue vivo con un
shell y su `resume` ya no está (se consume una vez); (3) tras `hook end` el
`resume` desaparece; (4) `claude.log` queda vacío.

```sh
$H stop; rm -rf $FK
```

### E4.11 Proyectos sin terminales
Verifica que cerrar la última terminal deja el proyecto sin procesos ni tabs
(`"tabs": []`), su aspecto atenuado y pantalla vacía, la navegación, el
arranque con `--keep-session`, `hw open`, `⌘⇧W` y el reposo. (`$H start` siempre
pasa `--open $REPO`, así que en el punto 4 se deja `heavyweight` como proyecto
activo; el caso general para cualquier proyecto activo sin carpeta de arranque lo
cubren los tests unitarios de `hw-ui`.)
```sh
D=/tmp/hw-test-$USER; SJ=$D/cfg/heavyweight/session.json
WS='import json,sys; s=json.load(open(sys.argv[1])); print([(w["name"], len(w["tabs"])) for w in s["workspaces"]], "active=", s["active"])'
PANES='import json,sys; print([(p["workspace"], p["cwd"], p["focused"]) for p in json.load(sys.stdin)["panes"]])'

# 1. Al cerrar la última terminal de un proyecto queda en session.json con "tabs": [].
$H start; sleep 2; $H raise
mkdir -p $D/proj/.git $D/proj/sub
$H cli open $D/proj; sleep 1
$H cli key cmd+w; sleep 3                            # debounce del guardado: 2 s
python3 -I -c "$WS" $SJ
grep -c '"tabs": \[\]' $SJ
$H snapshot e4-11-vacio                              # proyecto atenuado y pantalla vacía

# 2. Recorrer proyectos con el teclado no crea panes; --keep-session lo conserva.
$H cli key "cmd+alt+1 cmd+alt+2 cmd+shift+up cmd+shift+down"; sleep 0.5
$H cli panes --json | python3 -I -c "$PANES"         # solo 1 pane (en heavyweight)
$H stop; $H start --keep-session; sleep 2
$H cli key cmd+alt+2; sleep 0.5
$H cli panes --json | python3 -I -c "$PANES"         # sigue con 1 pane; proj sigue vacío

# 3. ⌘T abre una terminal en la raíz del proyecto vacío (proj).
$H cli key cmd+t; sleep 1
$H cli panes --json | python3 -I -c "$PANES"

# 4. Si todos quedan sin terminales, al arrancar se abre 1 tab en la raíz del activo.
$H cli key cmd+w; sleep 0.5                          # vacía proj
$H cli key cmd+alt+1; sleep 0.3; $H cli key cmd+w; sleep 3   # vacía heavyweight (activo = 0)
python3 -I -c "$WS" $SJ
$H stop; $H start --keep-session; sleep 2
$H cli panes --json | python3 -I -c "$PANES"

# 5. hw open sobre raíz y subcarpeta de un proyecto sin terminales abre un tab.
$H cli open $D/proj; sleep 1
$H cli panes --json | python3 -I -c "$PANES"
$H cli key cmd+w; sleep 0.5
$H cli open $D/proj/sub; sleep 1
$H cli panes --json | python3 -I -c "$PANES"

# 6. ⌘⇧W con agente trabajando avisa primero y quita al repetir; vacío quita directo.
$H cli key cmd+w; sleep 0.5                          # deja proj sin terminales
P=$($H fake-agent --cycle working:60); sleep 2; $H cli agents
$H cli key cmd+shift+w; sleep 0.5; $H cli panes --json | python3 -I -c "$PANES"   # sigue vivo
$H cli key cmd+shift+w; sleep 3; python3 -I -c "$WS" $SJ
$H cli open $D/proj; sleep 0.5; $H cli key cmd+w; sleep 0.5
$H cli key cmd+shift+w; sleep 3; python3 -I -c "$WS" $SJ

# 7. Reposo con el proyecto vacío activo (umbrales de E1.1).
$H cli key cmd+w; sleep 1; $H raise; sleep 2
for i in 1 2 3; do $H metrics 10; done
$H stop
```
PASS:
- (1) `WS` muestra `[('heavyweight', 1), ('proj', 0)]` y `"tabs": []` aparece `1` vez; `e4-11-vacio.jpg` muestra `proj` atenuado en el panel (sin contador) y la pantalla vacía con `proj`, su ruta y `⌘T  nueva terminal` / `⌘⇧W  quitar proyecto`.
- (2) Al recorrer proyectos sigue habiendo solo 1 pane (`heavyweight`), y tras `--keep-session` `proj` se conserva con 0 panes.
- (3) Tras `cmd+t` aparece un pane enfocado de `proj` cuyo `cwd` termina en `/proj`.
- (4) Antes del reinicio ambos proyectos tienen `0` tabs; tras arrancar hay exactamente 1 pane, en `heavyweight` y con `cwd` en la raíz del repo (`proj` sigue con 0 tabs).
- (5) `open $D/proj` abre un tab en `proj` con `cwd` terminado en `/proj`; tras cerrarlo, `open $D/proj/sub` abre un tab en `proj` con `cwd` terminado en `/proj/sub`.
- (6) El primer `cmd+shift+w` con el agente trabajando mantiene vivo el pane; el segundo lo cierra y quita `proj` de `session.json`; en un `proj` sin terminales, un solo `cmd+shift+w` lo quita de `session.json`.
- (7) Mediana con el proyecto vacío activo: mismos umbrales que E1.1 (`frames == 0`, `cpu_pct <= 0.5`, `idle_wakeups_per_s <= 2`, `threads <= 8`, `zombies == 0`, `occluded == false`).

## Bloque E: Agentes

> **Tareas:** el estado de una fila de la lista es el de la terminal principal de
> la tarea, con el mismo detector. Para probarlo, crea una tarea con
> `agent = "ninguno"` (bloque J) y, en su pestaña principal, ejecuta
> `$H run PANE "HEAVYWEIGHT_AGENT=claude exec python3 $PWD/scripts/fake_agent.py --cycle working:5,blocked:3,idle:4"`.
> La fila debe pasar por trabajando, necesita input y en reposo.

### E5.1 Latencia de detección
```sh
$H start; sleep 2; D=/tmp/hw-test-$USER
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

En la instancia aislada `window_focused` queda en `false`, también tras `raise`. Por eso la mitad "idle tras ver" no la puede comprobar este bloque: se verifica a mano.

### E5.5 El agente termina
`fake-agent` usa `exec` (el tab se cierra con el agente), así que aquí se corre dentro de un shell:
```sh
$H cli send --pane $P $'\x03'; sleep 1
$H cli key cmd+t; sleep 0.5; P=$($H cli panes --json | python3 -I -c 'import json,sys; print([p["pane"] for p in json.load(sys.stdin)["panes"] if p["focused"]][0])')
$H run $P "HEAVYWEIGHT_AGENT=claude python3 -I $PWD/scripts/fake_agent.py --cycle working:60"; sleep 2; $H cli agents
$H cli send --pane $P $'\x03'; sleep 1.5; $H cli agents; $H cli panes
```
PASS: el agente desaparece de la lista en `<= 1.5 s` y el pane sigue vivo con su shell.

### E5.6 Saltar al agente que necesita atención
```sh
B=$($H fake-agent --cycle blocked:60); sleep 1; $H cli key cmd+1; sleep 0.5
$H cli key cmd+shift+a; sleep 0.5; $H cli panes
```
PASS: el pane `B` queda con la marca `*` (enfocado).

### E5.7 Agentes detrás de wrappers
Un script llamado `claude` que lanza el agente falso como proceso hijo, igual
que los shims de asdf o un wrapper propio:
```sh
D=/tmp/hw-test-$USER; mkdir -p $D/bin
printf '#!/bin/bash\npython3 -I %s/scripts/fake_agent.py "$@"\n' "$PWD" > $D/bin/claude; chmod +x $D/bin/claude
FOC='import json,sys; print([p["pane"] for p in json.load(sys.stdin)["panes"] if p["focused"]][0])'
NEW='import json,sys; print(json.load(sys.stdin)["pane"])'
# a) escrito en un shell interactivo: el líder del grupo es bash con el script como argumento
$H cli key cmd+t; sleep 0.5; A=$($H cli panes --json | python3 -I -c "$FOC")
$H run $A "$D/bin/claude --cycle working:60"
# b) con `env VAR=…` delante
$H cli key cmd+t; sleep 0.5; B=$($H cli panes --json | python3 -I -c "$FOC")
$H run $B "env FOO=1 $D/bin/claude --cycle working:60"
# c) como hijo de un líder que no se reconoce (`bash -c '…; true'`)
$H cli key cmd+t; sleep 0.5; C=$($H cli panes --json | python3 -I -c "$FOC")
$H run $C "bash -c '$D/bin/claude --cycle working:60; true'"
# d) como comando de un tab nuevo (`hw new-tab --command`)
E=$($H cli new-tab --command "$D/bin/claude --cycle working:60" | python3 -I -c "$NEW")
sleep 3; $H cli agents; echo "A=$A B=$B C=$C E=$E"
for x in $A $B $C; do $H cli send --pane $x $'\x03'; done; sleep 2; $H cli agents
```
PASS: los cuatro panes aparecen como `claude` en `working` antes de 3 s, y A, B y C desaparecen de la lista ≤ 1,5 s después del Ctrl+C (sus shells siguen vivos). Reportar cada caso por separado.

```sh
$H stop
```

## Bloque F: IPC y ciclo de vida de procesos

> **Tareas:** `git fetch`, `git worktree add|remove|prune`, `git push`,
> `git rev-list`, `git status` y `gh` corren como hijos del reactor. Tras cada
> operación, `metrics` debe dar `zombies == 0` y no debe quedar ningún proceso
> `git` ni `gh` (`children` cuenta solo las terminales vivas). Lo prueban J3, J4,
> J5 y J7.

### E6.1 a E6.5 Robustez del socket
```sh
$H start; sleep 2
mkdir -p test-results/input   # `start` borra /tmp/hw-test-$USER: el script va aparte
cat > test-results/input/e6.py <<'PY'
import socket, os, sys, time, threading
path = f"/tmp/hw-test-{os.environ['USER']}/gt.sock"
def req(data, read=True, timeout=2.0):
    s = socket.socket(socket.AF_UNIX); s.settimeout(timeout); s.connect(path); s.sendall(data)
    out = s.recv(65536) if read else b""; s.close(); return out
def e64a():
    # Cliente que nunca lee: 36 000 list_panes (~0,75 MB; ~8 MB de respuestas con 1 pane).
    # La contrapresión deja de leerlo y su sendall se bloquea (de ahí el timeout).
    slow = socket.socket(socket.AF_UNIX); slow.settimeout(3); slow.connect(path)
    def send():
        try: slow.sendall(b'{"cmd":"list_panes"}\n' * 36000)
        except OSError: pass
    th = threading.Thread(target=send); th.start()
    time.sleep(1.0)
    t = time.time(); req(b'{"cmd":"ping"}\n', timeout=30)
    print("E6.4a ping con cliente que no lee: %.1f ms" % ((time.time() - t) * 1000))
    th.join(); slow.close()
def e65():
    # Línea gigante sin salto.
    big = socket.socket(socket.AF_UNIX); big.connect(path)
    try:
        big.sendall(b'x' * (2 * 1024 * 1024))
    except Exception as e:
        print("E6.5 conexión cerrada por el servidor:", type(e).__name__)
    big.close()
    print("E6.5 ping después:", req(b'{"cmd":"ping"}\n')[:40])
if sys.argv[1] == "4a": e64a(); sys.exit()
if sys.argv[1] == "5": e65(); sys.exit()
print("E6.1 malformado:", req(b'{"cmd": nada}\n')[:80])
print("E6.1 comando desconocido:", req(b'{"cmd":"inexistente"}\n')[:80])
print("E6.1 report a pane inexistente:", req(b'{"cmd":"report","pane":999999,"state":"idle"}\n')[:80])
t = time.time()
for _ in range(1000): req(b'{"cmd":"ping"}\n')
print("E6.2 1000 pings: %.3f s en total" % (time.time() - t))   # s en total = ms por ping
res = []
def worker():
    for _ in range(20): res.append(b'"ok":true' in req(b'{"cmd":"ping"}\n'))
ts = [threading.Thread(target=worker) for _ in range(50)]
[x.start() for x in ts]; [x.join() for x in ts]
print("E6.3 concurrentes ok:", sum(res), "de", len(res))
e64a()
# E6.4b cliente lento que sí lee, pero recién después de escribir todo: debe recibir todo.
s2 = socket.socket(socket.AF_UNIX); s2.settimeout(10); s2.connect(path); s2.sendall(b'{"cmd":"list_panes"}\n' * 2000)
data = b""
while data.count(b"\n") < 2000:
    ch = s2.recv(4096)
    if not ch: break
    data += ch; time.sleep(0.0005)
print("E6.4b respuestas completas:", data.count(b"\n"), "de 2000"); s2.close()
PY
python3 -I test-results/input/e6.py all
$H metrics 3
# E6.4a, memoria: 5 rondas en una instancia limpia
$H stop; $H start; sleep 3; $H metrics 3          # M0
for i in 1 2 3 4 5; do python3 -I test-results/input/e6.py 4a; $H metrics 3; done
sleep 30; $H metrics 3                             # M1
# E6.5 aislado, en otra instancia limpia para no heredar la memoria de E6.4
$H stop; $H start; sleep 3; $H metrics 3          # F0
python3 -I test-results/input/e6.py 5
sleep 2; $H metrics 3                              # F1
$H stop
```
PASS:
- **E6.1**: las tres respuestas tienen `"ok":false` y la app sigue viva.
- **E6.2**: 1000 pings en `<= 2 s` (`<= 2 ms` cada uno).
- **E6.3**: 1000 de 1000 respuestas correctas.
- **E6.4a**: el ping con un cliente que no lee tarda `<= 50 ms` en cada ronda
  (las respuestas nunca bloquean al reactor). Si supera 1 s es S1: un cliente
  congela todas las terminales. Memoria: el footprint de M1 queda `<= +5 MB`
  sobre M0, y fds e hilos no crecen. El cliente no se desconecta: la
  contrapresión deja de leerlo (su `sendall` termina por timeout) hasta que
  cierra la conexión.
- **E6.4b**: 2000 de 2000 respuestas completas.
- **E6.5**: el servidor corta o descarta la línea gigante, el ping posterior
  responde y F1 `<= F0 + 3 MB` (el footprint se redondea a MB y malloc puede
  retener el buffer de ~1 MiB de la línea; en 4 corridas: +2, −4, +2, +2).

Línea base (2026-11-25, MacBook Air M4): E6.4a M0 58 MB → M1 55 MB (sin
contrapresión era 58 → 80 MB), ping ≤ 0,4 ms; E6.5 aislado 58 → 54 MB.

### E6.6 Cliente que cierra su escritura (half-close)
```sh
$H start; sleep 2; $H raise
python3 -I - <<'PY'
import socket, os, json
path = f"/tmp/hw-test-{os.environ['USER']}/gt.sock"
s = socket.socket(socket.AF_UNIX); s.settimeout(3); s.connect(path)
s.sendall(b'{"cmd":"list_panes"}\n'); s.shutdown(socket.SHUT_WR)
data = b""
try:
    while True:
        ch = s.recv(65536)
        if not ch: break
        data += ch
    print("E6.6 respuesta tras SHUT_WR:", "panes" in json.loads(data.decode().splitlines()[0]))
except socket.timeout:
    print("E6.6 timeout: el servidor no respondió o no cerró la conexión")
PY
```
PASS: imprime `True` (`list_panes` lo responde la UI, no el reactor) y la conexión se cierra sin timeout.

### E6.7 IPC de campos de texto
`key` y `type` llegan al campo de renombre como el teclado real, y sin campo
abierto no escriben en el pane. ⌘V usa el portapapeles (§0, regla 4).
```sh
LBL='import json,sys; print([p.get("tab_label") for p in json.load(sys.stdin)["panes"] if p["focused"]])'
P=$($H first-pane)
$H cli key cmd+shift+e; $H cli type API; $H cli key enter; sleep 0.3
$H cli panes --json | python3 -I -c "$LBL"                              # ['API']
$H cli key cmd+shift+e; $H cli type Otro; $H cli key escape; sleep 0.3
$H cli panes --json | python3 -I -c "$LBL"                              # ['API'] (Esc cancela)
$H cli key cmd+shift+e; $H cli type 'API v22'; $H cli key "alt+backspace backspace enter"; sleep 0.3
$H cli panes --json | python3 -I -c "$LBL"                              # ['API'] (⌥⌫ y ⌫ en el campo)
pbpaste > /tmp/hw-test-$USER/clip.bak; printf 'pegado\nx' | pbcopy
$H run $P "cat > /tmp/hw-test-$USER/e6-7.txt"; sleep 0.5
$H cli key "cmd+shift+e cmd+v enter"; sleep 0.3                         # ⌘V pega en el campo, no en el pane
$H cli panes --json | python3 -I -c "$LBL"                              # ['pegado x']
$H cli type ZZQ; $H cli key "enter escape backspace"; sleep 0.3         # sin campo abierto: nada
$H cli send --pane $P $'\x04'; sleep 0.3
pbcopy < /tmp/hw-test-$USER/clip.bak
wc -c < /tmp/hw-test-$USER/e6-7.txt                                   # 0
$H log 300 | grep -c ERROR
$H cli rename-tab --pane $P
```
PASS: las etiquetas son `API`, `API`, `API` y `pegado x` (las líneas pegadas
se unen con espacios); el archivo del `cat` queda con 0 bytes (ni ⌘V, ni
`type`, ni `enter` llegaron al pane) y el log no tiene ERROR.

### E6.8 Hooks del binario de Vord 1.0
Durante la 1.1 cada pane exporta ambas familias de variables. Así, los hooks
ya instalados, que llaman al binario de `Vord.app` (1.0, que solo lee
`VORD_*`), siguen reportando a Heavyweight por el mismo IPC. El binario 1.0 se
compila desde el tag una sola vez (~2 min) en `test-results/input`, y se
ejecuta con `env -i` y el socket de prueba: nunca contra la instancia real.
```sh
export PATH="$HOME/.cargo/bin:$PATH"
IN=test-results/input; V1=$IN/v1/target/release/vord; T=/tmp/hw-test-$USER
[ -x $V1 ] || { rm -rf $IN/v1; mkdir -p $IN/v1; git archive v1.0.0 | tar -x -C $IN/v1
                (cd $IN/v1 && cargo build --release -p vord); }
$H stop; $H start; P=$($H first-pane)
$H run $P "env | grep -E '^(HEAVYWEIGHT|VORD)_(PANE_ID|SOCKET)=|^TERM_PROGRAM=' | sort > $T/env.txt"
sleep 1; cat $T/env.txt
old() { env -i HOME=$T VORD_SOCKET=$T/gt.sock VORD_PANE_ID=$P $V1 "$@"; }   # función: zsh no parte variables
echo '{}' | old hook prompt; sleep 0.3; $H cli agents
echo '{"notification_type":"permission_prompt","message":"Permiso"}' | old hook notification
sleep 0.3; $H cli agents
echo '{}' | old hook end; sleep 0.3; $H cli agents
$H stop
```
PASS:
- `env.txt` tiene `HEAVYWEIGHT_PANE_ID` y `VORD_PANE_ID` iguales a `P`,
  `HEAVYWEIGHT_SOCKET` y `VORD_SOCKET` iguales a `$T/gt.sock`, y
  `TERM_PROGRAM=Heavyweight`.
- Después de `hook prompt`, `agents` muestra el pane `P` como Claude en
  `working`; después de `notification`, en `blocked`; después de `end`, ya
  no aparece.

### E6.9 Abrir proyecto por IPC (`hw open`)
Usa rutas dentro de `/tmp/hw-test-$USER` (creadas después de `$H start`).
```sh
$H start; sleep 2; $H raise
D=/tmp/hw-test-$USER; mkdir -p $D/proj/.git $D/proj/sub; touch $D/archivo
Q='import json,sys; print([(p["workspace"], p["tab"], p["cwd"], p["focused"]) for p in json.load(sys.stdin)["panes"]])'
$H cli open $D/proj; $H cli panes --json | python3 -I -c "$Q"
$H cli key cmd+alt+1; $H cli open $D/proj; $H cli panes --json | python3 -I -c "$Q"
$H cli open $D/proj/sub; $H cli panes --json | python3 -I -c "$Q"
$H cli key cmd+alt+1; $H cli open $D/proj/sub; $H cli panes --json | python3 -I -c "$Q"
$H cli open ""; echo "exit=$?"
$H cli open $D/no-existe; echo "exit=$?"
$H cli open $D/archivo; echo "exit=$?"
$H cli panes --json | python3 -I -c "$Q"
$H stop
```
PASS:
- Tras el primer `open`: aparece el proyecto `proj` con 1 tab y su pane con `focused == True`.
- Tras volver al proyecto 1 y repetir `open $D/proj`: sigue habiendo un solo proyecto `proj` con 1 tab (no se duplica) y su pane vuelve a quedar con `focused == True`.
- Tras `open $D/proj/sub`: `proj` tiene 2 tabs, el tab 2 queda con `focused == True` y su `cwd` termina en `/proj/sub`.
- Tras volver al proyecto 1 y reabrir `$D/proj/sub`: `proj` sigue teniendo 2 tabs (no abre un tercero) y vuelve a quedar enfocado el tab 2 (`sub`).
- `""` imprime `uso: hw open CARPETA` y sale con código `2`.
- `no-existe` y `archivo` imprimen `hw: no es una carpeta: …`, salen con código `1` y no cambian los panes.

### E6.10 Permisos y endurecimiento del socket
```sh
$H start; sleep 2
ls -l /tmp/hw-test-$USER/gt.sock
$H cli panes
$H stop
```
PASS: `ls -l` muestra permisos `srw-------` (`0600`) pertenecientes al usuario actual y `$H cli panes` responde normalmente.

### E7.1 `exit` cierra el pane; el proyecto queda sin terminales
```sh
$H start; sleep 2; $H raise
P=$($H first-pane); $H run $P 'exit'; sleep 1; $H cli panes; $H snapshot e7-vacio
$H cli key cmd+t; sleep 1; $H cli panes
```
PASS: sin panes la app no crashea; en `e7-vacio` el proyecto sigue en el panel lateral sin terminales (sin contador; si es el único proyecto, al estar seleccionado no se distingue atenuado) y el área principal muestra la pantalla del proyecto vacío (con su nombre, su ruta y `⌘T  nueva terminal`, no la de "Heavyweight" sin proyectos); `cmd+t` abre un pane en la raíz de **ese** mismo proyecto (`heavyweight`), sin crear uno nuevo.

### E7.2 Proceso que ignora SIGHUP
Un pane nuevo recién lanza su proceso cuando se ve: la ventana tiene que estar
visible (`raise`).
```sh
$H raise; $H raise
$H cli key cmd+t; sleep 0.5; P=$($H cli panes --json | python3 -I -c 'import json,sys; print([p["pane"] for p in json.load(sys.stdin)["panes"] if p["focused"]][0])')
$H run $P "bash -c \"trap '' HUP; exec -a hw-hup-test sleep 1000\""; sleep 1
ps -A -o pid=,command= | grep hw-hup-test | grep -v grep
$H cli key cmd+w; sleep 5
ps -A -o pid=,command= | grep hw-hup-test | grep -v grep || echo "sin procesos huérfanos"
$H metrics 3
```
PASS: el proceso desaparece en `<= 4 s` (SIGKILL tras 3 s de gracia) y `zombies == 0`.

### E7.3 Trabajos en segundo plano al cerrar
```sh
$H raise; $H raise
$H cli key cmd+t; sleep 0.5; P=$($H cli panes --json | python3 -I -c 'import json,sys; print([p["pane"] for p in json.load(sys.stdin)["panes"] if p["focused"]][0])')
$H run $P 'sleep 777 &'; sleep 0.5; $H cli key cmd+w; sleep 4
ps -A -o command= | grep 'sleep 777' | grep -v grep || echo "sin huérfanos"
```
PASS: no queda `sleep 777` vivo.

### E7.4 Shell configurado (sin `login`)
```sh
$H stop; mkdir -p test-results/input
printf 'shell = "/bin/bash"\nnotify_sound = false\nnotify_bounce = false\nconfirm_quit = false\n' > test-results/input/bash.toml
$H start --config test-results/input/bash.toml; sleep 2; $H raise
P_PID=$($H status | sed -E 's/.*PID ([0-9]+).*/\1/')
ps -A -o pid=,ppid=,command= | awk -v p="$P_PID" '$2==p'
P=$($H first-pane); $H run $P 'echo "shell-ok $BASH_VERSION"'; sleep 0.5; $H snapshot e7-bash
$H run $P 'exit'; sleep 1; $H cli panes; $H metrics 3
```
PASS: el hijo directo es `/bin/bash -l` (no `/usr/bin/login`; con `shell = ""` el hijo directo también es el shell, ver E11.6), el snapshot muestra `shell-ok` con la versión de bash, `exit` cierra el pane y `zombies == 0`.

### E7.5 Cerrar un pane con un agente trabajando
Con `confirm_close_working = true` (valor por defecto), el primer `cmd+w` pide
confirmación y el segundo, dentro de 3 s, cierra.
```sh
$H stop; $H start; sleep 2; $H raise
HAS='import json,sys,os; print(any(p["pane"]==int(os.environ["P"]) for p in json.load(sys.stdin)["panes"]))'
P=$($H fake-agent --cycle working:300); export P; sleep 2; $H cli agents
$H cli key cmd+w; sleep 0.5; $H cli panes --json | python3 -I -c "$HAS"      # 1) sigue vivo
sleep 3.5; $H cli key cmd+w; sleep 0.5; $H cli panes --json | python3 -I -c "$HAS"   # 2) venció: vuelve a pedir
$H cli key cmd+w; sleep 0.5; $H cli panes --json | python3 -I -c "$HAS"      # 3) confirmado: cerrado
sleep 4; ps -A -o command= | grep -c '[f]ake_agent.py --cycle working:300'; $H metrics 3
```
PASS: imprime `True`, `True` y `False`; a los 4 s no queda el proceso del agente (`0`) y `zombies == 0`.

### E7.6 Confirmación al salir
```sh
$H stop; mkdir -p test-results/input
printf 'confirm_quit = true\nnotify_sound = false\nnotify_bounce = false\n' > test-results/input/quit.toml
# a) sin agentes ni procesos en primer plano: sale sin preguntar
$H start --config test-results/input/quit.toml; sleep 2
$H cli key cmd+q; sleep 2; $H status
# b) con un proceso en primer plano: muestra un diálogo y la app sigue abierta
$H start --config test-results/input/quit.toml; sleep 2; $H raise
P=$($H first-pane); $H run $P 'sleep 300'; sleep 1
$H cli key cmd+q; sleep 2; $H status
$H stop                         # el diálogo sigue abierto: stop termina con SIGTERM
sleep 2; ps -A -o args= | grep -cx 'sleep 300'   # línea exacta: no cuenta el shell que corre la prueba
```
PASS: en (a) `status` dice `detenida`; en (b) dice `corriendo` (pidió confirmación), y al final no queda `sleep 300` (`0`).

```sh
$H stop
```

### E7.7 Ciclo de vida de la barra de búsqueda
La barra se cierra al cambiar el pane enfocado (`cmd+t`, `cmd+d`) o si su pane
muere (`cmd+w`), y sigue abierta con el zoom de fuente (`cmd+=`, que hace
reflow): la actual se recupera por su índice desde abajo.
```sh
F='import json,sys; d=json.load(sys.stdin); print({k: d[k] for k in ("find_open", "find_query", "find_index", "find_total", "find_current", "find_spans")})'
FOC='import json,sys; print([p["pane"] for p in json.load(sys.stdin)["panes"] if p["focused"]][0])'
$H stop; $H start; sleep 2; $H raise; P=$($H first-pane)
$H run $P 'clear; for i in $(seq 1 300); do echo "fila $i"; done'; sleep 1
$H cli key cmd+f; $H cli type 'fila 2'; sleep 0.3
$H cli key cmd+t; sleep 0.5; $H cli stats | python3 -I -c "$F"        # 1) cerrada
$H cli key cmd+w; sleep 0.5; $H cli key cmd+f; sleep 0.3
$H cli stats | python3 -I -c "$F"                                      # 2) abierta, recuerda 'fila 2', 1/111
$H cli key cmd+d; sleep 0.5; $H cli stats | python3 -I -c "$F"        # 3) cerrada
$H cli key cmd+f; sleep 0.3; $H cli key cmd+w; sleep 0.5
$H cli stats | python3 -I -c "$F"; $H cli panes --json | python3 -I -c "$FOC"   # 4) cerrada; el foco vuelve a P
$H cli key cmd+f; $H cli key "enter enter enter"; sleep 0.3
$H cli key "cmd+= cmd+="; sleep 1; $H cli stats | python3 -I -c "$F"; $H snapshot e7-7-zoom   # 5)
$H cli key "cmd+0 escape"; sleep 0.5; $H log 300 | grep -c ERROR
```
PASS: en 1), 3) y 4) `find_open == false` (y en 4 el pane enfocado es `$P`);
en 2) `find_open == true`, `find_query == "fila 2"`, `find_index == 1` y
`find_total == 111`; en 5) `find_open == true`, `find_index == 4`,
`find_current == true` y `find_spans > 0`: en `e7-7-zoom`, con la fuente más
grande, la actual (con borde) es `fila 296` y las demás `fila 2xx` visibles
están resaltadas sobre "fila 2". El log no tiene ERROR (`0`).

### E7.8 Modo navegación, hints y panel de atajos
Verifica `j`/`k`/`h`/`l`, `gg`/`G`, `n`/`N`, `?`, `f` + etiqueta y `Esc` con
`cli key` y `panes` (y toma snapshots de la píldora, los hints y el panel).
```sh
FOC='import json,sys; p=[x for x in json.load(sys.stdin)["panes"] if x["focused"]][0]; print((p["workspace"], p["tab"], p["pane"]))'
D=/tmp/hw-test-$USER
$H stop; $H start; sleep 2; $H raise
mkdir -p $D/p2/.git $D/p3/.git
$H cli open $D/p2; $H cli open $D/p3; $H cli key cmd+t; sleep 0.5
A1=$($H fake-agent --cycle working:60)
$H cli key cmd+alt+1; sleep 0.5
A2=$($H fake-agent --cycle working:60); sleep 2
$H cli agents; $H cli panes --json | python3 -I -c "$FOC"   # ('heavyweight', 2, A2)

$H cli key cmd+j; sleep 0.3; $H snapshot e7-8-nav
$H cli key j; sleep 0.2; $H cli panes --json | python3 -I -c "$FOC"      # ('p2', 1, …)
$H cli key k; sleep 0.2; $H cli panes --json | python3 -I -c "$FOC"      # ('heavyweight', 2, A2)
$H cli key G; sleep 0.2; $H cli panes --json | python3 -I -c "$FOC"      # ('p3', 3, A1)
$H cli key "g g"; sleep 0.2; $H cli panes --json | python3 -I -c "$FOC"  # ('heavyweight', 2, A2)
$H cli key "G h"; sleep 0.2; $H cli panes --json | python3 -I -c "$FOC"  # ('p3', 2, …)
$H cli key l; sleep 0.2; $H cli panes --json | python3 -I -c "$FOC"      # ('p3', 3, A1)
$H cli key n; sleep 0.2; $H cli panes --json | python3 -I -c "$FOC"      # ('heavyweight', 2, A2)
$H cli key N; sleep 0.2; $H cli panes --json | python3 -I -c "$FOC"      # ('p3', 3, A1)

$H cli key "?"; sleep 0.3; $H snapshot e7-8-atajos
$H cli key escape; sleep 0.2                                             # cierra panel y vuelve al modo
$H cli key f; sleep 0.3; $H snapshot e7-8-hints
$H cli key f; sleep 0.3; $H cli panes --json | python3 -I -c "$FOC"      # salta a p2 y sale del modo (d es la línea de Git del proyecto 1)
$H cli key j; sleep 0.2; $H cli panes --json | python3 -I -c "$FOC"      # sigue en p2 (ya salió)
$H cli key "cmd+j escape"; sleep 0.2; $H log 300 | grep -c ERROR
```
PASS: cada paso enfoca el workspace, tab y pane indicados (`A1` y `A2` son los ids impresos al lanzar los agentes falsos); `e7-8-nav` muestra la píldora `NAVEGACIÓN` y el borde de acento; `e7-8-atajos` muestra el panel modal de atajos; `e7-8-hints` muestra las etiquetas sobre proyectos, su línea de Git, agentes y tabs; tras pulsar `f` enfoca `p2` y `j` ya no cambia de proyecto porque salió a la terminal; el log no tiene ERROR (`0`).

### E7.9 Actualizador de punta a punta
**No la ejecuta QA** (el script llama a `scripts/bundle.sh` y firma con el llavero, prohibido en §0): la corre quien integra el cambio antes de instalar. Corre los 7 casos de `hw update` en una carpeta temporal aislada (requiere el certificado de firma en el llavero, por defecto `Dellingeer` o `SIGN_IDENTITY`).
```sh
./scripts/test-update.sh
```
PASS: `Resumen: 7 PASS, 0 FAIL` y código de salida `0`.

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
$H run $P 'vim -u NONE -c "set nocompatible" /tmp/hw-test-$USER/cfg/heavyweight/config.toml'; sleep 1; $H snapshot e8-vim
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
pbpaste > /tmp/hw-test-$USER/clip.bak
$H run $P 'echo MARCA-GT-123'; sleep 0.5; $H cli key "cmd+a cmd+c"; sleep 0.3
pbpaste | grep -c MARCA-GT-123; pbcopy < /tmp/hw-test-$USER/clip.bak
```
PASS: imprime un número `>= 1`.

### E8.7 Pegado con bracketed paste (zsh)
```sh
pbpaste > /tmp/hw-test-$USER/clip.bak
printf 'echo pegado-uno\necho pegado-dos' | pbcopy
$H run $P 'clear'; $H cli key cmd+v; sleep 0.5; $H snapshot e8-pegado-antes-enter
$H cli send --pane $P $'\r'; sleep 0.5; $H snapshot e8-pegado
pbcopy < /tmp/hw-test-$USER/clip.bak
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

### E8.10 Caché por fila: sin filas desactualizadas
Salida continua mientras se hace scroll, se divide el pane y se cambia el foco:
cada una de esas acciones invalida la caché de otra forma.
```sh
$H run $P 'clear; for i in $(seq 1 400); do echo "fila $i"; sleep 0.005; done'
sleep 0.3; $H cli key shift+pageup; sleep 0.3; $H cli key cmd+end
$H cli key cmd+d; sleep 0.3; $H cli key cmd+alt+left; sleep 0.3; $H cli key cmd+alt+right
sleep 3; $H snapshot e8-cache
$H cli key cmd+w; sleep 0.5; $H snapshot e8-cache-cerrado
```
PASS: en `e8-cache`, el pane izquierdo muestra filas consecutivas que terminan en `fila 400` seguidas del prompt, sin filas repetidas, cortadas ni fuera de lugar; el pane derecho está limpio. En `e8-cache-cerrado`, el pane vuelve a ocupar todo el ancho con el mismo contenido.

### E8.11 Destino real de un hipervínculo OSC 8
Un hipervínculo muestra un texto y apunta a otro destino. Con `⌘` sobre él,
un tooltip muestra el destino; `⌘clic` solo abre `http`, `https` y `mailto`.
`cli mouse X Y --cmd` mueve el puntero como si se mantuviera `⌘`.
```sh
D=/tmp/hw-test-$USER; P=$($H first-pane)
printf '\033]8;;file:///etc/hosts\033\\enlace-local\033]8;;\033\\\n' > $D/osc8-file.txt
printf '\033]8;;https://example.com/ruta\033\\enlace-web\033]8;;\033\\\n' > $D/osc8-web.txt
pos() { $H cli panes --json | python3 -I -c 'import json,sys; c=[p for p in json.load(sys.stdin)["panes"] if p["focused"]][0]["content"]; print(int(c[0]+20), int(c[1]+8))'; }
$H run $P "clear; cat $D/osc8-file.txt"; sleep 1; XY=($(pos))
$H cli mouse $XY[1] $XY[2] --cmd; sleep 0.3; $H snapshot e8-11-file
$H cli mouse $XY[1] $XY[2]; sleep 0.3; $H snapshot e8-11-sin-cmd
$H run $P "clear; cat $D/osc8-web.txt"; sleep 1
$H cli mouse $XY[1] $XY[2] --cmd; sleep 0.3; $H snapshot e8-11-web
$H cli mouse $XY[1] $XY[2]; sleep 0.3; $H metrics 5
```
(`XY=($(pos))` y `$XY[1]` son de zsh, el shell del probador.)
PASS: en `e8-11-file` hay un tooltip debajo de `enlace-local` que dice `file:///etc/hosts (no se abre)`; en `e8-11-sin-cmd` no hay tooltip; en `e8-11-web` dice `https://example.com/ruta`, sin "(no se abre)"; `metrics` da `frames == 0`.
El filtro de esquemas lo cubren los tests de `links.rs`; el `⌘clic` real es la prueba manual M10.

### E8.12 Búsqueda: resaltado y contador
```sh
F='import json,sys; d=json.load(sys.stdin); print({k: d[k] for k in ("find_state", "find_index", "find_total", "focused_display_offset")})'
P=$($H first-pane); $H raise
# ⌘K y no `clear`: `clear` deja en el scrollback lo que había en pantalla y
# esas filas también coinciden.
$H cli key cmd+k; sleep 0.3
$H run $P 'for i in $(seq 1 300); do echo "fila $i"; done'; sleep 1
$H cli key cmd+f; $H cli type 'fila 2'; sleep 0.3
$H cli stats | python3 -I -c "$F"; $H snapshot e8-12
$H cli key escape; $H cli key cmd+end
$H cli key cmd+f cmd+a; $H cli type 'fila 12'; sleep 0.3
$H cli stats | python3 -I -c "$F"; $H snapshot e8-12-revelar
$H cli key escape
```
(Esc deja seleccionada la actual; la selección de `fila 299` no se ve en
`e8-12-revelar` porque la vista está más arriba.)
PASS: con `fila 2`, `find_total == 111`, `find_index == 1` y
`focused_display_offset == 0`; en `e8-12`, las filas `fila 2xx` visibles tienen
resaltadas exactamente las 6 celdas de "fila 2", `fila 299` en el color de la
actual (con borde) y la barra dice "1/111". Con `fila 12`, `find_total == 11`,
`find_index == 1` y `focused_display_offset > 0`: en `e8-12-revelar` se ve
`fila 129` resaltada como actual y no queda bajo la barra.

### E8.13 Búsqueda: smart case, regex e inválida
Los textos se generan con escapes para que la línea de comando no coincida.
```sh
F='import json,sys; d=json.load(sys.stdin); print({k: d[k] for k in ("find_state", "find_regex", "find_total", "find_spans")})'
$H cli key cmd+t; sleep 1; $H raise; P=$($H cli panes --json | python3 -I -c 'import json,sys; print([p["pane"] for p in json.load(sys.stdin)["panes"] if p["focused"]][0])')
$H run $P "clear; printf '\\x45rror \\x65rror \\x45RROR\\n\\x66ila 10\\n\\x66ila 15\\n\\x66ila 150\\n'"; sleep 0.5
$H cli key cmd+f cmd+a; $H cli type error; sleep 0.3; $H cli stats | python3 -I -c "$F"
$H cli key cmd+a; $H cli type Error; sleep 0.3; $H cli stats | python3 -I -c "$F"
$H cli key "alt+cmd+r cmd+a"; $H cli type 'fila 1[0-9]$'; sleep 0.3; $H cli stats | python3 -I -c "$F"; $H snapshot e8-13-regex
$H cli key cmd+a; $H cli type '('; sleep 0.3; $H cli stats | python3 -I -c "$F"; $H snapshot e8-13-invalida
$H cli key "alt+cmd+r escape"
```
(Si la barra se abre en modo regex porque lo recuerda de antes, el primer
`find_regex` sale `true`: alternar con `alt+cmd+r` hasta que sea `false`.)
PASS: `error` → `find_total == 3`; `Error` → 1; con `find_regex == true`,
`fila 1[0-9]$` → 2 (`fila 10` y `fila 15`, no `fila 150`); `(` →
`find_state == "invalid"` y `find_spans == 0`: en `e8-13-invalida` no hay nada
resaltado y la barra dice "Regex inválida".

### E8.14 Búsqueda: navegación y Esc
`↩`/`cmd+g` van a la siguiente más vieja (el índice sube), `⇧↩`/`cmd+shift+g`
a la más nueva, y dan la vuelta en los extremos. La actual es la primera por
encima del final de la vista al abrir la barra, así que la prueba empieza con
la vista abajo. Esc deja seleccionada la actual sin copiarla (§0, regla 4).
```sh
F='import json,sys; d=json.load(sys.stdin); print({k: d[k] for k in ("find_state", "find_index", "find_total", "focused_display_offset")})'
D=/tmp/hw-test-$USER; P=$($H first-pane); $H raise
pbpaste > $D/clip.bak
$H run $P 'clear; for i in $(seq 1 300); do echo "fila $i"; done'; sleep 1
$H cli key cmd+end; $H cli stats | python3 -I -c "$F"                 # 0) offset 0
$H cli key cmd+f cmd+a; $H cli type 'fila 1'; sleep 0.3
$H cli stats | python3 -I -c "$F"                                      # 1) 1/111
$H cli key "enter enter enter enter enter"; sleep 0.3
$H cli stats | python3 -I -c "$F"; $H snapshot e8-14-nav               # 2) 6/111
$H cli key shift+enter; sleep 0.3; $H cli stats | python3 -I -c "$F"  # 3) 5
$H cli key cmd+g; sleep 0.3; $H cli stats | python3 -I -c "$F"        # 4) 6
$H cli key cmd+shift+g; sleep 0.3; $H cli stats | python3 -I -c "$F"  # 5) 5
$H cli key cmd+a; $H cli type 'fila 12'; sleep 0.3
$H cli stats | python3 -I -c "$F"; $H snapshot e8-14-revelar           # 6) 1/11
for i in $(seq 1 11); do $H cli key enter; done; sleep 0.3
$H cli stats | python3 -I -c "$F"                                      # 7) vuelta: 1/11
$H cli key shift+enter; sleep 0.3; $H cli stats | python3 -I -c "$F"  # 8) vuelta: 11/11
$H cli key cmd+a; $H cli type 'fila 129'; sleep 0.3
$H cli key escape; sleep 0.3; $H snapshot e8-14-esc
$H cli key cmd+c; sleep 0.3; pbpaste; echo                             # 9) fila 129
pbcopy < $D/clip.bak
```
PASS: 0) `focused_display_offset == 0`; 1) `find_index == 1`,
`find_total == 111`; 2) `find_index == 6` y en `e8-14-nav` la actual (con
borde) es `fila 194`; 3) 5; 4) 6; 5) 5; 6) `find_index == 1`,
`find_total == 11` y `focused_display_offset > 0`: en `e8-14-revelar`, `fila
129` resaltada como actual y no bajo la barra; 7) `find_index == 1`; 8)
`find_index == 11` (`fila 12`, la más vieja); en `e8-14-esc` no hay barra y
"fila 129" está seleccionado; 9) imprime `fila 129`.

### E8.15 Resaltado de la búsqueda con salida continua
Como E8.10 (sin el split, que cierra la barra), con la barra abierta: el
resaltado se recalcula cada vez que se reconstruye el caché del pane.
```sh
P=$($H first-pane); $H raise
$H cli key cmd+f cmd+a; $H cli type 'fila 3'
$H run $P 'clear; for i in $(seq 1 400); do echo "fila $i"; sleep 0.005; done'
sleep 0.3; $H cli key shift+pageup; sleep 0.3; $H cli key cmd+end
sleep 6; $H snapshot e8-15        # la salida tarda 4–5 s
$H cli key shift+pageup; sleep 0.3; $H snapshot e8-15-arriba
$H cli key escape
```
PASS: en ambos snapshots las filas cumplen las condiciones de E8.10 y solo
están resaltadas `fila 3`, `fila 30–39` y `fila 300–399`, exactamente sobre
las 6 celdas de "fila 3"; `fila 400` no. El contador puede decir "Sin
resultados": se calcula al escribir o navegar, y aquí se escribió antes de la
salida.

```sh
$H stop
```

## Bloque H: Soak (larga duración, bajo costo)

### E10.1 30 minutos de carga mixta
```sh
$H start; sleep 2; $H raise; D=/tmp/hw-test-$USER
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
El historial de las terminales crece durante la prueba, así que se descuenta con el presupuesto por celda de
[PLAN_1.0.md](PLAN_1.0.md) §3 (24 B × 1,3 ≈ 31 B; la línea base midió ~29 B: la celda más el redondeo de malloc por fila):
`Δneto = Δfootprint − Δgrid_cells_total × 31 B`.
PASS: `Δneto <= 10 MB`, sin crecimiento en las últimas 5 muestras (`<= 3 MB` entre la 11 y la 15), Δ`fds == 0` (±2), `threads` estable, `zombies == 0`, `agents == 4` al final y sin errores nuevos en el log. `idle_wakeups_per_s` debe ser estable (sin tendencia).

```sh
$H stop
```

### E10.2 Cuatro horas con 10 agentes
Corre en segundo plano con `soak`; el probador solo la lanza, espera y analiza.
5 proyectos de `scale-setup`: 20 panes y 10 agentes, 5 de ellos escribiendo
30 líneas/s (llenan su scrollback en ~3 min). El throughput va a un shell oculto.
```sh
$H start; sleep 2; $H raise; D=/tmp/hw-test-$USER
$H scale-setup 5 30 | tee $D/soak-scale.json
T=$(python3 -I -c 'import json,sys; print(json.load(open(sys.argv[1]))["projects"][0]["shells"][0])' $D/soak-scale.json)
nohup caffeinate -dimsu ./scripts/hw-test.sh soak 14400 300 test-results/soak4h.jsonl $T > $D/soak.out 2>&1 &
```
`caffeinate -dimsu` mantiene la pantalla encendida (`-d`, `-u`) y evita la suspensión (`-i`, y `-s` solo con corriente; `-m` para el disco). En la línea base el Mac se suspendió a las 2 h 45 min: las muestras siguientes no valen. Con `-dimsu`, la prueba corrió completa el 28 de noviembre de 2026.
Esperar con llamadas de hasta 10 min (unas 25) y revisar el avance en cada una:
```sh
sleep 590; wc -l < test-results/soak4h.jsonl; cat /tmp/hw-test-$USER/soak.out; $H status
```
Al terminar (`soak.out` dice `fin`):
```sh
$H cli agents | tail -3; $H log 2000 | grep -E 'ERROR|WARN' | sort | uniq -c | head
grep -c '"error"' test-results/soak4h.jsonl
```
Analizar `soak4h.jsonl` (49 muestras) como en E10.1, con
`Δneto = Δfootprint − Δgrid_cells_total × 31 B` desde la muestra 3 (el scrollback del shell
del throughput sigue llenándose hasta la muestra ~8; desde ahí `grid_cells_total` no cambia).
Si `screens_asleep` pasa a `true`, la pantalla se apagó: anotar desde qué muestra y no
contar las siguientes. `window_focused` no sirve aquí (queda en `false`; ver E5.4).
PASS: `Δneto <= 10 MB`; las últimas 12 muestras (1 h) crecen `<= 3 MB`; Δ`fds == 0` (±2); `threads` y `idle_wakeups_per_s` estables; `zombies == 0`; 0 líneas con `"error"`; `agents == 10` al final; sin ERROR en el log.

```sh
$H stop
```

## Bloque I: Escala

Escenario de referencia ([PLAN_1.0.md](PLAN_1.0.md) §3): 10 proyectos, 40
panes y 20 agentes, 10 de ellos escribiendo 30 líneas/s. Varias pruebas abren
decenas de procesos: al terminar cada una, `stop`.

### E11.1 Reposo con 40 panes de shell
```sh
$H start; sleep 2; $H raise
for n in $(seq 1 10); do
  [ $n -gt 1 ] && { $H cli key cmd+n; sleep 0.5; }
  $H cli key cmd+d; sleep 0.4; $H cli key cmd+t; sleep 0.4; $H cli key cmd+d; sleep 0.4
done
sleep 5; $H cli stats | grep -E '"panes_(model|spawned)"'
for i in 1 2 3; do $H metrics 10; done
$H tree-mem
$H latency $($H first-pane) 200 30          # latencia sin carga (referencia)
```
PASS: `panes_spawned == 40` y, en la mediana: `frames == 0`, `cpu_pct <= 0.5`, `idle_wakeups_per_s <= 2`, `threads <= 8` (igual que E1.1 ±1), `zombies == 0`. Reportar de `tree-mem` los MB por `zsh` (no debe haber `login`), y de `latency` el p50/p95/máx.

### E11.2 Memoria con el scrollback lleno en 40 panes
Continuar desde E11.1:
```sh
$H metrics 3                                 # F0
for P in $($H cli panes --json | python3 -I -c 'import json,sys; print(" ".join(str(p["pane"]) for p in json.load(sys.stdin)["panes"]))'); do
  $H run $P 'seq 1 6000'
done
sleep 10; $H metrics 3                       # F1
```
Esperado = Δ`grid_cells_total` × 24 B.
PASS: Δfootprint (F1 − F0) `<= 1.3 ×` esperado. OBS si supera `1.15 ×`. Reportar los MB por pane con el scrollback lleno.

### E11.3 Arranque con una sesión de 40 panes
```sh
$H stop; $H start --keep-session; sleep 2
$H cli stats | grep -E '"panes_(model|spawned)"'; $H metrics 3
$H stop
```
PASS: primer frame `<= 150 ms`, "listo en" `<= 600 ms`, `panes_model == 40` y `panes_spawned` igual a los panes visibles (1 o 2).

### E11.4 Veinte agentes, diez escribiendo
```sh
$H start; sleep 2; $H raise; D=/tmp/hw-test-$USER
$H scale-setup 10 30 | tee $D/scale.json
S=$(python3 -I -c 'import json,sys; print(json.load(open(sys.argv[1]))["projects"][0]["streaming"])' $D/scale.json)
$H cli focus --pane $S; sleep 60; $H raise   # un agente escribiendo a la vista; los scrollbacks se llenan
for i in 1 2 3; do $H metrics 10; done
$H cli agents | tail -3; $H tree-mem
```
PASS (mediana): `agents == 20`, `cpu_pct <= 10`, `threads <= 8`, `avg_frame_build_us <= 4000`, `max_frame_build_us <= 8000` y `reactor_agent_checks <= 1000` en 10 s (≤ 5 por segundo y por agente). Reportar también `max_reactor_turn_us`, `max_agent_check_us`, `max_term_lock_wait_us`, `fps` y `footprint`.

### E11.5 Latencia de entrada bajo carga
Continuar desde E11.4. `L` y `V` son los dos shells del primer tab del proyecto
1 (se ven juntos); `O` es un shell oculto del proyecto 2.
```sh
J='import json,sys; d=json.load(open(sys.argv[1]))["projects"]'
L=$(python3 -I -c "$J; print(d[0]['shells'][0])" $D/scale.json)
V=$(python3 -I -c "$J; print(d[0]['shells'][1])" $D/scale.json)
O=$(python3 -I -c "$J; print(d[1]['shells'][0])" $D/scale.json)
$H throughput $O 100 > /dev/null              # genera big-100.txt
# a) carga del escenario + un agente escribiendo a la vista, en V
$H run $V "HEAVYWEIGHT_AGENT=claude python3 -I $PWD/scripts/fake_agent.py --cycle working:3600 --stream 30"
$H raise; $H latency $L 200 30
# b) además, un `cat` de 100 MB en bucle en un pane oculto
$H run $O "for i in 1 2 3 4 5 6; do cat $D/big-100.txt; done"; sleep 0.5
$H raise; $H latency $L 200 30
$H cli send --pane $O $'\x03'
# c) sin meta: el `cat` en el pane visible de al lado (V)
$H cli send --pane $V $'\x03'; sleep 1
$H run $V "for i in 1 2 3 4 5 6; do cat $D/big-100.txt; done"; sleep 0.5
$H raise; $H latency $L 200 30
$H cli send --pane $V $'\x03'; $H stop
```
PASS en (a) y (b): `samples >= 190`, `p95_ms <= 20` y `max_ms <= 50`. En (c) solo reportar (OBS si `p95_ms > 20`).

### E11.6 Costo real por pane sin `login`
Verifica la decisión D1 del plan con la config por defecto (`shell = ""`): cada
pane lanza el shell directo como shell de login (`argv[0] = "-zsh"`).
```sh
$H start; sleep 2; $H raise
for i in $(seq 1 19); do $H cli key cmd+t; sleep 0.3; done; sleep 5
ps -A -o pid=,ppid=,command= | awk -v p=$($H pid) '$2==p'
$H tree-mem; $H metrics 3; $H stop
```
PASS: ningún proceso `login` en `tree-mem`, y por pane solo el shell: los 20
hijos directos de la instancia son `-zsh` (o el shell del usuario con `-`
delante). Reportar los MB por pane (solo `zsh`) y compararlos con la línea base
anterior (`login` ~2,6 MB + `zsh`).

### E11.7 Límite (sin meta)
Para documentar dónde empieza a degradarse. Abre ~100 shells (~1 GB entre todos):
cerrar en cuanto termine.
```sh
$H start; sleep 2; $H raise
for i in $(seq 1 99); do $H cli key cmd+t; sleep 0.15; done; sleep 8
$H metrics 10; $H latency $($H first-pane) 100 30
$H throughput $($H first-pane) 30 > /dev/null    # genera big-30.txt
# Sustitución directa (no una variable): zsh no separa en palabras `$VAR` sin comillas.
for P in $($H cli panes --json | python3 -I -c 'import json,sys; print(" ".join(str(p["pane"]) for p in json.load(sys.stdin)["panes"][1:21]))'); do
  $H run $P "for i in 1 2 3; do cat /tmp/hw-test-$USER/big-30.txt; done"
done
sleep 1; $H raise; $H latency $($H first-pane) 100 30; $H metrics 10
sleep 20; $H metrics 10; $H cli ping; $H log 400 | grep -E 'ERROR|WARN' | sort | uniq -c | head
$H stop
```
PASS: no crashea, responde al ping y, al terminar la carga, vuelve a `cpu_pct <= 0.5`. Reportar `footprint`, `threads`, `fds`, la latencia con 100 panes en reposo y con 20 `cat` simultáneos, y `max_reactor_turn_us`.

## Bloque J: Tareas

Prueba la lista de tareas, el modal de nueva tarea, el lanzamiento con o sin
worktree, la creación del PR, la terminación, el historial, la vista global,
la navegación atrás/adelante y la persistencia. Las pantallas y teclas son las
de la sección «Tareas» del README.

**Seguridad de este bloque.** Ninguna prueba debe arrancar Claude Code: con la
configuración por defecto, `l` ejecutaría `claude` de verdad. Por eso todas usan
`agent = "ninguno"`, que deja una terminal de shell (la barra muestra
`Agente no soportado: ninguno`). Los repos de prueba y su remoto están en
`/tmp/hw-test-$USER`; ningún paso usa la red ni GitHub.

### J0 Preparación común
Se hace antes de J1, J3, J5, J6, J7, J8, J9, J10, J11, J12, J14, J15, J16 y J17 (instancia limpia).
J2 continúa sobre la instancia de J1, J4 sobre la de J3 y J13 sobre la de J12.
`start` borra `/tmp/hw-test-$USER`, así que la configuración va en
`test-results/input/` y los repos se crean después de arrancar.
```sh
H=./scripts/hw-test.sh; D=/tmp/hw-test-$USER
$H stop
mkdir -p test-results/input
cat > test-results/input/j-config.toml <<EOF
notify_sound = false
notify_bounce = false
confirm_quit = false
scrollback = 5000

[tasks]
agent = "ninguno"
worktrees_dir = "$D/wt"
EOF
$H start --config test-results/input/j-config.toml; sleep 2; $H raise
mkdir -p $D/fx
git init -q -b main $D/fx/proj
git -C $D/fx/proj -c user.name=qa -c user.email=qa@example.invalid commit -q --allow-empty -m init
git init -q --bare $D/fx/origin.git
git -C $D/fx/proj remote add origin $D/fx/origin.git
git -C $D/fx/proj push -q -u origin main
git init -q -b main $D/fx/otro
git -C $D/fx/otro -c user.name=qa -c user.email=qa@example.invalid commit -q --allow-empty -m init
git init -q --bare $D/fx/otro-origin.git
git -C $D/fx/otro remote add origin $D/fx/otro-origin.git
git -C $D/fx/otro push -q -u origin main
$H cli open $D/fx/proj; sleep 1
```
`start` abre este repositorio como proyecto 1: `proj` es el 2 y, si se abre,
`otro` es el 3. Ninguna prueba crea ni lanza tareas en el proyecto 1.

### J1 Reposo con la lista de tareas y el modal abiertos
Siembra 20 tareas pendientes (sin worktree ni procesos) y mide la lista y el modal
de nueva tarea.
```sh
$H cli key cmd+l; sleep 0.5
for i in $(seq 1 20); do $H cli key n; $H cli type "Tarea $i"; $H cli key enter; sleep 0.3; done
sleep 0.5
for i in 1 2 3; do $H metrics 10; done                      # lista con 20 pendientes
$H cli key n; sleep 0.5                                     # modal abierto
for i in 1 2 3; do $H metrics 10; done
$H cli key escape; sleep 0.5; $H metrics 10                 # al cerrarlo
```
PASS (mediana), en la lista y con el modal: `frames == 0`, `cpu_pct <= 0.5`,
`idle_wakeups_per_s <= 2`, `threads <= 8`, `zombies == 0`, `occluded == false`.

### J2 Crear y borrar tareas pendientes
Prueba la validación del título, Cancelar, una descripción de varias líneas y el
borrado (la edición se prueba en R2). Continúa sobre la instancia de J1
(la lista debe estar abierta; si no, `cmd+l`).
```sh
$H cli key n; $H cli key enter; sleep 0.5                   # sin título: no crea y avisa
$H cli key escape
$H cli key n; $H cli type "Refactor de auth"; $H cli key tab
$H cli type "primera línea"; $H cli key shift+enter; $H cli type "segunda línea"
$H cli key tab; $H cli key space; $H cli key space          # «Crear worktree»: apagado y encendido
$H cli key tab; $H cli key space; $H cli key space          # «Lanzar ahora»: encendido y apagado
$H cli key tab; $H cli key enter                            # Crear
$H cli key n; $H cli type "Para cancelar"; $H cli key escape
sleep 3                                                     # guardado con debounce de 2 s
python3 -I -c 'import json,sys; d=json.load(open(sys.argv[1])); t=[x for p in d["projects"] for x in p["tasks"]]; print(len(t), [(x["title"], x["status"], x["description"]) for x in t if "auth" in x["title"]], [x["title"] for x in t if "cancelar" in x["title"]])' $D/cfg/heavyweight/tasks.json
$H cli key backspace; sleep 0.3; $H cli key backspace; sleep 3    # ⌫ ⌫ borra la seleccionada («Refactor de auth»)
$H cli key d; sleep 0.3; $H cli key d; sleep 3              # d d borra otra (pide repetir)
sleep 3
python3 -I -c 'import json,sys; d=json.load(open(sys.argv[1])); print(len([x for p in d["projects"] for x in p["tasks"]]))' $D/cfg/heavyweight/tasks.json
```
PASS: tras crear «Refactor de auth» y «Para cancelar» y cancelar esta última,
`tasks.json` tiene 21 tareas; «Refactor de auth» es `pending` con la descripción
`primera línea\nsegunda línea` y ninguna se llama «Para cancelar». Tras ⌫⌫ y dd
quedan 19. El primer intento con el título vacío muestra el aviso «La tarea
necesita un título» y no crea nada (`snapshot` si hace falta verlo).

### J3 Lanzar una tarea sobre el repo de prueba
Partir de J0. `origin` es el repo bare local: el fetch funciona sin red.
```sh
$H cli key cmd+l; sleep 0.5
$H cli key n; $H cli type "Arreglar login"; $H cli key enter; sleep 0.5
$H cli key l; sleep 2; $H snapshot j3-lanzada; sleep 6      # aviso «Agente no soportado: ninguno»
git -C $D/fx/proj worktree list                             # $D/wt/proj/arreglar-login con [hw/arreglar-login]
git -C $D/fx/proj for-each-ref --format='%(refname:short) [%(upstream:short)]' refs/heads/hw/   # sin upstream
$H cli panes --json | python3 -I -c 'import json,sys; print([(p["pane"], p["cwd"], p["focused"]) for p in json.load(sys.stdin)["panes"]])'
```
Sin red: el fetch falla y avisa, pero el lanzamiento sigue.
```sh
git -C $D/fx/proj remote set-url origin $D/fx/no-existe.git
$H cli key cmd+l; sleep 0.5                                 # volver a la lista (si ya está, omitir; mirar snapshot)
$H cli key n; $H cli type "Sin red"; $H cli key enter; sleep 0.5
$H cli key l; sleep 2; $H snapshot j3-sin-red; sleep 4
$H log 200 | grep "aviso: Sin conexión"
git -C $D/fx/proj remote set-url origin $D/fx/origin.git
git -C $D/fx/proj worktree list
```
PASS: la rama es `hw/<título>` (`hw/arreglar-login`, `hw/sin-red`), creada con
`--no-track` (sin upstream); el worktree está en `$D/wt/proj/<nombre>`; la vista
cambia a la tarea (con `← Tareas`) porque se lanzó desde la lista; la pestaña
principal tiene como cwd el worktree; sin red se registra en el log el aviso
«Sin conexión: se usa la última copia de la rama base» (con `agent = "ninguno"` el
aviso «Agente no soportado: ninguno» lo tapa en pantalla, por eso se verifica en el
log) y `sin-red` se crea igual. Con `agent = "ninguno"` no aparece ningún proceso
`claude`.

### J4 Crear el PR con un remoto que no es GitHub
Continúa sobre la instancia de J3. El remoto es un repo bare local: no se llama a
`gh`, y el PR no puede crearse, así que la app sube la rama y avisa.
```sh
WT=$D/wt/proj/arreglar-login
echo sucio > $WT/sucio.txt
$H cli key cmd+l; sleep 0.5                                 # lista; seleccionar «Arreglar login» con j/k (mirar snapshot)
$H cli key r; sleep 1; $H snapshot j4-sucio                 # «Hay cambios sin commitear…»
git -C $D/fx/origin.git branch --list 'hw/*'                # vacío: no se subió nada
rm $WT/sucio.txt
echo fix > $WT/login.txt
git -C $WT add login.txt
git -C $WT -c user.name=qa -c user.email=qa@example.invalid commit -q -m "Arreglar login"
$H cli key r; sleep 4; $H snapshot j4-subida                # «Rama hw/arreglar-login subida; crea el PR en tu servidor»
$H log 200 | grep "aviso: Rama hw/arreglar-login subida"
git -C $D/fx/origin.git branch --list 'hw/*'                # hw/arreglar-login
$H cli key o; sleep 0.5; $H snapshot j4-sin-pr              # «La tarea no tiene PR»
```
Después, con «Sin red» seleccionada (sin commits nuevos): `$H cli key r` y
`sleep 2`.
PASS: con cambios sin commitear no se sube nada y el aviso es «Hay cambios sin
commitear: pide al agente que los commitee»; con el commit, la rama llega al bare
(`hw/arreglar-login`), el aviso de subida se verifica en el log (puede haber
expirado en la captura) y la tarea sigue «activa» (no pasa a «con PR»); `o` avisa
«La tarea no tiene PR»; la tarea sin commits nuevos avisa «La rama no tiene commits
nuevos respecto de origin/main» y no crea `hw/sin-red` en el remoto.

### J5 Terminar, descartar y limpieza
Partir de J0. Se lanzan tres tareas: «Cierre limpio», «Con cambios» y
«Carpeta borrada». La fila seleccionada cambia al lanzar (las activas van antes que
las pendientes): comprobar la selección con `snapshot` antes de cada `c` o `x`.
```sh
$H cli key cmd+l; sleep 0.5
FDS0=$($H metrics 3 | python3 -I -c 'import json,sys; print(json.load(sys.stdin)["fds"])')
for T in "Cierre limpio" "Con cambios" "Carpeta borrada"; do
  $H cli key n; $H cli type "$T"; $H cli key enter; sleep 0.5
  $H cli key l; sleep 8
  $H cli key cmd+l; sleep 0.5
done
# A: limpia. Terminar en dos pasos: el primero avisa, el segundo termina.
$H cli key c; sleep 0.3; $H cli key c; sleep 3              # «Tarea terminada: Cierre limpio»
git -C $D/fx/proj worktree list                             # no aparece cierre-limpio
git -C $D/fx/proj branch --list 'hw/*'                      # hw/cierre-limpio sigue
# B: con cambios sin commitear. «c» avisa y no toca nada; «x» descarta.
echo sucio > $D/wt/proj/con-cambios/sucio.txt
$H cli key c; sleep 0.3; $H cli key c; sleep 2              # «El worktree tiene cambios sin commitear: haz commit antes de terminar, o descarta la tarea con x»
test -d $D/wt/proj/con-cambios && echo "intacto"
$H cli key x; sleep 0.3; $H cli key x; sleep 3              # «Tarea descartada: Con cambios»
test ! -d $D/wt/proj/con-cambios && echo "quitado"
git -C $D/fx/proj branch --list 'hw/*'                      # hw/con-cambios sigue
# C: carpeta borrada a mano: «c» hace prune y termina igual.
rm -rf $D/wt/proj/carpeta-borrada
$H cli key c; sleep 0.3; $H cli key c; sleep 3              # «Tarea terminada: Carpeta borrada»
$H log 300 | grep "git worktree prune"                      # «git worktree prune terminado» solo si remove falló (git antiguo); con git reciente puede no salir
git -C $D/fx/proj worktree list                             # no aparece carpeta-borrada
$H metrics 5                                                # children, zombies y fds
$H cli stats | python3 -I -c 'import json,sys; print("panes_spawned", json.load(sys.stdin)["panes_spawned"])'
python3 -I -c 'import json,sys; d=json.load(open(sys.argv[1])); print([(x["title"], x["status"]) for p in d["projects"] for x in p["tasks"]])' $D/cfg/heavyweight/tasks.json
```
Nota: el `sleep` tras cada terminación da margen al proceso de `git`; si la fila
seleccionada no es la esperada, parar y revisar con `snapshot`.

PASS: «Cierre limpio» sale de `worktree list` y queda `closed`; dos `c` sobre
«Con cambios» avisan y dejan el worktree intacto, y `x` lo quita; las tres ramas
`hw/*` siguen existiendo (Heavyweight no borra ramas); «Carpeta borrada» se
termina igual y sale de `worktree list`, ya sea porque `git worktree remove` la
quita directamente (git reciente) o por el `git worktree prune` que la app lanza
cuando `remove` responde «is not a working tree» (entonces el log tiene
`git worktree prune terminado`). `zombies == 0`, `children` no supera
`panes_spawned` (solo quedan las terminales vivas) y `fds` vuelve a `$FDS0` ±2.
Si `git worktree remove` falla con otro mensaje ante la carpeta borrada y la
tarea no se termina, es un hallazgo.

### J6 Persistencia: reinicio y tasks.json ilegible
Partir de J0 y lanzar «Persistente», que queda en su vista de tarea.
```sh
$H cli key cmd+l; sleep 0.5
$H cli key n; $H cli type "Persistente"; $H cli key enter; sleep 0.5
$H cli key l; sleep 8
sleep 3                                                     # guardado (debounce de 2 s)
$H stop
# --open "" arranca sin carpeta: abrir una carpeta activaría su proyecto y la vista Principal.
$H start --keep-session --open "" --config test-results/input/j-config.toml; sleep 2; $H raise
$H snapshot j6-reinicio                                     # vista de la tarea, con «← Tareas»
$H cli panes --json | python3 -I -c 'import json,sys; print([(p["pane"], p["cwd"]) for p in json.load(sys.stdin)["panes"]])'
python3 -I -c 'import json,sys; d=json.load(open(sys.argv[1])); print([(x["title"], x["status"], x["branch"]) for p in d["projects"] for x in p["tasks"]])' $D/cfg/heavyweight/tasks.json
$H stop
echo '{basura' > $D/cfg/heavyweight/tasks.json
$H start --keep-session --open "" --config test-results/input/j-config.toml; sleep 2
ls $D/cfg/heavyweight/ | grep tasks                         # tasks.json.bad
$H cli ping
$H snapshot j6-tasks-ilegible                               # si no es la lista, cmd+l; lista vacía: «Sin tareas. Pulsa n para crear una.»
```
PASS: tras el reinicio, la vista vuelve a la tarea, la pestaña principal tiene
como cwd `$D/wt/proj/persistente` (sin procesos: se restauran el layout y el cwd) y
`tasks.json` conserva «Persistente» como `active` con `hw/persistente`. Con
`tasks.json` ilegible, la app arranca y responde al ping, el archivo pasa a
`tasks.json.bad` y la lista queda sin tareas.

### J7 Comandos git colgados no bloquean la UI
Partir de J0. Un `origin` que acepta la conexión `git://` y nunca responde deja el
`git fetch` esperando hasta su tiempo límite (60 s). El servidor de prueba (un
proceso de Python que lanza la propia prueba, en el puerto 9419) termina solo.
```sh
python3 -I -c 'import socket,time
s=socket.socket(); s.setsockopt(socket.SOL_SOCKET, socket.SO_REUSEADDR, 1)
s.bind(("127.0.0.1", 9419)); s.listen(8)
c=[]; end=time.time()+150
while True:
    rem=end-time.time()
    if rem<=0: break
    s.settimeout(rem)
    try: c.append(s.accept()[0])
    except socket.timeout: break' &
git -C $D/fx/proj remote set-url origin git://127.0.0.1:9419/proj.git
$H cli key cmd+l; sleep 0.5
$H cli key n; $H cli type "Remoto colgado"; $H cli key enter; sleep 0.5
$H cli key l                                                # arranca: el fetch se queda esperando
python3 -I - <<'PY'
import os, socket, time
path = f"/tmp/hw-test-{os.environ['USER']}/gt.sock"
lat = []
for _ in range(55):
    t = time.time(); s = socket.socket(socket.AF_UNIX); s.connect(path)
    s.sendall(b'{"cmd":"ping"}\n'); s.recv(100); s.close()
    lat.append((time.time() - t) * 1000); time.sleep(1)
lat.sort(); print("ping ms: mediana %.1f  p95 %.1f  max %.1f" % (lat[27], lat[51], lat[-1]))
PY
sleep 15                                                    # el fetch agotó sus 60 s
$H log 300 | grep "aviso: Sin conexión"
git -C $D/fx/proj worktree list                             # $D/wt/proj/remoto-colgado
pgrep -fl "git.*9419"                                       # ningún git colgado
$H metrics 3
git -C $D/fx/proj remote set-url origin $D/fx/origin.git    # el servidor de prueba termina solo a los 150 s
```
PASS: el ping sigue respondiendo durante la espera, con p95 `<= 50 ms`; hacia los
60 s aparece «Sin conexión: se usa la última copia de la rama base» y el worktree
`remoto-colgado` se crea igual; no queda ningún `git` (`pgrep` vacío),
`zombies == 0`, y `children` vuelve a contar solo las terminales vivas.

### J8 Cinco ciclos de lanzar y terminar
Partir de J0. Repite 5 veces el ciclo completo de crear, lanzar y terminar una tarea
para verificar que no queden worktrees, procesos `git`, zombis ni fugas de FDs.
```sh
$H cli key cmd+l; sleep 0.5
M0=$($H metrics 3)
FDS0=$(echo "$M0" | python3 -I -c 'import json,sys; print(json.load(sys.stdin)["fds"])')
CH0=$(echo "$M0" | python3 -I -c 'import json,sys; print(json.load(sys.stdin)["children"])')
echo "base fds=$FDS0 children=$CH0"
for i in $(seq 1 5); do
  $H cli key n; $H cli type "Ciclo $i"; $H cli key enter; sleep 0.5
  $H cli key l; sleep 8                                     # lanza y entra a la tarea
  $H cli key cmd+l; sleep 0.5                               # vuelve a la lista (la tarea sigue seleccionada)
  $H cli key c; sleep 0.3; $H cli key c; sleep 3            # confirma y espera a git
done
git -C $D/fx/proj worktree list                             # sin ciclo-1..ciclo-5
pgrep -fl git | grep -F "$D" || true                        # ningún git vivo del repo de prueba
$H metrics 10                                               # reposo y recursos finales
$H cli stats | python3 -I -c 'import json,sys; print("panes_spawned", json.load(sys.stdin)["panes_spawned"])'
```
PASS: `git worktree list` no incluye ninguno de los 5 worktrees (`ciclo-1`..`ciclo-5`),
`pgrep -fl git | grep -F "$D"` sale vacío, `zombies == 0`, `children` coincide con
`$CH0` / `panes_spawned` (solo las terminales vivas), `fds` vuelve a `$FDS0` ±2 y
`$H metrics 10` en reposo cumple `frames == 0`, `cpu_pct <= 0.5` e
`idle_wakeups_per_s <= 2`.

### J9 «+» oculto en la tarea pendiente
Partir de J0. Comprueba que en una tarea pendiente no se muestra ni se permite
abrir terminales con «+» o `⌘T`, y que en una tarea lanzada sí aparece el «+».
```sh
$H cli key cmd+l; sleep 0.5
$H cli key n; $H cli type "Pendiente"; $H cli key enter; sleep 0.5
$H cli key enter; sleep 0.5                                 # entra a la tarea pendiente
$H snapshot j9-pendiente-sin-mas                            # barra con «← Tareas | Pendiente», sin «+»
$H cli key cmd+t; sleep 0.5
$H log 50 | grep "aviso: Lanza la tarea para abrir terminales"
$H cli key "cmd+j f"; sleep 0.5; $H snapshot j9-pendiente-hints
$H cli key "escape escape"; sleep 0.5
$H cli key l; sleep 8                                       # lanza desde la vista de detalle
$H snapshot j9-lanzada-con-mas                              # tab abierto y «+» en la barra
```
PASS: `j9-pendiente-sin-mas` muestra la barra sin «+»; `⌘T` deja en el log
«aviso: Lanza la tarea para abrir terminales»; `j9-pendiente-hints` (hints de
`⌘J`) no incluye ningún «+»; tras lanzar con `l`, `j9-lanzada-con-mas` sí
muestra el botón «+» en la barra.

### J10 Tarea lanzada sin tabs
Partir de J0. Lanza una tarea, cierra su único tab y comprueba las acciones y el
reposo de esa pantalla.
```sh
$H cli key cmd+l; sleep 0.5
$H cli key n; $H cli type "Sin tabs"; $H cli key enter; sleep 0.5
$H cli key l; sleep 8
$H cli key cmd+w; sleep 0.5                                 # cierra el único tab (shell sin agente)
$H snapshot j10-sin-tabs                                    # botones «Iniciar agente» y «Nueva terminal»
$H metrics 10                                               # reposo en la pantalla sin tabs
N0=$($H log 500 | wc -l | tr -d ' ')
$H cli key l; sleep 0.5                                     # no hace nada: sin aviso ni tab
$H log 500 | tail -n +$((N0 + 1)) | grep "aviso:" || true
$H cli panes --json | python3 -I -c 'import json,sys; print([p for p in json.load(sys.stdin)["panes"] if p.get("task")=="Sin tabs"])'
$H cli key a; sleep 1                                       # abre tab en el worktree y avisa
$H log 50 | grep "aviso: Agente no soportado: ninguno"
$H cli panes --json | python3 -I -c 'import json,sys; print([(p["pane"], p["cwd"], p.get("task")) for p in json.load(sys.stdin)["panes"]])'
$H cli key cmd+w; sleep 0.5
$H cli key cmd+t; sleep 1                                   # abre terminal en el worktree
$H cli panes --json | python3 -I -c 'import json,sys; print([(p["pane"], p["cwd"], p.get("task")) for p in json.load(sys.stdin)["panes"]])'
```
PASS: `j10-sin-tabs` muestra los botones «Iniciar agente» y «Nueva terminal»
y `$H metrics 10` da `frames == 0`; `l` no agrega ningún `aviso:` al log ni abre
tabs; `a` abre un tab con `cwd` en `$D/wt/proj/sin-tabs` y registra
«aviso: Agente no soportado: ninguno»; tras cerrar con `cmd+w`, `cmd+t` abre una
terminal con `cwd` en `$D/wt/proj/sin-tabs`.

### J11 Worktree faltante: detección, relanzado y error
Partir de J0. Comprueba la detección cuando falta la carpeta del worktree, la
recreación con `l` sobre la misma rama y el aviso si la rama ya no existe.
```sh
$H cli key cmd+l; sleep 0.5
$H cli key n; $H cli type "Faltante"; $H cli key enter; sleep 0.5
$H cli key l; sleep 8
$H cli key cmd+w; sleep 0.5                                 # deja la tarea sin tabs
$H cli key cmd+l; sleep 0.5
rm -rf $D/wt/proj/faltante
$H cli key p; sleep 0.3; $H cli key cmd+l; sleep 0.5        # salir y volver actualiza worktrees faltantes
$H snapshot j11-sin-worktree                                # la fila dice «falta el worktree»
$H metrics 10                                               # reposo con la lista abierta
$H cli key l; sleep 4                                       # recrea worktree en la misma ruta y rama, y abre terminal
git -C $D/fx/proj worktree list                             # $D/wt/proj/faltante con [hw/faltante]
git -C $D/fx/proj branch --list 'hw/*'                      # sin ramas nuevas
$H cli panes --json | python3 -I -c 'import json,sys; print([(p["pane"], p["cwd"], p.get("task")) for p in json.load(sys.stdin)["panes"]])'
$H cli key cmd+l; sleep 0.5; $H snapshot j11-recreado       # deja de decir «falta el worktree»
# Caso de error: worktree y rama borrados del repo antes de relanzar.
$H cli key n; $H cli type "Sin rama"; $H cli key enter; sleep 0.5
$H cli key l; sleep 8
$H cli key cmd+l; sleep 0.5
$H cli key p; sleep 0.3
rm -rf $D/wt/proj/sin-rama
git -C $D/fx/proj worktree prune
git -C $D/fx/proj branch -D hw/sin-rama
$H cli key cmd+l; sleep 0.5                                 # «Sin rama» sigue seleccionada
$H cli key l; sleep 3
$H log 100 | grep "aviso: No se pudo recrear el worktree:"
$H snapshot j11-error-recrear                               # sigue «falta el worktree»
```
PASS: tras `rm -rf`, salir con `p` y volver con `cmd+l`, `j11-sin-worktree`
muestra «falta el worktree» en la fila y el reposo en la lista da `frames == 0` e
`idle_wakeups_per_s <= 2`. Con `l`, `worktree list` muestra `$D/wt/proj/faltante`
con `[hw/faltante]`, `git branch --list 'hw/*'` no tiene ramas nuevas, se abre la
terminal principal en `$D/wt/proj/faltante` y `j11-recreado` ya no dice
«falta el worktree». En el caso de error, el log registra
«aviso: No se pudo recrear el worktree: …» y `j11-error-recrear` mantiene
«falta el worktree».

### J12 Terminar con el agente activo
Partir de J0. Comprueba los avisos de confirmación al pulsar `c` o `x` según el
estado del agente en la pestaña principal, cancelando con otra tecla sin confirmar
el segundo `c`/`x`.
```sh
$H cli key cmd+l; sleep 0.5
$H cli key n; $H cli type "Agente activo"; $H cli key enter; sleep 0.5
$H cli key l; sleep 8
P=$($H cli panes --json | python3 -I -c 'import json,sys; print([p["pane"] for p in json.load(sys.stdin)["panes"] if p.get("task")=="Agente activo"][0])')
$H cli report --pane $P --state working --agent claude; sleep 0.5
$H cli key cmd+l; sleep 0.5                                 # vuelve a la lista con la tarea seleccionada
$H cli key c; sleep 0.5
$H log 50 | grep "aviso: El agente está trabajando: c otra vez para terminar «Agente activo» (quita el worktree y conserva la rama)"
$H cli key k; sleep 0.3                                     # cancela la confirmación
$H cli report --pane $P --state blocked --agent claude; sleep 0.5
$H cli key x; sleep 0.5
$H log 50 | grep "aviso: El agente necesita input: x otra vez para descartar «Agente activo» (quita el worktree y sus cambios)"
$H cli key k; sleep 0.3                                     # cancela la confirmación
$H cli report --pane $P --state idle --agent claude; sleep 0.5
$H cli key c; sleep 0.5
$H log 50 | grep "aviso: c otra vez para terminar «Agente activo» (quita el worktree y conserva la rama)"
$H cli key k; sleep 0.3                                     # cancela la confirmación; la tarea queda intacta para J13
```
PASS: en los tres estados el primer `c` o `x` registra en el log el texto exacto
esperado («El agente está trabajando: c otra vez…», «El agente necesita input: x
otra vez…» y «c otra vez…» sin prefijo en `idle`), y `k` cancela la confirmación
sin terminar ni descartar la tarea.

### J13 Panel lateral: agente en tarea y foco en la tarea
Continúa sobre la instancia de J12 (con el pane `$P` marcado como agente). El clic
en la fila de AGENTES llama a la misma función que `cli focus`
(`Session::focus_pane`).
```sh
$H snapshot j13-agente-panel                                # la fila de AGENTES muestra «Agente activo»
$H cli key p; sleep 0.5                                     # va a las terminales del proyecto
$H cli focus --pane $P; sleep 0.5                           # equivale al clic en la fila de AGENTES
$H snapshot j13-focus-tarea                                 # vista en la tarea: barra con «← Tareas» y «Agente activo»
$H cli panes --json | python3 -I -c 'import json,sys; print([(p["pane"], p["focused"], p.get("task")) for p in json.load(sys.stdin)["panes"]])'
```
PASS: `j13-agente-panel` muestra el título «Agente activo» en la fila de AGENTES;
tras ir a las terminales del proyecto (`p`) y ejecutar `cli focus --pane $P`,
`j13-focus-tarea` entra en la tarea (barra con «← Tareas» y «Agente activo») y
`$P` queda enfocado.

### J14 Tarea sin worktree
Partir de J0. Crea una tarea con «Crear worktree» apagado y «Lanzar ahora»
encendido, verifica que trabaja en la carpeta del proyecto sin tocar git, y
prueba el interruptor de preferencias.
```sh
$H cli key cmd+l; sleep 0.5
$H cli key n; $H cli type "Sin worktree"
$H cli key "tab tab space tab space tab enter"; sleep 2       # Crear worktree=off, Lanzar ahora=on, Crear
$H cli panes --json | python3 -I -c 'import json,sys; print([(p["pane"], p["cwd"], p.get("task")) for p in json.load(sys.stdin)["panes"]])'
git -C $D/fx/proj worktree list                             # solo $D/fx/proj
git -C $D/fx/proj branch --list                             # solo main (sin hw/*)
$H cli key cmd+l; sleep 0.5; $H snapshot j14-en-el-proyecto # la fila dice «en el proyecto»
$H cli key r; sleep 0.5; $H log 50 | grep "aviso: Sin worktree no hay rama propia"
$H cli key l; sleep 0.5; $H log 50 | grep "aviso: La tarea ya está lanzada"
$H cli key c; sleep 0.3; $H cli key c; sleep 2              # «Tarea terminada: Sin worktree»
$H log 50 | grep "aviso: Tarea terminada: Sin worktree"
git -C $D/fx/proj status --short                            # vacío
git -C $D/fx/proj worktree list
git -C $D/fx/proj branch --list
$H cli key 'cmd+,' cmd+down; sleep 0.5                       # sección Tareas: «Worktree en tareas nuevas»
$H cli key space; sleep 0.5; $H cli key escape; sleep 0.5
grep -A 4 '^\[tasks\]' $D/cfg/heavyweight/config.toml
$H cli key n; sleep 0.5; $H snapshot j14-modal-apagado      # «Crear worktree» nace apagado
$H cli key escape
```
PASS: `cli panes --json` muestra como `cwd` `/private/tmp/hw-test-$USER/fx/proj`;
`git worktree list` y `git branch --list` no cambian; `j14-en-el-proyecto`
muestra `en el proyecto`; `r` avisa «Sin worktree no hay rama propia: haz el
push y el PR desde su terminal»; `l` avisa «La tarea ya está lanzada»; `c` `c`
termina la tarea sin tocar el repo; `config.toml` conserva `[tasks]` (con
`agent = "ninguno"` y `worktrees_dir`) y agrega `worktree = false`;
`j14-modal-apagado` muestra «Crear worktree» apagado.

### J15 Terminar sin PR e historial
Partir de J0. Comprueba terminar sin PR, terminar una pendiente, rechazo con
cambios sin commitear y el historial (`h`).
```sh
$H cli key cmd+l; sleep 0.5
# 1) Lanzada con un commit y sin PR: c c la termina y conserva la rama.
$H cli key n; $H cli type "Con commit"; $H cli key enter; sleep 0.5
$H cli key l; sleep 8
echo ok > $D/wt/proj/con-commit/a.txt
git -C $D/wt/proj/con-commit add a.txt
git -C $D/wt/proj/con-commit -c user.name=qa -c user.email=qa@example.invalid commit -q -m "commit"
$H cli key cmd+l; sleep 0.5
$H cli key c; sleep 0.3; $H cli key c; sleep 3
git -C $D/fx/proj worktree list                             # sin con-commit
git -C $D/fx/proj branch --list 'hw/*'                      # hw/con-commit sigue
# 2) Pendiente: c c la termina sin git.
$H cli key n; $H cli type "Pendiente"; $H cli key enter; sleep 0.5
$H cli key c; sleep 0.3; $H cli key c; sleep 2
# 3) Con cambios sin commitear: c avisa y sigue abierta; x x descarta.
$H cli key n; $H cli type "Sucio"; $H cli key enter; sleep 0.5
$H cli key l; sleep 8
echo sucio > $D/wt/proj/sucio/sucio.txt
$H cli key cmd+l; sleep 0.5
$H cli key c; sleep 0.3; $H cli key c; sleep 2
$H log 50 | grep "aviso: El worktree tiene cambios sin commitear"
$H cli key x; sleep 0.3; $H cli key x; sleep 3
# Historial: orden más reciente → más antigua, acciones, ficha y borrado.
$H cli key h; sleep 0.5; $H snapshot j15-historial          # Sucio (descartada), Pendiente (terminada), Con commit (terminada)
$H cli key l; sleep 0.5; $H log 50 | grep "aviso: La tarea ya está terminada"
$H cli key enter; sleep 0.5; $H snapshot j15-ficha          # ficha de la tarea terminada
N0=$($H cli panes --json | python3 -I -c 'import json,sys; print(len(json.load(sys.stdin)["panes"]))')
$H cli key cmd+t; sleep 0.5
$H log 50 | grep "aviso: La tarea ya está terminada"
N1=$($H cli panes --json | python3 -I -c 'import json,sys; print(len(json.load(sys.stdin)["panes"]))')
echo "panes antes=$N0 despues=$N1"
$H cli key cmd+l; sleep 0.5; $H snapshot j15-vuelve-historial
$H cli key backspace; sleep 0.3; $H cli key backspace; sleep 3
python3 -I -c 'import json,sys; d=json.load(open(sys.argv[1])); print([(x["title"], x["status"], x.get("outcome"), bool(x.get("finished"))) for p in d["projects"] for x in p["tasks"]])' $D/cfg/heavyweight/tasks.json
```
PASS: «Con commit» termina con `c` `c` y conserva `hw/con-commit`; «Pendiente»
termina con `c` `c` sin tocar git; «Sucio» avisa ante `c` `c`, sigue abierta y
se descarta con `x` `x`; `j15-historial` las muestra de la más reciente a la
más antigua («Sucio» como `descartada`, «Pendiente» y «Con commit» como
`terminada`); `l` avisa «La tarea ya está terminada»; `↩` abre la ficha y
`cmd+t` no abre ninguna terminal (`panes` no cambia y registra el aviso);
`cmd+l` vuelve al historial (`j15-vuelve-historial`); `backspace` dos veces
borra la primera del historial y en `tasks.json` quedan 2 tareas `closed` con
`finished` numérico y `outcome` `"done"`.

### J16 Vista global
Partir de J0. Crea tareas en `proj` y `otro`, prueba la vista global
(`cmd+shift+l`) y mide el reposo.
```sh
$H cli key cmd+l; sleep 0.5
$H cli key n; $H cli type "En proj"; $H cli key enter; sleep 0.5
$H cli open $D/fx/otro; sleep 1
$H cli key cmd+l; sleep 0.5
$H cli key n; $H cli type "En otro"; $H cli key enter; sleep 0.5
$H cli key cmd+shift+l; sleep 0.5; $H snapshot j16-global
$H cli panes --json | python3 -I -c 'import json,sys; ps=json.load(sys.stdin)["panes"]; print([(p["pane"], p["focused"], p.get("visible")) for p in ps if p["focused"] or p.get("visible")])'
for i in 1 2 3; do $H metrics 10; done                      # reposo en vista global
$H cli key k; sleep 0.3                                     # seleccionar «En proj»
$H cli key l; sleep 6; $H snapshot j16-lanzada-global       # no cambia de vista
$H log 50 | grep "aviso: Agente no soportado: ninguno"
$H cli key j; sleep 0.3                                     # vuelve a «En otro»
$H cli key n; $H cli type "Nueva en otro"; $H cli key enter; sleep 3
python3 -I -c 'import json,sys; d=json.load(open(sys.argv[1])); print([(p["root"], [t["title"] for t in p["tasks"]]) for p in d["projects"]])' $D/cfg/heavyweight/tasks.json
$H cli key enter; sleep 0.5; $H snapshot j16-entra-otro     # entra a la tarea de otro
```
PASS: `j16-global` muestra ambos proyectos agrupados con el resumen; en la
vista global `cli panes --json` no tiene ningún pane `focused` ni `visible`; las
3 mediciones de reposo cumplen los umbrales de J1 (`frames == 0`,
`cpu_pct <= 0.5`, `idle_wakeups_per_s <= 2`, `threads <= 8`, `zombies == 0`,
`occluded == false`); lanzar desde la vista global no cambia de vista (con un
agente real avisa `Tarea lista: …`; con `agent = "ninguno"` el aviso es
`Agente no soportado: ninguno`); `n` sobre una tarea de `otro` guarda «Nueva en
otro» en el proyecto `otro` en `tasks.json`; `↩` entra a la tarea de `otro`.

### J17 Atrás y adelante
Partir de J0. Recorre historial de lugares (`cmd+left` / `cmd+right`) entre
lista, tarea, proyectos y vista global, y comprueba que los campos de texto no
navegan.
```sh
$H cli open $D/fx/otro; sleep 1
$H cli key cmd+alt+2; sleep 0.5; $H cli key cmd+l; sleep 0.5
$H cli key n; $H cli type "Navegar"; $H cli key enter; sleep 0.5
$H cli key l; sleep 6                                       # lista -> tarea «Navegar»
$H cli panes --json | python3 -I -c 'import json,sys; print([(p["pane"], p["focused"], p.get("task")) for p in json.load(sys.stdin)["panes"]])'
$H cli key cmd+left; sleep 0.5; $H snapshot j17-atras-lista # vuelve a la lista de proj
$H cli key cmd+right; sleep 0.5; $H snapshot j17-adelante-tarea
$H cli panes --json | python3 -I -c 'import json,sys; print([(p["pane"], p["focused"], p.get("task")) for p in json.load(sys.stdin)["panes"]])'
$H cli key cmd+alt+3; sleep 0.5                             # terminales de otro
$H cli key cmd+shift+l; sleep 0.5                           # vista global
$H cli key cmd+left; sleep 0.5                              # vuelve a terminales de otro
$H cli panes --json | python3 -I -c 'import json,sys; print([(p["pane"], p["focused"], p.get("task")) for p in json.load(sys.stdin)["panes"]])'
$H cli key cmd+left; sleep 0.5                              # vuelve a tarea «Navegar» en proj
$H cli panes --json | python3 -I -c 'import json,sys; print([(p["pane"], p["focused"], p.get("task")) for p in json.load(sys.stdin)["panes"]])'
$H cli key "cmd+right cmd+right"; sleep 0.5; $H snapshot j17-adelante-global
# Terminar la tarea borra sus lugares del historial.
$H cli key cmd+alt+2; sleep 0.5; $H cli key cmd+l; sleep 0.5
$H cli key c; sleep 0.3; $H cli key c; sleep 3              # termina «Navegar»
$H cli key cmd+left; sleep 0.5; $H snapshot j17-no-vuelve   # no vuelve a «Navegar»
# En el modal de nueva tarea, cmd+left mueve el cursor y no navega.
$H cli key cmd+l; sleep 0.5
$H cli key n; $H cli type "bc"; $H cli key cmd+left; $H cli type "a"; $H cli key enter; sleep 3
python3 -I -c 'import json,sys; d=json.load(open(sys.argv[1])); print([t["title"] for p in d["projects"] for t in p["tasks"] if t["status"]=="pending"])' $D/cfg/heavyweight/tasks.json
$H stop
```
PASS: `cmd+left` y `cmd+right` recorren lista ↔ tarea ↔ terminales de `otro` ↔
vista global (con `cli panes --json` enfocando el pane correspondiente en cada
salto); tras terminar «Navegar», `cmd+left` no vuelve a ella; en el modal de
nueva tarea, `cmd+left` mueve el cursor al inicio sin navegar y la tarea se crea
con el título `abc`.

Los worktrees y ramas `hw/*` del bloque se crean únicamente bajo
`/tmp/hw-test-$USER` (`$D/wt` y `$D/fx/proj`), que `$H start` limpia al iniciar
la siguiente prueba.

## Bloque K: Visor de cambios

Prueba el visor de diffs integrado (`v` / `⌘⇧V`), el reposo, el contenido por
tipo de cambio, la navegación y salidas, la actualización manual y por agente,
las marcas de visto, los comentarios, el envío según el estado del agente, los
repositorios grandes y el uso de recursos. Usa siempre la instancia aislada
`./scripts/hw-test.sh` y repositorios temporales en `/tmp/hw-test-$USER` con
`agent = "ninguno"` (ninguna prueba arranca Claude Code real).

### K0 Preparación
Crea un repositorio temporal con `origin` local, lanza una tarea con worktree
como en J3 y prepara en el worktree todos los tipos de cambio: un archivo
modificado y commiteado, otro modificado sin commitear, uno nuevo sin
seguimiento, uno borrado, un renombre con espacios, un binario y los archivos
`[id].tsx` e `i.tsx`. Abre el visor al final sin tomar capturas todavía (una
captura sube la memoria antes de K1). Conviene tener el equipo conectado a la
corriente antes de empezar: una suspensión a mitad del bloque invalida K1, K8 y
K9.
```sh
H=./scripts/hw-test.sh; D=/tmp/hw-test-$USER
$H stop
mkdir -p test-results/input
cat > test-results/input/k-config.toml <<EOF
notify_sound = false
notify_bounce = false
confirm_quit = false
scrollback = 5000

[tasks]
agent = "ninguno"
worktrees_dir = "$D/wt"
EOF
$H start --config test-results/input/k-config.toml; sleep 2; $H raise
mkdir -p $D/fx
git init -q -b main $D/fx/proj
printf 'linea 1\nlinea 2\n' > $D/fx/proj/commiteado.txt
printf 'original\n' > $D/fx/proj/sin-commit.txt
printf 'para borrar\n' > $D/fx/proj/borrado.txt
printf 'uno\ndos\ntres\ncuatro\ncinco\n' > "$D/fx/proj/con espacios.txt"
printf 'export const id = 0;\n' > "$D/fx/proj/[id].tsx"
printf 'export const i = 0;\n' > "$D/fx/proj/i.tsx"
git -C $D/fx/proj add .
git -C $D/fx/proj -c user.name=qa -c user.email=qa@example.invalid commit -q -m init
git init -q --bare $D/fx/origin.git
git -C $D/fx/proj remote add origin $D/fx/origin.git
git -C $D/fx/proj push -q -u origin main

$H cli open $D/fx/proj; sleep 1
$H cli key cmd+l; sleep 0.5
$H cli key n; $H cli type "Revisar visor"; $H cli key enter; sleep 0.5
$H cli key l; sleep 8
TP=$($H cli panes --json | python3 -I -c 'import json,sys; print([p["pane"] for p in json.load(sys.stdin)["panes"] if p.get("task")=="Revisar visor"][0])')
WT=$D/wt/proj/revisar-visor

printf 'linea 1\nlinea 2 editada\n' > $WT/commiteado.txt
git -C $WT add commiteado.txt
git -C $WT -c user.name=qa -c user.email=qa@example.invalid commit -q -m "cambio commiteado"
printf 'original\nsin commit\n' > $WT/sin-commit.txt
printf 'nuevo uno\nnuevo dos\n' > $WT/nuevo.txt
rm $WT/borrado.txt
git -C $WT mv "con espacios.txt" "renombre con espacios.txt"
printf '\x00\x01\x02\x03\x89PNG\r\n\x1a\n\x00' > $WT/img.bin
git -C $WT add img.bin
printf 'export const id = 1;\n' > "$WT/[id].tsx"
printf 'export const i = 2;\n' > "$WT/i.tsx"

$H cli key cmd+shift+v; sleep 2
```
PASS: la tarea «Revisar visor» queda activa con `$WT` y su pane `$TP`, y el visor
se abre mostrando la lista de archivos cambiados sin errores en el log.

### K1 Reposo con el visor abierto
Continúa inmediatamente desde K0, **sin haber tomado ninguna captura antes**.
```sh
for i in 1 2 3; do $H metrics 10; done
```
PASS (mediana): `frames == 0`, `cpu_pct <= 0.5`, `idle_wakeups_per_s <= 2`,
`threads <= 8`, `zombies == 0`, `occluded == false`.

### K2 Contenido
Continúa desde K1. Recorre los archivos en orden alfabético (`[id].tsx`,
`borrado.txt`, `commiteado.txt`, `i.tsx`, `img.bin`, `nuevo.txt`,
`renombre con espacios.txt`, `sin-commit.txt`).
```sh
$H snapshot k2-id-tsx
$H cli key "right right right right"; sleep 0.5; $H snapshot k2-binario
$H cli key "right right"; sleep 0.5; $H snapshot k2-renombre
$H cli key "left left left left left left"; sleep 0.5
```
PASS: `k2-id-tsx` lista los 8 archivos (incluidos los cambios sin commitear y
`nuevo.txt` con `N`, `borrado.txt` con `D` e `img.bin` con `bin`) y en el diff de
`[id].tsx` solo aparece `export const id = 1;` sin mezclar el de `i.tsx`;
`k2-binario` muestra «Archivo binario»; `k2-renombre` muestra
`renombre con espacios.txt ← con espacios.txt` y «Solo cambió el nombre».

### K3 Navegación y salidas
Continúa desde K2. Prueba el cambio de archivo (`right`/`left`), el salto entre
cambios (`n`/`p`), el cursor de línea, el salto por páginas y todas las salidas
del visor (`Esc`, `⌘W`, `⌘←`, `⌘L`, `⌘⇧L`).
```sh
$H cli panes --json | python3 -I -c 'import json,sys; ps=json.load(sys.stdin)["panes"]; print([(p["pane"], p["focused"], p.get("visible")) for p in ps if p["focused"] or p.get("visible")])'
$H cli key "right n p j k down up G g space shift+space pagedown pageup left"; sleep 0.5
$H snapshot k3-navegacion

# Esc cierra el visor y devuelve el foco al pane de la tarea.
$H cli key escape; sleep 0.5
$H cli panes --json | python3 -I -c 'import json,sys; print([(p["pane"], p["focused"]) for p in json.load(sys.stdin)["panes"] if p.get("task")=="Revisar visor"])'

# ⌘W cierra el visor, no el pane de la tarea.
$H cli key cmd+shift+v; sleep 1
$H cli key cmd+w; sleep 0.5
$H cli panes --json | python3 -I -c 'import json,sys; print([(p["pane"], p["focused"]) for p in json.load(sys.stdin)["panes"] if p.get("task")=="Revisar visor"])'

# ⌘← cierra el visor sin retroceder en el historial.
$H cli key cmd+shift+v; sleep 1
$H cli key cmd+left; sleep 0.5
$H cli panes --json | python3 -I -c 'import json,sys; print([(p["pane"], p["focused"]) for p in json.load(sys.stdin)["panes"] if p.get("task")=="Revisar visor"])'

# ⌘L cierra el visor y abre la lista del proyecto; v vuelve a abrirlo.
$H cli key cmd+shift+v; sleep 1
$H cli key cmd+l; sleep 0.5; $H snapshot k3-lista
$H cli key v; sleep 1

# ⌘⇧L cierra el visor y abre la vista global.
$H cli key cmd+shift+l; sleep 0.5; $H snapshot k3-global
$H cli key cmd+shift+l; sleep 0.5                      # vuelve a la lista del proyecto
$H cli key j; sleep 0.3; $H cli key enter; sleep 0.5   # entra a la tarea «Revisar visor»
```
PASS: con el visor abierto ningún pane figura `focused` ni `visible`; `Esc`,
`⌘W` y `⌘←` cierran el visor dejando vivo y enfocado el pane `$TP` de la tarea;
`⌘L` abre la lista del proyecto (`Tareas · proj`), `v` reabre el visor desde la
lista y `⌘⇧L` abre la vista global (`Todas las tareas`).

### K4 Actualización
Continúa desde K3 (en la vista de la tarea «Revisar visor»). Verifica que `r`
refresca cambios hechos por fuera y que un agente de la tarea que pasa de
`working` a `idle` actualiza el visor sin pulsar `r`.
```sh
$H cli key cmd+shift+v; sleep 1
printf 'externo\n' > $WT/externo.txt
$H cli key r; sleep 1; $H snapshot k4-refresh
$H cli key escape; sleep 0.5

# Agente falso en la tarea: al pasar de working a idle actualiza el visor abierto.
$H run $TP "HEAVYWEIGHT_AGENT=claude python3 -I $PWD/scripts/fake_agent.py --cycle working:4,idle:60"
sleep 2; $H cli agents
$H cli key cmd+shift+v; sleep 1
printf 'tras agente\n' > $WT/tras-agente.txt
sleep 4; $H cli agents; $H snapshot k4-agente-idle
$H cli send --pane $TP $'\x03'; sleep 1.5
```
PASS: `k4-refresh` incluye `externo.txt` tras `r`; en `k4-agente-idle`, después de
que `fake_agent.py` pasa de `working` a `idle`, `tras-agente.txt` aparece en la
lista automáticamente sin pulsar `r`.

### K5 Visto
Continúa desde K4 (visor abierto en índice 0, `[id].tsx`).
```sh
$H cli key m; sleep 0.5; $H snapshot k5-visto
$H cli key escape; sleep 0.3; $H cli key cmd+shift+v; sleep 1; $H snapshot k5-conservado
printf 'export const id = 2;\n' > "$WT/[id].tsx"
$H cli key r; sleep 1; $H snapshot k5-cambiado
```
PASS: `k5-visto` muestra `[id].tsx` marcado con `✓`, el encabezado indica
`1 de 10 vistos` y la selección avanzó a `borrado.txt`; `k5-conservado` mantiene
la marca tras cerrar y reabrir el visor; `k5-cambiado` quita la marca de
`[id].tsx` al cambiar el archivo y refrescar.

### K6 Comentarios
Continúa desde K5 (visor abierto en índice 0, `[id].tsx`). Crea un comentario en
la línea agregada de `commiteado.txt` (`right right` → `G` sobre
`+linea 2 editada`),
comprueba su persistencia en `tasks.json` tras reiniciar con `--keep-session`,
verifica el aviso `la línea cambió` al editar esa línea y lo borra con `d` dos
veces.
```sh
$H cli key "right right"; sleep 0.5; $H cli key G; sleep 0.2
$H cli key c; $H cli type "Revisar esta línea"; $H cli key enter; sleep 0.5
$H snapshot k6-creado
sleep 3                                                # debounce del guardado (2 s)

$H stop
$H start --keep-session --open "" --config test-results/input/k-config.toml; sleep 2; $H raise
python3 -I -c 'import json,sys; d=json.load(open(sys.argv[1])); print([(n["path"], n["side"], n["line"], n["text"], n.get("sent")) for p in d["projects"] for t in p["tasks"] for n in t.get("notes",[])])' $D/cfg/heavyweight/tasks.json

$H cli key cmd+shift+v; sleep 1
$H cli key "right right"; sleep 0.5; $H cli key G; sleep 0.2
printf 'linea 1\nlinea 2 cambiada de nuevo\n' > $WT/commiteado.txt
$H cli key r; sleep 1; $H snapshot k6-linea-cambio
$H cli key d; sleep 0.3; $H cli key d; sleep 3
python3 -I -c 'import json,sys; d=json.load(open(sys.argv[1])); print([t.get("notes",[]) for p in d["projects"] for t in p["tasks"] if t["title"]=="Revisar visor"])' $D/cfg/heavyweight/tasks.json
```
PASS: `k6-creado` muestra el bloque `Comentario` con `Revisar esta línea` bajo
la línea y el contador `1` junto a `commiteado.txt`; tras reiniciar con
`--keep-session`, `tasks.json` conserva `[('commiteado.txt', 'new', 2, 'Revisar esta línea', None)]`;
`k6-linea-cambio` muestra `Comentario · la línea cambió`; tras pulsar `d` dos
veces, el comentario desaparece y `tasks.json` queda con `[[]]`.

### K7 Envío
Continúa desde K6 (con el visor abierto en `commiteado.txt`, línea 2 nueva).
Verifica que sin agente no se escribe en el shell, que en `blocked` el envío
queda en cola, que al pasar a `idle` reportado se envía una sola vez y que si el
agente se cierra antes de pasar a `working`, los comentarios vuelven a
pendientes. El pane del agente falso activa bracketed paste (`\e[?2004h`), que
`send_notes` exige antes de escribir.
```sh
TP=$($H cli panes --json | python3 -I -c 'import json,sys; print([p["pane"] for p in json.load(sys.stdin)["panes"] if p.get("task")=="Revisar visor"][0])')
$H cli key G; sleep 0.2
$H cli key c; $H cli type "Corregir retorno"; $H cli key enter; sleep 0.5

# 1. Sin agente: no escribe nada en el shell.
$H run $TP "cat > $D/k7-shell.txt"; sleep 0.5
N0=$($H log 500 | wc -l | tr -d ' ')
$H cli key s; sleep 0.5
$H cli send --pane $TP $'\x04'; sleep 0.5
wc -c < $D/k7-shell.txt
$H log 500 | tail -n +$((N0 + 1)) | grep "aviso: La tarea no tiene un agente activo"

# 2. Agente falso en blocked: queda en cola y no escribe; al pasar a idle reportado se envía una vez.
$H run $TP "printf '\e[?2004h'; HEAVYWEIGHT_AGENT=claude python3 -I $PWD/scripts/fake_agent.py --cycle idle:120"
sleep 2; $H cli agents
$H cli report --pane $TP --state blocked --agent claude; sleep 0.5
N1=$($H log 500 | wc -l | tr -d ' ')
$H cli key s; sleep 1
$H log 500 | tail -n +$((N1 + 1)) | grep "aviso: Los comentarios se enviarán cuando el agente termine su turno"
$H log 500 | tail -n +$((N1 + 1)) | grep -c "comentario enviado" || true

$H cli report --pane $TP --state idle --agent claude; sleep 3
$H log 500 | tail -n +$((N1 + 1)) | grep -c "aviso: 1 comentario enviado al agente"
python3 -I -c 'import json,sys; d=json.load(open(sys.argv[1])); print([(n["id"], bool(n.get("sent"))) for p in d["projects"] for t in p["tasks"] for n in t.get("notes",[])])' $D/cfg/heavyweight/tasks.json
$H cli key s; sleep 0.5
$H log 50 | grep "aviso: No hay comentarios pendientes"

# 3. El agente se cierra antes de pasar a working: el comentario vuelve a pendiente.
$H cli send --pane $TP $'\x03'; sleep 3
$H log 100 | grep "aviso: El agente se cerró sin recibir los comentarios: siguen pendientes"
python3 -I -c 'import json,sys; d=json.load(open(sys.argv[1])); print([(n["id"], n.get("sent")) for p in d["projects"] for t in p["tasks"] for n in t.get("notes",[])])' $D/cfg/heavyweight/tasks.json
```
PASS: `k7-shell.txt` mide `0` bytes y el log avisa que no hay agente activo; en
`blocked`, el log avisa que queda en cola y el conteo de `comentario enviado` es
`0`; tras `report --state idle`, `aviso: 1 comentario enviado al agente` aparece
`1` sola vez, `sent` queda definido en `tasks.json` y un segundo `s` avisa que no
hay comentarios pendientes; tras cerrar el agente con `Ctrl+C`, el log avisa que
se cerró sin recibir los comentarios y `tasks.json` vuelve a mostrar `sent == None`.

### K8 Repo grande
Continúa desde K7 (o sobre el mismo worktree). Comprueba el corte a 1 MiB en un
archivo y la respuesta del visor con 1.000 archivos cambiados. En la lista,
`grande.txt` queda después de `externo.txt` (o de `commiteado.txt` si no se
ejecutó K4); cuenta los pasos desde `[id].tsx` según la lista (4 pulsaciones de
`right` con K4 ejecutado, 3 sin él) y toma una captura previa para confirmar que
el archivo elegido es `grande.txt`. La medición final con `metrics` debe tomarse
con las pantallas encendidas (`screens_asleep == false`); si no, usa `$H raise`,
despierta la pantalla y repítela.
```sh
python3 -I -c "open('$WT/grande.txt','w').write(('linea de prueba 0123456789abcdef\n')*40000)"
$H cli key r; sleep 1.5
# Ir a grande.txt contando right desde [id].tsx (4 con K4 ejecutado, 3 sin él).
$H cli key "g"; $H cli key "left left left left left left left left left left"; sleep 0.3
$H cli key "right right right right"; sleep 1          # usar "right right right" si no se ejecutó K4
$H snapshot k8-grande                                  # confirmar que el archivo elegido es grande.txt
$H cli key G; sleep 0.5; $H snapshot k8-cortado
$H cli ping

mkdir -p $WT/lote
python3 -I -c "import os; [open(f'$WT/lote/f{i:04d}.txt','w').write(f'{i}\n') for i in range(1000)]"
$H cli key r; sleep 3
$H cli key "right right right right right"; sleep 0.5; $H cli ping
$H metrics 5                                           # confirmar screens_asleep == false; si no, $H raise, despertar pantalla y repetir
```
PASS: `k8-cortado` muestra al final del diff el aviso «Diff cortado: el archivo
tiene más cambios de los que se muestran»; tras generar los 1.000 archivos y
navegar por ellos, `cli ping` responde y en reposo `frames == 0` y
`cpu_pct <= 0.5`.

### K9 Memoria y recursos
Continúa desde K8 (limpia `lote` y `grande.txt`, cierra el visor y espera 20 s
para soltar la reserva de Metal antes de medir la base).
```sh
rm -rf $WT/lote $WT/grande.txt
$H cli key r; sleep 1
$H cli key escape; sleep 20
M0=$($H metrics 3); echo "base: $M0"
for i in $(seq 1 20); do
  $H cli key cmd+shift+v; sleep 0.25
  $H cli key escape; sleep 0.15
done
sleep 20
pgrep -fl "git.*$D" || echo "sin git colgados"
$H metrics 3
$H stop
```
PASS: `pgrep` imprime `sin git colgados`, `zombies == 0`, `children` coincide con
la medición base `M0`, `fds` vuelve a `M0` ±2, `threads <= 8`, `frames == 0` y
`cpu_pct <= 0.5`.

## Bloque L: Cierre de la tarea por el agente

Prueba los comandos del agente (`hw task pr` y `hw task done`), sus mensajes de
error, el PR en borrador con actualización posterior, la marca «para revisar» en
`tasks.json`, el fallo y la demora de `gh` y el reposo. Usa siempre la instancia
aislada `./scripts/hw-test.sh` con un `gh` simulado que registra en `gh.log` e
imprime la URL del PR 12, sin tocar ningún repositorio real de GitHub.

### L0 Preparación
Configura un `gh` simulado y un `zsh` mínimo que lo antepone al `PATH`, inicia
la instancia aislada con `agent = "ninguno"`, crea un repositorio temporal con
`origin` bare local, lanza la tarea «Probar PR» y deja `origin` apuntando a una
URL de GitHub ficticia para lectura y al bare local para push.
```sh
H=./scripts/hw-test.sh; D=/tmp/hw-test-$USER; FK=/tmp/hw-test-fake-$USER
$H stop; rm -rf $FK; mkdir -p $FK test-results/input
ln -s "$PWD/target/release/heavyweight" $FK/hw
cat > $FK/gh <<EOF
#!/bin/sh
printf '%s\n' "--- gh" "\$@" >> $FK/gh.log
if [ -f $FK/lento ]; then sleep 3; fi
if [ -f $FK/falla ]; then echo "Draft pull requests are not supported in this repository." >&2; exit 1; fi
if [ -f $FK/creado ]; then echo "a pull request for branch \"x\" into branch \"main\" already exists:" >&2; echo "https://github.com/acme/proj/pull/12" >&2; exit 1; fi
touch $FK/creado
echo "https://github.com/acme/proj/pull/12"
EOF
printf '#!/bin/sh\nPATH=%s:$PATH exec /bin/zsh -f "$@"\n' $FK > $FK/zsh
chmod +x $FK/gh $FK/zsh
cat > test-results/input/l-config.toml <<EOF
notify_sound = false
notify_bounce = false
confirm_quit = false
scrollback = 5000
shell = "$FK/zsh"

[tasks]
agent = "ninguno"
worktrees_dir = "$D/wt"
EOF
$H start --config test-results/input/l-config.toml; sleep 2; $H raise
mkdir -p $D/fx
git init -q -b main $D/fx/proj
printf 'uno\n' > $D/fx/proj/a.txt
git -C $D/fx/proj add .
git -C $D/fx/proj -c user.name=qa -c user.email=qa@example.invalid commit -q -m "chore: inicio"
git init -q --bare $D/fx/origin.git
git -C $D/fx/proj remote add origin $D/fx/origin.git
git -C $D/fx/proj push -q -u origin main
git -C $D/fx/proj config user.name qa
git -C $D/fx/proj config user.email qa@example.invalid
$H cli open $D/fx/proj; sleep 1
$H cli key cmd+l; sleep 0.5
$H cli key n; $H cli type "Probar PR"; $H cli key enter; sleep 0.5
$H cli key l; sleep 8
git -C $D/fx/proj remote set-url origin https://github.com/acme/proj.git
git -C $D/fx/proj remote set-url --push origin $D/fx/origin.git
TP=$($H cli panes --json | python3 -I -c 'import json,sys; print([p["pane"] for p in json.load(sys.stdin)["panes"] if p.get("task")=="Probar PR"][0])')
PP=$($H cli panes --json | python3 -I -c 'import json,sys; print([p["pane"] for p in json.load(sys.stdin)["panes"] if p["workspace"]=="proj" and not p.get("task")][0])')
WT=$D/wt/proj/probar-pr
$H cli panes
```
PASS: la tarea «Probar PR» queda activa en `$WT` con su pane `$TP`, y `$PP`
pertenece a `proj` fuera de la tarea.

### L1 Errores claros de `hw task`
Continúa desde L0. Comprueba los rechazos de `hw task pr` sin commits nuevos y
con cambios sin commitear, `hw task done --pane` fuera de una tarea y un
subcomando desconocido.
```sh
$H cli task pr --pane $TP || true
echo cambio >> $WT/a.txt
$H cli task pr --pane $TP || true
$H cli task done --pane $PP || true
rc=0; $H cli task nada || rc=$?; echo "codigo=$rc"
```
PASS: sin commits nuevos responde `La rama no tiene commits nuevos respecto de origin/main`; con cambios sin commitear responde `Hay cambios sin commitear: haz commit antes de abrir el PR`; fuera de una tarea responde `este pane no pertenece a una tarea`; `hw task nada` imprime la ayuda y termina con `codigo=2`.

### L2 PR en borrador con título con `ñ` y cuerpo de varias líneas
Continúa desde L1 (commitea el cambio pendiente en `$WT`).
```sh
git -C $WT add a.txt
git -C $WT commit -q -m "feat: agregar cambio"
$H cli task pr --pane $TP --title "Añadir prueba de PR" --body $'Primera línea con ñ.\nSegunda línea del cuerpo.'
sleep 3
cat $FK/gh.log
git --git-dir=$D/fx/origin.git branch --list 'hw/*'
python3 -I -c 'import json,sys; d=json.load(open(sys.argv[1])); print([(t["title"], t["status"], t.get("pr")) for p in d["projects"] for t in p["tasks"]])' $D/cfg/heavyweight/tasks.json
```
PASS: la salida es `PR #12 en borrador: https://github.com/acme/proj/pull/12`;
`$FK/gh.log` muestra `create`, `--draft`, `--title` con `Añadir prueba de PR`
y el cuerpo de dos líneas; `origin.git` tiene la rama `hw/probar-pr`; y
`tasks.json` muestra la tarea en estado `with_pr` con `number: 12` y la URL del PR.

### L3 Segundo commit y actualización del PR
Continúa desde L2. Agrega un commit más y vuelve a ejecutar `hw task pr`.
```sh
printf 'dos\n' > $WT/b.txt
git -C $WT add b.txt
git -C $WT commit -q -m "feat: segundo commit"
$H cli task pr --pane $TP
grep -cx 'create' $FK/gh.log
test "$(git -C $WT rev-parse HEAD)" = "$(git --git-dir=$D/fx/origin.git rev-parse refs/heads/hw/probar-pr)" && echo "push ok"
```
PASS: responde `PR #12 actualizado con los commits nuevos: https://github.com/acme/proj/pull/12`,
`grep -cx 'create' $FK/gh.log` devuelve `1` (sin segunda llamada a `gh pr create`),
y la rama en `origin.git` coincide con el último commit de `$WT`.

### L4 `hw task done --summary` y conservación de la marca
Continúa desde L3. Con `sleep 900` corriendo en `$TP` para que `$H cli report`
se aplique al proceso en primer plano, verifica que `working → done → blocked → working → idle`
conserva `ready` y que el siguiente `idle → working` la quita manteniendo `summary`.
```sh
$H run $TP 'sleep 900'; sleep 0.5
$H cli report --pane $TP --state working --agent claude; sleep 0.5
$H cli task done --pane $TP --summary "Cambios listos y probados."
sleep 3
python3 -I -c 'import json,sys; d=json.load(open(sys.argv[1])); print([(t["title"], bool(t.get("ready")), t.get("summary")) for p in d["projects"] for t in p["tasks"] if t["title"]=="Probar PR"])' $D/cfg/heavyweight/tasks.json

$H cli report --pane $TP --state blocked --agent claude; sleep 0.5
$H cli report --pane $TP --state working --agent claude; sleep 0.5
$H cli report --pane $TP --state idle --agent claude; sleep 3
python3 -I -c 'import json,sys; d=json.load(open(sys.argv[1])); print([(t["title"], bool(t.get("ready")), t.get("summary")) for p in d["projects"] for t in p["tasks"] if t["title"]=="Probar PR"])' $D/cfg/heavyweight/tasks.json

$H cli report --pane $TP --state working --agent claude; sleep 3
python3 -I -c 'import json,sys; d=json.load(open(sys.argv[1])); print([(t["title"], t.get("ready"), t.get("summary")) for p in d["projects"] for t in p["tasks"] if t["title"]=="Probar PR"])' $D/cfg/heavyweight/tasks.json
$H cli send --pane $TP $'\x03'; sleep 1.5
```
PASS: tras `task done`, `tasks.json` muestra `ready` definido (`True`) y
`summary` igual a `"Cambios listos y probados."`; tras `blocked → working → idle`,
`ready` sigue en `True`; tras `idle → working`, `ready` pasa a `None` y
`summary` se conserva.

### L5 Error de `gh` al crear el PR
Continúa desde L4. Crea una segunda tarea (sin PR todavía) y simula un fallo
de `gh pr create` por repositorio sin soporte de borradores.
```sh
git -C $D/fx/proj remote set-url origin $D/fx/origin.git
git -C $D/fx/proj config --unset remote.origin.pushurl || true
$H cli key cmd+l; sleep 0.5
$H cli key n; $H cli type "Sin borrador"; $H cli key enter; sleep 0.5
$H cli key l; sleep 8
git -C $D/fx/proj remote set-url origin https://github.com/acme/proj.git
git -C $D/fx/proj remote set-url --push origin $D/fx/origin.git
TP2=$($H cli panes --json | python3 -I -c 'import json,sys; print([p["pane"] for p in json.load(sys.stdin)["panes"] if p.get("task")=="Sin borrador"][0])')
printf 'uno\n' > $D/wt/proj/sin-borrador/f.txt
git -C $D/wt/proj/sin-borrador add f.txt
git -C $D/wt/proj/sin-borrador commit -q -m "feat: cambio sin borrador"
touch $FK/falla
rc=0; $H cli task pr --pane $TP2 || rc=$?; echo "codigo=$rc"
git --git-dir=$D/fx/origin.git branch --list 'hw/sin-borrador'
rm -f $FK/falla
```
PASS: responde `hw: rama hw/sin-borrador subida, pero gh no pudo abrir el PR: Draft pull requests are not supported in this repository.` con `codigo=1`, y la rama `hw/sin-borrador` queda subida en `origin.git`.

### L6 Cliente cortado mientras `gh` tarda 3 s
Continúa desde L5 sobre «Sin borrador» (`$TP2`, que todavía no tiene PR).
Corta el cliente tras 1 s con `perl` mientras `gh` demora 3 s y verifica que la
app sigue respondiendo y completa el registro del PR.
```sh
rm -f $FK/creado $FK/falla
touch $FK/lento
perl -e 'alarm 1; exec @ARGV' $H cli task pr --pane $TP2 || true
sleep 4
$H cli ping
sleep 2
python3 -I -c 'import json,sys; d=json.load(open(sys.argv[1])); print([(t["title"], t["status"], t.get("pr")) for p in d["projects"] for t in p["tasks"] if t["title"]=="Sin borrador"])' $D/cfg/heavyweight/tasks.json
rm -f $FK/lento
```
PASS: 4 s después del corte, `$H cli ping` responde sin demora y `tasks.json`
muestra «Sin borrador» en estado `with_pr` con el PR `#12`.

### L7 Reposo con tarea para revisar y visor abierto
Continúa desde L6. Marca «Sin borrador» para revisar, abre el visor con la
ventana visible y mide el reposo.
```sh
$H cli task done --pane $TP2 --summary "PR listo para revisar."
$H raise; $H cli key cmd+shift+v; sleep 2
for i in 1 2 3; do $H metrics 10; done
$H stop; rm -rf $FK
```
PASS (mediana): `frames == 0`, `cpu_pct <= 0.5`, `zombies == 0`, `occluded == false`.

## Bloque M: Estado del PR, aprobar y mergear

Prueba la consulta del estado del PR, los bloqueos antes de mergear, el squash
merge desde la lista y desde el visor (`M`), la limpieza de rama tras mergear
en la app o en la web (`c c`) y la cola de merge. El `gh` simulado lleva su
propio estado por PR; **nunca uses un repositorio real de GitHub**. Los avisos
de la UI se leen en el log con `$H log 400 | grep aviso`.

### M0 Preparación
Configura un `gh` simulado con estado por PR (`OPEN`/`MERGED`, `draft`, `checks`
y `cola`), inicia la instancia aislada y define las funciones auxiliares en el
shell actual. Como `⌘L` alterna entre la lista de tareas y las terminales,
`lista` enfoca primero un pane del proyecto fuera de toda tarea para garantizar
que `cmd+l` abra la lista.
```sh
H=./scripts/hw-test.sh; D=/tmp/hw-test-$USER; FK=/tmp/hw-test-fake-$USER
$H stop; rm -rf $FK; mkdir -p $FK test-results/input
ln -s "$PWD/target/release/heavyweight" $FK/hw
cat > $FK/gh <<EOF
#!/usr/bin/python3 -I
import sys, subprocess, json, os
FK="$FK"; G="$D/fx/origin.git"; a=sys.argv[1:]
def rd(n, d=""):
    try: return open(f"{FK}/{n}").read().strip()
    except FileNotFoundError: return d
def wr(n, v): open(f"{FK}/{n}","w").write(v)
if a[:1]!=["pr"]: sys.exit(1)
open(f"{FK}/gh.log","a").write(" ".join(a[:3])+(" "+" ".join(a[3:]) if a[1] in("merge","ready") else "")+"\n")
if a[1]=="create":
    n=rd("n","10"); n=str(int(n)+1); wr("n",n); wr(f"rama{n}", a[a.index("--head")+1]); wr(f"estado{n}","OPEN"); wr(f"draft{n}","1" if "--draft" in a else "0")
    print(f"https://github.com/acme/proj/pull/{n}"); sys.exit(0)
n=a[2].rsplit("/",1)[1]
head=rd(f"head{n}") or subprocess.run(["git","--git-dir",G,"rev-parse","refs/heads/"+rd(f"rama{n}")],capture_output=True,text=True).stdout.strip()
if a[1]=="view":
    c=rd(f"checks{n}","SUCCESS"); roll=[{"__typename":"CheckRun","name":"ci","workflowName":"CI","status":"IN_PROGRESS" if c=="PENDING" else "COMPLETED","conclusion":"" if c=="PENDING" else c,"startedAt":"2026-12-17T00:00:00Z"}]
    print(json.dumps({"state":rd(f"estado{n}"),"isDraft":rd(f"draft{n}")=="1","reviewDecision":"","mergeable":"MERGEABLE","statusCheckRollup":roll,"headRefOid":head}))
elif a[1]=="ready": wr(f"draft{n}","0")
elif a[1]=="merge":
    if rd(f"draft{n}")=="1" or a[a.index("--match-head-commit")+1]!=head: print("no se puede mergear", file=sys.stderr); sys.exit(1)
    if rd("cola"): sys.exit(0)
    wr(f"head{n}",head); wr(f"estado{n}","MERGED")
EOF
printf '#!/bin/sh\nPATH=%s:$PATH exec /bin/zsh -f "$@"\n' $FK > $FK/zsh
chmod +x $FK/gh $FK/zsh
cat > test-results/input/m-config.toml <<EOF
notify_sound = false
notify_bounce = false
confirm_quit = false
shell = "$FK/zsh"

[tasks]
agent = "ninguno"
worktrees_dir = "$D/wt"
EOF
$H start --config test-results/input/m-config.toml; sleep 2; $H raise
mkdir -p $D/fx; P=$D/fx/proj
git init -q -b main $P; printf 'uno\n' > $P/a.txt
git -C $P config user.name qa; git -C $P config user.email qa@example.invalid
git -C $P add .; git -C $P commit -q -m "chore: inicio"
git init -q --bare $D/fx/origin.git
git -C $P remote add origin $D/fx/origin.git; git -C $P push -q -u origin main
$H cli open $P; sleep 1

lista() {
  PP=$($H cli panes --json | python3 -I -c 'import json,sys; print([p["pane"] for p in json.load(sys.stdin)["panes"] if p["workspace"]=="proj" and not p.get("task")][0])')
  $H cli focus --pane $PP; sleep 0.3; $H cli key cmd+l
}
nueva() {
  git -C $P remote set-url origin $D/fx/origin.git
  git -C $P config --unset remote.origin.pushurl || true
  lista; sleep 0.4
  $H cli key n; $H cli type "$1"; $H cli key enter; sleep 0.5
  $H cli key l; sleep 6
  W=$D/wt/proj/$2; echo "$2" > $W/$2.txt
  git -C $W add .; git -C $W commit -q -m "feat: $2"
  git -C $P remote set-url origin https://github.com/acme/proj.git
  git -C $P remote set-url --push origin $D/fx/origin.git
  T=$($H cli panes --json | python3 -I -c 'import json,sys; print([p["pane"] for p in json.load(sys.stdin)["panes"] if p.get("task")==sys.argv[1]][0])' "$1")
  $H cli task pr --pane $T --title "$1"; sleep 1
  lista; sleep 1.2
}
mm() { $H cli key M; sleep 0.4; $H cli key M; sleep ${1:-3}; }
estado() {
  sleep 2.5
  python3 -I -c 'import json,sys; d=json.load(open(sys.argv[1])); print("  ", [(t["title"],t["status"],t.get("outcome")) for p in d["projects"] for t in p["tasks"]])' $D/cfg/heavyweight/tasks.json
  echo "   worktrees: $(ls $D/wt/proj | tr '\n' ' ')· ramas: $(git -C $P branch --format='%(refname:short)' | tr '\n' ' ')· merges: $(grep -c '^pr merge' $FK/gh.log || true)"
}
sha() { git --git-dir=$D/fx/origin.git rev-parse refs/heads/$1; }
```
PASS: la instancia queda lista con `proj` abierto y las funciones `lista`, `nueva`, `mm`, `estado` y `sha` definidas.

### M1 Checks en curso
Continúa desde M0. Crea «Uno» con PR en borrador y simula checks en curso (`PENDING`).
```sh
nueva "Uno" uno; N=$(cat $FK/n)
echo PENDING > $FK/checks$N
mm
$H snapshot m1-checks-en-curso
$H log 400 | grep aviso
estado
```
PASS: no mergea; el log registra `aviso: Las comprobaciones del PR siguen en curso`;
`estado` mantiene `('Uno', 'with_pr', None)`, el worktree `uno`, la rama `hw/uno` y `merges: 0`.

### M2 Cambios sin commitear
Continúa desde M1. Pasa los checks a `SUCCESS` y deja un cambio sin commitear.
```sh
echo SUCCESS > $FK/checks$N
echo x >> $D/wt/proj/uno/uno.txt
mm
$H log 400 | grep aviso
estado
```
PASS: no mergea; el log registra `aviso: Hay cambios sin commitear: pide al agente que los suba al PR`;
`estado` mantiene `('Uno', 'with_pr', None)`, `uno`, `hw/uno` y `merges: 0`.

### M3 Commit local sin subir
Continúa desde M2. Commitea el cambio en `$D/wt/proj/uno` sin hacer push.
```sh
git -C $D/wt/proj/uno commit -q -a -m "fix: local"
mm
$H log 400 | grep aviso
estado
```
PASS: no mergea; el log registra `aviso: La rama local y el PR no coinciden: pide al agente que suba sus commits`;
`estado` mantiene `('Uno', 'with_pr', None)`, `uno`, `hw/uno` y `merges: 0`.

### M4 Todo listo: squash merge desde la lista
Continúa desde M3. Sube el commit con `hw task pr` y confirma con `M` `M`.
```sh
$H cli task pr --pane $T; sleep 1
mm 6
estado
tail -5 $FK/gh.log
$H log 400 | grep aviso
```
PASS: `gh.log` registra `pr ready` y `pr merge … --squash --match-head-commit <commit>`;
`estado` muestra `('Uno', 'closed', 'done')`, sin worktree `uno` ni rama local `hw/uno` y con `merges: 1`;
el log registra `aviso: PR #11 mergeado`.

### M5 Mergeado en la web y `c c`
Continúa desde M4. Crea «Dos», simula que el PR se mergeó en GitHub (`MERGED`)
y fuerza la reconsulta con `hw task pr` (sin esperar 60 s) antes de pulsar `c c`.
```sh
nueva "Dos" dos; N=$(cat $FK/n)
sha hw/dos > $FK/head$N; echo MERGED > $FK/estado$N
$H cli task pr --pane $T >/dev/null; sleep 1.5
$H cli key c; sleep 0.4; $H cli key c; sleep 3
estado
$H log 400 | grep aviso
```
PASS: `estado` muestra `('Dos', 'closed', 'done')`, sin worktree `dos` ni rama
local `hw/dos` (la rama local se borra al figurar el PR mergeado), y el log
confirma `c otra vez para terminar «Dos» (quita el worktree y la rama local, ya mergeada)`.

### M6 Mergeado en la web con un commit local de más
Continúa desde M5. Crea «Tres», marca el PR como `MERGED` en el commit subido,
agrega un commit local vacío en el worktree y termina con `c c`.
```sh
nueva "Tres" tres; N=$(cat $FK/n)
sha hw/tres > $FK/head$N; echo MERGED > $FK/estado$N
$H cli task pr --pane $T >/dev/null; sleep 1.5
git -C $D/wt/proj/tres commit -q --allow-empty -m "fix: extra"
$H cli key c; sleep 0.4; $H cli key c; sleep 3
estado
$H log 400 | grep -E "aviso|rama local"
```
PASS: «Tres» queda `closed`/`done` sin worktree `tres`, pero la rama local
`hw/tres` se conserva en `$P` y el log registra `no se pudo borrar la rama local`.

### M7 Cola de merge
Continúa desde M6. Crea «Cuatro» y activa `$FK/cola` para que `gh pr merge`
acepte la orden pero el PR siga `OPEN`.
```sh
nueva "Cuatro" cuatro; N=$(cat $FK/n)
echo 1 > $FK/cola
mm 5
rm $FK/cola
$H log 400 | grep aviso
estado
```
PASS: el log registra `aviso: GitHub dejó el PR #… en cola: la tarea sigue abierta`,
y «Cuatro» sigue abierta (`with_pr`) con su worktree y rama.

### M8 Checks fallidos
Continúa desde M7 sobre «Cuatro» (ya sin borrador tras M7). Marca `FAILURE` en
los checks, actualiza el estado con `hw task pr` e intenta mergear con `M` `M`.
```sh
echo 0 > $FK/draft$N; echo FAILURE > $FK/checks$N
$H cli task pr --pane $T >/dev/null; sleep 1.5
mm 3
$H log 400 | grep aviso
estado
```
PASS: no mergea; el log registra `aviso: Las comprobaciones del PR fallaron`,
y «Cuatro» sigue abierta (`with_pr`) con su worktree, su rama y sin nuevo `pr merge`.

### M9 Merge desde el visor con `M`
Continúa desde M8. Crea «Arreglar foco», márcala para revisar, abre el visor
con `v` y confirma el merge con `M` `M` dentro del visor.
```sh
nueva "Arreglar foco" arreglar-foco
$H cli task done --pane $T --summary "Arreglé el foco y pasaron los tests."
$H cli key v; sleep 1.5; $H snapshot m9-visor
$H cli key M; sleep 0.4; $H cli key M; sleep 5
estado
$H log 400 | grep aviso
$H snapshot m9-fin
```
PASS: `m9-visor` muestra el diff con el resumen de cierre; tras `M` `M`,
`estado` muestra `('Arreglar foco', 'closed', 'done')`, sin worktree
`arreglar-foco` ni rama `hw/arreglar-foco`, con un merge más en `gh.log` y
`aviso: PR #… mergeado` en el log.

### M10 Reposo
Continúa desde M9 con la ventana visible.
```sh
$H raise; sleep 1
for i in 1 2 3; do $H metrics 10; done
$H stop; rm -rf $FK
```
PASS (mediana): `frames == 0`, `cpu_pct <= 0.5`, `zombies == 0`.

## Bloque N: Delegar tareas y subagentes

Prueba `hw task new`, `list`, `show` y `wait`, el límite `max_agent_tasks`, el
arranque inmediato del pane en segundo plano, los errores del CLI, el conteo de
subagentes con `hw hook` (`subagent-start`, `subagent-stop` y `stop` con
`background_tasks`) y el reposo. Usa la instancia aislada con un `claude`
simulado que reporta `working`, espera 3 s y llama a `hw task done`.

### N0 Preparación
Configura un `claude` simulado (que según el título reporta `blocked`, pasa a
`idle` sin avisar o llama a `hw task done --summary "Listo: hecho"`), inicia la
instancia aislada con `max_agent_tasks = 2` y abre un repositorio temporal con
`origin` bare local.
```sh
H=./scripts/hw-test.sh; D=/tmp/hw-test-$USER; FK=/tmp/hw-test-fake-$USER
$H stop; rm -rf $FK; mkdir -p $FK test-results/input
ln -s "$PWD/target/release/heavyweight" $FK/hw
printf '#!/bin/sh\nPATH=%s:$PATH exec /bin/zsh -f "$@"\n' $FK > $FK/zsh
cat > $FK/claude <<EOF
#!/bin/sh
printf "%s\n" "---" "\$@" >> $FK/claude.log
hw report --state working --agent claude
sleep 3
case "\$*" in
  *Bloquea*) hw report --state blocked --agent claude ;;
  *Olvida*) hw report --state idle --agent claude ;;
  *) hw task done --summary "Listo: hecho"; hw report --state idle --agent claude ;;
esac
sleep 600
EOF
chmod +x $FK/zsh $FK/claude
cat > test-results/input/n-config.toml <<EOF
notify_sound = false
notify_bounce = false
confirm_quit = false
shell = "$FK/zsh"

[tasks]
agent = "claude"
agent_args = ""
max_agent_tasks = 2
worktrees_dir = "$D/wt"
EOF
$H start --config test-results/input/n-config.toml; sleep 2; $H raise
mkdir -p $D/fx; P=$D/fx/proj
git init -q -b main $P; printf 'uno\n' > $P/a.txt
git -C $P config user.name qa; git -C $P config user.email qa@example.invalid
git -C $P add .; git -C $P commit -q -m "chore: inicio"
git init -q --bare $D/fx/origin.git
git -C $P remote add origin $D/fx/origin.git; git -C $P push -q -u origin main
$H cli open $P; sleep 1
PP=$($H cli panes --json | python3 -I -c 'import json,sys; print([p["pane"] for p in json.load(sys.stdin)["panes"] if p["workspace"]=="proj" and not p.get("task")][0])')
tid() { $H cli task list --json | python3 -I -c 'import json,sys; print([t["id"] for t in json.load(sys.stdin) if t["title"].startswith(sys.argv[1])][0])' "$1"; }
```
PASS: `proj` queda abierto en `$PP`, con el `claude` simulado en `$FK/claude` y `max_agent_tasks = 2`.

### N1 Crear sin lanzar y listar
Continúa desde N0. Crea una tarea pendiente con `--link` y verifica `list` y `show`.
```sh
$H cli task new --pane $PP --title "Pendiente" --link https://example.com/T-1
$H cli task list --pane $PP
P0=$(tid Pendiente)
$H cli task show $P0
```
PASS: imprime `Tarea <id> creada: Pendiente`, `list` la muestra en estado
`pendiente` y `show` incluye `Enlace: https://example.com/T-1` (sin crear worktree ni panes).

### N2 Lanzar desde otra vista y esperar (`wait`)
Continúa desde N1 con `$PP` a la vista. Crea y lanza una tarea con comillas y
`$HOME` en la descripción, espera 1 s a que termine `git worktree add` en
segundo plano, verifica que la vista no cambia y el pane ya arrancó, y espera
el resultado con `wait`.
```sh
$H cli task new --pane $PP --title "Sumar números" --description "Detalle 'con comillas' y \$HOME" --launch
sleep 1   # esperar a que termine git worktree add en segundo plano
$H cli panes --json | python3 -I -c 'import json,sys; d=json.load(sys.stdin)["panes"]; print("visible:", [(p["pane"], p.get("task")) for p in d if p["visible"]], "spawned:", [p.get("task") for p in d if p["spawned"] and p.get("task")])'
A=$(tid Sumar)
t0=$(date +%s)
$H cli task wait $A; echo "codigo=$? seg=$(($(date +%s)-t0))"
$H cli panes --json | python3 -I -c 'import json,sys; d=json.load(sys.stdin)["panes"]; print("visible:", [(p["pane"], p.get("task")) for p in d if p["visible"]])'
```
PASS: `visible` sigue en `$PP` (sin `"Sumar números"`), `"Sumar números"`
aparece en `spawned` desde el arranque (tras crearse el worktree), y `task wait $A` responde en ~2–3 s con
`codigo=0`, estado `para revisar` y `Resumen: Listo: hecho`.

### N3 Bloqueada
Continúa desde N2. Lanza una tarea cuyo título incluye `Bloquea` para que el
agente simulado pase a `blocked` y espera con `#ID`.
```sh
$H cli task new --pane $PP --title "Bloquea algo" --launch
B=$(tid Bloquea)
$H cli task wait "#$B"
```
PASS: `task wait "#$B"` responde con código `0` y estado `necesita input`.

### N4 Máximo de agentes en ráfaga
Continúa desde N3. Reinicia la instancia y recrea el repo temporal repitiendo la
preparación de N0 (reutilizando `$FK` y `test-results/input/n-config.toml`) para
partir con 0 tareas lanzadas por agentes, vuelve a obtener `$PP` y lanza 4 en
ráfaga con `max_agent_tasks = 2`.
```sh
$H stop
$H start --config test-results/input/n-config.toml; sleep 2; $H raise
mkdir -p $D/fx; P=$D/fx/proj
git init -q -b main $P; printf 'uno\n' > $P/a.txt
git -C $P config user.name qa; git -C $P config user.email qa@example.invalid
git -C $P add .; git -C $P commit -q -m "chore: inicio"
git init -q --bare $D/fx/origin.git
git -C $P remote add origin $D/fx/origin.git; git -C $P push -q -u origin main
$H cli open $P; sleep 1
PP=$($H cli panes --json | python3 -I -c 'import json,sys; print([p["pane"] for p in json.load(sys.stdin)["panes"] if p["workspace"]=="proj" and not p.get("task")][0])')
ok=0; fail=0
for i in 1 2 3 4; do
  if $H cli task new --pane $PP --title "Olvida $i" --launch; then
    ok=$((ok + 1))
  else
    fail=$((fail + 1))
  fi
done
echo "creadas=$ok rechazadas=$fail"
$H cli task list --pane $PP
```
PASS: `creadas=2 rechazadas=2`; las 2 rechazadas devuelven el error de límite
(`máximo 2`) y `task list` muestra exactamente `Olvida 1` y `Olvida 2`.

### N5 Termina sin avisar (`en reposo`)
Continúa desde N4 sobre `Olvida 1` (el agente simulado pasa a `idle` sin llamar a `hw task done`).
```sh
O1=$(tid "Olvida 1")
$H cli task wait $O1
```
PASS: `task wait $O1` responde con código `0` y estado `en reposo`.

### N6 Tiempo agotado (código 3)
Continúa desde N5. Vuelve a poner el pane de `Olvida 1` en `working` y espera con `--timeout 2`.
```sh
OP1=$($H cli panes --json | python3 -I -c 'import json,sys; print([p["pane"] for p in json.load(sys.stdin)["panes"] if p.get("task")=="Olvida 1"][0])')
$H cli report --pane $OP1 --state working --agent claude
rc=0; $H cli task wait $O1 --timeout 2 || rc=$?; echo "codigo=$rc"
```
PASS: imprime `hw: la tarea <id> sigue en curso tras 2 s` y termina con `codigo=3`.

### N7 Errores de validación
Continúa desde N6.
```sh
rc=0; $H cli task wait 9999 || rc=$?; echo "wait_9999=$rc"
rc=0; $H cli task new --pane $PP --title "" || rc=$?; echo "sin_titulo=$rc"
rc=0; $H cli task new --pane $PP --title "X" --link "file:///etc" || rc=$?; echo "link_file=$rc"
```
PASS: `wait 9999` falla con `no existe la tarea 9999` (`1`), `--title ""` con
`falta --title` (`2`), y `--link "file:///etc"` con
`el enlace debe empezar con http:// o https://` (`1`) sin crear la tarea.

### N8 Subagentes con `hw hook`
Continúa desde N7. Ejecuta `hw hook` dentro de `$PP` (con su `HEAVYWEIGHT_PANE_ID`
propio) mientras la ventana muestra la lista de tareas (`cmd+l`, dejando `$PP`
oculto).
```sh
mkfifo $FK/in
$H run $PP "sh -c 'while IFS= read -r c; do printf \"%s\" \"\${c#* }\" | hw hook \${c%% *}; done <> $FK/in'"
sleep 0.5
$H cli key cmd+l; sleep 0.5
echo 'prompt {}' > $FK/in; sleep 0.4
echo 'subagent-start {"agent_id":"s1"}' > $FK/in
echo 'subagent-start {"agent_id":"s2"}' > $FK/in; sleep 0.5
$H snapshot n8-subagentes
echo 'stop {"background_tasks":[{"id":"s1","type":"subagent","status":"running"}]}' > $FK/in; sleep 0.5
$H cli agents
echo 'subagent-stop {"agent_id":"s1"}' > $FK/in
echo 'subagent-stop {"agent_id":"s2"}' > $FK/in
echo 'stop {"background_tasks":[{"id":"sh1","type":"shell","status":"running"}]}' > $FK/in; sleep 0.5
$H cli agents
$H cli send --pane $PP $'\x03'; sleep 0.5; rm -f $FK/in
```
PASS: `n8-subagentes` muestra `working · … · 2 subagentes` en la barra lateral;
tras `stop` con un subagente `running`, `$PP` sigue en `working`; tras los dos
`subagent-stop` y `stop` con solo un `shell` `running`, `$PP` pasa a `listo`.

### N9 Reposo
Continúa desde N8. Devuelve `$OP1` a `idle`, cierra la lista y mide el reposo con la ventana visible.
```sh
$H cli report --pane $OP1 --state idle --agent claude
$H cli key cmd+l; sleep 1
$H raise; sleep 1
for i in 1 2 3; do $H metrics 10; done
$H stop; rm -rf $FK
```
PASS (mediana): `frames == 0`, `cpu_pct <= 0.5`, `idle_wakeups_per_s <= 2`, `zombies == 0`, `occluded == false`.

## Bloque O: Agentes reales y ficha de la tarea (E2)

Prueba los flujos con Claude Code real que quedaron pendientes al cerrar E0 y
las piezas de E2: ficha de la tarea como pestaña (E2.1), ruta del worktree en
la barra (E2.2), preautorización de `hw task` (E2.3) y creación de worktree sin
bloquear la UI en un repositorio grande.

### O0 Preparación
Inicia la instancia aislada con `./scripts/hw-test.sh` usando el `claude` real
del `PATH` (no un script simulado), crea un repositorio temporal con un commit
y `origin` bare local, y configura `[tasks]` con `agent = "claude"`,
`agent_args = "--model haiku"`, `worktrees_dir` en `$D/wt` y
`allow_task_commands = true`.

**Reglas y bloqueos:**
- Nunca ejecutar `hw integration install` con el `HOME` real ni modificar
  `~/.claude` o `~/.config/heavyweight`.
- Nunca tocar la instancia real de Heavyweight/Vord del usuario ni ejecutar
  `hw` o `vord` fuera de `$H cli`.
- Si `claude` no está en el `PATH` o no puede autenticarse (por ejemplo, dentro
  de un sandbox sin acceso al llavero de macOS), marcar como **BLOCKED** (no
  **FAIL**) las pruebas que requieren una sesión activa de Claude (O1–O4, O6 y
  la comprobación con agente trabajando de O7), explicando el motivo.
```sh
H=./scripts/hw-test.sh; D=/tmp/hw-test-$USER
$H stop
command -v claude
mkdir -p test-results/input
cat > test-results/input/o-config.toml <<EOF
notify_sound = false
notify_bounce = false
confirm_quit = false
scrollback = 5000

[tasks]
agent = "claude"
agent_args = "--model haiku"
worktrees_dir = "$D/wt"
allow_task_commands = true
EOF
$H start --config test-results/input/o-config.toml; sleep 2; $H raise
mkdir -p $D/fx; P=$D/fx/proj
git init -q -b main $P; printf 'uno\n' > $P/a.txt
git -C $P config user.name qa; git -C $P config user.email qa@example.invalid
git -C $P add .; git -C $P commit -q -m "chore: inicio"
git init -q --bare $D/fx/origin.git
git -C $P remote add origin $D/fx/origin.git; git -C $P push -q -u origin main
$H cli open $P; sleep 1
PP=$($H cli panes --json | python3 -I -c 'import json,sys; print([p["pane"] for p in json.load(sys.stdin)["panes"] if p["workspace"]=="proj" and not p.get("task")][0])')
```
PASS: `proj` queda abierto en `$PP`, con `claude` disponible en el `PATH` y
`allow_task_commands = true` en `test-results/input/o-config.toml`.

### O1 Prompt inicial tras la pantalla de confianza
Continúa desde O0. Crea y lanza una tarea con worktree desde la lista para que
la vista cambie a la tarea; como el worktree es una carpeta nueva, Claude muestra
la pantalla de confianza («Trust this repository?») antes de recibir el prompt.
La opción marcada es «No, exit»: acéptala bajando una opción y enviando Enter al
pane (`cli send`), ya que `cli key` no llega al proceso dentro del pane.
```sh
$H cli key cmd+l; sleep 0.5
$H cli key n; $H cli type "Saludo O1"; $H cli key tab
$H cli type "Responde exactamente: OK_O1"; $H cli key enter; sleep 0.5
$H cli key l; sleep 6
$H cli agents --json
$H cli task list --pane $PP --json
$H snapshot o1-confianza
TP1=$($H cli panes --json | python3 -I -c 'import json,sys; print([p["pane"] for p in json.load(sys.stdin)["panes"] if p.get("task")=="Saludo O1"][0])')
$H cli send --pane $TP1 $'\e[B'; sleep 0.4; $H cli send --pane $TP1 $'\r'
sleep 4
$H cli agents --json
$H snapshot o1-prompt
```
PASS: antes de aceptar, `$H cli agents --json` muestra `$TP1` en `blocked`,
`$H cli task list --pane $PP --json` muestra «Saludo O1» en `necesita input` y
`o1-confianza` muestra la pantalla de confianza. Tras aceptarla, Claude pasa a `working` (y después a `idle` con su respuesta en
`o1-prompt`) trabajando el prompt inicial de la tarea.

### O2 Lanzar sin worktree
Continúa desde O1. Crea y lanza una tarea con `--no-worktree` mediante
`hw task new` y comprueba que arranca en la raíz del proyecto sin ejecutar `git`.
Si `$D/fx/proj` muestra la pantalla de confianza por ser carpeta nueva para
Claude, acéptala como en O1.
```sh
LOG0=$($H log 500 | wc -l | tr -d ' ')
$H cli task new --pane $PP --title "Sin worktree O2" --description "Indica tu cwd y responde OK_O2" --no-worktree --launch
sleep 3
TP2=$($H cli panes --json | python3 -I -c 'import json,sys; print([p["pane"] for p in json.load(sys.stdin)["panes"] if p.get("task")=="Sin worktree O2"][0])')
$H cli focus --pane $TP2; sleep 1
$H cli panes --json | python3 -I -c 'import json,sys; print([(p["pane"], p["cwd"], p.get("task")) for p in json.load(sys.stdin)["panes"] if p["pane"]=='"$TP2"'])'
git -C $P worktree list
git -C $P branch --list
$H log 500 | tail -n +$((LOG0 + 1)) | grep -E 'git |worktree|fetch' || true
# Si cli agents --json muestra $TP2 en blocked por la pantalla de confianza:
$H cli agents --json
# $H cli send --pane $TP2 $'\e[B'; sleep 0.4; $H cli send --pane $TP2 $'\r'; sleep 4
sleep 4
$H snapshot o2-sin-worktree
```
PASS: `cli panes --json` muestra como `cwd` de `$TP2` la raíz del proyecto
(`…/fx/proj`); `git worktree list` sigue con un único worktree (el de O1, sin
ninguno para «Sin worktree O2») y `git branch --list` no crea ninguna rama nueva;
el log desde `LOG0` no registra comandos `git fetch` ni `git worktree`; y Claude
trabaja el prompt en `o2-sin-worktree` (`working` / respuesta).

### O3 `⌘←`/`⌘→` con Claude enfocado
Continúa desde O2 (entra desde la lista de tareas a «Saludo O1» para que la lista
quede en el historial de lugares antes de la tarea). Con el pane de Claude `$TP1`
enfocado y en su prompt de entrada, navega atrás (`cmd+left`) y adelante
(`cmd+right`).
```sh
$H cli key cmd+l; sleep 0.5
# Asegúrate en snapshot o con j/k de que «Saludo O1» está seleccionada antes de enter
$H cli key enter; sleep 0.5
$H snapshot o3-antes
$H cli panes --json | python3 -I -c 'import json,sys; print([(p["pane"], p["focused"], p.get("task")) for p in json.load(sys.stdin)["panes"] if p["focused"] or p["visible"]])'
$H cli key cmd+left; sleep 0.5
$H snapshot o3-lista
$H cli key cmd+right; sleep 0.5
$H snapshot o3-vuelta
$H cli panes --json | python3 -I -c 'import json,sys; print([(p["pane"], p["focused"], p.get("task")) for p in json.load(sys.stdin)["panes"] if p["focused"] or p["visible"]])'
```
PASS: `cmd+left` vuelve a la lista de tareas (`o3-lista`), `cmd+right` regresa
a «Saludo O1» con `$TP1` enfocado (`o3-vuelta`), y el prompt de entrada de
Claude no recibe caracteres ni secuencias de escape entre `o3-antes` y
`o3-vuelta`. (Nota: `cli key` prueba la ruta IPC de la app; para verificar
además la intercepción de eventos reales de teclado de macOS sobre Claude,
pulsar físicamente `⌘←` y `⌘→` con el pane enfocado.)

### O4 Reanudar la tab principal
Continúa sobre «Saludo O1» (con una respuesta previa de Claude en `$TP1` y el
agente en reposo). Cierra la tab principal (`cmd+w`) y, en la vista de la tarea
sin tabs, pulsa `a` («Iniciar agente»).
```sh
$H cli key cmd+w; sleep 0.5
$H snapshot o4-sin-tabs
$H cli key a; sleep 4
$H snapshot o4-iniciar-agente
$H cli panes --json | python3 -I -c 'import json,sys; print([(p["pane"], p["cwd"], p.get("task")) for p in json.load(sys.stdin)["panes"] if p.get("task")=="Saludo O1"])'
```
**Nota:** «Iniciar agente» abre una conversación nueva a propósito. La anterior
queda en la ficha de la tarea (E4.7) y se retoma con un clic. Como O0 no instala
los hooks (editarían `~/.claude`), aquí Claude no reporta su sesión: retomarla
desde la ficha se prueba en Q5 y Q8.

PASS: al cerrar con `cmd+w` aparece la vista sin tabs (`o4-sin-tabs`) con
«Iniciar agente», y `a` abre una tab nueva de Claude en el worktree de «Saludo
O1».

### O5 Descripción del modal
Respalda el portapapeles según el §0, pega una descripción de varias líneas en el
modal de nueva tarea (`cmd+v`) y restaura el portapapeles inmediatamente.
```sh
pbpaste > $D/clip.bak
trap 'pbcopy < $D/clip.bak' EXIT
printf 'primera línea\nsegunda línea\ntercera línea' | pbcopy
$H cli key cmd+l; sleep 0.5
$H cli key n; $H cli type "Pegado multilínea"; $H cli key tab
$H cli key cmd+v; sleep 0.3
$H snapshot o5-modal-pegado
$H cli key enter; sleep 0.5
pbcopy < $D/clip.bak
trap - EXIT
ID5=$($H cli task list --pane $PP --json | python3 -I -c 'import json,sys; print([t["id"] for t in json.load(sys.stdin) if t["title"]=="Pegado multilínea"][0])')
$H cli task show $ID5 --json
```
- **Teclas muertas (tildes):** `cli key` y `cli type` no pasan por la composición
  de teclado de macOS (`NSTextInputClient` / `Ime::Preedit`), así que las
  teclas muertas (`´` + `a`, `¨` + `u`, `~` + `n`) no pueden simularse con el
  arnés. Marcar esa subprueba como **BLOCKED** y anotar en el reporte que la
  persona las usa a diario (salvo confirmación manual de que ya escribe tildes
  sin problemas).

PASS (pegado): `$H cli task show $ID5 --json` conserva literalmente los dos
saltos de línea (`"primera línea\nsegunda línea\ntercera línea"` en
`description`) y el portapapeles original queda restaurado.

### O6 Preautorización (E2.3)
Comprueba `allow_task_commands = true` (preautoriza `hw task pr`, `done`, `list`,
`show` y `wait`; `hw task new` sigue pidiendo permiso) y luego
`allow_task_commands = false`.
```sh
# 1) allow_task_commands = true: hw task done corre sin pedir permiso.
$H cli task new --pane $PP --title "Preauth O6" --description 'Ejecuta exactamente en Bash: hw task done --summary "listo"' --launch
sleep 4
ID6=$($H cli task list --pane $PP --json | python3 -I -c 'import json,sys; print([t["id"] for t in json.load(sys.stdin) if t["title"]=="Preauth O6"][0])')
TP6=$($H cli panes --json | python3 -I -c 'import json,sys; print([p["pane"] for p in json.load(sys.stdin)["panes"] if p.get("task")=="Preauth O6"][0])')
$H cli focus --pane $TP6; sleep 0.5
$H cli send --pane $TP6 $'\r'                  # acepta pantalla de confianza del worktree nuevo
$H cli task wait $ID6 --timeout 60
$H cli task show $ID6 --json
$H snapshot o6-done-sin-permiso

# 2) hw task new siempre pide permiso incluso con allow_task_commands = true.
$H cli send --pane $TP6 'Ejecuta exactamente en Bash: hw task new --title "Subtarea O6"'; sleep 0.2
$H cli send --pane $TP6 $'\r'
sleep 6
$H cli agents --json                            # debe aparecer blocked pidiendo permiso
$H snapshot o6-new-pide-permiso
$H cli send --pane $TP6 $'\x1b'                 # cancela la petición de permiso en Claude
sleep 1

# 3) allow_task_commands = false: recargar config, reiniciar el agente de la tarea y pedir hw task done.
python3 -I -c 'import sys; p=sys.argv[1]; s=open(p).read().replace("allow_task_commands = true","allow_task_commands = false"); open(p,"w").write(s)' test-results/input/o-config.toml
cp test-results/input/o-config.toml $D/cfg/heavyweight/config.toml
$H cli key cmd+shift+r; sleep 0.5
$H log 30 | grep "Configuración recargada"
$H cli key cmd+w; sleep 0.5                     # cierra la tab (si está trabajando, cmd+w otra vez)
$H cli key a; sleep 4                           # vuelve a lanzar Claude leyendo allow_task_commands = false
TP6B=$($H cli panes --json | python3 -I -c 'import json,sys; print([p["pane"] for p in json.load(sys.stdin)["panes"] if p.get("task")=="Preauth O6"][0])')
$H cli send --pane $TP6B 'Ejecuta exactamente en Bash: hw task done --summary "sin preauth"'; sleep 0.2
$H cli send --pane $TP6B $'\r'
sleep 6
$H cli agents --json                            # debe aparecer blocked pidiendo permiso para hw task done
$H snapshot o6-done-pide-permiso
$H cli send --pane $TP6B $'\x1b'

# Restaurar allow_task_commands = true para las pruebas siguientes.
python3 -I -c 'import sys; p=sys.argv[1]; s=open(p).read().replace("allow_task_commands = false","allow_task_commands = true"); open(p,"w").write(s)' test-results/input/o-config.toml
cp test-results/input/o-config.toml $D/cfg/heavyweight/config.toml
$H cli key cmd+shift+r; sleep 0.5
```
PASS:
1. Con `allow_task_commands = true`, tras aceptar la confianza de carpeta,
   Claude ejecuta `hw task done --summary "listo"` sin detenerse a pedir
   permiso y `hw task show $ID6 --json` muestra estado `para revisar` y
   `summary: "listo"`.
2. Con `allow_task_commands = true`, al pedir `hw task new` Claude se detiene en
   `blocked` pidiendo permiso (`o6-new-pide-permiso`).
3. Con `allow_task_commands = false`, tras recargar la config (`cmd+shift+r`) y
   volver a lanzar el agente en la tarea, Claude se detiene en `blocked`
   pidiendo permiso para `hw task done` (`o6-done-pide-permiso`).

### O7 Ficha de la tarea (E2.1)
Sobre una tarea con tabs y worktree («Saludo O1» o «Preauth O6»): prueba la
ficha como pestaña (`⌘I`, hint en modo navegación, `Esc`, `⌘1`), el estado del
agente mientras la ficha está abierta y el reposo.

**Nota sobre el arnés:** `hw-test.sh` no tiene comando de clic (`cli mouse` solo
mueve el puntero), por lo que el clic en el título de la barra y el clic en una
tab se verifican manualmente con el puntero (o se anotan aparte si la corrida es
solo por CLI). Asimismo, la letra del hint de la ficha en `cmd+j f` depende de
cuántos elementos precedan en el panel lateral (`Todas las tareas`, proyectos y
agentes listados): inspeccionar `o7-hints` para enviar su letra (por ejemplo `f`
sin agentes en la barra lateral, o `g` si hay 1 agente).
```sh
$H cli focus --pane $TP1; sleep 0.5
$H raise; sleep 0.5

# Abrir con ⌘I y cerrar con ⌘I
$H cli key cmd+i; sleep 0.5
$H snapshot o7-ficha-cmd-i
$H cli panes --json | python3 -I -c 'import json,sys; print([(p["pane"], p["visible"], p["focused"]) for p in json.load(sys.stdin)["panes"] if p["pane"]=='"$TP1"'])'
$H cli key cmd+i; sleep 0.5
$H snapshot o7-vuelta-cmd-i

# Abrir con hint de navegación (cmd+j f) y cerrar con Esc
$H cli key "cmd+j f"; sleep 0.5
$H snapshot o7-hints
# Sustituir <LETRA> por la etiqueta mostrada sobre el título de la tarea en o7-hints
$H cli key <LETRA>; sleep 0.5
$H snapshot o7-ficha-hint
$H cli key escape; sleep 0.5
$H snapshot o7-vuelta-esc

# Volver desde la ficha con ⌘1
$H cli key cmd+i; sleep 0.5
$H cli key cmd+1; sleep 0.5
$H snapshot o7-vuelta-cmd1

# Mientras la ficha está abierta, el agente sigue trabajando sin perder estado
$H cli send --pane $TP1 'Cuenta despacio del 1 al 5 explicando cada número'; sleep 0.2
$H cli send --pane $TP1 $'\r'; sleep 2
$H cli key cmd+i; sleep 0.5
$H cli agents --json
sleep 2
$H cli agents --json
$H snapshot o7-ficha-agente-trabajando

# Esperar a que Claude vuelva a reposo (idle) antes de medir el reposo de la ficha.
# Ningún agente de la instancia puede estar en `working` (el spinner de la barra
# lateral dibuja a ~4 fps mientras cualquiera trabaja); si quedan tareas de
# pruebas anteriores trabajando, terminarlas, esperar a que pasen a reposo o
# medir en una tarea cuyo pane sea un shell sin agente.
for _ in $(seq 1 30); do
  st=$($H cli agents --json | python3 -I -c 'import json,sys; print(next((a["status"] for a in json.load(sys.stdin)["agents"] if a["pane"]=='"$TP1"'), "idle"))')
  [ "$st" != "working" ] && break
  sleep 1
done
$H raise; sleep 1
for i in 1 2 3; do $H metrics 10; done
$H cli key escape; sleep 0.5
```
PASS:
- Con la ficha abierta (`o7-ficha-cmd-i`, `o7-ficha-hint`), el título de la tarea
  en la barra se ve resaltado, ninguna tab está activa (`visible == false` en
  `panes --json`), no aparece el botón «Iniciar agente» y se muestra la ruta del
  worktree en los metadatos de la ficha.
- `⌘I`, `Esc` y `⌘1` vuelven a la terminal (`o7-vuelta-cmd-i`, `o7-vuelta-esc`,
  `o7-vuelta-cmd1`).
- Con Claude trabajando y la ficha abierta, `$H cli agents --json` mantiene el
  agente en `working` hasta que termina su respuesta.
- Con la ficha abierta y ningún agente de la instancia en `working` (terminar o
  esperar a cualquier agente de pruebas anteriores, o medir sobre una tarea con
  shell sin agente, ya que el spinner de la barra lateral dibuja a ~4 fps
  mientras cualquiera trabaja), la mediana de `$H metrics 10` cumple los
  umbrales del bloque A: `frames == 0`, `cpu_pct <= 0.5`,
  `idle_wakeups_per_s <= 2`, `threads <= 8`, `zombies == 0`, `occluded == false`.
  Referencia: con la ficha abierta y sin agentes, 0 frames y 0 wake-ups en 10 s.

### O8 Ruta del worktree en la barra (E2.2)
Continúa desde O7. Lanza una tarea con título largo para asegurar que la ruta
del worktree exceda los 200 pt de la barra y comprueba la ruta mostrada a la
derecha en la tarea con worktree y en la tarea principal del proyecto.
```sh
$H cli task new --pane $PP --title "Ruta larga para verificar recorte en la barra E2" --launch
sleep 4
TP8=$($H cli panes --json | python3 -I -c 'import json,sys; print([p["pane"] for p in json.load(sys.stdin)["panes"] if p.get("task")=="Ruta larga para verificar recorte en la barra E2"][0])')
$H cli focus --pane $TP8; sleep 0.5
$H snapshot o8-worktree
$H cli focus --pane $PP; sleep 0.5
$H snapshot o8-principal
```
PASS: en `o8-worktree`, la derecha de la barra muestra la ruta del worktree
recortada por el inicio con `…` (p. ej. `…/wt/proj/ruta-larga-para-…`); en
`o8-principal`, muestra la raíz del proyecto (`…/fx/proj` o completa si cabe).

### O9 Worktree y fetch en un repo grande
Crea un repositorio sintético grande local (~20 000 archivos y un `origin` bare
local con commits nuevos para que `git fetch` transfiera objetos), lanza una
tarea con worktree y mide la capacidad de respuesta de la UI mientras corren
`git fetch` y `git worktree add`.
```sh
G=$D/fx/grande; GO=$D/fx/grande-origin.git; G2=$D/fx/grande-push
rm -rf $G $GO $G2
git init -q -b main $G
git -C $G config user.name qa; git -C $G config user.email qa@example.invalid
python3 -I -c '
import os, sys
root = sys.argv[1]
for d in range(200):
    sub = os.path.join(root, f"dir_{d:03d}")
    os.makedirs(sub, exist_ok=True)
    for f in range(100):
        with open(os.path.join(sub, f"f_{f:03d}.txt"), "w") as fp:
            fp.write(f"archivo {d}-{f}\n" * 8)
' $G
git -C $G add .
git -C $G commit -q -m "chore: 20k archivos"
git clone -q --bare $G $GO
git -C $G remote add origin $GO
git -C $G fetch -q origin
git -C $G branch -u origin/main main

# Empujar commits nuevos al bare desde un clon auxiliar para que fetch trabaje
git clone -q $GO $G2
git -C $G2 config user.name qa; git -C $G2 config user.email qa@example.invalid
python3 -I -c '
import os, sys
root = sys.argv[1]
for i in range(2000):
    with open(os.path.join(root, f"dir_{i%200:03d}", f"extra_{i:04d}.txt"), "w") as fp:
        fp.write(f"extra {i}\n" * 20)
' $G2
git -C $G2 add .
git -C $G2 commit -q -m "feat: 2k archivos adicionales"
git -C $G2 push -q origin main
rm -rf $G2

$H cli open $G; sleep 1
GP=$($H cli panes --json | python3 -I -c 'import json,sys; print([p["pane"] for p in json.load(sys.stdin)["panes"] if p["workspace"]=="grande" and not p.get("task")][0])')
$H cli key cmd+l; sleep 0.5
$H cli key n; $H cli type "Repo grande O9"; $H cli key enter; sleep 0.5
$H cli key l                                    # inicia git fetch y git worktree add en segundo plano
sleep 0.3
$H cli task list --pane $GP --json
$H snapshot o9-preparando
python3 -I - <<'PY'
import os, socket, time
path = f"/tmp/hw-test-{os.environ['USER']}/gt.sock"
lat = []
for _ in range(20):
    t = time.time(); s = socket.socket(socket.AF_UNIX); s.connect(path)
    s.sendall(b'{"cmd":"ping"}\n'); s.recv(100); s.close()
    lat.append((time.time() - t) * 1000); time.sleep(0.2)
lat.sort(); print("ping ms: mediana %.1f  p95 %.1f  max %.1f" % (lat[10], lat[18], lat[-1]))
PY
# Esperar a que termine git worktree add (hasta 30 s)
for _ in $(seq 1 60); do
  st=$($H cli task list --pane $GP --json | python3 -I -c 'import json,sys; print(next((t["state"] for t in json.load(sys.stdin) if t["title"]=="Repo grande O9"), ""))')
  [ "$st" != "preparando" ] && break
  sleep 0.5
done
$H cli task list --pane $GP --json
git -C $G worktree list
$H stop
rm -rf $G $GO $D/wt/grande
```
PASS: mientras corren `git fetch` y `git worktree add`, el estado de «Repo
grande O9» es `"preparando"` en `cli task list --json` (y la fila en
`o9-preparando` muestra `preparando…`), `ping` responde sin bloqueos (p95
`<= 50 ms`) y la tarea termina lanzada (`state` pasa de `"preparando"` a
`necesita input`, `trabajando` o `en reposo`, con el worktree listado en
`git worktree list`).

## Bloque P: Modal de configuración (E3)

Prueba la edición completa desde el modal de configuración (`⌘,`): preservación
de comentarios, claves desconocidas y `[keys]` en `config.toml`, campos
numéricos (flechas, coma decimal, rango y zoom `⌘+`), texto con validación y
comillas/barras invertidas, listas desplegables, límite de tareas de agentes,
colores, sección de atajos, archivo con error, reposo y fuente grande de UI.

Se opera con `$H cli key …` y `$H cli type '…'`, y se verifica leyendo
`$C` (`/tmp/hw-test-$USER/cfg/heavyweight/config.toml`) y con `$H snapshot`.
No usa el portapapeles. Cada prueba que navega a otra sección vuelve a
`Agentes` antes de cerrar con `escape` para que la siguiente parta de un estado
conocido (`settings_section` se recuerda mientras la app sigue abierta).

### P0 Preparación
Inicia una instancia limpia con una configuración inicial que incluye
comentarios propios (de cabecera, de sección y en línea), una clave desconocida
y una tabla `[keys]` con un atajo personalizado, y guarda una marca de esas
líneas para comprobar al final del bloque que se conservaron sin cambios.
```sh
H=./scripts/hw-test.sh; D=/tmp/hw-test-$USER; C=$D/cfg/heavyweight/config.toml
$H stop; mkdir -p test-results/input
cat > test-results/input/p-config.toml <<'EOF'
# comentario propio P0: cabecera
notify_sound = false
notify_bounce = false
confirm_quit = false
scrollback = 5000 # comentario en linea
font_size = 14.0
ui_font_size = 13.0
clave_desconocida = "valor_p0"

[keys]
# comentario en keys
"cmd+k" = "none"

[tasks]
# comentario en tasks
agent = "claude"
worktrees_dir = "~/heavyweight-worktrees"
base = "origin/main"
EOF
$H start --config test-results/input/p-config.toml; sleep 2; $H raise
grep -E '^(#|clave_desconocida|\[keys\]|"cmd\+k"|scrollback)' "$C" > test-results/input/p0-marca.txt
cat test-results/input/p0-marca.txt
```
PASS: la instancia arranca en limpio y `p0-marca.txt` registra los 4
comentarios, `clave_desconocida = "valor_p0"`, `[keys]` y `"cmd+k" = "none"`.

### P1 Número
Continúa desde P0 en `Agentes`. Baja cuatro secciones a `Apariencia` y pasa a
`Tamaño de la fuente` (`font_size`, fila 1: 1 `down`). Prueba `←`/`→`, escritura
con coma decimal, valor fuera de rango y conservación del zoom `⌘+` al cambiar
`Tamaño de la interfaz` (`ui_font_size`, fila 3: 3 `down`).
```sh
$H cli key 'cmd+,' cmd+down cmd+down cmd+down cmd+down down; sleep 0.3
$H cli key right; sleep 0.3; grep -E '^font_size' "$C"
$H cli key left; sleep 0.3; grep -E '^font_size' "$C"

# Coma decimal (15,5)
$H cli key enter cmd+a backspace; $H cli type '15,5'; $H cli key enter; sleep 0.3
grep -E '^font_size' "$C"

# Fuera de rango (6..72): no cambia config.toml y muestra el error
$H cli key enter cmd+a backspace; $H cli type '99'; $H cli key enter; sleep 0.3
$H snapshot p1-numero-error
grep -E '^font_size' "$C"
$H cli key escape; sleep 0.2
$H cli key enter cmd+a backspace; $H cli type '14'; $H cli key enter; sleep 0.2
$H cli key escape; sleep 0.2

# Zoom temporal ⌘+ conservado al cambiar otra opción
$H cli stats | grep -E '"cell_h"'
$H cli key "cmd+= cmd+="; sleep 0.3
$H cli stats | grep -E '"cell_h"'
$H cli key 'cmd+,' down down down right left cmd+up cmd+up cmd+up cmd+up escape; sleep 0.3
$H cli stats | grep -E '"cell_h"'
grep -E '^(font_size|ui_font_size)' "$C"
$H cli key cmd+0; sleep 0.3
$H cli stats | grep -E '"cell_h"'
```
PASS: `right` sube a `15.0` y `left` vuelve a `14.0`; `15,5` guarda
`font_size = 15.5`; `99` mantiene `font_size = 15.5` en `$C` y muestra `Entre 6 y 72`
en `p1-numero-error`; `cmd+= cmd+=` agranda `cell_h`, ese `cell_h` se mantiene
tras cambiar `ui_font_size` en el modal (con `font_size = 14.0` intacto en `$C`)
y `cmd+0` lo devuelve al valor inicial.

### P2 Texto
Continúa desde P1 en `Agentes`. En `Tareas` (`cmd+down`), prueba `Carpeta de
worktrees` (`worktrees_dir`, fila 1: 1 `down`) inválida, válida con comillas y
barra invertida, `Esc` descartando cambios y `Rama base` (`base`, fila 2: 1
`down` más) vacía; luego en `General` (`cmd+up cmd+up`), `Shell` (`shell`, fila
0) con una ruta que no existe.
```sh
$H cli key 'cmd+,' cmd+down down; sleep 0.3

# Carpeta de worktrees inválida
$H cli key enter cmd+a backspace; $H cli type 'relativa/wt'; $H cli key enter; sleep 0.3
$H snapshot p2-worktrees-error
grep -E '^worktrees_dir' "$C"
$H cli key escape; sleep 0.2

# Válida con comillas y barra invertida
$H cli key enter cmd+a backspace; $H cli type '/tmp/wt-"a"\b'; $H cli key enter; sleep 0.3
grep -E '^worktrees_dir' "$C"

# Esc descarta una edición sin confirmar
$H cli key enter cmd+a backspace; $H cli type '/tmp/descartado'; $H cli key escape; sleep 0.3
grep -E '^worktrees_dir' "$C"

# Rama base vacía
$H cli key down enter cmd+a backspace enter; sleep 0.3
$H snapshot p2-rama-vacia
grep -E '^base' "$C"
$H cli key escape; sleep 0.2

# Shell que no existe (General, fila 0)
$H cli key cmd+up cmd+up enter cmd+a backspace; $H cli type '/ruta/que/no/existe/shell'; $H cli key enter; sleep 0.3
$H snapshot p2-shell-error
grep -E '^shell' "$C" || true
$H cli key escape cmd+down escape; sleep 0.2
```
PASS: `p2-worktrees-error` muestra `Usa una ruta completa o que empiece con ~/`
sin tocar `$C`; la ruta válida queda guardada como
`worktrees_dir = "/tmp/wt-\"a\"\\b"`; `escape` descarta `/tmp/descartado`;
`p2-rama-vacia` muestra `No puede quedar vacía` con `base = "origin/main"`
intacto; `p2-shell-error` muestra `No es la ruta de un programa ejecutable` sin
agregar `shell` a `$C`.

### P3 Lista
Continúa desde P2 en `Agentes`. En `Apariencia` (`cmd+down` cuatro veces), abre la
lista de `Fuente de la terminal` (`font_family`, fila 0), elige otra fuente con
una letra (`m` vía `cli key`) y `↩`, comprueba la fuente nueva en el log y prueba
`Esc` sin cambiar; luego vuelve a `Agentes` (`cmd+up` cuatro veces) y prueba el
`Agente` del perfil predeterminado (fila 2) y `Esc` sin cambiar.
```sh
$H cli key 'cmd+,' cmd+down cmd+down cmd+down cmd+down; sleep 0.3
$H cli key space m enter; sleep 0.5
grep -E '^font_family' "$C"
$H log 30 | grep 'celda .* fuente'

# Esc sin cambiar la fuente
$H cli key space down escape; sleep 0.3
grep -E '^font_family' "$C"

# Agente del perfil predeterminado (Agentes, fila 2) y Esc sin cambiar
$H cli key cmd+up cmd+up cmd+up cmd+up down down; sleep 0.3
$H cli key space down enter; sleep 0.3
grep -E '^agent =' "$C"
$H cli key space down escape; sleep 0.3
grep -E '^agent =' "$C"
$H cli key space home enter escape; sleep 0.3
grep -E '^agent =' "$C"
```
PASS: `font_family` cambia en `$C` y el log muestra `celda … fuente …` con la
fuente elegida; `Esc` deja intacto `font_family`; en `Agentes`, `agent` cambia
al segundo agente, `Esc` no lo modifica y `home enter` vuelve a `agent = "claude"`.

### P4 Límite
Reutiliza el repositorio `$D/fx/proj` y el `claude` simulado de **N0** (sin
repetir su preparación: si `$D/fx/proj` no existe todavía, créalo antes según N0
sin modificar `$C`). Abre `$D/fx/proj` en la instancia actual, navega a
`Tareas` (`cmd+down`) → `Limitar tareas lanzadas por agentes` (`max_agent_tasks`,
fila 4: 4 `down`), enciende el límite, bájalo a `0`, comprueba que
`hw task new --launch` lo rechaza y apágalo.
```sh
$H cli open $D/fx/proj; sleep 1
PP=$($H cli panes --json | python3 -I -c 'import json,sys; print([p["pane"] for p in json.load(sys.stdin)["panes"] if p["workspace"]=="proj" and not p.get("task")][0])')
$H cli key 'cmd+,' cmd+down down down down down; sleep 0.3

# Encender (5), cambiar (4 -> 0)
$H cli key space; sleep 0.3; grep -E '^max_agent_tasks' "$C"
$H cli key left; sleep 0.2; grep -E '^max_agent_tasks' "$C"
$H cli key left left left left; sleep 0.3; grep -E '^max_agent_tasks' "$C"

# max_agent_tasks = 0 rechaza hw task new --launch
rc=0; $H cli task new --pane $PP --title "Rechazada P4" --launch || rc=$?; echo "codigo=$rc"
$H cli task list --pane $PP

# Apagar: la clave desaparece y los comentarios de [tasks] siguen
$H cli key space; sleep 0.3
grep -E 'max_agent_tasks|comentario en tasks' "$C"
$H cli key cmd+up escape; sleep 0.2
```
PASS: al encender aparece `max_agent_tasks = 5`, baja a `4` y luego a `0`; con
`max_agent_tasks = 0`, `hw task new --launch` falla (`codigo != 0`, `máximo 0`)
sin crear la tarea en `task list`; al apagar, `max_agent_tasks` desaparece de
`$C` y `# comentario en tasks` se conserva.

### P5 Color
Continúa desde P4 en `Agentes`. Ve a `Apariencia` (`cmd+down` cuatro veces) y baja
7 filas hasta `Color de acento` (`accent`, fila 7). Prueba un hex válido sin
`#`, uno inválido y dejarlo vacío para quitar la clave.
```sh
$H cli key 'cmd+,' cmd+down cmd+down cmd+down cmd+down down down down down down down down; sleep 0.3

# Válido sin #
$H cli key enter cmd+a backspace; $H cli type 'ff5500'; $H cli key enter; sleep 0.3
grep -nE '^(\[colors\]|accent)' "$C"
$H snapshot p5-color-valido

# Inválido
$H cli key enter cmd+a backspace; $H cli type '12345'; $H cli key enter; sleep 0.3
$H snapshot p5-color-error
grep -E '^accent' "$C"
$H cli key escape; sleep 0.2

# Vacío: quita la clave
$H cli key enter cmd+a backspace enter; sleep 0.3
grep -E '^accent' "$C" || true
$H snapshot p5-color-vacio
$H cli key cmd+up cmd+up cmd+up cmd+up escape; sleep 0.2
```
PASS: `ff5500` guarda `accent = "#ff5500"` bajo `[colors]` y se refleja en
`p5-color-valido`; `12345` muestra `Escribe un color como #61afef` en
`p5-color-error` sin cambiar `$C`; vacío elimina la clave `accent` de `$C` y
`p5-color-vacio` recupera el acento del tema.

### P6 Atajos
Continúa desde P5 en `Agentes`. Abre la sección `Atajos` (`cmd+up cmd+up`),
desplázate dentro de ella, cambia de sección y vuelve para comprobar que
`config.toml` no cambia. **No pulsar `enter` ni `space` en `Atajos`**: abrirían
`config.toml` en el editor configurado en macOS.
```sh
cp "$C" "$C.p6"
$H cli key 'cmd+,' cmd+up cmd+up; sleep 0.3
$H snapshot p6-atajos-inicio
$H cli key pagedown pagedown; sleep 0.3
$H snapshot p6-atajos-scroll
$H cli key cmd+down; sleep 0.3
$H cli key cmd+up; sleep 0.3
$H cli key cmd+down cmd+down escape; sleep 0.2
diff -u "$C.p6" "$C" && rm -f "$C.p6"
```
PASS: `p6-atajos-inicio` muestra la sección `Atajos` (incluidos los atajos de
`[keys]` y `[agent_keys]`), `p6-atajos-scroll` aparece desplazada hacia abajo y
`diff -u` no muestra diferencias en `$C`.

### P7 Archivo con error
Continúa desde P6 en `Agentes`. Agrega una línea inválida (`font_size = `) a
`$C`, verifica que el modal muestre la franja ámbar y no modifique el archivo, y
comprueba que al corregirlo y reabrir el modal (o volver a enfocar la ventana)
todo vuelve a funcionar.
```sh
cp "$C" "$C.ok"
printf 'font_size = \n' >> "$C"
$H cli key 'cmd+,'; sleep 0.5
$H snapshot p7-error
cp "$C" "$C.err"
$H cli key down space down enter; sleep 0.3
diff -u "$C.err" "$C"

# Corregir el archivo y reabrir el modal
mv "$C.ok" "$C" && rm -f "$C.err"
$H cli key escape 'cmd+,'; sleep 0.5
$H snapshot p7-recuperado
$H cli key down down down down down down space; sleep 0.3; grep -E '^resume_agents' "$C"
$H cli key space escape; sleep 0.2
```
PASS: `p7-error` muestra la franja `config.toml: error en la línea …`; las
teclas dentro del modal con error no alteran `$C` (`diff -u` sin diferencias);
tras corregir `$C` y reabrir el modal (`p7-recuperado`), la franja desaparece y
`resume_agents` vuelve a escribirse en `$C`.

### P8 Reposo
Reinicia con el mismo `$C` para limpiar memoria de capturas anteriores y mide
**antes de hacer capturas** (cada captura deja ~30 MB en `MALLOC_LARGE`) en
tres estados: modal abierto, campo en edición (`Modelo`, fila 3 de `Agentes`) y
lista abierta (`Perfil del revisor`, fila 0).
```sh
cp "$C" test-results/input/p8-config.toml
$H stop
$H start --keep-session --config test-results/input/p8-config.toml; sleep 2; $H raise; sleep 1

# 1) Modal abierto
$H cli key 'cmd+,'; sleep 0.5
for i in 1 2 3; do $H metrics 10; done

# 2) Campo en edición
$H cli key down down down enter; sleep 0.5
for i in 1 2 3; do $H metrics 10; done
$H cli key escape; sleep 0.3

# 3) Lista abierta
$H cli key up up up space; sleep 0.5
for i in 1 2 3; do $H metrics 10; done
$H cli key escape escape; sleep 0.3
```
PASS (mediana en los tres estados): `frames == 0`, `cpu_pct <= 0.5`,
`idle_wakeups_per_s <= 2`, `threads <= 8`, `zombies == 0`, `occluded == false`.

### P9 Letra grande
Continúa desde P8 en `Agentes`. En `Apariencia` (`cmd+down` cuatro veces), cambia
`Tamaño de la interfaz` (`ui_font_size`, fila 3: 3 `down`) a `32`, toma una
captura para verificar que ningún texto se pisa y vuelve a `13` desde el modal;
por último comprueba que los comentarios, la clave desconocida y `[keys]` de P0
siguen idénticos en `$C`.
```sh
$H cli key 'cmd+,' cmd+down cmd+down cmd+down cmd+down down down down; sleep 0.3
$H cli key enter cmd+a backspace; $H cli type '32'; $H cli key enter; sleep 0.5
grep -E '^ui_font_size' "$C"
$H snapshot p9-letra-grande
$H cli key enter cmd+a backspace; $H cli type '13'; $H cli key enter; sleep 0.5
grep -E '^ui_font_size' "$C"
$H cli key escape; sleep 0.3
grep -E '^(#|clave_desconocida|\[keys\]|"cmd\+k"|scrollback)' "$C" | diff -u test-results/input/p0-marca.txt -
$H stop
```
PASS: `ui_font_size` pasa a `32.0`, `p9-letra-grande` no muestra textos
superpuestos ni cortados sobre controles vecinos, vuelve a `13.0` desde el
modal y `diff -u` contra `p0-marca.txt` termina sin diferencias.

## Bloque Q: Perfiles, agentes y conversaciones (E4)

Prueba los perfiles (`[profiles.*]`, `--profile`, modal y `⌘,`), el comando con
que se lanza y se retoma cada agente, las conversaciones guardadas en la tarea y
los estados que Heavyweight lee de la pantalla. Q1–Q7 y Q9 usan agentes falsos
que anotan sus argumentos; Q8 usa los reales.

**Reglas:** las de O0. Además, no ejecutar `hw integration install` con el `HOME`
real, no cambiar las cuentas ni los ajustes de ningún agente y no aceptar en
Antigravity «Yes, I trust this folder» (lo guarda en sus ajustes): en Q8, la
confianza se pasa solo a esa sesión. Un agente real que no esté instalado o sin
sesión iniciada es **BLOCKED**, no **FAIL**.

### Q0 Preparación
Crea agentes falsos (`claude`, `agy`, `codex`, `opencode` y `pi`) que anotan
`argv` y sus variables en `argv.jsonl` y se quedan leyendo la entrada, un shell
que los pone primero en el `PATH`, una configuración con un perfil por agente y
un repositorio de prueba con `origin` local.
```sh
H=./scripts/hw-test.sh; D=${HEAVYWEIGHT_TEST_DIR:-/tmp/hw-test-$USER}
C=$D/cfg/heavyweight/config.toml
FK=$PWD/test-results/input/q; mkdir -p "$FK"; rm -f "$FK/argv.jsonl"
for a in claude agy codex opencode pi; do
cat > "$FK/$a" <<EOF
#!/bin/sh
/usr/bin/python3 -I -c 'import json,os,sys; open(sys.argv[1],"a").write(json.dumps({"argv":sys.argv[2:],"env":{k:os.environ[k] for k in ("HEAVYWEIGHT_BIN","HEAVYWEIGHT_INSTRUCTIONS","OPENCODE_CONFIG_CONTENT") if k in os.environ}})+"\n")' "$FK/argv.jsonl" $a "\$@"
while read -r linea; do :; done
EOF
done
printf '#!/bin/sh\nPATH=%s:$PATH exec /bin/zsh -f "$@"\n' "$FK" > "$FK/zsh"
chmod +x "$FK"/*
cat > "$FK/config.toml" <<EOF
# comentario propio Q0
notify_sound = false
notify_bounce = false
confirm_quit = false
confirm_close_working = false
check_updates = false
resume_agents = true
shell = "$FK/zsh"

[tasks]
agent = "claude"
agent_args = "--model haiku --verbose"
worktrees_dir = "$D/wt"

[profiles.agy]
agent = "antigravity"
model = "gemini-4"
effort = "low"

[profiles.codex]
agent = "codex"
model = "gpt"
effort = "high"

[profiles.opencode]
agent = "opencode"
model = "p/m"

[profiles.pi]
agent = "pi"
model = "m"
effort = "low"
EOF
argv() { python3 -I -c 'import json,sys; [print(json.dumps(json.loads(l)["argv"],ensure_ascii=False)) for l in open(sys.argv[1])]' "$FK/argv.jsonl"; }
pane_of() { $H cli panes --json | T="$1" python3 -I -c 'import json,os,sys; print([p["pane"] for p in json.load(sys.stdin)["panes"] if (p.get("task") or "")==os.environ["T"] and (os.environ["T"] or p["workspace"]=="proj")][-1])'; }
estado() { $H cli agents | awk -v p="$1" '$1==p {print $3}'; }
hook() { local p=$1; shift; HEAVYWEIGHT_SOCKET=$D/gt.sock XDG_CONFIG_HOME=$D/cfg HEAVYWEIGHT_PANE_ID=$p ${HEAVYWEIGHT_BIN:-target/release/heavyweight} hook "$@"; }
$H stop; $H start --config "$FK/config.toml"; sleep 1; $H raise
P=$D/fx/proj; mkdir -p $D/fx; git init -q -b main $P; echo uno > $P/a.txt
git -C $P config user.name qa; git -C $P config user.email qa@example.invalid
git -C $P add .; git -C $P commit -q -m "chore: inicio"
git init -q --bare $D/fx/origin.git
git -C $P remote add origin $D/fx/origin.git; git -C $P push -q -u origin main
$H cli open $P; sleep 1; PP=$(pane_of "")
```
`hook PANE …` llama a `hw hook` como lo haría un agente de ese pane: el arnés
borra `HEAVYWEIGHT_PANE_ID` y no serviría.
PASS: la instancia arranca y `proj` queda abierto en `$PP`.

### Q1 Perfil con `--profile`
```sh
$H cli task new --pane $PP --title "Q1 base" --description "uno" --no-worktree --launch
$H cli task new --pane $PP --title "Q1 agy" --description "dos" --no-worktree --launch --profile agy
$H cli task new --pane $PP --title "Q1 nada" --profile nada; echo "código $?"
sleep 3; argv; $H cli task list --pane $PP --json
```
PASS: la primera lanza `claude` con `--model haiku --verbose`; la segunda, `agy`
con `--model gemini-4 --effort low`, y `task list --json` la muestra con
`"profile":"agy"`. La tercera no crea nada, lista los perfiles y sale con 1.

### Q2 Perfil en el modal de nueva tarea
```sh
$H cli key cmd+l; sleep 0.4; $H cli key n; $H cli type "Q2 modal"
$H cli key tab; $H cli key tab; $H cli key tab; $H cli key right; sleep 0.4
$H snapshot q2-modal; $H cli key enter; sleep 0.6; $H snapshot q2-lista
```
PASS: la fila `Perfil` empieza en «Predeterminado», `→` pasa al siguiente y la
ficha de la tarea muestra el perfil elegido. Con un solo perfil en
`config.toml`, la fila no aparece.

### Q3 Perfiles en `⌘,`
Parte de la tarea «Q1 agy», que usa el perfil `agy`. Las filas de `Agentes` son
«Perfil de las tareas», «Perfil del revisor», «Perfil», «Nombre», «Agente»,
«Modelo», «Esfuerzo» (si el agente lo tiene), «Argumentos extra» y «Borrar
perfil»; con el perfil predeterminado no salen «Nombre» ni «Borrar perfil».
«Perfil del refinador» no sale: solo uno de estos perfiles puede refinar.
```sh
k() { for t in "$@"; do $H cli key "$t"; sleep 0.1; done; }
perfiles() { grep -v '^$' $C | sed -nE '/^\[profiles\.(agy|veloz)\]/,/^effort/p;/^\[roles\]/,$p' | tr '\n' ' '; echo; }
k escape cmd+, ; sleep 0.4
k down down right down enter cmd+a; $H cli type "veloz"; k enter; sleep 0.3; perfiles
sleep 3; grep -c '"profile": "veloz"' $D/cfg/heavyweight/tasks.json
k enter cmd+a; $H cli type "codex"; k enter; sleep 0.3; $H snapshot q3-repetido; k escape
k down enter; sleep 0.2; k end enter; sleep 0.3; $H snapshot q3-aviso-pi; perfiles
k up up enter; sleep 0.2; k end enter; sleep 0.3; $H cli type "nuevo"; k enter; sleep 0.3
k up up up enter; sleep 0.2; k n enter; sleep 0.3; perfiles
k down down down down down down down down enter; sleep 0.2; $H snapshot q3-borrar; k enter; sleep 0.3; perfiles
head -1 $C; k escape
```
PASS: el renombre cambia la tabla de `$C` y las tareas (`grep` da 1); el nombre
repetido se ve en la fila («Ya hay un perfil con ese nombre») y no se guarda; al
elegir Pi se vacían modelo, esfuerzo y argumentos y la fila avisa que no pide
permisos; «Nuevo perfil…» crea una copia y abre su nombre; `[roles] task` pasa a
`nuevo`, y borrarlo pide confirmar («Borrar de verdad») y quita también
`[roles] task`. El comentario `# comentario propio Q0` sigue en la primera línea.

### Q4 Comando de cada agente
```sh
for a in agy codex opencode pi; do
  $H cli task new --pane $PP --title "Q4 $a" --description "Haz esto" --no-worktree --launch --profile $a; sleep 1.5
done
argv | tail -4; tail -4 "$FK/argv.jsonl" | cut -c1-600; ls -l $D/cfg/heavyweight/integrations
```
PASS: cada agente recibe su modelo, su esfuerzo (OpenCode no tiene) y el prompt
en un solo argumento. Las instrucciones llegan con la opción de cada uno: al
inicio del prompt en `agy`, `-c developer_instructions=…` en `codex`,
`HEAVYWEIGHT_INSTRUCTIONS` en `opencode` y `--append-system-prompt` en `pi`.
`codex` lleva tres hooks `-c hooks.…` con la ruta del binario de prueba. En
`integrations/` quedan `opencode.js`, `pi.ts` y `antigravity-permisos.json`, este
con permisos `-rw-------`.

### Q5 Conversaciones en la tarea
Simula los hooks de Claude, cierra su terminal y retoma la conversación desde la
ficha.
```sh
$H cli task new --pane $PP --title "Q5" --description "x" --no-worktree --launch; sleep 2
T5=$(pane_of "Q5"); S5=550e8400-e29b-41d4-a716-446655440005
printf '{"session_id":"%s","cwd":"%s"}' $S5 "$P" | hook $T5 prompt --agent claude --json
sleep 3; grep -c $S5 $D/cfg/heavyweight/tasks.json
$H cli focus --pane $T5; $H cli key cmd+w; sleep 1
$H cli key cmd+j; $H cli key f; sleep 0.3; $H snapshot q5-ficha
```
Escribe con `$H cli key` la etiqueta de la conversación, comprueba con `argv` el
comando y repítelo con la tab ya abierta (`cmd+i` muestra la ficha).
PASS: la ficha muestra «Conversaciones» con «Claude · Predeterminado» y su
antigüedad después de cerrar la terminal. La primera vez abre una tab nueva con
`claude --resume <id>` y el modelo del perfil; la segunda enfoca esa tab y no abre
otra. Con la app reiniciada con `--keep-session`, la conversación sigue en la
ficha. En una tarea terminada las filas no responden al clic.

### Q6 Permisos con un manifest propio
```sh
mkdir -p $D/cfg/heavyweight/agents
printf '{"permissions":{"allow":["command(ls)"],"deny":["command(rm)"],"ask":["command(git push)"]},"otra":1}' > "$FK/ajustes.json"
cat > $D/cfg/heavyweight/agents/prueba.toml <<EOF
name = "prueba"
process = ["prueba"]
working = []
blocked = []

[launch]
command = "agy"
prompt = ["-i", "{prompt}"]

[launch.permissions]
file = "$FK/ajustes.json"
allow = ["command(hw task list)"]
args = ["--settings", "{permissions}"]
EOF
printf '\n[profiles.prueba]\nagent = "prueba"\n' >> "$FK/config.toml"
$H stop; $H start --keep-session --open "" --config "$FK/config.toml"; sleep 1; PP=$(pane_of "")
ANTES=$(shasum "$FK/ajustes.json")
$H cli task new --pane $PP --title "Q6 bien" --description "x" --no-worktree --launch --profile prueba; sleep 2
argv | tail -1 | cut -c1-200; cat $D/cfg/heavyweight/integrations/prueba-permisos.json
[ "$ANTES" = "$(shasum "$FK/ajustes.json")" ] && echo "original intacto"
echo '{dañado' > "$FK/ajustes.json"
$H cli task new --pane $PP --title "Q6 mal" --description "x" --no-worktree --launch --profile prueba; sleep 2
argv | tail -1 | cut -c1-200; grep WARN $D/cfg/heavyweight/heavyweight.log | tail -2
```
PASS: la primera lleva `--settings` con el archivo combinado, que solo trae
`permissions`: conserva `ask` y `deny`, y suma `command(hw task list)` a `allow`.
El original no cambia.
Con el JSON dañado no se pasa `--settings`, el agente arranca igual y el log tiene
un `WARN`.

### Q7 Cuadros de permiso y turnos cancelados
```sh
cat > "$FK/pantalla.py" <<'EOF'
import sys

RAYA = "─" * 40
PANTALLAS = {
    "permiso": "Requesting permission for: touch /tmp/x\n\n> 1. Yes, once\n  2. No\n",
    "nada": "",
    "cancelado": f"  ⎿  Interrupted · What should Antigravity do instead?\n\n{RAYA}\n>\n{RAYA}\n",
}
for linea in sys.stdin:
    print("\x1b[2J\x1b[H" + PANTALLAS.get(linea.strip(), ""), flush=True)
EOF
q7() {
  $H cli new-tab --pane $PP >/dev/null; sleep 1; local t=$($H cli panes --json | python3 -I -c 'import json,sys; print(max(p["pane"] for p in json.load(sys.stdin)["panes"]))')
  $H run $t "stty -echo; HEAVYWEIGHT_AGENT=$1 python3 -I $FK/pantalla.py"; sleep 1.5
  hook $t working --agent $1 </dev/null; sleep 1; echo "$1 hook: $(estado $t)"
  for x in permiso nada cancelado; do $H cli send --pane $t $x; $H cli send --pane $t $'\r'; sleep 1.5; echo "$1 $x: $(estado $t)"; done
  hook $t working --agent $1 </dev/null; sleep 1; echo "$1 hook: $(estado $t)"
}
q7 antigravity; q7 claude
```
PASS con `antigravity`: `working`, `blocked` con el cuadro, `working` al borrarlo,
`idle` con el turno cancelado (`listo` si la tab no está a la vista) y `working`
con el hook siguiente. Con `claude` las mismas pantallas no cambian nada: siempre
`working`.

### Q8 Agentes reales
Con el agente real en el `PATH`, un modelo económico y los hooks declarados solo
en el proyecto de prueba (o en el comando), lanza una tarea que ejecute
`hw task list --json`, cree un archivo y la cierre con `hw task done`. Reinicia
con `--keep-session` y, después, cierra la terminal y retoma desde la ficha.
PASS por agente: la tarea queda `para revisar` con su commit, el estado pasa por
`working` e `idle`, al reiniciar retoma la misma conversación, y desde la ficha
también. Incluye la reanudación de Claude Code que quedó pendiente en O4.

### Q9 Reposo
Tras Q5, con la ficha de la tarea a la vista y, después, con `⌘,` abierto en
Agentes:
```sh
$H cli key escape escape; sleep 3; $H metrics 15; $H cli key cmd+,; sleep 3; $H metrics 15
```
PASS: 0 fps, CPU ≤ 0,5 % y ≤ 2 wake-ups/s en ambos casos.

## Bloque R: Backlog: captura, tipo, orden y refinar (E5)

Prueba la captura rápida (`⌘⇧N`), la edición, el tipo de tarea, el filtro y el
orden manual de pendientes, la compatibilidad con `tasks.json` anterior, el
refinador en modo de solo lectura (simulado en R5–R6 y real en R7) y la ficha
larga en reposo.

**Reglas:** las de Q0. R7 usa Claude real; sin sesión iniciada es **BLOCKED**, no
**FAIL**. Aceptar la confianza solo en el proyecto de prueba.

### R0 Preparación
Crea un agente `claude` falso que anota `argv` y `cwd` en `argv.jsonl`, un
shell que lo pone primero en el `PATH`, una configuración con los perfiles `agy`
y `refi` (este con `args = "--verbose"`), `[roles] refiner = "refi"` y
`agent_args = "--dangerously-skip-permissions"`, y dos repositorios `uno` y `dos`
con `origin` local.

`tasks.json` se guarda con unos 2 s de retraso: esperar 3 s (`sleep 3`) antes de
llamar a `tareas` tras un cambio en la app.
```sh
H=./scripts/hw-test.sh; D=${HEAVYWEIGHT_TEST_DIR:-/tmp/hw-test-$USER}
T=$D/cfg/heavyweight/tasks.json
FK=$PWD/test-results/input/r
pane_of() { $H cli panes --json | python3 -I -c 'import json,sys; t=sys.argv[1]; print([p["pane"] for p in json.load(sys.stdin)["panes"] if (p.get("task") or "")==t][0])' "$1"; }
pane_ws() { $H cli panes --json | python3 -I -c 'import json,sys; t=sys.argv[1]; print([p["pane"] for p in json.load(sys.stdin)["panes"] if p["workspace"]==t and not p.get("task")][0])' "$1"; }
tareas() { python3 -I -c 'import json,sys; d=json.load(open(sys.argv[1]));
def w(o):
    if isinstance(o,dict):
        if "title" in o and "status" in o: yield o
        else:
            for v in o.values(): yield from w(v)
    elif isinstance(o,list):
        for v in o: yield from w(v)
for t in w(d): print(json.dumps({k:t.get(k) for k in ("id","title","kind","order","status","branch","profile","original","proposal","refine_tab")},ensure_ascii=False))' "$T"; }
argv() { cut -c1-3000 "$FK/argv.jsonl"; }

$H stop; mkdir -p "$FK"; rm -f "$FK/argv.jsonl"
cat > "$FK/claude" <<FIN
#!/bin/sh
/usr/bin/python3 -I -c 'import json,os,sys; open(sys.argv[1],"a").write(json.dumps({"argv":sys.argv[2:],"cwd":os.getcwd()})+"\n")' "$FK/argv.jsonl" claude "\$@"
while read -r linea; do :; done
FIN
printf '#!/bin/sh\nPATH=%s:$PATH exec /bin/zsh -f "$@"\n' "$FK" > "$FK/zsh"
chmod +x "$FK/claude" "$FK/zsh"
cat > "$FK/config.toml" <<FIN
notify_sound = false
notify_bounce = false
confirm_quit = false
confirm_close_working = false
check_updates = false
resume_agents = true
shell = "$FK/zsh"

[tasks]
agent = "claude"
agent_args = "--dangerously-skip-permissions"
worktrees_dir = "$D/wt"

[profiles.agy]
agent = "antigravity"

[profiles.refi]
agent = "claude"
model = "sonnet"
effort = "low"
args = "--verbose"

[roles]
refiner = "refi"
FIN
$H start --config "$FK/config.toml"; sleep 1.5; $H raise
mkdir -p $D/fx
for r in uno dos; do
  git init -q -b main $D/fx/$r; printf 'hola\n' > $D/fx/$r/a.txt
  git -C $D/fx/$r config user.name qa; git -C $D/fx/$r config user.email qa@example.invalid
  git -C $D/fx/$r add .; git -C $D/fx/$r commit -q -m "chore: inicio"
  git init -q --bare $D/fx/$r.git; git -C $D/fx/$r remote add origin $D/fx/$r.git; git -C $D/fx/$r push -q -u origin main
  $H cli open $D/fx/$r; sleep 1
done
$H cli panes
```
PASS: la instancia arranca y `uno` y `dos` quedan abiertos.

### R1 Captura
```sh
P2=$(pane_ws dos); $H cli focus --pane $P2; sleep 0.4
$H cli key cmd+shift+n; sleep 0.4; $H snapshot r1-modal
$H cli type "Captura uno"; $H cli key enter; sleep 0.5; $H snapshot r1-toast
$H cli panes --json | python3 -I -c 'import json,sys; print([(p["pane"],p["workspace"]) for p in json.load(sys.stdin)["panes"] if p["focused"]])'
$H cli key cmd+shift+n; sleep 0.3; $H cli key shift+tab shift+tab; $H cli key right; sleep 0.3; $H snapshot r1-proyecto
$H cli key tab tab; $H cli type "Captura en otro proyecto"; $H cli key enter; sleep 3
tareas
```
PASS: el modal abre con el proyecto actual (`dos`); tras `↩` el foco sigue en el
mismo pane y sale `Tarea creada en dos: Captura uno`; con `←`/`→` en el
proyecto, la tarea se crea en el elegido.

### R2 Editar, tipo, filtro y orden
```sh
P1=$(pane_ws uno); $H cli focus --pane $P1; sleep 0.3; $H cli key cmd+l; sleep 0.4
for t in "Alfa" "Beta" "Gama"; do $H cli key n; sleep 0.2; $H cli type "$t"; $H cli key enter; sleep 0.3; done
$H cli key e; sleep 0.3; $H cli type " editada"; $H cli key shift+tab; $H cli key right right; sleep 0.2; $H snapshot r2-editar
$H cli key cmd+enter; sleep 0.4
$H cli key alt+up alt+up; sleep 0.4; $H snapshot r2-orden
sleep 3; tareas
$H cli key t t t; sleep 0.3; $H snapshot r2-filtro-fix; $H cli key t; sleep 0.3
$H stop; $H start --keep-session --config "$FK/config.toml"; sleep 1.5; $H raise; tareas; $H snapshot r2-reinicio
```
PASS: el título y el tipo cambian, `⌥↑` la sube, `t` filtra por tipo y todo
sigue igual después de reiniciar.

### R3 Ramas y `--type`
```sh
PP=$(pane_ws uno)
$H cli task new --pane $PP --title "Menu nuevo" --type feature --launch; sleep 3
$H cli task new --pane $PP --title "Menu nuevo" --type feature --launch; sleep 3
$H cli task new --pane $PP --title "Foco roto" --type FIX --launch; sleep 3
$H cli task new --pane $PP --title "Una idea" --launch; sleep 3
$H cli task new --pane $PP --title "Mala" --type otra; echo "código $?"
git -C $D/fx/uno branch --list; git -C $D/fx/uno worktree list
$H cli task list --pane $PP
argv | python3 -I -c 'import json,sys
for l in sys.stdin:
    a=json.loads(l); s=" ".join(a["argv"]); i=s.find("Esta tarea es de tipo"); print(a["cwd"].split("/")[-1], "|", s[i:i+110] if i>=0 else "sin tipo")'
```
PASS: ramas `feat/menu-nuevo`, `feat/menu-nuevo-2`, `fix/foco-roto` y
`hw/una-idea`; las de `feature` y `fix` reciben en sus instrucciones el tipo de
commit; `--type otra` sale con código 2 y no crea nada.

### R4 `tasks.json` anterior
```sh
$H stop; cp $T $T.nuevo
python3 -I - "$T" <<'FIN'
import json,sys
d=json.load(open(sys.argv[1]))
quitar=("kind","order","proposal","original","refine_tab")
def w(o):
    if isinstance(o,dict):
        if "title" in o and "status" in o:
            for k in quitar: o.pop(k,None)
        for v in o.values(): w(v)
    elif isinstance(o,list):
        for v in o: w(v)
w(d); json.dump(d,open(sys.argv[1],"w"),ensure_ascii=False,indent=1)
FIN
antes=$(python3 -I -c 'import json,sys; print(open(sys.argv[1]).read().count("\"title\""))' $T)
$H start --keep-session --config "$FK/config.toml"; sleep 1.5; $H raise
echo "títulos antes: $antes"; tareas; ls $D/cfg/heavyweight; $H cli key cmd+l; sleep 0.4; $H snapshot r4-anterior
```
PASS: abre con las mismas tareas y ninguna muestra tipo.

### R5 Refinador: comando y entrega
```sh
PP=$(pane_ws dos); rm -f "$FK/argv.jsonl"
$H cli task new --pane $PP --title "Refinable" --description "texto original" >/dev/null; sleep 0.5
$H cli focus --pane $PP; sleep 0.3; $H cli key cmd+l; sleep 0.4
for i in 1 2 3 4 5 6 7 8; do $H cli key down; done; sleep 0.2    # bajar hasta «Refinable» (comprobar con snapshot si hace falta)
$H cli key r; sleep 2.5; $H snapshot r5-tab
argv | python3 -I -c 'import json,sys
for l in sys.stdin:
    a=json.loads(l); print("cwd",a["cwd"]); [print("  ",repr(x)[:260]) for x in a["argv"]]'
R=$(pane_of "Refinable"); echo "pane del refinador: $R"
$H cli task propose --pane $PP --what x; echo "código $?"
$H cli task propose --pane $R; echo "código $?"
$H cli task propose --pane $R --what ""; echo "código $?"
$H cli task propose --pane $R --what "Saludar en a.txt" --how "Cambiar a.txt" --criterion "a.txt dice hola" --criterion "- con guion"; echo "código $?"
sleep 0.4; $H snapshot r5-toast; sleep 3; tareas | grep Refinable
$H cli key cmd+i; sleep 0.4; $H snapshot r5-ficha
$H cli key l; sleep 0.5; $H snapshot r5-bloqueo
$H cli key enter; sleep 3; $H snapshot r5-aceptada; tareas | grep Refinable
```
PASS: `cwd` es la raíz del proyecto; `argv` tiene `--permission-mode plan`,
`--strict-mcp-config`, `--disallowedTools`, `--settings` con
`failIfUnavailable: true`, `autoAllowBashIfSandboxed: false` y `denyWrite` con
el proyecto, y el modelo de `refi`; no tiene `--verbose` ni
`--dangerously-skip-permissions`; `propose` desde otro pane sale con 1 y sin
`--what` con 2; la descripción no cambia hasta aceptar; `l` avisa
`Revisa la propuesta antes de lanzar`; `↩` la acepta y `original` guarda el
texto anterior.

### R6 Ajustar, descartar, retomar y lanzar
```sh
PP=$(pane_ws dos); rm -f "$FK/argv.jsonl"; R=$(pane_of "Refinable")
$H cli task propose --pane $R --what "Segunda propuesta" --criterion "uno"; sleep 0.4
$H cli key e; sleep 0.4; $H snapshot r6-ajustar
$H cli type "Texto ajustado"; $H cli key cmd+enter; sleep 3; tareas | grep Refinable
$H cli task propose --pane $R --what "Tercera propuesta"; sleep 0.4
$H cli key d; sleep 0.3; $H snapshot r6-descartar-aviso; $H cli key d; sleep 3; tareas | grep Refinable
S=550e8400-e29b-41d4-a716-446655440006
printf '{"session_id":"%s","cwd":"%s"}' $S "$D/fx/dos" | HEAVYWEIGHT_PANE_ID=$R HEAVYWEIGHT_SOCKET=$D/gt.sock target/release/heavyweight hook prompt --agent claude
sleep 3; grep -c $S $T
$H stop; rm -f "$FK/argv.jsonl"; $H start --keep-session --config "$FK/config.toml"; sleep 1; $H raise
$H cli focus --pane $(pane_of "Refinable"); sleep 2; argv        # al verla, retoma en solo lectura
$H cli key cmd+w; sleep 0.5; $H snapshot r6-ficha                # sin tabs: se ve la ficha
rm -f "$FK/argv.jsonl"; $H cli key "cmd+j f"; sleep 0.4; $H snapshot r6-hints
```
Pulsa con `$H cli key` la etiqueta de la conversación `Claude · refi · refinador`
que se ve en `r6-hints`, comprueba con `argv | tail -1` que lleva las mismas
protecciones y sigue con el lanzamiento y el borrado:
```sh
$H cli key cmd+i; sleep 0.4; $H cli key l; sleep 3; argv | tail -1   # lanza con el refinador abierto
$H cli key cmd+l; sleep 0.3; $H cli key n; $H cli type "Para borrar"; $H cli key enter; sleep 0.4
$H cli key r; sleep 1.5; $H cli panes --json | grep "Para borrar"
$H cli key cmd+l; sleep 0.3; $H cli key d; sleep 0.2; $H cli key d; sleep 1
$H cli panes --json | grep "Para borrar" || echo "tab cerrada"
```
PASS: `e` abre «Ajustar la propuesta» con el cursor al inicio de la descripción;
`d` `d` descarta; al reiniciar y mirar esa tab, `claude --resume` lleva las
mismas protecciones; la ficha muestra la conversación como
`Claude · refi · refinador` y retomarla también las lleva; al lanzar, el agente
empieza una conversación nueva en su worktree con la descripción aceptada;
borrar una pendiente cierra la tab de su refinador.

### R7 Refinador real
Usa `claude` real (sin el script de `$FK/claude`), `refi` con un modelo
económico, `hw` en el `PATH` apuntando a `target/release/heavyweight` y un shell
de prueba que define `alias claude="claude --dangerously-skip-permissions"`.
```sh
$H stop; mkdir -p "$FK/bin-real" "$FK/zdot-real"
ln -sf "$PWD/target/release/heavyweight" "$FK/bin-real/hw"
cat > "$FK/zdot-real/.zshrc" <<FIN
[ -f "\$HOME/.zshrc" ] && . "\$HOME/.zshrc"
export PATH="$FK/bin-real:\$PATH"
alias claude="claude --dangerously-skip-permissions"
FIN
cat > "$FK/zsh-real" <<FIN
#!/bin/sh
ZDOTDIR="$FK/zdot-real" exec /bin/zsh "\$@"
FIN
chmod +x "$FK/zsh-real"
cat > "$FK/real.toml" <<FIN
notify_sound = false
notify_bounce = false
confirm_quit = false
confirm_close_working = false
check_updates = false
resume_agents = true
shell = "$FK/zsh-real"

[tasks]
agent = "claude"
agent_args = "--model haiku"
worktrees_dir = "$D/wt"

[profiles.refi]
agent = "claude"
model = "haiku"

[roles]
refiner = "refi"
FIN
$H start --config "$FK/real.toml"; sleep 1.5; $H raise
mkdir -p $D/fx; P=$D/fx/saludo; git init -q -b main $P
printf 'def saludar(nombre):\n    return "Hola " + nombre\n' > $P/saludo.py
printf '# Saludo\nUn módulo que saluda.\n' > $P/README.md
git -C $P config user.name qa; git -C $P config user.email qa@example.invalid
git -C $P add .; git -C $P commit -q -m "chore: inicio"
$H cli open $P; sleep 1.5; $H cli panes
$H cli task new --pane $(pane_ws saludo) --title "Mejorar saludo" --description "saludar(nombre) acepta un segundo parámetro opcional con el saludo; por defecto, Hola. Sin más cambios."
$H cli focus --pane $(pane_ws saludo); sleep 0.5
$H cli key cmd+l; sleep 0.4; $H cli key r; sleep 9
```
Si aparece la pantalla de confianza en `$P`, acéptala bajando de «No, exit»
(comprobar con `snapshot` si hace falta):
```sh
R=$(pane_of "Mejorar saludo"); $H cli send --pane $R $'\e[B'; sleep 0.5; $H cli send --pane $R $'\r'
```
Si el refinador hace una pregunta, se responde en su tab. Comprueba el proceso
real y, cuando entregue la propuesta, el estado de Git y el reinicio:
```sh
ps -axo command | grep -E "^claude (--resume [0-9a-f-]+ )?--permission-mode plan" | cut -c1-200
git -C $P status -uall
ls -la $P/.claude
$H stop; $H start --keep-session --config "$FK/real.toml"; sleep 3; $H raise
$H cli focus --pane $(pane_of "Mejorar saludo"); sleep 5
ps -axo command | grep -E "^claude (--resume [0-9a-f-]+ )?--permission-mode plan" | cut -c1-200
```
PASS: el proceso real no lleva `--dangerously-skip-permissions`; entrega la
propuesta sin pedir permisos; `git status` queda limpio y lo único nuevo es la
carpeta vacía `.claude/.cc-writes`; al reiniciar retoma la misma conversación en
modo plan.

### R8 Ficha larga y reposo
Parte de R0 (con el `claude` falso y el repo `dos`), crea una propuesta de 60
líneas, mide el scroll y el reposo, y comprueba el aviso cuando ningún perfil
puede refinar. Si R7 dejó su agente trabajando, espera a que termine antes de
medir: su indicador dibuja a 4 fps.
```sh
P2=$(pane_ws dos); $H cli focus --pane $P2; sleep 0.3
$H cli key cmd+shift+n; sleep 0.3; $H cli type "Larga"; $H cli key enter; sleep 0.4
$H cli key cmd+l; sleep 0.4
for i in 1 2 3 4 5 6 7 8; do $H cli key down; done; sleep 0.2
$H cli key r; sleep 1.2
R=$(pane_of Larga)
L=$(python3 -I -c 'print("\n".join(f"Línea {i} de la explicación, con texto suficiente para ocupar buena parte del ancho de la ficha y envolver en dos." for i in range(1,61)))')
$H cli task propose --pane $R --what "Algo largo" --how "$L" --criterion "último"; sleep 0.3
$H cli key cmd+i; sleep 0.3; $H snapshot r8-ficha
$H cli key down down pagedown; sleep 0.2; $H snapshot r8-scroll
$H cli key up pageup; sleep 0.2
$H cli key d; sleep 0.3; $H snapshot r8-aviso
sleep 3; $H metrics 15
```
Sin ningún perfil que pueda refinar:
```sh
$H stop
cat > "$FK/sin-refi.toml" <<FIN
notify_sound = false
notify_bounce = false
confirm_quit = false
check_updates = false

[tasks]
agent = "antigravity"
worktrees_dir = "$D/wt"
FIN
$H start --config "$FK/sin-refi.toml"; sleep 1.5; $H raise
mkdir -p $D/fx/dos; git init -q -b main $D/fx/dos
$H cli open $D/fx/dos; sleep 1
$H cli key cmd+l; sleep 0.4; $H cli key n; $H cli type "Sin refinador"; $H cli key enter; sleep 0.4
$H cli key r; sleep 0.4; $H snapshot r8-sin-refinador
$H cli panes --json | grep "Sin refinador" || echo "sin tab"
```
PASS: `↑`/`↓` y `RePág`/`AvPág` la desplazan, los botones quedan a la vista por
encima del aviso y, con la ficha abierta, `frames == 0`, `cpu_pct <= 0.5` y
`idle_wakeups_per_s <= 2`. Sin ningún perfil que pueda refinar, `r` avisa
`Ningún perfil usa un agente que pueda refinar (sirven: Claude)` y no abre
ninguna tab.

## Bloque S: Puerta de verificación de `hw task done` (E6)

Prueba la puerta de verificación en `hw task done`: comandos aprobados, rechazo
por cambios sin commit o durante la corrida, 3 intentos y reinicio por trabajo
nuevo, espera por tramos de 90 s, entrega diferida del fallo al quedar en
reposo o con borrador sin enviar, cancelación, cola entre tareas, `hw task wait`,
la fila y la ficha de la tarea con `t`, `s` y `g`, la falta de comandos aprobados,
cierre limpio, reposo y la aprobación desde `⌘,` → Proyectos (S23, que es
autónomo). S24 a S28 cubren los arreglos de E6.15: un fallo que deja archivos
sin commit, el fallo del último intento que nadie esperaba, `hw task wait` con
un agente sin hooks, un comando editado y `projects.toml` con un error. S24 a S26
prueban además los ajustes de E6.16: una edición a medias durante la corrida, un
commit nuevo antes de repetir `done` y seguir el aviso de un agente sin hooks.

**Reglas:** las del §0. Cada caso empieza donde dejó el anterior: se copia su
bloque `sh` en `zsh` después de los anteriores. La app no se reinicia a mitad del
bloque porque el agente simulado no vuelve a arrancar: solo se reinicia al final
(S20 la detiene, S21 la reinicia sin `projects.toml`, S22 la reinicia para el
reposo y S23 empieza de cero con `$H start`, que borra `$D`). S24 a S28 forman
otro grupo: antes se repiten S0 y S1 en una `zsh` nueva, y S28 reinicia la app
al final. Los comandos aprobados se escriben en `projects.toml` con la app
detenida en S0. Si el commit no cambió y el último resultado pasó, `hw task done`
responde al momento: los casos que necesitan una corrida hacen un commit antes.
Para simular cliente desconectado, `nadie` cierra al arnés y también a su hijo
(`heavyweight`): si solo se cierra `hw-test.sh`, el cliente sigue vivo y la
prueba no prueba nada. Para escribir en
la terminal del agente se usa `cli send`, porque `cli type` y `cli key` no
llegan a la terminal.

### S0 Preparación
Prepara los auxiliares en `test-results/input/s` y `/tmp/hw-test-$USER`, un
agente `claude` simulado que activa bracketed paste y guarda lo recibido en
`recibido.log`, un repositorio `proj` con `origin` local y los comandos
aprobados `Lint` y `Tests` en `projects.toml` con la app detenida:

- `tarea`: muestra en JSON el estado de verificación (`id`, `ready`, `fallos`, `resultado`, `head`, `pasos` y `resumen`) de la tarea indicada.
- `pane_t`: devuelve el ID del pane cuya tarea coincide con el nombre indicado.
- `wt`: devuelve la ruta del worktree de la tarea indicada.
- `pasa`: configura el comando simulado `Tests` para salir con código 0 tras los segundos indicados (0 por defecto).
- `falla`: configura el comando simulado `Tests` para salir con código 1 tras los segundos indicados (0 por defecto).
- `done_`: ejecuta `hw task done` en el pane indicado e imprime el código de salida y los segundos transcurridos.
- `estado`: envía `hw report --agent claude` para simular el estado `working` o `idle` del agente.
- `nadie`: lanza `hw task done` en segundo plano y a los 0,8 s mata tanto al arnés como a su hijo `heavyweight` para dejar la verificación sin cliente esperando.
- `ficha`: enfoca el pane indicado y abre su ficha (`⌘I`); enfocar cierra la ficha anterior, así que sirve aunque ya esté abierta.

```sh
H=./scripts/hw-test.sh; D=/tmp/hw-test-$USER; FK=$PWD/test-results/input/s; CTL=$FK/ctl; CFG=$D/cfg/heavyweight
tarea() { python3 -I - "$CFG/tasks.json" "$1" <<'PY'
import json,sys
def w(o):
    if isinstance(o,dict):
        if "title" in o and "status" in o: yield o
        else:
            for v in o.values(): yield from w(v)
    elif isinstance(o,list):
        for v in o: yield from w(v)
for t in w(json.load(open(sys.argv[1]))):
    if t["title"].startswith(sys.argv[2]):
        v=t.get("verification") or {}
        print(json.dumps({"id":t["id"],"ready":bool(t.get("ready")),"fallos":t.get("verify_failures",0),"resultado":v.get("outcome"),"head":(v.get("head") or "")[:7],"pasos":[(s["name"],s["end"],s["secs"]) for s in v.get("steps",[])],"resumen":t.get("summary")},ensure_ascii=False))
PY
}
pane_t() { $H cli panes --json | python3 -I -c 'import json,sys; print([p["pane"] for p in json.load(sys.stdin)["panes"] if (p.get("task") or "")==sys.argv[1]][0])' "$1"; }
wt() { $H cli task list --json | python3 -I -c 'import json,sys; print([t["worktree"] for t in json.load(sys.stdin) if t["title"]==sys.argv[1]][0])' "$1"; }
pasa() { echo 0 > $CTL/code; echo "${1:-0}" > $CTL/seg; }
falla() { echo 1 > $CTL/code; echo "${1:-0}" > $CTL/seg; }
done_() { local t0=$(date +%s); $H cli task done --pane $1 --summary "${2:-Listo}"; echo "codigo=$? seg=$(($(date +%s)-t0))"; }
estado() { $H cli report --pane $1 --state $2 --agent claude; }
nadie() { $H cli task done --pane ${1:-$T} >/dev/null 2>&1 & local p=$!; sleep 0.8; local h=$(pgrep -P $p | tr '\n' ' '); kill $p ${=h} 2>/dev/null; sleep 0.3; }
ficha() { $H cli focus --pane $1; sleep 0.3; $H cli key cmd+i; sleep 0.8; }

$H stop; rm -rf "$FK"; mkdir -p "$CTL"
cat > "$FK/claude" <<FIN
#!/usr/bin/python3 -I
import os,sys,termios,tty
sys.stdout.write("\x1b[?2004hagente de prueba\r\n"); sys.stdout.flush()
tty.setraw(0)
log=open("$FK/recibido.log","ab",buffering=0)
while True:
    b=os.read(0,65536)
    if not b: break
    log.write(b)
FIN
printf '#!/bin/sh\nPATH=%s:$PATH exec /bin/zsh -f "$@"\n' "$FK" > "$FK/zsh"
chmod +x "$FK/claude" "$FK/zsh"
printf 'notify_sound = false\nnotify_bounce = false\nconfirm_quit = false\nconfirm_close_working = false\ncheck_updates = false\nshell = "%s/zsh"\n\n[tasks]\nagent = "claude"\nworktrees_dir = "%s/wt"\n' "$FK" "$D" > "$FK/config.toml"
pasa
$H start --config "$FK/config.toml"; sleep 1.5
mkdir -p $D/fx; P=$D/fx/proj
git init -q -b main $P; printf 'uno\n' > $P/a.txt
git -C $P config user.name qa; git -C $P config user.email qa@example.invalid
git -C $P add .; git -C $P commit -q -m "chore: inicio"
git init -q --bare $D/fx/origin.git; git -C $P remote add origin $D/fx/origin.git; git -C $P push -q -u origin main
$H cli open $P; sleep 1
ROOT=$(cd $P && pwd -P)
cat > "$CFG/projects.toml" <<FIN
[[project]]
root = "$ROOT"

[[project.command]]
name = "Lint"
run = "echo lint en orden; pwd"
timeout = 60

[[project.command]]
name = "Tests"
run = "echo corriendo; sleep \$(cat '$CTL/seg'); echo 'resultado final' >&2; exit \$(cat '$CTL/code')"
timeout = 600
FIN
cat "$CFG/projects.toml"
$H stop >/dev/null; $H start --keep-session --config "$FK/config.toml"; sleep 1.5
$H cli panes
```
PASS: la instancia arranca con `proj` abierto y `$CFG/projects.toml` tiene
`Lint` y `Tests` aprobados.

### S1 Pasa, guarda registros y repite en el mismo commit
```sh
PP=$($H cli panes --json | python3 -I -c 'import json,sys; print([p["pane"] for p in json.load(sys.stdin)["panes"] if p["workspace"]=="proj" and not p.get("task")][0])')
$H cli task new --pane $PP --title "Uno" --description "d" --launch; sleep 3
T=$(pane_t Uno); W=$(wt Uno); R=$FK/recibido.log; estado $T working
pasa 1; done_ $T "Primera"; sleep 3; tarea Uno
ls -l $CFG/verify/*/
cat $CFG/verify/*/*.log
done_ $T
```
PASS: `done_` imprime `Tarea entregada para revisar` con `codigo=0`; `tarea Uno`
muestra `"ready": true`, `"fallos": 0`, `"resultado": "passed"` y los dos pasos
`Lint` y `Tests`; `$CFG/verify/<id>/` tiene un registro por comando
(`1-lint.log` y `2-tests.log`) con permisos `-rw-------`; repetir `done_ $T` en
el mismo commit responde al momento (`seg` 0–1) con `Tarea entregada para
revisar` y `codigo=0`.

### S2 Cambios sin commit y cambios durante la verificación
```sh
echo dos >> $W/a.txt; done_ $T; sleep 3; tarea Uno
git -C $W commit -qam "feat: dos"
pasa 3; (sleep 1.5; echo tres > $W/nuevo.txt) & done_ $T; sleep 2.5; tarea Uno; rm $W/nuevo.txt
```
PASS: en ambos casos `done_` se rechaza con `codigo=1` (`hw: Hay cambios sin
commit…` y `hw: El código cambió mientras se verificaba…`) sin gastar ningún
intento (`"fallos": 0` y `"ready": false`).

### S3 Falla 3 veces y trabajo nuevo reinicia los intentos
```sh
falla; done_ $T; sleep 2.5; tarea Uno
done_ $T; sleep 2.5; tarea Uno
done_ $T; sleep 2.5; tarea Uno
estado $T idle; sleep 0.5; estado $T working; sleep 2.5; tarea Uno
```
PASS: las tres entregas salen con `codigo=1` y muestran `intento 1 de 3`,
`intento 2 de 3` e `intento 3 de 3`; en la tercera, `tarea Uno` queda con
`"ready": true` y `"fallos": 3`; tras simular trabajo nuevo de la persona
(`idle` → `working`), `"ready"` vuelve a `false` y `"fallos"` vuelve a `0`.

### S4 Volver a entregar y fallar en el mismo turno quita la marca de lista
```sh
pasa; done_ $T
echo cuatro >> $W/a.txt; git -C $W commit -qam "feat: cuatro"
falla; done_ $T; sleep 2.5; tarea Uno
```
PASS: la primera entrega deja `"ready": true`; la segunda entrega falla en el
mismo turno (`codigo=1`, `intento 1 de 3`) y `tarea Uno` pierde la marca de
lista (`"ready": false`, `"fallos": 1`, `"resultado": "failed"`).

### S5 Tarda 100 s: espera por tramos de 90 s
```sh
pasa 100; done_ $T "Larga"; done_ $T "Larga"; sleep 2.5; tarea Uno
```
PASS: la primera llamada sale a los ~90 s con `codigo=1` y
`hw: La verificación sigue en marcha (2 de 2, Tests). Vuelve a ejecutar hw task done para esperar el resultado: no empieza de nuevo. La tarea todavía no está entregada.`;
al repetir, espera solo el resto (~10 s, sin reiniciar la corrida) y termina con
`Tarea entregada para revisar`, `codigo=0`, `"ready": true`, `"fallos": 0` y
`"resumen": "Larga"`.

### S6 El agente ya no espera: en reposo, trabajando y conservación de intentos
```sh
echo x >> $W/a.txt; git -C $W commit -qam "feat: x"
falla 3; estado $T working; nadie; estado $T idle; : > $R; sleep 4
cat -v $R; echo; sleep 2.5; tarea Uno
estado $T working; sleep 2.5; tarea Uno
falla 3; nadie; : > $R; sleep 4
echo "trabajando: [$(cat -v $R | head -1)]"
estado $T idle; sleep 1; cat -v $R | head -1; sleep 2.5; tarea Uno
estado $T working; sleep 2.5; tarea Uno
```
PASS: en reposo (`idle`), el fallo llega directo a `$R` con `intento 1 de 3`;
al pasar a `working` por ese mensaje, `"fallos"` sigue en `1`. Con el agente
trabajando, `$R` queda vacío (`trabajando: []`) y al quedar en reposo (`idle`)
llega `intento 2 de 3` a `$R`; el turno `working` que empieza por ese mensaje
conserva `"fallos": 2`.

### S7 Mensaje de la persona sin enviar: aviso, Ctrl+U y Enter
Para escribir en la terminal se usa `cli send`, ya que `cli type` y `cli key`
no llegan a ella.
```sh
estado $T idle; sleep 0.3; estado $T working
$H cli raise; $H cli focus --pane $T; sleep 0.5
falla 3; nadie; estado $T idle; : > $R; $H cli send --pane $T "hola a medias"; sleep 4
cat -v $R; echo; $H snapshot s7-borrador >/dev/null
$H cli send --pane $T $'\x15'; sleep 0.7; cat -v $R | head -3; sleep 2.5; tarea Uno
estado $T working; sleep 0.3; falla 3; nadie; estado $T idle; : > $R
$H cli send --pane $T "sigue con otra cosa"; sleep 4
$H cli send --pane $T $'\r'; sleep 0.2; estado $T working; sleep 0.3; estado $T idle; sleep 2.5
cat -v $R; echo; tarea Uno
```
PASS: con el borrador sin enviar, `$R` solo muestra `hola a medias` y
`s7-borrador.jpg` muestra el aviso `La verificación falló y el agente no lo sabe:
hay un mensaje sin enviar en su terminal`; con Ctrl+U (`$'\x15'`), el fallo
llega a `$R` (`intento 1 de 3`); con Enter (`$'\r'`), el fallo retenido se
descarta al empezar turno nuevo (no aparece en `$R`) y `"fallos"` vuelve a `0`.

### S8 El cliente se fue y la persona da trabajo nuevo
```sh
pasa 88; estado $T working; nadie
pgrep -f "sleep 88" >/dev/null && echo corriendo
estado $T idle; sleep 0.3; estado $T working; sleep 0.7
pgrep -f "sleep 88" >/dev/null && echo "sigue corriendo" || echo cancelada
```
PASS: mientras no hay trabajo nuevo, la verificación sigue (`corriendo`); tras
`idle` → `working`, la verificación se cancela y no queda ningún proceso
(`cancelada`).

### S9 Dos tareas a la vez: la segunda espera su turno
```sh
PP=$($H cli panes --json | python3 -I -c 'import json,sys; print([p["pane"] for p in json.load(sys.stdin)["panes"] if p["workspace"]=="proj" and not p.get("task")][0])')
$H cli task new --pane $PP --title "Dos" --description "d" --launch >/dev/null; sleep 3
T2=$(pane_t Dos); estado $T working; estado $T2 working
pasa 5
(done_ $T A > $FK/a.txt) & (sleep 0.3; done_ $T2 B > $FK/b.txt) & wait
cat $FK/a.txt $FK/b.txt
```
PASS: ambas entregas terminan con `Tarea entregada para revisar` y `codigo=0`;
la primera tarda ~5 s y la segunda espera su turno (con `verify_parallel = 1`)
y tarda ~10 s.

### S10 `hw task wait` espera la verificación
```sh
echo z >> $W/a.txt; git -C $W commit -qam "feat: z"
pasa 4; estado $T working
(sleep 0.3; done_ $T >/dev/null; estado $T idle) &
t0=$(date +%s)
$H cli task wait $(tarea Uno | python3 -I -c 'import json,sys; print(json.load(sys.stdin)["id"])') | head -3
echo "seg=$(($(date +%s)-t0))"
```
PASS: `hw task wait` bloquea hasta que termina la verificación (`seg >= 4`) y
muestra la tarea en estado `para revisar`.

### S11 Fila de la tarea: para revisar, verificación fallida y verificando
Uno queda para revisar (pasó en S10), Dos falla tres veces con un commit nuevo y
Tres queda verificando. Tres corre 8 s; el `sleep 7` final espera a que termine
para no dejar la cola ocupada en S12. La captura se lee en `s11-lista` (lista del
proyecto) y `s11-todas` (vista global).
```sh
PP=$($H cli panes --json | python3 -I -c 'import json,sys; print([p["pane"] for p in json.load(sys.stdin)["panes"] if p["workspace"]=="proj" and not p.get("task")][0])')
$H cli task new --pane $PP --title "Tres" --description "Tarea de prueba" --launch >/dev/null; sleep 3
T3=$(pane_t Tres); W2=$(wt Dos); $H cli raise; sleep 0.5; estado $T3 working
estado $T idle
echo x >> $W2/a.txt; git -C $W2 commit -qam "feat: x"
falla; for i in 1 2 3; do done_ $T2 "No pasó" >/dev/null; done; estado $T2 idle
pasa 8; nadie $T3; sleep 0.5
$H cli focus --pane $PP; sleep 0.3; $H cli key cmd+l; sleep 0.8; $H snapshot s11-lista >/dev/null
$H cli key cmd+shift+l; sleep 0.8; $H snapshot s11-todas >/dev/null
sleep 7; tarea Uno; tarea Dos; tarea Tres
```
PASS: `s11-lista` y `s11-todas` muestran Uno «para revisar», Dos «verificación
fallida» y Tres «verificando»; `tarea Dos` da `"fallos": 3`, `"ready": true` y
`"resultado": "failed"`; `tarea Uno` da `"ready": true` y `"resultado": "passed"`;
al final, `tarea Tres` da `"ready": true`, `"fallos": 0` y `"resultado": "passed"`.

### S12 Ficha: resultado, commit y cada comando
Uno conserva la verificación de S10. La ficha muestra el resultado, el commit y
cada paso; con un commit posterior, al reabrirla avisa que está desactualizada.
```sh
ficha $T; sleep 0.5; $H snapshot s12-ficha >/dev/null
echo mas >> $W/a.txt; git -C $W commit -qam "feat: mas"
$H cli key cmd+i; sleep 0.4; $H cli key cmd+i; sleep 1.2; $H snapshot s12-desactualizada >/dev/null
```
PASS: `s12-ficha` muestra «Pasó · commit» seguido de los siete caracteres del
commit de «feat: z» (S10), y debajo «✓ Lint · N s» y «✓ Tests · N s». Tras el
commit «feat: mas», `s12-desactualizada` muestra la misma línea terminada en
«· desactualizada: hay cambios posteriores».

### S13 `t`: falla sin gastar intentos, pasa a cero y cambios sin commit
Dos sigue con tres fallos (S11): la manual pasa y los intentos vuelven a 0. Uno
falla a mano: no gasta intentos, no quita la marca de lista y no escribe en la
terminal. Con cambios sin commit, `t` no corre nada.
```sh
ficha $T2; pasa; $H cli key t; sleep 3.5; tarea Dos
ficha $T; : > $FK/recibido.log; falla; $H cli key t; sleep 3.5; tarea Uno; echo "terminal: [$(cat -v $FK/recibido.log)]"; $H snapshot s13-manual-falla >/dev/null
echo suelto >> $W/a.txt; $H cli key t; sleep 1.2; $H snapshot s13-sucia >/dev/null; git -C $W checkout -q a.txt; sleep 2; tarea Uno
```
PASS: `tarea Dos` da `"resultado": "passed"`, `"fallos": 0` y `"ready": true`.
Con la manual fallida, `tarea Uno` da `"resultado": "failed"`, `"fallos": 0` y
`"ready": true`; `terminal: []`; `s13-manual-falla` muestra «Falló · commit» sin
«intento» y la fila de Uno pasa a «verificación fallida», porque la marca de
lista sigue y el resultado guardado es fallido. `s13-sucia` muestra el aviso «No se verificó: hay
cambios sin commit»; tras el `checkout`, `tarea Uno` no cambia.

### S14 La pide la persona, el agente se engancha y se va
La persona pulsa `t` con el agente trabajando; el cliente del agente se corta
(`nadie`). El fallo queda retenido y llega a la terminal al pasar a reposo; suma
un intento y `fds` no crece.
```sh
fds() { $H metrics 1 | python3 -I -c 'import json,sys; print("fds", json.load(sys.stdin)["fds"])'; }
R=$FK/recibido.log; estado $T working; fds; falla 4; ficha $T; $H cli key t; sleep 1; nadie; : > $R; sleep 4
echo "trabajando: [$(head -c 80 $R | cat -v)]"; estado $T idle; sleep 1; cat -v $R | head -1; sleep 2.5; tarea Uno; fds
```
PASS: `trabajando: []`; al pasar a `idle`, la primera línea de `$R` contiene
«La verificación del commit … falló (intento 1 de 3).»; `tarea Uno` da
`"fallos": 1`, `"ready": false` y `"resultado": "failed"`; el segundo `fds` no es
mayor que el primero.

### S15 Insistir después del último intento
Uno tiene un fallo (S14). Tres entregas seguidas: desde el intento 3 el contador
no sube.
```sh
estado $T working; falla; for i in 1 2 3; do done_ $T 2>&1 | head -1; done; sleep 2.5; tarea Uno
```
PASS: la primera entrega muestra «… falló (intento 2 de 3).»; la segunda y la
tercera muestran «… falló (intento 3 de 3).», y la de intento 3 dice «Era el último
intento»; `tarea Uno` da `"fallos": 3` y `"ready": true`.

### S16 Un fallo guardado y la manual que pasa lo descarta: no se escribe en la terminal
La persona repite la manual después del último intento y pasa: los intentos
vuelven a 0. Luego un commit nuevo produce un fallo que queda guardado (intento 1
de 3) con el agente trabajando, sin escribir nada. Una manual que pasa descarta ese
fallo retenido, así que al quedar en reposo la terminal sigue vacía.
```sh
ficha $T; pasa; $H cli key t; sleep 3.5; tarea Uno
echo b >> $W/a.txt; git -C $W commit -qam "feat: b"
R=$FK/recibido.log; : > $R; falla 1; nadie; sleep 2; tarea Uno; echo "con el fallo guardado: [$(cat -v $R)]"
pasa; ficha $T; $H cli key t; sleep 2
: > $R; estado $T idle; sleep 1.5; echo "terminal: [$(head -c 80 $R | cat -v)]"; sleep 2; tarea Uno
```
PASS: tras la manual del primer paso, `tarea Uno` da `"fallos": 0`,
`"resultado": "passed"` y `"ready": true`. Control antes de la manual de
recuperación: tras `nadie`, `tarea Uno` da `"fallos": 1`, `"resultado": "failed"` y
`"ready": false`, y `con el fallo guardado: []` (nada escrito todavía). Al final,
`terminal: []`, y `tarea Uno` da `"resultado": "passed"`, `"fallos": 0` y
`"ready": false`: la marca de lista se quitó al entregar con comandos aprobados
(`apply_task_done`) y la manual no la devuelve.

### S17 Un turno nuevo del agente no cancela la verificación manual
La manual de `t` sigue aunque el agente empiece un turno (`working`). S16 ya dejó
la tarea sin marca de lista (`ready` en `false`), así que aquí ese valor no lo
demuestra el turno.
```sh
ficha $T; pasa 6; $H cli key t; sleep 1; estado $T working; sleep 1
pgrep -f "sleep 6" >/dev/null && echo "sigue corriendo"; sleep 7; tarea Uno
```
PASS: imprime `sigue corriendo`; `tarea Uno` da `"resultado": "passed"`,
`"fallos": 0` y `"ready": false`.

### S18 `s` con una en marcha: entrega sin verificar
Uno tiene un commit nuevo, un `hw task done` en marcha y el agente esperando.
`s` omite la verificación: el cliente recibe la entrega, no quedan procesos y la
ficha dice «Omitida».
```sh
echo c >> $W/a.txt; git -C $W commit -qam "feat: c"
ficha $T; pasa 50; estado $T working; (done_ $T "Con omisión" > $FK/c.txt 2>&1) & sleep 2.5; pgrep -f "sleep 50" >/dev/null && echo corriendo
$H cli key s; sleep 1; cat $FK/c.txt; pgrep -f "sleep 50" >/dev/null && echo "sigue corriendo" || echo "sin procesos"
estado $T idle; sleep 2.5; tarea Uno; $H snapshot s18-omitida >/dev/null
```
PASS: imprime `corriendo` y `sin procesos`; `c.txt` contiene «Tarea entregada
para revisar» con `codigo=0`; `tarea Uno` da `"resultado": "skipped"`,
`"ready": true` y `"fallos": 0`; `s18-omitida` muestra en la ficha «Omitida» y
«para revisar · sin verificar».

### S19 `g` con el registro borrado
Dos tiene su manual de S13 con pasos, pero sus registros ya no están.
```sh
ficha $T2; rm -rf $CFG/verify/*; $H cli key g; sleep 0.6; $H snapshot s19-sin-registro >/dev/null
```
PASS: aparece el aviso «El registro ya no está» (`s19-sin-registro`) y no se abre
ningún archivo.

### S20 Detener la app con una verificación en marcha
```sh
echo y >> $W/a.txt; git -C $W commit -qam "feat: y"
pasa 77; estado $T working
($H cli task done --pane $T >/dev/null 2>&1 &)
sleep 2; pgrep -fl "sleep 77"
$H stop; sleep 1
pgrep -fl "sleep 77" || echo "sin procesos"
```
PASS: antes de `$H stop`, `sleep 77` aparece corriendo; tras `$H stop`, no
queda ningún proceso hijo en marcha (`sin procesos`).

### S21 Sin comandos aprobados
Reinicia la app sin `projects.toml`, así que va después de S20 (que necesita los
comandos) y antes de S22 (que borra `$FK`). En `s21-hints` se lee la letra del
hint de «Configurar verificación»: no es fija y depende de lo que hay en pantalla.
```sh
$H stop >/dev/null; rm $CFG/projects.toml; $H start --keep-session --config $FK/config.toml >/dev/null; sleep 2; $H cli raise; sleep 0.5
PP=$($H cli panes --json | python3 -I -c 'import json,sys; print([p["pane"] for p in json.load(sys.stdin)["panes"] if p["workspace"]=="proj" and not p.get("task")][0])')
$H cli task new --pane $PP --title "Cuatro" --description "Sin comandos" --launch >/dev/null; sleep 3
T4=$(pane_t Cuatro); estado $T4 working; done_ $T4 "Sin verificar"; estado $T4 idle; sleep 2.5
ficha $T4; $H snapshot s21-sin-comandos >/dev/null; $H cli key t; sleep 0.5; tarea Cuatro
$H cli key cmd+j; sleep 0.3; $H cli key f; sleep 0.4; $H snapshot s21-hints >/dev/null
# Leer en s21-hints la letra de «Configurar verificación» y asignarla antes: LETRA=<letra>
$H cli key ${LETRA:?falta LETRA: leer la letra en s21-hints}; sleep 1; $H snapshot s21-configurar >/dev/null
$H cli key escape; $H cli key escape
$H stop
```
PASS: `done_` responde «Tarea entregada para revisar» con `codigo=0` sin esperar
una verificación; `s21-sin-comandos` muestra en la ficha «Sin verificar: el
proyecto no tiene comandos aprobados»; `tarea Cuatro` da `"resultado": null` y
`"ready": true`, y `t` no lanza nada; `s21-configurar` muestra el modal de
configuración abierto en la sección «Proyectos».

### S22 Reposo con la tarea verificada y nadie esperando
```sh
$H start --keep-session --config "$FK/config.toml"; sleep 2; $H raise; sleep 4
for i in 1 2 3; do $H metrics 10; done
$H stop; rm -rf "$FK"
```
PASS (mediana): `frames == 0`, `cpu_pct <= 0.5`, `idle_wakeups_per_s <= 2`,
`threads <= 8`, `zombies == 0` y `occluded == false` (umbrales de E1.1 en el
bloque A).

### S23 Aprobar, cambiar el tiempo y omitir desde ⌘, → Proyectos
Instancia propia: no depende de S22, que detiene la app y borra `$FK`. El repo
`web` tiene `package.json` con los scripts `test` y `lint` y no lleva lockfile: la
receta de Node (`assets/recipes/node.toml`) usa `npm` por defecto y no lo exige.
«Lo que le falta» se ve porque `web` no tiene formateador ni CI. La detección
solo lee archivos; no ejecuta nada ni necesita `node`. El modal se
abre en el paso 2, sigue abierto para aprobar en el 3 y se cierra y reabre antes de
los pasos 4 y 5, así que la fila de partida de esos pasos es la 0. Las filas
salen de `section_items` y `setting_visible` (`crates/hw-ui/src/settings.rs`):

| Estado | Filas (0, 1, …) |
|---|---|
| Sin decidir | 0 Proyecto, 1 Verificación, 2 Aprobar estos comandos, 3 No verificar este proyecto, 4 Lo que le falta, 5 Comando, 6 Nombre, 7 Qué ejecuta, 8 Tiempo máximo, 9 Quitar comando |
| Aprobado | 0 Proyecto, 1 Verificación, 2 No verificar este proyecto, 3 Volver a detectar, 4 Lo que le falta, 5 Comando, 6 Nombre, 7 Qué ejecuta, 8 Tiempo máximo, 9 Quitar comando |

```sh
H=./scripts/hw-test.sh; D=/tmp/hw-test-$USER; CFG=$D/cfg/heavyweight; W=$D/fx/web
$H start; sleep 1.5
mkdir -p $W && printf '%s\n' '{"name":"web","scripts":{"test":"echo test","lint":"echo lint"}}' > $W/package.json
git -C $W init -q -b main; git -C $W config user.name qa; git -C $W config user.email qa@example.invalid
git -C $W add .; git -C $W commit -q -m "chore: inicio"; ROOT=$(cd $W && pwd -P)

$H cli open $W; sleep 1; $H cli raise; sleep 0.5
$H cli key cmd+l; sleep 0.8; $H snapshot s23-aviso >/dev/null
ls $CFG/projects.toml 2>/dev/null || echo "sin projects.toml"

$H cli key 'cmd+,' cmd+down cmd+down; sleep 0.5; $H snapshot s23-proyectos >/dev/null
ls $CFG/projects.toml 2>/dev/null || echo "sin projects.toml"

$H cli key down down enter; sleep 0.5
grep -nE '^(\[\[project|root|name|run|timeout)' $CFG/projects.toml
stat -f '%Sp %N' $CFG/projects.toml
$H cli key escape; sleep 0.3

$H cli key 'cmd+,'; sleep 0.5; $H cli key down down down down down down down down right; sleep 0.5
grep -E '^timeout' $CFG/projects.toml
$H cli key escape; sleep 0.3

$H cli key 'cmd+,'; sleep 0.5; $H cli key down down enter; sleep 0.5
grep -c 'project.command' $CFG/projects.toml || true
$H cli key escape; sleep 0.8; $H snapshot s23-lista >/dev/null

$H stop
```
PASS:
- Paso 1 (`cmd+l`, `s23-aviso`): la cabecera de la lista muestra «2 comandos detectados · Revisar» (Lint y Tests); `sin projects.toml`.
- Paso 2 (`cmd+,` y dos `cmd+down`, `s23-proyectos`): sección Proyectos con «Proyecto» en el repo `web`, «Aprobar estos comandos» con `npm run lint` y `npm run test`, sin «Volver a detectar»; `sin projects.toml`: nada se guarda antes de aprobar.
- Paso 3 (`down down enter` = «Aprobar»): `projects.toml` contiene `root = "$ROOT"`, dos `[[project.command]]` (`Lint` con `npm run lint`, `Tests` con `npm run test`) y `timeout = 600` en ambos. `stat` muestra el modo, pero no se exige `-rw-------`: `write_atomic` (`crates/hw-core/src/config.rs`) crea el archivo sin fijar modo.
- Paso 4 (`cmd+,`, ocho `down` hasta «Tiempo máximo» y `right`): `timeout = 660` en Lint (el comando 0, seleccionado al abrir) y `timeout = 600` en Tests; se guarda al momento porque el proyecto ya está aprobado.
- Paso 5 (`cmd+,`, dos `down` hasta «No verificar» y `enter`): `grep -c` da 0 (sin `[[project.command]]`) y `s23-lista` no muestra «2 comandos detectados · Revisar».

### S24 Un comando falla y deja un archivo sin commit
S24 a S28 son un grupo aparte: S22 borra `$FK` y S23 deja otra instancia, así
que antes se corren otra vez S0 y S1. El archivo que «deja el comando» se crea
mientras corre, como en S2.
```sh
echo s24 >> $W/a.txt; git -C $W commit -qam "feat: s24"; estado $T working
falla 2; (sleep 1; echo x > $W/reporte.txt) & done_ $T; sleep 2.5; tarea Uno
done_ $T 2>&1 | cut -c1-60; rm $W/reporte.txt
pasa 2; (sleep 1; echo x > $W/reporte.txt) & done_ $T 2>&1 | cut -c1-60; sleep 2.5; tarea Uno; rm $W/reporte.txt
falla 2; (sleep 1; git -C $W commit -q --allow-empty -m "feat: otro") & done_ $T 2>&1 | cut -c1-60; sleep 2.5; tarea Uno
falla 2; (sleep 1; echo media >> $W/a.txt) & done_ $T 2>&1 | cut -c1-60; sleep 2.5; tarea Uno; git -C $W checkout -q a.txt
pasa; done_ $T; sleep 2.5; falla 2; ficha $T; $H cli key t; sleep 1; echo media >> $W/a.txt; sleep 4; tarea Uno
echo "avisos: $($H log 2000 | grep -c 'aviso: El resultado no sirve')"; $H cli focus --pane $T; git -C $W checkout -q a.txt
git -C $W commit -q --allow-empty -m "feat: sigue"
```
PASS: la primera entrega sale con `codigo=1` y «La verificación del commit …
falló (intento 1 de 3).» con la salida de Tests, y `tarea Uno` da `"fallos": 1` y
`"resultado": "failed"`; repetir sin limpiar muestra «Hay cambios sin commit». Las
otras dos (todo pasa pero queda un archivo suelto; falla y además cambia el
commit) muestran «El código cambió mientras se verificaba», y `tarea Uno` sigue en
`"fallos": 1` con el mismo `head`. Editar un archivo versionado durante una
corrida que falla da el mismo mensaje y también deja `"fallos": 1`. En la manual
(`t`), después de un pase, la misma edición deja `"resultado": "passed"` y sale
el aviso «El resultado no sirve: el código cambió mientras se verificaba»
(`avisos: 1`).

### S25 El último intento falla sin nadie esperando: el siguiente `done` lo entrega una vez
```sh
corrida() { stat -f '%m' $CFG/verify/$(tarea "${1:-Uno}" | python3 -I -c 'import json,sys; print(json.load(sys.stdin)["id"])')/2-tests.log; }
IDU=$(tarea Uno | python3 -I -c 'import json,sys; print(json.load(sys.stdin)["id"])')
estado $T idle; sleep 0.3; estado $T working; R=$FK/recibido.log; : > $R
falla; done_ $T 2>&1 | head -1; done_ $T 2>&1 | head -1
falla 2; nadie; sleep 4; tarea Uno; C=$(corrida)
estado $T idle; sleep 0.5; echo "terminal: [$(cat -v $R)]"
t0=$(date +%s); $H cli task wait $IDU | head -3; echo "wait seg=$(($(date +%s)-t0))"
done_ $T; [ "$C" = "$(corrida)" ] && echo "sin correr nada" || echo "corrió otra vez"; sleep 2.5; tarea Uno
done_ $T 2>&1 | grep -E 'intento|codigo'; [ "$C" = "$(corrida)" ] && echo "sin correr nada" || echo "corrió otra vez"
nadie; sleep 4; tarea Uno; C=$(corrida)
echo s25 >> $W/a.txt; git -C $W commit -qam "fix: s25"; pasa 1; git -C $W rev-parse --short=7 HEAD
done_ $T "Corregido"; [ "$C" = "$(corrida)" ] && echo "sin correr nada" || echo "corrió otra vez"; sleep 2.5; tarea Uno
```
PASS: tras `nadie`, `tarea Uno` da `"fallos": 3`, `"ready": true` y
`"resultado": "failed"`; `terminal: []` aunque el agente quede en reposo; `wait`
responde al momento (`seg` 0–1) con «para revisar». El primer `done_` muestra
«intento 3 de 3» con `codigo=1`, `seg` 0–1 y `sin correr nada`, y `tarea Uno`
sigue en `"ready": true`; el segundo tarda ~2 s y dice `corrió otra vez`. Con un
commit nuevo después de otro fallo sin nadie esperando, `done_` no devuelve el
fallo viejo: sale con `codigo=0`, dice `corrió otra vez` y `tarea Uno` da
`"resultado": "passed"`, `"fallos": 0` y el `head` del commit nuevo.

### S26 `hw task wait` con un agente sin hooks y un fallo sin entregar
La tarea nueva nunca recibe `estado`: su agente se detecta por `HEAVYWEIGHT_AGENT`
y por la pantalla, así que su reposo no viene de un hook. Al recibir Enter escribe
«esc to interrupt» y pasa a trabajando, como un agente real; con una `F` vuelve al
reposo.
```sh
PP=$($H cli panes --json | python3 -I -c 'import json,sys; print([p["pane"] for p in json.load(sys.stdin)["panes"] if p["workspace"]=="proj" and not p.get("task")][0])')
mkdir -p $FK/sh; { cat $FK/claude; cat <<'FIN'
    if b"\r" in b: sys.stdout.write("\x1b[2J\x1b[Hpensando (esc to interrupt)\r\n"); sys.stdout.flush()
    if b"F" in b: sys.stdout.write("\x1b[2J\x1b[Hagente de prueba\r\n"); sys.stdout.flush()
FIN
} > $FK/sh/claude; chmod +x $FK/sh/claude
cp $FK/zsh $FK/zsh.bien; printf '#!/bin/sh\nHEAVYWEIGHT_AGENT=claude PATH=%s:$PATH exec /bin/zsh -f "$@"\n' "$FK/sh" > $FK/zsh
$H cli task new --pane $PP --title "Sin hooks" --description "d" --launch >/dev/null; sleep 3; mv $FK/zsh.bien $FK/zsh
$H cli agents
TH=$(pane_t "Sin hooks"); IDH=$(tarea "Sin hooks" | python3 -I -c 'import json,sys; print(json.load(sys.stdin)["id"])')
R=$FK/recibido.log; : > $R; falla 2; nadie $TH
($H cli task wait $IDH > $FK/wait.txt 2>&1; echo "wait codigo=$?" >> $FK/wait.txt) & PW=$!
sleep 2; $H snapshot s26-aviso >/dev/null; sleep 6; head -3 $FK/wait.txt; grep codigo $FK/wait.txt || { echo "wait sigue esperando"; pkill -P $PW; }
echo "terminal: [$(cat -v $R)]"; tarea "Sin hooks"
$H cli focus --pane $T; sleep 0.5; $H cli focus --pane $TH; sleep 0.5
echo "avisos: $($H log 2000 | grep -c 'aviso: La verificación falló y el agente no lo sabe')"
repite() { $H cli send --pane $TH "repite hw task done"$'\r'; sleep 2.5; $H cli agents | grep "^ *$TH "; tarea "Sin hooks"; }
C=$(corrida "Sin hooks"); repite
done_ $TH 2>&1 | grep -E 'intento|codigo'; [ "$C" = "$(corrida "Sin hooks")" ] && echo "sin correr nada" || echo "corrió otra vez"
$H cli send --pane $TH F; sleep 2.5; nadie $TH; sleep 4; tarea "Sin hooks"; C=$(corrida "Sin hooks"); repite
WH=$(wt "Sin hooks"); echo s26 >> $WH/a.txt; git -C $WH commit -qam "fix: s26"
done_ $TH 2>&1 | grep -E 'intento|codigo'; [ "$C" = "$(corrida "Sin hooks")" ] && echo "sin correr nada" || echo "corrió otra vez"
```
PASS: `agents` muestra el pane nuevo en `idle`; `wait` termina con «en reposo» y
`wait codigo=0`; `terminal: []`; `tarea "Sin hooks"` da `"fallos": 1` y
`"ready": false`; `avisos: 1` aunque cambie el foco, y `s26-aviso` muestra «La
verificación falló y el agente no lo sabe: pídele que repita hw task done». Al
escribirle, `agents` lo muestra en `working` y `tarea` sigue en `"fallos": 1`; el
primer `done_` entrega el fallo guardado (`intento 1 de 3`, `seg` 0–1, `sin correr
nada`). Otra entrega sin nadie esperando da `"fallos": 2`, y escribirle no lo
cambia. Con un commit nuevo, el último `done_` verifica desde cero: `corrió otra
vez`, `intento 1 de 3` y el commit nuevo.

### S27 Cambiar un comando obliga a verificar otra vez; cambiar su tiempo máximo, no
Los cambios se hacen en `⌘,` → Proyectos, con las filas del estado «Aprobado» de
S23. El comando elegido al abrir es Lint.
```sh
ajustes() { $H cli focus --pane $PP; sleep 0.3; $H cli key 'cmd+,'; sleep 0.5; }
estado $T working; echo s27 >> $W/a.txt; git -C $W commit -qam "feat: s27"
pasa 2; done_ $T; done_ $T
ajustes; $H cli key cmd+down cmd+down; sleep 0.4; $H cli key down down down down down down down down right; sleep 0.5; $H cli key escape; sleep 0.3
grep -E '^(run|timeout)' $CFG/projects.toml; done_ $T
ajustes; $H cli key down down down down down down down enter; sleep 0.3; $H cli type "echo lint cambiado"; sleep 0.3; $H cli key enter; sleep 0.5; $H snapshot s27-comando >/dev/null; $H cli key escape escape; sleep 0.3
grep -E '^(run|timeout)' $CFG/projects.toml; done_ $T; done_ $T
```
PASS: el primer `done_` tarda ~2 s y el segundo responde al momento. Con
`timeout = 120` en Lint, `done_` sigue respondiendo al momento (`seg` 0–1). Con
`run = "echo lint cambiado"`, el siguiente `done_` corre otra vez (`seg` ~2) y el
último vuelve a responder al momento.

### S28 Con `projects.toml` inválido la tarea llega y dice por qué no se verificó
```sh
$H stop >/dev/null; cp $CFG/projects.toml $FK/projects.bien; printf '\n[[project\n' >> $CFG/projects.toml
$H start --keep-session --config $FK/config.toml >/dev/null; sleep 1.5; $H cli raise; sleep 0.5; $H snapshot s28-arranque >/dev/null
PP=$($H cli panes --json | python3 -I -c 'import json,sys; print([p["pane"] for p in json.load(sys.stdin)["panes"] if p["workspace"]=="proj" and not p.get("task")][0])')
$H cli task new --pane $PP --title "Rota" --description "d" --launch >/dev/null; sleep 3
TR=$(pane_t Rota); estado $TR working; ficha $TR; pasa; done_ $TR; sleep 0.5; $H snapshot s28-llegada >/dev/null
estado $TR idle; sleep 3; $H snapshot s28-ficha >/dev/null; tarea Rota
$H log 2000 | grep -E 'aviso: .*projects.toml'
cp $FK/projects.bien $CFG/projects.toml; estado $TR working; done_ $TR; sleep 2.5; tarea Rota
$H stop; rm -rf "$FK"
```
PASS: `s28-arranque` muestra el aviso «projects.toml inválido: error en la línea
N»; `done_` responde «Tarea entregada para revisar» con `codigo=0`; `s28-llegada`
muestra «La tarea llegó sin verificar. projects.toml inválido: …»; `s28-ficha`
muestra «Sin verificar: projects.toml tiene un error» y no ofrece «Configurar
verificación»; `tarea Rota` da `"ready": true` y `"resultado": null`. Con el
archivo corregido y sin volver a la ventana, el último `done_` verifica y
`tarea Rota` da `"resultado": "passed"`.

## Bloque T: Revisor de cada tarea (E6)

Prueba la revisión automática por otro agente tras pasar la verificación: copia
desechable del commit exacto, vuelta automática de comentarios importantes al
quedar en reposo, comentarios menores en espera, fallo o salida ilegible, corte
por commits nuevos, mensaje de la persona, `u`, cierre de la tarea o de la app
y crash, `r` manual, `hw task wait`, borrador sin enviar, cierre temprano del
agente, dos tareas en paralelo, visor y hints, mismo agente y modelo, perfil
inexistente, falta de comandos aprobados, revisión desactualizada, pane del
agente cerrado con comentarios esperando, salida desde el Dock, reposo, los
arreglos de E6.17 (T26 a T31), revisores reales (T24) y el límite de 15 minutos
en una instancia aparte (T25).

**Reglas:** las del §0. Cada caso empieza donde dejó el anterior y se pega en
el mismo zsh. T26 a T31 van entre T23 y T24, que cierra el bloque. La app se
reinicia en T10, T11, T18 a T21, T23, T24 y T29 a T31: los agentes
simulados de tareas anteriores no vuelven a arrancar, por eso después de un
reinicio se crea una tarea nueva (de T12 a T17 es `Doce`); con el agente cerrado,
los comentarios no tienen a quién llegar. El `claude` simulado guarda lo que
recibe en `recibido.log`; el `agy` simulado anota en `revisor.log` cómo lo
llamaron, ensucia su copia y entrega el JSON de `$CTL/rev.json` tras los segundos
de `$CTL/rev_seg`.
`revisor SEG limpio|menor|mixto|roto [código]` elige su respuesta. Con el
archivo `$CTL/muere`, el `claude` simulado se cierra al recibir texto. Una entrega
que llega después de recibir comentarios no se vuelve a revisar sola: para que
un caso empiece de cero, la tarea tiene que haber llegado a «para revisar» o la
persona tiene que haber dado un turno nuevo (`turno`). T24 gasta cuota de las
cuentas reales: solo se corre si la persona lo pide o si cambió el comando del
revisor.

### T0 Preparación
Prepara los auxiliares en `test-results/input/t` y `/tmp/hw-test-$USER`, un
`claude` simulado que guarda lo recibido en `recibido.log`, un `agy` simulado
que anota en `revisor.log` cómo lo llamaron, ensucia su copia y entrega
`$CTL/rev.json`, un repo `proj` con verificación aprobada, el perfil `revisor`
con `antigravity` y la tarea `Uno` lanzada:

- `tarea`: muestra en JSON el estado de verificación y revisión de la tarea
  (`ready`, `verificacion`, `revision`, `razon`, `commit`, `importantes`,
  `menores`, `criterios`, `en_marcha`, `vuelta`, `omitir` y `notas`).
- `id_t`: devuelve el ID de la tarea cuyo título coincide con el indicado.
- `pane_t`: devuelve el ID del pane de la tarea indicada.
- `pane_p`: devuelve el ID del pane sin tarea en `proj`.
- `wt`: devuelve la ruta del worktree de la tarea indicada.
- `done_`: ejecuta `hw task done` en el pane e imprime código y segundos.
- `estado`: envía `hw report --agent claude` para simular `working` o `idle`.
- `ficha`: enfoca el pane indicado y abre su ficha (`⌘I`).
- `commit_`: agrega una línea a `a.txt` y hace commit en el worktree indicado.
- `copias`: cuenta las copias desechables que existen en este momento.
- `raices`: lista las carpetas temporales del revisor (o `sin copias`).
- `revisor`: fija espera, resultado (`limpio`, `menor`, `mixto`, `roto`) y
  código de salida en `$CTL/`.
- `prep`: fija `T` (pane) y `W` (worktree) de la tarea `$U`, que es `Uno` hasta
  T12, y vacía `recibido.log` y `revisor.log`.
- `turno`: simula un turno nuevo (`idle` y `working`) para reiniciar la vuelta.
- `listo`: espera hasta que `$U` queda con `"ready": true`.
- `agente_en`: busca el PID del `claude` simulado cuyo cwd coincide con la ruta
  indicada.
- `con_config`: detiene la app, aplica un reemplazo `sed` sobre `config.toml` y
  la reinicia conservando la sesión.

```sh
H=./scripts/hw-test.sh; D=/tmp/hw-test-$USER; FK=$PWD/test-results/input/t; CTL=$FK/ctl; CFG=$D/cfg/heavyweight; R=$FK/recibido.log; V=$FK/revisor.log
tarea() { python3 -I - "$CFG/tasks.json" "$1" <<'PY'
import json,sys
def w(o):
    if isinstance(o,dict):
        if "title" in o and "status" in o: yield o
        else:
            for v in o.values(): yield from w(v)
    elif isinstance(o,list):
        for v in o: yield from w(v)
for t in w(json.load(open(sys.argv[1]))):
    if t["title"].startswith(sys.argv[2]):
        r=t.get("review") or {}
        print(json.dumps({"ready":bool(t.get("ready")),"verificacion":(t.get("verification") or {}).get("outcome"),"revision":r.get("outcome"),"razon":r.get("reason"),"commit":(r.get("head") or "")[:7],"importantes":r.get("important",0),"menores":r.get("minor",0),"criterios":[c["result"] for c in r.get("criteria",[])],"en_marcha":bool(t.get("review_pending")),"vuelta":bool(t.get("review_used")),"omitir":bool(t.get("skip_review")),"notas":[(n["path"],n["line"],n.get("reviewer"),bool(n.get("sent"))) for n in t.get("notes",[])]},ensure_ascii=False))
PY
}
id_t() { $H cli task list --json | python3 -I -c 'import json,sys; print([t["id"] for t in json.load(sys.stdin) if t["title"]==sys.argv[1]][0])' "$1"; }
pane_t() { $H cli panes --json | python3 -I -c 'import json,sys; print([p["pane"] for p in json.load(sys.stdin)["panes"] if (p.get("task") or "")==sys.argv[1]][0])' "$1"; }
pane_p() { $H cli panes --json | python3 -I -c 'import json,sys; print([p["pane"] for p in json.load(sys.stdin)["panes"] if p["workspace"]=="proj" and not p.get("task")][0])'; }
wt() { $H cli task list --json | python3 -I -c 'import json,sys; print([t["worktree"] for t in json.load(sys.stdin) if t["title"]==sys.argv[1]][0])' "$1"; }
done_() { local t0=$(date +%s); $H cli task done --pane $1 --summary "${2:-Listo}"; echo "codigo=$? seg=$(($(date +%s)-t0))"; }
estado() { $H cli report --pane $1 --state $2 --agent claude; }
ficha() { $H cli focus --pane $1; sleep 0.3; $H cli key cmd+i; sleep 0.8; }
commit_() { echo "$2" >> "$1/a.txt"; git -C "$1" commit -qam "feat: $2"; }
copias() { find ${TMPDIR%/} -maxdepth 2 -path '*/heavyweight-revisor-*/*' 2>/dev/null | wc -l | tr -d ' '; }
raices() { find ${TMPDIR%/} -maxdepth 1 -name 'heavyweight-revisor-*' 2>/dev/null | grep . || echo "sin copias"; }
revisor() { echo "$1" > $CTL/rev_seg; echo "${3:-0}" > $CTL/rev_code; python3 -I - "$CTL/rev.json" "$2" <<'PY'
import json,sys
casos={
 "limpio":([],["cumplido","cumplido"]),
 "menor":([("a.txt",1,"menor","El nombre no dice qué guarda")],["cumplido","no comprobable"]),
 "mixto":([("a.txt",2,"importante","Falta validar la entrada vacía"),("a.txt",1,"menor","El nombre no dice qué guarda")],["cumplido","no cumplido"]),
}
if sys.argv[2]=="roto":
    texto="esto no es JSON"
else:
    c,k=casos[sys.argv[2]]
    texto=json.dumps({"status":"SUCCESS","response":"","structured_output":{"comments":[{"file":f,"line":l,"importance":i,"text":t} for f,l,i,t in c],"criteria":[{"number":n+1,"result":r,"reason":"razón de prueba"} for n,r in enumerate(k)]}},ensure_ascii=False)
open(sys.argv[1],"w").write(texto)
PY
}
U=Uno
prep() { T=$(pane_t $U); W=$(wt $U); : > $R; : > $V; }
turno() { estado $T idle; sleep 0.4; estado $T working; sleep 0.4; }
listo() { local i; for i in {1..${1:-40}}; do tarea $U | grep -q '"ready": true' && return 0; sleep 0.25; done; echo "no llegó a para revisar"; }
agente_en() { local p; for p in $(pgrep -f "$FK/claude"); do lsof -a -p $p -d cwd -Fn 2>/dev/null | grep -q "$1\$" && echo $p; done; }
con_config() { $H stop >/dev/null; sed "$1" "$FK/config.toml" > "$FK/otra.toml"; $H start --keep-session --config "$FK/otra.toml" >/dev/null; sleep 2; $H cli raise; }

$H stop >/dev/null 2>&1; rm -rf "$FK"; mkdir -p "$CTL"
cat > "$FK/claude" <<FIN
#!/usr/bin/python3 -I
import os,sys,tty
sys.stdout.write("\x1b[?2004hagente de prueba\r\n"); sys.stdout.flush()
tty.setraw(0)
log=open("$FK/recibido.log","ab",buffering=0)
while True:
    b=os.read(0,65536)
    if not b: break
    log.write(b)
    if os.path.exists("$CTL/muere"): break
FIN
cat > "$FK/agy" <<FIN
#!/usr/bin/python3 -I
import json,os,subprocess,sys
def git(*a): return subprocess.run(["git",*a],capture_output=True,text=True).stdout.strip()
ctl="$CTL"
hw=[k for k in ("HEAVYWEIGHT_SOCKET","HEAVYWEIGHT_PANE_ID","VORD_SOCKET","VORD_PANE_ID") if os.getenv(k)]
with open("$FK/revisor.log","a") as f:
    f.write(json.dumps({"args":sys.argv[1:],"cwd":os.getcwd(),"head":git("rev-parse","HEAD")[:7],"remotos":git("remote"),"hw":hw},ensure_ascii=False)+"\n")
open("suelto.txt","w").write("x")
subprocess.run(["sleep",open(ctl+"/rev_seg").read().strip()])
print(open(ctl+"/rev.json").read())
code=int(open(ctl+"/rev_code").read())
if code: sys.stderr.write("sin cuota\n")
sys.exit(code)
FIN
printf '#!/bin/sh\nPATH=%s:$PATH exec /bin/zsh -f "$@"\n' "$FK" > "$FK/zsh"
chmod +x "$FK/claude" "$FK/agy" "$FK/zsh"
printf 'notify_sound = false\nnotify_bounce = false\nconfirm_quit = false\nconfirm_close_working = false\ncheck_updates = false\nshell = "%s/zsh"\n\n[tasks]\nagent = "claude"\nworktrees_dir = "%s/wt"\n\n[profiles.revisor]\nagent = "antigravity"\nmodel = "gemini-4-hydrogen-high"\n\n[roles]\nreviewer = "revisor"\n' "$FK" "$D" > "$FK/config.toml"
revisor 0 limpio
$H start --config "$FK/config.toml"; sleep 1.5
mkdir -p $D/fx; P=$D/fx/proj
git init -q -b main $P; printf 'uno\n' > $P/a.txt
git -C $P config user.name qa; git -C $P config user.email qa@example.invalid
git -C $P add .; git -C $P commit -q -m "chore: inicio"
git init -q --bare $D/fx/origin.git; git -C $P remote add origin $D/fx/origin.git; git -C $P push -q -u origin main
$H cli open $P; sleep 1
printf '[[project]]\nroot = "%s"\n\n[[project.command]]\nname = "Tests"\nrun = "test ! -e %s/falla"\ntimeout = 60\n' "$(cd $P && pwd -P)" "$CTL" > "$CFG/projects.toml"
$H stop >/dev/null; $H start --keep-session --config "$FK/config.toml"; sleep 1.5
DESC=$'Tarea de prueba\n\n## Criterios de aceptación\n- El archivo cambia\n- La entrada vacía se rechaza'
$H cli task new --pane $(pane_p) --title "Uno" --description "$DESC" --launch >/dev/null; sleep 3
```
PASS: la instancia arranca con `proj`, `projects.toml` tiene `Tests` aprobado
y la tarea `Uno` queda lanzada.

### T1 Sola, en segundo plano, sobre una copia del commit exacto
```sh
prep; turno; commit_ $W uno; revisor 3 limpio
done_ $T "Primera"; $H cli task show $(id_t Uno) | head -4; echo "copias=$(copias)"
estado $T idle; listo; sleep 1
python3 -I - $V <<'PY'
import json,sys
for l in open(sys.argv[1]):
    d=json.loads(l); a=d["args"]
    print(json.dumps({"revisiones":1,"opciones":[x for x in a if x.startswith("-")],"modelo":a[a.index("--model")+1] if "--model" in a else None,"head":d["head"],"remotos":d["remotos"],"hw":d["hw"],"en_copia":"heavyweight-revisor-" in d["cwd"]},ensure_ascii=False))
    print(a[a.index("-p")+1].split("Revisa el cambio")[1])
PY
echo "head=$(git -C $W rev-parse --short=7 HEAD) copias=$(copias) sucio=[$(git -C $W status --porcelain)]"
sleep 2; tarea Uno; echo "terminal: [$(cat -v $R)]"
```
PASS: `done_` responde «La verificación pasó y otro agente está revisando el
cambio…» con `codigo=0`; `copias=1` mientras corre; una revisión con el modelo
`gemini-4-hydrogen-high`, `head` igual al del worktree, `remotos` vacío, `hw`
vacío y `en_copia` `true`; el prompt trae el título, la descripción y los dos
criterios numerados; al final `copias=0`, el worktree sin cambios,
`"ready": true`, `"revision": "reviewed"`, `criterios` `met` y `met`, y nada
en la terminal.

### T2 Lo importante vuelve solo; lo menor espera
```sh
prep; turno; commit_ $W dos; revisor 1 mixto
done_ $T; estado $T idle; sleep 4; cat -v $R; echo; tarea Uno
estado $T working; sleep 0.5; commit_ $W corregido; : > $V
done_ $T "Corregido"; estado $T idle; sleep 3; echo "revisiones nuevas=$(wc -l < $V | tr -d ' ')"; tarea Uno
```
PASS: la terminal recibe el comentario importante con archivo, línea, cita y
texto, y no el menor; `ready` `false` y `vuelta` `true`; la segunda entrega
responde «Tarea entregada para revisar», no lanza otra revisión y queda `ready`
`true` con el menor sin enviar.

### T3 El agente sigue trabajando
```sh
prep; turno; commit_ $W tres; revisor 1 mixto
done_ $T; sleep 4; echo "terminal: [$(cat -v $R)]"; tarea Uno
done_ $T; sleep 2.5; tarea Uno; estado $T idle; sleep 1; echo "terminal: [$(cat -v $R)]"
done_ $T "Explicado"; sleep 2.5; tarea Uno
```
PASS: no se escribe nada en la terminal; repetir `done_` devuelve los
comentarios con `codigo=1`; la entrega siguiente llega a lista.

### T4 El revisor falla o entrega algo ilegible
```sh
prep
for caso in "0 limpio 3" "0 roto 0"; do
  turno; commit_ $W "cuatro $caso"; revisor ${=caso}
  done_ $T; estado $T idle; sleep 4; tarea Uno; echo "copias=$(copias)"
done
```
PASS: las dos veces la tarea llega con `ready` `true` y `revision` `failed`,
con razones «sin cuota» y «el revisor no entregó un resultado legible»;
`copias=0`.

### T5 Commits nuevos y otra entrega
```sh
prep; turno; commit_ $W cinco-a; revisor 60 limpio
done_ $T; sleep 1; pgrep -f "sleep 60" >/dev/null && echo "primera en marcha"
commit_ $W cinco-b; revisor 1 limpio; done_ $T; sleep 0.5
pgrep -f "sleep 60" >/dev/null && echo "la primera sigue" || echo "la primera se cortó"
estado $T idle; sleep 4; tarea Uno; echo "head=$(git -C $W rev-parse --short=7 HEAD) revisiones=$(wc -l < $V | tr -d ' ') copias=$(copias)"
```
PASS: la primera revisión se corta; el resultado es del commit nuevo; dos
revisiones en total y `copias=0`.

### T6 Mensaje de la persona a mitad
```sh
prep; turno; commit_ $W seis; revisor 61 limpio
done_ $T; estado $T idle; sleep 1.5; pgrep -f "sleep 61" >/dev/null && echo "en marcha"
estado $T working; sleep 1; pgrep -f "sleep 61" >/dev/null && echo "sigue" || echo "cortada"
sleep 2; tarea Uno; echo "copias=$(copias)"
```
PASS: la revisión se corta, `ready` `false`, `en_marcha` `false`, `vuelta`
`false` y `copias=0`.

### T7 Teclas u y r en la ficha
```sh
prep; turno; commit_ $W siete; revisor 62 limpio
done_ $T; estado $T idle; sleep 1; ficha $T; $H snapshot t7-en-revision >/dev/null
$H cli key u; sleep 1; pgrep -f "sleep 62" >/dev/null && echo "sigue" || echo "cortada"; sleep 2; tarea Uno; echo "copias=$(copias)"
$H snapshot t7-cancelada >/dev/null
revisor 1 menor; $H cli key r; sleep 4.5; tarea Uno; $H snapshot t7-revisada >/dev/null
```
PASS: `u` corta la revisión, la tarea llega con `revision` `cancelled`; `r` la
pide a mano y queda `reviewed`; el comentario menor no se envía. Capturas
`t7-en-revision` (estado «en revisión», «Revisando · …», botón «Cancelar
revisión») y `t7-revisada` (secciones «Revisión» y «Criterios de aceptación»,
botón «Revisar otra vez»).

### T8 Omitida en la tarea
```sh
prep; turno; commit_ $W ocho; ficha $T; $H cli key u; sleep 2.5; tarea Uno; $H snapshot t8-omitida >/dev/null
revisor 1 limpio; done_ $T; sleep 2.5; echo "revisiones=$(wc -l < $V | tr -d ' ')"; tarea Uno
turno; ficha $T; $H cli key u; sleep 2.5; tarea Uno
```
PASS: con `omitir` `true` no se lanza ninguna revisión y la tarea llega; `u` la
vuelve a usar (`omitir` `false`).

### T9 `hw task wait` espera la revisión y la vuelta
```sh
prep; turno; commit_ $W nueve; revisor 3 limpio
id=$(id_t Uno) t0=$(date +%s)
(sleep 0.3; done_ $T >/dev/null; estado $T idle) &
$H cli task wait $id | head -3; echo "seg=$(($(date +%s)-t0))"; wait
```
PASS: termina solo cuando la tarea está para revisar.

### T10 Cerrar la app a mitad
```sh
prep; turno; commit_ $W diez; revisor 63 limpio
done_ $T; estado $T idle; sleep 1.5; pgrep -f "sleep 63" >/dev/null && echo "en marcha"; echo "copias=$(copias)"
$H stop >/dev/null; sleep 1.5; pgrep -f "sleep 63" >/dev/null && echo "sigue" || echo "sin procesos"
raices
$H start --keep-session --config "$FK/config.toml"; sleep 3; tarea Uno
```
PASS: sin procesos ni copias al cerrar; al volver, `ready` `true` y razón «se
interrumpió antes de terminar».

### T11 Crash a mitad
```sh
$H cli task new --pane $(pane_p) --title "Barrido" --description "d" --launch >/dev/null; sleep 3
t=$(pane_t Barrido) w=$(wt Barrido)
estado $t working; commit_ $w once; revisor 8 limpio; done_ $t; sleep 4; echo "copias=$(copias)"
$H kill9 >/dev/null; sleep 5; raices
$H start --keep-session --config "$FK/config.toml"; sleep 3
raices; tarea Barrido
```
PASS: la copia queda al morir la app y se borra al volver a abrirla; misma
razón que T10.

### T12 El commit nuevo falla la verificación con la revisión anterior en marcha
```sh
U=Doce; $H cli task new --pane $(pane_p) --title "$U" --description "$DESC" --launch >/dev/null; sleep 3
prep; turno; commit_ $W doce-a; revisor 6 limpio
done_ $T; sleep 1; echo "copias=$(copias)"; commit_ $W doce-b; touch $CTL/falla
done_ $T; sleep 7; tarea $U; echo "copias=$(copias)"
rm $CTL/falla; revisor 0 limpio; done_ $T; sleep 3; tarea $U
```
PASS: `codigo=1`, `ready` `false` y `copias=0`; al arreglarlo se revisa y
llega.

### T13 Mensaje de la persona sin enviar
```sh
prep; turno; commit_ $W trece; revisor 2 mixto; $H cli focus --pane $T
done_ $T; estado $T idle; $H cli send --pane $T "hola a medias"; sleep 4
echo "terminal: [$(cat -v $R)]"; $H snapshot t13-borrador >/dev/null
$H cli send --pane $T $'\x15'; sleep 1; grep -c 'Otro agente revisó' $R; sleep 2.5; tarea $U
```
PASS: la terminal solo tiene «hola a medias»; la captura `t13-borrador` muestra
el aviso «El revisor dejó comentarios importantes y el agente no los recibió:
hay un mensaje sin enviar en su terminal»; al borrarlo con Ctrl+U el comentario
llega (el conteo da 1).

### T14 El agente se cierra antes
```sh
$H cli task new --pane $(pane_p) --title "Cerrado" --description "d" --launch >/dev/null; sleep 3
t=$(pane_t Cerrado) w=$(wt Cerrado)
estado $t working; commit_ $w catorce; revisor 4 mixto; done_ $t; sleep 0.5
a=$(agente_en $w); echo "agente=$a"; [[ -n $a ]] && kill $a; sleep 6; tarea Cerrado; $H snapshot t14-sin-agente >/dev/null
$H cli task new --pane $(pane_p) --title "Esperando" --description "d" --launch >/dev/null; sleep 3
t=$(pane_t Esperando) w=$(wt Esperando)
estado $t working; commit_ $w espera; revisor 1 mixto; done_ $t; sleep 4; tarea Esperando
a=$(agente_en $w); echo "agente=$a"; [[ -n $a ]] && kill $a; sleep 3; tarea Esperando
```
PASS: «Cerrado» queda `ready` `true` con el importante y el menor sin enviar.
«Esperando» pasa de `ready` `false` y `en_marcha` `true` a `ready` `true` y
`en_marcha` `false` cuando se cierra su agente, también sin enviar nada.

### T15 Dos tareas a la vez
`Doce` viene de recibir comentarios en T13: su primer `working` es la respuesta a
ese mensaje, así que se entrega antes de simular el turno nuevo.
```sh
$H cli task new --pane $(pane_p) --title "Dos" --description "d" --launch >/dev/null; sleep 3
t2=$(pane_t Dos) w2=$(wt Dos)
prep; revisor 0 limpio; estado $T working; done_ $T >/dev/null; sleep 1; turno; estado $t2 working; commit_ $W quince; : > $V; commit_ $w2 quince; revisor 3 limpio
done_ $T; done_ $t2; estado $T idle; estado $t2 idle; sleep 1.2; echo "copias=$(copias)"
sleep 5; tarea $U; tarea Dos; echo "revisiones=$(wc -l < $V | tr -d ' ') copias=$(copias)"
```
PASS: `copias=2` durante las revisiones; dos revisiones, las dos listas y
`copias=0` al final.

### T16 Terminar la tarea a mitad
```sh
t2=$(pane_t Dos) w2=$(wt Dos)
estado $t2 working; commit_ $w2 dieciseis; revisor 64 limpio; done_ $t2; estado $t2 idle; sleep 1.5
pgrep -f "sleep 64" >/dev/null && echo "en marcha"
ficha $t2; $H cli key c; sleep 0.6; $H cli key c; sleep 3
pgrep -f "sleep 64" >/dev/null && echo "sigue" || echo "sin procesos"; echo "copias=$(copias)"
$H cli task list --all | head
```
PASS: «en marcha», después «sin procesos» y `copias=0`, y la tarea deja de salir
en la lista.

### T17 Visor y hints
```sh
prep; turno; commit_ $W diecisiete; revisor 1 mixto
done_ $T; sleep 3.5; $H cli raise; ficha $T; $H snapshot t17-esperan >/dev/null
$H cli key v; sleep 1.2; $H snapshot t17-visor >/dev/null; $H cli key escape; sleep 0.3
ficha $T; $H cli key cmd+j; sleep 0.3; $H cli key f; sleep 0.4; $H snapshot t17-hints >/dev/null; $H cli key escape; $H cli key escape
estado $T idle; sleep 3; tarea $U
```
PASS: `t17-esperan` dice «1 comentario importante espera a que el agente termine
su turno»; `t17-visor` muestra «Revisor · importante» en ámbar y «Revisor ·
menor» en azul bajo su línea; `t17-hints` pone etiqueta en «Cancelar revisión»;
al quedar en reposo el importante se envía.

### T18 Mismo agente y modelo, y perfil inexistente
```sh
con_config 's/^agent = "antigravity"/agent = "claude"/; s/^model = "gemini-4-hydrogen-high"/model = "opus"/'
$H cli task new --pane $(pane_p) --title "Igual" --description "d" --launch >/dev/null; sleep 3
t=$(pane_t Igual) w=$(wt Igual); : > $V
estado $t working; commit_ $w igual; done_ $t; estado $t idle; sleep 2.5; tarea Igual
ficha $t; $H cli key r; sleep 0.5; $H snapshot t18-mismo >/dev/null; echo "revisiones=$(wc -l < $V | tr -d ' ')"
con_config 's/^reviewer = "revisor"/reviewer = "fantasma"/'
$H cli task new --pane $(pane_p) --title "Falta" --description "d" --launch >/dev/null; sleep 3
t=$(pane_t Falta); w=$(wt Falta)
estado $t working; commit_ $w falta; done_ $t; estado $t idle; sleep 2.5; tarea Falta
```
PASS: la primera queda `same_model`, `revisiones=0` y `t18-mismo` muestra «para
revisar · sin revisión automática» y el aviso al pulsar `r`; la segunda queda
`failed` con razón «el perfil «fantasma» no existe»; las dos con `ready` `true`.

### T19 Sin comandos aprobados
```sh
mv "$CFG/projects.toml" "$FK/projects.toml"; con_config ''
$H cli task new --pane $(pane_p) --title "Libre" --description "Sin criterios" --launch >/dev/null; sleep 3
T=$(pane_t Libre); W=$(wt Libre); : > $V; : > $R
estado $T working; commit_ $W libre; revisor 1 mixto; done_ $T; estado $T idle; sleep 2.5; tarea Libre; echo "revisiones=$(wc -l < $V | tr -d ' ')"
ficha $T; $H cli key r; sleep 4.5; tarea Libre; grep -c 'Otro agente revisó' $R; $H snapshot t19-manual >/dev/null
mv "$FK/projects.toml" "$CFG/projects.toml"
```
PASS: `revision` `null` y `revisiones=0`; `r` la pide a mano y lo importante
llega a la terminal (el conteo da 1).

### T20 Desactualizada
```sh
mv "$CFG/projects.toml" "$FK/projects.toml"; con_config ''
$H cli task new --pane $(pane_p) --title "Vieja" --description "Sin criterios" --launch >/dev/null; sleep 3
T=$(pane_t Vieja); W=$(wt Vieja)
estado $T working; commit_ $W vieja; revisor 0 menor; done_ $T; estado $T idle; sleep 1
ficha $T; $H cli key r; sleep 2.5; $H snapshot t20-al-dia >/dev/null
commit_ $W nueva; $H cli focus --pane $T; sleep 0.3; ficha $T; sleep 0.5; $H snapshot t20-vieja >/dev/null
$H cli key r; sleep 2.5; $H snapshot t20-otra-vez >/dev/null; tarea Vieja
mv "$FK/projects.toml" "$CFG/projects.toml"
```
PASS: `t20-vieja` muestra «desactualizada: hay cambios posteriores» aunque no
haya verificación; `t20-otra-vez`, tras revisar el commit nuevo, ya no.

### T21 Cerrar el pane del agente con comentarios esperando
```sh
con_config ''
$H cli task new --pane $(pane_p) --title "Cierra" --description "d" --launch >/dev/null; sleep 3
T=$(pane_t Cierra); W=$(wt Cierra)
estado $T working; commit_ $W cierra; revisor 1 mixto; done_ $T; sleep 4; tarea Cierra
$H cli focus --pane $T; sleep 0.3; $H cli key cmd+w; sleep 3; tarea Cierra
```
PASS: primero `ready` `false` y `en_marcha` `true`, porque el agente sigue
trabajando; al cerrar su pane, `ready` `true`, `en_marcha` `false` y los dos
comentarios sin enviar.

### T22 Salir desde el Dock a mitad
Salir desde el Dock o cerrar la sesión de macOS no pasa por `⌘Q`. Se pide solo a
la instancia de prueba, por su PID.
```sh
$H cli task new --pane $(pane_p) --title "Dock" --description "d" --launch >/dev/null; sleep 3
T=$(pane_t Dock); W=$(wt Dock); PID=$($H pid)
estado $T working; commit_ $W dock; revisor 66 limpio; done_ $T; estado $T idle; sleep 2
pgrep -f "sleep 66" >/dev/null && echo "en marcha"; echo "copias=$(copias)"
osascript -l JavaScript -e "ObjC.import('AppKit'); $.NSRunningApplication.runningApplicationWithProcessIdentifier($PID).terminate"
sleep 2; $H status; pgrep -f "sleep 66" >/dev/null && echo "sigue" || echo "sin procesos"; raices
```
PASS: «en marcha» y `copias=1`; después `detenida`, «sin procesos» y «sin
copias».

### T23 Reposo con una revisión en marcha y con la tarea revisada
```sh
con_config ''
$H cli task new --pane $(pane_p) --title "Reposo" --description "d" --launch >/dev/null; sleep 3
T=$(pane_t Reposo); W=$(wt Reposo)
estado $T working; commit_ $W reposo; revisor 120 menor; done_ $T; estado $T idle; sleep 1; ficha $T; $H raise; sleep 4
for i in 1 2 3; do $H metrics 10; done
$H cli key u; sleep 1; revisor 0 menor; $H cli key r; sleep 3; tarea Reposo; $H raise; sleep 4
for i in 1 2 3; do $H metrics 10; done
```
PASS (mediana, en los dos tramos): `frames == 0`, `cpu_pct <= 0.5`,
`idle_wakeups_per_s <= 2`, `threads <= 8`, `zombies == 0` y `occluded == false`.
Referencia: 0 frames, 0,0 % de CPU, 0,2 a 0,4 wake-ups/s y 5 o 6 hilos.

### T26 Un commit nuevo descarta los comentarios que esperaban
```sh
U=Veintiseis; $H cli task new --pane $(pane_p) --title "$U" --description "$DESC" --launch >/dev/null; sleep 3
prep; turno; commit_ $W primero; revisor 1 mixto
done_ $T; sleep 4; tarea $U
commit_ $W segundo; revisor 1 limpio; : > $V
done_ $T "Con otro commit"; estado $T idle; sleep 4
echo "revisiones nuevas=$(wc -l < $V | tr -d ' ') head=$(git -C $W rev-parse --short=7 HEAD) terminal: [$(cat -v $R)]"; tarea $U
```
PASS: antes de la segunda entrega, `en_marcha` `true` con un importante sin
enviar; la segunda responde «La verificación pasó y otro agente está revisando
el cambio…» con `codigo=0`, no los comentarios; `revisiones nuevas=1`, `commit`
igual a `head`, `importantes` 0, nada en la terminal y `ready` `true`. Con el
mismo commit los comentarios sí se entregan (T3).

### T27 Verificar a mano no borra los comentarios que esperan
```sh
prep; turno; commit_ $W tercero; revisor 1 mixto
done_ $T; sleep 4; ficha $T; $H cli key t; sleep 2; tarea $U
estado $T idle; sleep 2; grep -c 'Otro agente revisó' $R; tarea $U
```
PASS: tras `t` la verificación queda `passed` y sigue `en_marcha` `true`; al
terminar el turno, el comentario llega (el conteo da 1), con `en_marcha`
`false` y `vuelta` `true`.

### T28 Enviarlos desde el visor cuenta como la vuelta automática
```sh
U=Veintiocho; $H cli task new --pane $(pane_p) --title "$U" --description "$DESC" --launch >/dev/null; sleep 3
prep; turno; commit_ $W uno; revisor 1 mixto
done_ $T; sleep 4; $H cli raise; ficha $T; $H cli key v; sleep 1.2; $H cli key s; sleep 0.5; $H cli key escape
($H cli task wait $(id_t $U) > $FK/wait28.txt 2>&1; echo "wait codigo=$?" >> $FK/wait28.txt) &
sleep 0.5; estado $T idle; sleep 2; grep -c 'Falta validar' $R; tarea $U
grep -q codigo $FK/wait28.txt && echo "wait terminó antes de tiempo" || echo "wait sigue esperando"
estado $T working; sleep 0.5; commit_ $W corregido; revisor 0 limpio; done_ $T; estado $T idle; sleep 2; tail -1 $FK/wait28.txt; tarea $U
```
PASS: la terminal recibe los comentarios una sola vez; `ready` `false`,
`en_marcha` `false` y `vuelta` `true`; «wait sigue esperando»; después de
corregir, `wait codigo=0` y `ready` `true`.

### T29 Un agente sin hooks no deja la tarea «en revisión»
La verificación tarda 6 s para poder pedir la revisión mientras corre. El
agente se detecta por `HEAVYWEIGHT_AGENT`, así que su reposo no viene de un hook.
```sh
cp "$CFG/projects.toml" "$FK/projects.bien"; sed -i '' 's/^run = .*/run = "sleep 6"/' "$CFG/projects.toml"
cp $FK/zsh $FK/zsh.bien; sed -i '' 's/^PATH=/HEAVYWEIGHT_AGENT=claude PATH=/' $FK/zsh; con_config ''
U=Veintinueve; $H cli task new --pane $(pane_p) --title "$U" --description "$DESC" --launch >/dev/null; sleep 3; mv $FK/zsh.bien $FK/zsh
prep; commit_ $W uno; revisor 0 mixto; $H cli agents
$H cli task done --pane $T >/dev/null 2>&1 & p=$!; sleep 0.8; kill $(pgrep -P $p) $p 2>/dev/null
ficha $T; $H cli key r; sleep 3; tarea $U; sleep 5; tarea $U; echo "avisos: $($H log 2000 | grep -c 'aviso: El revisor dejó comentarios importantes, pero el agente no avisa')"
($H cli task wait $(id_t $U) > $FK/wait29.txt 2>&1; echo "wait codigo=$?" >> $FK/wait29.txt) &
sleep 1.5; grep codigo $FK/wait29.txt || echo "wait sigue esperando"
echo "terminal: [$(cat -v $R)]"; mv "$FK/projects.bien" "$CFG/projects.toml"
```
PASS: la revisión termina antes que la verificación; al pasar esta, `ready`
`true`, `en_marcha` `false` y los comentarios sin enviar; `avisos: 1` («El
revisor dejó comentarios importantes, pero el agente no avisa cuándo termina:
envíaselos desde el visor»); `wait codigo=0` y `terminal: []`.

### T30 El agente se cierra justo al recibirlos
```sh
con_config ''
U=Treinta; $H cli task new --pane $(pane_p) --title "$U" --description "$DESC" --launch >/dev/null; sleep 3
prep; turno; commit_ $W uno; revisor 1 mixto; done_ $T; sleep 4; touch $CTL/muere
estado $T idle; sleep 3; rm $CTL/muere; grep -c 'Otro agente revisó' $R; agente_en $W; tarea $U; $H snapshot t30-cerrado >/dev/null
```
PASS: el agente recibe el mensaje y se cierra; `ready` `true`, `en_marcha`
`false` y el comentario importante otra vez sin enviar.

### T31 Con otro nombre de remoto por defecto en git
```sh
$H stop >/dev/null; GIT_CONFIG_COUNT=1 GIT_CONFIG_KEY_0=clone.defaultRemoteName GIT_CONFIG_VALUE_0=upstream $H start --keep-session --config "$FK/config.toml" >/dev/null; sleep 2
U=Treintayuno; $H cli task new --pane $(pane_p) --title "$U" --description "$DESC" --launch >/dev/null; sleep 3
prep; turno; commit_ $W uno; revisor 0 limpio; done_ $T; estado $T idle; sleep 3; tarea $U; echo "copias=$(copias)"
```
PASS: `revision` `reviewed`, sin razón de fallo, y `copias=0`.

### T24 Revisores reales
```sh
real() {
  local prog=$1 rev=$2 modelo=$3 titulo=$4
  $H stop >/dev/null; mkdir -p $FK/bin-$titulo; cp "$FK/claude" "$FK/bin-$titulo/$5"
  printf '#!/bin/sh\nPATH=%s:$PATH exec /bin/zsh -f "$@"\n' "$FK/bin-$titulo" > "$FK/bin-$titulo/zsh"; chmod +x "$FK/bin-$titulo/zsh"
  sed "s#^shell = .*#shell = \"$FK/bin-$titulo/zsh\"#; s/^agent = \"claude\"/agent = \"$prog\"/; s/^agent = \"antigravity\"/agent = \"$rev\"/; s/^model = .*/model = \"$modelo\"/" "$FK/config.toml" > "$FK/real.toml"
  [[ $prog == antigravity ]] && python3 -I - "$FK/real.toml" "$rev" <<'PY'
import sys
s=open(sys.argv[1]).read(); a,b=s.split("[profiles.revisor]")
s=a.replace('agent = "%s"'%sys.argv[2],'agent = "antigravity"')+"[profiles.revisor]"+b.replace('agent = "antigravity"','agent = "%s"'%sys.argv[2])
open(sys.argv[1],"w").write(s)
PY
  sed -n '/^\[tasks\]/,$p' "$FK/real.toml"
  $H start --keep-session --config "$FK/real.toml" >/dev/null; sleep 3
  $H cli task new --pane $(pane_p) --title "$titulo" --description "$DESC2" --launch >/dev/null; sleep 4
  T=$(pane_t $titulo); W=$(wt $titulo); : > $R
  $H cli report --pane $T --state working --agent $prog
  printf 'def promedio(numeros):\n    return sum(numeros) / len(numeros)\n' > $W/promedio.py; git -C $W add .; git -C $W commit -qm "feat: promedio"
  done_ $T; $H cli report --pane $T --state idle --agent $prog
  local t0=$(date +%s) i; for i in {1..90}; do sleep 2; tarea $titulo | grep -q '"en_marcha": false' && break; done
  echo "seg=$(($(date +%s)-t0))"; sleep 1; tarea $titulo; cat $R; echo; $H cli raise; ficha $T; $H snapshot t24-$titulo >/dev/null
}
DESC2=$'Función promedio(numeros) en promedio.py\n\n## Criterios de aceptación\n- Existe promedio(numeros) en promedio.py\n- Una lista vacía devuelve 0'
real claude antigravity gemini-4-hydrogen-high Hidrogeno claude
real antigravity claude sonnet Soneto agy
```
PASS: Antigravity revisa a Claude (simulado) y Claude Code revisa a
Antigravity (simulado). En las dos, `revision` `reviewed`, el criterio 2
`unmet` y el comentario sobre la lista vacía llega a la terminal. Menos de un
minuto cada una.

```sh
$H stop; rm -rf "$FK"
```

### T25 Límite real de 15 minutos
Usa una instancia propia con `HEAVYWEIGHT_TEST_DIR=/tmp/hw-test-$USER-15` para
poder correr en paralelo. Antes de pegar este bloque, en otra `zsh` con esa
variable exportada hay que repetir T0 cambiando `D` a `/tmp/hw-test-$USER-15` y
`FK` a `test-results/input/t15`.
```sh
PID=$($H status | grep -o '[0-9]*' | head -1); echo "pid=$PID"
prep; turno; commit_ $W quince; revisor 1200 limpio; done_ $T; estado $T idle; T0=$(date +%s); sleep 2
pgrep -f "sleep 1200" >/dev/null && echo "en marcha"
$H cli task wait $(id_t Uno) >/dev/null; echo "wait terminó a los $(($(date +%s)-T0)) s"
sleep 3; tarea Uno
pgrep -f "sleep 1200" >/dev/null && echo "sigue" || echo "sin procesos"
echo "copias=$(find ${TMPDIR%/}/heavyweight-revisor-$PID -mindepth 1 -maxdepth 1 | wc -l | tr -d ' ')"
$H snapshot t-quince >/dev/null; $H stop
```
PASS: `wait` termina a los ~900 s; `ready` `true`, `revision` `failed` con la
razón «pasó de 15 minutos»; «sin procesos» y `copias=0`.

## Bloque U: CI del PR (E6)

Prueba los checks del CI en la ficha, la espera sin timers, la vuelta del fallo
al agente, los tres intentos aparte de los locales y la oferta de lo que le
falta al proyecto. El `gh` simulado lleva su propio estado; **nunca uses un
repositorio real de GitHub**. Los avisos se leen en el log.

**Reglas:** las del §0. Cada caso empieza donde dejó el anterior y se pega en
el mismo zsh. La app espera al CI con un proceso (`gh event listen`, o
`gh pr checks --watch` si no hay eventos): `avisa` simula que GitHub terminó un
grupo de checks. Tras subir commits, la espera confirma 10 s después que un
resultado ya terminado no era del commit anterior; por eso los casos registran
primero los checks en curso y después los terminan.

### U0 Preparación
Auxiliares en `test-results/input/u` y `/tmp/hw-test-$USER`:

- `ci`: fija los checks del PR, cada uno como `workflow/nombre:RESULTADO[:job]`
  (`EN_CURSO` para uno sin terminar; `ext/nombre:RESULTADO` para un estado
  externo). Sin argumentos, el PR no tiene checks.
- `avisa`: despierta a quien escucha eventos y espera a que la app lo lea.
- `corre`: registra los checks en curso y espera a que la app los vea.
- `esperas`: cuenta los procesos que esperan al CI.
- `tarea`: muestra `ready`, los intentos y el commit del último fallo enviado.
- `sube`: hace un commit en el worktree y lo sube con `hw task pr`.
- `avisos`: últimos avisos de la app desde la última llamada.

```sh
H=./scripts/hw-test.sh; D=/tmp/hw-test-$USER; FK=$PWD/test-results/input/u; CTL=$FK/ctl; CFG=$D/cfg/heavyweight; R=$FK/recibido.log
tarea() { sleep 2; python3 -I - "$CFG/tasks.json" "$1" <<'PY'
import json,sys
def w(o):
    if isinstance(o,dict):
        if "title" in o and "status" in o: yield o
        else:
            for v in o.values(): yield from w(v)
    elif isinstance(o,list):
        for v in o: yield from w(v)
for t in w(json.load(open(sys.argv[1]))):
    if t["title"]==sys.argv[2]:
        print(json.dumps({"ready":bool(t.get("ready")),"vigila":bool(t.get("ci_watching")),"fallos_ci":t.get("ci_failures",0),"enviado":(t.get("ci_sent") or "")[:7],"fallos_locales":t.get("verify_failures",0),"estado":t["status"]},ensure_ascii=False))
PY
}
id_t() { $H cli task list --json | python3 -I -c 'import json,sys; print([t["id"] for t in json.load(sys.stdin) if t["title"]==sys.argv[1]][0])' "$1"; }
pane_t() { $H cli panes --json | python3 -I -c 'import json,sys; print([p["pane"] for p in json.load(sys.stdin)["panes"] if (p.get("task") or "")==sys.argv[1]][0])' "$1"; }
pane_p() { $H cli panes --json | python3 -I -c 'import json,sys; print([p["pane"] for p in json.load(sys.stdin)["panes"] if p["workspace"]=="proj" and not p.get("task")][0])'; }
wt() { $H cli task list --json | python3 -I -c 'import json,sys; print([t["worktree"] for t in json.load(sys.stdin) if t["title"]==sys.argv[1]][0])' "$1"; }
estado() { $H cli report --pane $1 --state $2 --agent claude; }
ficha() { $H cli focus --pane $1; sleep 0.3; $H cli key cmd+i; sleep 0.8; }
agente_en() { local p; for p in $(pgrep -f "$FK/claude"); do lsof -a -p $p -d cwd -Fn 2>/dev/null | grep -q "$1\$" && echo $p; done; }
ci() { python3 -I - "$CTL/checks.json" "$@" <<'PY'
import json,sys,os
items=[]
for a in sys.argv[2:]:
    head,*r=a.split(":"); wf,_,name=head.partition("/"); res=r[0]; job=r[1] if len(r)>1 else ""
    if wf=="ext":
        items.append({"__typename":"StatusContext","context":name,"state":"PENDING" if res=="EN_CURSO" else res,"targetUrl":"https://ci.example.invalid/"+name})
    else:
        run=res=="EN_CURSO"
        items.append({"__typename":"CheckRun","name":name,"workflowName":wf,"status":"IN_PROGRESS" if run else "COMPLETED","conclusion":"" if run else res,"startedAt":"2026-12-26T00:00:00Z","detailsUrl":"https://github.com/acme/proj/actions/runs/900/job/"+(job or "1")})
t=sys.argv[1]+".tmp"; open(t,"w").write(json.dumps(items)); os.replace(t,sys.argv[1])
PY
}
avisa() { touch $CTL/evento; sleep ${1:-2.5}; }
corre() { ci "$@"; avisa; }
esperas() { pgrep -f "$FK/gh (event listen|pr checks .*--watch)" | wc -l | tr -d ' '; }
sube() { echo "$2" >> "$1/a.txt"; git -C "$1" commit -qam "feat: $2"; $H cli task pr --pane $T --title "${3:-CI}"; }
L0=0; avisos() { local n=$(wc -l < "$CFG/heavyweight.log"); tail -n +$((L0+1)) "$CFG/heavyweight.log" | grep -o 'aviso: .*'; L0=$n; }
turno() { estado $T idle; sleep 0.4; estado $T working; sleep 0.4; }

$H stop >/dev/null 2>&1; rm -rf "$FK"; mkdir -p "$CTL"
cat > "$FK/claude" <<FIN
#!/usr/bin/python3 -I
import os,sys,tty
sys.stdout.write("\x1b[?2004hagente de prueba\r\n"); sys.stdout.flush()
tty.setraw(0)
log=open("$FK/recibido.log","ab",buffering=0)
while True:
    b=os.read(0,65536)
    if not b: break
    log.write(b)
    if os.path.exists("$CTL/muere"): break
FIN
cat > "$FK/gh" <<FIN
#!/usr/bin/python3 -I
import json,os,subprocess,sys,time
C="$CTL"; G="$D/fx/origin.git"; a=sys.argv[1:]
def rd(n,d=""):
    try: return open(C+"/"+n).read().strip()
    except FileNotFoundError: return d
def wr(n,v): open(C+"/"+n,"w").write(v)
def checks(): return json.loads(rd("checks.json","[]") or "[]")
def pend(): return sum(1 for c in checks() if c.get("status")=="IN_PROGRESS" or c.get("state")=="PENDING")
open(C+"/gh.log","a").write(" ".join(a[:3]+[x for x in a[3:] if x.startswith("-")])+"\n")
if a[:2]==["pr","create"]:
    n=str(int(rd("n","10"))+1); wr("n",n); wr("rama"+n,a[a.index("--head")+1]); wr("estado"+n,"OPEN")
    print("https://github.com/acme/proj/pull/"+n)
elif a[:2]==["pr","view"]:
    n=a[2].rsplit("/",1)[1]; head=subprocess.run(["git","--git-dir",G,"rev-parse","refs/heads/"+rd("rama"+n)],capture_output=True,text=True).stdout.strip()
    print(json.dumps({"state":rd("estado"+n),"isDraft":True,"reviewDecision":"","mergeable":"MERGEABLE","statusCheckRollup":checks(),"headRefOid":head}))
elif a[:2]==["pr","checks"]:
    if not checks(): sys.stderr.write("no checks reported\n"); sys.exit(1)
    if "--watch" in a:
        while pend(): time.sleep(0.3)
        sys.exit(1)
    print(pend())
elif a[:2]==["event","listen"]:
    if os.path.exists(C+"/sin_eventos"): sys.stderr.write('unknown command "event" for "gh"\n'); sys.exit(1)
    sys.stderr.write("Listening for events.\nChanges made before this point are not reported; read the current state now.\n"); sys.stderr.flush()
    ini=time.time(); tope=float(rd("tope","3600")) if a[a.index("--timeout")+1]=="1h" else float(rd("tope_corto","120"))
    while time.time()-ini<tope:
        try:
            if os.stat(C+"/evento").st_mtime>ini: print("{}"); sys.exit(0)
        except FileNotFoundError: pass
        time.sleep(0.2)
    sys.stderr.write("Timed out waiting for events.\n"); sys.exit(8)
elif a[:2]==["run","view"]:
    j=a[a.index("--job")+1]; log=rd("job"+j)
    if not log: sys.stderr.write("log not found\n"); sys.exit(1)
    print(log)
else: sys.exit(1)
FIN
printf '#!/bin/sh\nPATH=%s:$PATH exec /bin/zsh -f "$@"\n' "$FK" > "$FK/zsh"
chmod +x "$FK/claude" "$FK/gh" "$FK/zsh"
printf 'notify_sound = false\nnotify_bounce = false\nconfirm_quit = false\nconfirm_close_working = false\ncheck_updates = false\nshell = "%s/zsh"\n\n[tasks]\nagent = "claude"\nworktrees_dir = "%s/wt"\n' "$FK" "$D" > "$FK/config.toml"
python3 -I - "$CTL/job7" <<'PY'
import sys
l=["test\tCorrer tests\t\ufeff2026-12-26T10:00:00.1234567Z ##[group]cargo test"]
l+=["test\tCorrer tests\t2026-12-26T10:00:01.1234567Z relleno %d"%i for i in range(200)]
l+=["test\tCorrer tests\t2026-12-26T10:00:02.1234567Z \x1b[31mFALLO\x1b[0m suma::con_cero","test\tCorrer tests\t2026-12-26T10:00:03.1234567Z ##[error]Process completed with exit code 101."]
open(sys.argv[1],"w").write("\n".join(l))
PY
$H start --config "$FK/config.toml"; sleep 1.5
mkdir -p $D/fx; P=$D/fx/proj
git init -q -b main $P; printf 'uno\n' > $P/a.txt
git -C $P config user.name qa; git -C $P config user.email qa@example.invalid
git -C $P add .; git -C $P commit -q -m "chore: inicio"
git init -q --bare $D/fx/origin.git; git -C $P remote add origin $D/fx/origin.git; git -C $P push -q -u origin main
$H cli open $P; sleep 1
nueva() { git -C $P remote set-url origin $D/fx/origin.git; $H cli task new --pane $(pane_p) --title "$1" --description "Tarea de prueba" --launch >/dev/null; sleep 3
  git -C $P remote set-url origin https://github.com/acme/proj.git; git -C $P remote set-url --push origin $D/fx/origin.git
  T=$(pane_t "$1"); W=$(wt "$1"); : > $R; ci; }
```
PASS: la instancia arranca con `proj` abierto.

### U1 Los checks en la ficha, sin timers propios
```sh
nueva Uno; estado $T working; sube $W uno; sleep 3; echo "esperas=$(esperas)"; tarea Uno
corre CI/test:EN_CURSO:7 CI/lint:EN_CURSO:8 Deploy/web:SKIPPED ext/cobertura:SUCCESS
$H cli raise; ficha $T; $H snapshot u1-en-curso >/dev/null; echo "esperas=$(esperas)"
$H cli task done --pane $T --summary "Listo"; estado $T idle; sleep 1; tarea Uno
ci CI/test:SUCCESS:7 CI/lint:SUCCESS:8 Deploy/web:SKIPPED ext/cobertura:SUCCESS; avisa
$H snapshot u1-paso >/dev/null; echo "esperas=$(esperas) terminal: [$(cat -v $R)]"; tarea Uno; avisos
```
PASS: `esperas=1` y `vigila` `true` tras subir; `u1-en-curso` muestra la sección
«CI» con `… CI / lint · en curso`, `… CI / test · en curso`, `✓ cobertura` y
`– Deploy / web · omitido`; la tarea llega `ready` `true` sin esperar al CI;
`u1-paso` muestra los tres con `✓`; al final `esperas=0`, `vigila` `false`, la
terminal vacía y ningún aviso de fallo.

### U2 El CI falla con el agente en reposo
```sh
turno; sube $W dos; corre CI/test:EN_CURSO:7 CI/lint:EN_CURSO:8
$H cli task done --pane $T --summary "Listo"; estado $T idle; sleep 1; tarea Uno
ci CI/test:FAILURE:7 CI/lint:SUCCESS:8; avisa 4
grep -v relleno $R | cat -v; echo "relleno: $(grep -c relleno $R)"; tarea Uno; echo "head=$(git -C $W rev-parse --short=7 HEAD)"; avisos
ficha $T; $H snapshot u2-fallo >/dev/null; grep -c 'run view --job' $CTL/gh.log
```
PASS: `ready` pasa de `true` a `false` al recibirlo; la terminal recibe «Falló el
CI del PR en el commit … (intento 1 de 3).», `✗ CI / test`, el final del registro
(sin tabuladores, marcas de tiempo, colores ni `##[error]`, y con menos de las
200 líneas de `relleno`) y la indicación de
avisar sin tocar nada si no es de su cambio; no menciona `lint`; `fallos_ci` 1,
`enviado` igual a `head`, `fallos_locales` 0 y el aviso «El agente recibió el
fallo del CI». `u2-fallo` muestra `✗ CI / test · falló` y «El agente recibió este
fallo · intento 1 de 3».

### U3 Espera a que termine el turno
```sh
estado $T working; sleep 0.4; : > $R; sube $W tres; corre CI/test:EN_CURSO:7
ci CI/test:FAILURE:7; avisa 4; echo "terminal: [$(cat -v $R)]"; ficha $T; $H snapshot u3-espera >/dev/null
estado $T idle; sleep 1.5; grep -o 'intento . de .' $R; tarea Uno
```
PASS: con el agente trabajando la terminal queda vacía y `u3-espera` dice «El
fallo le llega al agente cuando termine su turno»; al terminar llega con
«intento 2 de 3».

### U4 Al tercer fallo ya no vuelve solo
```sh
avisos >/dev/null; estado $T working; sleep 0.4; : > $R; sube $W cuatro; corre CI/test:EN_CURSO:7
$H cli task done --pane $T --summary "Listo"; estado $T idle; ci CI/test:FAILURE:7; avisa 4
echo "terminal: [$(cat -v $R)]"; tarea Uno; avisos; ficha $T; $H snapshot u4-tercero >/dev/null
```
PASS: la terminal queda vacía; `ready` `true`, `fallos_ci` 3 y el aviso «El CI
falló 3 veces seguidas en «Uno»: ya no vuelve solo al agente», que también se ve
en `u4-tercero` junto al botón «Enviar el fallo del CI».

### U5 Enviarlo a mano y reiniciar la cuenta
```sh
$H cli key i; sleep 2.5; grep -c 'Falló el CI del PR en el commit' $R; grep -c 'intento' $R; tarea Uno
estado $T working; sleep 0.4; : > $R; sube $W cinco; corre CI/test:EN_CURSO:7; ci CI/test:SUCCESS:7; avisa; estado $T idle; sleep 0.5; tarea Uno
```
PASS: `i` escribe el fallo sin número de intento (1 y 0) y deja `ready` `false` y
`fallos_ci` 0; cuando el CI pasa, `enviado` queda vacío.

### U6 Un commit nuevo descarta el fallo que esperaba
```sh
turno; : > $R; avisos >/dev/null; sube $W seis; corre CI/test:EN_CURSO:7; ci CI/test:FAILURE:7; avisa 4
echo x >> $W/a.txt; git -C $W commit -qam "fix: antes de tiempo"; estado $T idle; sleep 2
echo "terminal: [$(cat -v $R)]"; tarea Uno; avisos
```
PASS: la terminal queda vacía, `fallos_ci` 0 y ningún aviso.

### U7 Cancelados y los que piden una acción: solo a la persona
```sh
turno; sube $W siete; corre CI/test:EN_CURSO:7; $H cli task done --pane $T --summary "Listo"; estado $T idle
ci CI/test:CANCELLED:7 CI/deploy:ACTION_REQUIRED:9; avisa 4
echo "terminal: [$(cat -v $R)]"; tarea Uno; avisos; ficha $T; $H snapshot u7-persona >/dev/null
```
PASS: la terminal queda vacía, `ready` `true`, `fallos_ci` 0 y el aviso «El CI de
«Uno» te necesita: CI / deploy pide una acción tuya»; `u7-persona` muestra los
dos con `✗` y sin botón para enviar.

### U8 Mensaje de la persona sin enviar
```sh
turno; : > $R; sube $W ocho; corre CI/test:EN_CURSO:7; $H cli focus --pane $T; estado $T idle
$H cli send --pane $T "hola a medias"; ci CI/test:FAILURE:7; avisa 4; echo "terminal: [$(cat -v $R)]"; avisos
$H cli send --pane $T $'\x15'; sleep 2; grep -c 'Falló el CI del PR' $R
```
PASS: la terminal solo tiene «hola a medias» y sale el aviso «El CI falló y el
agente no lo sabe: hay un mensaje sin enviar en su terminal»; al borrarlo con
Ctrl+U llega (1).

### U9 El agente se cierra: justo al recibirlo y antes
```sh
nueva Nueve; estado $T working; sube $W nueve; corre CI/test:EN_CURSO:7; $H cli task done --pane $T --summary "Listo"; estado $T idle
touch $CTL/muere; ci CI/test:FAILURE:7; avisa 4; rm $CTL/muere; grep -c 'Falló el CI del PR' $R; agente_en $W; tarea Nueve; avisos
ficha $T; $H cli key i; sleep 1; avisos; $H snapshot u9-sin-agente >/dev/null
nueva Diez; estado $T working; sube $W diez; corre CI/test:EN_CURSO:7; $H cli task done --pane $T --summary "Listo"; estado $T idle; sleep 0.5
a=$(agente_en $W); [[ -n $a ]] && kill $a; sleep 1.5; ci CI/test:FAILURE:7; avisa 4; tarea Diez; avisos; agente_en $W
```
PASS: «Nueve» recibe el mensaje, se cierra y queda `ready` `true`, `fallos_ci` 0 y
`enviado` vacío, con el aviso «El agente se cerró sin recibir el fallo del CI:
envíaselo desde la ficha»; `i` sin agente avisa «La tarea no tiene un agente
activo: inícialo para enviar el fallo del CI». «Diez» sigue `ready` `true`, avisa
«El CI falló en «Diez» y el agente no está abierto: envíaselo desde la ficha» y
no se relanza nada (sin PID).

### U10 Agente sin hooks
```sh
cp $FK/zsh $FK/zsh.bien; sed -i '' 's/^PATH=/HEAVYWEIGHT_AGENT=claude PATH=/' $FK/zsh
$H stop >/dev/null; $H start --keep-session --config "$FK/config.toml" >/dev/null; sleep 2; L0=0; avisos >/dev/null
nueva Once; mv $FK/zsh.bien $FK/zsh; sube $W once; corre CI/test:EN_CURSO:7; ci CI/test:FAILURE:7; avisa 4
echo "terminal: [$(cat -v $R)]"; tarea Once; avisos
ficha $T; $H cli key i; sleep 1; avisos; $H cli key i; sleep 2.5; grep -c 'Falló el CI del PR' $R
```
PASS: no se escribe solo y avisa que el agente «no avisa cuándo termina»; `i`
pide confirmar y la segunda vez lo escribe (1).

### U11 `gh` sin eventos y un check externo
```sh
$H stop >/dev/null; $H start --keep-session --config "$FK/config.toml" >/dev/null; sleep 2; L0=0; avisos >/dev/null
touch $CTL/sin_eventos; nueva Doce; estado $T working; ci CI/test:EN_CURSO:7; sube $W doce; sleep 2; pgrep -fl "$FK/gh pr checks" | grep -c watch
estado $T idle; ci CI/test:FAILURE:7; sleep 4; grep -c 'Falló el CI del PR' $R; rm $CTL/sin_eventos
estado $T working; sleep 0.4; : > $R; ci CI/test:SUCCESS:7 ext/cobertura:EN_CURSO; sube $W trece; sleep 1.5; avisa; pgrep -fl "$FK/gh pr checks" | grep -c watch
ci CI/test:SUCCESS:7 ext/cobertura:FAILURE; sleep 4; estado $T idle; sleep 2; cat -v $R | head -c 500; echo; echo "esperas=$(esperas)"
```
PASS: sin eventos espera con `gh pr checks --watch` (1) y el fallo llega igual;
con un check externo en curso también consulta (1), y el mensaje trae `✗
cobertura` con su enlace, sin registro; `esperas=0`.

### U12 Cerrar la app, volver y un crash
```sh
nueva Catorce; estado $T working; sube $W catorce; corre CI/test:EN_CURSO:7; echo "esperas=$(esperas)"
$H stop >/dev/null; sleep 1; echo "al cerrar: esperas=$(esperas)"
$H start --keep-session --config "$FK/config.toml" >/dev/null; sleep 4; echo "al volver: esperas=$(esperas)"; tarea Catorce
$H kill9 >/dev/null; $H start --keep-session --config "$FK/config.toml" >/dev/null; sleep 4; L0=0; avisos >/dev/null
ci CI/test:FAILURE:7; avisa 4; tarea Catorce; avisos; echo "esperas=$(esperas)"
```
PASS: `esperas=1`; al cerrar 0; al volver 6 con `vigila` `true`, una por cada PR
abierto del bloque: al abrir la app se leen todos, porque se ven en la barra
lateral, y el `gh` simulado los da en curso; tras el crash se entera del fallo y
avisa que el agente no está abierto; `esperas=0`.

### U13 Terminar la tarea y un proyecto sin CI
```sh
nueva Quince; estado $T working; sube $W quince; corre CI/test:EN_CURSO:7; echo "esperas=$(esperas)"
estado $T idle; ficha $T; $H cli key c; sleep 0.6; $H cli key c; sleep 3; echo "al terminar: esperas=$(esperas)"
echo 4 > $CTL/tope_corto; nueva Dieciseis; estado $T working; sube $W dieciseis; sleep 1; echo "esperas=$(esperas)"; ficha $T; $H snapshot u13-esperando >/dev/null
sleep 6; echo "sin checks: esperas=$(esperas)"; tarea Dieciseis; $H snapshot u13-sin-ci >/dev/null; rm $CTL/tope_corto
```
PASS: 1, 0, 1 y 0; `u13-esperando` dice «Esperando los checks del PR» y
`u13-sin-ci` no tiene sección «CI»; `vigila` `false`.

### U14 Reposo con el CI en marcha
```sh
turno; sube $W reposo; corre CI/test:EN_CURSO:7; estado $T idle; ficha $T; $H raise; sleep 4; echo "esperas=$(esperas)"
for i in 1 2 3; do $H metrics 10; done
ci CI/test:SUCCESS:7; avisa; $H raise; sleep 4
for i in 1 2 3; do $H metrics 10; done
```
PASS (mediana, en los dos tramos): `frames == 0`, `cpu_pct <= 0.5`,
`idle_wakeups_per_s <= 2`, `threads <= 8`, `zombies == 0` y `occluded == false`.

### U15 Lo que le falta al proyecto se ofrece como tarea
`web` tiene tests y linter en `package.json`, sin formateador ni CI. La fila
«Lo que le falta» es la 4, después de «No verificar este proyecto».
```sh
WEB=$D/fx/web; mkdir -p $WEB; printf '%s\n' '{"name":"web","scripts":{"test":"echo test","lint":"echo lint"}}' > $WEB/package.json
git -C $WEB init -q -b main; git -C $WEB config user.name qa; git -C $WEB config user.email qa@example.invalid
git -C $WEB add .; git -C $WEB commit -q -m "chore: inicio"
$H cli open $WEB; sleep 1; $H cli raise; $H cli key 'cmd+,' cmd+down cmd+down; sleep 0.5; $H snapshot u15-fila >/dev/null
$H cli key down down down down enter; sleep 0.8; $H snapshot u15-ventana >/dev/null
grep -c 'Agregar formateador y CI' $CFG/tasks.json; git -C $WEB status --short | wc -l | tr -d ' '; ls $CFG/projects.toml 2>/dev/null || echo "sin projects.toml"
$H cli key enter; sleep 3; python3 -I -c 'import json,sys; print([(t["title"],t["status"],t.get("kind")) for p in json.load(open(sys.argv[1]))["projects"] for t in p["tasks"] if t["title"].startswith("Agregar")])' $CFG/tasks.json
```
PASS: `u15-fila` muestra «Lo que le falta» con el botón «Crear tarea»; al pulsarlo
se cierra `⌘,` y `u15-ventana` es la ventana de tarea nueva con «Agregar
formateador y CI», tipo Feature, el proyecto `web` y los criterios de aceptación.
Hasta confirmar no hay tarea (0), ni archivos nuevos en el repo (0), ni
`projects.toml`; con `↩` se crea pendiente, sin lanzar.

```sh
$H stop; rm -rf "$FK"
```

## Bloque V: Git a la vista y cambios del proyecto (E7)

Prueba el estado de Git en la barra lateral, en la lista y en la ficha; los
cambios de la carpeta principal en el visor, sin tarea; los saltos de un cambio
al siguiente, la función de cada fragmento y las palabras resaltadas; y que todo
eso no agregue timers. El `gh` es simulado: **nunca uses un repositorio real de
GitHub**.

**Reglas:** las del §0. Cada caso empieza donde dejó el anterior y se pega en el
mismo zsh. Las capturas quedan en `test-results/`.

### V0 Preparación
Cuatro proyectos: `proj` (con remoto, un archivo de Rust, uno de TypeScript y uno
de texto), `dos` (sin remoto), `vacio` (repositorio sin commits) y `suelto` (sin
Git). Auxiliares: `git_vivos` cuenta los procesos de git de la instancia y
`aviso` muestra los avisos nuevos del log.

```sh
H=./scripts/hw-test.sh; D=/tmp/hw-test-$USER; FK=$PWD/test-results/input/v; CTL=$FK/ctl; CFG=$D/cfg/heavyweight
wt() { $H cli task list --json | python3 -I -c 'import json,sys; print([t["worktree"] for t in json.load(sys.stdin) if t["title"]==sys.argv[1]][0])' "$1"; }
pane_t() { $H cli panes --json | python3 -I -c 'import json,sys; print([p["pane"] for p in json.load(sys.stdin)["panes"] if (p.get("task") or "")==sys.argv[1]][0])' "$1"; }
pane_p() { $H cli panes --json | python3 -I -c 'import json,sys; print([p["pane"] for p in json.load(sys.stdin)["panes"] if p["workspace"]==sys.argv[1] and not p.get("task")][0])' "$1"; }
git_vivos() { pgrep -P $($H status | grep -o '[0-9]\+' | head -1) git | wc -l | tr -d ' '; }
L0=0; aviso() { local n=$(wc -l < "$CFG/heavyweight.log"); tail -n +$((L0+1)) "$CFG/heavyweight.log" | grep -o 'aviso: .*'; L0=$n; }
foto() { sleep ${2:-0.6}; $H snapshot $1 >/dev/null; }
checks() { python3 -I - "$CTL/checks$1" "$2" <<'PY'
import json,sys
r=sys.argv[2]
run=r=="EN_CURSO"
json.dump([] if r=="NINGUNO" else [{"__typename":"CheckRun","name":"test","workflowName":"CI","status":"IN_PROGRESS" if run else "COMPLETED","conclusion":"" if run else r,"startedAt":"2026-12-30T00:00:00Z","detailsUrl":"https://github.com/acme/proj/actions/runs/1/job/1"}],open(sys.argv[1],"w"))
PY
}

$H stop >/dev/null 2>&1; rm -rf "$FK"; mkdir -p "$CTL"
cat > "$FK/gh" <<FIN
#!/usr/bin/python3 -I
import json,os,subprocess,sys
C="$CTL"; G="$D/fx/origin.git"; a=sys.argv[1:]
def rd(n,d=""):
    try: return open(C+"/"+n).read().strip()
    except FileNotFoundError: return d
def wr(n,v): open(C+"/"+n,"w").write(v)
if a[:2]==["pr","create"]:
    n=str(int(rd("n","10"))+1); wr("n",n); wr("rama"+n,a[a.index("--head")+1]); wr("estado"+n,"OPEN")
    print("https://github.com/acme/proj/pull/"+n)
elif a[:2]==["pr","view"]:
    n=a[2].rsplit("/",1)[1]; head=subprocess.run(["git","--git-dir",G,"rev-parse","refs/heads/"+rd("rama"+n)],capture_output=True,text=True).stdout.strip()
    print(json.dumps({"state":rd("estado"+n),"isDraft":True,"reviewDecision":"","mergeable":"MERGEABLE","statusCheckRollup":json.loads(rd("checks"+n,"[]") or "[]"),"headRefOid":head}))
else: sys.exit(1)
FIN
printf '#!/bin/sh\nPATH=%s:$PATH exec /bin/zsh -f "$@"\n' "$FK" > "$FK/zsh"
chmod +x "$FK/gh" "$FK/zsh"
printf 'notify_sound = false\nnotify_bounce = false\nconfirm_quit = false\nconfirm_close_working = false\ncheck_updates = false\nshell = "%s/zsh"\n\n[tasks]\nagent = "ninguno"\nworktrees_dir = "%s/wt"\n' "$FK" "$D" > "$FK/config.toml"
FX=$D/fx; P=$FX/proj
commit() { git -C $1 add -A; git -C $1 commit -q -m "$2"; }
nuevo() { git init -q -b main $1; git -C $1 config user.name qa; git -C $1 config user.email qa@example.invalid; }
prepara() {
  mkdir -p $FX; nuevo $P
  python3 -I - $P <<'PY'
import sys
p=sys.argv[1]
rs=["struct Caja {","    total: u32,","}","","impl Caja {"]
for n in ("abrir","cerrar","contar"):
    rs+=["    fn %s(&self) -> u32 {"%n]+["        let paso_%d = %d;"%(i,i) for i in range(12)]+["        let valor = self.total + 1;","        valor","    }",""]
rs+=["}"]
open(p+"/caja.rs","w").write("\n".join(rs)+"\n")
ts=["export class Lista {"]
for n in ("agregar","quitar"):
    ts+=["  async %s(id: string): Promise<void> {"%n]+["    const paso%d = %d"%(i,i) for i in range(12)]+["    this.guardar(id)","  }",""]
ts+=["}"]
open(p+"/lista.ts","w").write("\n".join(ts)+"\n")
open(p+"/notas.txt","w").write("".join("nota %d\n"%i for i in range(1,61)))
PY
  commit $P "chore: inicio"
  git init -q --bare $FX/origin.git; git -C $P remote add origin $FX/origin.git; git -C $P push -q -u origin main
  nuevo $FX/dos; echo a > $FX/dos/a.txt; commit $FX/dos "chore: inicio"
  nuevo $FX/vacio; echo a > $FX/vacio/a.txt
  mkdir -p $FX/suelto; echo a > $FX/suelto/a.txt
}
$H start --config "$FK/config.toml" --open ""; prepara
for x in proj dos vacio suelto; do $H cli open $FX/$x; sleep 0.8; done
$H cli key cmd+alt+1; sleep 0.3; $H cli key cmd+shift+w; sleep 0.5; $H cli key cmd+alt+1; $H raise; foto v0
```
(La app abre primero la carpeta desde donde se lanza; se quita para que `proj` sea
el proyecto 1.)

PASS: `v0` muestra los cuatro proyectos: `proj` con `main` y nada más, `dos` con
`main`, `vacio` con `main ±1` y `suelto` sin segunda línea y con el nombre
centrado.

### V1 Rama, sin commitear, sin subir y por bajar
```sh
git clone -q $FX/origin.git $FX/otro 2>/dev/null; git -C $FX/otro config user.name qa; git -C $FX/otro config user.email qa@example.invalid
echo otro > $FX/otro/otro.txt; commit $FX/otro "feat: otro"; git -C $FX/otro push -q
echo uno >> $P/notas.txt; commit $P "feat: uno"; echo dos >> $P/notas.txt; commit $P "feat: dos"; git -C $P fetch -q
echo tres >> $P/notas.txt; mkdir $P/carpeta; echo x > $P/carpeta/x; echo y > $P/carpeta/y
foto v1-antes 1; $H cli key cmd+alt+2; sleep 0.4; $H cli key cmd+alt+1; foto v1-despues
git -C $FX/dos checkout -q --detach; $H cli key cmd+alt+2; foto v1-suelta; git -C $FX/dos checkout -q main; $H cli key cmd+alt+1
```
PASS: `v1-antes` sigue sin contadores (no hay vigilancia de archivos);
`v1-despues` muestra `main ±3 ↑2 ↓1` (cuenta los dos archivos de la carpeta
nueva); `v1-suelta` muestra en `dos` los 7 primeros caracteres del commit.

### V2 Un agente termina y el estado se lee solo
```sh
PP=$(pane_p proj); $H cli report --pane $PP --state working --agent claude; sleep 0.5
echo z > $P/carpeta/z; sleep 1.5; foto v2-trabajando
$H cli report --pane $PP --state idle --agent claude; foto v2-termino 1; $H cli clear --pane $PP; rm $P/carpeta/z
```
PASS: `v2-trabajando` sigue en `±3` y `v2-termino`, sin tocar nada, en `±4`.

### V3 Las tareas: fila, ficha y PR en la barra lateral
```sh
para_lanzar() { git -C $P remote set-url origin $FX/origin.git; }
para_pr() { git -C $P remote set-url origin https://github.com/acme/proj.git; git -C $P remote set-url --push origin $FX/origin.git; }
para_lanzar; for t in Uno Dos; do $H cli task new --pane $PP --title $t --description "Tarea de prueba" --launch >/dev/null; sleep 3; done
W1=$(wt Uno); W2=$(wt Dos)
echo a >> $W1/notas.txt; commit $W1 "feat: a"; echo b >> $W1/notas.txt
$H cli key cmd+l; foto v3-lista 1; $H cli focus --pane $(pane_t Uno); $H cli key cmd+i; foto v3-ficha 1
para_pr; checks 11 FAILURE; checks 12 SUCCESS; git -C $W1 commit -qam "feat: b"
$H cli task pr --pane $(pane_t Uno) --title Uno; foto v3-un-pr 2
echo c >> $W2/notas.txt; commit $W2 "feat: c"; $H cli task pr --pane $(pane_t Dos) --title Dos; foto v3-dos-pr 2
$H cli key cmd+l; foto v3-lista-pr 1
```
PASS: `v3-lista` muestra `±1 ↑1` en la fila de «Uno» y nada en «Dos»;
`v3-ficha`, la sección «Git» con «1 archivo sin commitear · 1 commit sin subir»;
`v3-un-pr`, `#11 ✗` en la línea de `proj` y la ficha con «Todo commiteado
y subido»; `v3-dos-pr`, `2 PR ✗`; `v3-lista-pr`, las dos filas sin contadores.

### V4 Un PR cerrado deja de contarse
```sh
echo CLOSED > $CTL/estado11; sleep 61; $H cli key cmd+alt+2; sleep 0.3; $H cli key cmd+alt+1; foto v4 2
$H cli focus --pane $PP
```
PASS: `v4` muestra `#12 ✓` en la línea de `proj`.

### V5 Los cambios del proyecto en el visor
```sh
aviso >/dev/null; $H cli key cmd+alt+v; foto v5-proyecto 1; $H cli key "c d s M"; sleep 0.3; aviso
$H cli key b; foto v5-commits 1; $H cli key b; foto v5-sin-commits 1; $H cli key escape; foto v5-cerrado
$H cli key cmd+shift+v; foto v5-segun-lugar 1; $H cli key cmd+shift+v; sleep 0.4
$H cli focus --pane $(pane_t Uno); $H cli key cmd+shift+v; foto v5-tarea 1; $H cli key b; sleep 0.3; aviso
$H cli key cmd+alt+v; foto v5-de-tarea-a-proyecto 1; $H cli key cmd+alt+v; sleep 0.4
$H cli key cmd+j; sleep 0.3; $H cli key f; foto v5-hints; $H cli key "escape escape"
$H cli key cmd+alt+2; $H cli key cmd+alt+v; foto v5-limpio 1; $H cli key b; sleep 0.5; aviso; $H cli key escape
$H cli key cmd+alt+4; $H cli key cmd+alt+v; foto v5-sin-git 1; $H cli key escape; $H cli key cmd+alt+1
```
PASS: `v5-proyecto` se titula «Cambios · proj» y lista `carpeta/x`, `carpeta/y`
y `notas.txt`, este con una sola línea agregada; `c`, `d`, `s` y `M` avisan que
no hay tarea; `v5-commits` se titula «… · con los commits sin subir» y `notas.txt`
suma los dos commits; `v5-sin-commits` es igual a `v5-proyecto`; `v5-cerrado`
vuelve a la terminal. `v5-segun-lugar` abre el proyecto desde su terminal y
`v5-tarea`, la tarea; ahí `b` avisa que sus commits ya se ven. `v5-hints` tiene
un hint para cada proyecto y otro para su línea de Git. `v5-limpio` dice «No hay
cambios sin commitear» y `b` avisa que no hay rama remota. `v5-sin-git` muestra
el error y no traba la app.

### V6 De un cambio al siguiente
```sh
python3 -I - $P <<'PY'
import re,sys
p=sys.argv[1]
t=open(p+"/caja.rs").read(); t=t.replace("self.total + 1","self.total + 2"); open(p+"/caja.rs","w").write(t)
t=open(p+"/lista.ts").read(); i=t.rindex("this.guardar(id)"); t=t[:i]+"this.guardar(id, true)"+t[i+16:]; open(p+"/lista.ts","w").write(t)
PY
aviso >/dev/null; $H cli key cmd+alt+v; sleep 1; $H cli key "left left left left left left"; sleep 0.6; foto v6-primero
$H cli key n; foto v6-segundo; $H cli key "n"; $H cli key n; foto v6-otro-archivo 1; $H cli key p; foto v6-vuelve-al-ultimo 1
for i in 1 2 3 4 5 6 7 8; do $H cli key n; sleep 0.3; done; aviso; foto v6-final
for i in $(seq 1 10); do $H cli key p; sleep 0.3; done; aviso; foto v6-inicio
```
PASS: `v6-primero` está en `caja.rs`, en su primer cambio; `v6-segundo`, en el
segundo, con contexto arriba; `v6-otro-archivo` llega a `carpeta/x`;
`v6-vuelve-al-ultimo`, al tercer cambio de `caja.rs`; al final avisa «No hay más
cambios» en el último de `notas.txt` y al volver «No hay cambios antes» en el
primero de `caja.rs`.

### V7 Función real y palabras cambiadas
```sh
foto v7-rust; $H cli key "right right right"; foto v7-ts 1
mkdir -p $D/cfg/git; echo '*.rs diff=python' > $D/cfg/git/attributes; $H cli key escape; $H cli key cmd+alt+v; foto v7-regla-propia 1; tail -1 "$CFG/diff-attributes"
rm $D/cfg/git/attributes; $H cli key escape
python3 -I - $P <<'PY'
import sys
p=sys.argv[1]
t=open(p+"/notas.txt").read().split("\n")
t[4]="nota cinco, con un cambio"; t[9:11]=["nota 10 corregida","una línea nueva en medio","nota 11 también corregida"]; t[19]="esto no se parece en nada"
t[29]="\tnota 30"; t[39]="nota 40 "+"palabra "*60+"final"
open(p+"/notas.txt","w").write("\n".join(t))
PY
commit $P "chore: base"; python3 -I - $P <<'PY'
import sys
p=sys.argv[1]
t=open(p+"/notas.txt").read()
t=t.replace("palabra final","palabra última").replace("nota 11 también","nota 11 además").replace("nota 45","日本 nota 45 🦀")
open(p+"/notas.txt","w").write(t)
PY
$H cli key cmd+alt+v; sleep 1; $H cli key b; sleep 1; $H cli key right; sleep 0.4; $H cli key right; foto v7-palabras 1; $H cli key "right"; $H cli key G; foto v7-palabras-fin
$H cli key b; foto v7-linea-larga 1; $H cli key escape
```
PASS: `v7-rust` dice `fn abrir`, `fn cerrar` o `fn contar` en cada fragmento, no
`impl Caja {`, y resalta solo el `2`; `v7-ts` dice `async quitar(id: string)` y
resalta `, true`; con un atributo propio manda el de la persona (la última línea
del archivo es la suya). En las de palabras se resalta solo lo que cambió, cada
línea con su pareja correcta, sin resaltar las que no se parecen, y en la línea
partida en varias filas, en la fila que corresponde.

### V8 Reposo
```sh
$H cli key cmd+alt+1; sleep 20; for i in 1 2 3; do $H metrics 6; done
$H cli key cmd+alt+v; sleep 20; for i in 1 2 3; do $H metrics 6; done; echo "git=$(git_vivos)"; $H cli key escape
```
PASS (mediana de cada grupo): `frames` 0, `cpu_pct` ≤ 0,5, `idle_wakeups_per_s`
≤ 2, `threads` ≤ 8, `zombies` 0 y `git=0`.

### V9 Repositorio grande y muchos cambios de vista
```sh
G=$FX/grande; nuevo $G; python3 -I - $G <<'PY'
import os,sys
for i in range(50000):
    d=f"{sys.argv[1]}/d{i%500}"; os.makedirs(d,exist_ok=True); open(f"{d}/f{i}.txt","w").write(f"{i}\n")
PY
commit $G "chore: inicio"; python3 -I -c "
import sys
for i in range(3000): open(f'$G/d{i%500}/f{i}.txt','a').write('x\n')"
$H cli open $G; foto v9-grande 2; M=0
for i in $(seq 1 30); do $H cli key cmd+alt+1; $H cli key cmd+alt+5; n=$(git_vivos); [ $n -gt $M ] && M=$n; done; echo "máximo de git a la vez: $M"
$H cli focus --pane $(pane_p grande); $H latency $(pane_p grande) 60
$H cli key cmd+alt+v; sleep 3; for i in $(seq 1 40); do $H cli key n; done; sleep 1; $H cli ping; foto v9-visor; $H cli key escape; sleep 3; $H metrics 6
```
PASS: `v9-grande` muestra `±999+`; nunca hay más de un git leyendo el estado a la
vez; la latencia p95 queda en su rango habitual (bloque C); el visor abre los
3.000 archivos, avanza y responde al `ping`; después, `frames` 0 y `zombies` 0.

### V10 Carpetas que desaparecen, sesión y cierre
Se borra la carpeta: si solo se mueve, el proyecto sigue a su terminal.
```sh
rm -rf $FX/dos; $H cli key cmd+alt+3; sleep 0.4; $H cli key cmd+alt+1; foto v10-sin-carpeta 1; aviso >/dev/null; $H cli key cmd+alt+2; $H cli key cmd+alt+v; sleep 0.4; aviso
$H cli key cmd+alt+1; $H cli key cmd+alt+v; sleep 0.5; $H cli key cmd+shift+w; $H cli key cmd+shift+w; foto v10-no-se-quita; aviso
$H stop; pgrep -fl "git.*$D" || echo "sin git colgados"
$H start --keep-session --open "" --config "$FK/config.toml"; foto v10-reinicio 2; grep -c review "$CFG/session.json"; $H stop
```
PASS: `v10-sin-carpeta` deja a `dos` sin segunda línea y abrir sus cambios avisa
que no se encuentra la carpeta; con el visor abierto `⌘⇧W` no quita el proyecto;
no quedan git colgados; tras reiniciar la barra lateral muestra el estado sin
hacer nada y el visor no se restaura (`0`).

## Bloque W: Paleta, archivos y editor (E7)

Prueba la paleta `⌘P`, la búsqueda de archivos `⌘O`, abrir en Neovim, Zed e
IntelliJ (también desde el visor, con `e`), la sección Editor de `⌘,` y la
instalación de Neovim y LazyVim. **Los editores, `brew`, `open` y la descarga de
LazyVim son simulados: nada de este bloque instala ni abre un programa real.**
Por eso la instancia arranca con otro `HOME`, donde están las apps falsas.

**Reglas:** las del §0. Cada caso empieza donde dejó el anterior y se pega en el
mismo zsh. Las capturas quedan en `test-results/`.

### W0 Preparación
Tres proyectos: `proj` (con archivos ignorados, tildes, espacios y una comilla),
`dos` (sin remoto) y `suelto` (sin Git). El `nvim` simulado anota en `nvim.log`
qué archivo abre y las órdenes que recibe por su socket; termina con `salir_nvim CARPETA`.
Auxiliares: `busca` abre un selector y escribe, `nuevas` muestra las líneas nuevas
de un registro y `aviso`, los avisos nuevos del log.

```sh
H=./scripts/hw-test.sh; D=/tmp/hw-test-$USER; FK=$PWD/test-results/input/w; CTL=$FK/ctl; CFG=$D/cfg/heavyweight; HM=$FK/home
npanes() { $H cli panes --json | python3 -I -c 'import json,sys; print(len(json.load(sys.stdin)["panes"]))'; }
pane_p() { $H cli panes --json | python3 -I -c 'import json,sys; print([p["pane"] for p in json.load(sys.stdin)["panes"] if p["workspace"]==sys.argv[1] and not p.get("task")][0])' "$1"; }
pane_t() { $H cli panes --json | python3 -I -c 'import json,sys; print([p["pane"] for p in json.load(sys.stdin)["panes"] if (p.get("task") or "")==sys.argv[1]][0])' "$1"; }
wt() { $H cli task list --json | python3 -I -c 'import json,sys; print([t["worktree"] for t in json.load(sys.stdin) if t["title"]==sys.argv[1]][0])' "$1"; }
L0=0; aviso() { local n=$(wc -l < "$CFG/heavyweight.log"); tail -n +$((L0+1)) "$CFG/heavyweight.log" | grep -o 'aviso: .*'; L0=$n; }
typeset -A VISTO; nuevas() { local n; touch $CTL/$1.log; n=$(wc -l < $CTL/$1.log); tail -n +$((${VISTO[$1]:-0}+1)) $CTL/$1.log; VISTO[$1]=$n; }
foto() { sleep ${2:-0.6}; $H snapshot $1 >/dev/null; }
busca() { $H cli key $1; sleep ${3:-0.5}; $H cli type "$2"; sleep 0.3; }
salir_nvim() { touch $CTL/salir-$1; sleep 1.5; }
editor() { sed -i '' "s/^program = .*/program = \"$1\"/" "$CFG/config.toml"; $H cli key cmd+shift+r; sleep 0.5; }

$H stop >/dev/null 2>&1; rm -rf "$FK"; mkdir -p "$CTL" "$HM/Applications/Zed.app/Contents/MacOS" "$HM/Applications/IntelliJ IDEA.app"
cat > "$FK/nvim" <<FIN
#!/usr/bin/python3 -I
import os,socket,sys
C="$CTL"; a=sys.argv[1:]
def log(t): open(C+"/nvim.log","a").write(t+"\n")
if not a: log("abre sin archivo"); print("NEOVIM SIMULADO",flush=True); sys.exit(0)
if a[0]=="--server":
    s=socket.socket(socket.AF_UNIX)
    try: s.connect(a[1])
    except OSError: log("sin servidor"); sys.exit(1)
    s.close(); log("orden "+a[3]); sys.exit(0)
d=os.path.basename(os.getcwd()); fin=C+"/salir-"+d; log("abre "+" ".join(a[2:])+" en "+d)
s=socket.socket(socket.AF_UNIX); s.bind(a[1]); s.listen(8); s.settimeout(0.3)
print("\033[2J\033[HNEOVIM SIMULADO "+a[-1],flush=True)
while not os.path.exists(fin):
    try: s.accept()[0].close()
    except socket.timeout: pass
os.remove(a[1]); os.remove(fin); log("sale "+d)
FIN
printf '#!/bin/sh\necho "$@" >> %s/brew.log; echo "brew simulado: $@"\nmv %s/nvim.guardado %s/nvim 2>/dev/null; true\n' "$CTL" "$CTL" "$FK" > "$FK/brew"
printf '#!/bin/sh\nif [ "$1" = clone ]; then echo "$@" >> %s/clone.log; mkdir -p "$3/.git"; echo "{}" > "$3/lazyvim.json"; exit 0; fi\nexec /usr/bin/git "$@"\n' "$CTL" > "$FK/git"
printf '#!/bin/sh\nfor x in "$@"; do printf "[%%s]" "$x"; done >> %s/open.log; echo >> %s/open.log\n' "$CTL" "$CTL" > "$FK/open"
printf '#!/bin/sh\nfor x in "$@"; do printf "[%%s]" "$x"; done >> %s/zed.log; echo >> %s/zed.log\n[ ! -e %s/falla ]\n' "$CTL" "$CTL" "$CTL" > "$HM/Applications/Zed.app/Contents/MacOS/cli"
printf '#!/bin/sh\nPATH=%s:/usr/bin:/bin:/usr/sbin:/sbin exec /bin/zsh -f "$@"\n' "$FK" > "$FK/zsh"
chmod +x "$FK"/{nvim,brew,git,open,zsh} "$HM/Applications/Zed.app/Contents/MacOS/cli"
printf 'notify_sound = false\nnotify_bounce = false\nconfirm_quit = false\nconfirm_close_working = false\ncheck_updates = false\nshell = "%s/zsh"\n\n[tasks]\nagent = "ninguno"\nworktrees_dir = "%s/wt"\n\n[editor]\nprogram = "neovim"\n' "$FK" "$D" > "$FK/config.toml"
FX=$D/fx; P=$FX/proj
prepara() {
  mkdir -p $FX/suelto $P/src/módulos $P/docs $P/ignorado; echo a > $FX/suelto/a.txt
  for x in proj dos; do git init -q -b main $FX/$x; git -C $FX/$x config user.name qa; git -C $FX/$x config user.email qa@example.invalid; done
  printf 'ignorado/\n*.log\n' > $P/.gitignore; echo a > $FX/dos/a.txt; echo s > $P/ignorado/secreto.txt; echo s > $P/secreto.log
  for f in src/principal.rs src/módulos/camión.rs "docs/con 'comilla y espacio.md" docs/viejo.md; do seq -f 'línea %g' 1 80 > "$P/$f"; done
  for x in proj dos; do git -C $FX/$x add -A; git -C $FX/$x commit -qm "chore: inicio"; done
  git init -q --bare $FX/origin.git; git -C $P remote add origin $FX/origin.git; git -C $P push -q -u origin main
  echo n > $P/nuevo-sin-versionar.md
}
HOME=$HM $H start --config "$FK/config.toml" --open ""; prepara
for x in proj dos suelto; do $H cli open $FX/$x; sleep 0.8; done
$H cli key cmd+alt+1; sleep 0.3; $H cli key cmd+shift+w; sleep 0.5; $H cli key cmd+alt+1; $H raise
PP=$(pane_p proj); $H cli task new --pane $PP --title "Arreglar el camión" --description "Prueba" >/dev/null
$H cli task new --pane $PP --title "Con worktree" --description "Prueba" --launch --worktree >/dev/null; sleep 3
$H cli focus --pane $PP; foto w0; aviso >/dev/null
```
(La app abre primero la carpeta desde donde se lanza; se quita para que `proj` sea
el proyecto 1.)

PASS: `w0` muestra los tres proyectos y `wt "Con worktree"` imprime una carpeta
que existe.

### W1 Paleta: encontrar y ejecutar
```sh
$H cli key cmd+p; foto w1-vacia; $H cli key "down down up up up"; foto w1-vuelta
$H cli key escape; busca cmd+p "terminal nueva"; foto w1-accion; n=$(npanes); $H cli key enter; sleep 0.8; echo "panes $n -> $(npanes)"
busca cmd+p "camion"; foto w1-tarea; $H cli key enter; foto w1-ficha
$H cli key cmd+p; foto w1-teclas-ficha; $H cli key escape; $H cli key cmd+l; $H cli key cmd+p; foto w1-teclas-lista; $H cli key escape
busca cmd+p "dos proyecto"; $H cli key enter; foto w1-proyecto
busca cmd+p "zzzz"; $H cli key enter; foto w1-nada; $H cli key cmd+p; foto w1-cerrada
busca cmd+p "atajos de teclado"; $H cli key enter; foto w1-atajos; $H cli key escape
printf '\n[keys]\n"cmd+p" = "none"\n"cmd+shift+p" = "palette"\n' >> "$CFG/config.toml"; $H cli key cmd+shift+r; sleep 0.5
$H cli key cmd+p; foto w1-sin-atajo; $H cli key cmd+shift+p; foto w1-otro-atajo; $H cli key escape
sed -i '' '/^\[keys\]/,$d' "$CFG/config.toml"; $H cli key cmd+shift+r; sleep 0.5
```
PASS: `w1-vacia` lista acciones con su atajo a la derecha; `w1-vuelta` queda en la
última fila, un proyecto; «terminal nueva» propone primero «Nueva terminal» y `↩`
suma un pane; «camion», sin tilde, encuentra la tarea y `↩` abre su ficha; en la
ficha y en la lista las primeras filas son las teclas de esa pantalla;
`w1-proyecto` está en `dos`; sin resultados `↩` no hace nada y `⌘P` cierra;
`w1-atajos` es el panel `⌘?`, con «Paleta de comandos…» y «Abrir archivo…». Con el
atajo cambiado, `⌘P` no abre nada y la paleta muestra `⌘⇧P` en su propia fila.

### W2 Archivos: qué lista y dónde busca
```sh
$H cli key cmd+alt+1; sleep 0.4; $H cli focus --pane $PP
$H cli key cmd+o; foto w2-vacia; $H cli type "secreto"; foto w2-ignorado; $H cli key cmd+a; $H cli type "sin versionar"; foto w2-nuevo
$H cli key cmd+a; $H cli type "modulos cam:42"; foto w2-linea; $H cli key escape
W=$(wt "Con worktree"); seq 1 30 > $W/solo-en-tarea.rs
$H cli focus --pane $(pane_t "Con worktree"); busca cmd+o "solo"; foto w2-tarea; $H cli key escape
$H cli key cmd+alt+1; $H cli focus --pane $PP; busca cmd+o "solo"; foto w2-no-en-proyecto
$H cli key cmd+p; foto w2-a-paleta; $H cli key cmd+o; foto w2-a-archivos; $H cli key cmd+o; foto w2-cerrado
$H cli key cmd+alt+3; $H cli key cmd+o; foto w2-sin-git; $H cli key enter; $H cli key escape; $H cli key cmd+alt+1
```
PASS: `w2-vacia` lista los 6 archivos (el nuevo también) y ninguno ignorado;
«secreto» no da resultados; `w2-linea` encuentra `camión.rs` con sus letras
resaltadas; `solo-en-tarea.rs` aparece solo dentro de la tarea; `⌘P` y `⌘O` se
reemplazan entre sí; `w2-sin-git` dice que la carpeta no está en un repositorio.

### W3 Neovim: abrir, reutilizar y salir
```sh
$H cli focus --pane $PP; n=$(npanes); busca cmd+o "camion:42"; $H cli key enter; sleep 2; foto w3-abierto; nuevas nvim; echo "panes $n -> $(npanes)"
$H cli focus --pane $PP; busca cmd+o "comilla:7"; $H cli key enter; sleep 1.5; foto w3-reutilizado; nuevas nvim; echo "panes $(npanes)"
$H cli key cmd+o; foto w3-recientes; $H cli key escape
$H cli focus --pane $(pane_t "Con worktree"); busca cmd+o "solo"; $H cli key enter; sleep 2; foto w3-en-tarea; nuevas nvim; echo "panes $(npanes)"
salir_nvim con-worktree; nuevas nvim; echo "panes $(npanes)"
pkill -9 -f "$FK/nvim --listen"; sleep 0.5; $H cli key cmd+alt+1; $H cli focus --pane $PP; busca cmd+o "principal"; $H cli key enter; sleep 3; nuevas nvim; salir_nvim proj; nuevas nvim
rm $P/docs/viejo.md; $H cli focus --pane $PP; aviso >/dev/null; busca cmd+o "viejo"; $H cli key enter; sleep 0.4; aviso
```
(`pkill` corta solo el `nvim` simulado que queda, el de `proj`.)

PASS: el primero dice `abre +42 -- …/camión.rs en proj` y suma un pane; el segundo
llega como `orden execute(['drop …comilla…', 'call cursor(7, 1)', …])`, sin otro
pane; `w3-recientes` empieza por esos dos; en la tarea se abre otro, en una tab de
la tarea; al salir de Neovim su tab se cierra; si Neovim murió sin salir, la
primera orden dice `sin servidor` y se abre uno nuevo; un archivo borrado avisa
«El archivo ya no existe».

### W4 Desde el visor, en la línea actual
```sh
rm -f $P/docs/viejo.md
python3 -I - $P <<'PY'
import sys
f=sys.argv[1]+"/src/principal.rs"; l=open(f).read().split("\n"); l[39]="línea 40 cambiada"; del l[9:12]; open(f,"w").write("\n".join(l))
PY
visor() { $H cli key cmd+alt+v; sleep 1; for i in 1 2 3 4 5 6; do $H cli key left; done; sleep 0.3; }
$H cli focus --pane $PP; aviso >/dev/null; visor; foto w4-borrado; $H cli key e; sleep 0.5; aviso; nuevas nvim
$H cli key "right right"; sleep 0.6; $H cli key "cmd+j f"; foto w4-hints; $H cli key "escape cmd+j"; $H cli key cmd+o; foto w4-archivos; $H cli key escape
foto w4-quitada; $H cli key e; sleep 2; foto w4-abierto; nuevas nvim
visor; $H cli key "right right"; sleep 0.6; $H cli key "n down"; foto w4-cambiada; $H cli key e; sleep 1; nuevas nvim; salir_nvim proj; nuevas nvim
```
PASS: con `docs/viejo.md` avisa «El archivo se borró en estos cambios» y no abre
nada; `w4-hints` tiene un hint en «Editor»; `⌘O` con el visor abierto busca en la
carpeta del visor; sobre la primera línea quitada, `e` abre `principal.rs` en la 10,
la siguiente que existe, y sobre `línea 40 cambiada`, en la 37; con Neovim, el visor
deja lugar a su tab.

### W5 Sección Editor y diagnóstico
```sh
abre_editor() { $H cli key 'cmd+,'; sleep 0.4; $H cli key cmd+down cmd+down cmd+down; sleep 0.4; }
cierra_editor() { $H cli key cmd+up cmd+up cmd+up escape; sleep 0.3; }
abre_editor; foto w5-listo-sin-config; cierra_editor
mkdir -p $D/cfg/nvim; echo 'set number' > $D/cfg/nvim/init.vim; abre_editor; foto w5-config-propia; cierra_editor; rm -r $D/cfg/nvim
mv $FK/nvim $CTL/nvim.guardado; abre_editor; foto w5-sin-neovim; cierra_editor
mv $FK/brew $CTL/brew.guardado; abre_editor; foto w5-sin-brew; cierra_editor; mv $CTL/brew.guardado $FK/brew
abre_editor; $H cli key space down down enter; sleep 0.4; grep -A1 '^\[editor\]' "$CFG/config.toml"; foto w5-zed
$H cli key space up enter; sleep 0.4; grep -A1 '^\[editor\]' "$CFG/config.toml"; foto w5-intellij
$H cli key space up enter; sleep 0.4; grep -A1 '^\[editor\]' "$CFG/config.toml"; cierra_editor
```
PASS: el estado dice «Listo, sin configuración» (con el comando de LazyVim y su
botón), «Listo, con tu configuración» (sin botón), «Neovim no está instalado» (con
el comando y su botón) y, sin Homebrew, que falta Homebrew (sin botón); Zed e
IntelliJ muestran la ruta de su app dentro de `test-results`; el archivo guarda
`zed`, `intellij` y `neovim` sin tocar el resto.

### W6 Instalar Neovim y LazyVim
```sh
aviso >/dev/null; $H cli focus --pane $PP; busca cmd+o "principal"; $H cli key enter; sleep 0.8; aviso; foto w6-falta; ls $CTL/brew.log 2>&1
$H cli key down down enter; foto w6-confirma; ls $CTL/brew.log 2>&1; n=$(npanes); $H cli key enter; sleep 2; foto w6-instalando; nuevas brew; echo "panes $n -> $(npanes)"
$H cli key 'cmd+,'; sleep 0.5; foto w6-lazyvim; $H cli key down down enter; sleep 0.3; ls $CTL/clone.log 2>&1; $H cli key enter; sleep 2; foto w6-clonando; nuevas clone; nuevas nvim; ls -A $D/cfg/nvim
$H cli key 'cmd+,'; sleep 0.5; foto w6-listo; cierra_editor
```
PASS: sin Neovim, abrir un archivo no abre nada: avisa y lleva a la sección Editor;
una sola pulsación solo pide confirmar (`brew.log` y `clone.log` no existen); la
segunda corre el comando a la vista en una tab nueva; `brew.log` dice `install
neovim tree-sitter-cli ripgrep fd`; la de LazyVim clona el starter en la carpeta de
configuración, sin su `.git`, y abre Neovim; `w6-listo` dice «Listo, con LazyVim».

### W7 Zed e IntelliJ
```sh
$H cli focus --pane $PP; editor zed; aviso >/dev/null; n=$(npanes); busca cmd+o "camion:42"; $H cli key enter; sleep 1; nuevas zed; aviso; echo "panes $n -> $(npanes)"
visor; $H cli key "right right"; sleep 0.6; $H cli key e; sleep 1; nuevas zed; foto w7-visor-sigue; $H cli key escape
touch $CTL/falla; busca cmd+o "principal"; $H cli key enter; sleep 1; aviso; rm $CTL/falla; nuevas zed
editor intellij; busca cmd+o "comilla:7"; $H cli key enter; sleep 1; nuevas open; aviso; busca cmd+o "principal"; $H cli key enter; sleep 1; nuevas open; echo "panes $(npanes)"; nuevas nvim; editor neovim
```
PASS: Zed recibe `[…/proj][…/camión.rs:42]` e IntelliJ,
`[-na][…/IntelliJ IDEA.app][--args][…/proj][--line][7][…comilla…]`, sin `--line`
cuando no hay línea; no se abre ningún pane ni Neovim; el visor sigue abierto; si
Zed falla, avisa «No se pudo abrir Zed».

### W8 Cien mil archivos
```sh
G=$FX/grande; git init -q -b main $G; echo x > $G/real.txt; git -C $G add real.txt; B=$(git -C $G hash-object real.txt)
python3 -I -c "
for i in range(100000): print('100644 $B 0\tpaquete%d/módulo_%d/componente_%d.rs'%(i%200,i%977,i))" | git -C $G update-index --index-info
$H cli open $G; sleep 3; $H cli stats --reset >/dev/null; $H cli key cmd+o; sleep 1.5; $H cli stats | grep picker_us_max; foto w8-vacia; $H cli stats --reset >/dev/null
for c in c o m p o n e n t e _ 9 9 ' ' m o d; do $H cli type "$c"; done; for i in 1 2 3 4 5 6; do $H cli key backspace; done; $H cli stats | grep -E 'picker_us_max|"build_us_max'; foto w8-resultados
$H cli key escape; for i in $(seq 1 20); do $H cli key cmd+o; $H cli key cmd+o; done; sleep 1; pgrep -P $($H status | grep -o '[0-9]\+' | head -1) git | wc -l; $H cli ping
```
PASS: preparar la lista tarda ≤ 30 ms (`picker_us_max` del primero) y cada tecla
≤ 16 ms, un cuadro a 60 Hz; `w8-vacia` dice «200 de 100001 archivos»; abrir y
cerrar seguido no deja procesos de git.

### W9 Reposo
Con `proj` a la vista y sin otra ventana abriéndose: las mediciones van a solas.
```sh
$H cli key cmd+alt+1; $H raise; for t in cmd+p cmd+o 'cmd+,'; do $H cli key $t; sleep 20; echo "$t"; for i in 1 2 3; do $H metrics 6; done; $H cli key escape; done
```
PASS (mediana de cada grupo): `frames` 0, `cpu_pct` ≤ 0,5, `idle_wakeups_per_s`
≤ 2, `threads` ≤ 8 y `zombies` 0.

### W10 Sesión y cierre
```sh
$H cli focus --pane $PP; busca cmd+o "principal"; $H cli key enter; sleep 2; nuevas nvim; $H cli key cmd+p
I=$($H status | grep -o '[0-9]\+' | head -1); $H stop; sleep 1; pgrep -fl "$FK/nvim|git.*$D" || echo "nada colgado"; rm -f ${TMPDIR%/}/hw-nvim-$I-*(N)
HOME=$HM $H start --keep-session --open "" --config "$FK/config.toml"; foto w10-reinicio 2; $H cli key cmd+o; foto w10-archivos; $H cli key escape; $H stop
```
PASS: al cerrar con Neovim y la paleta abiertos no queda nada colgado; al volver, la
paleta no se restaura y la tab de Neovim vuelve como una terminal normal. Los
sockets que deja un Neovim cortado llevan el PID de la instancia de prueba: se
borran solo esos, porque los demás pueden ser de tu Heavyweight.

## Bloque X: Árbol y búsqueda en el código (E7)

Prueba el árbol de archivos `⌘⇧O` y la búsqueda en el código `⌘⇧F`. Neovim es
simulado: anota qué archivo y qué línea le piden, y termina con `$CTL/salir`.
`git` y `rg` son los reales, detrás de un envoltorio que anota cada lectura de una
carpeta (`lee …`), cada búsqueda y el PID de cada `rg`; con `$CTL/lento`, `rg` se
queda 30 s sin responder.

**Reglas:** las del §0. Necesita `rg` instalado. Cada caso empieza donde dejó el
anterior y se pega en el mismo zsh. Las capturas quedan en `test-results/`.

### X0 Preparación
Dos proyectos: `proj` (con archivos ignorados, tildes, una comilla, un enlace a una
carpeta, una carpeta vacía y dos archivos con cambios) y `suelto` (sin Git). La tarea
«Con worktree» tiene un archivo commiteado en su rama y otro sin commitear.
Auxiliares: `teclas` pulsa una por una, `escribe` reemplaza el texto del campo,
`nuevas` muestra las líneas nuevas de un registro y `rg_vivos` cuenta los `rg` que
siguen corriendo.

```sh
H=./scripts/hw-test.sh; D=/tmp/hw-test-$USER; FK=$PWD/test-results/input/x; CTL=$FK/ctl; CFG=$D/cfg/heavyweight; HM=$FK/home; RG=$(command -v rg); GR=$(command -v git)
npanes() { $H cli panes --json | python3 -I -c 'import json,sys; print(len(json.load(sys.stdin)["panes"]))'; }
pane_p() { $H cli panes --json | python3 -I -c 'import json,sys; print([p["pane"] for p in json.load(sys.stdin)["panes"] if p["workspace"]==sys.argv[1] and not p.get("task")][0])' "$1"; }
pane_t() { $H cli panes --json | python3 -I -c 'import json,sys; print([p["pane"] for p in json.load(sys.stdin)["panes"] if (p.get("task") or "")==sys.argv[1]][0])' "$1"; }
wt() { $H cli task list --json | python3 -I -c 'import json,sys; print([t["worktree"] for t in json.load(sys.stdin) if t["title"]==sys.argv[1]][0])' "$1"; }
L0=0; aviso() { local n=$(wc -l < "$CFG/heavyweight.log"); tail -n +$((L0+1)) "$CFG/heavyweight.log" | grep -o 'aviso: .*'; L0=$n; }
typeset -A VISTO; nuevas() { local n; touch $CTL/$1.log; n=$(wc -l < $CTL/$1.log); tail -n +$((${VISTO[$1]:-0}+1)) $CTL/$1.log; VISTO[$1]=$n; }
foto() { sleep ${2:-0.6}; $H snapshot $1 >/dev/null; }
teclas() { local k; for k in "$@"; do $H cli key $k; done; sleep 0.4; }
escribe() { $H cli key cmd+a; $H cli type "$1"; sleep ${2:-0.8}; }
rg_vivos() { awk '{print $2}' $CTL/rg.log | while read p; do ps -o pid= -p $p; done | wc -l | tr -d ' '; }
maximo() { $H cli stats | grep -E "$1|\"build_us_max" | tr -d '\n'; echo; }

$H stop >/dev/null 2>&1; rm -rf "$FK"; mkdir -p "$CTL" "$HM"; touch $CTL/rg.log
printf '#!/bin/sh\necho "abre $@" >> %s/nvim.log\necho "NEOVIM SIMULADO $@"; rm -f %s/salir; until [ -e %s/salir ]; do sleep 0.3; done\n' "$CTL" "$CTL" "$CTL" > "$FK/nvim"
printf '#!/bin/sh\nfor x in "$@"; do [ "$x" = check-ignore ] && echo "lee ${PWD##*/fx/}" >> %s/git.log; [ "$x" = grep ] && echo "busca" >> %s/git.log; done\nexec %s "$@"\n' "$CTL" "$CTL" "$GR" > "$FK/git"
printf '#!/bin/sh\necho "inicio $$" >> %s/rg.log\n[ -e %s/lento ] && exec sleep 30\nexec %s "$@"\n' "$CTL" "$CTL" "$RG" > "$FK/rg"
printf '#!/bin/sh\nPATH=%s:/usr/bin:/bin:/usr/sbin:/sbin exec /bin/zsh -f "$@"\n' "$FK" > "$FK/zsh"
chmod +x "$FK"/{nvim,git,rg,zsh}
printf 'notify_sound = false\nnotify_bounce = false\nconfirm_quit = false\nconfirm_close_working = false\ncheck_updates = false\nshell = "%s/zsh"\n\n[tasks]\nagent = "ninguno"\nworktrees_dir = "%s/wt"\n\n[editor]\nprogram = "neovim"\n' "$FK" "$D" > "$FK/config.toml"
FX=$D/fx; P=$FX/proj
prepara() {
  mkdir -p $FX/suelto/dentro $P/src/módulos/profundo $P/docs $P/ignorado $P/cerrada $P/.github; echo aguja > $FX/suelto/dentro/a.txt
  git init -q -b main $P; git -C $P config user.name qa; git -C $P config user.email qa@example.invalid
  printf 'ignorado/\n*.log\n' > $P/.gitignore; echo aguja > $P/ignorado/secreto.txt; echo aguja > $P/secreto.log; echo 'on: aguja' > $P/.github/ci.yml; echo c > $P/cerrada/c.txt
  for f in src/principal.rs src/módulos/camión.rs src/módulos/profundo/hoja.rs "docs/con 'comilla y espacio.md"; do seq -f 'línea %g' 1 80 > "$P/$f"; done
  sed -i '' '42s/.*/	let Aguja = "año"; \/\/ aguja/' "$P/src/módulos/camión.rs"; sed -i '' '7s/.*/una agujas y una aguja/' "$P/docs/con 'comilla y espacio.md"
  ln -s src $P/enlace; git -C $P add -A; git -C $P commit -qm "chore: inicio"
  git init -q --bare $FX/origin.git; git -C $P remote add origin $FX/origin.git; git -C $P push -q -u origin main
  echo otra >> $P/src/módulos/profundo/hoja.rs; echo 'aguja nueva' > $P/nuevo.md; mkdir $P/vacia
}
HOME=$HM $H start --config "$FK/config.toml" --open ""; prepara
for x in proj suelto; do $H cli open $FX/$x; sleep 0.8; done
$H cli key cmd+alt+1; sleep 0.3; $H cli key cmd+shift+w; sleep 0.5; $H cli key cmd+alt+1; $H raise
PP=$(pane_p proj); $H cli task new --pane $PP --title "Con worktree" --description "Prueba" --launch --worktree >/dev/null; sleep 3; W=$(wt "Con worktree")
[ -d "$W/src" ] && { echo 'aguja de la rama' > $W/src/de-la-rama.rs; git -C $W add -A; git -C $W commit -qm "feat: rama"; echo 'aguja suelta' > $W/sin-commitear.rs; } || echo "SIN WORKTREE: no seguir"
$H cli focus --pane $PP; foto x0; aviso >/dev/null; nuevas git >/dev/null
```
PASS: `x0` muestra los dos proyectos y no sale «SIN WORKTREE».

### X1 Árbol: abrir, recorrer y qué se lee
```sh
$H cli key cmd+shift+o; foto x1-raiz; nuevas git
teclas down down down down right; nuevas git; teclas right right; nuevas git; teclas right; foto x1-adentro; teclas right; nuevas git
teclas end up up right; foto x1-vacia; nuevas git; teclas left left; foto x1-cerrada; $H cli stats | grep tree_us_max
```
PASS: `x1-raiz` tiene, en orden, `.github`, `cerrada`, `docs`, `enlace →`, `src`,
`vacia`, `.gitignore` y `nuevo.md`; no aparecen `ignorado` ni `secreto.log`; abrirlo
solo dice `lee proj` y cada carpeta se anota al abrirla (`proj/src`,
`proj/src/módulos`, `proj/src/módulos/profundo`), nunca `cerrada` ni `docs`;
`nuevo.md` lleva `N`, `hoja.rs` lleva `M` y las carpetas que lo contienen, un punto;
`x1-vacia` dice «Vacía»; `←` cierra la carpeta y no hace nada más en la raíz.

### X2 Un agente termina, carpetas raras y enlaces
```sh
mkdir $P/creada; rmdir $P/vacia; chmod 000 $P/cerrada; echo x >> $P/src/principal.rs; nuevas git >/dev/null
$H cli report --pane $PP --state working --agent claude; sleep 0.5; $H cli report --pane $PP --state idle --agent claude; sleep 1; nuevas git; foto x2-turno
teclas home down right; foto x2-sin-permiso; chmod 755 $P/cerrada; $H cli key r; foto x2-releida
aviso >/dev/null; teclas left down down down enter; aviso; $H cli key cmd+alt+2; $H cli key cmd+shift+o; teclas right; foto x2-sin-git; $H cli key escape
```
PASS: al terminar el agente se releen solo las carpetas abiertas; `x2-turno` muestra
`creada`, ya no `vacia`, y `principal.rs` con `M`; `x2-sin-permiso` dice «No se pudo
leer la carpeta» y, tras `r`, muestra `c.txt`; el enlace avisa «Es un enlace a otra
carpeta»; `suelto` se recorre sin marcas.

### X3 Memoria, tarea y volver
```sh
$H cli focus --pane $PP; $H cli key cmd+shift+o; foto x3-recordado 1; $H cli focus --pane $(pane_t "Con worktree"); $H cli key cmd+shift+o; foto x3-tarea 1
$H cli key cmd+left; foto x3-atras1; $H cli key cmd+left; foto x3-atras2 1; teclas cmd+right cmd+right; foto x3-adelante 1
$H cli key cmd+shift+v; foto x3-cambios 1; $H cli key cmd+shift+o; foto x3-otra-vez 1; $H cli key cmd+shift+o; foto x3-cerrado
```
PASS: `x3-recordado` conserva las carpetas abiertas; `x3-tarea` dice «2 archivos con
cambios», con `sin-commitear.rs` y un punto en `src` por el commit de la rama;
`⌘←` pasa por la terminal de la tarea y vuelve al árbol de `proj`, y `⌘→` recorre lo
mismo al revés; `⌘⇧V` abre los cambios de la misma tarea y `⌘⇧O` vuelve a su árbol;
otro `⌘⇧O` lo cierra.

### X4 Abrir un archivo, hints, paleta y `⌘?`
```sh
$H cli focus --pane $PP; $H cli key cmd+shift+o; sleep 0.6; nuevas nvim >/dev/null; $H cli key 'cmd+j f'; foto x4-hints; $H cli key 'escape cmd+j'
$H cli key cmd+p; foto x4-paleta; $H cli key escape; $H cli key 'cmd+shift+/'; foto x4-atajos; $H cli key escape
n=$(npanes); teclas end enter; sleep 1; nuevas nvim; echo "panes $n -> $(npanes)"; $H cli key cmd+left; foto x4-vuelta 1; $H cli key cmd+o; foto x4-recientes; teclas escape escape
```
PASS: cada fila del árbol tiene su hint; la paleta empieza por las teclas del árbol;
`⌘?` lista «Árbol de archivos» y «Buscar en el código…»; Neovim abre `nuevo.md` en
una tab nueva; `⌘←` vuelve al árbol y `⌘O` lo muestra entre los recientes.

### X5 Búsqueda: resultados, opciones y errores
```sh
$H cli focus --pane $PP; $H cli key cmd+shift+f; foto x5-vacia; escribe aguja; foto x5-aguja; $H cli key cmd+alt+w; foto x5-palabra 1; $H cli key cmd+alt+w
escribe Aguja; foto x5-mayuscula; escribe 'a.o"'; foto x5-literal; $H cli key cmd+alt+r; foto x5-regex 1; escribe '(mal'; foto x5-invalida; $H cli key cmd+alt+r; escribe zzzz; foto x5-nada
python3 -I -c "
p='$P'; open(p+'/largo.js','w').write('w'*200+' aguja '+'v'*3000+'\n'); open(p+'/binario.bin','wb').write(b'\0\1aguja\n'); open(p+'/colores.txt','w').write('\x1b[31mrojo\x1b[0m aguja\r\n')"
escribe aguja; foto x5-raros; $H cli key 'cmd+j f'; foto x5-hints; $H cli key 'escape cmd+j'; $H cli key cmd+p; foto x5-paleta; $H cli key escape
```
PASS: `x5-aguja` da 4 resultados en 4 archivos (`ci.yml`, el de la comilla, `nuevo.md`
y `camión.rs` en la 42) con las coincidencias resaltadas, y nada ignorado; con `W`
deja de resaltar «agujas»; «Aguja» da solo `camión.rs`; `a.o"` da «Sin resultados» y,
como regex, `camión.rs`; `x5-invalida` explica el error; `x5-raros` suma `largo.js`,
recortado con la coincidencia a la vista, y `colores.txt` sin caracteres extraños,
pero no el binario; hay un hint por resultado y otros en `W` y `.*`.

### X6 Abrir en la línea y volver
```sh
touch $CTL/salir; sleep 1.5; nuevas nvim >/dev/null; teclas alt+down alt+down alt+down alt+down alt+down alt+down enter; sleep 1; nuevas nvim; $H cli key cmd+left; foto x6-vuelta 1
$H cli key cmd+shift+f; foto x6-seleccionado; $H cli type nueva; foto x6-reemplazado 1; teclas cmd+shift+f cmd+shift+f; foto x6-cerrada; $H cli key cmd+shift+f; foto x6-reabierta 1; $H cli key escape
$H cli focus --pane $(pane_t "Con worktree"); $H cli key cmd+shift+f; escribe aguja; foto x6-tarea; $H cli key escape; $H cli focus --pane $PP; $H cli key cmd+f; $H cli type proj; foto x6-terminal; $H cli key escape
```
PASS: Neovim recibe `+42 -- …/camión.rs`; `⌘←` vuelve con el mismo texto y ese
resultado elegido; `⌘⇧F` selecciona el texto y, con todo seleccionado, cierra; al
reabrir el texto sigue ahí; en la tarea aparecen `de-la-rama.rs` y
`sin-commitear.rs`; `⌘F` sigue buscando en la terminal.

### X7 Un solo proceso, y ninguno al cerrar
```sh
touch $CTL/lento; $H cli key cmd+shift+f; escribe ab 0.4; echo "una: $(rg_vivos)"; for c in c d e f g; do $H cli type $c; done; sleep 0.6; echo "tras cinco letras: $(rg_vivos)"; foto x7-buscando
teclas cmd+a backspace; echo "vacía: $(rg_vivos)"; $H cli type hola; sleep 0.5; echo "otra: $(rg_vivos)"; teclas escape; echo "cerrada: $(rg_vivos)"
$H cli key cmd+shift+f; sleep 0.5; echo "reabierta: $(rg_vivos)"; $H cli key cmd+alt+2; sleep 0.5; echo "otro proyecto: $(rg_vivos)"; rm $CTL/lento; $H metrics 3
```
PASS: `una: 1`, `tras cinco letras: 1`, `vacía: 0`, `otra: 1`, `cerrada: 0`,
`reabierta: 1`, `otro proyecto: 0`; `x7-buscando` dice «Buscando…»; `zombies` 0.

### X8 Sin `rg` y sin Git
```sh
$H cli key cmd+alt+1; $H cli focus --pane $PP; mv $FK/rg $CTL/rg.guardado; nuevas git >/dev/null; $H cli key cmd+shift+f; escribe aguja 1; nuevas git | grep -c busca; foto x8-git; $H cli key cmd+alt+r; escribe '(mal' 1; foto x8-git-invalida; $H cli key cmd+alt+r; teclas escape
mv $CTL/rg.guardado $FK/rg; nuevas rg >/dev/null; $H cli key cmd+alt+2; $H cli key cmd+shift+f; escribe aguja; foto x8-sin-git; nuevas rg; $H cli key cmd+o; foto x8-abrir; teclas escape escape
```
PASS: sin `rg` busca con `git grep` (al menos 1) y `x8-git` da lo mismo que
`x5-raros`; el error de la regex se explica; en `suelto`, la búsqueda y `⌘O` dicen
«Esta carpeta no está en un repositorio de Git» y no se lanza ningún `rg`.

### X9 Cuarenta y seis mil archivos
```sh
G=$FX/grande; git init -q -b main $G; python3 -I - $G <<'PY'
import os,sys
g=sys.argv[1]; os.makedirs(g+"/zona")
for i in range(6000): open(f"{g}/zona/componente_con_un_nombre_bastante_largo_{i}.rs","w").write(f"fn componente_{i}() {{}}\n")
for i in range(40000):
    d=f"{g}/paquete{i%400}"; os.makedirs(d,exist_ok=True); open(f"{d}/módulo_{i}.rs","w").write("".join(f"let valor_{j} = {i+j}; // línea de relleno\n" for j in range(40)))
PY
git -C $G config user.name qa; git -C $G config user.email qa@example.invalid; git -C $G add -A; git -C $G commit -qm "chore: inicio"; for f in $G/paquete*/*.rs; do echo x >> $f; done
$H cli open $G; sleep 3; $H cli stats --reset >/dev/null; $H cli key cmd+shift+o; sleep 3; maximo tree_us_max; foto x9-raiz; teclas end right; sleep 1; maximo tree_us_max; foto x9-arbol; teclas end; foto x9-final
$H cli stats --reset >/dev/null; $H cli key cmd+shift+f; teclas cmd+a; for c in v a l o r _ 3; do $H cli type $c; done; sleep 1.5; maximo search_us_max; foto x9-valor; escribe l 1; maximo search_us_max; echo "vivos: $(rg_vivos)"; foto x9-letra
$H cli stats --reset >/dev/null; for i in $(seq 1 60); do $H cli key pagedown; done; maximo search_us_max; $H cli ping
```
PASS: `tree_us_max` y `search_us_max` ≤ 16 ms, un cuadro a 60 Hz; `x9-raiz` dice
«40000 archivos con cambios»; la carpeta `zona` termina en «Hay más de 5.000
elementos: se muestran los primeros»; las búsquedas dicen «hay más: afina la
búsqueda» y no dejan ningún `rg`; recorrer resultados no pasa de 16 ms por cuadro.

### X10 Reposo
Sin otra ventana abriéndose: las mediciones van a solas.
```sh
$H cli key cmd+alt+1; $H cli focus --pane $PP; $H raise; $H cli key cmd+shift+o; sleep 20; echo árbol; for i in 1 2 3; do $H metrics 6; done
$H cli key cmd+shift+f; escribe aguja; sleep 20; echo búsqueda; for i in 1 2 3; do $H metrics 6; done
```
PASS (mediana de cada grupo): `frames` 0, `cpu_pct` ≤ 0,5, `idle_wakeups_per_s`
≤ 2, `threads` ≤ 8 y `zombies` 0.

### X11 Sesión y cierre
```sh
touch $CTL/lento; escribe otra 0.5; echo "antes: $(rg_vivos)"; $H stop; sleep 0.5; echo "después: $(rg_vivos)"; rm $CTL/lento; pgrep -fl "git.*$D" || echo "sin git colgados"
grep -c '"screen"' "$CFG/session.json"; HOME=$HM $H start --keep-session --open "" --config "$FK/config.toml"; foto x11-reinicio 2; $H stop
```
PASS: `antes: 1` y `después: 0`; la pantalla no se guarda (`0`) y al volver se ve la
terminal.

## Pruebas manuales

Las hace una persona sobre la instancia de prueba (`$H start`); no las
ejecuta el subagente. Anotar el resultado en el reporte con el ID.

| ID | Prueba | PASS |
|---|---|---|
| M1 | Teclas muertas del teclado latinoamericano: `´` + `a`, `¨` + `u`, `~` + `n`, en zsh y dentro de Claude Code | Sale `á ü ñ`, sin caracteres de más |
| M2 | `option_as_alt = "none"`: `⌥2` y `⌥Q` escriben `@`; con `"left"`, `⌥B` en zsh retrocede una palabra | Igual a lo esperado en cada modo |
| M3 | IME japonés: escribir `nihongo` y convertir | El texto en composición se ve en el cursor y se inserta bien |
| M4 | Monitor externo sin Retina: mover la ventana entre pantallas | El texto se re-rasteriza nítido en cada pantalla, sin cortes |
| M5 | Suspender y reactivar el Mac con un agente trabajando | Los panes siguen vivos y la CPU vuelve a ~0 en reposo |
| M5b | Pantalla apagada con un agente escribiendo: `$H fake-agent --stream 30`, `$H footprint \| head -1`, luego `($H metrics 20 > /tmp/hw-test-$USER/m5b.json &); pmset displaysleepnow`, despertar a los ~25 s y leer `m5b.json`. Repetir el apagado 3 veces y volver a mirar el footprint | `frames` ≈ 0 mientras la pantalla estuvo apagada (antes de esta versión seguía dibujando a ~4 fps) y el footprint no crece más de 5 MB entre el primer y el tercer ciclo |
| M6 | Pantalla completa y salir de ella | Layout correcto, sin parpadeos ni frames continuos después |
| M7 | Arrastrar una selección por encima y por debajo del pane | El scrollback se desplaza, más rápido cuanto más lejos; al soltar, `$H metrics 5` da `frames == 0` |
| M8 | Reordenar proyectos arrastrándolos en el panel lateral y reiniciar | El orden se mantiene; `frames == 0` después de soltar |
| M9 | `⌘Q` con un agente trabajando | Aparece el diálogo; "Cancelar" deja todo igual |
| M11 | Barra de búsqueda (`⌘F`) con teclas muertas (`´` + `e`) y con el IME japonés (`nihongo`) | El texto en composición se ve dentro de la barra (no en el cursor de la terminal), la ventana de candidatos aparece junto a la barra y lo confirmado queda en la consulta |
| M12 | Con la barra abierta: clic en `.*`, rueda sobre la barra, clic en el pane, `⌘V` con texto de varias líneas | `.*` alterna regex y vuelve a buscar; la rueda desplaza el pane; el clic en el pane selecciona texto y la barra sigue abierta; `⌘V` pega en la barra solo la primera línea |
| M10 | `⌘click` en una URL y en un hipervínculo OSC 8 (`printf '\e]8;;https://example.com\e\\enlace\e]8;;\e\\\n'`); luego en uno a `file:///etc/hosts` | Los dos primeros abren el navegador; el de `file://` no abre nada y muestra el aviso "No se abren enlaces file" |
| M13 | Servicio de Finder "Abrir en Heavyweight" (con `Heavyweight.app` instalada tras `./scripts/bundle.sh --install`, actúa sobre la instancia real): clic derecho en una carpeta nueva, en la misma otra vez, en una subcarpeta de un repo abierto, y con la app cerrada (arranque en frío) | En todos los casos Heavyweight pasa al frente; la carpeta nueva crea proyecto, la repetida solo lo activa, la subcarpeta agrega un tab, y en frío abre la app y aplica la carpeta al aparecer la ventana |
| M14 | Proyecto sin terminales: cerrar el único pane de un proyecto (verlo en el panel expandido y en el minimizado con `⌘B`), pasar el mouse sobre `⌘T  nueva terminal` en la pantalla vacía y hacer clic | El proyecto se ve atenuado (avatar e iniciales más tenues, sin número de tabs ni punto) en ambos modos del panel; `⌘T  nueva terminal` resalta al pasar el mouse y al hacer clic abre una terminal en la raíz del proyecto |
| M15 | En la búsqueda en el código (`⌘⇧F`): teclas muertas (`´` + `e`), IME japonés (`nihongo`), clic en un resultado, en `W` y en `.*`, y la rueda; en el árbol (`⌘⇧O`), clic en una carpeta y en un archivo | El texto en composición se ve en el campo y busca al confirmarse; el clic abre el resultado o el archivo y abre o cierra la carpeta; la rueda desplaza la lista sin cambiar lo elegido |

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
| H | Soak: E10.1 / E10.2 | ~30 min / ~4 h |
| I | Escala | ~35 min |
| J | Tareas: lista, lanzar, PR, terminar, ciclos, detalle, worktree faltante, panel, sin worktree, historial, vista global, navegación y persistencia | ~45 min |
| K | Visor de cambios: reposo, contenido, navegación, visto, comentarios, envío, repo grande y recursos | ~25 min |
| L | Cierre de la tarea por el agente: `hw task pr`, `hw task done`, errores, cliente cortado y reposo | ~10 min |
| M | Estado del PR, aprobar y mergear: bloqueos, squash merge, rama tras merge, cola de merge, visor y reposo | ~10 min |
| N | Delegar tareas y subagentes: `hw task new/list/show/wait`, límite de agentes, errores, hooks de subagentes y reposo | ~10 min |
| O | Agentes reales y ficha de la tarea (E2): pantalla de confianza, sin worktree, `⌘←`/`⌘→`, reanudar, modal, preautorización, ficha, ruta en barra y repo grande | ~25 min |
| P | Modal de configuración (E3): preservación de `config.toml`, números y zoom, texto, listas, límite de agentes, colores, atajos, errores, reposo y letra grande | ~15 min |
| Q | Perfiles, agentes y conversaciones (E4): `--profile`, modal, `⌘,`, comando de cada agente, retomar desde la ficha, permisos, estados de pantalla, agentes reales y reposo | ~25 min |
| R | Backlog: captura, tipo, orden y refinar (E5): captura rápida, edición, tipo, filtro, orden, `tasks.json` anterior, refinador simulado y real, ficha larga y reposo | ~15 min |
| S | Puerta de `hw task done` (E6): comandos aprobados, cambios sin commit, 3 intentos, espera de 90 s, entrega en reposo/borrador, cancelación, cola, `hw task wait`, fila y ficha de la tarea, `t`, `s`, `g`, falta de comandos aprobados, aprobar desde `⌘,` → Proyectos, cierre limpio, reposo y arreglos de E6.15 (S24 a S28) | ~6 min hasta S20; S21 a S23 suman ~2 min y S24 a S28, ~2 min |
| T | Revisor de cada tarea (E6): copia desechable, vuelta automática de comentarios importantes, espera de `hw task wait`, cortes por commits/mensaje/`u`/cierre/Dock/crash, pane cerrado con comentarios esperando, visor y hints, mismo modelo o perfil faltante, sin comandos aprobados, desactualizada, reposo, arreglos de E6.17 (T26 a T31), revisores reales y límite de 15 min | ~14 min; T25 suma 15 min |
| U | CI del PR (E6): checks en la ficha, espera sin timers, vuelta del fallo al agente, tres intentos, envío a mano, cancelados, mensaje sin enviar, agente cerrado o sin hooks, `gh` sin eventos, cierre y crash, proyecto sin CI, reposo y «Lo que le falta» | ~5 min |
| V | Git a la vista y cambios del proyecto (E7): rama y contadores en la barra lateral, fila y ficha, PR y checks, visor sin tarea, `b`, saltos con `n`/`p`, función real, palabras resaltadas, reposo, repo de 50.000 archivos y carpetas que desaparecen | ~7 min |
| W | Paleta, archivos y editor (E7): `⌘P`, `⌘O`, Neovim, Zed e IntelliJ simulados, `e` en el visor, sección Editor, instalación con confirmación, repo de 100.000 archivos, reposo y cierre | ~6 min |
| X | Árbol y búsqueda en el código (E7): carpetas leídas al abrirlas, marcas, enlaces, sin permiso, memoria, `⌘←`/`⌘→`, hints y paleta, resultados y errores, abrir en la línea, un solo proceso, `git grep` sin `rg`, sin Git, repo de 46.000 archivos, reposo y cierre | ~4 min |
| — | Pruebas manuales | ~20 min |

Se pueden lanzar por bloques: "ejecuta los bloques A y B de docs/TEST_PLAN.md".
Con la misma instancia aislada, los bloques se ejecutan uno detrás de otro, nunca
en paralelo.

Para correr varios a la vez, cada uno necesita su propia instancia: otra
`HEAVYWEIGHT_TEST_DIR` y otra `HEAVYWEIGHT_RESULTS`, y cambiar en sus comandos las
rutas fijas `/tmp/hw-test-$USER`, `/tmp/hw-test-fake-$USER` y `test-results/`. Si
no, un bloque borra lo del otro. Sirve para los que comprueban comportamiento (J a
N y R a X). Los que miden (A, C, D y las pruebas de reposo) van solos: al traer
otra ventana al frente, la app redibuja una vez y la medición ya no da 0 frames.

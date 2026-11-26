# Vord

Terminal nativa para macOS, escrita en Rust, para programar con agentes de IA
(Claude Code, Antigravity CLI, Codex, OpenCode…). La idea es la de herdr, pero como
**app propia con ventana nativa**:

- `⌘T`, `⌘W`, `⌘D` y el resto de los atajos llegan siempre, porque no corre
  dentro de otra terminal.
- Hay un solo parser y un solo render por terminal, en GPU (Metal).

```
 ● ● ●  ▤   [1 finanzas ●] [2 Claude ●] [+]            ~/Proyectos/finanzas
╭───────────────╮ ╭──────────────────────────╮ ╭─────────────────────╮
│ PROYECTOS   + │ │                          │ │                     │
│ [FI] finanzas │ │        terminal          │ │      terminal       │
│ [PO] pomodoro │ │                          │ │                     │
│───────────────│ │                          │ ╰─────────────────────╯
│ AGENTES     2 │ │                          │ ╭─────────────────────╮
│ ● Claude  · 1 │ │                          │ │      terminal       │
│   working · 2m│ │                          │ │                     │
╰───────────────╯ ╰──────────────────────────╯ ╰─────────────────────╯
```

Con `⌘B` el panel izquierdo se minimiza a un **rail de iconos**: un avatar con
las iniciales de cada proyecto y un punto con el estado de sus agentes, y un
ícono por agente (hover = tooltip, click = ir a su pane).

## Instalar

```sh
./scripts/bundle.sh --install     # compila y copia Vord.app a /Applications
```

Requisitos: macOS 14 o superior, `rustup` (el toolchain está fijado en
`rust-toolchain.toml` y rustup lo instala solo) y las Command Line Tools de
Xcode (no hace falta Xcode completo).

`--install` también enlaza el CLI en `~/.local/bin/vord`. Si ese directorio no
está en tu `PATH`, agrégalo o crea el enlace en otro lugar:

```sh
ln -s /Applications/Vord.app/Contents/MacOS/vord /usr/local/bin/vord
```

### Integración con Claude Code y Antigravity CLI (recomendada)

```sh
vord integration install claude      # agrega hooks a ~/.claude/settings.json (con backup)
vord integration uninstall claude    # los quita y deja intacto lo demás
vord integration install agy         # agrega hooks a ~/.gemini/config/hooks.json (con backup)
vord integration uninstall agy       # los quita y deja intacto lo demás
```

Con los hooks, el estado working, blocked o idle es exacto. Sin ellos, Vord
lee la pantalla del agente con reglas en `assets/manifests/*.toml`.

## Atajos

| Atajo | Acción |
|---|---|
| `⌘T` / `⌘W` | Nueva terminal (en el cwd del pane activo) / cerrar |
| `⌘⇧E`, doble clic en la pestaña | Renombrar el tab (`↩` confirma, `Esc` cancela) |
| `⌘D` / `⌘⇧D` | Dividir a la derecha / hacia abajo |
| `⌘⌥←↑→↓` | Mover el foco entre splits |
| `⌘1…9`, `⌘⇧[ ]`, `⌃Tab` | Ir a un tab |
| `⌘⌥1…9`, `⌘⇧↑↓` | Ir a un proyecto |
| `⌘B` | Expandir o minimizar el panel lateral |
| `⌘⇧A` | Saltar al siguiente agente que necesita atención |
| `⌘N` / `⌘⇧W` | Abrir proyecto / cerrar proyecto |
| `⌘↩` | Zoom del pane |
| `⌘K`, `⌘C`, `⌘V`, `⌘A` | Limpiar, copiar, pegar, seleccionar todo |
| `⌘=` `⌘-` `⌘0` | Tamaño de fuente |
| `⌘,` / `⌘⇧R` | Abrir / recargar la configuración |
| `⌘click` | Abrir URL (con `⌘` sobre un hipervínculo se ve su destino real) |

Todos los atajos se pueden cambiar en `[keys]` del config. El menú nativo se
genera desde ese keymap.

El nombre de un tab es, en este orden: el que le pongas, el título del chat que
emite el agente (OSC 0/2, sin spinners, sufijos del harness, rutas ni
comandos), el nombre del agente o la carpeta del pane.

Al arrastrar una selección por encima o por debajo del pane, el scrollback se
desplaza, más rápido cuanto más lejos del borde.

Los programas pueden mostrar hipervínculos (OSC 8) cuyo texto no coincide con
el destino. Con `⌘` sobre uno, un tooltip muestra el destino real, y `⌘click`
solo abre enlaces `http`, `https` y `mailto`: los `file://` o de otras apps no
se abren.

## Configuración

`~/.config/vord/config.toml` se crea la primera vez. Se recarga al volver a
la ventana o con `⌘⇧R`. Las opciones principales son estas:

- `font_family`, `font_size`, `line_height`: por defecto MesloLGS Nerd Font Mono 14, sin interlineado extra (misma proporción de celda que Ghostty).
- `option_as_alt = "none"`: deja Option libre para `@ [ ] { } \ | ~` en el
  teclado latinoamericano. Usa `"left"` para que la Option izquierda sea Meta.
- `scrollback = 5000`: cada 1000 líneas a 120 columnas ocupan unos 3 MB por terminal.
- `copy_on_select = true`: copia al portapapeles la selección hecha con el
  mouse al soltar el botón.
- `confirm_close_working = true`: si hay agentes trabajando, cerrar un pane
  (`⌘W`), un tab (la `×` de la pestaña) o un proyecto (`⌘⇧W`) pide repetir la acción.
- `confirm_quit = true`: al intentar salir (`⌘Q`, menú o botón de cierre), pide
  confirmación si hay agentes de IA abiertos o algún proceso ejecutándose en primer plano.
- `animations = true`, `notify_sound = true`, `notify_bounce = true`.

- `[agent_keys.<agente>]`: atajos que se traducen solo cuando el pane enfocado
  corre ese agente. Por defecto, en Claude, `ctrl+m` → `alt+p` (selector de
  modelo; Claude recibe Ctrl+M como Enter y no permite asignarlo).

Las combinaciones con ⌘ que no son atajos de Vord llegan al programa si éste
activó el protocolo de teclado kitty (Claude Code lo hace), así funcionan
bindings como `cmd+p` en `~/.claude/keybindings.json`.

Los manifests propios de agentes van en `~/.config/vord/agents/<agente>.toml`
y tienen prioridad sobre los incluidos.

## CLI e IPC

Dentro de cada pane están definidas `VORD_PANE_ID` y `VORD_SOCKET`.

```sh
vord agents                               # agentes y estado
vord panes                                # panes, cwd, agente
vord report --state blocked --agent mi-agente
vord new-tab --cwd ~/Proyectos/x --command claude
vord send --pane 12 "npm test"
vord rename-tab "API"                     # renombra el tab del pane actual (sin nombre: automático)
vord snapshot /tmp/vord.png            # depuración: PNG de la ventana
vord key "cmd+t cmd+d"                    # automatización: atajos (o, renombrando un tab, enter/escape/backspace)
vord type "API"                           # pruebas: escribe en el campo de texto abierto; sin campo no hace nada
vord stats [--reset]                      # contadores internos (frames, reactor, atlas, latencia de entrada)
```

Vord reconoce al agente aunque corra detrás de un wrapper (`node` con flags,
`env VAR=… claude` o un script): revisa todos los procesos del grupo en primer
plano. Si aun así no lo reconoce, se puede indicar por entorno:
`VORD_AGENT=claude mi-wrapper`.

El protocolo es JSON por líneas sobre un socket Unix (ver `crates/vord-core/src/ipc.rs`).

## Rendimiento (MacBook Air M4, Retina)

| Métrica | Resultado |
|---|---|
| CPU en reposo | 0,0 %, 0–0,2 wake-ups/s |
| Primer frame | ~85 ms (con la caché de shaders caliente) |
| Memoria (footprint) | ~58 MB con 1 terminal en reposo (33 MB son los 2 drawables Retina); ~1,1 MB por agente extra. Mientras dibuja de forma sostenida, el driver de Metal reserva ~49 MB que se liberan ~15 s después |
| Throughput | `cat` de 30 MB en ~0,25 s |
| Binario / .app | 1,6 MB / 1,8 MB |
| Hilos | 5 (principal, reactor y los del sistema), sin importar cuántas terminales haya |

`./scripts/bench.sh` repite estas mediciones sobre una instancia aislada.

## Limitaciones conocidas

- Banderas (🇨🇱) y emoji compuestos con ZWJ (👨‍👩‍👧) se ven como piezas separadas:
  `alacritty_terminal` no agrupa grafemas en una sola celda.

## Pruebas

- `AGENTS.md`: reglas para agentes de código (verificación, instalación y
  cómo no tocar el Vord que tengas abierto).
- `scripts/vord-test.sh`: arnés que lanza y controla una **instancia aislada**
  (config, sesión, socket y PID propios). Nunca toca el Vord que tengas
  abierto. Ver `./scripts/vord-test.sh help`.
- `scripts/fake_agent.py`: agente falso que imita la pantalla de Claude Code
  (working, blocked, idle) para probar la detección sin gastar cuota.
- `docs/TEST_PLAN.md`: plan de pruebas por bloques (A–I), centrado en eficiencia,
  con umbrales, y una lista de pruebas manuales.
- `.claude/agents/vord-tester.md`: subagente de Claude Code (Haiku) que
  ejecuta el plan. Desde Claude Code en este repo: *"usa el subagente
  vord-tester para ejecutar los bloques A y B de docs/TEST_PLAN.md"*.
  Escribe el reporte en `test-results/REPORT.md`. La arquitectura está en
[docs/ARCHITECTURE.md](docs/ARCHITECTURE.md).

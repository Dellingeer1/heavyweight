# GerTerm

Terminal nativa para macOS, escrita en Rust, para programar con agentes de IA
(Claude Code, Codex, OpenCode, Gemini…). La idea es la de herdr, pero como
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
./scripts/bundle.sh --install     # compila y copia GerTerm.app a ~/Applications
```

Requisitos: macOS 14 o superior, Rust estable (`rustup`) y las Command Line
Tools de Xcode (no hace falta Xcode completo).

Si vas a usar el CLI fuera de la app:

```sh
ln -s ~/Applications/GerTerm.app/Contents/MacOS/gerterm /usr/local/bin/gerterm
```

### Integración con Claude Code (recomendada)

```sh
gerterm integration install claude      # agrega hooks a ~/.claude/settings.json (con backup)
gerterm integration uninstall claude    # los quita y deja intacto lo demás
```

Con los hooks, el estado working, blocked o idle es exacto. Sin ellos, GerTerm
lee la pantalla del agente con reglas en `assets/manifests/*.toml`.

## Atajos

| Atajo | Acción |
|---|---|
| `⌘T` / `⌘W` | Nueva terminal (en el cwd del pane activo) / cerrar |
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
| `⌘click` | Abrir URL |

Todos los atajos se pueden cambiar en `[keys]` del config. El menú nativo se
genera desde ese keymap.

## Configuración

`~/.config/gerterm/config.toml` se crea la primera vez. Se recarga al volver a
la ventana o con `⌘⇧R`. Las opciones principales son estas:

- `font_family`, `font_size`, `line_height`: por defecto MesloLGS Nerd Font Mono 14, sin interlineado extra (misma proporción de celda que Ghostty).
- `option_as_alt = "none"`: deja Option libre para `@ [ ] { } \ | ~` en el
  teclado latinoamericano. Usa `"left"` para que la Option izquierda sea Meta.
- `scrollback = 5000`: cada 1000 líneas a 120 columnas ocupan unos 3 MB por terminal.
- `cursor_blink = false`, `animations = true`, `notify_sound = true`.

- `[agent_keys.<agente>]`: atajos que se traducen solo cuando el pane enfocado
  corre ese agente. Por defecto, en Claude, `ctrl+m` → `alt+p` (selector de
  modelo; Claude recibe Ctrl+M como Enter y no permite asignarlo).

Las combinaciones con ⌘ que no son atajos de GerTerm llegan al programa si éste
activó el protocolo de teclado kitty (Claude Code lo hace), así funcionan
bindings como `cmd+p` en `~/.claude/keybindings.json`.

Los manifests propios de agentes van en `~/.config/gerterm/agents/<agente>.toml`
y tienen prioridad sobre los incluidos.

## CLI e IPC

Dentro de cada pane están definidas `GERTERM_PANE_ID` y `GERTERM_SOCKET`.

```sh
gerterm agents                               # agentes y estado
gerterm panes                                # panes, cwd, agente
gerterm report --state blocked --agent mi-agente
gerterm new-tab --cwd ~/Proyectos/x --command claude
gerterm send --pane 12 "npm test"
gerterm snapshot /tmp/gerterm.png            # depuración: PNG de la ventana
gerterm stats                                # contadores internos (frames, reactor, atlas)
```

Para agentes envueltos en scripts que GerTerm no reconoce por el nombre del
proceso, se puede indicar el agente por entorno: `GERTERM_AGENT=claude mi-wrapper`.

El protocolo es JSON por líneas sobre un socket Unix (ver `crates/gt-core/src/ipc.rs`).

## Rendimiento (MacBook Air M4, Retina)

| Métrica | Resultado |
|---|---|
| CPU en reposo | 0,0 %, 0–0,2 wake-ups/s |
| Primer frame | ~85 ms (con la caché de shaders caliente) |
| Memoria (footprint) | ~58 MB con 1 terminal en reposo (33 MB son los 2 drawables Retina); ~1,1 MB por agente extra. Mientras dibuja de forma sostenida, el driver de Metal reserva ~49 MB que se liberan ~15 s después |
| Throughput | `cat` de 30 MB en ~0,25 s |
| Binario / .app | 1,6 MB / 1,7 MB |
| Hilos | 5 (principal, reactor y los del sistema), sin importar cuántas terminales haya |

`./scripts/bench.sh` repite estas mediciones sobre una instancia aislada.

## Limitaciones conocidas

- Banderas (🇨🇱) y emoji compuestos con ZWJ (👨‍👩‍👧) se ven como piezas separadas:
  `alacritty_terminal` no agrupa grafemas en una sola celda.

## Pruebas

- `scripts/gt-test.sh`: arnés que lanza y controla una **instancia aislada**
  (config, sesión, socket y PID propios). Nunca toca el GerTerm que tengas
  abierto. Ver `./scripts/gt-test.sh help`.
- `scripts/fake_agent.py`: agente falso que imita la pantalla de Claude Code
  (working, blocked, idle) para probar la detección sin gastar cuota.
- `docs/TEST_PLAN.md`: plan de pruebas por bloques (A–H), centrado en eficiencia,
  con umbrales.
- `.claude/agents/gerterm-tester.md`: subagente de Claude Code (Haiku) que
  ejecuta el plan. Desde Claude Code en este repo: *"usa el subagente
  gerterm-tester para ejecutar los bloques A y B de docs/TEST_PLAN.md"*.
  Escribe el reporte en `test-results/REPORT.md`. La arquitectura está en
[docs/ARCHITECTURE.md](docs/ARCHITECTURE.md).

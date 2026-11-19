# Arquitectura de GerTerm

## Principios

1. **Cero trabajo en reposo**: `ControlFlow::Wait`, sin render continuo y sin
   cursor parpadeante por defecto. Solo se dibuja cuando hay daño visible.
2. **Dos hilos propios**, sin importar cuántas terminales haya: el principal
   (AppKit, input, layout, Metal) y un reactor kqueue para toda la E/S.
3. **Sin capas intermedias**: Metal y Core Text directos (objc2), sin wgpu, egui
   ni tokio.
4. **Núcleo sin plataforma** (`gt-core`), que es la costura para un futuro daemon.

## Crates

| Crate | Responsabilidad | Depende de plataforma |
|---|---|---|
| `gt-core` | Modelo (proyecto → tab → árbol de splits), layout geométrico, config TOML, tema, persistencia atómica, protocolo IPC | No |
| `gt-term` | Reactor de E/S, PTYs y `Term` (alacritty_terminal), socket IPC, detección de agentes (libproc y manifests), paleta | POSIX/macOS |
| `gt-render` | Metal: capa, pipelines, buffers instanciados; Core Text: fuentes, fallback, atlas | macOS |
| `gt-ui` | App winit: escena (islas, sidebar/rail, tabs, panes), input, keymap, codificador de teclas, menú nativo, AppKit (portapapeles, Dock) | macOS |
| `gerterm` | Binario: app y CLI (`report`, `agents`, `hook`, `integration`…) | — |

## Flujo de datos

```
 teclado/mouse ─► gt-ui ──Command──► Reactor (kqueue) ──write──► PTY ─► shell/agente
                    ▲                    │
                    │     Outbox         │ read 64 KB ─► vte ─► Term (FairMutex)
                    └──── wakeup ◄───────┘   (+ sync DEC 2026, eventos de Term)
                    │
       RedrawRequested ─► build_scene (caché por pane) ─► Metal (3 draw calls/capa)
```

- **Wakeup coalescido**: el reactor llama al waker una sola vez hasta que la UI
  vacía el outbox, así una ráfaga de salida genera un solo redraw.
- **Equidad**: como máximo 1 MB por pane en cada vuelta del reactor.
- **Panes ocultos**: se parsean (hace falta para detectar agentes), pero no se
  renderizan. Los procesos de panes restaurados se lanzan recién cuando el pane
  se ve por primera vez.
- **Ventana ocluida o minimizada**: no se renderiza nada.

## Render

- `CAMetalLayer` con `maximumDrawableCount = 2`, `framebufferOnly` y vsync.
- Los shaders (`assets/shaders.metal`) van embebidos y se compilan al arrancar
  (~1 ms con la caché del sistema).
- Hay dos tipos de quads instanciados:
  - **Rect SDF** (48 B): fondos agrupados por tramo, islas redondeadas, bordes,
    cursor y arcos de caja (con recorte SDF).
  - **Glifo** (32 B): atlas R8 para texto y BGRA para emoji. El atlas crece en
    alto sin invalidar coordenadas.
- Los glifos se rasterizan con Core Text y con el suavizado nativo de macOS,
  usando un canal como cobertura.
- El dibujo de cajas y bloques (U+2500–U+259F) es procedural: no deja huecos
  aunque haya interlineado.
- Cada pane tiene su caché de instancias y solo se reconstruye cuando hay daño.

## Agentes

Prioridad de las señales:

1. **Autorreporte** por hooks o CLI (`gerterm report`, `gerterm hook …`).
2. **Proceso en primer plano**: `tcgetpgrp` y luego `proc_pidpath` y `KERN_PROCARGS2`.
   Se identifica por (pid, ejecutable) porque `zsh -c` hace `exec` del agente.
3. **Pantalla**: las últimas N líneas contra los regex del manifest. `blocked`
   tiene prioridad y es estricto; `working` lo marcan "esc to interrupt" y
   similares; si no coincide nada, es `idle`.

La evaluación se dispara como máximo cada 250 ms mientras hay salida, más una
vez al terminar la ráfaga. Un pane inactivo cuesta cero.

La UI agrega **listo sin ver**: un agente que pasa de working a idle en un pane
que no estás mirando queda en verde y suma al badge del Dock hasta que lo ves.

## Persistencia

`~/.config/gerterm/session.json` guarda proyectos, tabs, árbol de splits,
ratios, cwd real de cada shell (vía `proc_pidinfo`) y el estado del panel. Se
escribe de forma atómica (tmp + rename) con un debounce de 2 s.

## Camino al daemon

La UI no toca los PTY: envía `Command`s, recibe `ReactorEvent`s y lee el grid
con `PaneHandle.term`. Para separar en daemon:

1. `gerterm daemon` ejecuta `Reactor` y el modelo.
2. El socket IPC (ya existente) transporta los comandos y eventos, más los bytes
   crudos del PTY por pane.
3. La UI mantiene un `Term` espejo por pane alimentado con esos bytes, más un
   snapshot inicial al conectarse.

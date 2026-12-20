# AGENTS.md

Instrucciones para agentes que trabajan en **Heavyweight** (antes Vord), una
terminal nativa para macOS escrita en Rust cuyo objetivo principal es la
máxima eficiencia.

## Contexto

- Solo macOS. El toolchain está fijado en `rust-toolchain.toml` (Rust 1.100,
  edición 2024, con clippy y rustfmt).
- Si `cargo` no aparece en un shell no interactivo:
  `export PATH="$HOME/.cargo/bin:$PATH"`.
- El proyecto está en español: comentarios, textos de la interfaz,
  documentación y mensajes de commit.
- Crates: `hw-core` (modelo, layout, config, IPC; sin código de plataforma),
  `hw-term` (reactor kqueue, PTY, detección de agentes), `hw-render`
  (Metal y Core Text), `hw-ui` (app winit) y `heavyweight` (app y CLI;
  ejecutable `heavyweight`, con `hw` y `vord` como alias).
  Detalle en [docs/ARCHITECTURE.md](docs/ARCHITECTURE.md).
- `vendor/alacritty_terminal` es alacritty_terminal 0.26.0 con un solo cambio,
  documentado en `vendor/alacritty_terminal/VORD.md`.

## Antes de empezar

Revisar `git status`: puede haber cambios del usuario o de otro agente
trabajando en el mismo árbol. No revertir, formatear ni commitear cambios que
no hiciste. Si se cruzan con los tuyos, preguntar.

## Plan maestro

El rumbo del proyecto está en [docs/PLAN.md](docs/PLAN.md). Antes de
empezar, lee su línea «Siguiente», la hoja de ruta (§4) y la épica en curso.
Al terminar una pieza, márcala `[x]` en el mismo commit; si cambió una
decisión, anótala en los acuerdos (§6) con su fecha y su porqué. Un pedido que
no está en el plan se agrega como pieza de la épica en curso, o en las ideas
(§7), antes de hacerlo.

## La instancia del usuario es intocable

El usuario tiene su propio Heavyweight (o Vord, durante la transición)
abierto, a menudo con agentes trabajando dentro (quizá tú mismo).

- No matar, reiniciar ni enviar señales a los procesos `Heavyweight` o `Vord`
  del usuario.
- No ejecutar `hw`, `vord` ni `target/release/heavyweight` contra el socket:
  dentro de un pane, `VORD_SOCKET` y `VORD_PANE_ID` (o `HEAVYWEIGHT_*`) apuntan
  a la instancia real; el binario nuevo usa `VORD_*` si falta `HEAVYWEIGHT_*`, y
  `send`, `new-tab`, `rename-tab`, `focus` o `key` actuarían sobre ella.
  Para probar, usar siempre `./scripts/hw-test.sh` (instancia aislada en
  `/tmp/hw-test-$USER`; ver `./scripts/hw-test.sh help`). El arnés usa
  `target/release/heavyweight`: recompilarlo con `./scripts/hw-test.sh build`.
- No modificar `~/.config/vord` ni `~/.config/heavyweight` (config,
  `session.json`, socket). Leer sus logs sí está permitido. No arrancar la
  app con el `HOME` real: crearía `~/.config/heavyweight` con una copia de la
  sesión de ese momento.
- `hw integration install|uninstall` edita `~/.claude/settings.json` y
  `~/.gemini/config/hooks.json`. Probarlo solo con un `HOME` temporal:
  `HOME="$(mktemp -d)" target/release/heavyweight integration install claude`.
- Si una prueba usa el portapapeles, respaldarlo antes y restaurarlo al
  terminar (ver `docs/TEST_PLAN.md`, §0).

## Eficiencia

- Metas: 0 fps y CPU prácticamente nula en reposo, ningún timer mientras no
  haya actividad visible, memoria mínima por pane y fluidez con muchas
  terminales y agentes activos. Los umbrales y la línea base están en
  [docs/TEST_PLAN.md](docs/TEST_PLAN.md) (§2 y cada prueba); por ejemplo,
  reposo con 1 pane: 0 fps, CPU ≤ 0,5 % y ≤ 2 wake-ups/s.
- Mantener dos hilos propios (UI y reactor), sin importar cuántas terminales
  haya.
- No agregar dependencias pesadas (`tokio`, `wgpu`, `egui`, etc.). Cualquier
  dependencia nueva debe justificarse por su costo en tamaño, hilos y
  wake-ups.
- Si el cambio puede afectar la eficiencia, correr con el arnés los bloques
  del plan que correspondan, o pedírselo al subagente `hw-qa`:

  | Si tocas… | Bloque |
  |---|---|
  | timers, animaciones, cuándo se redibuja | A (reposo) |
  | memoria, scrollback, atlas de glifos | B |
  | reactor, render, latencia | C |
  | arranque, sesión, config | D |
  | detección de agentes | E |
  | IPC, ciclo de vida de procesos | F |
  | emulación o dibujo de la terminal | G |

## Verificar e instalar

Aplica cuando cambias `crates/`, `assets/` o `vendor/`. En este orden, y cada
paso debe pasar:

1. `cargo fmt --all --check` sin diferencias en lo que tocaste. Si el árbol ya
   tenía diferencias ajenas a tu cambio, no las corrijas dentro de él: avisa
   al usuario (un reformateo general va en su propio commit).
2. `cargo clippy --workspace --all-targets -- -D warnings`.
3. `cargo test --workspace`. Los tests de `hw-term` abren PTYs y sockets
   reales: dentro de un sandbox pueden fallar sin que sea un bug; en ese caso,
   correrlos fuera del sandbox antes de seguir.
4. Las pruebas del plan que correspondan (ver **Eficiencia**).
5. `./scripts/bundle.sh --install`: compila en release, reemplaza
   `/Applications/Heavyweight.app` y actualiza `~/.local/bin/hw` y
   `~/.local/bin/vord` (alias). No toca `/Applications/Vord.app`.
6. Avisar al usuario que ya puede reiniciar Heavyweight. No reiniciarlo tú.

No instalar si el usuario pidió no hacer cambios o no instalar, si falló algún
paso anterior, o si el árbol tiene cambios a medio hacer de otro agente: el
bundle los incluiría, así que hay que preguntar antes.

Quien solo prueba (el subagente `hw-qa` o quien siga
`docs/TEST_PLAN.md`) no instala ni hace commits: sigue las reglas del §0 del
plan y solo escribe en `test-results/`.

## Compatibilidad del IPC

Después de instalar, `~/.local/bin/hw` (y su alias `vord`) ya es la versión
nueva, pero la app del usuario sigue siendo la anterior hasta que la reinicie,
y los hooks de sus agentes (`hw hook`, `hw report`, `hw clear`) hablan con
ella. Durante la 1.1 también hay hooks que llaman al binario de Vord 1.0
(`Vord.app`) y hablan con Heavyweight por el mismo IPC.

- En `hw_core::ipc`, agregar campos con `#[serde(default)]`; no renombrar
  ni quitar variantes ni campos.
- Una petición nueva falla con "petición inválida" en la app anterior: los
  hooks no deben depender de peticiones nuevas.
- `Response` es `#[serde(untagged)]`: gana la primera variante que encaje, así
  que las más específicas van primero.

## Documentación

Actualizarla en el mismo cambio:

- Rumbo, épicas, piezas o acuerdos → `docs/PLAN.md`.
- Hilos, flujo de datos, render, detección de agentes o persistencia →
  `docs/ARCHITECTURE.md`.
- Opciones de config → `Config::TEMPLATE` en `crates/hw-core/src/config.rs`
  y la sección "Configuración" del README.
- Atajos, comandos del CLI o integraciones → README.
- Pruebas nuevas de eficiencia → `docs/TEST_PLAN.md`.
- Cambios en `vendor/` (evitarlos si hay otra forma) →
  `vendor/alacritty_terminal/VORD.md`.

## Git

- Commit y push solo cuando el usuario lo pida.
- Los commits van solo a nombre del usuario (identidad global de Git). Nunca
  agregar `Co-Authored-By` ni ninguna atribución a una IA en commits, PRs o
  tags.
- Mensaje: `Área: descripción` en español (`Render: …`, `IPC: …`, `Agentes:
  …`), con un cuerpo en viñetas que explique qué cambia y por qué.
- Un tema por commit; cada commit compila y pasa los tests por sí solo.
- Nunca leer, imprimir, copiar ni commitear tokens, contraseñas ni
  credenciales.

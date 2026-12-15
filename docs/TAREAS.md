# Tareas: proyectos con worktrees

Punto de partida: `7510332` (2026-12-13), versión 1.2.0.

Estado (2026-12-14): las fases 1–3 ya están commiteadas (commit `50d51b1`, 2026-12-14) y esta rama cierra sus pendientes. La fase 4 sigue pendiente. Lo que falta probar en la app real está en §8.

Este documento describe el diseño acordado para proyectos con tareas en git worktrees y lo que se implementó. Donde la implementación difiere del diseño, el texto lo indica con **Implementado:** o **Pendiente:**. Las teclas y textos de la app están en el README, sección «Tareas».

## Qué es y qué no es

Cada proyecto tiene una lista de tareas. Una tarea tiene título y descripción; al lanzarla recibe su propio git worktree con su rama, creado desde `origin/main`. Dentro de la tarea manda su terminal principal, con el agente por defecto (hoy Claude Code), con el que el usuario orquesta —el agente deriva a sus subagentes dentro de Claude Code—. El usuario puede abrir más tabs o terminales dentro de la tarea. La tarea termina con un PR.

La aplicación no modela etapas (desarrollo → QA → revisión): ese flujo vive dentro del agente de la terminal principal. El estado de la tarea sale de esa terminal.

El objetivo es mantener una aplicación rápida, ligera y centrada en la terminal, que escale sin acumular componentes.

Queda fuera de alcance (no-objetivos):

- Editor de código.
- Navegador integrado.
- Aplicación móvil.
- Integraciones externas (Slack, Linear, Jira).
- Orquestación propia con etapas.
- Vista kanban en la primera versión.
- Copia automática de archivos ignorados al worktree.

Reglas para crecer:

1. Cada pieza nueva es una vista sobre algo que ya existe (git, archivos, terminal), no un sistema propio.
2. Primero solo lectura; las acciones se agregan después y solo si se usan.
3. Sin costo cuando no se ve: lee al mostrarse y vigila solo mientras está visible (0 fps y CPU prácticamente nula en reposo).
4. El panel lateral se diseña para tener secciones (Proyectos, Archivos, Git, como las ventanas de herramientas de IntelliJ), pero al principio solo trae Proyectos.

## 1. Modelo

Hoy la jerarquía es proyecto → tab → splits (`Workspace` → `Tab` → `PaneTree`, en `crates/hw-core/src/model.rs` y `crates/hw-core/src/layout.rs`). Con tareas pasa a ser proyecto → tarea → tabs → splits. Dentro de cada tarea se reutiliza todo lo actual: tabs, splits, detección de agentes, reanudación de chats, modo navegación y render.

Campos de una tarea:

| Campo | Descripción |
|---|---|
| `id` | Identificador único dentro de la sesión |
| Título | Nombre corto visible en la lista |
| Descripción | Nota o prompt inicial (varias líneas) |
| Estado | Ciclo de vida de la tarea (ver §3) |
| Rama | Nombre de la rama git; vacía mientras está pendiente |
| Ruta del worktree | Carpeta del worktree; vacía mientras está pendiente |
| Base | Referencia de partida (`origin/main`) |
| Tabs y tab principal | Los mismos `Tab` actuales, con referencia a la tab principal |
| Agente y sesión del chat | Reutiliza `ResumeInfo` (`crates/hw-core/src/resume.rs`), que guarda el id de conversación de Claude reportado por hooks |
| PR | Número y URL del pull request, cuando exista |

**Tarea principal implícita.** Cada proyecto tiene una tarea principal que apunta a la carpeta original del repositorio, sin worktree. Ahí viven las terminales sueltas (correr la app, comandos de git) y ahí quedan las tabs actuales al migrar la sesión. No aparece como tarea en la lista: se abre como un acceso directo.

**Tareas pendientes sin costo.** Una tarea pendiente no crea worktree ni procesos: es solo una nota guardada. El worktree se crea recién al lanzarla o al entrar a trabajar en ella.

**Persistencia compatible.** Las tabs de la tarea principal siguen guardándose en `workspace.tabs` de `session.json` (`paths::session_file()`, con escritura atómica en `crates/hw-core/src/persist.rs`). Las tareas se guardan en un archivo separado: `~/.config/heavyweight/tasks.json` (`paths::tasks_file()`), con escritura atómica en `crates/hw-core/src/persist.rs`. Si no se puede leer, se renombra a `tasks.json.bad` y la app arranca sin tareas. Si una versión anterior de la app abre la sesión, ve las tabs normales en `session.json` y, al volver a guardarlo, no borra las tareas; si vivieran dentro de `session.json`, la versión vieja las eliminaría al reescribirlo.

**Worktrees faltantes al cargar.** Si al abrir la sesión la carpeta del worktree de una tarea ya no existe en disco, la tarea queda marcada en la lista como sin worktree, para relanzarla (crea un worktree nuevo) o descartarla, y se ejecuta `git worktree prune`.

**Implementado:** al abrir la lista (una vez por apertura o al cambiar a un proyecto en vista `List`, y también al arrancar en la lista; `TaskListState::refresh_missing_worktrees` y `sync_context` en `crates/hw-ui/src/task_list.rs`), sin timers, se comprueba si existe la carpeta del worktree de cada tarea activa o con PR (`Active` o `WithPr`) que no esté lanzándose ni cerrándose; si falta, la fila se marca como «sin worktree» (color `blocked`). La marca también se pone si `a`, `⌘T`, los splits o `v` encuentran la carpeta faltante (`task_active_worktree`, que avisa «La tarea no tiene un worktree activo»), y se quita al relanzar, cerrar, descartar o borrar. Al pulsar `l` sobre una tarea marcada (en la lista o con el botón «Relanzar  l» en su pantalla sin tabs), se relanza en el reactor (`LaunchKind::Relaunch` en `crates/hw-ui/src/task_launch.rs`): ejecuta `git worktree prune` (si falla solo se registra en el log) y `git worktree add <ruta> <rama>` sin `-b` sobre la rama existente (`git::worktree_add_existing_args`); al terminar, si la tarea no tenía tabs abre la terminal principal con el agente sin prompt, no cambia estado, rama ni PR, y si no se pasa a la vista de la tarea avisa «Worktree recreado: <título>» (si falla, «No se pudo recrear el worktree: <detalle>»). Mientras dura, la fila dice «preparando…» y no se puede cerrar, descartar ni crear el PR. Además, si `c` o `x` encuentran que git dice que el worktree ya no existe, ejecutan `git worktree prune` y cierran la tarea (`close_outcome` y `CloseCmd::Prune` en `crates/hw-ui/src/task_close.rs`).

## 2. Flujos

### 2.1 Crear una tarea

Se crea siempre sobre el proyecto activo (no hay selector de proyecto). El modal tiene:

- **Título** (una línea): reutiliza `crates/hw-ui/src/line_edit.rs` (`LineEdit`).
- **Descripción** (varias líneas): `LineEdit` aplana saltos de línea y no maneja ajuste ni movimiento vertical. **Implementado:** un editor nuevo, `TextArea` (`crates/hw-ui/src/text_area.rs`), con salto de línea (`⇧↩`), `↑`/`↓` y ajuste al ancho; `LineEdit` no se tocó. El pegado multilínea y el IME están en el código, pero **pendiente** de probar en la app real (§8).
- **Interruptor «Lanzar ahora»**: **implementado** como fila del modal (`ModalFocus::Launch` en `crates/hw-ui/src/task_modal.rs`), apagado por defecto. `Espacio` o `↩` lo alternan. Se dibuja en `view/task_modal.rs` (el diseño pedía reutilizar la píldora de `view/settings.rs`).
- Límites: título de 200 caracteres y descripción de 4000. Sin título no crea nada y avisa «La tarea necesita un título».

Con el interruptor encendido, confirmar lanza la tarea (§2.4). Apagado, la tarea queda pendiente y se puede lanzar después desde la lista o al entrar a ella.

### 2.2 La lista de tareas

Es la vista principal del proyecto: ocupa el área de las terminales (`main_rect`) cuando no estás dentro de una tarea.

- **Columnas de cada fila:** título, estado, rama, antigüedad y PR si existe.
- **Orden:** primero «necesita input», luego «listo» (el agente terminó y no se ha visto), «trabajando», «en reposo», «con PR» y al final «pendiente» (`list_rank` en `crates/hw-core/src/task.rs`). Las cerradas no aparecen en la lista.
- **Teclado** (**implementado**; las teclas están en `TASK_LIST_KEYS` de `crates/hw-ui/src/task_list.rs` y en el README): `↑`/`↓` o `k`/`j` para moverse, `↩` para entrar, `n` nueva tarea, `l` lanzar, `r` PR, `v` ver cambios, `o` abrir PR, `p` terminales del proyecto, `⌫`/`d` borrar pendiente, `c` cerrar y `x` descartar. Los hints de `⌘J` (`crates/hw-ui/src/nav.rs`) incluyen las filas, «Nueva tarea», «Terminales», «Lanzar» y «← Tareas».
- **Panel lateral** (**implementado**): en la sección `AGENTES` de `crates/hw-ui/src/view/sidebar.rs` (y en el rail de iconos), los agentes que corren en una tarea muestran el título de la tarea en la línea en negrita y en los tooltips (`AgentRow::task` y `agent_row_title` en `crates/hw-ui/src/view/mod.rs`); hacer clic entra a la tarea (`Session::focus_pane`) y, al entrar a una tarea, la selección de la lista pasa a esa tarea (`TaskListState::sync_context`). La lista principal se filtra por el proyecto activo.

### 2.3 Entrar a una tarea

Al entrar en una tarea, la barra de tabs (`crates/hw-ui/src/view/tabs.rs`) muestra las tabs de esa tarea, con la principal fija al inicio.

- **Volver a la lista:** **implementado** con el botón «← Tareas» de la barra de tabs y con `⌘L` (acción `task_list`). No es `Esc`, que consumen los programas dentro de la terminal.
- **Cierre de la tab principal:** si se cierra esa tab, la tarea sigue existiendo y su chat se puede reanudar con `claude --resume <id>`, usando el soporte existente en `crates/hw-core/src/resume.rs`. Si `main_tab` apunta a una tab que ya no existe, `Session::add_task_tab` la reemplaza al abrir una nueva.
- **Entrada sin prompt:** si se entra a una tarea que no tenía prompt lanzado, la tab principal abre el agente por defecto sin prompt inicial. **Implementado** como `a` en la pantalla de la tarea pendiente y en la de la tarea lanzada sin tabs.
- **Barra de tabs en tarea pendiente:** **implementado**. `show_new_tab_button` (`crates/hw-ui/src/view/tabs.rs`) oculta el «+» mientras la tarea no tenga worktree; `⌘T` sigue avisando «Lanza la tarea para abrir terminales».
- **Pantalla de la tarea sin tabs:** **implementado**. Una tarea pendiente muestra los botones «Lanzar  l» y «Abrir sin prompt  a». Una tarea lanzada sin tabs muestra «Abrir agente  a» (`App::open_task_agent`, `Hit::TaskOpenAgent`, que abre la terminal principal en el worktree con el agente por defecto sin prompt; `l` no hace nada ahí) y «Nueva terminal  ⌘T» (el atajo sale del `Keymap`), o «Relanzar  l» (`Hit::TaskRelaunch`) si falta su worktree.

### 2.4 Lanzar una tarea

1. **`git fetch <remoto> <rama>`** de la base (`origin/main` por defecto) en segundo plano, sin bloquear la UI, en el ejecutor del reactor. El remoto sale de `[tasks] base` (la parte antes de la primera barra; por ejemplo, con `base = "upstream/main"` hace fetch de `upstream`). Si no hay red, un toast avisa «Sin conexión: se usa la última copia de la rama base» y se sigue con la copia local. Solo se hace si la base tiene la forma `remoto/rama`.
2. **`git worktree add --no-track -b <rama> <ruta> <base>`** (`git::worktree_add_args`). `--no-track` evita que la rama nueva quede siguiendo a `origin/main`, lo que haría que un `git push` sin argumentos apuntara a la rama equivocada.
3. **Nombre de rama:** `hw/<título en minúsculas con guiones>` (`git::branch_name`: sin tildes, máximo 48 caracteres), agregando `-2`, `-3`… si la rama ya existe.
4. **Ruta del worktree:** **implementado** en `[tasks] worktrees_dir` (por defecto `~/heavyweight-worktrees`), como `<worktrees_dir>/<proyecto>/<nombre>`, donde `<nombre>` es la rama sin `hw/` (`git::worktree_path`). Está fuera del repo, así que `cargo` o `rg` no recorren los worktrees.
5. **Arranque del agente:** se abre la tab principal con el agente y el prompt armado con el título, una línea en blanco y la descripción. **Implementado:** el prompt va entre comillas simples (`git::shell_quote`) y se envía como primer comando del pane (`git::agent_command`), así una descripción con `"`, `;` o `$(...)` no ejecuta nada. **Solo `claude`**: con otro valor de `agent` la tab queda como shell y avisa «Agente no soportado». Si estabas en la lista del proyecto o ya en esa tarea, la vista pasa a la tarea; si no, aparece «Tarea lista: …».

### 2.5 Cerrar con un PR

1. **Requisito previo:** la rama tiene commits respecto de `origin/main` y no quedan cambios sin commitear. Los commits los hace el agente; Heavyweight no commitea automáticamente, solo avisa si hay cambios pendientes.
2. **Crear PR:** ejecuta `git push -u <remoto> <rama>` y, si el remoto es de GitHub, `gh pr create` con el título y la descripción de la tarea (o «Tarea creada con Heavyweight.» si no hay descripción), usando `[tasks] remote` tanto para el push como para detectar GitHub (`git remote get-url`). Si ya existe un PR para la rama, usa ese. **Implementado** en `pr_next` (`crates/hw-ui/src/task_close.rs`). Si `gh` no está instalado o no tiene sesión activa, Heavyweight hace el push y abre en el navegador la página de comparación de GitHub (`https://github.com/<dueño>/<repo>/compare/main...<rama>?expand=1`). Heavyweight nunca lee credenciales de `gh`. Si el remoto no es de GitHub, solo hace el push y muestra el nombre de la rama.
3. **Ver cambios:** abre una tab dentro de la tarea con `git diff <base>...HEAD` (tecla `v`). **Implementado** así, sin buscar `delta`: usa el paginador que git tenga configurado. **Pendiente:** el botón «Abrir en GitHub»; hoy la tecla `o` abre el PR. No se construye un visor de diffs propio.
4. **Merge:** los PR se mergean siempre con squash en GitHub. Aceptar o mergear el PR desde la app queda para una fase posterior.
5. **Cerrar la tarea:** **implementado** con `c` (dos pulsaciones): quita el worktree con `git worktree remove`. Si hay cambios sin commitear, no lo quita y avisa; `x` lo fuerza. En esta versión Heavyweight no borra ramas: tras un squash merge en GitHub, `git branch -d` falla porque git no reconoce la rama como mergeada, así que borrar la rama local (`git branch -D`) queda a cargo del usuario hasta definir una solución. La rama remota la puede eliminar GitHub con la opción del repositorio para borrar ramas al mergear.
6. **Descartar sin PR:** **implementado** con `x` (dos pulsaciones): cierra las terminales de la tarea, elimina el worktree con `git worktree remove --force` y tampoco borra la rama.

### 2.6 Agente por defecto

- **Configuración** (**implementado**): sección `[tasks]` con `agent = "claude"`, `agent_args = "--model opus"` (flags libres, para elegir modelo y esfuerzo), `worktrees_dir = "~/heavyweight-worktrees"`, `base = "origin/main"` (el fetch previo usa su remoto) y `remote = "origin"` (remoto para el push del PR y la detección de GitHub). Está en `TasksConfig` (`crates/hw-core/src/config.rs`), en `Config::TEMPLATE` y en la sección «Configuración» del README.
- **Cómo pasar el prompt:** la idea era que cada agente lo definiera en su manifest (`assets/manifests/`, hoy 8 incluidos). **Implementado de otra forma:** el comando está fijo en `git::agent_command`, que solo acepta `claude`; los manifests no intervienen en el lanzamiento. La primera versión soporta solo Claude Code; elegir el proveedor desde la interfaz queda para después.
- **Confianza de carpeta en Claude Code:** la idea inicial es abrir una terminal al configurar el agente principal para aprobar una sola vez la carpeta raíz de worktrees. Hay que verificar en la fase 2 con la versión instalada (`2.1.346`) si la herencia sigue activa: reportes en el repositorio de Claude Code señalan que la versión `2.1.232` quitó la herencia de confianza desde carpetas padre. Si no se hereda, la alternativa es aceptar la confianza en el primer lanzamiento de cada tarea (la tarea aparece como «necesita input» y basta pulsar Enter). También hay que verificar que el prompt se envíe después de aceptar. Referencia: [documentación de worktrees de Claude Code](https://code.claude.com/docs/en/worktrees).

## 3. Estados

| Estado | Significado |
|---|---|
| Pendiente | Sin lanzar y sin worktree |
| Activa: trabajando | El agente de la terminal principal está trabajando (`AgentState::Working` en `crates/hw-core/src/agent.rs`) |
| Activa: necesita input | El agente espera respuesta o permiso (`AgentState::Blocked`) |
| Activa: en reposo | El agente está listo para recibir indicaciones (`AgentState::Idle`) |
| Activa: listo | **Implementado:** el agente terminó y la salida no se ha visto (`AgentStatus::DoneUnseen`) |
| Con PR | Ya se creó el pull request en el remoto |
| Cerrada | **Implementado:** tarea cerrada con `c` (p. ej. PR mergeado) o descartada con `x`; queda fuera de la lista |

El estado vivo de la terminal principal sale de la detección existente por hooks y por reglas de pantalla (`hw-term`).

El estado del PR en GitHub no se consulta con timers ni polling: se consultará al abrir la lista o al enfocar la ventana, con un intervalo mínimo entre consultas (análogo a la búsqueda automática de actualizaciones en `crates/hw-ui/src/update.rs`). Esa consulta pertenece a una fase posterior.

## 4. Eficiencia

- **Ejecutor de comandos en el reactor:** es la única pieza de infraestructura nueva. `git` y `gh` corren como procesos hijos cuyo fin y salida vigila kqueue (`EVFILT_PROC` y pipes) desde el hilo del reactor, entregando el resultado a la UI como evento. Se mantienen exactamente dos hilos propios (UI y reactor), sin timers y con costo cero en reposo. Antes de esto solo existía el lanzamiento por doble fork para actualizaciones (`spawn_detached_update` en `crates/hw-ui/src/update.rs`), que no devuelve salida ni código de término al reactor (`hw update --notify` reporta aparte por IPC). **Implementado:** `Reactor::run_command` (`crates/hw-term/src/reactor.rs`), con `EVFILT_PROC`, un plazo por comando y la salida entregada a la UI.
- **Disparo de git:** solo ante acciones del usuario (lanzar, PR, cerrar) o al enfocar la ventana. En la primera versión no se vigilan cambios en archivos.
- **Costo en reposo y memoria:** una tarea pendiente cuesta 0. Una tarea cuyas terminales se cerraron solo ocupa espacio en disco. Los panes restaurados se siguen lanzando recién cuando se ven por primera vez (`ensure_spawned` en `crates/hw-ui/src/panes.rs`).
- **Lista estática:** 0 fps mientras se mira la lista de tareas.
- **Uso de disco:** cada worktree es una copia del árbol de trabajo más lo que compile; en proyectos Rust cada tarea compila `target/` desde cero (varios GB y minutos). Conviene advertirlo en la interfaz y limpiar el worktree al cerrar. **Pendiente:** no hay aviso en la interfaz; el worktree sí se limpia al cerrar.
- **Pruebas del plan (`docs/TEST_PLAN.md`):** **hecho:** el bloque J cubre la lista y el modal en reposo (incluidas 20 tareas en reposo), el lanzamiento, el PR, el cierre, cinco ciclos de lanzar y cerrar sin dejar procesos ni descriptores abiertos, la persistencia y un `git fetch` colgado; A, D, E y F tienen una nota sobre tareas.

## 5. Cambios por crate

| Crate / área | Cambios previstos |
|---|---|
| `hw-core` | **Implementado:** modelo de tarea y estados (`task.rs`), persistencia en `tasks.json` (`persist.rs`), config `[tasks]` (`config.rs`), ayudantes de git y armado de comandos (`git.rs`) |
| `hw-term` | **Implementado:** ejecutor de comandos en el reactor (`run_command` en `reactor.rs`, con `EVFILT_PROC`) |
| `hw-ui` | **Implementado:** lista (`task_list.rs`, `view/task_list.rs`), detección y relanzamiento de worktrees faltantes (`task_list.rs`, `task_launch.rs`), modal (`task_modal.rs`, `view/task_modal.rs`), editor multilínea (`text_area.rs`), lanzamiento y apertura de agente sin prompt (`task_launch.rs`), cierre y PR (`task_close.rs`), confirmación al cerrar o descartar con el agente principal trabajando o necesitando input (en `confirm_message` de `task_close.rs`; `close_guard.rs` no se creó para esto y sigue siendo solo para panes, tabs y proyectos), tareas en la sección `AGENTES` de `view/sidebar.rs` (con `AgentRow::task` y `agent_row_title` en `view/mod.rs`), `⌘L` en el `Keymap` (las teclas de la lista son fijas), hints en `nav` y botón `+` oculto en tareas pendientes (`view/tabs.rs`) |
| CLI (`heavyweight`) | Sin cambios en la primera versión. `hw task` (para que un agente orquestador cree tareas) queda para después y debe cumplir las reglas de compatibilidad del IPC de `AGENTS.md` (petición nueva; ningún hook depende de ella) |
| Documentación | Al implementar, actualizar `docs/ARCHITECTURE.md`, `README.md` y `docs/TEST_PLAN.md` |

## 6. Fases

**Estado (2026-12-14):** fases 1 a 3 implementadas y commiteadas (`50d51b1` y cierres posteriores en esta rama). La fase 4 sigue pendiente.

1. **Modelo y lista:** modelo de tareas, persistencia compatible, migración de tabs actuales a la tarea principal, vista de lista y navegación lista ↔ tarea.
2. **Crear y lanzar:** modal de nueva tarea (editor multilínea e interruptor), ejecutor de comandos en el reactor, creación del worktree al lanzar, agente por defecto y verificación de la confianza de carpeta.
3. **Cerrar:** creación de PR (`gh` o navegador), ver cambios en una tab, cerrar y descartar quitando el worktree.
4. **Después:** consulta del estado del PR al enfocar, merge desde la app, borrado de ramas tras squash, subcomando `hw task`, selector de proveedor en la UI, selector de modelo (y esfuerzo) en el modal de nueva tarea, preseleccionado con el valor de `[tasks] agent_args` (la tarea guarda su elección y la usa al lanzar y al abrir el agente; hoy el modelo solo se fija para todas las tareas con `agent_args`), paneles de Git y Archivos en el sidebar, vista kanban como diseño alternativo de la misma lista, inspector de skills y hooks, carpeta contenedora cuyas subcarpetas son proyectos, y copia de archivos ignorados (`.env`, `.claude/settings.local.json`).

Cada fase se entrega en commits que compilan y pasan los tests por sí solos.

## 7. Decisiones

Decisiones cerradas el 2026-12-13:

| Tema | Decisión |
|---|---|
| Nueva tarea | En el proyecto activo: título, descripción e interruptor «Lanzar ahora» |
| Tarea pendiente | Sin worktree hasta que se lanza |
| Tarea principal | Implícita por proyecto (carpeta original del repo); recibe las tabs actuales |
| Entrar sin prompt | Abre el agente sin prompt |
| Base | `origin/main`, con fetch previo y respaldo sin red |
| Worktrees | Fuera del repo, en una carpeta configurable |
| Commits | Los hace el agente; Heavyweight hace push y crea el PR |
| Merge | Squash en GitHub; borrar la rama local queda a cargo del usuario |
| Etapas | No se modelan; viven dentro del agente de la terminal principal |
| Archivos ignorados | No se copian por ahora |
| Confianza de carpeta | Terminal al configurar el agente si la herencia funciona; si no, aceptar una vez por tarea |

## 8. Por verificar

Pendiente de probar en la app real. Las pruebas automáticas y el bloque J de
`docs/TEST_PLAN.md` cubren solo parte de esto.

- Herencia de la confianza de carpeta en Claude Code `2.1.346` y confirmación de que el prompt se envía tras aceptarla. El código lanza `claude` con el prompt directamente y no trata la confianza de carpeta; si no se hereda, hay que aceptarla una vez por tarea.
- Que `git worktree add` y `git fetch` corran en el ejecutor del reactor sin bloquear la UI en repositorios grandes. J7 prueba un `fetch` colgado (la UI responde); falta un repo grande real.
- Editor de descripción en la app real: IME, teclas muertas, pegado de varias líneas, selección y ajuste. Solo hay pruebas unitarias (`task_modal.rs`, `text_area.rs`).
- Reanudar el chat de la pestaña principal tras cerrarla (`claude --resume`) con una tarea. Se usa el mecanismo general de `ResumeInfo`; no se probó con tareas.
- Mensaje de git al quitar un worktree cuya carpeta ya no existe. El prune solo se dispara si el texto coincide con `worktree_missing_error` (J5 lo comprueba).
- Paginador de `git diff` en la pestaña de `v`, y que la tab se abra en el worktree correcto.
- Colores, toasts y la etiqueta `cerrando…` / `preparando…` / `sin worktree` de las filas, y los hints `f` con las filas y botones de tareas.
- **Pendiente de decidir (observación del usuario):** dentro de una tarea en curso, la barra muestra `← Tareas`, el título de la tarea y la tab de la terminal principal. El título parece una pestaña pero no responde al clic, y el usuario lo percibe como bloqueado («se ve la terminal por defecto y no me deja entrar en ella»). Además, la ruta de la derecha de la barra muestra la raíz del proyecto (`ws.root` en `view/tabs.rs`) y no el worktree de la tarea. Por decidir: qué debería hacer el título (por ejemplo, mostrar la ficha de la tarea con su descripción, rama, worktree y PR) o darle un estilo que no parezca una tab, y si la ruta debe ser la del worktree.

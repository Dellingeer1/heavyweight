# Tareas: proyectos con worktrees

> Diseño detallado de lo construido en la épica E0. El rumbo del proyecto está en [PLAN.md](PLAN.md).

Punto de partida: `7510332` (2026-12-13), versión 1.2.0.

Estado (2026-12-15): además de las fases 1–3 (commiteadas en `50d51b1`), esta rama agrega worktree opcional, terminar a mano, historial, vista global y atrás/adelante. La fase 4 sigue pendiente. Lo que falta probar en la app real está en §8.

Este documento describe el diseño acordado para proyectos con tareas en git worktrees y lo que se implementó. Donde la implementación difiere del diseño, el texto lo indica con **Implementado:** o **Pendiente:**. Las teclas y textos de la app están en el README, sección «Tareas».

La siguiente etapa de diseño está en [docs/ORQUESTADOR.md](ORQUESTADOR.md).

## Qué es y qué no es

Cada proyecto tiene una lista de tareas. Una tarea tiene título y descripción; al lanzarla recibe su propio git worktree con su rama, creado desde `origin/main` (**Implementado:** crear el worktree es opcional mediante el interruptor `Crear worktree`; si se desactiva, trabaja en la carpeta del proyecto y en la rama que esté puesta, sin ejecutar git ni requerir un repo). Dentro de la tarea manda su terminal principal, con el agente por defecto (hoy Claude Code), con el que el usuario orquesta —el agente deriva a sus subagentes dentro de Claude Code—. El usuario puede abrir más tabs o terminales dentro de la tarea. La tarea puede terminar con un PR o a mano (**Implementado:** `Terminar` vale para cualquier tarea abierta sin exigir PR).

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
| `use_worktree` | Si usa worktree propio (`true` si falta en `tasks.json`); no se puede cambiar después |
| Rama | Nombre de la rama git; vacía mientras está pendiente o si no usa worktree |
| Ruta del worktree | Carpeta del worktree; vacía mientras está pendiente o si no usa worktree |
| Base | Referencia de partida (`origin/main`) |
| Tabs y tab principal | Los mismos `Tab` actuales, con referencia a la tab principal |
| Agente y sesión del chat | Reutiliza `ResumeInfo` (`crates/hw-core/src/resume.rs`), que guarda el id de conversación de Claude reportado por hooks |
| PR | Número y URL del pull request, cuando exista |
| `finished` | Marca de tiempo en que acabó (opcional, al terminar o descartar) |
| `outcome` | Desenlace en el historial: `done` (`terminada`) o `discarded` (`descartada`), opcional |

**Tarea principal implícita.** Cada proyecto tiene una tarea principal que apunta a la carpeta original del repositorio, sin worktree. Ahí viven las terminales sueltas (correr la app, comandos de git) y ahí quedan las tabs actuales al migrar la sesión. No aparece como tarea en la lista: se abre como un acceso directo.

**Tareas pendientes sin costo.** Una tarea pendiente no crea worktree ni procesos: es solo una nota guardada. El worktree se crea recién al lanzarla o al entrar a trabajar en ella.

**Persistencia compatible.** Las tabs de la tarea principal siguen guardándose en `workspace.tabs` de `session.json` (`paths::session_file()`, con escritura atómica en `crates/hw-core/src/persist.rs`). Las tareas se guardan en un archivo separado: `~/.config/heavyweight/tasks.json` (`paths::tasks_file()`), con escritura atómica en `crates/hw-core/src/persist.rs`. Si no se puede leer, se renombra a `tasks.json.bad` y la app arranca sin tareas. Si una versión anterior de la app abre la sesión, ve las tabs normales en `session.json` y, al volver a guardarlo, no borra las tareas; si vivieran dentro de `session.json`, la versión vieja las eliminaría al reescribirlo.

**Worktrees faltantes al cargar.** Si al abrir la sesión la carpeta del worktree de una tarea ya no existe en disco, la tarea queda marcada en la lista como `falta el worktree`, para relanzarla (crea un worktree nuevo) o descartarla, y se ejecuta `git worktree prune`.

**Implementado:** al abrir la lista (una vez por apertura o al cambiar a un proyecto en vista `List`, y también al arrancar en la lista; `TaskListState::refresh_missing_worktrees` y `sync_context` en `crates/hw-ui/src/task_list.rs`), sin timers, se comprueba si existe la carpeta del worktree de cada tarea abierta con `use_worktree = true` (`Active` o `WithPr`) que no esté lanzándose ni cerrándose; si falta, la fila se marca como `falta el worktree` (color `blocked`). La marca también se pone si `a`, `⌘T`, los splits o `v` encuentran la carpeta faltante (`task_active_workdir`, que avisa «La tarea no tiene un worktree activo»), y se quita al relanzar, terminar, descartar o borrar. Al pulsar `l` sobre una tarea marcada (en la lista o con el botón `Relanzar` en su pantalla sin tabs), se relanza en el reactor (`LaunchKind::Relaunch` en `crates/hw-ui/src/task_launch.rs`): ejecuta `git worktree prune` (si falla solo se registra en el log) y `git worktree add <ruta> <rama>` sin `-b` sobre la rama existente (`git::worktree_add_existing_args`); al terminar, si la tarea no tenía tabs abre la terminal principal con el agente sin prompt, no cambia estado, rama ni PR, y si no se pasa a la vista de la tarea avisa «Worktree recreado: <título>» (si falla, «No se pudo recrear el worktree: <detalle>»). Mientras dura, la fila dice «preparando…» y no se puede terminar, descartar ni crear el PR. Además, si `c` o `x` encuentran que git dice que el worktree ya no existe, ejecutan `git worktree prune` y terminan o descartan la tarea (`close_outcome` y `CloseCmd::Prune` en `crates/hw-ui/src/task_close.rs`).

## 2. Flujos

### 2.1 Crear una tarea

Se crea sobre el proyecto activo (o, desde la vista global `Todas las tareas`, sobre el proyecto de la tarea seleccionada; el modal muestra cuál). El modal tiene:

- **Título** (una línea): reutiliza `crates/hw-ui/src/line_edit.rs` (`LineEdit`).
- **Descripción** (varias líneas): `LineEdit` aplana saltos de línea y no maneja ajuste ni movimiento vertical. **Implementado:** un editor nuevo, `TextArea` (`crates/hw-ui/src/text_area.rs`), con salto de línea (`⇧↩`), `↑`/`↓` y ajuste al ancho; `LineEdit` no se tocó. El pegado multilínea y el IME están en el código, pero **pendiente** de probar en la app real (§8).
- **Interruptor «Crear worktree»**: **implementado** (`ModalFocus::Worktree` en `crates/hw-ui/src/task_modal.rs`), con valor inicial según `[tasks] worktree` (por defecto `true`), modificable también con el interruptor `Worktree en tareas nuevas` en `⌘,`. La elección se guarda en `use_worktree` y no se puede cambiar después.
- **Interruptor «Lanzar ahora»**: **implementado** como fila del modal (`ModalFocus::Launch` en `crates/hw-ui/src/task_modal.rs`), apagado por defecto. `Espacio` o `↩` lo alternan. Se dibuja en `view/task_modal.rs` (el diseño pedía reutilizar la píldora de `view/settings.rs`). Orden de `Tab`: título, descripción, Crear worktree, Lanzar ahora, Crear, Cancelar.
- Límites: título de 200 caracteres y descripción de 4000. Sin título no crea nada y avisa «La tarea necesita un título».

Con «Lanzar ahora» encendido, confirmar lanza la tarea (§2.4). Apagado, la tarea queda pendiente y se puede lanzar después desde la lista o al entrar a ella.

**Implementado (desde un agente con `hw task new`):** un agente puede crear tareas en el proyecto de su pane (`--title`, `--description` / `--description-file`, `--launch`, `--worktree` / `--no-worktree` y `--link` opcional sin sincronizar estados; el detalle técnico está en [docs/ARCHITECTURE.md](ARCHITECTURE.md)). Quedan registradas en la tarea con `by_agent`, se ven en la lista como las demás, nunca cambian la vista de la persona y, por defecto, no hay límite para lanzarlas; si se define `[tasks] max_agent_tasks` (o se activa «Limitar tareas lanzadas por agentes» en `⌘,`), acota cuántas pueden estar abiertas a la vez (incluidas las que se están preparando; `0` impide lanzar) y cualquier valor ya escrito en `config.toml` se respeta.

### 2.2 La lista de tareas

Es la vista principal del proyecto: ocupa el área de las terminales (`main_rect`) cuando no estás dentro de una tarea.

- **Columnas de cada fila:** título, estado, rama (o `en el proyecto` cuando `use_worktree` es `false`), antigüedad y PR si existe.
- **Orden:** primero «necesita input», luego «listo» (el agente terminó y no se ha visto), «trabajando», «en reposo», «con PR» y al final «pendiente» (`list_rank` en `crates/hw-core/src/task.rs`). Se desplaza también con la rueda o el trackpad.
- **Historial** (**implementado**): `h` o el botón `Terminadas (N)` alternan entre abiertas y terminadas, ordenadas de la más reciente a la más antigua (`sort_finished`), con etiqueta `terminada` o `descartada` y la antigüedad desde que acabó (`finished` y `outcome` en `tasks.json`; las cerradas por versiones anteriores salen como `terminada`). `↩` abre su ficha (título, rama, descripción y `Abrir PR` si tiene); `o` abre el PR; `⌫` o `d` dos veces la borra del historial (sin borrar la rama). `l`, `r`, `v`, `c` y `x` avisan «La tarea ya está terminada». No se guarda en qué modo estaba la lista.
- **Vista global (`Todas las tareas`)** (**implementado**): fila `Todas las tareas` encima de `PROYECTOS` con el número de tareas abiertas, o `⌘⇧L` (`dashboard`). Muestra las tareas de todos los proyectos agrupadas por proyecto, con un resumen (`1 necesita input · 2 listas · 3 trabajando · 4 pendientes`). Las teclas actúan sobre la tarea seleccionada, sea del proyecto que sea (`n` crea en su proyecto, `p` va a sus terminales); clic en el nombre de un proyecto abre su lista. Lanzar desde aquí no cambia de vista (avisa `Tarea lista: …`). `⌘⇧L` otra vez vuelve al proyecto. No se guarda en disco (`Session::dashboard`; mientras está activa, `active_tab()` es `None`, así que ningún pane se lanza ni recibe teclas).
- **Teclado** (**implementado**; las teclas están en `TASK_LIST_KEYS` de `crates/hw-ui/src/task_list.rs` y en el README): `↑`/`↓` o `k`/`j` para moverse, `↩` para entrar, `n` nueva tarea, `l` lanzar, `r` PR, `v` abre el visor de cambios, `o` abrir PR, `p` terminales del proyecto, `h` historial, `⌫`/`d` borrar pendiente (o del historial), `c` terminar y `x` descartar. Los botones ya no llevan la tecla en el texto (va en el tooltip: `+ Nueva tarea`, `Terminales`, `Lanzar`). Los hints de `⌘J` (`crates/hw-ui/src/nav.rs`) incluyen las filas, `+ Nueva tarea`, `Terminales`, `Lanzar`, `Terminar` y `← Tareas`.
- **Panel lateral y atrás/adelante** (**implementado**): en la sección `AGENTES` de `crates/hw-ui/src/view/sidebar.rs` (y en el rail de iconos), los agentes que corren en una tarea muestran el título de la tarea en la línea en negrita y en los tooltips (`AgentRow::task` y `agent_row_title` en `crates/hw-ui/src/view/mod.rs`); hacer clic entra a la tarea (`Session::focus_pane`) y, al entrar a una tarea, la selección de la lista pasa a esa tarea (`TaskListState::sync_context`). `⌘←` (`go_back`) y `⌘→` (`go_forward`, `Places` en `crates/hw-ui/src/places.rs`) recorren hasta 50 lugares en memoria (terminales de un proyecto, su lista, una tarea y la vista global; las tabs no cuentan). Navegar a otro sitio vacía «adelante» y los lugares de una tarea terminada o borrada se olvidan; sin historial dentro de una tarea, `⌘←` va a la lista de su proyecto. En campos de texto siguen moviendo el cursor y no llegan al programa de la terminal salvo que se anulen en `[keys]` (`"cmd+left" = "none"`, `"cmd+right" = "none"`).

### 2.3 Entrar a una tarea

Al entrar en una tarea, la barra de tabs (`crates/hw-ui/src/view/tabs.rs`) muestra las tabs de esa tarea, con la principal fija al inicio.

- **Volver a la lista:** **implementado** con el botón `← Tareas` de la barra de tabs y con `⌘L` (acción `task_list`). No es `Esc`, que consumen los programas dentro de la terminal. Desde la ficha de una tarea terminada, `← Tareas` vuelve al historial.
- **Botón `Terminar`:** **implementado** en la barra de tabs, junto al título (cuando hay al menos una terminal abierta), y en la pantalla de tarea sin terminales; también está en el menú Archivo y como acción `finish_task` en `[keys]` (sin atajo por defecto). El primer clic pide repetir (`Pulsa otra vez para terminar …`, el botón cambia a `¿Terminar?` durante 3 segundos).
- **Cierre de la tab principal:** si se cierra esa tab, la tarea sigue existiendo y su chat se puede reanudar con `claude --resume <id>`, usando el soporte existente en `crates/hw-core/src/resume.rs`. Si `main_tab` apunta a una tab que ya no existe, `Session::add_task_tab` la reemplaza al abrir una nueva.
- **Entrada sin prompt:** si se entra a una tarea que no tenía prompt lanzado, la tab principal abre el agente por defecto sin prompt inicial. **Implementado** como `a` en la pantalla de la tarea pendiente y en la de la tarea lanzada sin tabs.
- **Barra de tabs en tarea pendiente o terminada:** **implementado**. `show_new_tab_button` y `viewed_task_tab_block` (`crates/hw-ui/src/view/tabs.rs`, `crates/hw-ui/src/actions.rs`) ocultan el `+` mientras la tarea no esté lanzada o ya esté terminada; `⌘T` avisa según el caso.
- **Pantalla de la tarea sin tabs:** **implementado**. Los botones llevan la tecla en el tooltip (no en el texto): una tarea pendiente muestra `Lanzar` y `Lanzar sin prompt`; una lanzada sin tabs muestra `Iniciar agente` (`App::open_task_agent`, `Hit::TaskOpenAgent`, que abre la terminal principal con el agente sin prompt; `l` no hace nada ahí), `Nueva terminal` y `Terminar`, o `Relanzar` (`Hit::TaskRelaunch`) si falta su worktree; una terminada muestra su ficha (título, rama, descripción y `Abrir PR` si tiene).

### 2.4 Lanzar una tarea

Si `use_worktree` es `false`, la tarea trabaja en la carpeta del proyecto y en la rama que esté puesta: lanzar no ejecuta `git` ni crea rama (funciona aunque el proyecto no sea un repositorio git) y pasa directo al paso 5. Con `use_worktree = true`:

1. **`git fetch <remoto> <rama>`** de la base (`origin/main` por defecto) en segundo plano, sin bloquear la UI, en el ejecutor del reactor. El remoto sale de `[tasks] base` (la parte antes de la primera barra; por ejemplo, con `base = "upstream/main"` hace fetch de `upstream`). Si no hay red, un toast avisa «Sin conexión: se usa la última copia de la rama base» y se sigue con la copia local. Solo se hace si la base tiene la forma `remoto/rama`.
2. **`git worktree add --no-track -b <rama> <ruta> <base>`** (`git::worktree_add_args`). `--no-track` evita que la rama nueva quede siguiendo a `origin/main`, lo que haría que un `git push` sin argumentos apuntara a la rama equivocada.
3. **Nombre de rama:** `hw/<título en minúsculas con guiones>` (`git::branch_name`: sin tildes, máximo 48 caracteres), agregando `-2`, `-3`… si la rama ya existe.
4. **Ruta del worktree:** **implementado** en `[tasks] worktrees_dir` (por defecto `~/heavyweight-worktrees`), como `<worktrees_dir>/<proyecto>/<nombre>`, donde `<nombre>` es la rama sin `hw/` (`git::worktree_path`). Está fuera del repo, así que `cargo` o `rg` no recorren los worktrees.
5. **Arranque del agente:** se abre la tab principal con el agente y el prompt armado con el título, una línea en blanco y la descripción. **Implementado:** el prompt va entre comillas simples (`git::shell_quote`) y se envía como primer comando del pane (`App::task_agent_command` con `LaunchSpec::start_command` en `crates/hw-core/src/launch.rs`), así una descripción con `"`, `;` o `$(...)` no ejecuta nada. El pane arranca de inmediato al lanzarse aunque nadie esté mirando esa tarea. **Requiere `[launch]` en el manifest**: de los incluidos, solo `claude` lo tiene (con otro sin `[launch]`, la tab queda como shell y avisa «Agente no soportado»); un manifest propio con `[launch]` sí se lanza. Si estabas en la lista del proyecto o ya en esa tarea (salvo en tareas creadas por un agente), la vista pasa a la tarea; desde la vista global (`Todas las tareas`) o en tareas de agentes no cambia de vista y avisa «Tarea lista: …».

### 2.5 Terminar o crear PR

1. **Requisito previo:** con worktree, la rama tiene commits respecto de `origin/main` y no quedan cambios sin commitear. Los commits los hace el agente; Heavyweight no commitea automáticamente, solo avisa si hay cambios pendientes. Sin worktree, `r` avisa «Sin worktree no hay rama propia: haz el push y el PR desde su terminal».
2. **Crear PR:** `r` ejecuta `git push -u <remoto> <rama>` y, si el remoto es de GitHub, `gh pr create` con el título y la descripción de la tarea (o «Tarea creada con Heavyweight.» si no hay descripción), usando `[tasks] remote` tanto para el push como para detectar GitHub (`git remote get-url`). Si ya existe un PR para la rama, usa ese. **Implementado** en `pr_next` (`crates/hw-ui/src/task_close.rs`). Si `gh` no está instalado o no tiene sesión activa, Heavyweight hace el push y abre en el navegador la página de comparación de GitHub (`https://github.com/<dueño>/<repo>/compare/main...<rama>?expand=1`). Heavyweight nunca lee credenciales de `gh`. Si el remoto no es de GitHub, solo hace el push y muestra el nombre de la rama.
   **Pedido por el agente (`hw task`):** al lanzar, relanzar o reanudar una tarea, Claude Code recibe con `--append-system-prompt` (antes de `agent_args`; si la persona ya usa `--append-system-prompt`, gana la suya) las instrucciones para commitear, abrir el PR en borrador con `hw task pr [--title] [--body | --body-file] [--pane]` (solo con rama propia; si la tarea ya tiene PR, solo sube los commits nuevos) y marcar la tarea con `hw task done [--summary] [--pane]`. En el pedido del agente, si no hay rama propia, si hay cambios sin commitear o sin commits nuevos, si el remoto no es de GitHub o si `gh` rechaza el PR (por ejemplo, en repositorios que no admiten borradores), `hw task pr` devuelve un error claro (en los dos últimos casos la rama ya queda subida) y no abre el navegador. Heavyweight preautoriza con `--allowedTools` (antes de `--append-system-prompt`, sin tocar `~/.claude/settings.json`) `hw task pr`, `done`, `list`, `show` y `wait` solo en los agentes que lanza o reanuda dentro de una tarea; `hw task new` sigue pidiendo permiso y la preautorización se apaga con `[tasks] allow_task_commands = false`.
3. **Ver cambios:** **Implementado** como visor de diffs propio en la ventana ([ORQUESTADOR.md §4](ORQUESTADOR.md#4-visor-de-diffs-fase-1)), sin pestaña ni paginador de `git diff`. Se abre con `v` en la lista o en una tarea sin terminales, con `⌘⇧V` (`review_task` en `[keys]`) o desde el menú Archivo, y se cierra con `Esc`, `q`, `⌘W`, `⌘←`, `⌘⇧V` o el botón `Cerrar`. Compara la carpeta de trabajo contra el punto de separación de su base (commits, cambios sin commitear y archivos nuevos), o contra `HEAD` si la tarea no usa worktree; permite marcar archivos como vistos (`m`) y escribir y enviar comentarios por línea al agente de la tarea. Al pie de la columna de archivos (y en la ficha de la tarea, también en el historial) muestra el resumen guardado por `hw task done`. La tecla `o` (y el botón `Abrir PR` en la ficha del historial) abre el PR en el navegador.
4. **Merge:** **implementado.** Los PR se mergean siempre con squash en GitHub; aprobar, quitar el borrador y mergear siguen siendo acciones de la persona, desde la app (`M` dos veces en la lista o en el visor, o el botón `Aprobar y mergear` en el visor y en la ficha de la tarea) o en GitHub. Desde la app exige worktree activo, ninguna operación en curso, el agente sin trabajar ni esperando input, sin cambios sin commitear, el commit local igual al del PR y el PR abierto sin conflictos, cambios pedidos ni checks fallidos o en curso (avisando en la confirmación si hay comentarios sin enviar). Quita el borrador si aplica (`gh pr ready`), ejecuta `gh pr merge --squash --match-head-commit <commit>`, confirma que quedó mergeado y termina la tarea; si GitHub lo deja en cola, avisa y la tarea sigue abierta. Al terminar una tarea con el PR mergeado (desde la app o desde la web) quita el worktree y borra la rama local con `git update-ref -d refs/heads/<rama> <commit del PR>` (si la rama tiene algo más, `git` se niega y se conserva; la rama remota no se toca).
5. **Terminar la tarea:** **implementado** con `c` (dos pulsaciones; confirmación: `c otra vez para terminar «T» (quita el worktree y conserva la rama)`, `c otra vez para terminar «T» (quita el worktree y la rama local, ya mergeada)` si el PR figura mergeado, o `c otra vez para terminar «T»` si no hay worktree), el botón `Terminar` (dos clics), el menú Archivo o la acción `finish_task`. Vale para cualquier tarea abierta (pendiente, activa o con PR; el PR no es obligatorio). Con worktree ejecuta `git worktree remove` y conserva la rama local, salvo que el PR figure mergeado (ver punto 4); si hay cambios sin commitear no lo quita y avisa «El worktree tiene cambios sin commitear: haz commit antes de terminar, o descarta la tarea con x». Sin worktree solo cierra sus terminales y nunca toca archivos. Al acabar avisa «Tarea terminada: T» y la tarea pasa al historial como `terminada`. Si la rama local no se borra (porque el PR no figura mergeado o porque tiene commits locales de más), borrarla queda a cargo del usuario; la rama remota no se toca (puede eliminarla GitHub con la opción del repositorio para borrar ramas al mergear).
6. **Descartar sin PR:** **implementado** con `x` (dos pulsaciones): cierra las terminales de la tarea; si tiene worktree lo elimina con `git worktree remove --force` (sin worktree no toca archivos), no borra la rama y la pasa al historial como `descartada`.

### 2.6 Agente por defecto

- **Configuración** (**implementado**): sección `[tasks]` con `agent = "claude"`, `agent_args = "--model opus"` (flags libres, para elegir modelo y esfuerzo), `worktrees_dir = "~/heavyweight-worktrees"`, `base = "origin/main"` (el fetch previo usa su remoto), `remote = "origin"` (remoto para el push del PR y la detección de GitHub) y `worktree = true` (valor inicial de «Crear worktree» en el modal de nueva tarea, también en `⌘,`). Está en `TasksConfig` (`crates/hw-core/src/config.rs`), en `Config::TEMPLATE` y en la sección «Configuración» del README.
- **Cómo pasar el prompt:** cada agente define cómo lanzarse y reanudarse en la tabla `[launch]` de su manifest (`hw_core::launch::LaunchSpec`, en `assets/manifests/` o `~/.config/heavyweight/agents/<agente>.toml`): `command` y `prompt` son obligatorios, y `allow`, `instructions` y `resume` opcionales, con los marcadores `{instructions}`, `{prompt}` y `{session}`. De los incluidos, solo `claude.toml` tiene `[launch]` (los demás esperan sus piezas de E4), aunque un manifest propio con `[launch]` permite usar otro agente en `[tasks] agent`. Si un manifest propio comparte `name` con uno incluido y omite `[launch]`, hereda el `[launch]` del incluido. Elegir el proveedor desde la interfaz queda para después.
- **Confianza de carpeta en Claude Code:** la idea inicial era abrir una terminal al configurar el agente principal para aprobar una sola vez la carpeta raíz de worktrees. **Comprobado el 2026-12-16 con Claude Code `2.1.351`:** la confianza no se heredó para un worktree nuevo; la pantalla de confianza aparece al lanzar y desde ahora se detecta como «necesita input», pero la opción marcada por defecto es «No, exit», así que hace falta elegir «Yes, I trust this folder» para aceptarla. Queda pendiente comprobar si el prompt inicial se envía después de aceptarla. Referencia: [documentación de worktrees de Claude Code](https://code.claude.com/docs/en/worktrees).

## 3. Estados

| Estado | Significado |
|---|---|
| Pendiente | Sin lanzar y sin worktree |
| Activa: trabajando | El agente de la terminal principal está trabajando (`AgentState::Working` en `crates/hw-core/src/agent.rs`) |
| Activa: necesita input | El agente espera respuesta o permiso (`AgentState::Blocked`) |
| Activa: para revisar | **Implementado:** el agente marcó la tarea con `hw task done` (con resumen opcional de hasta 2000 caracteres). En la lista va justo después de «necesita input» y el resumen de «Todas las tareas» la cuenta. Se quita cuando el agente de la tab principal pasa de reposo a trabajando (un mensaje nuevo, incluidos comentarios del visor) o al terminar la tarea; responder un permiso en el mismo turno no la quita. El resumen se conserva, también en el historial |
| Activa: en reposo | El agente está listo para recibir indicaciones (`AgentState::Idle`) |
| Activa: listo | **Implementado:** el agente terminó y la salida no se ha visto (`AgentStatus::DoneUnseen`) |
| Con PR | Ya se creó el pull request en el remoto (`con PR`). En la columna del PR muestra `#12`, `borrador` si es borrador y `✓` / `✗` / `…` según los checks mientras está abierto. Subestados en la insignia: `fallan los checks`, `cambios pedidos`, `con conflictos`, `mergeado` y `PR cerrado` |
| Cerrada | **Implementado:** tarea terminada con `c` / `Terminar` (`outcome: done`, etiqueta `terminada`) o descartada con `x` (`outcome: discarded`, etiqueta `descartada`); sale de la lista abierta y pasa al historial (`h` / `Terminadas (N)`). Las cerradas por versiones anteriores salen como `terminada` |

Orden de la lista abierta (`list_rank` en `crates/hw-core/src/task.rs`): `necesita input`, `para revisar`, `fallan los checks`, `cambios pedidos`, `con conflictos`, `mergeado`, `listo`, `trabajando`, `en reposo`, `con PR` (incluido `PR cerrado`) y `pendiente` (cuando el agente está trabajando, `para revisar` y los estados del PR no adelantan a `trabajando`). El resumen de «Todas las tareas» cuenta también `PR con problemas` y `mergeadas`.

El estado vivo de la terminal principal sale de la detección existente por hooks y por reglas de pantalla (`hw-term`).

**Implementado:** el estado del PR en GitHub se consulta en segundo plano con `gh pr view --json` (de a uno, sin timers ni polling) al entrar a la lista, abrir el visor o volver a la ventana, con un mínimo de 60 s por tarea (y enseguida tras crear o actualizar el PR con `r` / `hw task pr`, o tras un intento de merge); si falla, conserva el estado anterior sin avisar. De un check repetido cuenta la ejecución más reciente.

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
| `hw-core` | **Implementado:** modelo de tarea y estados (`task.rs`, incluidos `use_worktree`, `finished`, `outcome`, `TaskOutcome` y `sort_finished`), persistencia en `tasks.json` (`persist.rs`), config `[tasks]` y `set_bool_in` (`config.rs`), vista global y helpers de sesión (`model.rs`), ayudantes de git y armado de comandos (`git.rs`) |
| `hw-term` | **Implementado:** ejecutor de comandos en el reactor (`run_command` en `reactor.rs`, con `EVFILT_PROC`) |
| `hw-ui` | **Implementado:** lista, historial y vista global (`task_list.rs`, `view/task_list.rs`), detección y relanzamiento de worktrees faltantes (`task_list.rs`, `task_launch.rs`), modal (`task_modal.rs`, `view/task_modal.rs`), editor multilínea (`text_area.rs`), lanzamiento con o sin worktree y apertura de agente sin prompt (`task_launch.rs`), terminar, descartar y PR (`task_close.rs`), confirmación de `c`/`x` en `confirm_message` (`task_close.rs`) y del botón `Terminar` en `CloseGuard` (`close_guard.rs`), historial de lugares `⌘←`/`⌘→` (`places.rs`), `Worktree en tareas nuevas` en `⌘,` (`settings.rs`), tareas en `AGENTES` y fila `Todas las tareas` (`view/sidebar.rs`, `view/mod.rs`), `⌘L`, `⌘⇧L`, `⌘←`/`⌘→` y `finish_task` en el `Keymap`, hints en `nav`, botón `Terminar` y `+` oculto cuando no aplica (`view/tabs.rs`, `actions.rs`) |
| CLI (`heavyweight`) | **Implementado:** `hw task` (`pr`, `done`, `new`, `list`, `show`, `wait`) en `crates/heavyweight/src/{task_cli,task_delegate}.rs`, con peticiones IPC nuevas |
| Documentación | Al implementar, actualizar `docs/ARCHITECTURE.md`, `README.md` y `docs/TEST_PLAN.md` |

## 6. Fases

**Estado (2026-12-15):** además de las fases 1–3 (commiteadas en `50d51b1`), esta rama agrega worktree opcional, terminar a mano, historial, vista global y atrás/adelante. La fase 4 sigue pendiente.

1. **Modelo y lista:** modelo de tareas, persistencia compatible, migración de tabs actuales a la tarea principal, vista de lista y navegación lista ↔ tarea.
2. **Crear y lanzar:** modal de nueva tarea (editor multilínea e interruptor), ejecutor de comandos en el reactor, creación del worktree al lanzar, agente por defecto y verificación de la confianza de carpeta.
3. **Cerrar:** creación de PR (`gh` o navegador), ver cambios en una tab, cerrar y descartar quitando el worktree.
4. **Después:** consulta del estado del PR al enfocar, merge desde la app, borrado de ramas tras squash, subcomando `hw task`, selector de proveedor en la UI, selector de modelo (y esfuerzo) en el modal de nueva tarea, preseleccionado con el valor de `[tasks] agent_args` (la tarea guarda su elección y la usa al lanzar y al abrir el agente; hoy el modelo solo se fija para todas las tareas con `agent_args`), paneles de Git y Archivos en el sidebar, vista kanban como diseño alternativo de la misma lista, inspector de skills y hooks, carpeta contenedora cuyas subcarpetas son proyectos, y copia de archivos ignorados (`.env`, `.claude/settings.local.json`). El estado del PR, el merge, el borrado de ramas y `hw task` pasan al plan de [ORQUESTADOR.md](ORQUESTADOR.md).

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
| Merge | Squash en GitHub; al terminar la tarea, si el PR figura como mergeado se borra la rama local de forma segura (si no, o si tiene commits locales extra, queda a cargo del usuario) |
| Etapas | No se modelan; viven dentro del agente de la terminal principal |
| Archivos ignorados | No se copian por ahora |
| Confianza de carpeta | Terminal al configurar el agente si la herencia funciona; si no, aceptar una vez por tarea |

Decisiones cerradas el 2026-12-15:

| Tema | Decisión |
|---|---|
| Worktree opcional | Interruptor `Crear worktree` en el modal, con valor inicial en `[tasks] worktree` (y `⌘,`) |
| Terminar sin PR | Una tarea se puede terminar (`c` / `Terminar`) en cualquier estado abierto, sin exigir PR |
| Historial | Dentro de la misma lista (`h` / `Terminadas (N)`), sin guardar el modo en disco |
| Vista global | `Todas las tareas` encima de proyectos (`⌘⇧L`), agrupada por proyecto y sin guardarse en disco |
| Atrás y adelante | `⌘←` y `⌘→` como en un navegador, con prioridad sobre el programa de la terminal |

Decisiones cerradas el 2026-12-16 (ver [ORQUESTADOR.md](ORQUESTADOR.md)):

| Tema | Decisión |
|---|---|
| Visor de diffs propio | Sí, reemplaza «no se construye un visor propio» ([ORQUESTADOR.md §4](ORQUESTADOR.md#4-visor-de-diffs-fase-1)) |
| `hw task` | Entra en el plan para cerrar y delegar tareas ([ORQUESTADOR.md §5](ORQUESTADOR.md#5-hw-task-para-los-agentes-fases-2-y-4)) |

## 8. Por verificar

Pendiente de probar en la app real. Las pruebas automáticas y el bloque J de
`docs/TEST_PLAN.md` cubren solo parte de esto.

- Confirmación de que el prompt inicial de la tarea se envía tras aceptar la pantalla de confianza de carpeta en Claude Code. Comprobado el 2026-12-16 con Claude Code `2.1.351`: la confianza no se heredó para un worktree nuevo, la pantalla aparece al lanzar y desde ahora se detecta como «necesita input», y para aceptarla hay que elegir «Yes, I trust this folder» (la opción marcada por defecto es «No, exit»).
- Que `git worktree add` y `git fetch` corran en el ejecutor del reactor sin bloquear la UI en repositorios grandes. J7 prueba un `fetch` colgado (la UI responde); falta un repo grande real.
- Editor de descripción en la app real: IME, teclas muertas, pegado de varias líneas, selección y ajuste. Solo hay pruebas unitarias (`task_modal.rs`, `text_area.rs`).
- Reanudar el chat de la pestaña principal tras cerrarla (`claude --resume`) con una tarea. Se usa el mecanismo general de `ResumeInfo`; no se probó con tareas.
- Mensaje de git al quitar un worktree cuya carpeta ya no existe. El prune solo se dispara si el texto coincide con `worktree_missing_error` (J5 lo comprueba).
- Colores, toasts y la etiqueta `cerrando…` / `preparando…` / `falta el worktree` de las filas, y los hints `f` con las filas y botones de tareas.
- Lanzar una tarea sin worktree con Claude Code de verdad.
- `⌘←` y `⌘→` con Claude Code enfocado.
- **Resuelto (2026-12-20, E2.1 y E2.2):** dentro de una tarea en curso, la barra muestra `← Tareas`, el título de la tarea, el botón `Terminar` y la tab de la terminal principal; el título parece una pestaña pero no responde al clic, y el usuario lo percibe como bloqueado («se ve la terminal por defecto y no me deja entrar en ella»). Queda para la pieza E2.1 de [docs/PLAN.md](PLAN.md), que convierte ese título en una pestaña que abre la ficha de la tarea. Desde el 2026-12-20 (E2.2), la ruta de la derecha muestra el worktree de la tarea cuando tiene uno (`bar_path` y `fit_path_tail` en `crates/hw-ui/src/view/tabs.rs`, recortada por el inicio con la ruta completa en el tooltip si no cabe, y la raíz del proyecto en la lista, en la tarea principal o sin worktree). El título es ahora una pestaña que abre la ficha de la tarea (`⌘I`) y la ruta de la barra muestra el worktree.

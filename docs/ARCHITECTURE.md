# Arquitectura de Heavyweight

## Principios

1. **Cero trabajo en reposo**: `ControlFlow::Wait`, sin render continuo y sin
   cursor parpadeante. Solo se dibuja cuando hay daño visible.
2. **Dos hilos propios**, sin importar cuántas terminales haya: el principal
   (AppKit, input, layout, Metal) y un reactor kqueue para toda la E/S
   (`hw-reactor`).
3. **Sin capas intermedias**: Metal y Core Text directos (objc2), sin wgpu, egui
   ni tokio.
4. **Núcleo sin plataforma** (`hw-core`), que es la costura para un futuro daemon.

## Crates

| Crate | Responsabilidad | Depende de plataforma |
|---|---|---|
| `hw-core` | Modelo (proyecto → tabs de la tarea principal y lista de tareas con sus propias tabs → árbol de splits), layout geométrico, config TOML, tema, persistencia atómica, protocolo IPC | No |
| `hw-term` | Reactor de E/S, PTY nativo (`openpty`), `Term` de alacritty_terminal, socket IPC, detección de agentes (libproc y manifests), paleta | POSIX/macOS |
| `hw-render` | Metal: capa, pipelines, buffers instanciados; Core Text: fuentes (`monospaced_families`), fallback, atlas | macOS |
| `hw-ui` | App winit: escena (islas, sidebar/rail, tabs, panes), input, keymap, codificador de teclas, menú nativo, AppKit (portapapeles, Dock) | macOS |
| `heavyweight` | Binario `heavyweight` (alias `hw` y `vord`): app y CLI (`report`, `agents`, `hook`, `integration`…) | — |

### Módulos de `hw-ui`

`App` y su estado están en `lib.rs`; cada módulo agrega métodos a `App` sobre
un tema:

- `app`: ciclo de eventos de winit, armado y envío del frame, cierre; también
  `open_folders`, `raise_window` y `pending_open` (para carpetas recibidas en
  arranque en frío antes de `resumed`).
- `macos`: integraciones con AppKit (portapapeles, diálogos, Dock, sonidos,
  activación de la app con `activate_app`, observador de pantallas y
  `ServicesProvider`, registrado con `setServicesProvider` antes de `run_app`
  para atender el servicio `openFolder` de Finder declarado en
  `assets/Info.plist`, que también declara `NSMicrophoneUsageDescription` para
  que los programas de los panes puedan pedir el micrófono).
- `panes`: lanzar shells, escribir la entrada, procesar la salida del reactor
  y los cambios de estado de los agentes.
- `actions`, `keyboard`, `mouse`, `tab_edit`: entrada del usuario. `keys`
  codifica las teclas para el PTY (y resuelve atajos con `lookup_with_text`, que
  respalda la tecla física con el carácter producido para teclados no US) y
  `links` decide qué enlaces se abren. `line_edit` es el editor de una línea de
  los campos de texto (el renombre de un tab, el título del modal de nueva tarea,
  la paleta de comandos y la barra de búsqueda) y `text_area` el editor de varias
  líneas para la descripción de una tarea y los comentarios del visor: con un
  campo abierto, el teclado, ⌘C/⌘V/⌘A/⌘X y el IME van al campo y nunca al
  pane. `App::key` enruta el teclado en este orden: modal de configuración
  (`settings`) → modal de nueva tarea (`task_modal`) → editor de comentarios
  (`note_editor`) → selector modal (`picker`, vía `picker_input`, donde solo
  `Action::Quit`, `Action::Palette` y `Action::OpenFile` pasan a `App::action`,
  `Copy`/`Paste`/`SelectAll` van al campo y el resto va a
  `PickerList::handle_key`; en `App::action`, cualquier otra acción lo cierra
  antes de ejecutarse) → teclado
  capturado (`shortcuts`, luego `nav`) → barra de búsqueda (`find`) → búsqueda
  en el código (`search_chord`, si `search_has_keyboard`) → campo de texto
  (`tab_edit`) → `keymap` (con respaldo por carácter producido) → visor
  de cambios (`session.screen` como `MainScreen::Review`, vía `review_input`) →
  árbol de archivos (`MainScreen::Files`, vía `tree_input`) → lista de tareas
  (`task_list`, cuando `in_task_list()`, es decir, vista global o proyecto en
  `WorkspaceView::List`) → pantalla de tarea sin tabs o con la ficha abierta
  (`empty_task_view` / `task_detail_input`, donde `decide_task_detail_action` y
  `task_detail_key` lanzan con o sin prompt en una tarea pendiente, abren el
  agente sin prompt con `a` en una lanzada sin tabs —`l` no hace nada ahí—,
  relanzan con `l` si falta el worktree, abren el visor con `v` y descartan el
  resto; si la ficha está abierta sobre tabs con `Workspace::showing_task_card`,
  `Esc` la cierra vía `DetailKey::Close` y `l`/`a` no actúan) → `agent_keys` →
  pane. `hw key` y `hw type` encolan su entrada (`PendingInput`) y siguen el
  mismo orden tras atender el socket, salvo que nunca llegan a `agent_keys` ni
  al pane.
- `task_list` (`task_list.rs`): estado y teclado de la lista de tareas (`TaskListState`:
  ámbito `ListScope::Project | Dashboard`, selección por `TaskId`, modo
  `show_finished` para el historial, desplazamiento con rueda/trackpad vía
  `scroll_by`, `visible_rows` y `first_visible_row`, conjunto
  `missing_worktrees`, borrado de tareas pendientes o del historial y cierre o
  descarte en dos pasos sin timers), comprobación sin timers de worktrees
  faltantes al abrir la lista (`prune_task_list`, `sync_context` y
  `refresh_missing_worktrees`), agrupación y ordenamiento con
  `session_task_groups` / `task_groups`, `hw_core::sort_for_list`,
  `hw_core::sort_finished` y `view::most_urgent`, navegación desde la vista
  global (`open_dashboard`, `open_dashboard_project`), decisiones de lanzamiento
  y detalle (`decide_launch`, `decide_task_detail_action`, `can_relaunch` y
  `task_detail_key`) y tablas fijas `TASK_LIST_KEYS` y `TASK_DETAIL_KEYS` para
  el panel de atajos.
- `task_modal` (`task_modal.rs`): estado y teclado del modal de nueva tarea
  (`TaskModal`: proyecto destino `workspace` para crear desde la vista global
  con `Session::add_task_to`, título con `LineEdit` de hasta 200 caracteres,
  descripción con `TextArea` de hasta 4000 caracteres y último ancho
  `description_width`, interruptores `use_worktree` —inicializado desde
  `config.tasks.worktree`— y `launch_now`, perfil elegido entre los de
  `profile_options`, y foco circular `ModalFocus`: `Title`, `Description`,
  `Worktree`, `Profile` —se salta con menos de dos perfiles—, `Launch`,
  `Create`, `Cancel`),
  enrutamiento exclusivo (solo pasa `Action::Quit`, ⌘C/⌘V/⌘A/⌘X al campo con
  foco y ⌘↩ desde cualquier foco), creación con lanzamiento opcional
  (`launch_task(id, true)`) y tabla fija `TASK_MODAL_KEYS` para el panel de
  atajos.
- `task_launch` (`task_launch.rs`): lanzamiento asíncrono de tareas (con
  worktree y rama, o directo en la carpeta del proyecto cuando `use_worktree` es
  `false`), relanzamiento de worktrees faltantes (`relaunch_task`) y apertura del
  agente sin prompt en tareas lanzadas sin tabs (`open_task_agent`, comprobando
  `task_active_workdir` y `Task::workdir`), apoyados en comandos en segundo
  plano del reactor (ver **Lanzar una tarea**).
- `refine` (`refine.rs`): el refinador de una tarea pendiente (`refine_task`,
  `resume_refiner` y `refiner_to_resume`), la decisión sobre la propuesta
  (`accept_proposal`, `request_discard_proposal`, `request_restore_original`) y el
  comando de solo lectura (`build_refiner_command`, `protection`); ver **Refinar
  una tarea**.
- `task_close` (`task_close.rs`): creación asíncrona de PRs (`PrOps`,
  `create_pr`, `pr_command_done`), apertura del PR en el navegador
  (`open_task_pr`), confirmación del botón `Terminar` (`request_finish_task` con
  `CloseGuard`) y terminación o descarte asíncrono de tareas (`CloseOps`,
  `close_task`, `close_command_done`, guardando `finished` y `TaskOutcome`; ver
  **Crear el PR** y **Terminar o descartar**).
- `review` (`review.rs`): estado del visor de diffs (`ReviewState`, `ReviewCmd`,
  `ReviewStep`, `ReviewKey`, `FileMark`), carga asíncrona de la lista y del
  diff por archivo en el reactor, descarte de respuestas viejas, marcas de visto
  (`App::review_seen`, `prune_seen`), ubicación de comentarios (`place_notes`) y
  borrado en dos pasos (`step_note_delete`) (ver **Visor de cambios y
  comentarios**).
- `review_rows` (`review_rows.rs`): preparación y ajuste al ancho de las filas
  visuales del diff y los comentarios (`VisualRow`, `RowKind`, `RowNote`,
  `LineMarks`, `visual_rows`, `number_digits`) y desplazamiento por filas
  (`RowScroll`).
- `line_diff` (`line_diff.rs`): comparación dentro de una línea modificada para
  resaltar solo los tramos que cambiaron al dibujar en `view/review.rs`.
- `note_editor` (`note_editor.rs`): editor modal de comentarios sobre una línea
  del diff (`NoteEditor`, `NoteOutcome`, `note_anchor`), apoyado en `TextArea`.
- `note_send` (`note_send.rs`): elección del pane del agente (`agent_pane`),
  decisión y cola de envío (`decide_send`, `SendDecision`, `notes_queue`,
  `notes_confirm`), escritura con pegado entre corchetes (`paste_and_submit`) y
  confirmación o reapertura (`ack_step`, `notes_unconfirmed`).
- `close_guard` (`close_guard.rs`): confirmación en dos pasos con ventana de 3 s
  para cerrar panes, tabs o proyectos con agentes trabajando (`CloseGuard::check`)
  y para el botón `Terminar` de una tarea (`PendingClose::Task`, `confirm`,
  `is_armed`, `task_deadline`).
- `places` (`places.rs`): historial en memoria de hasta 50 lugares visitados
  (`Places`, `Place::Dashboard | Project | Screen`), actualizado en
  `App::after_layout_change` (`record_place`). `go_back` (⌘←) y `go_forward`
  (⌘→) recorren proyectos, listas, tareas y la vista global (sin contar tabs),
  olvidan tareas terminadas o borradas (`forget_task`) y, sin historial dentro
  de una tarea, `go_back` sube a la lista de su proyecto. `Place::Screen` guarda
  el árbol como `MainScreen::Files(destino)` y la búsqueda como
  `MainScreen::Search(destino)`: `show_screen` las vuelve a abrir con
  `open_tree` u `open_search(destino, false)` y, si no puede, `replace_current`
  deja el lugar de abajo sin rastro
  en el historial. `forget_task` lo quita al terminar o borrar su tarea, y
  `place_is_valid` lo salta si su tarea ya no está abierta o su proyecto ya no
  existe.
- `nav` (`nav.rs`): modo navegación (⌘J) y hints (`f`). No usa timers (ni para
  `pending_g` en `gg` ni para hints); las teclas sueltas sin función se
  descartan y el clic del mouse sale del modo. Al pulsar `f`, `start_hints`
  reconstruye la escena una vez (`build_scene`) para tomar los objetivos
  (`hint_targets`: vista global `Hit::Dashboard`, proyectos, agentes, tabs,
  proyectos de la vista global `Hit::DashboardProject`, filas/botones de tareas
  —incluidos `Hit::TaskLaunch`, `Hit::TaskRelaunch`, `Hit::TaskOpenAgent`,
  `Hit::TaskOpenPr`, `Hit::TaskFinish` y `Hit::TaskListMode`— y panes si hay
  más de uno visible) desde los hitboxes (`hits`).
- `shortcuts` (`shortcuts.rs`): panel modal de atajos (⌘?, `?` en el modo o
  menú Ayuda). Genera sus secciones dinámicamente desde el `Keymap` efectivo y
  las tablas fijas `TASK_LIST_KEYS`, `TASK_MODAL_KEYS`, `TASK_DETAIL_KEYS`,
  `REVIEW_KEYS`, `TREE_KEYS`, `SEARCH_KEYS`, `NAV_KEYS` y `HINT_KEYS`; al
  cerrarse conserva el estado de `nav` si estaba activo.
- `picker` (`picker.rs`): estado y entrada del selector modal (`Picker`,
  `PickerList`, `PickerContent::{Palette, Files}`, `MAX_ROWS` = 200,
  `VISIBLE_ROWS` = 12 y consulta de hasta 200 caracteres sobre `LineEdit`).
  Mantiene el `FuzzyIndex`, la lista `first` de elementos mostrados al inicio
  con la consulta vacía (`fill_empty`), la función `clean` (`with_clean`, como
  `split_line_suffix` para separar `:línea` sin alterar la búsqueda), el
  conjunto previo `matched` para filtrar solo sobre lo que ya coincidía cuando
  `FuzzyQuery::narrows` es cierto, selección circular con `move_by`, scroll por
  rueda con `scroll_by`, y `open_palette`, `close_picker` (cancela en el
  reactor cualquier listado de archivos en curso), `picker_input`,
  `picker_submission` y `submit_picker` (ejecuta la paleta o guarda en
  `recent_files` y llama a `open_in_editor`).
- `palette` (`palette.rs`): armado de entradas y ejecución de la paleta de
  comandos (`PaletteEntry`, `PaletteTarget`). `palette_entries` reúne las teclas
  de la pantalla a la vista (`screen_entries`: lista de tareas, ficha de la
  tarea, visor de cambios, árbol de archivos o búsqueda en el código), las
  acciones de `app_actions` con
  su atajo efectivo (`action_entries`), las tabs del proyecto activo (fuera de
  vista global y
  visor), las tareas abiertas (`task_entries`) y los proyectos
  (`project_entries`); `palette_index` construye el índice, `entry_highlights`
  reparte los índices de resaltado entre etiqueta y detalle, y
  `run_palette_target` ejecuta la elección.
- `files` (`files.rs`): estado y listado de archivos del selector (`FilePicker`,
  `FilesState::{Loading, Ready { cut }, NoGit, Failed}` y `RecentFiles` en
  memoria hasta `MAX_RECENT` = 20 rutas por carpeta), apoyado en
  `hw_core::files`. `open_files` elige la carpeta con `choose_file_place`
  (visor, árbol o búsqueda abiertos → worktree o carpeta de la tarea abierta →
  raíz del proyecto activo) y lanza `git ls-files -z -c -o --exclude-standard`
  mediante
  `Reactor::run_command_with_limit` (`FILES_LIMIT` = 16 MiB, `FILES_TIMEOUT` =
  10 s); `files_command_done` parsea la salida con `FileList::parse`, antepone
  los recientes como `first`, arma el `FuzzyIndex` (midiendo su duración en
  `stats`) y usa `file_highlights` para repartir los resaltados entre nombre y
  carpeta.
- `tree` (`tree.rs`): estado y teclado del árbol de archivos (`TreeScreen`,
  `TreeMemory`, `TreeKey`, `tree_key` y `TREE_KEYS`), lectura de carpetas en cola
  (`read_folders`, `check_ignored`, `tree_command_done`), filtro de lo ignorado
  (`filter_ignored`), marcas de cambios (`read_tree_marks` y
  `TreeScreen::finish_marks`) y apertura en el editor (`tree_activate`).
  `App::open_tree`, `toggle_tree`, `drop_tree`, `prune_tree` y `refresh_tree` son
  los puntos de entrada (ver **Árbol de archivos**).
- `search` (`search.rs`): estado y teclado de la búsqueda en el código
  (`SearchScreen`, `SearchMemory`, `SearchRun`, `SearchRow`, `SearchKey`,
  `search_key`, `search_again` y `SEARCH_KEYS`), lanzamiento del proceso
  (`launch_search`, `resume_search`, `restart_search`), resultados
  (`search_command_done`, `set_results`, `apply`) y apertura en el editor
  (`open_search_hit`). `App::open_search`, `toggle_search`, `drop_search` y
  `prune_search` son los puntos de entrada (ver **Buscar en el código**).
- `editor` (`editor.rs`): apertura de archivos (`EditorOps`, `FilePlace`,
  `OpenRequest`, `NvimPane`, `NvimAction`), diagnóstico (`EditorState`,
  `EditorView`) e instalación de Neovim/LazyVim, apoyado en `hw_core::editor`.
  `open_in_editor` comprueba carpeta y archivo y despacha según
  `config.editor.program`:
  - **Neovim** (`open_in_neovim`): espera el `PATH` del shell de login si falta
    (`ensure_login_path` / `resume_editor`) y busca `nvim` (`find_program`).
    Guarda un socket por carpeta en `nvims` (`socket_path` en
    `std::env::temp_dir()` con forma `hw-nvim-<pid>-<n>.sock`, dentro del límite
    de 104 bytes de macOS): si el pane y el socket existen (`Reuse`), enfoca el
    pane y ejecuta `nvim --server <socket> --remote-expr` (`NVIM_REMOTE_TIMEOUT`
    = 2 s); si el pane existe pero el socket aún no (`Starting`), enfoca el pane
    y pide reintentar; si no hay instancia o `--remote-expr` falla
    (`editor_command_done` quita la entrada), abre una tab nueva en la tarea o en
    `Principal` del proyecto (`open_command_tab` / `open_nvim_tab`) con
    `nvim --listen <socket> [+<línea>] -- <archivo> && exit`.
  - **Zed** e **IntelliJ IDEA** (`open_in_app`): buscan la app en
    `app_search_dirs()` (`~/Applications` y `/Applications`) con `find_app` y
    lanzan `app_open_command` mediante `reactor.run_command` (`APP_OPEN_TIMEOUT`
    = 15 s): Zed con `<app>/Contents/MacOS/cli <raíz> <archivo[:línea]>` e
    IntelliJ IDEA con `open -na <app> --args <raíz> [--line <línea>] <archivo>`.
    Si `editor_command_done` recibe un error de `InFlight::App`, registra un
    aviso en el log y muestra un toast. Si falta `nvim` o la `.app`,
    `open_editor_settings` abre `Section::Editor` con un toast.
  - **Diagnóstico e instalación**: `diagnose_editor` (`diagnose_state`)
    resuelve `EditorState` (`Reading`, `AppFound`, `AppMissing`,
    `NvimMissing { brew, tools }` y `NvimReady { config, brew, tools }` leyendo
    `$XDG_CONFIG_HOME/nvim` o `~/.config/nvim`). Se calcula sin vigilar nada ni
    usar timers: solo al entrar a `Section::Editor` (`open_settings_in`,
    `select_settings_section`), al cambiar de editor mientras está abierta
    (`apply_config`, más `resume_editor` cuando llega `login_path_ready`) y al
    abrir un archivo si falta el editor (`open_editor_settings`).
    `install_command` arma la orden de Homebrew para `neovim` (si `NvimMissing`
    con `brew`) o la de LazyVim (si `NvimReady` con `NvimConfig::None` y `brew`
    o sin herramientas faltantes; nunca toca `NvimConfig::Custom`), y
    `run_editor_install` cierra el modal y la corre a la vista en una terminal
    nueva (`open_command_tab` o `add_tab` en `home`).
- `find` (motor, lógica pura) y `find_bar` (estado de la barra ⌘F y sus
  pasadas): búsqueda en el scrollback (ver **Búsqueda**).
- `settings` (`settings.rs`): estado del modal ⌘, (`SettingsModal` con `section`,
  `focus`, `scroll`, `max_scroll`, `reveal`, `error` y `menu` (`ChoiceMenu`),
  más `profile`, `agent_memory` y `armed` para el perfil que se edita y
  `project`, `draft` y `command` para el proyecto, además de
  `App::settings_section` para conservar la última sección), secciones
  `Section` (`Agentes`, `Tareas`, `Proyectos`, `Editor`, `Apariencia`, `Avisos`,
  `Atajos`, `General`),
  tabla `SETTINGS` de las 53 opciones —10 interruptores, 8 números, 9 textos, 12
  listas, 1 límite, 3 colores, 8 botones y 2 bloques informativos— (`Setting`,
  `Control::Toggle`, `Control::Number`
  con `NumberSpec`, `Control::Text` con `TextSpec` (`get`, `check`,
  `placeholder`), `Control::Choice` con `ChoiceSpec` y `ChoiceOptions`
  (`Fixed`, `Profiles`, `RefinerProfiles`, `ReviewerProfiles`, `Agents`,
  `Efforts`, `Fonts`, `Projects`, `Commands`), `Control::Limit` con
  `LimitSpec`, `Control::Color` con `ColorSpec`, `Control::Button` y
  `Control::Info` con `InfoSpec`, que `view/settings.rs` ajusta al ancho con
  `wrap_info_lines` y recorta al desplazarse con `visible_info`, incluidos
  `[roles] task`, `[roles] reviewer`, `[tasks] allow_task_commands`,
  `[tasks] worktree`, `[tasks] worktrees_dir`, `[tasks] base`,
  `[tasks] remote`, `[tasks] max_agent_tasks`, `[colors] background`,
  `[colors] foreground`, `[colors] accent`, `font_family`, `new_tab_cwd`,
  `option_as_alt` y las filas de `PROJECT_TABLE`; `Section::Editor` usa la
  tabla `"editor"` con `program`, `status` como `Control::Info` desde
  `EditorView`, y los botones con confirmación `install` e `install_lazyvim`
  visibles según `EditorState` e `install_command`, sin bloquearse ante un
  error en `config.toml` según `setting_blocked_by_config_error`;
  `Section::Shortcuts` no tiene entradas en `SETTINGS`, sino
  que es de solo lectura y `draw_settings_shortcuts` en `view/settings.rs` arma
  sus grupos con `shortcuts::sections` y `shortcuts::agent_key_sections`),
  `SettingsView` (la configuración guardada más el perfil que se edita, los
  esfuerzos de su agente y `project: Option<ProjectView>` vía
  `project_settings_view`; de ella leen todas las filas, las de tabla
  `PROFILE_TABLE` cambian ese perfil con `save_profile_setting`, y las de
  `PROJECT_TABLE` actúan sobre el proyecto elegido con `save_project_setting` y
  `press_project_button` para guardar en `projects.toml` y no quedan bloqueadas
  si `config.toml` es inválido según `setting_blocked_by_config_error`),
  campo en edición (`FieldEdit`, sobre `LineEdit`),
  `section_items` (las filas visibles: el nombre, el esfuerzo y el borrado
  dependen del perfil, las de `PROJECT_TABLE` dependen de `ProjectView`, y
  `keep_focus` conserva el foco cuando cambian),
  `config_error_summary`, guardado atómico en `config.toml` con
  `save_setting` (relee con `update_config_file`, escribe con `config::set_value_in` o `remove_key_in`, y
  aplica con `App::apply_config`, que comparte con `reload_config` para rehacer
  solo lo que cambió) y navegación por teclado (`settings_input`, que recibe
  también el texto de la tecla y, con un campo en edición, decide mediante
  `decide_edit_input`, o mediante `decide_shortcuts_section_input` en
  `Section::Shortcuts`; con el modal abierto ninguna tecla llega al pane). Los
  agentes (`Registry::names`) y las fuentes (`hw_render::monospaced_families`,
  ~20 ms la primera vez) se leen la primera vez que hacen falta, nunca al abrir
  el modal ni al dibujar. La lista abierta (`ChoiceMenu`) se dibuja en su propia
  capa con `draw_settings_menu` y se ubica con `menu_rect` (`view/settings.rs`),
  los altos del modal crecen con `ui_font_size` (`ui_factor`), y
  `section_row_height` reparte el alto de las secciones para que quepan con la
  letra grande.
- `projects` (`projects.rs`): almacén `Projects` (cargado al arrancar en `App`
  con `Projects::load(paths::projects_file(), paths::recipes_dir())`), que guarda
  en memoria `ProjectsFile` (`projects.toml`), su `mtime`, posible `error`, la
  caché de recetas `recipes` (`load_recipes` en el primer `diagnose`) y el
  mapa `diagnoses` por raíz de proyecto. `Projects::detected` cuenta las
  sugerencias solo cuando no hay error ni decisión guardada (`commands(root)` es
  `None`), para mostrar `Hit::ProjectChecks` en `view/task_list.rs`.
  `ProjectView` (`ProjectState`: `Undecided | Redetected | Verified |
  NotVerified`, donde `pending()` es cierto en `Undecided` y `Redetected`) y
  `Draft` (`SettingsModal.draft`) separan qué espera aprobación y qué se guarda
  al momento: mientras `pending()` sea cierto (proyecto sin decidir o tras
  pulsar «Detectar» vía `redetected`), `with_field`, `with_new_command` y
  `without_current` quedan en `Draft` (`DraftOutcome::Keep`, `needs_approval:
  true`) hasta que `approve` valida los comandos y guarda en `projects.toml`; en
  un proyecto ya decidido (`!pending()`), `with_field` y `without_current`
  devuelven `DraftOutcome::Save` y guardan al momento si todos los comandos son
  válidos (un comando nuevo vacío o un campo inválido quedan en `Draft` con
  `needs_approval: false` hasta completarse o quitarse), mientras que
  «No verificar» (`skip`) guarda `[]` al momento y «Aprobar» (`approve`) guarda
  la lista validada y limpia el borrador. El disco se lee al arrancar
  (`Projects::load`), al ganar el foco (`WindowEvent::Focused(true)` en `app.rs`
  llama a `check_projects_changed` → `reload_if_changed`, y a
  `refresh_active_diagnosis`), antes de guardar (`save_commands` llama a
  `reload_if_changed`), al cambiar de vista en la lista (`after_layout_change`
  en `panes.rs` llama a `refresh_active_diagnosis`, solo en lista de proyecto
  sin `dashboard`, sin error y sin decisión guardada) y al abrir la sección
  «Proyectos», cambiar de proyecto o pulsar «Detectar» (`open_settings_in`,
  `select_settings_section`, `save_project_setting` `"edit"` y
  `press_project_button` `"detect"`); nunca se lee el disco ni se diagnostica
  al dibujar.
- `verify` (`verify.rs`): estado y ejecución asíncrona de las verificaciones de
  una tarea (`VerifyOps` en `App`, `Verifications`, `start_verification`,
  `verification_ended`, `deliver_held`, `cancel_verification` y
  `forget_verification`), apoyado en `hw_core::verify`,
  `Reactor::run_command` / `run_command_tail` y registros en `verify/<id>/`
  (ver **Verificación de una tarea**). Al pasar con comandos aprobados,
  `verification_ended` llama a `review_after_verified` (y cancela o limpia el
  revisor al omitir, fallar u olvidar).
- `verify_gate` (`verify_gate.rs`): puerta de `hw task done` (`Gate`,
  `DONE_WAIT` de 90 s, `Delivery` y `delivery`), que guarda los clientes en
  espera diferida por el socket, retiene mensajes por tarea en `Held { kind:
  HeldKind, notified }` (`HeldKind::Failure(String)` para fallos no
  respondidos y `HeldKind::Review` con `hold_review` y `holds_review` para
  comentarios importantes del revisor, que `deliver_held` escribe en la terminal
  del agente), devuelve `Option<HeldKind>` en `take_held`, distingue con
  `mark_written` / `take_written` si un turno nuevo lo empezó un mensaje escrito
  por la puerta o la persona (`apply_new_work` en `panes.rs`, que también
  limpia `review_used` y `review_pending` y pide `cancel_review` cuando empieza
  la persona) y expone `is_written` para `hw task wait`.
- `verify_view` (`verify_view.rs`): lo que la fila y la ficha muestran de una
  verificación. Son funciones puras sin estado: `verify_badge` (`VerifyBadge`:
  `Running`, `Reviewing`, `Failed`, `Unverified`, `Unreviewed`; un `Passed` no
  añade etiqueta), `verify_lines` (`VerifyLine` con `VerifyTone`),
  `verify_actions` (`VerifyActions`: `run`, `skip`, `log`, `configure`) e
  `is_outdated` (compartida con `reviewer_view`). `view/task_list.rs` las usa
  para la fila y la ficha; `App::task_verify_actions` (`task_list.rs`) las
  alimenta con la fase, el resultado, el `TreeState` y los comandos del
  proyecto, y las teclas `t`, `s` y `g` solo actúan si su botón está disponible.
- `ci` (`ci.rs`): espera de los checks del PR sin timers propios (`CiOps` en
  `App`, `WAIT_SCRIPT`, `wait_spec`, `ci_step`) y su ciclo (`watch_new_ci`,
  `ci_command_done`, `ci_status_read`, `stop_ci`, `resume_ci`), y entrega de un
  fallo al agente (`ci_end`, `next_ci_log`, `deliver_ci`, `write_ci_failure`,
  `ci_agent_changed`, `request_ci_send`; ver **CI del PR**).
- `ci_view` (`ci_view.rs`): líneas de la sección «CI» de la ficha
  y cuándo se ofrece enviar el fallo (`ci_lines` y `can_send_ci` sobre
  `CiInput`), funciones puras sin estado.
- `reviewer_view` (`reviewer_view.rs`): lo que la fila y la ficha muestran de la
  revisión por otro agente. Son funciones puras sin estado sobre
  `ReviewerInput`: `reviewer_badge` (`VerifyBadge::Reviewing | Unreviewed`),
  `merge_badge` (prioridad `Running` > `Reviewing` > `verify.or(reviewer)`),
  `reviewer_lines` (sección «Revisión»), `criteria_lines` (sección «Criterios
  de aceptación») y `reviewer_actions` (`ReviewerActions`: `run`, `stop`,
  `skip: Option<bool>`). `view/task_list.rs` las usa para la fila, el resumen
  del panel global (`dashboard_summary`, donde `Reviewing` cuenta como
  trabajando) y la ficha; `App::reviewer_input` y `App::task_reviewer_actions`
  (`detail_reviewer_actions` en `task_list.rs`) deciden qué botones y teclas
  (`r` y `u`) están disponibles.
- `reviewer` (`reviewer.rs`): revisión en segundo plano por otro agente
  (`ReviewerOps`, `ReviewJob`, `Stage`, `review_after_verified`,
  `start_review`, `reviewer_command_done`, `finish_review`,
  `take_review_comments`, `write_review_comments`, `release_review`,
  `request_review`, `stop_review`, `toggle_skip_review`, `cancel_review`,
  `forget_review`, `sweep_review_copies` y `remove_review_copies_on_exit`),
  apoyado en `hw_core::reviewer` (ver **Revisión por otro agente**).
- `git_states` (`git_states.rs`): lectura en serie y caché del estado de Git
  por proyecto y tarea abierta sin timers (`GitStates`, `GitView`; ver **Git a
  la vista**).
- `ipc`: peticiones del socket que atiende la UI. `stats`: contadores de
  `hw stats`. `session_io`: guardado de la sesión y recarga de la config.
- `update`: búsqueda e instalación de actualizaciones en segundo plano por
  doble fork (`/bin/sh`), verificación al arrancar y al foco, `UpdateCheck` con
  vencimiento de 2 min, reintento automático cada 1 h, diálogo de confirmación
  (`UserEvent::UpdateInstallConfirm`), indicador en la barra de título y
  ayudante de reinicio (ver **Actualizaciones**).
- `view/`: la escena (`view/tabs` para la barra de tabs: `Todas las tareas` con
  `Session::dashboard`, `Tareas · <proyecto>` sin `+` en vista `List`, ni en
  tareas pendientes o terminadas mediante `show_new_tab_button` y
  `viewed_task_tab_block`, botón `← Tareas` —`Hit::BackToList` con tooltip
  resuelto desde `Action::TaskList`— al inicio en `Principal` y `Task`, más el
  título recortado de la tarea y el botón `Terminar` —`Hit::TaskFinish`,
  `finish_label`— en `Task` cuando hay al menos una tab; `view/sidebar` para el
  panel lateral y el rail de iconos, con la fila `Todas las tareas`
  —`Hit::Dashboard` y `dashboard_tooltip`— encima de `PROYECTOS` y la sección
  `AGENTES` —`AgentRow::task` y `agent_row_title` en `view/mod`—, donde el clic
  llama a `Session::focus_pane` para entrar en la tarea seleccionándola en la
  lista; panes; pantalla de proyecto vacío `draw_empty_workspace` cuando
  `Principal` tiene 0 tabs; `view/task_list` para la lista de tareas, el
  historial —`Hit::TaskListMode`— y la vista global agrupada por proyecto
  —`Hit::DashboardProject` y `dashboard_summary`—, con etiquetas
  `"preparando…"`, `"creando PR…"`, `"cerrando…"`, `"en el proyecto"` si no usa
  worktree y `"falta el worktree"` en color `blocked` si falta la carpeta, y la
  pantalla de detalle de una tarea sin tabs o terminada `draw_task_detail`, que
  usa `task_detail_buttons` y `task_new_tab_tooltip` para mostrar `Lanzar` /
  `Lanzar sin prompt` (`Hit::TaskLaunch`) en pendientes, `Iniciar agente`
  (`Hit::TaskOpenAgent`), `Nueva terminal` (`Hit::NewTab`) y `Terminar`
  (`Hit::TaskFinish`) en lanzadas sin tabs, `Relanzar` (`Hit::TaskRelaunch`) si
  falta el worktree, `"Preparando el worktree…"` mientras se lanza, o la ficha y
  `Abrir PR` (`Hit::TaskOpenPr`) en terminadas; barra de búsqueda; `view/nav`
  para la píldora del modo e insignias de hints; `view/settings`,
  `view/task_modal` y `view/shortcuts` para los modales; y overlays) y las
  heurísticas de títulos. `term_view` arma las filas de un pane con caché.
- `view/review` (`view/review.rs`): dibujo del visor de cambios (lista de
  archivos a la izquierda y diff con numeración y comentarios a la derecha),
  mensajes de estado vacío (`empty_message`), botones e hitboxes (`Hit::Review*`).
- `view/tree` (`view/tree.rs`): dibujo del árbol de archivos en el área principal:
  ruta con `~` y contador de archivos con cambios en el encabezado, filas con
  sangría, letra de cambio o punto en las carpetas con cambios, avisos de
  `note_text` (`Leyendo…`, `Vacía`, `No se pudo leer la carpeta` y el tope de
  5.000), barra de desplazamiento y pie con las teclas (`draw_tree`,
  `draw_tree_panel`, `Hit::TreePanel` y `Hit::TreeRow`).
- `view/search` (`view/search.rs`): dibujo de la búsqueda en el área principal:
  campo con el texto y los botones `.*` y `W` (`draw_search_field`), encabezados
  de archivo con su conteo (`count_label`, con `200+` en el tope), filas de
  resultado con la coincidencia resaltada (`visible_text`), mensajes de estado
  (`empty_text`) y pie con el conteo y el aviso de corte (`footer_count`). Usa
  `Hit::SearchPanel`, `Hit::SearchRow`, `Hit::SearchWord` y `Hit::SearchRegex`.
- `view/field` (`view/field.rs`): `draw_line_field` y `FieldText`, el dibujo del
  campo de una línea que comparten la búsqueda en el código y el selector de
  archivos (`view/picker.rs`).
- `view/note_editor` (`view/note_editor.rs`): dibujo en capa propia del modal
  para escribir un comentario sobre una línea, con la cita de la línea y el
  `TextArea`.
- `view/picker` (`view/picker.rs`): dibujo en capa propia del selector modal
  (`draw_picker`): fondo traslúcido (`Hit::PickerBackdrop`), tarjeta
  (`Hit::PickerCard`, `card_layout`), campo con `placeholder_text`, soporte de
  `preedit` y selección completa, mensajes de estado vacío (`empty_text`: carga,
  carpeta sin Git, error o sin resultados), filas visibles (`Hit::PickerRow`) con
  coincidencias resaltadas vía `draw_marked` (en archivos, nombre a la izquierda
  y carpeta a la derecha recortada desde la izquierda con `clip_left`), barra de
  scroll y pie con `footer_hint` y `footer_count` (añade `· lista recortada`
  si `cut` es cierto).
- Lógica pura con tests, sin ventana: `close_guard` (`CloseGuard`,
  `PendingClose`, `CloseCheck`), `places` (`Places`, `Place`), `actions::viewed_task_tab_block`,
  `tree` (`FileTree`, `ChangeMarks`, `parse_ignored`, `in_git_repo`, `tree_key`),
  `search` (`search_args`, `parse_results`, `search_key`, `search_outcome`),
  `view::hit_test`, `view::most_urgent`, `view::agent_row_title`,
  `view::workspace_drag_target`, `view/sidebar::{dashboard_tooltip,
  open_tasks_count, rail_agent_tooltip, sidebar_agent_tooltip}`,
  `view/tabs::{back_to_list_tooltip, show_new_tab_button}`,
  `view/task_list::{format_age, finish_label, task_detail_buttons,
  task_new_tab_tooltip, task_status_badge, task_row_status, wrap_words}`,
  `view/titles`, `view/find_bar::{bar_rect, covered_cells}`, `find`, las reglas
  de `find_bar` (`should_close`, `status_text`, `step_index`), `settings`
  (`step_focus`, `Section`, `Setting`, `Control`, `SETTINGS`, `section_items`,
  `config_error_summary`, `format_number`, `parse_number`, `step_number` y
  `color_value`),
  `task_list`
  (`TaskListState` con `ListScope`, `visible_rows`, `first_visible_row`,
  `request_delete`, `request_close`, `refresh_missing_worktrees` y
  `sync_context`, `session_task_groups`, `decide_launch`,
  `decide_task_detail_action`, `can_relaunch`, `task_detail_key`,
  `close_kind_for`, `neighbor_after_removal`, `main_tab_agent_status`,
  `TASK_LIST_KEYS` y `TASK_DETAIL_KEYS`), `task_close` (`pr_next`, `pr_body`,
  `base_branch`, `pr_step_command`, `pr_step_timeout`, `can_start_pr`,
  `close_args`, `close_outcome`, `close_block_reason`, `close_done_message`,
  `active_workdir`, `confirm_message`), `review` (`ReviewState`, `review_key`,
  `place_notes`, `step_note_delete`, `prune_seen`, `file_mark`, `review_base` y
  `REVIEW_KEYS`), `review_rows` (`visual_rows`, `number_digits`, `RowScroll`),
  `note_editor` (`NoteEditor`, `note_anchor`), `note_send` (`decide_send`,
  `ack_step`, `agent_pane`, `paste_and_submit`, `sent_label`),
  `view/review::empty_message`, `panes::command_owner`, `task_modal`
  (`TaskModal`, `ModalFocus`, `ModalOutcome` y `TASK_MODAL_KEYS`), `text_area`
  (`TextArea`, `AreaKey`, `AreaOutcome`), `nav` (`nav_step`, `nav_token`,
  `hint_labels`, `Hints`, `adjacent`), `shortcuts` (`sections`,
  `agent_key_sections`), `view/settings` (`layout_rows`, `menu_rect`,
  `section_row_height`, `swatch_color` y `ui_factor`, funciones puras del
  dibujo), `view/shortcuts`
  (`columns_for`, `distribute`), `verify` (`Verifications`, `VerifyRequest`,
  `VerifyAction`, `VerifyPhase`, `VerifyEnd`, `step_spec`, `approved_commands`
  y `verify_log_path`) y `reviewer` (`decide_auto`, `AutoReview`,
  `resolve_review_end`, `ReviewEnd`, `ReviewResolution`, `ReviewSave`,
  `parse_prepared`, `quote_at`, `failure_reason`, `reviewer_label`,
  `copies_root`, `copy_path`, `create_copies_root`, `prepare_spec`,
  `review_spec`, `cleanup_spec` y `sweep_spec`), `files` (`RecentFiles`,
  `file_highlights`, `choose_file_place`, `finish_files_picker`), `editor`
  (`find_program`, `socket_path`, `nvim_action`, `nvim_config_dir_from`,
  `diagnose_state`, `install_command`, `EditorView::status_text`,
  `EditorView::info_lines`) y `view/picker` (`card_layout`,
  `clip_left`, `count_text`, `placeholder_text`, `footer_hint`, `footer_count`,
  `empty_text`).

Al abrir carpetas (`hw CARPETA`, `hw open` o el servicio de Finder),
`App::open_folders` actualiza antes los directorios reales de los panes vivos
con `sync_pane_cwds` (`session_io`) y luego llama a `Session::open_folder`
(`hw-core/src/model.rs`). Esta calcula `project_root` (el repositorio git que
contiene la carpeta, sin subir más allá del home, o la propia carpeta): si ya hay
un proyecto con esa raíz lo activa —si no tiene terminales abre un tab nuevo en
`path`; si ya tiene terminales y coincide con la raíz no crea nada; si es una
subcarpeta, busca primero en ese proyecto un pane cuyo `cwd == path` (en
cualquier tab o split) y lo enfoca, o abre un tab nuevo con `cwd = path` solo si
no hay ninguno—; si no existe, crea un proyecto nuevo. En el arranque en frío
desde Finder, si `UserEvent::OpenFolders` llega antes de que `resumed` cree la
ventana (`window.is_none()`), `open_folders` guarda las rutas en
`pending_open` y `resumed` las aplica al final, antes del primer redraw,
trayendo la ventana al frente (`raise_window`).

## Flujo de datos

```
 teclado/mouse ─► hw-ui ──Command──► Reactor (kqueue) ──write──► PTY ─► shell/agente
                    ▲                    │
                    │     Outbox         │ read 64 KB ─► vte ─► Term (FairMutex)
                    └──── wakeup ◄───────┘   (+ sync DEC 2026, eventos de Term)
                    │
       RedrawRequested ─► build_scene (caché por fila) ─► Metal (3 draw calls/capa)
```

- **Wakeup coalescido**: el reactor llama al waker una sola vez hasta que la UI
  vacía el outbox, así una ráfaga de salida genera un solo redraw.
- **Equidad**: como máximo 1 MB por pane en cada vuelta del reactor.
- **Panes ocultos**: se parsean (hace falta para detectar agentes), pero no se
  renderizan. Los procesos de panes restaurados se lanzan recién cuando el pane
  se ve por primera vez.
- **Ventana que no se ve** (tapada, minimizada o con las pantallas apagadas):
  no se renderiza ni se anima nada. AppKit no marca la ventana como ocluida
  cuando se apagan las pantallas, así que la UI escucha
  `NSWorkspaceScreensDidSleep/DidWake`.

## Fallos

- Con `panic = "abort"`, un hook escribe en `heavyweight.log` el hilo, la ubicación y
  el mensaje de cualquier panic antes de que el proceso aborte.
- Si el poller del reactor falla, el reactor emite `ReactorEvent::Fatal` y se
  detiene. La UI guarda la sesión, muestra un aviso y se cierra; al salir el
  proceso se cierran los PTY y los shells reciben SIGHUP.

## Procesos y PTY

- PTY propio (`hw-term/src/pty.rs`): `openpty` + `Command`, con `setsid` y
  `TIOCSCTTY` en el hijo. No usa el módulo `tty` de alacritty_terminal: no abre
  pipes de señales y un `TIOCSWINSZ` que falla solo queda en el log.
- Cada pane exporta `TERM_PROGRAM=Heavyweight`, `HEAVYWEIGHT_PANE_ID` y
  `HEAVYWEIGHT_SOCKET`, y durante la 1.1 también `VORD_PANE_ID` y
  `VORD_SOCKET` con los mismos valores: los hooks instalados por Vord llaman
  al binario 1.0, que solo lee `VORD_*`, y reportan por el mismo IPC.
  `hw_core::env` lee `HEAVYWEIGHT_<X>` y, si falta, `VORD_<X>`. Al arrancar,
  la app quita `VORD_SOCKET`, `VORD_PANE_ID` y `HEAVYWEIGHT_PANE_ID` heredadas
  (lanzada desde un pane de Vord no debe tomar su socket) y conserva
  `HEAVYWEIGHT_SOCKET`.
- Con `shell = ""`, el hijo directo es el shell del usuario (`$SHELL` o, si
  no está, el de la base de usuarios) lanzado como shell de login con
  `argv[0] = "-<nombre>"` (`-zsh`), sin `/usr/bin/login` en medio: ahorra un
  proceso (~2,6 MB) por pane. Se definen `USER`, `HOME`, `LOGNAME`, `SHELL` y,
  si falta, un `PATH` mínimo que `path_helper` (en `/etc/zprofile`) completa.
  No hay mensaje "Last login" ni registro en `who`/`last`. Con `shell`
  configurado se lanza `SHELL -l`, y con `command`, `SHELL -l -i -c CMD`.
- Con `SpawnOptions.first_command` (usado para reanudar chats), se lanza
  `SHELL -l -i -c "<cmd>; exec '<shell>' -l"`: al terminar el comando, `exec`
  reemplaza el proceso por un shell de login conservando el mismo PID que
  esperan `has_foreground_process` y la detección de agentes.
- En todos los casos el PID del hijo directo es el del shell: la detección de
  agentes y `has_foreground_process` comparan el grupo en primer plano con él.
- La salida del hijo llega por kqueue (`EVFILT_PROC`). Al leer EOF o EIO, el
  master sale del poller (en modo Level giraría al 100 %), y si el hijo terminó
  antes de registrarse, el pane se cierra de inmediato.
- Cerrar un pane envía SIGHUP a la sesión y al grupo en primer plano; lo que
  siga vivo a los 3 s recibe SIGKILL.
- `PaneHandle` comparte el master con el reactor (`Arc<File>`) y un flag
  `alive`: la UI nunca consulta un fd cerrado ni un PID reutilizado.

## Comandos en segundo plano

- Sirve para ejecutar herramientas externas sin bloquear el hilo de la UI (por
  ejemplo `git` y `gh` para `fetch`, `worktree add`, `push` o creación de PRs),
  conservando los dos únicos hilos propios y costo cero en reposo.
- Se lanza con `Reactor::run_command(id, CommandSpec)` (`Command::RunCommand`)
  y se cancela con `Reactor::cancel_command(id)` (`Command::CancelCommand`, que
  ignora ids desconocidos). `CommandSpec` agrupa `program`, `args`, `cwd`,
  variables `env` extra sumadas al entorno heredado —del que `spawn_bg_command`
  quita antes toda variable que empiece por `HEAVYWEIGHT_` o `VORD_` mediante
  `app_env_names` (`hw_core::env::PREFIX` y `LEGACY_PREFIX`) para que los
  comandos no hereden el socket ni el id de pane de la app— y
  `timeout: Option<Duration>`.
- El hijo corre con `stdin` en `/dev/null`, `stdout` y `stderr` en pipes no
  bloqueantes registrados en el mismo poller kqueue (`PollMode::Level`, sobre
  un slot interno monotónico) y en su propio grupo de procesos
  (`process_group(0)`).
- Cada stream (`stdout` y `stderr`) acumula como máximo `MAX_COMMAND_OUTPUT`
  (1 MiB) con `run_command`; el excedente se sigue drenando (hasta
  `MAX_READ_PER_TURN` por vuelta para mantener equidad con los PTY) y se descarta
  marcando `truncated = true`.
- `Reactor::run_command_with_limit(id, spec, max_output)` (`Command::RunCommand`
  con otro tope en lugar de `MAX_COMMAND_OUTPUT`) sirve para salidas más
  grandes sin subir el límite general: la lista de archivos de un repo de
  100.000 archivos ocupa unos 6 MB, así que `files.rs` pasa `FILES_LIMIT`
  (16 MiB). Si aun así se alcanza el tope (`truncated = true`), `FileList::parse`
  descarta el último tramo incompleto tras `\0` y el selector muestra
  `· lista recortada`.
- Sin hilos ni timers nuevos: `Inner::next_deadline` solo incluye el `deadline`
  de los comandos en curso. Al vencer el plazo, al cancelar con
  `Command::CancelCommand`, en `Command::Shutdown` o al soltar `BgCommand` si
  el hijo no ha salido (`!exited`), se llama a `kill_process_tree(pid)` (si ya
  salió, `SIGKILL` a `-pid`): detiene con `SIGSTOP` al proceso raíz, recorre
  sus descendientes en anchura con `hw_term::proc::child_pids`
  (`proc_listpids(PROC_PPID_ONLY, …)`) deteniendo cada hijo con `SIGSTOP` para
  frenar nuevos forks, y envía `SIGKILL` tanto al grupo `-pid` como a todos los
  PID recogidos, matando incluso subprocesos que cambiaron de grupo de procesos.
- El fin del proceso se vigila con `EVFILT_PROC` (`ProcessOps::Exit`, más
  `child_already_exited` / `ESRCH` si salió antes de registrarse) y se recoge
  con `try_wait`/`wait` para no dejar zombies. Cuando el proceso terminó y ambos
  pipes llegaron a EOF (saliendo del poller), el reactor emite
  `ReactorEvent::CommandDone { id, code, stdout, stderr, truncated, timed_out,
  cancelled }` por el outbox con el mismo waker coalescido (UTF-8 con pérdida;
  `code: None` si lo mató una señal o si falló el lanzamiento, con el error en
  `stderr`).
- `Reactor::run_command_tail(id, CommandSpec)` (`Command::RunCommand` con
  `tail: true`, usado por las verificaciones) se diferencia de `run_command` en
  dos puntos:
  - **Guarda el final**: en `drain_cmd_pipe`, en lugar de conservar el primer
    1 MiB y descartar el resto, acumula la salida; al alcanzar `2 *
    MAX_COMMAND_OUTPUT` suelta el prefijo excedente, y al concluir en
    `maybe_finish_command` recorta a los últimos `MAX_COMMAND_OUTPUT` (1 MiB)
    marcando `truncated = true`. Así, en tests o compilaciones largas no se
    pierden los errores ni el resumen final.
  - **Termina con el proceso principal y avisa al grupo**: en
    `maybe_finish_command`, apenas sale el hijo principal (`exited`), drena una
    vez `stdout` y `stderr`, quita ambos pipes del poller sin esperar `EOF` y,
    si no había vencido ni se canceló, envía `SIGTERM` al grupo de procesos
    (`-pid`). Evita quedar colgado hasta el timeout si un comando dejó un
    subproceso en segundo plano con los pipes abiertos.
- `Reactor::run_command_until(id, CommandSpec, max_output)` (`Command::RunCommand`
  con `stop_at_limit: true`, usado por la búsqueda en el código) se diferencia de
  `run_command_with_limit` en lo que pasa al llegar al tope: cuando `stdout`
  alcanza `max_output`, marca `truncated`, quita el `deadline` y mata el proceso
  con `kill_process_tree` (o con `SIGKILL` a `-pid` si ya salió). El excedente se
  descarta. El resultado llega con `code: None`, `truncated: true` y el `stdout`
  hasta el tope. Una cancelación posterior se ignora (`stopped`), y `stderr` no
  dispara el corte. Lo cubren los tests `run_command_until_*` de
  `hw-term/src/reactor.rs`, que comprueban que el proceso y sus descendientes
  desaparecen.

### Lanzar una tarea

`App::launch_task` (`hw-ui/src/task_launch.rs`) prepara una tarea `Pending` (`!Task::is_launched`) sin otro lanzamiento en curso. Si `use_worktree` es `false`, no corre comandos git ni crea rama y pasa directo a abrir la tab principal en la raíz del proyecto; con `use_worktree = true`, encadena comandos en segundo plano en el reactor, sin timers ni hilos extra:

- **Caché del `PATH` del shell de login** (`probe_login_path`, timeout 10 s): la
  primera vez que se lanza una tarea o corre una verificación se consulta el
  `PATH` con `<shell> -l -c 'printf %s "$PATH"'` (tomando `config.shell`,
  `$SHELL` o `/bin/zsh`). Si falla o sale vacío se usa el `PATH` actual (o
  `/usr/bin:/bin:/usr/sbin:/sbin`) ampliado con `/opt/homebrew/bin` y
  `/usr/local/bin`. El resultado queda en caché en `Launches.login_path`; si
  se lanzan varias tareas mientras la consulta sigue en curso, comparten la
  misma ejecución y todas avanzan al terminar. Una verificación que llega antes
  de tenerlo (`ensure_login_path`) deja su comando en `VerifyOps.waiting_path`,
  y `login_path_ready` lo corre al terminar la consulta: así encuentra `cargo` o
  `node` aunque la app se haya abierto desde Finder y no se haya lanzado ninguna
  tarea. El revisor hace lo mismo: si la copia termina antes de tenerlo, el
  trabajo espera en `Stage::WaitingPath` y `login_path_ready` llama a
  `resume_waiting_reviews`.
- **Pasos de `git` y timeouts**: todos corren con `cwd` en la raíz del proyecto
  de la tarea y con el entorno `PATH=<login_path>` y `GIT_TERMINAL_PROMPT=0`:
  1. `Fetch` (timeout 60 s): `git fetch <remoto> <rama>` si `tasks.base` tiene
     forma `<remoto>/<rama>`; si no, se salta. Si falla o expira, muestra un
     toast y sigue con la copia local.
  2. `ListBranches` (timeout 15 s): `git branch --list --format=%(refname:short)`
     para elegir una rama única (`hw/<slug>`, con sufijo `-2`, `-3`, … si ya
     existe o está reservada por otro lanzamiento del mismo proyecto).
  3. `AddWorktree` (timeout 120 s): crea la carpeta padre bajo
     `tasks.worktrees_dir/<proyecto>/<slug>` y ejecuta `git worktree add
     --no-track -b <rama> <ruta> <tasks.base>`. Si falla la creación de la
     carpeta o el comando, muestra un toast y la tarea vuelve a quedar
     `Pending`. Si la tarea o su proyecto desaparecen antes de recibir el
     resultado, se descarta sin error.
- **Al finalizar y primer comando pendiente**: la tarea pasa a `Active` (con
  `branch`, `worktree`, `base` y `prompt_sent`), se agrega su tab en el
  worktree (`Session::add_task_tab`, que asigna `main_tab` también si la
  referencia previa ya no existe) y se guarda en `Launches.pending_first` el
  comando del agente (`App::task_agent_command`, con `task_prompt` cuando se pidió
  enviar prompt; si el agente no tiene `[launch]` en su manifest se muestra un
  toast). Enseguida,
  `start_task_session` llama a `App::ensure_spawned` (`hw-ui/src/panes.rs`) con
  `self.content_rect(self.main_rect())` —donde `Launches::take_first_command`
  (vía `choose_first_command`) consume `pending_first` con prioridad sobre
  `resume`—, de modo que el pane y el agente arrancan al lanzarse aunque la
  tarea no esté a la vista (lo mismo hace `finish_relaunch` cuando la tarea no
  tenía tabs). Si `!by_agent`, el proyecto de la tarea es el activo, no está
  `Session::dashboard` y está en vista `List` o `Task(id)`, cambia a
  `Task(id)`; en caso contrario (y siempre que `task.by_agent` sea `true`),
  mantiene la vista actual y avisa con un toast `"Tarea lista: <título>"`.
- **Worktrees faltantes, relanzamiento y apertura sin prompt**:
  `App::prune_task_list` (llamado al arrancar en `resumed` y en
  `after_layout_change`) sincroniza el contexto con `TaskListState::sync_context`
  y, una vez cada vez que se abre la lista o se cambia a un proyecto en vista
  `List` (sin timers), cuando `Task::use_worktree` es `true`, comprueba
  `Path::is_dir` sobre las tareas `Active` y `WithPr` que no estén lanzándose
  ni cerrándose (`refresh_missing_worktrees`), marcándolas en
  `missing_worktrees`. También se marca o limpia al comprobar la carpeta en
  `task_active_workdir` (`a`, `⌘T`, splits y `v`) y se limpia al relanzar,
  terminar, descartar o borrar. `App::relaunch_task` (`LaunchKind::Relaunch`)
  recrea el worktree faltante sobre su rama existente pasando por
  `start_launch_flow` (usa el `login_path` en caché o, si todavía no se
  resolvió, corre antes `ResolvePath` dejando la tarea en `waiting_path`,
  igual que el lanzamiento normal): corre `PruneWorktree` (`git worktree prune`,
  60 s; si falla solo deja un `WARN` en el log) y `AddExistingWorktree`
  (`git worktree add <ruta> <rama>` sin `-b` vía `git::worktree_add_existing_args`,
  120 s). Al
  terminar (`finish_relaunch`), limpia la marca de faltante, conserva estado,
  rama y PR, y si la tarea no tenía tabs abre una con `add_task_tab` y
  `App::task_agent_command` sin prompt; si no pasa a `Task(id)` avisa `"Worktree
  recreado: <título>"` (o `"No se pudo recrear el worktree: <detalle>"` si falla).
  En una tarea lanzada sin tabs cuyo worktree existe, `App::open_task_agent`
  abre la tab principal con `add_task_tab` y `App::task_agent_command` sin
  prompt.

### Refinar una tarea

`App::refine_task` (`hw-ui/src/refine.rs`) abre el refinador de una tarea
`Pending` sin worktree: `Session::add_refine_tab` crea una tab en la raíz del
proyecto (`workspace.root`) y apunta `Task.refine_tab` a ella, y
`Launches::set_first_command` guarda el comando. Si esa tab ya existe,
`show_open_refiner` solo la enfoca. No crea worktree ni rama.

- **Prompt e instrucciones**: `refine_prompt` (`hw-core/src/refine.rs`) arma
  `Refina esta tarea:` con `git::task_prompt`. `REFINE_INSTRUCTIONS` va como
  `instructions` del manifest y pide una sola entrega con `hw task propose`.
- **Comando de solo lectura**: `build_refiner_command` toma el agente, el modelo
  y el esfuerzo del perfil, pero no sus `args`. `protection` calcula `protected`
  (`protected_paths`: la carpeta del proyecto y su directorio `.git` compartido,
  también en worktrees y submódulos, con rutas canónicas) y `sockets`
  (`socket_paths`: el socket de la app y su ruta real). `LaunchSpec::refine_command`
  (`hw-core/src/launch.rs`) exige `[launch.refine]` (`can_refine`), expande
  `{protected}` y `{sockets}` en `settings` (sin rutas protegidas no hay comando)
  y arma `command` con el prefijo `command` si no hay `env` (así no entran alias
  ni funciones del shell), `args` con `{settings}`, `allow` de `[launch.refine]`
  solo si `allow_task_commands` y, al final, `model` y `effort`. No agrega los
  argumentos extra del perfil. `resume_refine_command` arma lo mismo con `resume`.
- **Entrega**: `hw task propose` (`crates/heavyweight/src/task_cli.rs`) envía
  `Request::TaskPropose`. `App::task_propose` (`hw-ui/src/ipc.rs`) llama a
  `proposal_for`, que exige que el pane sea del refinador (`refine_task_of_pane`),
  que la tarea esté `Pending` y que no se esté lanzando. `Proposal::new`
  (`hw-core/src/task.rs`) guarda `what`, `how`, `criteria` y `created`, y rechaza
  más de `MAX_DESCRIPTION_CHARS` (20 000) en total. Una propuesta nueva reemplaza
  a `Task.proposal`; la descripción no cambia.
- **Decisión**: `Task::accept_proposal` pasa `Proposal::text()` a `description`
  con `refine_description`, que guarda la anterior en `original` solo si aún no
  hay uno. `apply_edit` (modal, con `adjusting`) hace lo mismo al ajustar y quita
  la propuesta si es la que se abrió (mismo `created`). `discard_proposal` quita
  `proposal` y `restore_original` devuelve `original` a `description`. Las dos
  últimas se confirman en `hw-ui/src/refine.rs` con `CloseGuard`
  (`PendingClose::DiscardProposal` y `RestoreOriginal`, de dos pulsaciones).
  `launch_task` rechaza una tarea con `proposal`.
- **Conversaciones y borrado**: `record_resume` marca `Conversation.refine` si el
  pane es el refinador, con el perfil del refinador. `refiner_to_resume` reconoce
  al pane restaurado como refinador (por su tab o por su conversación), y
  `refiner_resume_command` lo arma en la raíz del proyecto. Al borrar la tarea,
  `kill_task_panes` cierra también su tab de refinador.

### Crear el PR

`App::create_pr` (persona) y `App::request_pr` (agente vía IPC `Request::TaskPr`,
`hw-ui/src/task_close.rs`) suben la rama de una tarea lanzada con `use_worktree`,
`worktree` y `branch` (sin otro PR en curso ni otra operación en `task_busy`) y
crean el PR con comandos en segundo plano del reactor. Comparten el contador único
`App::next_command_id()` con `task_launch`, el cierre de tareas y el visor de
cambios; al llegar `ReactorEvent::CommandDone` en `hw-ui/src/panes.rs`,
`command_owner` elige primero `Launches`, luego `PrOps`, luego `CloseOps`,
`ReviewState`, `PrStates` y por último `MergeOps`.

- **Origen y respuesta diferida**:
  - Desde la UI (`App::create_pr`), usa `task.title` y `task.description`,
    `draft: false`, `existing: None` y `client: None`; muestra el toast
    `"Creando el PR…"` y la lista marca la tarea con `"creando PR…"`.
  - Desde el CLI (`App::request_pr`, `Request::TaskPr`), `can_request_pr`
    valida que la tarea esté lanzada, tenga rama propia (`use_worktree`) y no
    esté ocupada; toma `title` y `body` opcionales (respaldados por
    `task.title` y `task.description` vía `text_or`), fija `draft: true`,
    `existing: task.pr.clone()` y `client: Some(client)`. `App::ipc` devuelve
    `None` para diferir la contestación por el id del cliente en `TaskPrState`.
  - **Ningún camino deja al cliente sin respuesta**: los rechazos previos
    devuelven `Some(Response::error(...))` en `App::ipc`; una vez iniciado el
    flujo, tanto `PrNext::Fail` como todas las ramas de `PrDone` pasan por
    `pr_result` (que llama a `Reactor::ipc_reply(client, response)` si hay
    `client`, o a `toast` si es `None`), y si la tarea desaparece antes de
    terminar, `drop_pr` responde `Response::error("la tarea ya no existe")` al
    cliente pendiente.
- **Entorno y configuración**: todos los pasos corren con `cwd` en el worktree
  de la tarea, `git_env` sobre `Launches::effective_path()` (`login_path` en
  caché o `fallback_path`), y `remote` y `base` tomados de `config.tasks`.
- **Pasos y timeouts**:
  1. `Status` (15 s): `git status --porcelain`. Heavyweight nunca commitea; si
     hay cambios sin commitear o error, termina en `PrNext::Fail` (con mensaje
     adaptado según `by_agent`).
  2. `Ahead` (15 s): `git rev-list --count <base>..HEAD`. Exige al menos un
     commit nuevo respecto de `base`.
  3. `Push` (120 s): `git push -u <remote> <rama>`. Si la tarea ya tenía PR
     (`existing`), termina aquí en `PrDone::Updated` y responde `Response::Pr {
     ok: true, number, url, updated: true }` (o toast `"Rama subida al PR
     #<n>"`).
  4. `RemoteUrl` (10 s): `git remote get-url <remote>`. Si no es un remoto de
     GitHub (`PushedOnly`), responde error al cliente IPC indicando que la rama
     quedó subida (`toast` en el flujo de la persona).
  5. `GhCreate` (60 s): `gh pr create --base <base_branch> --head <rama> --title
     <título> --body <pr_body>` (con `--draft` cuando `draft` es `true`). Si
     crea el PR o detecta uno existente, la tarea pasa a `WithPr` con
     `PrInfo { number, url }`, guarda la sesión y responde
     `Response::Pr { ok: true, number, url, updated: false }` (más toast
     `"PR #<n> creado"` para la persona, o `"PR #<n> en borrador: <título>"` si
     vino por IPC). Si `gh` falla o falta y el remoto es de GitHub
     (`OpenCompare`), solo abre `compare_url` con `macos::open_url` cuando
     `client` es `None`; al cliente IPC le responde `Response::error(...)`
     indicando que la rama quedó subida y el error de `gh`.
- **Ver cambios y abrir el PR**: `v` (en la lista o en la vista sin terminales) y
  `Action::ReviewTask` (`⌘⇧V`) abren el visor integrado (ver **Visor de
  cambios y comentarios**). `App::open_task_pr` abre `pr.url` con
  `macos::open_url` o avisa `"La tarea no tiene PR"`.

### Git a la vista

`GitStates` (`hw-ui/src/git_states.rs`) y `hw_core::git_status`
(`crates/hw-core/src/git_status.rs`) leen el estado de Git de cada proyecto y
de las tareas abiertas visibles, sin timers ni hilos propios.

- **Comando principal (`GitStep::Status`)**: ejecuta `git status
  --porcelain=v2 --branch --untracked-files=all` (`git_status::status_args`) con
  `GIT_OPTIONAL_LOCKS=0`, `git_env(&self.launches.effective_path())` y timeout
  `GIT_STATUS_TIMEOUT` (10 s). `git_status::parse_status` exige
  `# branch.head ` y saca de ahí `GitStatus`: `branch` (`None` si está
  `(detached)`), `head` (`None` si `(initial)`), `upstream`, `ahead` y
  `behind` de `# branch.ab` (`parse_ab`), más `changed`, que cuenta líneas `1 `,
  `2 `, `u ` y `? ` (incluye archivos sin seguimiento e ignora `! `).
  `GitStatus::counters` formatea `±`, `↑` y `↓` omitiendo ceros (con tope
  `MAX_COUNTER` = `999+`) y `GitStatus::describe` los arma en palabras.
- **Ramas sin upstream (`GitStep::Unpushed`)**: los worktrees se crean sin
  upstream (`git worktree add --no-track`). Cuando `needs_unpushed_count` es
  cierto (`head.is_some()`, `upstream.is_none()` y `ahead.is_none()`) y la base
  no está vacía (`task.base` o `config.tasks.base` vía `task_base`), corre
  `git rev-list --count HEAD --not <base> --remotes` (`unpushed_args`). Cuenta
  los commits de `HEAD` que no están ni en la rama base ni en ninguna rama
  remota, y guarda el número (`git::parse_count`) en `ahead`.
- **Cola en serie**: `GitStates::next` solo entrega otro `GitTarget` cuando
  `in_flight` está vacío: corre un único comando a la vez. `GitStates::enqueue`
  no duplica carpetas ya presentes en `queue`, pero sí permite volver a encolar
  la carpeta que está `in_flight` por si cambió mientras corría. `refresh_git`
  poda con `retain` carpetas de proyectos o tareas cerradas, y prioriza el
  proyecto activo, el resto de proyectos y las tareas abiertas visibles
  (`visible_tasks`, `viewed_task` o `review.task`). `drain_reactor` despacha
  el resultado con `git_states.has_command` → `git_command_done`.
- **Cuándo se lee**: al arrancar (`resumed`) y al volver a la ventana
  (`WindowEvent::Focused(true)` → `refresh_git` en `app.rs`); al cambiar de
  vista o de tab (`after_layout_change` → `refresh_git_on_view_change`, que
  evita relanzar si `GitView` no cambió); cuando un agente deja de trabajar
  (`agent_changed` con `settled` → `refresh_pane_git` en `panes.rs`); al lanzar
  una tarea (`start_task_session` → `refresh_task_git` en `task_launch.rs`); y
  al terminar o descartar una tarea (`finish_close` → `refresh_git`) o crear o
  actualizar su PR (`pr_command_done` → `refresh_task_git` en `task_close.rs`).
  No hay timers ni vigilancia de archivos: un cambio hecho a mano en una
  terminal se ve en la siguiente de esas ocasiones.
- **Errores, timeouts y redibujo**: en `GitStates::finish`, si `git status`
  falla sin vencer ni cancelarse (por ejemplo, la carpeta no es un repositorio),
  quita la entrada de `known`. Si se agota `GIT_STATUS_TIMEOUT` o se cancela
  (o falta `# branch.head `), conserva el estado anterior sin avisar en la UI.
  `GitStates::store` compara `GitStatus` con el guardado en `known` y solo
  devuelve `changed = true` (y activa `self.needs_redraw`) si cambió.

### Estado del PR y merge

- **Modelo (`hw-core/src/pr.rs`)**: `PrStatus` guarda `phase` (`PrPhase::{Open,
  Closed, Merged}`), `draft`, `checks` (`PrChecks::{None, Pending, Passed,
  Failed}`), `changes_requested`, `approved`, `conflict` y `head` (`headRefOid`).
  `pr::view_args` pide `state,isDraft,reviewDecision,mergeable,statusCheckRollup,headRefOid`
  a `gh pr view`. En `parse_list`, los `CheckRun` con nombre se agrupan por
  `(workflowName, name)` conservando solo la ejecución con mayor `startedAt` (los
  `StatusContext` y los `CheckRun` sin nombre se evalúan sin agrupar), y
  `checks` resume esa lista (ver **CI del PR**).
  `PrStatus::need` devuelve `Option<PrNeed>` en orden `Merged` (si cerró
  mergeado) o, si está abierto, `ChecksFailed`, `ChangesRequested`, `Conflict`.
- **Consulta en segundo plano (`hw-ui/src/pr_status.rs`)**: `PrStates` mantiene
  `known`, `checked`, `queue` e `in_flight` sin timers. `App::refresh_pr_states`
  (llamado en `resumed`, `WindowEvent::Focused(true)` y `after_layout_change`)
  corre en cualquier vista, porque la barra lateral muestra los PR: encola
  primero `viewed_task()` si hay una tarea a la vista y luego el resto de
  tareas `WithPr` con PR cuya última consulta tenga al menos `PR_REFRESH_MIN`
  (60 s), y ejecuta un único `gh pr view` por vez (`GH_PROMPT_DISABLED=1`,
  timeout `PR_STATUS_TIMEOUT` de 20 s). `recheck_pr` encola saltando el mínimo
  de 60 s tras `PrDone::Created | Updated` (y tras `MergeNext::Queued | Fail`).
  Si `gh` falla o la salida no es válida, registra en `debug!` y conserva
  `known` sin avisar en la UI.
- **Orden, columna PR y botones (`hw-core/src/task.rs`, `view/task_list.rs`)**:
  `list_rank` ordena las tareas abiertas de `0` a `10`: `Blocked` (0), `ready`
  (1), `ChecksFailed` (2), `ChangesRequested` (3), `Conflict` (4), `Merged` (5)
  —los puestos 1–5 ceden si el agente está `Working`—, `DoneUnseen` (6),
  `Working` (7), `Active` (8), `WithPr` (9, con insignia `"PR cerrado"` cuando
  `phase == Closed`) y `Pending` (10). `pr_column` muestra `#<n>` más
  `borrador` y ` ✓` / ` ✗` / ` …` mientras `phase == Open`. `dashboard_summary`
  cuenta también `PR con problemas` (`ChecksFailed | ChangesRequested |
  Conflict`) y `mergeada`/`mergeadas`. `task_detail_buttons` agrega `Ver cambios`
  (`Hit::TaskReview`) en tareas lanzadas sin tabs y, cuando `offers_merge` es
  cierto (`WithPr`, sin merge en curso y `Open` o sin estado conocido),
  `Aprobar y mergear` (`Hit::TaskMerge`, también en `view/review.rs`).
- **Aprobar y mergear (`hw-ui/src/pr_merge.rs`)**: `request_merge` se dispara
  con `M` (en la lista o el visor) o `Hit::TaskMerge`. `can_merge` exige tarea
  abierta con `pr`, worktree activo, `!task_busy` y agente distinto de `Working`
  y `Blocked`. Usa `CloseGuard::confirm(PendingClose::Merge(id))` (3 s;
  `merge_confirm_message` antepone el conteo de `pending_notes` si hay
  comentarios sin enviar) y luego encadena en `MergeOps`:
  1. `Status` (`git status --porcelain`, cwd worktree, 15 s).
  2. `Head` (`git rev-parse HEAD`, cwd worktree, 15 s).
  3. `View` (`gh pr view`, 20 s): valida `PrStatus::merge_block(head, dirty)`
     (abierto, sin cambios sin commitear, `headRefOid == head`, sin conflictos,
     sin `changes_requested` y sin checks fallidos o en curso; permite `draft`).
  4. `Ready` (solo si `draft`; `gh pr ready <url>`, 60 s).
  5. `Merge` (`gh pr merge <url> --squash --match-head-commit <head>`, 60 s).
  6. `Confirm` (`gh pr view`, 20 s): si `phase == Merged`, guarda en `pr_states`
     y llama a `close_task(id, CloseKind::Close)`; si no, avisa que quedó en
     cola (`MergeNext::Queued`), deja la tarea abierta y llama a `recheck_pr`.

### CI del PR

- **Modelo (`hw-core/src/pr.rs`)**: `PrStatus::list` guarda un `PrCheck` por
  check (`name`, `workflow`, `state`, `url` y `external`), ordenado por
  `CheckState` (`Failed`, `ActionRequired`, `Cancelled`, `Running`, `Passed`,
  `Skipped`) y etiqueta. `PrChecks` es un resumen de esa lista. Los nombres se
  limpian y recortan, y `url` solo se guarda si es `https://`.
- **Espera sin timers (`hw-ui/src/ci.rs`)**: tras `PrDone::Created | Updated`,
  `watch_new_ci` lanza `WAIT_SCRIPT` con `Reactor::run_command` (sin timeout) y
  marca `Task::ci_watching`. El script termina cuando los checks terminan, y al
  recibir `CommandDone` la app relee el estado con `recheck_pr`. Mientras espera,
  la app no despierta: el costo es el proceso `gh`.
  - Modo `eventos`: `gh event listen` sobre `check_suite.status.changed` y
    `pull_request.state.changed` del PR. `gh` avisa en `stderr` cuando está
    conectado y pide leer el estado en ese momento; el script lo hace en ese
    aviso y en cada reconexión, para no perder un cambio anterior. Plazo de 2
    min tras subir commits (un proyecto sin CI deja de esperar) y de 1 h después.
    `gh` crea o reutiliza una suscripción por PR en la cuenta, que vence a las
    24 h; si no puede (límite de la cuenta), el script pasa a `consulta`.
  - Modo `consulta`: `gh pr checks --watch --interval 30`, si `gh event` no está
    o si queda en curso un `StatusContext` externo, que no emite eventos.
  - Tras subir commits, un resultado ya terminado se vuelve a leer a los 10 s,
    porque GitHub tarda en crear los checks del commit nuevo.
- **`PATH`**: `run_next_pr_status` espera a `ensure_login_path` y continúa en
  `login_path_ready`; sin eso, al abrir la app desde Finder no encontraría `gh`.
- **Decisión**: `ci_step(status, watching, settles)` devuelve `Stop` (el PR no
  está abierto), `Wait { poll }` (hay checks en curso), `Settled` (terminaron y
  la app los esperaba) o `Ignore`. `settles` es falso si la lectura empezó con
  una espera viva: así un estado viejo no cuenta como resultado del commit nuevo.
- **Frenos**: tres esperas seguidas de menos de 10 s (sin red, sin permisos)
  suspenden el reintento durante `PR_REFRESH_MIN`; se retoma con la siguiente
  lectura. `stop_ci` cancela la espera al terminar la tarea, y el reactor la
  mata al cerrar la app. `resume_ci` relee al arrancar los PR con
  `ci_watching`.
- **Ficha (`ci_view.rs`)**: `detail_sections` agrega «CI» después de
  «Verificación». Cada línea con enlace es un `Hit::TaskCheck { id, index }`
  (clic o hint) que abre el navegador. `refresh_pr_states` corre en cualquier
  vista y prioriza `viewed_task()` cuando hay una ficha o tarea a la vista.
- **El fallo vuelve al agente**: en `Settled`, `ci_end` decide entre `Passed`
  (`ci_failures` y `ci_sent` se limpian), `Person` (aviso: cancelados, checks que
  piden una acción o último intento), `Agent { attempt }` y `Nothing` (sin checks
  o fallo ya enviado para ese commit, `ci_sent`).
  - `next_ci_log` lee en serie hasta tres registros con `gh run view --job <id>
    --log-failed`. `hw_core::ci::job_ref` solo acepta enlaces de Actions del
    mismo host y repositorio que el PR; `clean_job_log` quita columnas, marcas de
    tiempo y colores, y `ci_message` aplica los límites de `failure_message`.
  - `deliver_ci` espera mientras la puerta retiene algo, haya una verificación o
    una revisión en marcha, y luego usa `held_delivery` como `deliver_held`:
    agente en reposo, en primer plano, con pegado entre corchetes y sin borrador.
    Antes de escribir compara el HEAD del worktree con el commit del fallo; si
    cambió, lo descarta.
  - `write_ci_failure` marca el turno con `Gate::mark_written`, quita `ready`,
    guarda `ci_sent` y suma `ci_failures`. Si el agente se cierra antes de
    empezar a trabajar, `ci_agent_changed` devuelve la tarea a como estaba.
  - `request_ci_send` (botón o `i` en la ficha) lo envía a petición de la
    persona: sin número de intento, sin comparar el commit y con confirmación si
    el agente no reporta su estado.

### Visor de cambios y comentarios

`App::open_review` (`hw-ui/src/review.rs`) abre el visor sobre una tarea abierta
(`ReviewTarget::Task`) cuya carpeta exista (`task_active_workdir`): si usa
worktree (`review_base`), compara contra el punto de separación (`--merge-base
<base>`); si trabaja en la carpeta del proyecto, compara contra `HEAD`.
`App::open_project_review` lo abre sobre la carpeta raíz de un proyecto
(`ReviewTarget::Project`, contra `HEAD`, con `base: None`), mediante
`Action::ReviewProject` (`⌘⌥V` o **Archivo → Ver cambios del proyecto**),
`Action::ReviewTask` (`⌘⇧V`) si no hay tarea abierta ni seleccionada en la
lista (`actions.rs`), o al hacer clic (o usar `f`) en la línea de Git del
proyecto en la barra lateral; `Action::ReviewProject` lo cierra si ya muestra
ese proyecto.

- **Vista por encima sin persistencia**: `Session::open_screen` fija
  `Session::screen: Option<MainScreen>` con `MainScreen::Review(target)`
  (`#[serde(skip)]`, no se guarda en disco) y `Session::close_screen` la limpia.
  Mientras está abierta, `Session::active_tab()` devuelve `None` (no se dibujan
  panes ni les llegan
  teclas, igual que con `dashboard`) y la barra superior (`view/tabs.rs`)
  muestra `Cambios · <título o proyecto>` (añadiendo ` · con los commits sin
  subir` si un proyecto tiene `base` activa).
- **Commits sin subir (`b`) y límites sin tarea**: con `b`
  (`ReviewKey::Commits`), `ReviewState::toggle_commits` alterna la vista entre
  `HEAD` y el punto de separación en proyectos o en tareas sin worktree
  (`own_base == false`): usa `GitStatus::upstream` o, si falta,
  `config.tasks.base` cuando `GitStatus::ahead` está definido. En tareas con
  worktree (`own_base == true`) los commits ya se ven siempre. Con
  `ReviewTarget::Project`, comentar, borrar, enviar o mergear (`c`, `↩`, `d`,
  `⌫`, `s`, `M`) muestran `NO_TASK_TOAST` y no actúan.
- **Comandos en el reactor y descarte de respuestas viejas**: `refresh_review`
  lanza dos comandos en paralelo vía `Reactor::run_command`, con
  `GIT_OPTIONAL_LOCKS=0` y un límite de `30 s` (`REVIEW_TIMEOUT`):
  1. `ReviewCmd::Changed`: `git diff --raw --numstat -z --no-ext-diff --no-textconv -M`
     (`--merge-base <base>` o `HEAD`).
  2. `ReviewCmd::Untracked`: `git ls-files --others --exclude-standard -z`.
  Al llegar ambos (`merge_lists`), fusiona y ordena `files`, conserva la
  selección por ruta si sigue en la lista y pide `ReviewCmd::File(file)` solo
  para el archivo elegido (`git --literal-pathspecs diff --no-color --no-ext-diff
  --no-textconv -M` o, si es `ChangeKind::Untracked`, `git diff --no-color
  --no-ext-diff --no-textconv --no-index -- /dev/null <ruta>`, aceptando código
  `1`). La salida del diff se corta a `1 MiB` (`MAX_COMMAND_OUTPUT`) marcando
  `FileDiff::truncated`. `ReviewState::begin` cancela en el reactor cualquier
  comando en curso del mismo tipo (`same_kind`), y `ReviewState::finish`
  descarta respuestas cuyo `id` ya no esté en `in_flight`
  (`ReviewStep::Ignored`); `prune_review` cancela todo (`cancel_all`) cuando la
  pantalla deja de ser el visor.
- **Nombres de función en encabezados**: al abrir el visor,
  `prepare_diff_attributes` escribe `diff-attributes` en la carpeta de
  configuración, solo si cambió: asigna cada extensión a su lenguaje de git
  (`diff_attributes`, en `hw-core/src/git.rs`) y termina con las reglas de
  `~/.config/git/attributes`. `function_name_args` pasa ese archivo y una regla
  propia para JavaScript y TypeScript con `-c`, solo al comando de
  `ReviewCmd::File` de un archivo con seguimiento, así que la configuración de
  git no cambia. Las reglas de la persona y `.gitattributes` tienen prioridad (si
  se define `core.attributesFile` en otra ruta, el visor no lo lee). Si el
  archivo no se puede escribir, el diff se lee sin esas reglas.
- **Saltos entre cambios**: `←` y `→` pasan de archivo (`ReviewKey::File`),
  mientras que `n` y `p` saltan al grupo siguiente o anterior de líneas
  agregadas o quitadas seguidas (`ReviewState::move_change`) y pasan de un
  archivo a otro: con `p` se entra por el último cambio (`enter_at_end`). Un
  archivo sin nada que mostrar (binario, solo renombrado o con error) no los
  traba: se ve su aviso y la pulsación siguiente sigue de largo. Mientras un
  archivo carga, las pulsaciones no hacen nada.
- **Abrir en el editor (`e` / `Hit::ReviewEdit`)**: `ReviewKey::OpenEditor`
  (`e`) y el botón `Editor` (`Hit::ReviewEdit` en `view/review.rs`, con hint `f`
  y oculto cuando el archivo es `ChangeKind::Deleted`) llaman a
  `App::open_review_file`: si el archivo se borró avisa sin abrir nada; si no,
  toma la carpeta de `file_place()`, registra la ruta en `recent_files` y llama
  a `open_in_editor` con la línea devuelta por `editor_line(diff, cursor)`
  (`new_line` de la línea actual o, en una línea borrada, la `new_line` más
  cercana hacia abajo o hacia arriba en el hunk, y si no hay ninguna,
  `hunk.new_start.max(1)`).
- **Cuándo se actualiza**: al abrir el visor, al pulsar `r`, al enfocar la
  ventana (`WindowEvent::Focused(true)` en `hw-ui/src/app.rs`) y cuando un pane
  sale de `Working` (`agent_changed` → `review_pane_settled` en
  `hw-ui/src/panes.rs`: en tareas, sus panes; en proyectos, los panes
  principales o de tareas sin worktree en la raíz del proyecto), sin timers ni
  vigilancia de archivos.
- **Filas cacheadas y resaltado en la línea**: `ReviewState::prepare_rows(cols)`
  envuelve el código y los comentarios mediante `review_rows::visual_rows` una
  sola vez por archivo, conjunto de notas y ancho en columnas (`rows_cols`).
  `view/review.rs` solo dibuja las filas visibles en `diff_window` y calcula
  ahí el resaltado dentro de la línea (`line_diff.rs` y `LineMarks` en
  `review_rows.rs`) emparejando líneas quitadas y agregadas contiguas; así no
  procesa archivos grandes por adelantado y omite el resaltado si las líneas no
  se parecen o alguna pasa de 2000 bytes.
- **Marca de visto (`FileMark`)**: antes de lanzar `ReviewCmd::File`,
  `run_review_command` guarda en `loading_mark` el `FileMark` del archivo
  (`kind`, `added`, `removed`, tamaño y fecha vía `symlink_metadata`), que pasa a
  `shown_mark` cuando llega el diff. Así `m` (`review_toggle_seen`) marca la
  versión mostrada aunque haya otra carga en curso y avanza al siguiente archivo
  sin ver. Las marcas viven en memoria en `App::review_seen` por cada
  `ReviewTarget`, `prune_seen` las quita al actualizar si cambió el `FileMark` o
  desapareció el archivo, y `prune_review` limpia los objetivos cerrados.
- **Comentarios (`Task::notes`)**: `hw-core/src/note.rs` define `ReviewNote`
  (`id`, `path`, `side: NoteSide::{Old, New}`, `line`, `quote`, `text`,
  `created`, `sent`, `reviewer: Option<Importance>`), `notes_message` y
  `reviewer_message`. Se guardan en `Task::notes` dentro de `tasks.json`.
  `NoteEditor` (`hw-ui/src/note_editor.rs`) ancla el comentario con
  `note_anchor` (`Old` en quitadas, `New` en agregadas o contexto) y usa
  `TextArea`; `place_notes` (`review.rs`) los intercala en el diff y oculta
  los ya enviados cuando la línea cambia:
  - Comentarios de la persona (`reviewer: None`): `"Comentario"`, `"Comentario ·
    la línea cambió"`, `"Comentario en la línea N · ya no está en el diff"` (al
    inicio del diff) y `"Enviado al agente"`.
  - Comentarios del revisor (`Importance::Important | Minor`): `"Revisor ·
    importante"` / `"Revisor · menor"` (añadiendo `" · la línea cambió"` si la
    cita difiere), `"Revisor · <importante|menor> · línea N"` cuando ya no están
    en el diff (`at: None`, mostrados arriba) y `"Revisor · <importante|menor> ·
    enviado al agente"` tras enviarlos.
  - Colores (`RowKind` en `review_rows.rs` y dibujo en `view/review.rs`):
    `RowKind::Comment` (pendientes de la persona y `Important` del revisor) usa
    `theme.blocked` (barra lateral, fondo `0.10` y cabecera; texto en
    `theme.text_bright`), `RowKind::CommentMinor` (pendientes `Minor` del
    revisor) usa `theme.accent` (barra, fondo `0.10` y cabecera; texto en
    `theme.text_bright`) y `RowKind::CommentSent` (enviados) usa
    `theme.text_dim`.
  - Borrado (`delete_note_target` y `step_note_delete` en `review.rs`): `d` o
    `⌫` borra en dos pulsaciones el pendiente más reciente en la línea actual
    (`off_diff_line: None`) o, si no hay ninguno en ella, el pendiente del
    archivo fuera de `diff_anchors(diff)` con mayor `(line, id)`
    (`off_diff_line: Some(line)`), avisando con su número de línea.
- **Envío al agente (`hw-ui/src/note_send.rs`)**: `agent_pane` busca el pane
  del agente priorizando `main_tab` y nunca usa `refine_tab`. `decide_send` decide entre `NoNotes`,
  `NoAgent` (no escribe nada en un shell), `Now(pane)` (`Idle` con
  `reported == true`), `Confirm(pane)` (`Idle` sin hooks: pide pulsar `s` otra
  vez vía `notes_confirm`) y `Wait` (`Working` o `Blocked`: encola la tarea en
  `App::notes_queue`). Antes de escribir, `send_notes` comprueba que el pane
  tenga proceso en primer plano (`has_foreground_process`) y activo
  `TermMode::BRACKETED_PASTE`, y envía `paste_and_submit(&message)` (pegado
  entre corchetes `\x1b[200~…\x1b[201~\r` sin `ESC`), marca las notas como
  enviadas y anota `(task_id, pane, ids)` en `App::notes_unconfirmed`. Al
  cambiar el agente del pane (`notes_agent_changed` / `ack_step`), si pasa a
  `Working` confirma la entrega limpiando `notes_unconfirmed`; si el agente se
  cierra o sale el pane antes de trabajar (`AckStep::Lost`), llama a
  `Task::reopen_notes` para devolver esas notas a pendientes; y si pasa a `Idle`
  reportado con tareas en `notes_queue`, envía automáticamente.

### Terminar o descartar

En la lista de tareas, `c` termina y `x` descarta la tarea seleccionada en dos
pasos: la primera pulsación arma `TaskListState::pending_close` y muestra el
toast de `confirm_message` (que incluye si la rama se conserva o se borra por
PR mergeado, y antepone `"El agente está trabajando: "` o `"El agente necesita
input: "` según `main_tab_agent_status`); la segunda llama a `App::close_task(id, kind)`
(`hw-ui/src/task_close.rs`) y cualquier otra tecla, o salir de la lista o del
proyecto, cancela. El botón `Terminar` (y `Action::FinishTask`) usa
`request_finish_task` con `CloseGuard::confirm(PendingClose::Task(id))` (3 s).
`close_block_reason` decide qué se puede hacer: terminar (`CloseKind::Close`)
vale para cualquier tarea abierta; descartar (`CloseKind::Discard`) exige
además que tenga carpeta de trabajo (`Task::has_workdir`; si está pendiente
avisa `"Usa ⌫ para borrar una tarea pendiente"`, y si no tiene carpeta avisa
`"Solo se pueden descartar tareas lanzadas"`). Ambas se rechazan con `"La tarea
tiene una operación en curso"` si se está lanzando, creando su PR o cerrándose.

- **Comando**: si tiene worktree, corre `git worktree remove <worktree>` (con
  `--force` al descartar), con `cwd` en la raíz del proyecto de la tarea,
  `git_env` sobre `Launches::effective_path()` más `LANGUAGE=en` (`close_env`,
  porque el resultado se reconoce por el texto de `git`) y timeout 60 s
  (`CLOSE_TIMEOUT`).
  Mientras corre, la tarea figura en `CloseOps` y la lista la marca con
  `"cerrando…"`. Si no tiene worktree (pendiente o `use_worktree = false`), no
  ejecuta `git` ni toca archivos.
- **Orden**: al terminar con worktree, primero corre `git` y solo si sale bien
  se matan los panes de todas las tabs de la tarea (`kill_pane`); al descartar
  (o sin worktree), primero se matan los panes y luego corre `git` si aplica.
- **Resultado** (`close_outcome`): si sale bien, la tarea pasa a `Closed` con
  `finished = Some(now)` y `outcome = Some(TaskOutcome::Done | Discarded)`, sin
  tabs y con `main_tab = None` (sale de la lista abierta y pasa al historial), se
  olvida en `Places::forget_task`, la selección pasa a la fila vecina, la vista
  del proyecto vuelve a `List` si estaba en esa tarea, se guarda la sesión y se
  avisa `"Tarea terminada: <título>"` o `"Tarea descartada: <título>"`. Si `git`
  falla, solo se muestra el error en un toast (al terminar con cambios sin
  commitear sugiere descartar). Si la falla es que el worktree ya no existe
  (`git::worktree_missing_error`), cuenta como éxito y además corre `git
  worktree prune` en la raíz, cuyo resultado solo va al log.
- **Ramas** (`CloseCmd::DeleteBranch` en `close_command_done`): al terminar
  (`CloseKind::Close`), si `pr_states` registra la tarea con
  `phase == PrPhase::Merged` y `!head.is_empty()` y la tarea tiene `branch` no
  vacía, tras quitar el worktree ejecuta `git update-ref -d refs/heads/<rama>
  <head>` (`git::delete_branch_args`, 60 s) en la raíz del proyecto; si la rama
  local apunta a otro commit, `git` se niega y se conserva (el resultado solo va
  al log). La rama remota no se toca. Al descartar (`CloseKind::Discard`) o sin
  PR mergeado, la rama local se conserva.
- Si la tarea o su proyecto desaparecen antes de recibir el resultado, se
  descarta sin error.

## Render

- `CAMetalLayer` con `maximumDrawableCount = 2`, `framebufferOnly` y vsync.
- Los shaders (`assets/shaders.metal`) van embebidos y se compilan al arrancar
  (~1 ms con la caché del sistema).
- Hay dos tipos de quads instanciados:
  - **Rect SDF** (48 B): fondos agrupados por tramo, islas redondeadas, bordes,
    cursor y arcos de caja (con recorte SDF).
  - **Glifo** (32 B): atlas R8 para texto y BGRA para emoji. El atlas crece en
    alto sin invalidar coordenadas y no guarda copia en CPU: al crecer, la
    textura vieja se copia a la nueva en la GPU (un buffer temporal en CPU, de
    hasta 8 MB, quedaba retenido por malloc). Al llegar a 8192 px de alto se
    reemplaza por uno vacío y sube la generación de glifos: la UI descarta sus
    cachés por fila y, si pasó a mitad de un frame, lo vuelve a armar.
- Los glifos se rasterizan con Core Text y con el suavizado nativo de macOS,
  usando un canal como cobertura.
- `hw_render::monospaced_families` consulta Core Text para listar las familias
  monoespaciadas utilizables (excluye las ocultas con prefijo `.`, las
  simbólicas y las que no mapean `i`, `M` y `0`), ordenadas por nombre.
- El dibujo de cajas y bloques (U+2500–U+259F) es procedural: no deja huecos
  aunque haya interlineado.
- Los glifos ASCII de los 4 estilos de terminal se buscan en una tabla directa,
  sin hash por celda.
- Cada pane tiene una caché de instancias por fila: solo se reconstruyen las
  filas que marca `Term::damage()`, y el pane entero cuando cambian geometría,
  foco, scroll, selección, fuente o tema.
- El resaltado de la búsqueda son rects translúcidos que se agregan después
  de emitir el caché del pane: quedan sobre el fondo de las celdas y bajo el
  texto (en cada capa los rects van antes que los glifos), y nunca reconstruyen
  filas.
- El modal de configuración (`⌘,`), el modal de nueva tarea (`view/task_modal`),
  el editor de comentarios (`view/note_editor`), la paleta de comandos (`⌘P`,
  `view/picker`) y el panel de atajos (`⌘?`) se dibujan en una `Layer` propia —y
  solo mientras están abiertos— después de `base` y `overlay`, sin timers ni
  animación. Hace falta una capa aparte porque dentro de cada capa el `Renderer`
  dibuja todos los rects antes que todos los glifos: en la misma capa, el texto
  del fondo o de `overlay` quedaría sobre el fondo y la tarjeta del modal (por
  lo mismo, si hay un toast activo mientras alguno está abierto, va en otra
  capa encima).

## Búsqueda

- ⌘F abre una barra (overlay arriba a la derecha del pane enfocado, sin
  reservar filas: eso cambiaría el tamaño del PTY). Hay una sola, en
  `App.find`, ligada a un pane; se cierra con Esc, al cambiar el pane enfocado
  o si el pane muere, y recuerda la consulta y el modo regex. Esc, además,
  deja la actual como selección simple del `Term` (sin copiarla).
- Todo corre en el hilo de la UI, bajo el lock del `Term` (el reactor espera):
  sin hilos ni timers nuevos. La búsqueda corre solo al abrir la barra, al
  escribir en ella, al alternar el modo regex, al navegar o con ⌘K; sin
  debounce. En reposo con la barra abierta no hay frames ni trabajo.
- El motor (`find.rs`) recorre el grid por línea lógica, siempre hacia la
  derecha y hasta la última celda no vacía, con las primitivas de
  `alacritty_terminal::term::search` (sin tocar `vendor/`): así evita dos
  fallos de la búsqueda global de vendor (coincidencias perdidas tras una celda
  ancha y solapadas hacia la izquierda). Smart case, escape del modo literal y
  `\b` ASCII son propios.
- Cada pasada tiene un presupuesto (`SCAN_BUDGET_CELLS`, 1,5 M celdas, ~8 ms) y
  un tope de 999 coincidencias. La de escritura cuenta de abajo hacia arriba
  desde un **origen fijo** (el final de la vista al abrir la barra, o tras un
  resize o ⌘K), elige como actual la primera por encima y, si no se ve o queda
  bajo la barra, desplaza la vista (`reveal_offset`). Así una consulta que
  desplazó la vista no cambia dónde empieza la siguiente. Si se agota el
  presupuesto sin actual, guarda un cursor de reanudación (estado `partial`,
  "↩ busca más atrás").
- Navegación (↩/⌘G hacia las más viejas, ⇧↩/⌘⇧G hacia las más nuevas): un paso
  local (`find::step`) desde la actual, o desde el cursor de reanudación si el
  paso anterior agotó el presupuesto, con vuelta en los extremos. No recuenta:
  el índice sube o baja de a uno (`find_bar::step_index`); dar la vuelta por
  arriba vuelve a 1 y, si se conocía el índice, fija el total; por abajo va al
  total si es exacto. Si se agota el presupuesto, el estado pasa a `partial` y
  el próximo ↩ sigue desde ahí.
- Salida nueva: `drain_reactor` marca la barra si su pane tuvo salida. Antes de
  usar la actual (al dibujar, bajo el lock donde se recalculan los tramos, y al
  empezar cada pasada) `FindBar::sync` aplica `find::content_shift` a la
  actual, al cursor de reanudación y al origen; si no se puede saber cuánto
  subió el contenido, se pierde la actual (las demás siguen resaltadas) y el
  origen pasa al final de la vista. El contador queda como estaba hasta la
  próxima tecla; el próximo paso recuenta con la nueva actual como origen.
- Resize (también el zoom de fuente, que hace reflow): `sync` recupera la
  actual por su índice desde abajo (`find::nth_from_bottom`, acotada por el
  presupuesto) si el contador era exacto; si no, se pierde. ⌘K con la barra
  abierta vuelve a buscar.
- Los tramos visibles se recalculan bajo el mismo lock solo tras una pasada o
  cuando `term_view::update` reconstruye el caché del pane (salida,
  desplazamiento, geometría); con el caché vigente se reutilizan.
- Si el DFA perezoso de vendor se rinde con una regex patológica, registra un
  WARN por línea: el logger del binario lo descarta y cuenta en
  `hw_ui::REGEX_TOO_COMPLEX`, y la pasada aborta ("Regex muy compleja").
- Con la barra abierta: ⌥⌘R alterna regex; los atajos con ⌘ o ⌃ del keymap van
  primero (⌘End baja al final); después la edición; ninguna tecla llega al
  pane. El IME confirma en la barra, su preedit se dibuja en ella y la ventana
  de candidatos se ubica en su caret.

## Buscador (`fuzzy.rs`)

- `hw_core::fuzzy` (`crates/hw-core/src/fuzzy.rs`) guarda el texto normalizado
  de todas las entradas (en minúsculas, sin tildes ni marcas combinantes)
  concatenado en un solo `String`, junto con un `Vec<Entry>` de rangos de bytes
  `(start, name, end)` donde `name` marca el inicio de la etiqueta o del último
  segmento tras `/`.
- `FuzzyQuery` divide la consulta por espacios en términos que deben coincidir
  todos, en cualquier orden. Cada término suma puntos según el nivel de
  coincidencia (`find_term`): prefijo del nombre (`1000`), contiguo en el nombre
  al inicio de palabra (`900`) o en medio (`800`), contiguo fuera del nombre al
  inicio de palabra (`600`) o en medio (`500`), y disperso —el tramo más corto—
  en el nombre (`300` menos la holgura, hasta `99`) o fuera de él (`100` menos
  la holgura); el puntaje total prioriza entradas más cortas
  (`total * 4096 - len.min(4095)`) y toma los `limit` mejores con
  `select_nth_unstable_by` antes de ordenarlos. `match_positions` devuelve los
  índices de carácter para el resaltado.
- Cuando la consulta se estrecha (`FuzzyQuery::narrows`, cada término previo es
  prefijo del nuevo), `PickerList` pasa `within` con las coincidencias previas
  (`FuzzyHits::all`) para filtrar solo lo que ya coincidía.
- Corre en el hilo de la UI, sin hilos ni timers: 100.000 rutas se indexan en
  unos 14 ms y una consulta completa tarda entre 2 y 12 ms (medido en release).

### Archivos y editor (`files.rs`, `editor.rs`)

- `hw_core::files` (`crates/hw-core/src/files.rs`): `FileList` guarda la salida
  separada por `\0` de `git ls-files -z -c -o --exclude-standard` (`LIST_ARGS`)
  en un único `String` y `Vec<(u32, u32)>`, descartando entradas vacías,
  carpetas terminadas en `/`, duplicados contiguos y el último tramo incompleto
  si `cut` es cierto; `FileList::index` construye un `FuzzyIndex` con
  `push_path`, `split_name` separa carpeta y nombre, y `split_line_suffix` /
  `line_suffix` extraen `:línea` positivo (admitiendo `:línea:columna` al
  limpiar el filtro).
- `hw_core::editor` (`crates/hw-core/src/editor.rs`): define `EditorProgram`
  (`Neovim` por defecto, `IntelliJ` y `Zed`). `nvim_command` arma
  `nvim --listen <socket> [+<línea>] -- <archivo> && exit` (con
  `git::shell_quote`), y `nvim_open_expr` arma la expresión Vimscript
  `execute(['drop ' .. fnameescape(...), ...])` con `call cursor(<línea>, 1)` y
  `normal! zvzz` cuando hay número de línea, escapando comillas simples para
  reutilizar una instancia abierta vía `--server … --remote-expr`. Para apps de
  macOS, `app_names` y `find_app` buscan `Zed.app` / `Zed Preview.app` o las
  variantes de `IntelliJ IDEA*.app`, y `app_open_command` construye el comando
  de Zed (`<app>/Contents/MacOS/cli <raíz> <archivo[:línea]>`) y el de IntelliJ
  (`open -na <app> --args <raíz> [--line <línea>] <archivo>`). Para el
  diagnóstico e instalación, `nvim_config` distingue `NvimConfig::{None,
  LazyVim, Custom}` (detectando `LazyVim` por `lazyvim.json` o `LazyVim/LazyVim`
  en `lua/config/lazy.lua`), `TOOLS` lista las herramientas opcionales
  (`tree-sitter-cli`, `ripgrep`, `fd`), `install_neovim_command` arma
  `brew install neovim ...` e `install_lazyvim_command` arma la instalación
  opcional de herramientas con `brew install` más el clonado de
  `https://github.com/LazyVim/starter` sin `.git` y el arranque de `nvim`.

## Árbol de archivos (`tree.rs`)

`App::toggle_tree` (`hw-ui/src/tree.rs`) abre o cierra `MainScreen::Files(target)`
sobre la carpeta de `App::file_place`, la misma que usa `⌘O`. `App::open_tree`
resuelve el `FilePlace` con `screen_place` (worktree de la tarea con
`task_active_workdir`, o `Workspace.root` si la carpeta existe), fija `in_git`
con `in_git_repo` (busca `.git` en la carpeta o en un padre) y crea el
`TreeScreen`.

- **Pantalla por encima**: `Session.screen` (`#[serde(skip)]`, en
  `hw-core/src/model.rs`) guarda la pantalla que tapa el área de terminales:
  el visor de cambios, el árbol o la búsqueda. `Session::open_screen` la fija y
  `Session::close_screen` la quita. Con una abierta,
  `Session::active_tab()` devuelve `None`, así que no se dibujan panes ni les
  llegan teclas. `view/mod.rs` dibuja el árbol en el área principal, y la barra
  superior muestra `Archivos · <título o proyecto>` (`screen_label` en
  `view/tabs.rs`).
- **Teclado**: `App::key` resuelve primero el keymap, así que `⌘⇧O`, `⌘←` y `⌘→`
  funcionan dentro del árbol. Después `tree_input` pasa la tecla a `tree_key`
  (las de `TREE_KEYS`) y consume las demás.
- **Lectura en cola**: `FileTree` (`hw-core/src/tree.rs`) guarda las carpetas
  abiertas (`open`) y el resultado de cada una (`FolderState::Listed` o
  `Failed`), y arma las filas (`TreeRow`, con `RowKind`). `to_read` pide la raíz
  y las carpetas abiertas cuyos padres también lo están. `read_folders` vacía la
  cola en el hilo de la UI, de a una carpeta; con Git espera el `check-ignore` de
  cada una antes de seguir. Lee con `read_folder` (`read_dir`; omite
  `.git` y los nombres que no son UTF-8; corta en `MAX_ENTRIES` = 5.000 y marca
  `Listing::cut`). Si `in_git` y la carpeta no está vacía, `check_ignored` lanza
  `git -c core.quotePath=false check-ignore -- ./<nombre>…` en esa carpeta
  (`ignored_args`, `IGNORED_TIMEOUT` = 10 s) por `run_tree_command`, que usa
  `Reactor::run_command_with_limit` (`TREE_OUTPUT_LIMIT` = 4 MiB, con
  `GIT_OPTIONAL_LOCKS=0`). `tree_command_done` llama a `TreeScreen::finish`, que
  filtra con `parse_ignored` y `Listing::remove_ignored` y sigue con la siguiente
  carpeta. Si `check-ignore` no sale con código 0 o 1, da timeout o se cancela, la
  carpeta queda sin filtrar y se registra un `WARN`. Una carpeta abierta con el
  teclado se lee primero (`queue_first`).
- **Marcas**: `read_tree_marks` lanza en la raíz `changed_files_args` y
  `untracked_files_args`, con `MARKS_TIMEOUT` = 30 s: los mismos comandos que
  `ReviewCmd::Changed` y `ReviewCmd::Untracked` del visor (ver **Visor de cambios
  y comentarios**). La base sale de `review_base`: `DiffTarget::MergeBase` en una
  tarea con worktree, `DiffTarget::Head` en lo demás. `TreeScreen::finish_marks`
  espera las dos respuestas y arma `ChangeMarks::new`, que marca cada archivo y
  todas sus carpetas padre. `begin_marks` cancela las lecturas anteriores. Sin
  `in_git` no se lanza ninguna.
- **Memoria por destino**: `App.tree_memory: HashMap<ReviewTarget, TreeMemory>`
  (en memoria, no se guarda en disco) conserva las carpetas abiertas y la fila
  seleccionada al salir (`drop_tree`). `open_tree` la vuelve a usar: la selección
  se busca al leer su carpeta y, si ya no existe, pasa a la fila más cercana
  (`FileTree::new`). `prune_tree`, llamado desde `after_layout_change`, suelta el
  árbol cuando la pantalla deja de ser `Files` de ese destino, y quita la memoria
  de los destinos que ya no existen (`review_target_alive`).
- **Cuándo se relee**: `refresh_tree` (encola las carpetas abiertas y llama a
  `read_folders` y `read_tree_marks`) se llama desde `open_tree`, desde
  `TreeKey::Refresh` (`r`), desde `WindowEvent::Focused(true)` en `app.rs` y
  desde `panes.rs`, vía `tree_pane_settled`, cuando un pane sale de `Working` y
  pertenece al destino. Sin timers ni vigilancia de archivos.
- **Historial**: `App::current_place` devuelve
  `Place::Screen(MainScreen::Files(target))` mientras el árbol está abierto.
  `show_screen` lo vuelve a abrir al recorrer `⌘←`/`⌘→`; si `open_tree` falla,
  `replace_current` deja el lugar de abajo sin rastro en el historial.
- **Editor**: `tree_activate` (`↩`, `e` o un clic en un archivo) registra la ruta
  en `recent_files` y llama a `open_in_editor` con `OpenRequest { place, file,
  line: None }`. En un enlace a una carpeta muestra el aviso «Es un enlace a otra
  carpeta».
- **Contador**: `stats.record_tree` mide, en el hilo de la UI, la lectura de cada
  carpeta y el procesado de las respuestas de `check-ignore` y de las marcas; no
  incluye el tiempo de Git. `hw stats` lo muestra como `tree_us_max`, y `reset_maxima` lo pone en
  cero con `--reset`.
- **Hilos y timers**: ninguno nuevo. Los comandos `git` corren en el reactor que
  ya existía; el dibujo (`view/tree.rs`) y el filtrado de lo ignorado, en el hilo
  de la UI.

## Búsqueda en el código (`search.rs`)

`App::toggle_search` (`hw-ui/src/search.rs`) abre `MainScreen::Search(target)` o,
si ya está abierta, selecciona el texto o la cierra (`search_again`). El destino
sale de `App::code_target` (`tree.rs`): la pantalla abierta, o `file_place`, la
misma carpeta que usa `⌘O`. `App::open_search` resuelve el `FilePlace` con
`screen_place`, suelta la búsqueda anterior, cierra la barra de `⌘F` (`close_find`)
y crea el `SearchScreen`.

- **Lógica en `hw-core/src/search.rs`**: `SearchQuery`, `search_args`,
  `parse_results`, `error_text` y los tipos `SearchResults`, `FileHits` y
  `LineHit`. `SearchTool::{Ripgrep, GitGrep}` identifica la herramienta. El tope
  por archivo es `MAX_PER_FILE` = 200.
- **Pantalla por encima**: `Session.screen = MainScreen::Search(target)`
  (`Session::open_screen`), con `Session::active_tab()` en `None`, y la barra
  superior muestra `Buscar · <título o proyecto>` (`screen_label`). `App::key`
  consulta `search_has_keyboard` (sin `tab_edit` ni barra `find`) antes del
  keymap. `search_chord` llama a `decide_search_chord`: primero da prioridad a los
  atajos con `⌘` o `⌃` del keymap (`cmd+left`, `cmd+f`, `cmd+shift+f`) y después a
  las teclas de la búsqueda (`search_key` → `SearchKey` → `search_input`). Las
  combinaciones `⌥⌘W` y `⌥⌘R` van a la búsqueda antes que el keymap
  (`is_search_toggle`). Con la
  búsqueda abierta, `⌘F` no hace nada: `open_find` necesita `focused_pane`, que es
  `None` mientras hay una pantalla.
- **Un solo proceso** (`SearchRun`, un `Option<RunningSearch>` con `id`,
  `tool` y `OnFinish::{Apply, Relaunch, Discard}`): cada cambio del campo llama
  a `search_edited` → `restart_search` → `SearchRun::restart`. Si no hay proceso,
  lanza uno; si lo hay, lo cancela (`RunStep::Cancel`) y lanza el siguiente al
  terminar (`OnFinish::Relaunch`). Vaciar el campo corta el proceso (`stop`) y
  vacía los resultados. `search_command_done`, llamado desde `panes.rs` cuando
  llega `CommandDone` con un id que `has_command` reconoce, aplica el resultado
  solo si el id es el vigente (`finished`); los demás se ignoran.
- **Lanzamiento** (`launch_search`): si `in_git_repo(root)` es falso, el estado
  es `SearchState::NoGit` y no corre nada. Si el `PATH` de login aún no llegó
  (`ensure_login_path`), queda `waiting_path` y `resume_search` lo lanza cuando
  llega. La herramienta es `rg` si `find_program` lo encuentra en
  `launches.effective_path()`; si no, `git`. Corre con `cwd` en la raíz,
  `git_env` más `GIT_OPTIONAL_LOCKS=0`, `timeout` `SEARCH_TIMEOUT` (30 s) y
  `Reactor::run_command_until` con `RESULTS_LIMIT` (1 MiB).
- **Argumentos y formato** (`search_args`): `rg` recibe `--no-config`,
  `--no-messages`, `--no-ignore-dot` (solo cuenta lo que ignora Git, no los
  `.ignore` de `rg`), `--hidden`, `--glob !.git`, `--null`, `--line-number`,
  `--no-heading`, colores fijos (la coincidencia en `38;2;1;2;3`),
  `--max-columns 500 --max-columns-preview` y `--max-count 200`; su salida es
  `ruta\0línea:texto`. `git grep` recibe `-c core.quotePath=false`, colores
  vacíos salvo `color.grep.match=#010203`, `grep --untracked -I -n -z
  --color=always` y `--max-count 200`; su salida es `ruta\0línea\0texto`. Las
  dos llevan `--ignore-case` cuando la consulta no distingue mayúsculas (smart
  case, `case_sensitive` en `find.rs`), y `rg` añade `--case-sensitive` en el
  otro caso; `git grep` no necesita flag. Las dos añaden `--word-regexp` si
  `word` y `--fixed-strings` salvo en regex. La regex es la de Rust en `rg` y
  `--extended-regexp` (POSIX extendida) en `git grep`: esa es la única diferencia
  de sintaxis entre las dos.
- **Lectura de la salida** (`parse_results`, `split_line`, `clean_text`,
  `line_hit`): quita los colores y guarda las marcas de coincidencia (`marks`); los
  tabuladores pasan a cuatro espacios y los controles se descartan. `line_hit`
  recorta el texto a `MAX_LINE_CHARS` (400) caracteres; si la coincidencia cae
  más allá de ese punto, la ventana empieza `CHARS_BEFORE_MARK` (40) caracteres
  antes de ella. También quita el aviso `[... N more matches]` de `rg`.
- **Topes y errores** (`search_outcome`): si `truncated`, `parse_results(cut =
  true)` descarta la última línea incompleta y `SearchResults.cut` activa el
  pie «hay más: afina la búsqueda». `FileHits::full()` (200 líneas) muestra
  `200+`. Sin `truncated`: `timed_out` da «tardó demasiado»; código 1 es sin
  resultados; otro código con `stdout` se parsea; sin `stdout` ni `stderr` es
  vacío; el resto usa `error_text` (prefijos `error: `, `rg: ` y `fatal: `).
- **Filas y selección** (`SearchRow::{File, Hit}`, `result_rows`): `set_results`
  elige la fila de `wanted` (`ruta`, `línea`) si aparece, o la primera
  coincidencia. `move_by` salta encabezados, `move_file` va al primer resultado
  del otro archivo y `window` mantiene visible la elegida con su encabezado.
  `open_search_hit` registra la ruta en `recent_files` y llama a `open_in_editor`
  con `OpenRequest { line: Some(line) }`.
- **Memoria** (`App.search_memory: SearchMemory`, con `text`, `word`, `regex` y
  `selected`): es una sola para toda la app, no por destino ni en disco. Se guarda
  en `drop_search`. `SearchScreen::new(…, fresh)`: con `fresh` (`⌘⇧F`) el texto
  queda seleccionado; con `fresh = false` (`show_screen` desde `⌘←`) no.
- **Historial y poda**: `Place::Screen(MainScreen::Search(target))` en `places.rs`
  (`show_screen` → `open_search(target, false)`). `prune_search`, desde
  `after_layout_change`, suelta la búsqueda cuando la pantalla deja de ser
  `Search` de ese destino; `drop_search` cancela el proceso.
- **Contador**: `stats.record_search` mide, en el hilo de la UI, la conversión de
  la salida y su aplicación (`search_outcome` más `apply`); no incluye el tiempo de
  `rg` ni de `git`. `hw stats` lo muestra como `search_us_max`, y `reset_maxima` lo
  pone en cero.
- **Dibujo**: `view/search.rs` (`draw_search`, `draw_search_field`) y el campo de
  `view/field.rs`.
- **Sin timers ni hilos nuevos**: el proceso corre en el reactor. El tope y el
  corte se comprueban al leer la salida, y no hay temporizador para relanzar: la
  siguiente búsqueda sale cuando termina la anterior.

## Agentes

Prioridad de las señales:

1. **Autorreporte** por hooks o CLI (`hw report`, `hw hook …`).
   `hw integration install claude|agy` instala los hooks de Claude Code
   (`SessionStart`, `UserPromptSubmit`, `PostToolUse`, `Notification`, `Stop`,
   `SubagentStart`, `SubagentStop`, `SessionEnd`) y de Antigravity CLI. Reemplaza los propios y los de Vord o
   GerTerm: entradas cuyo primer token es un ejecutable llamado `heavyweight`,
   `hw`, `vord` o `gerterm` seguido de ` hook ` (en agy, las claves
   `heavyweight` y `vord`). Antes de escribir deja una copia
   `*.json.heavyweight-backup`.
   En Claude Code, `UserPromptSubmit` (`hw hook prompt`) y `SessionStart`
   (`hw hook start`, solo cuando `source == "resume"`) envían `session_id` y
   `cwd`. El reactor emite `ReactorEvent::AgentSession` cuando cambia el id de
   conversación (sin repetir el mismo id) y `None` cuando recibe `Clear`
   (`SessionEnd`, p. ej. `/exit` o `/clear`). También se olvida si el agente
   sale (`Agent { agent: None }`).
   Los hooks de Antigravity mandan `conversationId` en todos sus eventos, y
   `hook_request` lo usa como sesión; si `rootConversationId` es otro, el evento
   es de un subagente: no cambia la sesión ni marca `idle`.
   `SubagentStart` (`hw hook subagent-start`) y `SubagentStop` (`hw hook subagent-stop`)
   leen `agent_id` del JSON de stdin y envían la petición nueva
   `Request::Subagent { pane, id, active }` (si la app abierta es anterior,
   responde error y `hw hook` lo ignora). Además, `hw hook stop` inspecciona
   `background_tasks` (`has_running_subagents` en `crates/heavyweight/src/main.rs`):
   si hay alguna entrada con `type == "subagent"` y `status == "running"`,
   reporta `AgentState::Working` en lugar de `Idle` (otros tipos, como
   `"shell"`, no cuentan). En la UI, `App::ipc_now` actualiza
   `AgentUi.subagents: HashSet<String>` (con tope `MAX_SUBAGENTS = 200`),
   `App::agent_changed` (`hw-ui/src/panes.rs`) lo vacía al pasar a
   `AgentState::Idle`, y `subagents_label` (`view/mod.rs`) formatea la cuenta
   para la barra lateral (`agent_status_meta` en `view/sidebar.rs`, p. ej.
   `working · 3s · 2 subagentes`) y la lista de tareas (`main_tab_subagents` y
   `task_row_status` en `view/task_list.rs`, sumando los de `task.main_tab`
   cuando la etiqueta es `"trabajando"`).
2. **Proceso en primer plano**: `tcgetpgrp` y luego `proc_pidpath` y `KERN_PROCARGS2`.
   Se identifica por (pid, ejecutable) porque `zsh -c` hace `exec` del agente.
   Si el líder del grupo es un wrapper (`node` con flags, `env VAR=… claude`,
   un script), se revisan los demás procesos del grupo, y se vuelve a
   identificar cuando muere el proceso detectado o cambia el grupo.
   `HEAVYWEIGHT_AGENT=<agente>` (o `VORD_AGENT`) en el entorno fuerza la
   identificación.
3. **Pantalla**: las últimas N líneas con texto (`screen_tail` descarta las
   vacías del final) contra los regex del manifest. `blocked`
   tiene prioridad y es estricto; `working` lo marcan "esc to interrupt" y
   similares; si no coincide nada, es `idle`.

La pantalla también corrige un `working` reportado por hooks si el manifest lo
pide, para los agentes que no avisan de todo: `prompts` reconoce un cuadro de
permiso (`blocked` hasta que desaparece, con `prompt_blocked`) e `interrupted`,
un turno cancelado con Esc (`idle` hasta el siguiente reporte). Un `blocked` que
mandó un hook no se toca, y sin esas listas no se lee la pantalla.

La evaluación se dispara como máximo cada 250 ms mientras hay salida, más una
vez al terminar la ráfaga. Un pane inactivo cuesta cero.

La UI agrega **listo sin ver**: un agente que pasa de working a idle en un pane
que no estás mirando queda en verde y suma al badge del Dock hasta que lo ves.

Cada agente puede definir cómo lanzarse y reanudarse en la tabla `[launch]` de su
manifest (`hw_core::launch::LaunchSpec`, en `crates/hw-core/src/launch.rs`, junto
al mapa `LaunchSpecs`): `command` y `prompt` son obligatorios, y `args`, `allow`,
`instructions`, `model`, `effort`, `efforts` y `resume` son opcionales (un
`[launch]` inválido descarta todo el manifest con un `WARN` en el log).
`LaunchSpec::start_command` recibe un `LaunchArgs` y arma `command`, `args`, `allow`,
`instructions`, `model`, `effort`, los argumentos extra y `prompt`;
`LaunchSpec::resume_command` arma `command`, `resume`, `args`, `allow`, `instructions`,
`model`, `effort` y los argumentos extra. Si el manifest no trae
`instructions`, al lanzar van al inicio del prompt; `note` se suma a ellas. Los marcadores
`{instructions}`, `{model}`, `{effort}`, `{prompt}` y `{session}` se sustituyen en su
lista: los argumentos con instrucciones o prompt van siempre entre comillas
simples (`git::shell_quote`), los demás solo si lo necesitan y `command` se
escribe tal cual. `Registry::load` (`crates/hw-term/src/agents.rs`) hace que un manifest
propio con el mismo `name` que uno incluido y sin `[launch]` herede el del
incluido; `Registry::launch_specs()` entrega los que lo tienen y
`App.launch_specs` (`hw-ui/src/lib.rs`) los carga una vez al arrancar (cambiar
un manifest pide reiniciar la app). De los incluidos, tienen `[launch]`
`claude.toml`, `antigravity.toml`, `codex.toml`, `opencode.toml` y `pi.toml` (los
demás abren un shell con `Agente no soportado: <valor>`), y un manifest propio
con `[launch]` permite usar un agente no incluido.

`[launch.refine]` (`RefineSpec`, dentro de `LaunchSpec::refine`) describe el modo
de solo lectura del refinador: `args` (con `{settings}`), `settings` (JSON con
`{protected}` y `{sockets}`) y `allow` (argumentos que autorizan
`hw task propose`). `LaunchSpec::can_refine` decide qué agentes se ofrecen como refinador;
hoy solo `claude.toml` lo trae. Se valida junto con `[launch]`.

`[launch.review]` (`ReviewSpec`, dentro de `LaunchSpec::review`) describe cómo
arranca el revisor en segundo plano: `args` (con `{prompt}`, `{instructions}`,
`{schema}` y, si `settings` no está vacío, `{settings}`), `settings` (JSON
opcional) y `permissions` (archivo JSON opcional de permisos, obligatorio si
`settings` usa `{permissions}`). `LaunchSpec::can_review` decide qué agentes
pueden revisar (`claude.toml` y `antigravity.toml`). `Config::reviewer_profile`
resuelve `[roles] reviewer` en `ReviewerProfile` (`Off`, `Missing`, `Unable`
o `Ready`), y `Profile::same_model` compara agente y modelo sin distinguir
mayúsculas.

`Task.profile` guarda el perfil elegido al crear la tarea; `None` significa «el
del rol en el momento de lanzar», y `missing_profile_notice` avisa si el elegido
ya no existe. El agente, el modelo, el esfuerzo y los argumentos salen de ese perfil
(`hw_core::profile::Profile`, en `[profiles.<nombre>]`).
`Config::task_profile_name` elige el nombre —el pedido, el de `[roles] task` o
`predeterminado`, el primero que exista— y `Config::profile` arma
«predeterminado» con `[tasks] agent` y `agent_args` si no está definido.
`resolve_profile` (`hw-ui/src/task_launch.rs`) separa además el modelo y el
esfuerzo escritos en los argumentos (`LaunchSpec::split_args`) cuando el perfil
no los trae; si el texto lleva comillas u otra sintaxis del shell, no lo toca.
`set_profile_in`, `remove_profile_in` y `rename_profile_in`
(`crates/hw-core/src/config.rs`) editan esas tablas sin perder el resto del
archivo.

Codex no tiene integración instalada: sus hooks van en `args` con `-c`, solo en
los agentes que lanza Heavyweight, y llaman al binario de la app abierta (`{hw}`,
`hw_binary()` y `hook_binary`). Codex pide revisarlos una vez; Heavyweight no
usa la opción que se salta esa revisión.

OpenCode recibe un plugin (`assets/integrations/opencode.js`, incluido en el
binario): `prepare_integration` lo escribe en `paths::integrations_dir()` solo si
cambió, y `[launch.env]` lo suma a los plugins de la persona con
`OPENCODE_CONFIG_CONTENT`. El plugin llama a `hw hook` con la sesión, los
permisos pendientes y los subagentes, y agrega `HEAVYWEIGHT_INSTRUCTIONS` al
prompt de sistema de la conversación principal. Sin el archivo se omiten esas
variables y el agente arranca igual, sin instrucciones ni conversación. Pi usa el
mismo mecanismo con una extensión (`assets/integrations/pi.ts`, con `-e`) y
recibe las instrucciones con su propia opción. Como no pide permisos, su
`warning` se ve en `⌘,` al elegirlo.

`[launch.permissions]` es para agentes cuya opción de permisos reemplaza los de
la persona, como `agy --settings`: `prepare_permissions`
(`hw-ui/src/task_launch.rs`) lee sus ajustes, `launch::merge_permissions` suma
las reglas de `hw task` a `permissions.allow` conservando `deny`, `ask` y lo que
no conoce, y el resultado se escribe en `paths::integrations_dir()` con permisos
0600, solo si cambió. Si algo falla no se pasa la opción: es preferible que el
agente pregunte a perder una regla `deny`.

Para las tareas, `App::task_agent_command` (`hw-ui/src/task_launch.rs`) y la
reanudación en `hw-ui/src/panes.rs` pasan a `LaunchSpec::start_command` y
`LaunchSpec::resume_command` las instrucciones de cierre
(`git::task_instructions`) y `config.tasks.allow_task_commands` (`true` por
defecto, configurable en `[tasks]`). Ambas omiten `allow` e `instructions`
cuando no hay instrucciones (fuera de una tarea), y omiten `allow` si
`allow_task_commands` es `false`; `allow` va antes de `instructions` porque
`--allowedTools` acepta varios valores y, sin una opción detrás, se tragaría el
siguiente argumento. En
`assets/manifests/claude.toml`, `instructions` usa `--append-system-prompt` y
`allow` preautoriza `Bash(hw task pr:*)`, `done`, `list`, `show` y `wait` (sin
`new`), de modo que Claude Code recibe el mismo comando que antes. Al ejecutar
`hw task done`, la tarea marca
`ready = Some(now)` y guarda el resumen en `summary` (hasta
`MAX_SUMMARY_CHARS`, 2000 caracteres). En `App::agent_changed`
(`hw-ui/src/panes.rs`), la marca se quita con `Task::clear_ready` solo cuando el
agente de la tab principal (`clears_ready`: `task.main_tab` o cualquier tab si
`main_tab` es `None`) pasa de `AgentState::Idle` a `AgentState::Working`
(`starts_new_work`, es decir, un mensaje nuevo, incluidos comentarios enviados
desde el visor), o al terminar/descartar la tarea (`finish_close` en
`hw-ui/src/task_close.rs`). Pasar de `Blocked` a `Working` (responder un permiso
en el mismo turno) no la quita. `summary` se conserva siempre, también en el
historial.

El nombre de un tab es el que le puso el usuario o, si no hay, el título de
chat que emite el agente por OSC 0/2 (sin spinners, sufijos del harness, rutas
ni comandos), el nombre del agente o la carpeta del pane.

## Diagnóstico del proyecto

`hw_core::recipe` (`crates/hw-core/src/recipe.rs`) detecta verificaciones en
una carpeta sin ejecutar nada. Una receta TOML define `name`, `markers` (vacío
aplica siempre), `fallback`, `[[runner]]` y `[[check]]` (`kind`: `format`,
`lint`, `tests` o `ci`; `name`, `command` salvo en `ci`, `when`, `unless`):

```toml
name = "Rust"
markers = ["Cargo.toml"]

[[check]]
kind = "format"
command = "cargo fmt --all --check"

[[check]]
kind = "lint"
command = "cargo clippy --workspace --all-targets -- -D warnings"

[[check]]
kind = "tests"
command = "cargo test --workspace"
```

`when` (basta una condición) y `unless` (cualquiera descarta el check) usan
rutas relativas sin `..`: `file:<patrón>` (hasta un `*` al final, eligiendo el
menor lexicográficamente), `key:<archivo>:<ruta>` (clave no nula ni vacía en
JSON o TOML de hasta 1 MiB), `value:<archivo>:<ruta>=<texto>` (subcadena) y
`target:<objetivo>` (en `GNUmakefile`, `makefile` o `Makefile`). El primer
`[[runner]]` coincidente sustituye `{run}` en `command`. `diagnose` evalúa
antes las recetas sin `fallback`, y las `fallback = true` solo cubren los
`kind` faltantes. Dentro de una receta gana el primer `(kind, name)`; si dos
recetas distintas dan el mismo nombre a un check no `ci` (por ejemplo, `Tests`
en Rust y en Node), cada uno pasa a llevar su ecosistema (`Tests (Rust)` y
`Tests (Node)`). `load_recipes(paths::recipes_dir())` carga las incluidas en
orden fijo (Rust, Node, Go, Python, Make y CI) y después las de
`~/.config/heavyweight/recipes/*.toml` en orden alfabético: un `name` igual
reemplaza a la anterior, y una receta inválida registra un `WARN`.

`Diagnosis::missing()` dice qué `kind` no cubre ninguna receta.
`hw_core::missing::missing_task` arma con eso el título y la descripción de una
tarea (qué falta, según los lenguajes detectados —`Make` no cuenta—, y sus
criterios de aceptación), que `open_missing_task` (`task_modal.rs`) abre en la
ventana de tarea nueva desde `⌘,` → **Proyectos**. La app no crea la tarea ni
archivos sin que la persona confirme.

## Verificación de una tarea

El motor (`Verifications` en `crates/hw-ui/src/verify.rs`) es una máquina de
estados pura sin hilos ni timers propios, apoyada en los tipos y utilidades de
`hw_core::verify` (`crates/hw-core/src/verify.rs`). `VerifyOps` en `App`
traduce sus acciones (`VerifyAction`) a comandos en segundo plano del reactor,
y es el reactor quien vigila el tiempo máximo (`15 s` para leer el estado de
git y `command.timeout` en segundos para cada comando aprobado).

- **Recorrido**:
  1. **Leer el árbol** (`Checking`): ejecuta `git status --porcelain=v2 --branch
     --untracked-files=normal` (`tree_state_args`, parseado a `TreeState { head,
     dirty }`). Con worktree propio (`own_worktree`, es decir,
     `task.worktree.is_some()`), si la lectura falla termina en `Unreadable`, y
     si hay cambios sin commitear termina en `Dirty`; sin worktree propio, avanza
     igualmente con `head = None` si falló o está sucio (y conserva `head` si
     está limpio). Si la verificación previa reutilizable de la tarea
     (`reusable_previous` en `hw-ui/src/verify.rs`) ya cubre ese `TreeState`,
     termina sin correr comandos (`AlreadyPassed`).
  2. **Cola** (`Queued`): si ya hay `config.tasks.verify_parallel` tareas en
     ejecución o confirmando (configurable en `[tasks]` entre `1` y `8`, `1`
     por defecto; la máquina de estados exige al menos `1`), la tarea espera en
     orden de llegada hasta que otra termine o se cancele.
  3. **Comandos en orden** (`Running`): antes del primer paso (`index == 0`)
     vacía la carpeta de registros de la tarea (`verify/<id>/`), y luego corre
     cada `VerifyCommand` aprobado en secuencia con `/bin/sh -c "exec 2>&1\n<run>"`
     (`CI=true`, `NO_COLOR=1`) mediante `Reactor::run_command_tail`. Aunque un
     paso falle (`StepEnd::Failed`) o supere su tiempo máximo
     (`StepEnd::TimedOut`), ejecuta los siguientes hasta completar la lista y
     guarda cada salida limpia en su archivo `.log`.
  4. **Confirmación del árbol** (`Confirming`): solo con worktree propio, al
     terminar el último paso vuelve a leer el árbol (manteniendo ocupado su
     lugar en `verify_parallel`). En `Verifications::tree_read`, termina en
     `VerifyEnd::Changed` si cambió el commit, si hay cambios en archivos
     versionados (`TreeState.edited`: no se sabe si los hizo un comando o si es
     una edición a medias), o si todos los pasos pasaron (`all_passed`) pero
     quedaron archivos nuevos sin commitear; si algún paso falló, el commit es
     el mismo y solo hay archivos nuevos, sale como un `VerifyEnd::Done` fallido
     normal (se guarda, gasta un intento y el agente recibe la salida). Si esa segunda lectura falla, conserva el
     resultado obtenido. Sin worktree propio termina al acabar el último paso.
  5. **Resultado** (`Finished`): al completarse sin cambios externos, guarda en
     `Task.verification` (`Verification { outcome, head, finished, steps }`,
     donde cada `VerifyStep` guarda el campo opcional `run` con el comando que
     corrió) con `VerifyOutcome::Passed` si todos los pasos terminaron en
     `StepEnd::Passed`, o `VerifyOutcome::Failed` si alguno falló o venció
     (`VerifyOutcome::Skipped` queda reservado en `hw_core::verify`).
- **Finales posibles (`VerifyEnd`)**: `AlreadyPassed` (la verificación previa ya
  cubría el commit limpio actual, no reescribe nada), `Dirty` (cambios sin
  commitear antes de empezar, solo con worktree propio), `Unreadable` (fallo al
  leer git con worktree propio, o la carpeta de la tarea dejó de existir),
  `Changed` (cambió el commit o un archivo versionado durante los comandos, o
  pasaron todos pero el árbol quedó sucio, solo con worktree propio) y `Done` (corrieron todos los
  comandos y se guarda `Task.verification`).
- **Ligado a un commit**: `Verification::covers(&tree)` solo devuelve `true` si
  `outcome == VerifyOutcome::Passed`, `!tree.dirty`, `head.is_some()` y
  `self.head == tree.head`. Si cambia `HEAD`, hay cambios sin commitear o no hay
  `head` (como en un repo sin commit inicial o en carpeta compartida sucia), la
  verificación previa no cubre el estado actual. Además, `reusable_previous`
  (`hw-ui/src/verify.rs`) solo reutiliza un resultado que pasó si sus pasos
  tienen el mismo nombre y el mismo comando (`VerifyStep.run`) en el mismo
  orden: cambiar el tiempo máximo no obliga a repetir, y un resultado guardado
  por una versión anterior sin `run` no se reutiliza.
- **Verificación manual (`VerifyOps.manual`)**: `rerun_verification` (`t` o el
  botón de la ficha) llama a `start_verification_job(id, true)`. No reutiliza el
  resultado previo (`previous = None`, así que siempre corre los comandos) y, si
  arranca, marca la tarea en `VerifyOps.manual`. Al terminar, `verification_ended`
  no responde a clientes ni cambia `ready`: `resolve_manual_end` guarda cualquier
  `Done` con `save_manual_verification(task, &mut Gate, …)`. Un fallo no cambia
  `verify_failures` ni la puerta; un pase pone `verify_failures` en `0` y
  descarta el fallo retenido (`Gate::take_held`) y el del último intento
  (`Gate::take_last`). Avisa con un toast en `Dirty`, `Changed` y `Unreadable`.
  `wait_for_agent` (`verify.rs`, llamada desde `App::task_done` en `ipc.rs`)
  quita la marca cuando un agente entrega mientras corre: ese final se resuelve
  como entrega (intentos, `ready` y `failure_hold`). `stop_verification` también la
  quita al cancelar, omitir u olvidar.
- **Resultado desactualizado**: `verify_view::is_outdated` compara
  `Verification.head` con el `TreeState` guardado en `VerifyOps.trees`. Esa
  lectura es `git status` en segundo plano (`refresh_task_tree`, con
  `VerifyCommandKind::CheckTree`) y solo se pide para tareas con una verificación
  o una revisión previas (la revisión guarda además, con `remember_tree`, el
  estado que ya lee al terminar): al cambiar la tarea que muestra la ficha o una pantalla sin tabs
  (`sync_card`, desde `prune_task_list` en `after_layout_change`) y al ganar el
  foco la ventana (`refresh_open_task_tree`, en `app.rs`). Nunca se pide al
  dibujar ni con un timer. Si la lectura falla, se quita el estado y no se marca.
- **Omitir (`skip_verification`, `s` o el botón)**: `stop_verification` detiene la
  corrida y la saca de la cola. Guarda `Verification` con
  `VerifyOutcome::Skipped` (sin `head` ni pasos), marca la tarea lista con
  `mark_ready`, pone `verify_failures` en `0` y `Gate::forget` olvida lo guardado
  en la puerta (mensaje retenido, fallo en `Gate.last` y marca `written`).
  Responde `Response::ok()` a los clientes en espera y llama a `check_task_waiters`.
- **`projects.toml` con un error**: cuando el archivo es inválido,
  `Projects::commands` devuelve `None` y la tarea llega sin verificar porque el
  agente no puede arreglarlo. La ficha dice `Sin verificar: projects.toml tiene
  un error` (`VerifyInput.projects_error`) y no ofrece `Configurar
  verificación`. La persona recibe un toast al arrancar (`startup_notice` en
  `projects.rs`), al volver a la ventana si el archivo cambió
  (`check_projects_changed`) y al llegar cada tarea (`App::deliver_task`); los tres
  usan `Projects::error_notice`, que resume el error (p. ej. «projects.toml
  inválido: error en la línea 12»).

- **Puerta de `hw task done` (`verify_gate.rs`, `verify.rs`, `ipc.rs` y `panes.rs`)**:
  - **Respuesta diferida por el socket**: `App::task_done` comprueba que el
    pane pertenezca a una tarea abierta y lanzada. Si `projects.toml` tenía un
    error, lo vuelve a leer antes (así una corrección hecha en segundo plano
    sirve para la entrega siguiente) y, si sigue inválido, muestra el toast de
    `Projects::error_notice`. Si hay un fallo guardado
    (`Gate::pending_failure`: el retenido o, con `ready`, el del último intento),
    primero mira si sigue valiendo: cada `Failure` lleva el commit que falló.
    `done_step` pide `Compare`, `compare_failure` lee `git status` en segundo
    plano (`VerifyCommandKind::Compare`, una sola lectura aunque lleguen dos
    `done`), el cliente queda en `Gate::wait` y `failure_compared` decide. Con el
    mismo commit devuelve el fallo una vez como `Response::error`, sin correr
    nada ni quitar `ready` (el `hw task done` siguiente verifica otra vez). Con
    otro commit lo descarta (`Gate::take_failure`) y sigue como una entrega
    normal en `deliver_task`; en una tarea sin worktree propio, los cambios sin
    commit también lo descartan. Si git no se puede leer, responde el motivo y
    conserva el fallo; si el agente cortó el comando, no hace nada. Un fallo sin
    commit conocido no se compara: el retenido se entrega y el del último intento
    se descarta. Si ya había una verificación de esa tarea en marcha o un fallo
    del mismo commit, manda ese resultado aunque `projects.toml` se haya roto
    después. En `deliver_task`, `apply_task_done` guarda
    `summary` si llegó y, si no hay comandos aprobados (incluido el caso de
    `projects.toml` inválido, donde `Projects::commands` devuelve `None`),
    limpia `Task.verification`, marca `ready` y responde `Response::ok()` en el
    acto. Si hay comandos aprobados, consume primero lo que siga retenido (una
    revisión o un fallo sin commit conocido, con `Gate::take_held`) y lo devuelve
    como `Response::error` sin relanzar; si no
    había ninguno, llama a `start_verification`, registra al cliente con
    `Gate::wait` y devuelve `None` para responder después por
    `Reactor::ipc_reply` (el CLI espera hasta `100 s` en el socket). El formato
    IPC no cambia: un fallo devuelve `Response::Error` con el texto para el
    agente.
  - **Plazo de 90 s**: `Gate::wait` fija el vencimiento en `DONE_WAIT` (`90 s`).
    En `App::about_to_wait` (`app.rs`), `Gate::next_deadline` solo devuelve un
    instante cuando hay clientes esperando; si la lista está vacía devuelve
    `None` y no despierta la app (`ControlFlow::Wait`). Al vencer,
    `Gate::expired` saca a esos clientes y les responde `Response::error` con
    `waiting_message(&progress)` (`phase_progress`) sin detener la verificación.
  - **Resolución de cada final (`verification_ended` y `resolve_verify_end`)**:
    `AlreadyPassed` y `Done` con `VerifyOutcome::Passed` dejan
    `verify_failures = 0`, marcan `ready` y responden `Response::ok()` a todos
    los clientes en espera (`take_clients`). `Dirty`, `Changed` y `Unreadable`
    conservan `verify_failures` sin gastar intento, no marcan `ready` y
    responden `Response::error` con su aviso. `Done` con
    `VerifyOutcome::Failed` guarda `Task.verification`, incrementa
    `verify_failures` sin pasar de `verify_attempts.max(1)`, arma
    `failure_message` (con hasta `40` líneas / `3000` caracteres por paso no
    aprobado, `9000` en total y la ruta del `.log`), marca `ready` si
    `verify_failures >= verify_attempts.max(1)` y responde
    `Response::error` a los clientes en espera. Al final llama a
    `check_task_waiters` (mientras la verificación esté activa o
    `Gate::blocks_wait` sea cierto —una revisión guardada o un fallo que no
    esté atascado sin hooks—, `wait_settled` en `task_ipc.rs` no resuelve).
    `cancel_verification` detiene la ejecución y responde a los clientes
    `"La verificación se canceló. Vuelve a ejecutar hw task done."`;
    `forget_verification` detiene, limpia esperas, mensaje retenido, fallo en
    `Gate.last` y marca `written` vía `Gate::forget` (responde `"la tarea ya no está en curso"`) y
    borra `verify/<id>/`.
  - **Mensajes guardados y escritura en la terminal**: con `Some(message)`,
    `failure_hold(ready, has_waiters, agent)` devuelve `FailureHold`:
    `Terminal` (solo si `!ready` y además `!has_waiters` o el agente ya está en
    `AgentState::Idle` reportado por hooks, es decir `Delivery::Write`) retiene
    el fallo con `Gate::hold` para entregarlo vía `deliver_held`; `NextDone`
    (último intento con `ready` y sin clientes esperando, `!has_waiters`)
    guarda el mensaje con `Gate::keep_last` en un mapa aparte (`Gate.last`) que
    no cuenta para `Gate::holds`, así que no se escribe en la terminal ni frena
    a `hw task wait`; y `None` no guarda nada.
    El commit que acompaña al mensaje sale de `end_head`: el de la verificación
    si terminó y, si se rechazó antes, el último leído. `deliver_held`
    evalúa `delivery(task_agent_pane)`: con `Delivery::Lost` descarta el
    mensaje (`take_held`); con `Delivery::Later` (`Working` o `Blocked`) o sin
    proceso en primer plano ni `TermMode::BRACKETED_PASTE`, lo conserva
    (`HeldDelivery::Keep`). Con `Delivery::Unreported` (`Idle` salido de la
    pantalla y no de un hook), nunca escribe: conserva el mensaje para el
    siguiente `hw task done` y, si es un fallo (`Gate::holds_failure`), muestra
    un toast una sola vez por mensaje («La verificación falló y el agente no lo
    sabe: pídele que repita hw task done») mediante `ask_to_repeat`, que además
    marca el fallo (`Held.asked`) para que el turno que empieza la persona al
    seguir ese aviso no lo descarte. Si está en
    `Idle` reportado con proceso y pegado entre corchetes pero `pu.draft` es
    `true` (`HeldDelivery::Draft`), no escribe en la terminal, conserva el
    mensaje y avisa una sola vez por mensaje con un toast (`notify_once`). Cuando
    `!pu.draft` (`HeldDelivery::Write`), consume el mensaje, baja el scroll al
    final, lo escribe con `paste_and_submit` y llama a `Gate::mark_written`. Si
    la persona borra el texto sin enviar con `Ctrl+C` (`\x03`) o `Ctrl+U`
    (`\x15`), `update_pane_draft` y `finish_pane_input` (`panes.rs`, con
    `draft_after_input`, donde fuera de un pegado manda lo que haya después del
    último Enter, `Ctrl+C` o `Ctrl+U`) activan `cleared_by_cancel` y llaman de
    inmediato a `deliver_held`, que entonces sí escribe el fallo; si en cambio
    lo envía (`\r`), `cleared_by_cancel` es `false` y el fallo guardado se
    descarta al empezar el turno en `apply_new_work` (de modo que la próxima
    entrega vuelve a verificar desde cero). `deliver_held` también vuelve a
    intentarse al cambiar el estado del agente o cerrarse un pane (`panes.rs`).
    Cuando el reactor avisa `ReactorEvent::ClientGone { client }` (`panes.rs`),
    `Gate::leave` marca ese waiter como ido (`gone = true`) sin quitarlo:
    `Gate::has_waiters` deja de contarlo, pero `Gate::take_clients` lo conserva
    para que un cliente que solo cerró su escritura (`SHUT_WR`) igual reciba su
    respuesta. Así, si el agente interrumpe `hw task done` (y queda en `Idle`),
    el fallo se guarda para su terminal en vez de quedar solo para una conexión
    cerrada, y si la persona le da trabajo nuevo mientras corre la
    verificación, ésta se cancela.
  - **Quién empezó el turno (`apply_new_work` en `panes.rs`)**: cuando el
    agente de la tab relevante pasa de `Idle` a `Working` (`starts_new_work`
    y `clears_ready`), `apply_new_work` quita `ready`, descarta cualquier fallo
    del último intento (`Gate::take_last`) y consume
    `Gate::take_written(task.id)`. Si devuelve `true`, el turno lo inició el
    fallo escrito por Heavyweight y se conserva `verify_failures`; si devuelve
    `false`, el turno lo empezó la persona, así que vuelve `verify_failures` a
    `0` y descarta cualquier fallo guardado (`take_held`), salvo que la app le
    haya pedido escribirle al agente (`Gate::asked_to_repeat`): ahí conserva el
    fallo y los intentos, y es `done_step` quien los pone en `0` si el commit ya
    cambió al repetir `hw task done`. Si sigue corriendo
    una verificación de una entrega anterior sin clientes esperando
    (`!has_waiters`), activa `cancel_verify` para que `panes.rs` la cancele con
    `cancel_verification`.
  - **Por qué el último intento nunca se escribe en la terminal**: al llegar a
    `verify_attempts`, `resolve_verify_end` devuelve `ready = true` y la tarea
    pasa a `para revisar`; como `failure_hold` solo devuelve
    `FailureHold::Terminal` cuando `!ready`, ese mensaje nunca entra en
    `Gate::hold` ni se escribe en la terminal. Si el agente seguía esperando por
    el socket, recibe ahí el `Response::Error`; si no había clientes esperando,
    `failure_hold` devuelve `FailureHold::NextDone` y `Gate::keep_last` lo
    guarda en `Gate.last` (que no cuenta para `Gate::holds` ni bloquea
    `hw task wait`) para devolverlo una vez como `Response::error` si el agente
    repite `hw task done` mientras la tarea siga `ready` y el commit sea el
    mismo.
  - **Vías que descartan un fallo guardado**: para un fallo retenido
    (`Gate::hold`), `apply_new_work` al empezar un turno que no escribió
    Heavyweight (`take_held`, salvo con `Gate::asked_to_repeat`), `deliver_held` con `Delivery::Lost`,
    `save_manual_verification` cuando una verificación manual pasa,
    `skip_verification` y `forget_verification` (con `Gate::forget`). Para el
    fallo del último intento (`Gate.last`), `apply_new_work` al empezar
    cualquier turno nuevo del agente (`Gate::take_last`, ya que siempre quita
    `ready`), `save_manual_verification` cuando una verificación manual pasa y
    `Gate::forget` (`skip_verification` y `forget_verification`). En ambos
    casos, una verificación manual que falla no lo descarta, y un `hw task done`
    lo consume: lo devuelve una vez como `Response::error` si el commit es el
    mismo o lo descarta y verifica si es otro (`done_step`).

## Revisión por otro agente

El motor vive en `crates/hw-ui/src/reviewer.rs` (`ReviewerOps` en `App`,
`ReviewJob` y `Stage`) apoyado en las funciones puras de `crates/hw-core/src/reviewer.rs`
(`acceptance_criteria`, `review_prompt`, `parse_review`, `place_comments`,
`REVIEW_INSTRUCTIONS` y `REVIEW_SCHEMA`), sin hilos ni timers propios.

- **Etapas de un trabajo (`Stage`)**:
  1. `Preparing`: `App::start_review` resuelve el perfil
     (`Config::reviewer_profile` + `split_profile`), la carpeta activa
     (`task_active_workdir`), la rama base (`review_base`), los criterios de
     aceptación (`acceptance_criteria`) y crea la raíz temporal por proceso;
     luego corre `PREPARE_SCRIPT` en `/bin/sh` (`prepare_spec`, timeout
     `PREPARE_TIMEOUT` = 120 s, `GIT_LFS_SKIP_SMUDGE=1`). `parse_prepared`
     extrae `head`, `base` (por `git merge-base`) y los archivos cambiados
     (`git diff --name-only --no-renames -z`); si `Prepared::is_empty()`, cierra
     con `ReviewEnd::Nothing`.
  2. `WaitingPath(Prepared)`: si `ensure_login_path()` todavía está consultando
     el `PATH` del shell de login, espera hasta que `login_path_ready` llama a
     `resume_waiting_reviews`.
  3. `Running`: `launch_reviewer` arma los permisos (si aplica), el prompt
     (`review_prompt`) y el comando (`LaunchSpec::review_command`), y lo lanza en
     la copia (`review_spec`, `cwd = Some(copy)`, `REVIEW_TIMEOUT` = 15 min) con
     `git_env(&self.launches.effective_path())` mediante `Reactor::run_command`.
  4. `Confirming`: tras `parse_review` y `place_comments` (con `quote_at`),
     corre `tree_state_spec` sobre `task_active_workdir` (`parse_tree_state`);
     si `state.head != job.head`, termina en `ReviewEnd::Outdated`; si coincide
     (o falla la lectura), termina en `ReviewEnd::Reviewed`.
- **Qué decide si corre sola (`review_after_verified` y `decide_auto`)**:
  - En `verification_ended` (`hw-ui/src/verify.rs`), solo cuando la
    verificación pasa con comandos aprobados (`resolution.ready &&
    resolution.message.is_none()`), se llama a `App::review_after_verified`.
    Primero ejecuta `resolve_held_review`: si la puerta ya retenía
    `HeldKind::Review`, con `waiting == true` consume los comentarios
    (`take_task_review_comments`) y devuelve `AfterVerified::Comments(message)`
    para responder error por el socket, y con `!waiting` mantiene
    `task.review_pending = true`, llama a `deliver_held(id)` y devuelve
    `AfterVerified::Reviewing`. Si no había comentarios retenidos y ya había
    una revisión activa para el mismo `head`, la marca `automatic = true` y
    `task.review_pending = true` (`AfterVerified::Reviewing`); si era de otro
    `head`, la cancela con `cancel_review`.
  - Luego evalúa `decide_auto(task, &reviewer_profile, same_model, head)`:
    devuelve `AutoReview::Ready` si `task.worktree.is_none()`,
    `ReviewerProfile::Off`, `task.skip_review`, `task.review_used` o si
    `task.review` ya registra `ReviewOutcome::Reviewed | Cancelled` para ese
    mismo `head` (si había un `Failed` o `SameModel` de otro `head`, limpia
    `task.review`).
  - Con `ReviewerProfile::Missing` o `Unable`, guarda `ReviewOutcome::Failed`
    con el motivo y devuelve `AfterVerified::Ready`. Si `Profile::same_model`
    coincide con `self.task_profile(id)`, guarda `ReviewOutcome::SameModel`
    (`"usa el mismo agente y modelo que programó"`) y devuelve
    `AfterVerified::Ready`. Con `AutoReview::Start`, `start_review(id, true,
    head)` activa `task.review_pending = true` y devuelve
    `AfterVerified::Reviewing`, con lo que `verification_ended` responde
    enseguida `Response::ok_with(REVIEWING_MESSAGE)`.
- **La copia y su limpieza**:
  - La carpeta por proceso `copies_root(&std::env::temp_dir(),
    std::process::id())` (`<temp>/heavyweight-revisor-<pid>`) se crea con
    `create_copies_root` en modo `0o700` (rechazando archivos y symlinks vía
    `symlink_metadata`); cada copia va en `copy_path(&root, id, n)`
    (`<task_id>-<n>`).
  - `PREPARE_SCRIPT` solo clona si `git diff --quiet "$base" "$head"` falla:
    ejecuta `git clone --quiet --no-hardlinks --no-checkout -- "$src" "$copy"`,
    quita el remoto (`git remote remove origin`) y hace checkout separado en
    `head` con `-c core.hooksPath=/dev/null` (`GIT_LFS_SKIP_SMUDGE=1`). Sin
    `head` explícito rechaza un árbol sucio (`hay cambios sin commit`); con el
    `head` de la verificación clona ese commit exacto sin tocar cambios sucios
    del worktree.
  - Al terminar (`finish_review`) o cancelar (`drop_job`), `drop_copy` lanza
    `cleanup_spec` (`CLEANUP_SCRIPT`, `rm -rf` hasta 5 intentos con 0,2 s de
    espera, `CLEANUP_TIMEOUT` = 60 s) en el reactor. Al salir de la app,
    con `⌘Q`, desde el Dock o al cerrar la sesión de macOS (`exiting` en
    `app.rs`), `Reactor::shutdown_and_wait` espera hasta `EXIT_WAIT` (1 s) a que
    el reactor corte los comandos en marcha, y después
    `remove_review_copies_on_exit` ejecuta `cleanup_spec(&[root])` directo con
    `process_group(0)`. Tras un crash, al arrancar (`hw-ui/src/lib.rs`),
    `Task::settle_interrupted_review` resuelve las tareas con `review_pending` y,
    si resolvió alguna o `[roles] reviewer` no está vacío, `sweep_review_copies`
    lanza `sweep_spec` (`SWEEP_SCRIPT`), que borra carpetas reales
    `heavyweight-revisor-*` cuyo PID no responde a `kill -0`.
- **Comando lanzado y aislamiento**:
  - `launch_reviewer` usa el perfil del revisor (`Config::reviewer_profile` +
    `split_profile`), nunca el de la tarea (`task.profile` / `[roles] task`).
    `LaunchSpec::review_command` toma solo `spec.command`, `spec.model`,
    `spec.effort` y `ReviewSpec.args` —sin heredar `profile.args`, `spec.args`,
    `spec.allow`, `spec.instructions` ni `spec.permissions` del perfil que
    programa— para que nada altere los permisos cerrados, el sandbox, las
    instrucciones ni el formato JSON de salida.
  - Cuando `[launch.review].permissions` está definido (`antigravity.toml`),
    `hw_core::review_permissions` lee ese JSON, vacía `permissions.allow`
    conservando `deny`, `ask` y el resto de claves, y lo inyecta en `{permissions}`
    de `settings`; si falla la lectura o el JSON es inválido, la revisión falla
    sin lanzar el agente. Además, el reactor quita `HEAVYWEIGHT_*` y `VORD_*`
    (`app_env_names`) antes de arrancar el proceso.
- **Lectura del resultado (`hw_core::reviewer`)**:
  - `parse_review(stdout, &criteria, &roots)` extrae el objeto JSON del sobre
    (todo `stdout` o la última línea no vacía que sea objeto vía
    `parse_envelope`) y decodifica `structured_output` (`RawReview`). Si falta o no es
    válido, `extract_error_message` toma la primera línea no vacía de `result`
    cuando `is_error == true` (hasta `MAX_ERROR_CHARS` = 200) o devuelve
    `"el revisor terminó sin entregar su resultado"`. Si el proceso salió con
    error, `reviewer_command_done` intenta también extraer ese error cuando no
    hubo timeout y `has_json_envelope` es cierto antes de usar `failure_reason`.
  - Normaliza cada ruta contra `roots` (`copy` y su ruta canónica) y `./`, acota
    `line` a `1..=u32::MAX`, ordena `Importance::Important` antes que
    `Importance::Minor`, recorta a `MAX_REVIEW_COMMENTS` (50), mapea criterios
    (`CriterionResult::{Met, Unmet, Unknown}`) y completa los omitidos como
    `Unknown`. `place_comments` cita la línea con `quote_at(&copy, path, line)`
    (solo rutas relativas normales dentro de `copy` canónico y archivos
    regulares ≤ `MAX_QUOTE_FILE_BYTES` = 4 MiB) para archivos en `changed`, y
    mueve los demás a la línea 1 del primero de `changed`.
- **Finales y paso a `para revisar` (`finish_review` y `resolve_review_end`)**:
  - `ReviewEnd::Reviewed` reemplaza los comentarios pendientes del revisor
    (`Task::set_reviewer_notes`, conservando los humanos y los ya enviados),
    guarda `AgentReview { outcome: ReviewOutcome::Reviewed, ... }` y actualiza
    el visor (`sync_review_notes`).
  - `ReviewEnd::Failed(reason)` (incluidos fallos de copia/permisos o
    `REVIEW_TIMEOUT` = 15 min) guarda `ReviewOutcome::Failed` con `reason` (en
    modo manual, `FailedUnlessReviewed` preserva una revisión previa exitosa y
    muestra un toast).
  - `ReviewEnd::Outdated` guarda `ReviewOutcome::Failed` (`"hubo commits nuevos
    mientras se revisaba"`) si es automática y no verifica (`!busy`);
    `ReviewEnd::Nothing` no guarda `AgentReview`.
  - Si `automatic` es cierto, `finish_review` apaga `task.review_pending` salvo
    cuando `resolution.hold` es cierto, y si `resolution.ready` es cierto (`!busy`,
    salvo `Outdated` con verificación en curso), llama a `task.mark_ready(None,
    finished)` para dejar la tarea `para revisar` incluso tras un fallo o
    timeout; luego guarda y llama a `check_task_waiters()`.
- **Retención y entrega de comentarios (`hold_review`, `deliver_held`,
  `take_review_comments`, `write_review_comments`, `release_review`)**:
  - En `resolve_review_end`, cuando `ReviewEnd::Reviewed` trae comentarios
    `Importance::Important` (`has_important`) y la verificación sigue ocupada
    (`busy`) o hay un agente con hooks confirmados (`agent_reports`), devuelve
    `hold = true`, `ready = false` y `deliver = !busy`: `finish_review` llama a
    `verify_gate.hold_review(id)` (conservando `review_pending = true` en
    automática) y a `deliver_held(id)` si `!busy`. Si no hay agente reportado (y
    `!busy`), muestra un toast, no retiene nada y marca `ready` si es
    automática; si solo hay comentarios `Minor` o ninguno, quedan en el visor
    para la persona y la revisión automática pasa directo a `ready`.
  - `deliver_held(id)` (`hw-ui/src/verify.rs`) evalúa `delivery` y
    `held_delivery`: en `HeldDelivery::Write(pane)` (agente en `Idle`
    reportado, proceso en primer plano, `BRACKETED_PASTE` y `!pu.draft`)
    consume `HeldKind::Review` con `take_held` y llama a
    `write_review_comments(id, pane)`. En `HeldDelivery::Draft` (`pu.draft`),
    conserva el `HeldKind::Review` y avisa una vez con `draft_notice(true)` (si
    la persona borra el borrador con `Ctrl+C` o `Ctrl+U`, `finish_pane_input`
    reintenta `deliver_held`; si lo envía, `apply_new_work` limpia la entrega).
    En `HeldDelivery::Keep` espera a que cambie el estado del agente o salga un
    pane (`panes.rs`); en `HeldDelivery::Drop` (sin pane de agente) consume el
    mensaje y llama a `release_review(id)`.
  - `write_review_comments(id, pane)` (`reviewer.rs`) llama a
    `take_review_comments(id)`: si devuelve `None`, llama a
    `release_review(id)`; si devuelve `Some((ids, message))`, baja el scroll,
    escribe con `paste_and_submit`, llama a `verify_gate.mark_written(id)`,
    anota `(id, pane, ids)` en `notes_unconfirmed` (para reabrirlos con
    `reopen_notes` si el pane se cierra antes de pasar a `Working`) y avisa con
    un toast.
  - `take_review_comments(id)` delega en `take_task_review_comments`: toma
    `task.pending_important_notes()`, construye `reviewer_message(&notes,
    head)`, marca esos IDs como enviados (`mark_notes_sent`), apaga
    `review_pending`, fija `review_used = true`, llama a `sync_review_notes()`
    y programa guardado.
  - `release_review(id)` apaga `task.review_pending` y, si la tarea sigue
    abierta y no hay una entrega verificándose (`release_task`), llama a
    `task.mark_ready(None, unix_now())`; después guarda y llama a
    `check_task_waiters()`. `kill_pane` también llama a `deliver_held`: cerrar el
    pane del agente con comentarios esperando suelta la tarea.
  - Si el agente repite `hw task done` con `HeldKind::Review` en la puerta,
    `App::task_done` (`ipc.rs`) y `held_done_response` consumen los comentarios
    con `take_review_comments(task_id)` y responden `Response::error(message)`
    sin relanzar la verificación.
- **Vuelta única (`review_used`) y reinicio**:
  - `task.review_used` pasa a `true` en `take_task_review_comments` cuando los
    comentarios importantes se entregan al agente (por terminal o por IPC). En
    la siguiente entrega, `decide_auto` ve `task.review_used == true` y devuelve
    `AutoReview::Ready`, de modo que la tarea pasa a `para revisar` sin lanzar
    otra revisión automática.
  - `apply_new_work` (`panes.rs`) devuelve la vuelta (`task.review_used =
    false`, `task.review_pending = false`, `gate.take_held(task.id)` y
    `cancel_review = true`) cuando el agente de la tab principal pasa de `Idle`
    a `Working` (`starts_new_work && clears_ready`) y `!gate.take_written(task.id)`,
    es decir, cuando el turno nuevo lo inicia la persona.
- **Acciones (`request_review`, `stop_review`, `toggle_skip_review`)**:
  - La ficha expone los botones según `detail_reviewer_actions` (`task_list.rs`)
    y `reviewer_actions` (`reviewer_view.rs`), ocultándolos cuando `busy`,
    `task.is_closed()`, `missing_worktree` o `!task.has_workdir()`.
  - `request_review(id)` (`Revisar` / `Revisar otra vez`, `r`): no actúa si
    `is_reviewing(id)`, está cerrada o no tiene worktree propio; valida con
    `decide_manual` (si falta el perfil, no puede revisar o usa el mismo modelo,
    muestra un toast) y llama a `start_review(id, false, None)` (`head = None`,
    por lo que `PREPARE_SCRIPT` exige árbol limpio y compara `HEAD`, incluso sin
    verificación aprobada o sobre un commit ya revisado). En modo manual,
    `resolve_review_end` deja `ready` intacto sin comentarios importantes y usa
    `FailedUnlessReviewed` para no pisar una revisión `Reviewed` previa; si deja
    comentarios importantes con agente reportado, también los retiene y entrega.
  - `stop_review(id)` (`Cancelar revisión`, `u`): si hay un `ReviewJob` activo
    (`drop_job`), cancela el comando y borra la copia; en automática guarda
    `ReviewOutcome::Cancelled` y llama a `release_review(id)`, y en manual
    muestra `"Revisión cancelada"`. Si no hay trabajo activo pero
    `verify_gate.holds_review(id)` es cierto, consume la retención con
    `take_held` (dejando los comentarios en el visor) y llama a
    `release_review(id)`.
  - `toggle_skip_review(id)` (`Omitir revisor` / `Usar revisor`, `u`): alterna
    `task.skip_review` y programa guardado.
- **Por qué `hw task wait` mira `is_written`**:
  - `App::wait_verifying` (`task_ipc.rs`) evalúa `is_wait_verifying`, que
    incluye `verify_gate.is_written(id) && live.is_some()`. Entre que
    `deliver_held` escribe un fallo o los comentarios del revisor en la terminal
    (`mark_written`, vaciando `holds`) y los hooks reportan `AgentState::Working`
    (donde `apply_new_work` consume `take_written`), ni `verify.runs`, ni
    `verify_gate.holds` ni `reviewer` están activos, y el agente sigue en
    `Idle` o `DoneUnseen`; sin comprobar `is_written`, `wait_settled` resolvería
    `hw task wait` antes de que el agente empiece el turno nuevo.
- **Vías que cancelan**:
  - `cancel_review(id)` (cancela el comando con `drop_job`, borra la copia y
    limpia `review_pending`): cuando la persona empieza un turno nuevo en el
    agente (`apply_new_work` en `panes.rs` cuando `!gate.take_written(task.id)`
    activa `cancel_review = true` y limpia `review_used`/`review_pending`), al
    omitir la verificación (`skip_verification`), en `verification_ended` sin
    pase limpio o al iniciar una revisión automática sobre otro `head`
    (`review_after_verified`).
  - `forget_review(id)` (cancela el trabajo y llama a
    `Task::settle_interrupted_review` + `check_task_waiters`): al cerrar o
    descartar la tarea (`close_task` en `task_close.rs`), al borrarla
    (`forget_verification` en `verify.rs`, desde `task_list.rs`) y al cerrar el
    proyecto (`Action::CloseProject` en `actions.rs`).
  - En `Stage::Confirming`, si `HEAD` cambió mientras corría el agente,
    `finish_review` descarta la salida como `ReviewEnd::Outdated`.

## IPC

- JSON por líneas sobre un socket Unix (`hw_core::ipc`). El reactor responde
  directamente `ping`, `report` y `clear`, y reenvía el resto a la UI (entre
  ellas `open_project`, que valida que la ruta sea carpeta, aplica
  `open_folders` y trae la ventana al frente; ningún hook la usa, y una app
  anterior responde "petición inválida").
  También atiende peticiones de tareas (`crates/heavyweight/src/task_cli.rs`
  y `task_delegate.rs`, que tampoco usan los hooks):
  - `task_done` (`Request::TaskDone { pane, summary }`): atendido por
    `App::task_done` (`hw-ui/src/ipc.rs`). El formato IPC no cambia: pasa o sin
    comandos aprobados responde `Response::Ok`, si tras pasar la verificación
    empieza una revisión (`AfterVerified::Reviewing` en `verification_ended`)
    responde `Response::ok_with(REVIEWING_MESSAGE)`, y un fallo, espera vencida o
    cancelación es `Response::Error` con el texto para el agente. Si
    `projects.toml` tenía un error, `App::task_done` lo relee antes y, si sigue
    inválido, avisa con `Projects::error_notice`; salvo que ya hubiera una
    verificación en marcha o un fallo guardado (que siguen mandando aunque el
    archivo se haya roto después), `Projects::commands` devuelve `None` y la
    tarea llega sin verificar. Responde en el acto si no hay comandos aprobados
    (marcando `ready`) o si había una revisión retenida en `verify_gate`. Con un
    fallo guardado responde al terminar de leer el commit, sin correr nada si es
    el mismo que falló (`failure_compared`). En los demás casos, con
    comandos aprobados devuelve `None` para responder de forma diferida por
    `Reactor::ipc_reply` (ver **Verificación de una tarea**), llamando a
    `check_task_waiters` cuando responde en el acto.
  - `task_pr` (`Request::TaskPr { pane, title, body }`): `App::ipc` inicia
    `App::request_pr` y devuelve `None` para responder de forma diferida por
    `Reactor::ipc_reply` al terminar el flujo (el CLI espera hasta 300 s en
    `task_pr`, frente a 100 s en `task_done` y 5 s en `task_propose`).
  - `task_propose` (`Request::TaskPropose { pane, what, how, criteria }`, con
    `how` y `criteria` opcionales): `App::ipc` lo responde en el acto con
    `App::task_propose` (`hw-ui/src/ipc.rs`), que guarda `Task.proposal` solo si
    el pane es el refinador de una tarea pendiente que no se está lanzando (ver
    **Refinar una tarea**).
  - `task_new`, `task_list` y `task_show` (`hw-ui/src/task_ipc.rs`): `App::task_new`
    valida título (primera línea, ≤ `MAX_TASK_TITLE_CHARS` = 200), descripción
    (≤ `MAX_DESCRIPTION_CHARS` = 20 000), enlace opcional con `valid_link`
    (`http://` o `https://`, ≤ 2000 caracteres, sin espacios ni control) y, si
    `launch` es `true`, comprueba `open_agent_tasks` (`agent_task_count` más las
    tareas `by_agent` en `Launches`, sin duplicar) contra `config.tasks.max_agent_tasks`
    (`Option<usize>`, `None` por defecto —sin límite—; `Some(0)` impide lanzar)
    antes de crear la tarea. Marca
    `by_agent = true` y muestra un toast si se creó.
  - `task_wait` (`Request::TaskWait { id }`, `hw-ui/src/task_ipc.rs`): `App::task_wait`
    evalúa `wait_settled(task, live, busy, verifying, worked, seen_agent)` (`seen_agent`
    arranca en `live.is_some()`, `busy` cubre lanzamiento, cierre o merge y
    `verifying` es `is_wait_verifying` —`verify.runs.is_active(id) ||
    verify_gate.blocks_wait(…) || reviewer.is_active(id) ||
    (verify_gate.is_written(id) && live.is_some())`—): `Gate::blocks_wait`
    devuelve `false` si un fallo guardado está atascado (`Gate::failure_stuck`:
    fallo guardado y `Delivery::Unreported`), mientras que una revisión guardada
    sigue frenando la espera; cuando no bloquea, `wait` responde con el estado
    real de la tarea (por ejemplo «en reposo»). Responde de inmediato con
    `Response::Task` si `task.is_closed()`, o si `!busy` y (`live == Blocked`, o
    `!verifying` y `task.ready.is_some()` sin `Working`, `Idle | DoneUnseen` con
    `worked` —calculado con `wait_worked`, que incluye `main_agent_worked` y da
    por trabajado al agente ante `Gate::failure_stuck` aunque la pantalla nunca
    lo haya mostrado trabajando—, o `live == None` cuando `seen_agent ||
    task.status == Pending`). `task_state` devuelve `"en revisión"`
    mientras `task.review_pending` es `true` (si no está bloqueada ni
    trabajando). Si no resolvió todavía, guarda
    `TaskWaiter { client, id, seen_agent }` en `self.task_waiters` (tope
    `MAX_TASK_WAITERS = 32`) y devuelve `None` para mantener la conexión sin
    polling ni timers (el CLI espera 86 400 s por defecto o `--timeout` y sale
    con código `3` si vence). `App::check_task_waiters` reevalúa cada espera,
    actualiza `seen_agent` y responde por `Reactor::ipc_reply`; se llama en
    `App::ipc` tras `Request::TaskDone` cuando responde en el acto (`hw-ui/src/ipc.rs`),
    en `verification_ended` (`hw-ui/src/verify.rs`), en `App::drain_reactor` al
    final de procesar eventos y en `App::after_layout_change` (`hw-ui/src/panes.rs`).
  - `Response::Pr { ok, number, url, updated }`, `Response::Task { ok, task }` y
    `Response::Tasks { ok, tasks }`: van antes de `Response::Ok` y
    `Response::Error` en `Response` (`#[serde(untagged)]`) para que no las
    capture `Ok`.
- Endurecimiento del socket (`hw-term/src/reactor.rs`):
  - `ensure_socket_dir` y `dir_owner_ok` crean el directorio del socket con
    `0700` si falta, o exigen que pertenezca al UID efectivo del proceso o a
    `root` con sticky bit (`0o1000`).
  - `bind_socket` usa `UmaskGuard` (`umask(0o077)` bajo `UMASK_LOCK`) al llamar
    a `UnixListener::bind` y fija explícitamente `0600` sobre el socket.
  - Al aceptar cada conexión, `peer_uid` (`getpeereid`) comprueba que el UID
    efectivo del cliente coincida con el del proceso; si no, la rechaza.
  - Tope de `MAX_CLIENTS` (64) conexiones simultáneas y avisos en log
    limitados por `WarnThrottle` (`CLIENT_LIMIT_WARN_INTERVAL`, 10 s), que
    reporta cuántos intentos adicionales se omitieron.
- Las respuestas nunca bloquean: cada cliente tiene un buffer de salida y el
  socket se escribe solo cuando acepta datos. Un cliente que cierra su
  escritura (`SHUT_WR`) sigue registrado hasta recibir sus respuestas. Cuando un
  cliente con respuestas pendientes (`pending_replies > 0`) cierra la lectura o
  se desconecta (`drop_client`), el reactor emite una sola vez
  `ReactorEvent::ClientGone { client }` hacia la UI.
- Contrapresión por cliente (constantes en `hw-term/src/reactor.rs`): con
  `MAX_IN_FLIGHT` (32) peticiones reenviadas a la UI sin respuesta, o con
  `OUT_HIGH_WATER` (1 MiB) sin escribir, el reactor deja de procesar sus
  líneas y de leer su socket. Lo ya leído espera en el buffer del cliente; lo
  demás queda en el kernel y el `write` del cliente se bloquea. Se retoma al
  llegar cada `IpcReply` o al vaciarse la salida, sin timers. Así, un cliente
  que manda miles de peticiones y no lee retiene a lo sumo ~1 MiB, y la UI
  nunca recibe más de 32 peticiones suyas de golpe. El 1 MiB es alto a
  propósito: un cliente que escribe todo antes de leer (E6.4b) no queda
  esperando al reactor mientras el reactor lo espera a él.
- Topes de corte: una línea sin salto de más de 1 MiB, o más de 4 MiB de
  salida pendiente (red de seguridad; con la contrapresión el peor caso
  legítimo, 200 panes, ronda los 3 MB), desconectan al cliente.
- `Response` es `#[serde(untagged)]`: gana la primera variante que encaje, así
  que las más específicas van primero.
- Al instalar una versión nueva, el CLI cambia de inmediato pero la app abierta
  sigue siendo la anterior hasta reiniciarla: el protocolo debe seguir siendo
  compatible (campos nuevos con `#[serde(default)]`). Por ejemplo,
  `Request::Report` incluye los campos opcionales `session` y `cwd` (con
  `#[serde(default, skip_serializing_if = "Option::is_none")]`), que la app
  anterior ignora y se omiten si no están presentes.

## Persistencia

`~/.config/heavyweight/session.json` guarda proyectos, tabs (con su nombre manual, si
lo tienen), árbol de splits, ratios, cwd real de cada shell (vía
`proc_pidinfo`), el estado del panel y, por pane, `resume` (`agent`, `session`,
`cwd` en `PaneMeta`). Se escribe de forma atómica (tmp + rename) con un debounce
de 2 s.

Las tareas y la vista activa de cada proyecto se guardan aparte en
`~/.config/heavyweight/tasks.json` (`paths::tasks_file()`,
`persist::{load_tasks, save_tasks}`, también con escritura atómica tmp +
`sync_data` + rename junto a `session.json`), porque `Workspace.tasks`,
`Workspace.view`, `Workspace.task_card`, `Session.dashboard`, `Session.screen` y
`Session.detached_tasks` llevan `#[serde(skip)]`: así una versión anterior que
lea y reescriba `session.json` no borra las tareas, y la vista global
(`dashboard`, alternada con `Session::toggle_dashboard` y desactivada por
`Session::activate_workspace` y `Session::open_task_view`) y el visor de
cambios, el árbol de archivos y la búsqueda en el código (`screen`) tampoco se
guardan en disco.
Cada `Task` en `tasks.json`
persiste `id`, `title`, `description`, `status`, `use_worktree`, `branch`,
`worktree`, `base`, `tabs`, `active_tab`, `main_tab`, `pr`, `created`,
`prompt_sent`, `finished`, `outcome`, `notes` (`Vec<ReviewNote>`, con
`#[serde(default, skip_serializing_if = "Vec::is_empty")]`, donde cada
`ReviewNote` añade `reviewer: Option<Importance>` —`Important` o `Minor`,
omitido cuando el comentario es de la persona—), `ready` (`Option<u64>`),
`summary` (`Option<String>`), `by_agent` (`bool`, con
`#[serde(default, skip_serializing_if = "std::ops::Not::not")]`),
`conversations` (abajo), `link` (`Option<String>`), `proposal`
(`Option<Proposal>`: `what`, `how`, `criteria` y `created`), `original`
(`Option<String>`), `refine_tab` (`Option<TabId>`, la tab del refinador; si ya no
existe, `Session::sanitize` la quita), `verification` (`Option<Verification>`:
`outcome`, `head`, `finished` y `steps` con `name`, `end`, `code` y `secs`),
`verify_failures` (`u32`, omitido si es `0`), `review` (`Option<AgentReview>`:
`outcome`, `head`, `finished`, `reviewer`, `reason`, `important`, `minor` y
`criteria` con `text`, `result` y `reason`), `review_pending` (`bool`),
`review_used` (`bool`), `skip_review` (`bool`), `ci_watching` (`bool`, la app
espera el CI de su PR), `ci_failures` (`u32`, omitido si es `0`) y `ci_sent`
(`Option<String>`, el commit del último fallo del CI que recibió el agente).
Todos son opcionales con
`#[serde(default)]` (y omitidos cuando están vacíos, `false` o `None`), de modo
que una versión anterior sigue leyendo `tasks.json`. Mientras `dashboard`,
`review` o `Workspace.task_card` están activas, `Session::active_tab()` devuelve
`None`, así que ningún pane se lanza ni recibe teclas. Al arrancar (`Session::attach_tasks`), cada
entrada se asocia por `WorkspaceId` o,
si no coincide, por la raíz del proyecto (`root`); si dos entradas apuntan al
mismo proyecto se concatenan sus tareas conservando la vista de la primera. Las
entradas que no coinciden con ningún proyecto quedan en `detached_tasks` (cuyos
ids también entran en `Session::sanitize` para no colisionar) y se reescriben
sin cambios en el siguiente guardado. Si `tasks.json` no existe se ignora sin
aviso; si está ilegible se renombra a `tasks.json.bad` con un `WARN` y se sigue
sin tareas. Al cerrar un proyecto con tareas (`Session::remove_workspace`),
estas se mueven a `detached_tasks` (con su id, raíz y vista), y reabrir la misma
raíz (`Session::add_workspace`) recupera las tareas dejando la vista en
`Principal` y vuelve a sanitizar la sesión. La
UI opera sobre el contexto de la vista activa del proyecto (principal o tarea)
en tabs, acciones, mouse, navegación y renombre, mientras `refresh_projects`
(`hw-ui/src/actions.rs`) usa a propósito solo la tarea principal porque los
worktrees viven fuera del repo y cambiarían la raíz.

`Session::remove_pane` cierra el tab si queda vacío, pero mantiene el proyecto
con `"tabs": []` (sin procesos); solo `Session::remove_workspace` (usado por
`Action::CloseProject`, `⌘⇧W`) lo quita de la sesión. `Session::sanitize`
conserva esos proyectos sin tabs al cargar (una versión anterior que lea ese
`session.json` los descarta). En el arranque (`ensure_startup_pane` en
`hw-ui/src/lib.rs`), si la sesión no tiene ningún pane tras aplicar la carpeta
recibida, abre un tab en la raíz del proyecto activo o, si no hay proyectos,
crea uno en el cwd o el home. En la UI, los proyectos con 0 tabs se dibujan
atenuados en el panel lateral (`view/sidebar.rs`, tanto expandido como en el
rail, sin número de tabs ni punto de estado) y, si el activo no tiene tabs,
`draw_empty_workspace` (`view/mod.rs`) muestra su nombre, su raíz con `~`, el
botón clicable `nueva terminal` (`Hit::NewTab`) y `quitar proyecto` con los
atajos resueltos desde `Keymap` (`chord_for` + `Chord::to_symbols`).

`resume` se guarda (`record_resume` en `hw-ui/src/panes.rs`) cuando cualquier
agente reporta un id válido (`ResumeInfo::new` en `hw_core::resume`: de 8 a 128
letras, dígitos, `-` o `_`, sin empezar por `-`, porque va en un comando) y
puede reanudarse (`LaunchSpec::can_resume`), aunque
`resume_agents` esté apagado, y se borra cuando el agente termina (`Agent {
agent: None }`) o llega `AgentSession(None)`. Al arrancar con `resume_agents =
false` se limpian todos los `resume` cargados. Con `resume_agents = true`, al
lanzar un pane restaurado por primera vez se consume su `resume` una sola vez y,
si la carpeta existe y el agente tiene `resume` en su `LaunchSpec`, se pasa el
comando de `LaunchSpec::resume_command` (en Claude Code, `claude --resume
<uuid>`) en `first_command`.

Las conversaciones de una tarea se guardan además en ella
(`Task.conversations`: agente, sesión, carpeta, perfil, `started`,
`last_used` y `refine`, este último solo si es del refinador), porque `resume` se pierde al cerrar el pane. `record_resume` llama
a `Task::record_conversation` cuando llega una sesión de un pane de la tarea, y
`forget_resume` solo actualiza su fecha: nunca la quita. Una conversación se
reconoce por agente y sesión, y hay un tope de 50 (`MAX_CONVERSATIONS`): al
pasarlo sale la que lleva más tiempo sin usarse. No se escribe en cada cambio de
estado, solo cuando llega una sesión o el agente termina.

La ficha las lista (`draw_task_detail`, `Hit::TaskConversation`) y
`App::resume_conversation` (`hw-ui/src/conversations.rs`) las retoma: si un pane
de la tarea ya la tiene, lo enfoca (`conversation_pane`); si no, abre una tab en
su carpeta con `LaunchSpec::resume_command` como primer comando. Entre el
lanzamiento y la detección del agente, `Launches::resuming` recuerda qué
conversación retoma cada pane, también al abrir la app: así un segundo clic no
la abre dos veces, y al aparecer el agente pasa a `resume` aunque sus hooks no
avisen hasta el primer mensaje. Si el agente no arranca, no se guarda. El perfil
sale de `conversation_profile`: el guardado si todavía existe y es del mismo
agente, si no el de la tarea, y si tampoco, solo el agente. Al abrir la app, los
panes de una tarea usan la misma regla.

`ProjectsFile` guarda en `~/.config/heavyweight/projects.toml`
(`paths::projects_file()`, `config::write_atomic`) cada `[[project]]` con su
`root` (ruta absoluta) y hasta 20 `[[project.command]]` (`name`, `run` y
`timeout` en segundos: 600 si falta, 7200 como máximo). Un proyecto que no
está en el archivo todavía no tiene una decisión; uno que está sin comandos es
un proyecto que la persona decidió no verificar; y un archivo inválido devuelve
un error y no se modifica ni se borra:

```toml
[[project]]
root = "/Users/persona/repo"
[[project.command]]
name = "Tests"
run = "cargo test --workspace"
timeout = 600
```

Los registros de verificación se guardan aparte en
`~/.config/heavyweight/verify/<id de la tarea>/` (`paths::verify_dir()`).
`write_verify_log` (`hw-ui/src/verify.rs`) crea y mantiene la carpeta de cada
tarea con permisos `0700` y cada archivo `<índice + 1>-<slug>.log` (o
`<índice + 1>.log` si el nombre no tiene caracteres ASCII alfanuméricos, vía
`log_file_name`) con permisos `0600` y la salida limpia (`clean_output`). La
carpeta de la tarea se vacía al empezar el primer comando (`index == 0`) de una
nueva verificación y se borra completa (`forget_verification`) al terminar o
descartar la tarea (`finish_close`), al borrarla (`task_list`) o al cerrar el
proyecto (`Action::CloseProject`).

Migración desde Vord (y GerTerm): en el primer arranque, antes de abrir el
log, si no existe `~/.config/heavyweight` pero sí `~/.config/vord` (o
`~/.config/gerterm`), `paths::migrate_from` copia `config.toml`,
`session.json` y `agents/` a `heavyweight.tmp-<pid>` y la renombra a
`heavyweight`. Copia y no mueve: Vord 1.0 puede seguir abierto con su socket y
su guardado de sesión. Sockets, logs, `*.tmp` y `*.bad` no se copian. Si el
socket de Vord acepta conexiones, se registra un WARN y la app muestra un
toast: la sesión copiada es una foto de ese momento.

## Actualizaciones

- **Proceso separado y herramientas del sistema**: para no meter crates de red ni
  hilos propios en la app, la consulta del feed y la instalación corren en el
  subcomando `hw update [--check] [--json] [--notify]`
  (`crates/heavyweight/src/update.rs`), apoyado en herramientas del sistema:
  `/usr/bin/curl` (`-fsSL --max-time 30`), `/usr/bin/ditto -x -k`,
  `/usr/bin/plutil` y `/usr/bin/codesign`. La lógica pura (`Version`,
  `Release`, `evaluate`, `asset_name`, `should_auto_check`, `app_bundle_of`,
  `UpdateState`) vive en `crates/hw-core/src/update.rs`. El feed por defecto es
  el último release de GitHub (`Dellingeer1/heavyweight`) y puede sustituirse
  con `HEAVYWEIGHT_UPDATE_FEED`.
- **Comunicación por IPC y doble fork sin zombis**: `hw-ui/src/update.rs`
  (`spawn_detached_update`) lanza `hw update` mediante un doble fork con
  `/bin/sh -c '"$1" update ... </dev/null >/dev/null 2>&1 &' sh <exe>`: el
  shell termina de inmediato y `App` recoge su estado con `.status()`, dejando
  al hijo huérfano sin crear hilos ni zombis. Con `--notify`, `hw update` envía
  `Request::UpdateStatus` por el socket IPC; `hw-ui/src/ipc.rs` lo entrega a
  `App::handle_update_status`, que actualiza el aviso en la barra de título
  (`view/tabs.rs`) y muestra un toast cuando corresponde.
- **Disparo sin timers**: se revisa al terminar de crear la ventana (`resumed`,
  `AutoCheckTrigger::Startup`) y al recuperar el foco (`WindowEvent::Focused(true)`,
  `AutoCheckTrigger::Focus`). En foco, `should_launch_auto_check` exige
  `config.check_updates = true`, ninguna operación en curso (`is_update_locked`),
  al menos `AUTO_CHECK_RETRY_INTERVAL` (1 h) desde el último intento en memoria
  y `AUTO_CHECK_INTERVAL` (24 h) desde `last_check_unix` en `update.json`. Las
  búsquedas en curso (`UpdateCheck`) vencen a los `UPDATE_CHECK_TIMEOUT` (2 min)
  si el subproceso muere antes de responder.
- **Validación y reemplazo con vuelta atrás**: solo se actualiza un paquete
  `.app` (`app_bundle_of`, o `HEAVYWEIGHT_UPDATE_TARGET` en pruebas). Antes de
  descargar, comprueba permiso de escritura junto al destino
  (`ensure_writable_dir`) y toma un bloqueo exclusivo `update.lock` con el PID
  (`UpdateLock`, que limpia bloqueos huérfanos si `/bin/kill -0` falla).
  Descarga y extrae en un directorio temporal en el mismo volumen
  (`.Heavyweight-update-<pid>`), verifica que haya un único `.app`, que
  coincidan `CFBundleIdentifier` y `CFBundleShortVersionString`
  (`validate_bundle`), y que el requisito designado de la app instalada
  (`codesign -d -r-`) se cumpla en la nueva (`codesign --verify --strict --deep`).
  `replace_app` renombra la app actual a `old.app` y mueve la nueva al destino;
  si el segundo `rename` falla, revierte `old.app` al destino. Tras reemplazar,
  ejecuta `/System/Library/CoreServices/pbs -update`.
- **Confirmación y reinicio**: pulsar el indicador `available` abre un diálogo
  nativo que responde con `UserEvent::UpdateInstallConfirm` (`hw-ui/src/lib.rs`).
  Con el estado `installed` (o al arrancar si `sync_pending_restart_on_startup`
  detecta `pending_restart_version > current`), pulsar el indicador lanza
  `spawn_restart_helper` al salir (`force_quit`): un segundo doble fork con
  `/bin/sh` espera con `kill -0` a que termine el PID actual y abre el `.app`
  con `/usr/bin/open`.
- **Estado en disco**: `~/.config/heavyweight/update.json` (`paths::update_file()`)
  guarda atómicamente `last_check_unix`, `latest_available` y
  `pending_restart_version`.
- **Publicación**: `scripts/release.sh` exige `main` limpio y alineado con
  `origin/main`, tag `vX.Y.Z` libre y notas en `docs/releases/X.Y.Z.md`;
  compila y firma con `scripts/bundle.sh`, valida firma no ad-hoc, versión y
  arquitectura `arm64`, empaqueta `Heavyweight-X.Y.Z-macos-arm64.zip` y publica
  el release con `gh release create`.

## Escala

Regresión 1.0 del 28 de noviembre de 2026 (MacBook Air M4, commit `3483c5c`).
Escenarios y metas en [PLAN_1.0.md](PLAN_1.0.md) §3.

| Escenario | Resultado |
|---|---|
| 40 panes en reposo | 0 fps, 0,0 % de CPU, 0,2 wake-ups/s, 6 hilos, 0 zombies |
| 40 panes con el scrollback lleno | Footprint 1,18 veces lo que dan las celdas × 24 B (límite 1,3; 1,24 en MiB) |
| 20 agentes, 10 escribiendo | CPU 6,7 %, 7 hilos; el frame tarda 0,37 ms en promedio y 0,65 ms en el máximo |
| Entrada con esa carga y un `cat` de 100 MB en un pane oculto | p95 4,7 ms, máximo 9,5 ms |
| Con un `cat` masivo en el pane visible vecino | p95 33,3 ms (sin meta; igual que antes) |
| Arranque con 40 panes | Listo en 146 ms; primer frame en 58,6 ms |
| Soak de 4 h con 10 agentes | Footprint plano en 282 MB desde ~40 min; Δneto −4,1 MB; 69 fds, 8 hilos, 0 zombies |
| Límite (sin meta): 100 panes y 20 `cat` a la vez | p95 20,7 ms, máximo 26,4 ms, CPU 12,3 %, 422 MB; tras 20 s, CPU 0,0 % |

## Camino al daemon

La UI no toca los PTY: envía `Command`s, recibe `ReactorEvent`s y lee el grid
con `PaneHandle.term`. Para separar en daemon:

1. `hw daemon` ejecuta `Reactor` y el modelo.
2. El socket IPC (ya existente) transporta los comandos y eventos, más los bytes
   crudos del PTY por pane.
3. La UI mantiene un `Term` espejo por pane alimentado con esos bytes, más un
   snapshot inicial al conectarse.

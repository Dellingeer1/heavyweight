# Heavyweight como orquestador

Estado (2026-12-17): las fases 1 a 4 están implementadas (visor de diffs y
comentarios, `hw task pr`/`done`, bandeja/PR/merge/subagentes y delegación con
`hw task new`/`list`/`show`/`wait`); la fase 5 (perfiles) sigue en diseño
(acordado sobre `f1352c5`). Complementa [docs/TAREAS.md](TAREAS.md), que
describe el diseño base de las tareas.

## 1. Qué queremos

Un espacio de trabajo personal para desarrollar con agentes, tanto en proyectos
personales como del trabajo. Es el puente entre la persona, la orquestación y
los agentes con sus subagentes. La persona decide qué se hace y qué se acepta;
los agentes hacen el trabajo; Heavyweight mantiene el orden y muestra lo que
necesita atención.

Heavyweight sigue siendo una capa fina sobre `git`, `gh` y la terminal. No
razona ni planifica: eso lo hacen los agentes.

Ciclo propuesto de una tarea:

1. La crea la persona o un agente.
2. El agente trabaja en su worktree, hace los commits y abre el PR en borrador.
3. La tarea aparece como «para revisar».
4. La persona lee el diff en la app y comenta líneas; los comentarios vuelven al
   mismo agente.
5. La persona aprueba: el PR sale de borrador, se hace squash merge y se limpian
   el worktree y la rama.

## 2. Niveles y quién controla qué

| Nivel | Qué controla |
|---|---|
| Persona | Crea, revisa, aprueba y descarta tareas |
| Agente orquestador (opcional) | Crea y lanza tareas, espera resultados y resume |
| Agente de la tarea (terminal principal) | Implementa, commitea, abre el PR en borrador y declara que terminó |
| Subagentes | Viven dentro del agente de la tarea; Heavyweight solo los muestra |

Reglas de control:

- Aprobar, mergear, descartar y borrar ramas son acciones de la persona en la
  app. `hw task` no tendrá comandos para eso.
- Esto ordena el flujo, pero no es una barrera de seguridad: un agente con
  acceso a `gh` o `git` puede usarlos directamente. Los límites reales son los
  permisos del agente y la protección de ramas en GitHub.
- Nada se lanza a escondidas: todo agente lanzado con `hw task` corresponde
  a una tarea visible en la lista. La persona puede seguir abriendo agentes
  sueltos en las terminales del proyecto.
- Habrá un máximo de tareas lanzadas por agentes a la vez, porque el cuello de
  botella pasa a ser la revisión.
- El historial de una tarea conserva el enlace a su PR, si tiene, y el
  resumen escrito por el agente, aunque tras el merge se borre la rama local
  (§6).

## 3. Principios técnicos que se mantienen

Se mantienen los principios descritos en [AGENTS.md](../AGENTS.md) y
[docs/TAREAS.md](TAREAS.md):

- Exactamente dos hilos propios (UI y reactor).
- Cero trabajo en reposo, sin timers ni polling.
- Sin dependencias pesadas ni integraciones externas dentro de la app.
- Sin etapas modeladas: «para revisar» no será una etapa, sino una marca que
  pone el agente.

**Compatibilidad de `tasks.json`:** los datos nuevos irán en campos opcionales
con `#[serde(default)]` en `Task` (`crates/hw-core/src/task.rs`). No se
agregarán variantes a `TaskStatus` ni a `WorkspaceView`: la versión anterior de
la app no podría leerlas y apartaría el archivo como `tasks.json.bad`
(`crates/hw-core/src/persist.rs`).

## 4. Visor de diffs (fase 1)

**Implementado (2026-12-16):** lo que difiere del diseño siguiente es: la tecla `m` para marcar o desmarcar un archivo como visto (y avanzar al siguiente sin ver), con una marca (`FileMark`) que comprueba tamaño y fecha de modificación del archivo además de las cantidades de líneas; la confirmación extra con `s` cuando el estado en reposo del agente no proviene de los hooks; el regreso automático de los comentarios a pendientes si el agente se cierra antes de pasar a trabajar tras el envío; y que los comentarios ya enviados desaparecen del diff si su línea cambia o deja de estar en el diff.

### 4.1 Qué muestra y cómo se abre

- **Qué mostrará:** lista de archivos a la izquierda (estado, líneas agregadas
  y quitadas, marca de visto y cantidad de comentarios) y el diff unificado del
  archivo seleccionado a la derecha, con números de línea.
- **Desde dónde se abrirá:** con `v` en la lista de tareas (hoy abre una tab
  con `git diff`) y con una acción propuesta `review_task` en `[keys]` desde
  dentro de la tarea.
- **Contra qué comparará:** la carpeta de trabajo contra el punto donde la
  rama se separó de su base, para incluir commits, cambios sin commitear y
  archivos nuevos. Hoy `v` usa `git diff <base>...HEAD` (`diff_command` en
  `crates/hw-ui/src/task_close.rs`) y omite lo que no está en un commit. Sin
  worktree propio comparará contra `HEAD`.

### 4.2 Comandos de git

Se ejecutarán en segundo plano mediante el ejecutor del reactor
(`Reactor::run_command` en `crates/hw-term/src/reactor.rs`):

- **Lista:** `git diff --raw --numstat -z --no-ext-diff --no-textconv -M --merge-base <base>`
- **Archivos sin seguimiento:** `git ls-files --others --exclude-standard -z`
- **Un archivo:**
  `git --literal-pathspecs diff --no-color --no-ext-diff --no-textconv -M --merge-base <base> -- <ruta>`
  (en un renombre se pasan la ruta anterior y la nueva). `--literal-pathspecs`
  evita que un archivo como `[id].tsx` se interprete como patrón.
- **Un archivo sin seguimiento:**
  `git diff --no-color --no-ext-diff --no-textconv --no-index -- /dev/null <ruta>`,
  que termina con código 1 cuando hay diferencias y eso no es un error.
- **Sin worktree propio:** `HEAD` en lugar de `--merge-base <base>`.

Todos llevarán `GIT_OPTIONAL_LOCKS=0` para no tomar `index.lock` mientras el
agente usa git. `--no-ext-diff` y `--no-textconv` evitan ejecutar programas
externos configurados en git.

*Nota:* estos comandos se comprobaron el 2026-12-16 con git 2.56 en un
repositorio temporal, con cambios commiteados, sin commitear, un renombre con
espacios y un archivo nuevo. `--literal-pathspecs` no formó parte de esa
prueba; lo cubren los tests de la pieza 1.

### 4.3 Costo, actualización, estado y visto

- **Costo:** cada archivo se pedirá al seleccionarlo, así el límite de 1 MiB
  por salida (`MAX_COMMAND_OUTPUT` en `crates/hw-term/src/reactor.rs`) se aplica
  por archivo; si se corta, el visor lo avisará. Solo se dibujarán las líneas
  visibles. 0 fps mientras se lee. Los binarios solo se nombrarán.
- **Actualización:** al abrir el visor, al enfocar la ventana y cuando el
  agente de la tarea pase de trabajando a en reposo, sin vigilar archivos. Se
  conservarán el archivo elegido y la posición.
- **Estado:** en memoria, en `App` (`crates/hw-ui/src/lib.rs`), fuera de
  `WorkspaceView`. Con el visor abierto no habrá panes visibles ni el teclado
  llegará a la terminal, igual que en la vista global.
- **Visto:** se marcará por archivo y se quitará solo si el diff de ese archivo
  cambia.

### 4.4 Comentarios

- Se escribirán sobre una línea con el `TextArea` existente
  (`crates/hw-ui/src/text_area.rs`) y se juntarán; un comando los enviará
  todos en un solo mensaje, con archivo, línea, texto de la línea y comentario.
- Se guardarán en la tarea (campo opcional en `tasks.json`) para no perderlos
  al cerrar.
- Si la línea cambió después, el comentario se mostrará como desactualizado y
  se enviará igual, con la línea citada.
- Solo se enviarán a un pane con un agente detectado, nunca a un shell, donde
  el texto se ejecutaría.
- Solo se enviarán con el agente en reposo. Si está trabajando o esperando un
  permiso, quedarán en cola y saldrán cuando termine el turno, para no
  responder un permiso por accidente.
- Irán como pegado entre corchetes (bracketed paste), sin caracteres `ESC`, y
  después `Enter`.
- Al enviarse quedarán marcados como enviados.

### 4.5 Alcance y piezas

**Fuera de la fase 1:** resaltado de sintaxis, vista lado a lado, editar
archivos y aceptar cambios por fragmento.

**Piezas** (cada una compila y pasa los tests por sí sola):

| Pieza | Dónde | Contenido |
|---|---|---|
| 1 | `crates/hw-core/src/git.rs` | Argumentos de los comandos y lectura de la lista (`--raw --numstat -z`), con tests de renombres, espacios, binarios y archivos nuevos |
| 2 | `crates/hw-core/src/diff.rs` (nuevo) | Lectura del diff unificado a fragmentos y líneas con sus números; tests de archivo nuevo, borrado, renombrado, sin salto de línea final y salida cortada |
| 3 | `crates/hw-ui/src/review.rs` (nuevo) | Estado del visor, carga de la lista y de cada archivo en segundo plano, descarte de respuestas viejas y actualización |
| 4 | `crates/hw-ui/src/view/review.rs` (nuevo) | Dibujo de la lista y del diff, hitboxes y desplazamiento con rueda |
| 5 | `crates/hw-ui` | Teclado, `v`, acción `review_task`, tabla de atajos y hints |
| 6 | `crates/hw-core/src/task.rs` y `crates/hw-ui` | Modelo de comentarios en `task.rs`, escritura en el visor, envío y cola según el estado del agente |
| 7 | `docs/` | Documentación y bloque nuevo en `docs/TEST_PLAN.md`; QA al final |

**Criterio para dar por buena la fase:** revisar una tarea real completa, con
comentarios y correcciones del agente, sin salir de Heavyweight.

## 5. `hw task` para los agentes (fases 2 y 4)

Las fases 2 (`pr` y `done`, en `crates/heavyweight/src/task_cli.rs`) y 4
(`new`, `list`, `show` y `wait`, en `crates/heavyweight/src/task_delegate.rs`)
de `hw task` ya están implementadas.
Son peticiones nuevas del IPC: ningún hook depende de ellas, cumpliendo las
reglas de compatibilidad de [AGENTS.md](../AGENTS.md).

### 5.1 Fase 2: cerrar su trabajo

**Implementado (2026-12-16):** respecto al diseño siguiente, las instrucciones
de cierre (`git::task_instructions`) se pasan con `--append-system-prompt`
antes de `agent_args` al lanzar, relanzar o reanudar (`hw_core::resume::command`)
una tarea (sin rama propia solo se menciona `hw task done`; si ya usas
`--append-system-prompt` en `agent_args`, gana el tuyo); Heavyweight no
preautoriza `hw task …` en Claude Code (la primera vez puede pedir permiso o
permitirse con `Bash(hw task pr:*)` y `Bash(hw task done:*)`); si la tarea ya
tiene PR, `hw task pr` solo sube los commits nuevos; y si `gh pr create --draft`
falla (por ejemplo, si el repositorio no admite borradores) o el remoto no es de
GitHub, la rama queda subida, no se abre el navegador ni se crea un PR normal y
responde con error al agente (`hw task pr` acepta también `--body-file` y
`--pane`). La marca «para revisar» se quita al pasar el agente de la tab
principal de reposo a trabajando (mensaje nuevo, también comentarios del visor)
o al terminar la tarea —responder un permiso en el mismo turno no la quita—,
y el resumen (hasta 2000 caracteres) se muestra al pie de la columna de archivos
del visor y en la ficha de la tarea (también en el historial).

- `hw task pr --title … --body …`: subirá la rama y abrirá el PR en borrador
  con el flujo existente (`App::create_pr` en `crates/hw-ui/src/task_close.rs`).
  Hoy el título y el cuerpo del PR salen del título y la descripción de la
  tarea (el prompt); así los redactará el agente.
- `hw task done --summary …`: marcará la tarea «para revisar» y guardará el
  resumen. La marca se quitará cuando el agente vuelva a trabajar por un
  mensaje nuevo.
- La tarea se deducirá de `HEAVYWEIGHT_PANE_ID`.
- El agente conocerá estos comandos porque el lanzamiento se los indicará con
  `--append-system-prompt` de Claude Code, aparte del prompt de la tarea.

### 5.2 Fase 4: delegar

**Implementado (2026-12-17):** `hw task new` (con `--title`, `--description` /
`--description-file`, `--launch`, `--worktree` / `--no-worktree`, `--link`,
`--pane` y `--json`), `hw task list [--all] [--pane] [--json]`,
`hw task show ID [--json]` y `hw task wait ID [--timeout SEG] [--json]` (24 h por
defecto; código `3` si se agota el tiempo). `wait` responde sin polling mediante
`TaskWaiter` cuando la tarea queda para revisar, necesita input, pasa a reposo
tras haber trabajado o termina. `[tasks] max_agent_tasks` (`3` por defecto; `0`
impide lanzar) cuenta tareas abiertas lanzadas por agentes, incluidas las que se
están preparando, y rechaza `--launch` sin crear la tarea si se supera. Las
tareas creadas por agentes llevan `by_agent`, nunca cambian la vista de la
persona y arrancan su pane al lanzarse aunque no esté a la vista. Aprobar,
mergear, descartar y borrar siguen sin comando en `hw task`.

- Comandos propuestos:
  `hw task new --title … --description … [--launch] [--link URL]`,
  `hw task list`, `hw task show` y `hw task wait`.
- `wait` dejará la conexión abierta y la app responderá cuando la tarea pase a
  «para revisar», quede bloqueada o termine. El reactor ya admite respuestas
  diferidas (`Command::IpcReply` en `crates/hw-term/src/reactor.rs`), así que
  no hará falta polling.
- Habrá un máximo de tareas simultáneas lanzadas por agentes en `[tasks]`; al
  superarlo, `--launch` devolverá un error claro.
- **Tareas externas (GitHub Issues, Jira, Linear):** un agente las leerá con
  sus propias herramientas y las creará con `--link`. Heavyweight guardará su
  propia lista y solo enlazará al original; no sincronizará estados.

## 6. Bandeja y estado del PR (fase 3)

**Implementado (2026-12-17):** orden extendido en `list_rank` (`necesita input`,
`para revisar`, `fallan los checks`, `cambios pedidos`, `con conflictos`,
`mergeado`, `listo`, `trabajando`, `en reposo`, `con PR`/`PR cerrado`,
`pendiente`) y conteo de PR con problemas y mergeadas en «Todas las tareas»;
consulta en segundo plano con `gh pr view --json` (de a uno, al entrar a la
lista, abrir el visor o volver a la ventana, con 60 s mínimos por tarea y
reconsulta tras crear/actualizar el PR o intentar mergear; si falla conserva el
estado anterior sin avisar, y en checks repetidos toma la ejecución más
reciente), columna del PR (`#12`, `borrador`, `✓`/`✗`/`…`) y botón `Ver cambios`
en la ficha de la tarea; aprobar y mergear con `M` dos veces o el botón
`Aprobar y mergear` (visor y ficha), validando estado local y del PR, quitando
el borrador, ejecutando `gh pr merge --squash --match-head-commit <commit>` y
dejando la tarea abierta si queda en cola (avisando si hay comentarios sin
enviar); y limpieza de la rama local con `git update-ref -d refs/heads/<rama>
<commit del PR>` al terminar cualquier tarea con PR mergeado (sin tocar la rama
remota).

**Implementado (2026-12-17) — Subagentes:** `hw integration install claude`
instala además `SubagentStart` (`hw hook subagent-start`) y `SubagentStop`
(`hw hook subagent-stop`), que envían la petición nueva `Request::Subagent` (en
lugar de un campo en `Report`; si la app abierta es anterior, responde error y el
hook lo ignora), y `Stop` mantiene `working` mientras `background_tasks`
incluya subagentes `running` (otros tipos, como `shell`, no cuentan). Al pasar a
reposo se vacía la cuenta. La barra lateral muestra
`working · 3s · 2 subagentes` y la lista `trabajando · 2 subagentes`.

- **Orden de la bandeja:** «Todas las tareas» se ordenará por lo que necesita
  a la persona: agente bloqueado, para revisar, CI en rojo y cambios pedidos;
  después lo que está trabajando, lo que espera a otros y lo pendiente.
  Extenderá `list_rank` (`crates/hw-core/src/task.rs`).
- **Estado del PR:** se consultará con `gh pr view --json` al abrir la lista o
  enfocar la ventana, con un intervalo mínimo entre consultas.
- **Aprobar desde la app:** en dos pasos: quitar el borrador y
  `gh pr merge --squash`.
- **Limpieza tras el merge:** quitar el worktree y borrar la rama local solo si
  el PR figura como mergeado y su último commit coincide con el de la rama
  local. Resuelve lo que [docs/TAREAS.md](TAREAS.md) dejó abierto en §2.5.
- **Subagentes:** mostrar cuántos tiene en marcha cada agente, con los hooks de
  inicio y fin de subagente de Claude Code y un campo opcional en
  `Request::Report` (`crates/hw-core/src/ipc.rs`). Solo lectura. Por verificar
  qué eventos entrega la versión instalada.

## 7. Perfiles (fase 5)

Cada equipo tiene su propio `config.toml`, así que los perfiles solo hacen falta
para separar cuentas o reglas dentro de un mismo equipo; por eso van al final.

Un perfil agrupará: agente y sus argumentos, rama base, remoto, política de PR,
comando de preparación del worktree y variables de entorno. Cada proyecto usará
un perfil. Vivirán en `config.toml` del usuario, nunca en el repositorio del
proyecto.

Ejemplo TOML propuesto:

```toml
[profiles.trabajo]
agent_args = "--model opus"
base = "origin/develop"
pr = "manual"
setup = "./scripts/preparar.sh"

[profiles.trabajo.env]
GH_CONFIG_DIR = "~/.config/gh-trabajo"
CLAUDE_CONFIG_DIR = "~/.claude-trabajo"

[projects."~/ruta/al/proyecto"]
profile = "trabajo"
```

- `pr = "draft"` (por defecto): el agente abre el PR en borrador al terminar.
  `pr = "manual"`: `hw task pr` no abre nada y la persona lo crea después de
  revisar; útil si cada PR dispara CI o avisos.
- `setup` correrá una vez al crear el worktree; servirá para instalar
  dependencias o preparar archivos locales ignorados por git.
- Las variables separarán cuentas mediante carpetas de configuración.
  Heavyweight no leerá credenciales y la configuración no deberá contener
  tokens.
- **Cambios necesarios en el código actual:** `SpawnOptions`
  (`crates/hw-term/src/reactor.rs`) todavía no acepta variables de entorno
  propias; `CommandSpec` sí tiene `env`. Además, `claude_hooks`
  (`crates/heavyweight/src/main.rs`) instala siempre en `~/.claude` y deberá
  poder instalar en la carpeta de cada perfil.

## 8. Fases

| Fase | Alcance |
|---|---|
| 1 | Visor de diffs y comentarios |
| 2 | `hw task pr` y `hw task done`, marca «para revisar» |
| 3 | Bandeja, estado del PR, aprobar, merge, limpieza y subagentes |
| 4 | `hw task new`, `hw task list`, `hw task show` y `hw task wait` |
| 5 | Perfiles |

Cada fase debe servir por sí sola; antes de empezar la siguiente se usará la
anterior en trabajo real.

**Para después:** revisar PR de otras personas con el mismo visor, resaltado de
sintaxis, otros agentes además de Claude Code y selector de modelo por tarea.

## 9. Decisiones del 2026-12-16

| Tema | Decisión |
|---|---|
| Visor de diffs propio | Sí; reemplaza «no se construye un visor propio» |
| Quién abre el PR | El agente, en borrador, configurable por perfil |
| Quién aprueba y mergea | La persona |
| Tareas externas | Solo enlace (`--link`), sin sincronizar |
| `hw task` | Entra en las fases 2 y 4 |
| Etapas | Siguen sin modelarse |

## 10. Por verificar

- **Comprobado (2026-12-16, Claude Code 2.1.351, sesión real):** los eventos de
  subagentes `SubagentStart` y `SubagentStop` existen y traen `agent_id`, y
  `Stop` trae `background_tasks`.
- **Comprobado (2026-12-16, Claude Code 2.1.351):** `claude` recibe bien un pegado
  entre corchetes de varias líneas seguido de `Enter` enviado por Heavyweight.
- PR en borrador en repositorios privados según el plan de GitHub; **decidido
  (2026-12-16):** si se rechaza, `hw task pr` devuelve error y no abre un PR
  normal.
- Que `hw` esté en el `PATH` de los agentes (**resuelto en permisos
  (2026-12-16):** Heavyweight no lo preautoriza; Claude Code pide permiso la
  primera vez y puede habilitarse con `Bash(hw task pr:*)` y
  `Bash(hw task done:*)`).

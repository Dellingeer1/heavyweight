# Plan maestro de Heavyweight

Estado (2026-12-31): E0 a E7 hechas. **Siguiente: E8** (Atención y continuidad): conversar su diseño y escribir sus piezas.

Este documento fija el rumbo del proyecto: hacia dónde va, cómo se trabaja y
qué sigue. Los diseños detallados de lo ya construido están en
[TAREAS.md](TAREAS.md) y [ORQUESTADOR.md](ORQUESTADOR.md), y la arquitectura
actual en [ARCHITECTURE.md](ARCHITECTURE.md).

## 1. Cómo se usa este plan

El plan es orgánico, como el desarrollo:

- **Fijo:** el norte (§2), los principios (§3) y los acuerdos (§6). Cambian
  solo con una decisión nueva, anotada en §6 con su fecha y su porqué.
- **Dirección:** las épicas de la hoja de ruta (§4), una línea cada una.
  Pueden cambiar de orden, aparecer o desaparecer.
- **Detalle:** solo la épica siguiente tiene sus piezas escritas. Al
  empezarla se conversa su diseño con la persona; si necesita un diseño técnico
  largo, va en `docs/diseno/E<n>-<nombre>.md`.

**Unidades e ID:** épica (`E2`) y pieza (`E2.1`); una épica grande puede tener
fases (`E5.1`, con piezas `E5.1.1`). Una pieza es un cambio del tamaño de un
commit, que compila y pasa los tests por sí solo. Los ID nunca se renumeran ni
se reutilizan.

**Estados de una pieza:** `- [ ]` pendiente, `- [x]` hecha y `- [-]`
descartada (con el motivo en la misma línea), con el ID en negrita
(`- [ ] **E2.1** …`). Cuando Heavyweight lea planes (E9) se fijará el formato
definitivo; mientras tanto, este.

**En cada sesión:**

1. Al empezar, leer «Siguiente», la tabla de §4 y la épica detallada.
2. Al cerrar una pieza, marcarla `[x]` en el mismo commit que la termina.
3. Si cambió una decisión, anotarla en §6. Un pedido nuevo se agrega como
   pieza de la épica en curso o en §7 (Ideas) antes de hacerlo.
4. Al cerrar una épica: una línea en la bitácora (§8), conversar y detallar la
   siguiente, y actualizar «Siguiente».

### Forma de trabajo

| Rol | Qué hace |
|---|---|
| Persona | Decide el rumbo, aprueba el diseño de cada épica, revisa y mergea |
| Agente de la tarea (la sesión con la que conversa la persona) | Diseña con la persona, escribe briefs, reparte en subagentes, revisa lo que entregan, decide las pruebas, commitea e instala |
| Subagentes de desarrollo | Implementan una pieza por brief (uno o dos archivos por brief rinde mejor que uno grande) |
| Subagente de documentación | Actualiza README y `docs/` según AGENTS.md |
| Subagente de QA | Corre los bloques de `docs/TEST_PLAN.md` con `./scripts/hw-test.sh` al final de cada épica |

### Definición de terminado

- **Pieza:** `cargo fmt`, `clippy -D warnings` y `cargo test` en verde;
  documentación al día según AGENTS.md; marcada `[x]` aquí.
- **Épica:** sus bloques del plan de pruebas en PASS (bloque nuevo si hace
  falta), instalada con `./scripts/bundle.sh --install` y anotada en la
  bitácora.
- **Pantalla nueva:** 0 fps y ningún timer mientras se mira; atajos en `⌘?`,
  objetivos para los hints `f`, lugar en `⌘←`/`⌘→` y, cuando exista la paleta
  (E7), entrada en ella.

## 2. El norte

Heavyweight es una **software factory nativa y local**: un desarrollador
dirige varios agentes de IA desde su Mac, sin perder control ni orden. La
persona decide qué se hace y qué se acepta; los agentes hacen el trabajo;
Heavyweight mantiene el orden, muestra lo que necesita atención y hace barato
revisar.

Se orienta por las capas que tiene una software factory en la práctica. Cada
épica debe fortalecer al menos una:

1. **Intención:** qué hay que hacer y cómo saber que quedó bien.
2. **Descomposición:** de una idea grande a tareas chicas e independientes.
3. **Ejecución aislada:** cada agente en su worktree, en paralelo.
4. **Verificación automática:** tests, lint, CI y agentes revisores, antes de
   que el trabajo llegue a la persona.
5. **Revisión humana:** diff, comentarios y aprobación.
6. **Integración:** merge y limpieza.
7. **Retroalimentación:** si algo falla, el agente corrige; el conocimiento del
   proyecto mejora con el tiempo.
8. **Visibilidad:** qué hace cada agente, dónde se trabó y cuánto cuesta.

Hoy Heavyweight cubre la 3, la 5 y la 6, y parte de la 2 y la 8. Lo que más
falta es la 1, la 4 y la 7.

La fábrica es un **flujo, no un lote**: muchas tareas avanzan a la vez, cada
una en su etapa; algunas se detienen (piden input, falla la verificación), se
revisan y siguen; los requerimientos cambian y se itera.

**Escala de referencia:** unas 5 tareas con agentes en paralelo, bien
controladas. No es un límite, sino lo que una persona alcanza a revisar con
comodidad; la app debe seguir liviana con muchas más. La persona seguirá
siendo el cuello de botella, y está bien: aun así el desarrollo se acelera.

**Lo que no es:** un editor de código (se integra Neovim), un navegador, una
app móvil ni un servicio en la nube; un sistema de etapas; un sincronizador
con Jira, Linear o GitHub Issues; una base de datos propia.

## 3. Principios

1. **Vista sobre lo que ya existe** (git, archivos, terminal, `gh`), no un
   sistema propio: la configuración y las tareas viven en el equipo; los planes,
   en el repo de cada proyecto.
2. **Cero costo en reposo:** se lee al mostrarse, 0 fps y ningún timer sin
   actividad. Dos hilos propios (UI y reactor), sin importar cuántas
   terminales haya.
3. **La persona decide:** aprobar, mergear y descartar son suyos. Los agentes
   proponen (PR en borrador, `hw task done`).
4. **Orgánico:** se avanza de a poco; primero lo barato y de solo lectura; lo
   caro, solo cuando la práctica lo pida.
5. **Varios agentes desde el principio:** ninguno es fijo; cada agente se
   describe con datos (manifests) y cada rol usa un perfil configurable.
6. **Configurable desde la app:** lo que a la persona le importa cambiar se
   cambia en la pantalla de configuración, sin editar archivos ni pedírselo a
   un agente.
7. **Agnóstico al lenguaje:** lo que depende de cada lenguaje vive en recetas
   guardadas como datos y en el conocimiento de los agentes, no en el código de
   la app.
8. **Teclado primero:** toda acción tiene atajo, está en `⌘?` (y en la paleta,
   cuando exista) y todo lo clicable tiene hint.
9. **Compatibilidad:** `tasks.json` e IPC solo crecen con campos opcionales;
   los hooks no dependen de peticiones nuevas (AGENTS.md).
10. **Sin dependencias pesadas:** cada dependencia nueva se justifica por su
    costo en tamaño, hilos y wake-ups.

## 4. Hoja de ruta

| ID | Épica | Qué trae | Estado |
|---|---|---|---|
| E0 | Base existente | Terminal, tareas con worktrees, visor de cambios, PR y merge desde la app, delegación con `hw task` | hecha |
| E1 | Plan maestro | Este plan, acordado en conversación | hecha |
| E2 | Cerrar lo abierto | Lo que quedó pendiente de decidir o probar en E0 | hecha |
| E3 | Configuración | Modal de configuración con secciones, con lo que existe hoy y el límite opcional de tareas de agentes | hecha |
| E4 | Agentes | Agente por defecto configurable, perfiles, perfil por rol (orquestador, refinador, agente de la tarea, revisor), Antigravity CLI, Pi, Codex y OpenCode, conversaciones de cada agente guardadas en la tarea | hecha |
| E5 | Backlog | Captura rápida, tipo de tarea (idea, feature, fix), orden manual, refinar con un agente | hecha |
| E6 | Verificación y revisión | Diagnóstico del proyecto, comandos de verificación, puerta de `hw task done`, verificación visible, agente revisor, CI que vuelve al agente | hecha |
| E7 | Git y código | Git a la vista, visor de cambios del proyecto, función y cambio dentro de la línea en el visor, paleta `⌘P`, archivos `⌘O`, árbol, búsqueda, abrir en Neovim | hecha |
| E8 | Atención y continuidad | Atajo «siguiente que necesita atención», Dock que cuenta todo, reanudar mejor, reiniciar en reposo, el Mac no se duerme | pendiente |
| E9 | Planes y orquestador | La app entiende planes, tarea desde una pieza, orquestador de nivel 2 con sus frenos | pendiente |

E8 son piezas chicas que se pueden intercalar en cualquier momento. La
reorganización interna de la interfaz (pantallas y componentes reutilizables)
no es una épica propia: se hace dentro de la primera épica que la necesite.

### E0 · Base existente (hecha)

- [x] **E0.1** Terminal 1.0: reactor, PTY nativo, render Metal, búsqueda, modo navegación ([PLAN_1.0.md](PLAN_1.0.md))
- [x] **E0.2** Tareas con worktrees: lista, modal, lanzar, PR, terminar, historial, vista global, atrás/adelante ([TAREAS.md](TAREAS.md))
- [x] **E0.3** Visor de cambios con comentarios al agente y marca de visto ([ORQUESTADOR.md](ORQUESTADOR.md) §4)
- [x] **E0.4** `hw task pr` y `hw task done`, marca «para revisar» (ORQUESTADOR.md §5.1)
- [x] **E0.5** Bandeja, estado del PR, aprobar y mergear, limpieza y subagentes (ORQUESTADOR.md §6)
- [x] **E0.6** Delegación: `hw task new`, `list`, `show` y `wait` (ORQUESTADOR.md §5.2)

### E1 · Plan maestro (hecha)

- [x] **E1.1** Conversación del plan en 10 temas y este documento
- [x] **E1.2** AGENTS.md remite al plan
- [x] **E1.3** TAREAS.md y ORQUESTADOR.md quedan como diseño detallado de E0

### E2 · Cerrar lo abierto

Lo que quedó pendiente en TAREAS.md §8 y ORQUESTADOR.md §10. Diseño acordado
el 2026-12-20 (§6, «E2 · Cerrar lo abierto»). Orden: E2.3, E2.2, E2.1
(hecha en la sesión con subagentes), E2.4 y E2.5 con la próxima tarea real.

- [x] **E2.1** Ficha de la tarea como pestaña: el título de la tarea pasa a ser la primera pestaña de la barra; con clic, `⌘I` o su hint `f`, el área principal muestra la ficha que ya existe para las tareas sin tabs (descripción, resumen, rama, worktree, PR y botones) en lugar de la terminal; cualquier tab, `⌘1`…`⌘9` o Esc vuelve a la terminal. Estado transitorio, fuera de `tasks.json` y del historial `⌘←`/`⌘→`
- [x] **E2.2** Dentro de una tarea con worktree, la ruta de la derecha de la barra muestra el worktree (en la tarea principal o sin worktree, la raíz del proyecto), recortada por el inicio y con la ruta completa en el tooltip
- [x] **E2.3** Los agentes que Heavyweight lanza o reanuda en una tarea reciben `--allowedTools` con `hw task pr`, `done`, `list`, `show` y `wait`; `hw task new` sigue pidiendo permiso. Opción `[tasks] allow_task_commands`, encendida por defecto. No se toca `~/.claude/settings.json`. Se prueba con Claude real antes de instalarla
- [x] **E2.4** Bloque nuevo de `docs/TEST_PLAN.md`, que corre `gemini-qa` con `hw-test.sh` y Claude real: prompt inicial tras la pantalla de confianza, lanzar sin worktree, `⌘←`/`⌘→` con Claude enfocado, reanudar la tab principal, pegado de varias líneas y teclas muertas en la descripción (salvo que la persona confirme que ya escribe tildes sin problemas), la preautorización (E2.3), la ficha (E2.1) y `git worktree add`/`fetch` en un repo grande sintético sin bloquear la UI. Descartados: la composición IME y la revisión visual de colores, toasts y etiquetas (§6) Resultado (2026-12-20): PASS; quedan BLOCKED la reanudación con --resume (E4), las teclas muertas (la persona las usa a diario), la confirmación de permiso con allow_task_commands = false (el modo automático de Claude Code no muestra el aviso; E2.3 se probó a mano) y los clics con el puntero (sin comando en el arnés). La pantalla de confianza no apareció porque la carpeta temporal ya era de confianza: se comprueba en E2.5.
- [x] **E2.5** Ciclo completo en una tarea real: la persona crea la tarea, su agente abre el PR en borrador, la persona revisa con comentarios, el agente corrige, y se aprueba y mergea sin salir de la app. Se hace con la próxima tarea real (E2.1 se hizo en la sesión, a pedido de la persona)

### E3 · Configuración

Diseño acordado el 2026-12-21 (§6, «E3 · Configuración»). Las piezas se hacen
en este orden, en un solo PR y con un commit por pieza.

- [x] **E3.1** Modal de `⌘,` con secciones a la izquierda y las opciones a la derecha: los 9 interruptores de hoy en su sección más `allow_task_commands`, teclado, clic, scroll, franja de aviso si `config.toml` tiene un error (con las opciones de solo lectura) y «Abrir config.toml» al pie de las secciones
- [x] **E3.2** Escritura general en `config.toml` (`hw-core`): texto, números y quitar una clave para volver al valor por defecto, conservando los comentarios
- [x] **E3.3** Control de número: tamaño de fuente de la terminal y de la interfaz, interlineado, ancho de la barra lateral y líneas de scrollback
- [x] **E3.4** Control de texto: shell, carpeta de worktrees, rama base, remoto y argumentos del agente, con el error de validación bajo el campo
- [x] **E3.5** Lista desplegable: Option como Alt, carpeta de las tabs nuevas, agente por defecto y fuente de la terminal
- [x] **E3.6** Límite opcional de tareas lanzadas por agentes: interruptor y número, sin límite por defecto
- [x] **E3.7** Colores: fondo, texto y acento, con muestra y código hex; vacío es el color del tema
- [x] **E3.8** Sección Atajos, de solo ver: los mismos de `⌘?` y las traducciones por agente
- [x] **E3.9** Bloque de pruebas del modal (P) en `docs/TEST_PLAN.md`, que se corre junto con los bloques A y D, e instalación. Resultado (2026-12-21): PASS en los tres. Gemini midió el bloque A y se cortó por errores de conexión antes de escribir el reporte; D y P los corrió el agente de la tarea con los comandos del plan

### E4 · Agentes

Diseño acordado el 2026-12-22 (§6, «E4 · Agentes»). Se pensó en cuatro tareas,
cada una con su PR; al final la persona pidió hacerla entera en una sola.

**Tarea 1 · Diseño y adaptador**

- [x] **E4.1** Adaptador de agente como datos: sección `[launch]` en el manifest con el comando, los permisos de `hw task`, las instrucciones, el prompt y la reanudación. Claude Code pasa a usarla y su comando queda idéntico; los demás agentes siguen abriendo un shell hasta su pieza

**Tarea 2 · Perfiles**

- [x] **E4.2** Perfiles en `config.toml` (agente, modelo, esfuerzo y argumentos extra) y perfil del rol «agente de la tarea». `[tasks] agent` y `agent_args` pasan a ser el perfil inicial, sin que la persona tenga que cambiar nada. El manifest suma cómo pasar el modelo y el esfuerzo
- [x] **E4.3** Elegir el perfil en el modal de nueva tarea y con `hw task new --profile`; la tarea lo guarda y lo usa al relanzar y al reanudar
- [x] **E4.4** Crear, editar y borrar perfiles en `⌘,`

**Tarea 3 · Antigravity y conversaciones**

- [x] **E4.5** Antigravity CLI: lanzar con las instrucciones al inicio del prompt, permisos de `hw task`, retomar, y el ID de la conversación desde sus hooks
- [x] **E4.6** La tarea guarda sus conversaciones (agente, ID, carpeta y fecha), aunque se cierre el pane o termine el agente
- [x] **E4.7** Las conversaciones se ven en la ficha de la tarea y se retoman en una tab nueva

**Tarea 4 · Los demás agentes y cierre**

- [x] **E4.8** Codex. Para usarlo, la persona actualiza el Codex instalado (0.44.0): en esa versión no se encontró cómo pasarle instrucciones ni cómo saber el ID de la conversación
- [x] **E4.9** OpenCode, con un plugin para las instrucciones y el ID de la conversación, cuyo formato no es un UUID
- [x] **E4.10** Pi, con el aviso de que no pide permisos. Para usarlo, la persona inicia sesión en Pi
- [x] **E4.11** Bloque de pruebas de los agentes (Q) en `docs/TEST_PLAN.md`, que incluye la reanudación pendiente de E2.4, junto con los bloques A, D, E y F, e instalación. Resultado (2026-12-23): PASS; no se corrieron E1.3, E1.12, E4.8, E4.9, E6.7, E7.7 ni E7.9, de partes que esta épica no cambia. Los corrió el agente de la tarea: el sandbox de Gemini no da acceso a Metal y la app no arranca ahí. Claude Code y Antigravity CLI se probaron con su cuenta real; Codex 0.178, OpenCode 1.19.6 y Pi 1.10.0 son los programas reales con un modelo simulado, así que falta usarlos con una cuenta

### E5 · Backlog

Diseño acordado el 2026-12-23 (§6, «E5 · Backlog»). Las piezas se hacen en este
orden, en un solo PR y con un commit por pieza. Si E5.5 muestra que ningún
agente es seguro como refinador, se termina hasta E5.4 y se conversa antes de
seguir.

- [x] **E5.1** Editar una tarea pendiente: `e` abre el mismo modal de nueva tarea con sus datos
- [x] **E5.2** Captura rápida: `⌘⇧N` abre el modal desde cualquier lugar de la app, con el proyecto elegible; se escribe el título, `↩`, y se sigue donde se estaba
- [x] **E5.3** Tipo de tarea: idea, feature o fix. Se ve en la fila, filtra las pendientes, nombra la rama y le indica al agente el tipo de commit. Lo capturado empieza como idea
- [x] **E5.4** Orden manual: `⌥↑` y `⌥↓` mueven las pendientes, que van en una sección aparte de las que están en curso. Las nuevas entran al final; las que están en curso siguen ordenadas por urgencia
- [x] **E5.5** Prueba del refinador: comprobar con agentes reales, en un proyecto temporal, que pueden leer el proyecto, preguntar y entregar el resultado sin modificar nada
- [x] **E5.6** Refinar: desde una pendiente, un agente trabaja en una tab de la tarea, en la carpeta del proyecto y sin worktree, y entrega qué hacer, cómo y los criterios de aceptación. Su perfil se elige en `⌘,` como rol «refinador»
- [x] **E5.7** Bloque de pruebas nuevo (R) en `docs/TEST_PLAN.md`, bloques de regresión que correspondan e instalación

### E6 · Verificación y revisión

Diseño acordado el 2026-12-25 (§6, «E6 · Verificación y revisión»). Las piezas se
hacen en este orden, con un commit por pieza y en tres PR; cada PR es una tarea de
Heavyweight, creada al mergear el anterior.

**PR 1 · La puerta**

- [x] **E6.1** Recetas por ecosistema como datos (Rust, Node, Go, Python y `Makefile`), detección de tests, linter, formateador y CI, y comandos de verificación guardados por proyecto en el equipo
- [x] **E6.2** Sección «Proyectos» en `⌘,`: diagnóstico, aprobar los comandos, formulario (nombre, comando y tiempo máximo) y aviso en la lista de tareas
- [x] **E6.3** Correr la verificación: cola, tiempo máximo, registro de la salida y resultado por commit
- [x] **E6.4** Puerta de `hw task done`: espera por tramos, rechazo con el resumen del error y 3 intentos
- [x] **E6.5** Verificación visible en la ficha y en la fila de la tarea, omitirla y volver a correrla
- [x] **E6.6** Bloque de pruebas S en `docs/TEST_PLAN.md`, regresión e instalación. Resultado (2026-12-25): PASS en S0 a S23 y en los bloques A, C, D, E, F, L, N y P; no se corrieron E7.9, de una parte que este PR no cambia, ni la mitad de E1.3 con la ventana tapada. Los corrió el agente de la tarea. Falta comprobar a mano que `Ver registro` abre el archivo, porque abre una ventana de otra app

**PR 2 · El revisor**

- [x] **E6.7** Prueba con agentes reales: entregan su resultado desde la copia desechable sin escribir fuera de ella
- [x] **E6.8** Rol «revisor»: perfil en `⌘,`, copia desechable, ejecución en segundo plano y lectura del resultado
- [x] **E6.9** Sus comentarios en el visor, los criterios en la ficha, la vuelta automática y «Revisar otra vez»
- [x] **E6.10** Bloque de pruebas T en `docs/TEST_PLAN.md`, regresión e instalación. Resultado (2026-12-25): PASS en T0 a T25, con los dos revisores reales y el límite de 15 minutos incluidos, y en los bloques A, C, D, E, F, K, L, N, P y S, más Q0, Q1 y Q3. No se corrieron E7.9, la mitad de E1.3 con la ventana tapada ni las partes que usan el portapapeles (E3.5 y E6.7). Los corrió el agente de la tarea. La fila nueva «Perfil del revisor» corrió un lugar las filas de `⌘,` → Agentes, así que se corrigieron las teclas de E4.9, P3, P7, P8 y Q3

**Arreglos de la puerta (entre el PR 2 y el PR 3)**

- [x] **E6.15** Cinco fallos de la puerta encontrados al cerrar el revisor: un fallo que deja archivos sueltos se perdía, el del último intento se repetía si nadie lo esperaba, `hw task wait` se colgaba con un agente sin hooks, cambiar un comando no obligaba a verificar otra vez y un `projects.toml` inválido no se decía. Con un caso por fallo en el bloque S (S24 a S28). Resultado (2026-12-25): los cinco se reprodujeron en la app antes de corregirlos; después, PASS en S0 a S28, T0 a T25 (con los dos revisores reales y el límite de 15 minutos), el bloque F con E7.9 y el reposo del A (E1.1 a E1.4, E1.7 y E1.9 a E1.12)
- [x] **E6.16** Tres ajustes de la revisión del PR #7: el fallo guardado del último intento se entrega solo si el commit es el mismo, seguir el aviso de un agente sin hooks no borra su fallo y una edición a medias durante la verificación no cuenta como fallo del commit. Prueba: S24 a S26 suman esos casos. Resultado (2026-12-25): los tres se reprodujeron en la app antes de corregirlos; después, PASS en S0 a S28, T0 a T25 (con los dos revisores reales y el límite de 15 minutos), el bloque F con E7.9 y el reposo del A (E1.1 a E1.4, E1.7 y E1.9 a E1.12)

**PR 3 · CI y cierre**

- [x] **E6.17** Seis fallos del revisor que llegaron a `main` con el PR #6, corregidos antes de sumar el CI: `hw task done` entregaba comentarios de un commit anterior, verificar a mano borraba los comentarios que esperaban, enviarlos desde el visor adelantaba el «para revisar», un agente sin hooks dejaba la tarea «en revisión» para siempre, cerrar el agente justo al recibirlos la dejaba sin entregar y la copia fallaba con `clone.defaultRemoteName`. Con un caso por fallo en el bloque T (T26 a T31). Resultado (2026-12-26): los seis se reprodujeron en la app con el código de `main` y pasan con el arreglo
- [x] **E6.11** Cada check del CI en la ficha de la tarea. Resultado (2026-12-26): sección «CI» con cada check, que se abre con un clic o un hint. La app deja a `gh` esperando el aviso de GitHub (`gh event listen`) y, si no hay eventos, consulta cada 30 s con `gh pr checks --watch`; la app no despierta en ninguno de los dos casos. La espera se retoma al volver a abrir
- [x] **E6.12** El CI fallido vuelve al agente. Resultado (2026-12-26): al terminar su turno recibe los checks fallidos, su enlace y el final del registro de hasta tres, con la indicación de no tocar nada si el fallo no es de su cambio. Tres intentos aparte de los locales; los cancelados y los que piden una acción solo avisan a la persona. La ficha suma «Enviar el fallo del CI» (`i`)
- [x] **E6.13** Lo que le falta al proyecto (tests, linter, formateador o CI) se ofrece como tarea. Resultado (2026-12-26): `⌘,` → Proyectos suma «Lo que le falta», que abre la ventana de tarea nueva ya escrita, con criterios de aceptación; nada se crea hasta que la persona confirma
- [x] **E6.14** Bloque de pruebas U en `docs/TEST_PLAN.md`, regresión e instalación. Resultado (2026-12-27): PASS en U0 a U15 con un `gh` simulado, y en los bloques K, L, M, N, P, R, S y T, con los dos revisores reales y el límite de 15 minutos; del A, E1.1, E1.2, E1.4, E1.6, E1.10 y E1.11; del D, E4.1 a E4.3, E4.5 y E4.11; del E, E5.1 a E5.3 y E5.5; del F, E6.1 a E6.6, E7.1 y E7.5. La mayoría se comparó con las mismas pruebas sobre `main`. Con el CI en marcha y la ficha a la vista: 0 fps, 0 % de CPU y 0,3 wake-ups/s. No se corrió el bloque C, porque `hw-term` y `hw-render` no cambian. Falta ver la vuelta completa con un CI real que falle: hasta ahora solo se escuchó `gh` real en un PR ya mergeado

### E7 · Git y código

Diseño acordado el 2026-12-30 (§6, «E7 · Git y código»). Las piezas se hacen en
este orden, con un commit por pieza y en tres partes; cada parte es una tarea de
Heavyweight que, al terminar y verificar, sube a `main` sin PR y lanza la
siguiente. Lo que falta decidir de las partes 2 y 3 lo resuelve su agente, sin
esperar aprobación, y lo anota en §6 con su porqué.

**Parte 1 · Git a la vista y cambios del proyecto**

- [x] **E7.1** Leer el estado de Git de cada carpeta: rama, archivos sin commitear, commits sin subir y por bajar, con un solo comando por carpeta y sin timers
- [x] **E7.2** Git a la vista: segunda línea de cada proyecto en la barra lateral, con el PR y sus checks, y lo mismo en la fila y en la ficha de cada tarea
- [x] **E7.3** Cambios del proyecto en el visor, sin tarea: `⌘⇧V` según dónde se esté, `⌘⌥V` o un clic en la línea de Git, y `b` para sumar los commits sin subir
- [x] **E7.4** Saltar de un cambio al siguiente con `n` y `p`, también entre archivos, y la función real de cada cambio con las reglas por lenguaje de git
- [x] **E7.5** Resaltar las palabras que cambiaron dentro de una línea, calculado al dibujar y solo en lo visible
- [x] **E7.6** Bloque de pruebas V en `docs/TEST_PLAN.md`, regresión e instalación. Resultado (2026-12-30): PASS en V0 a V10 y en los bloques J, K, L, M, N, P, Q, R, S, T y U; del A, E1.1, E1.2, E1.4 a E1.6, E1.8 y E1.11; del C, E3.1 a E3.4 y E3.6 a E3.8; del D, E4.1 a E4.3 y E4.5; y del F, E7.8. En reposo, 0 fps y 0 % de CPU en todas las mediciones a solas, también con el visor de un proyecto abierto; el primer frame sale en unos 100 ms. No se corrieron Q8, R7, T24 y T25 (agentes reales y la espera de 15 minutos) ni E3.5 (usa el portapapeles): esta parte no toca nada de eso. Falta ver los checks del PR en la barra lateral con un PR real: hasta ahora solo con un `gh` simulado

**Parte 2 · Paleta, archivos y editor**

- [x] **E7.7** Paleta de comandos `⌘P`
- [x] **E7.8** Buscar archivos con `⌘O`
- [x] **E7.9** Editor: sección en `⌘,`, abrir en la línea actual desde el visor, y diagnóstico de Neovim y LazyVim
- [x] **E7.10** Bloque de pruebas W en `docs/TEST_PLAN.md`, regresión e instalación. Resultado (2026-12-31): PASS en W0 a W10 y en los bloques J, K, L, M, N, P, Q, R, S, T, U y V; del A, E1.1, E1.2, E1.4 a E1.6, E1.8 y E1.11; del C, E3.1 a E3.4 y E3.6 a E3.8; del D, E4.1 a E4.3 y E4.5; y del F, E7.8. En reposo, 0 fps y 0 % de CPU en todas las mediciones a solas, también con `⌘P`, `⌘O` y la sección Editor abiertos; en un repo de 100.000 archivos la búsqueda tarda como mucho 4,6 ms por tecla. No se corrieron Q8, R7, T24 y T25 (agentes reales y la espera de 15 minutos) ni E3.5 (usa el portapapeles): esta parte no toca nada de eso. Falta probar el editor con los programas de verdad: hasta ahora, Neovim, LazyVim, Zed e IntelliJ IDEA solo se han abierto simulados

**Parte 3 · Árbol, búsqueda y cierre**

- [x] **E7.11** Árbol de archivos, de solo lectura
- [x] **E7.12** Búsqueda en el código con `rg`
- [x] **E7.13** Bloque de pruebas X en `docs/TEST_PLAN.md`, regresión, cierre de la épica e instalación. Resultado (2026-12-31): PASS en X0 a X11 y en los bloques J, K, L, M, N, P, Q, R, S, T, U, V y W; del A, E1.1, E1.2, E1.4 a E1.6, E1.8 y E1.11; del C, E3.1 a E3.4 y E3.6 a E3.8; del D, E4.1 a E4.3 y E4.5; y del F, E7.8. En reposo, 0 fps y 0 % de CPU en todas las mediciones a solas, también con el árbol y la búsqueda abiertos; en un repo de 46.000 archivos con 40.000 cambios, abrir una carpeta ocupa la UI 8,5 ms como mucho y mostrar una búsqueda, 3,8 ms. No se corrieron Q8, R7, T24 y T25 (agentes reales y la espera de 15 minutos) ni E3.5 (usa el portapapeles): esta parte no toca nada de eso. Falta probar a mano el mouse y las teclas muertas en la búsqueda (M15), y el editor con los programas de verdad

## 5. Arquitectura en breve

El detalle técnico de cada épica se diseña al empezarla. Lo que ya está
decidido:

**Procesos:** una sola app con dos hilos propios (UI y reactor), sin daemon.
`git`, `gh`, `rg` y los comandos de verificación corren en segundo plano en el
reactor (`Reactor::run_command`); los agentes, en sus PTY; los agentes y los
hooks hablan con la app por IPC con `hw`.

**Dos niveles de agentes:**

```
Persona
├── Orquestador (opcional): maneja varias tareas con hw task new/list/wait
└── Tarea: capturar → refinar → lanzar
    ├── Refinador (antes de lanzar, sin worktree): idea → descripción clara
    ├── Agente de la tarea (en su worktree): planifica, reparte, commitea, abre el PR
    │   └── Subagentes: desarrollo, documentación, QA (los configura cada agente)
    ├── Verificación (comandos del proyecto) ⇄ agente de la tarea, hasta 3 intentos
    ├── Revisor (otro modelo): comentarios en el visor de cambios
    └── Persona: revisa, aprueba y mergea
```

Los roles de la fábrica (orquestador, refinador, agente de la tarea y revisor)
usan perfiles configurados en Heavyweight. Los subagentes se configuran en la
herramienta de cada agente; Heavyweight solo los muestra.

**Dónde vive cada dato:**

| Dato | Dónde |
|---|---|
| Configuración general, perfiles y roles | `~/.config/heavyweight/config.toml` |
| Configuración de cada proyecto (comandos de verificación) | En el equipo, en la configuración de Heavyweight, fuera del repo |
| Tareas (tipo, orden, descripción, sesiones de agentes, PR, comentarios) | `~/.config/heavyweight/tasks.json` |
| Planes de iniciativas grandes | Markdown en el repo del proyecto |
| Manifests de agentes y recetas por ecosistema | Datos incluidos en la app y en `~/.config/heavyweight/` |
| Subagentes | Configuración de cada agente (por ejemplo, Claude Code) |

## 6. Acuerdos

Lo decidido en la conversación del 2026-12-20, por tema y con su porqué. Las
decisiones nuevas se agregan aquí con su fecha.

### Tema 1 · Producto (2026-12-20)

- **Qué es:** una software factory nativa y local: un desarrollador dirige
  varios agentes de IA desde su Mac. Sin infraestructura en la nube ni
  servicios remotos siempre encendidos.
  *Por qué:* lo que distingue a Heavyweight de herramientas parecidas (casi
  todas Electron o web) es ser nativa, liviana y centrada en la terminal.
- **Para quién:** por ahora, para el flujo de trabajo de su autor, aunque el
  repo sea público. Ante una duda entre lo general y ese flujo, gana el flujo
  (por ejemplo, GitHub con `gh` y squash merge).
  *Por qué:* la herramienta tiene que servir primero en el trabajo diario real.
  Hacerla general viene después.
- **Varios agentes desde el principio:** ninguno es «el» agente. El agente por
  defecto es una opción de la configuración (hoy se usa Claude Code; mañana
  puede ser otro) y cada tarea puede usar uno distinto.
  *Por qué:* el autor usa varios agentes y quiere cambiar entre ellos sin
  depender de cambios en el código. Corrige la primera versión de este
  acuerdo, que dejaba Claude Code fijo por defecto.
- **Configuración desde la app:** lo que a la persona le importa cambiar se
  cambia desde la pantalla de configuración, sin editar archivos a mano ni
  pedírselo a un agente. Lo configurable no se limita a lo que sale barato.
  *Por qué:* hoy casi todo se configura pidiéndoselo a un agente, y es
  engorroso. Corrige la primera versión, que decía «solo se deja configurable
  lo que sale barato».
- **Idioma:** interfaz y documentación en español. Los nombres que ya están en
  inglés se mantienen (`hw task new`, worktree, PR). Pasar a inglés queda para
  más adelante.
- **Origen de las tareas:** no vienen de GitHub Issues. Son ideas, features y
  fixes propios en varios proyectos, más encargos que llegan de afuera (tema 2).

### Tema 2 · De dónde salen las tareas (2026-12-20)

- **Heavyweight es el lugar donde viven las tareas:** las ideas, features y
  fixes de todos los proyectos se anotan aquí; es el centro de desarrollo.
  *Por qué:* hoy las ideas quedan en la cabeza o en notas sueltas, y las
  exploraciones con un agente se pierden porque esa sesión no se retoma.
- **Ciclo:** capturar → refinar → lanzar.
- **Captura rápida:** anotar una idea en segundos desde cualquier lugar de la
  app, eligiendo el proyecto en el momento.
- **Tipo de tarea:** idea, feature o fix. Sirve para filtrar el backlog y para
  nombrar la rama y el tipo de commit.
- **Orden manual del backlog:** subir o bajar pendientes según lo que se quiere
  hacer primero.
- **Refinar con un agente, opcional:** un agente analiza la idea sin worktree
  ni cambios, pregunta lo que necesite y deja en la descripción qué hacer,
  cómo y los criterios de aceptación; la persona lo revisa antes de lanzar.
  Escribir la descripción a mano sigue siendo el camino normal. Se prueba y se
  ajusta según cómo funcione.
  *Por qué:* lo que más influye en lo que entrega un agente es lo clara que
  está la tarea; a la vez, la persona no quiere depender de la IA para todo.
- **Planes solo para iniciativas grandes:** lo chico (un fix, una feature
  acotada) va directo al backlog y se lanza. Lo grande (varias partes, varios
  PR o decisiones de diseño antes de programar) se trabaja con un plan: un
  Markdown en el repo con fases y piezas, donde cada pieza se vuelve una
  tarea. Una idea puede crecer: si al refinarla resulta grande, el
  refinamiento entrega un plan en vez de una descripción.
  *Por qué:* planificar lo chico es burocracia; no planificar lo grande es lo
  que hizo perder el contexto de este mismo proyecto.
- **Conversaciones ligadas a la tarea:** la tarea guarda el ID de sesión de
  cada agente que trabajó en ella (Claude Code, Codex, OpenCode u otro), para
  retomar esas conversaciones desde la tarea. Explorar una idea con un agente
  se hace dentro de su tarea.
  *Por qué:* hoy una exploración con un agente se pierde si no se retoma esa
  sesión, y no queda claro a qué tarea correspondía.

### Tema 3 · Verificación y revisión (2026-12-20)

- **Niveles antes de la persona:** el agente se verifica a sí mismo;
  Heavyweight corre los comandos de verificación del proyecto (tests, lint,
  formato) y devuelve los fallos al agente; el CI de GitHub se ve en la tarea;
  un agente revisor revisa el diff; la persona hace la revisión final, ya sin
  ruido.
  *Por qué:* hoy el diff llega directo a la persona, sin filtro, y la
  revisión es el cuello de botella.
- **Diagnóstico del proyecto:** al agregar un proyecto (y en su ficha),
  Heavyweight detecta si tiene tests, linter, formateador y CI, dónde están y
  qué falta, y lo muestra como una vista previa. La detección sale de recetas
  por ecosistema guardadas como datos (marcadores como `Cargo.toml`, `go.mod`,
  `package.json`, `Makefile` o `.github/workflows`), igual que los manifests de
  agentes, no de código escrito para cada lenguaje. Para lo que falta,
  Heavyweight no crea carpetas ni archivos: ofrece crear una tarea para que un
  agente lo agregue según las buenas prácticas de ese lenguaje.
  *Por qué:* no se puede asumir que un proyecto declare sus comandos (por
  ejemplo, los del trabajo), y la herramienta no debe casarse con ningún
  lenguaje: las recetas son reemplazables y el conocimiento de cada lenguaje
  lo pone el agente.
- **Verificación visible en la tarea:** una sección desplegable con cada
  comando de verificación y los checks del CI de GitHub, marcados ✓, ✗ o en
  curso, como en GitHub.
  *Por qué:* el estado tiene que verse de un vistazo, sin depender de que el
  agente lo cuente.
- **Puerta de `hw task done`:** cuando el agente dice que terminó, Heavyweight
  corre la verificación; si falla, rechaza el `done` con el resumen del error y
  el agente corrige en el mismo turno. Tras 3 intentos fallidos, la tarea llega
  a la persona marcada «verificación fallida».
  *Por qué:* es la capa 4 (verificación) unida a la 7 (retroalimentación), en el
  momento natural en que el agente declara que terminó; equivale a los checks
  obligatorios de un PR en GitHub, pero antes y en local. El tope evita que un
  agente gaste tokens en círculo.
- **Comandos de verificación editables desde la app:** con un formulario (una
  lista de comandos con su nombre), no con un editor de texto, y con la opción
  de abrir el archivo en el editor configurado.
  *Por qué:* Heavyweight no será un editor; un formulario basta, como el de
  `⌘,`.
- **Criterios de aceptación opcionales y no bloqueantes:** una lista de
  casillas en la descripción, que escribe la persona o el agente que refina;
  el agente revisor dice cuáles se cumplen. Ni los criterios ni tests nuevos
  son obligatorios en una tarea chica. Solo los comandos de verificación
  bloquean.
  *Por qué:* si bloquean o se exigen siempre, se vuelven engorrosos y frenan el
  desarrollo.
- **El agente revisor entra solo cuando la verificación pasa**, con un modelo
  distinto del que programó.
  *Por qué:* revisar código que no compila gasta tokens en balde, y un modelo
  distinto encuentra errores que el que programó no ve.
- **Los comandos de verificación se guardan en el equipo**, en la
  configuración de Heavyweight y fuera del repo: la app va aprendiendo la
  configuración de cada proyecto localmente.
  *Por qué:* así no se toca el repo del proyecto; en uno del trabajo, un
  archivo de Heavyweight puede no ser bienvenido.

### Tema 4 · Agentes y autonomía (2026-12-20)

- **Un perfil por rol:** refinador (convierte una idea en una tarea clara),
  agente de la tarea (la lleva adelante; nombre fijado en el tema 9) y revisor
  (revisa el diff antes que la persona),
  cada uno con su perfil (agente + modelo) configurable y con la opción de
  cambiarlo en una tarea.
  *Por qué:* son roles que ya se usan en la práctica (por ejemplo, el modo
  arquitecto/editor de aider, con un modelo que planifica y otro que edita, o
  la revisión con un modelo distinto del que programó), no una invención, y
  corresponden a las capas 1, 3 y 4 del norte.
- **Autonomía hasta el nivel 2:** nivel 1, la persona lanza las tareas o se
  las pide a un agente (`hw task new`), como hoy; nivel 2, el orquestador toma
  solo las piezas de un plan y mantiene varias tareas en marcha. Sin nivel 3:
  el merge nunca es automático.
  *Por qué:* la persona decide; y una definición mal hecha no debe poder
  escalar sin que nadie la vea.
- **Frenos del nivel 2** (momentos en que el orquestador se detiene a
  esperar a la persona): la persona aprueba qué piezas va a lanzar antes de
  que empiece; aprobar y mergear el PR es de la persona; hay un botón para
  pausar al orquestador. La pieza de prueba (lanzar una sola primero) y el
  avance por lotes se agregan solo si en la práctica hacen falta.
- **Sin tope fijo de tareas en paralelo:** las 5 tareas son una referencia, no
  un freno; a veces se trabaja en más. El límite que existe hoy para tareas
  lanzadas por agentes (`[tasks] max_agent_tasks`, 3 por defecto) se revisa
  con este criterio (tema 8).
  *Por qué:* un tope fijo frenaría el trabajo cuando la persona sí puede con
  más tareas.
- **Desarrollo orgánico e iterativo:** nunca una especificación completa al
  inicio ni «de una sola vez»; se avanza de a poco y el diseño crece con cada
  iteración, como creció Heavyweight (primero terminal, después tareas,
  después orquestador). Cada tarea lleva la descripción que necesite: refinar
  y escribir criterios siguen siendo opcionales (temas 2 y 3).
  *Por qué:* iterar de a poco es como ha crecido siempre este proyecto, y el
  spec-driven development con especificaciones completas desde el inicio
  vuelve al modelo en cascada.
- **La persona seguirá siendo el cuello de botella, y está bien:** aun así el
  desarrollo se acelera. No se diseña para eliminarlo. Ideas de apoyo para el
  tema 6: revisar según el riesgo de la tarea, preferir PR chicos y revisar en
  bloques.
- **«Organic Driven Development»:** no se encontró documentado con ese nombre
  (búsqueda del 2026-12-20); la idea de fondo es la del diseño evolutivo o
  emergente del desarrollo ágil.
- **El plan mismo es orgánico:** el norte, los principios y los acuerdos son
  fijos; las épicas son una dirección que puede cambiar, y solo la fase
  siguiente se detalla.
  *Por qué:* un plan con todas las piezas de todas las épicas detalladas desde
  el inicio se parece al «de una sola vez» que se descartó.
- **La fábrica es un flujo, no un lote:** muchas tareas avanzan a la vez, cada
  una en su etapa; algunas se detienen (piden input, falla la verificación),
  se revisan y siguen; los requerimientos cambian y se itera. Es el concepto
  original de fábrica (flujo continuo, límite de trabajo en curso, detener la
  línea ante un problema).
  *Por qué:* así trabaja la persona, y confirma que el desarrollo orgánico
  encaja con la software factory.

### Tema 5 · Código y navegación (2026-12-20)

- **Git y GitHub: solo ver.** Rama, cambios sin commitear, commits sin subir,
  PR y checks, de un vistazo en la barra lateral y en cada tarea. Revisar
  cambios como en IntelliJ: lista de archivos editados → abrir uno → saltar
  de un cambio al siguiente. Sin commit, push ni pull desde la app.
  *Por qué:* es lo que la persona usa hoy de su IDE; los commits los hacen los
  agentes.
- **Editor: Neovim, con LazyVim como punto de partida**, configurable (también
  IntelliJ o Zed). Heavyweight no se vuelve editor.
  *Por qué:* es lo más eficiente para navegar y editar desde la terminal, y la
  persona quiere aprender a usarlo; LazyVim trae listos un árbol de archivos,
  búsqueda difusa e integración con Git.
- **Paleta de comandos con `⌘P` y buscar archivos con `⌘O`.**
  *Por qué:* son los atajos a los que está acostumbrada la persona. Hoy
  Heavyweight no usa ninguno de los dos; `⌘P` dejaría de llegar a los
  programas de la terminal (se puede devolver en `[keys]`).
- **Fuera:** «ir a la definición» y similares de un IDE dentro de
  Heavyweight; para eso está Neovim.
  *Por qué:* necesita un servidor de lenguaje por cada lenguaje y es pesado.
- **Cambios del proyecto con el mismo visor:** no solo los de cada tarea,
  también los de la carpeta principal del proyecto, como en IntelliJ.
- **Ayudas para entender cambios en código existente:** mostrar en qué
  función o método cae cada cambio (git ya lo entrega en el encabezado de cada
  bloque: costo casi nulo) y resaltar lo que cambió dentro de una línea
  (barato: se compara al dibujar, solo lo visible). Marcar el código que solo
  se movió queda para después, solo si hace falta.
  *Por qué:* en proyectos existentes que se mejoran con IA importa ver qué
  método cambió o se refactorizó; pero no se agrega nada caro que no haga
  falta.
- **Neovim y LazyVim no vienen incluidos:** el diagnóstico detecta si están
  instalados y ofrece instalarlos (por ejemplo, con Homebrew).
  *Por qué:* así no hay que mantenerlos ni inflar la app.

### Tema 6 · Atención (2026-12-20)

- **Sin notificaciones de macOS:** se mantienen los avisos actuales (sonido
  del sistema, rebote del ícono y número en el Dock). La persona va a buscar
  qué atender.
  *Por qué:* no le gustan los avisos en la esquina de la pantalla; prefiere
  decidir ella cuándo mirar.
- **Atajo «siguiente que necesita atención»:** salta a la tarea más urgente
  según el orden que ya usa «Todas las tareas»; se resuelve y se vuelve a
  pulsar.
  *Por qué:* es la forma más rápida de vaciar la bandeja, y es barato porque
  el orden ya existe.
- **Descartado: marcar el riesgo de cada tarea.** La importancia de una tarea
  ya la da el orden manual del backlog (tema 2).
  *Por qué:* no hace falta por ahora.
- **El número del Dock cuenta todo lo que necesita a la persona:** agente
  esperando input, tarea para revisar y verificación o CI fallidos (hoy cuenta
  solo los agentes que terminaron sin que se vieran).
  *Por qué:* que ese número siempre signifique «hay algo para ti».
- **CI de GitHub fallido, a la persona y al agente:** la persona lo ve en la
  tarea y en el número del Dock; el agente recibe de forma automática el
  resumen del error, con el mismo tope de 3 intentos del tema 3. Para notarlo
  mientras nadie mira, la app deja a `gh` esperando que terminen los checks y
  se entera cuando el proceso termina, sin timers propios.
  *Por qué:* que el agente corrija mientras la persona no está; la
  verificación local atrapa casi todo, pero el CI puede detectar lo que se
  escapó en local.

### Tema 7 · Agentes persistentes (2026-12-20)

- **Sin daemon por ahora:** no se construye un proceso en segundo plano que
  mantenga vivos los agentes con la app cerrada. Queda como idea (§7), solo si
  algún día hace falta.
  *Por qué:* a la persona no se le corta el trabajo; trabaja con la app
  abierta y deja el equipo encendido. Era una idea traída de herdr, y es el
  cambio más caro de la arquitectura.
- **Reanudar mejor:** al reabrir la app, cada tarea se reconecta sola a las
  conversaciones de sus agentes (con los ID de sesión del tema 2), de
  cualquier agente que lo permita, no solo de Claude Code.
- **Reiniciar en el momento justo:** al instalar una versión nueva, la app
  avisa «actualización lista» y se reinicia sola cuando ningún agente está
  trabajando; al volver, reanuda las conversaciones.
  *Por qué:* resuelven lo que importa (no cortar a un agente a mitad de
  trabajo) a una fracción del costo del daemon.
- **El Mac no se duerme mientras haya agentes trabajando:** la app lo impide
  con una sola llamada al sistema y lo libera cuando todos quedan en reposo,
  sin timers.
  *Por qué:* la persona deja el equipo encendido para que los agentes sigan
  trabajando.

### Tema 8 · Configuración (2026-12-20)

- **Pantalla de configuración con secciones** a la izquierda (como la
  Configuración del Sistema de macOS o la de IntelliJ), en lugar del modal de
  `⌘,`, con controles de verdad: interruptores, listas desplegables y
  formularios. Por debajo sigue escribiendo `config.toml` conservando los
  comentarios; abrir el archivo queda para casos avanzados.
- **Secciones:** Agentes (agente por defecto, perfiles y perfil por rol),
  Tareas (worktree por defecto, carpeta de worktrees, rama base, intentos de
  verificación, límite de tareas lanzadas por agentes), Proyectos (comandos de
  verificación y diagnóstico), Editor, Apariencia, Avisos, Atajos y General.
- **Atajos: solo verlos.** Se cambian en el archivo, como hoy; no se hace un
  editor de atajos.
  *Por qué:* es lo más caro de la configuración y no hace falta por ahora.
- **Límite de tareas lanzadas por agentes, opcional:** por defecto no hay
  límite; si la persona pone un número (por ejemplo, 5), se respeta.
  *Por qué:* coherente con el tema 4: las 5 tareas son una referencia, no un
  freno.

### Tema 9 · Roles de la fábrica (2026-12-20)

- **Dos niveles de agentes.**
  - *Nivel fábrica (Heavyweight):* tareas, cada una con su agente de la
    tarea. La app lanza los roles en momentos fijos: refinador (antes de
    lanzar), agente de la tarea (en el worktree) y revisor (después de la
    verificación); encima, opcional, el orquestador que maneja varias tareas.
    Cada rol usa un perfil (agente + modelo).
  - *Nivel equipo (dentro del agente):* el agente principal reparte trabajo
    en sus propios subagentes (desarrollo, documentación, QA). Eso se
    configura en la herramienta del agente (por ejemplo, los subagentes de
    Claude Code); Heavyweight solo los muestra.
  - *Regla para elegir:* una parte del mismo cambio va a un subagente (mismo
    worktree, misma conversación); un cambio independiente, con su propio PR,
    va a una tarea nueva (`hw task new`).
- **Lo que la persona llamaba «orquestador» es el agente de la tarea:** el
  agente con quien conversa (por ejemplo, Claude Opus en esfuerzo alto), que
  no programa: planifica el cambio, lo reparte en sus subagentes, revisa lo
  que le entregan, commitea y abre el PR.
- **El orquestador de la fábrica es opcional y va un nivel más arriba:** no
  trabaja dentro de una tarea, sino que maneja varias (crea, lanza, espera y
  resume). Sin él, ese papel lo hace la persona, como hoy; hace falta para el
  nivel 2 (avanzar un plan con varias tareas).
- **La persona puede hablar con el agente de cada tarea en cualquier
  momento:** entra a la tarea y le escribe, aunque la haya lanzado el
  orquestador. Lo que afecta a una tarea se le dice a su agente; lo que afecta
  a varias tareas o al plan, al orquestador. Las pruebas de concepto se
  iteran en la misma conversación de la tarea.
  *Por qué:* es la forma orgánica de trabajar del tema 4; nada queda
  escondido detrás del orquestador.
- **QA y documentación son subagentes del agente de la tarea;** la fábrica
  solo agrega la verificación por comandos.
- **Perfiles iniciales, cambiables por tarea:** orquestador, refinador y
  agente de la tarea con un modelo fuerte en esfuerzo alto (por ejemplo,
  Claude Opus); subagentes con modelos rápidos en esfuerzo medio (Gemini Neon
  u Opus); revisor con un modelo distinto del que programó (por ejemplo,
  Gemini Hydrogen o Codex). En una tarea fácil se puede elegir un perfil más
  liviano. Los perfiles de los roles se configuran en Heavyweight; los
  subagentes, en la herramienta de cada agente (Heavyweight solo los muestra).
- **Coincide con patrones conocidos:** el agente de la tarea con sus
  subagentes es el patrón *orchestrator-workers* (también llamado *lead agent*
  con *subagents*); el ciclo de verificación, corrección y revisor es el
  patrón *evaluator-optimizer*.
- **Nombres:** «agente de la tarea» (con sus subagentes) y «orquestador» (el
  que maneja varias tareas), los mismos que ya usa ORQUESTADOR.md.
  «Implementador» no se usa.
  *Por qué:* en la práctica «implementador» nombra a quien escribe el código,
  que aquí es el subagente de desarrollo; y así no cambian los nombres de la
  documentación.

### Respuestas rápidas previas (2026-12-20)

Se tomaron con preguntas cerradas antes de la conversación; cada una se revisó
después en su tema:

- **Código:** visor nativo de solo lectura (archivos, búsqueda de archivos,
  búsqueda en el código, Git) y Neovim para editar. Heavyweight no será un
  editor. (Tema 5, donde además `⌘O` quedó para buscar archivos y `⌘P` para la
  paleta)
- **Agentes persistentes:** épica final, activable y apagada por defecto, con
  una prueba de concepto antes. Revisado en el tema 7: sin daemon por ahora.
- **Otros agentes:** además de Claude Code, Antigravity CLI, Pi, Codex y
  OpenCode, con agente y modelo elegibles por tarea. Reforzado en el tema 1.
  (Tema 4)
- **Planes en la app:** Markdown en el repo, sin base de datos; una pieza queda
  hecha al mergear su PR. Confirmado en el tema 2, solo para iniciativas
  grandes.

### E2 · Cerrar lo abierto (2026-12-20)

- **Ficha de la tarea como pestaña (E2.1):** el título de la tarea en la barra
  deja de ser texto sin acción y pasa a ser una pestaña que muestra la ficha
  que ya existe para las tareas sin tabs, con la ruta del worktree agregada.
  No entra al historial `⌘←`/`⌘→`, igual que cambiar de tab. Se descartó
  dejarlo como migas sin acción.
  *Por qué:* el título parecía una pestaña que no respondía; además, releer la
  descripción o el resumen a mitad del trabajo es útil y sale casi gratis
  (reutiliza la ficha, sin timers ni datos nuevos).
- **Preautorizar `hw task` solo en los agentes que lanza Heavyweight (E2.3):**
  cambia la decisión del 2026-12-16 de no preautorizar. Se hace con
  `--allowedTools` al lanzar y al reanudar, no editando
  `~/.claude/settings.json`; fuera de Heavyweight, Claude sigue pidiendo
  permiso. Entran `pr`, `done`, `list`, `show` y `wait`; `hw task new` queda
  fuera. Se apaga con `[tasks] allow_task_commands`; en E3 pasa a la pantalla
  de configuración y en E4 al manifest de cada agente.
  *Por qué:* sin el permiso, el agente termina y espera un «sí» para abrir el
  PR, así que la tarea no llega a «para revisar» mientras la persona no está.
  Lo autorizado solo propone (subir la rama y abrir un PR en borrador); aprobar
  y mergear sigue siendo de la persona. `hw task new` es delegar, uno de los
  frenos del orquestador.
  *Condición:* probarla con Claude real antes de instalarla, porque
  `--allowedTools` acepta varios valores seguidos y podría tragarse el prompt
  inicial.
- **Alcance de las pruebas de E2.4:** las corre `gemini-qa` con Claude real.
  Se descartan la composición IME, que la persona no usa, y la revisión visual
  de colores, toasts y etiquetas de las filas, que ve a diario.
  *Por qué:* la persona no hace pruebas manuales, y lo descartado no compensa
  su costo.
- **E2.5 con trabajo real:** el ciclo completo se prueba haciendo E2.1 como
  tarea de Heavyweight. La persona la crea con la descripción que prepara el
  agente de esta sesión, así que no hace falta autorizar `hw` contra su
  instancia.
  *Por qué:* el ciclo se prueba con trabajo real, incluida la parte que le
  toca a la persona.
  Cambio del mismo día: a pedido de la persona, E2.1 se hizo en la sesión con
  subagentes; E2.5 se hará con la próxima tarea real.

### E3 · Configuración (2026-12-21)

- **Modal, no pantalla:** la configuración sigue siendo el modal de `⌘,`, más
  grande y con las secciones en una columna a la izquierda. Cambia el tema 8,
  que la ponía en una pantalla en lugar del modal. Como los demás modales,
  captura el teclado: no lleva hints `f` ni lugar en `⌘←`/`⌘→`, y se sale con
  Esc, `⌘,` o un clic fuera.
  *Por qué:* lo decidió la persona al revisar la propuesta, que la dibujaba en
  el área principal.
- **Solo lo que existe hoy:** una sección sin opciones no se muestra. Los
  perfiles llegan con E4, los comandos e intentos de verificación con E6 y el
  editor con E7.
- **Secciones:** Agentes, Tareas, Apariencia, Avisos, Atajos y General, en el
  orden del tema 8.
- **Cada cambio se guarda al momento** en `config.toml`, sin botón «Guardar»,
  conservando los comentarios, y se aplica con la recarga de siempre. Si el
  archivo tiene un error, una franja lo dice y las opciones quedan de solo
  lectura hasta arreglarlo.
- **Teclado:** `⌘,` abre en la última sección vista; `↑`/`↓` y `⇥`/`⇧⇥`
  recorren las opciones; `⌘↑`/`⌘↓` cambian de sección; espacio y `↩` activan;
  `←`/`→` cambian un número o una lista.
- **Lista desplegable para todas las opciones con valores fijos,** aunque sean
  pocos valores. Se descartaron los botones uno al lado del otro.
  *Por qué:* un solo control sirve también para las fuentes, los agentes y los
  perfiles de E4.
- **Sin límite de tareas de agentes por defecto (E3.6):** un `max_agent_tasks`
  ya escrito en `config.toml` se respeta, y se apaga desde el modal.
- **Gemini desde la shell:** el agente de la tarea lanza `agy` directamente,
  sin un subagente intermediario.
  *Por qué:* así ve todo lo que hacen.

### E4 · Agentes (2026-12-22)

- **Adaptador como datos:** cada manifest describe en `[launch]` cómo se lanza
  el agente, cómo recibe las instrucciones y el prompt, y cómo se retoma.
  Sumar un agente es sobre todo escribir datos, y la persona puede describir uno
  propio en `~/.config/heavyweight/agents/`.
  *Por qué:* el comando estaba fijo en el código y solo aceptaba Claude Code.
- **El adaptador va antes que los perfiles,** aunque no se vea en la app.
  *Por qué:* hechos sobre el comando fijo, los perfiles habría que rehacerlos en
  parte.
- **Perfil:** un nombre con agente, modelo, esfuerzo y argumentos extra. Los
  argumentos dejan de ser comunes a todos los agentes. El modelo se escribe a
  mano al principio.
  *Por qué:* `--model opus` solo le sirve a Claude Code, y cada agente nombra
  sus modelos a su manera.
- **El perfil «predeterminado» no se escribe:** sale de `[tasks] agent` y
  `agent_args`, y `[profiles.predeterminado]` lo reemplaza si existe.
  *Por qué:* un `config.toml` anterior sigue lanzando el mismo comando sin
  migrar el archivo de nadie.
- **Solo se muestra el rol «agente de la tarea».** El refinador, el revisor y el
  orquestador aparecen con E5, E6 y E9.
  *Por qué:* el criterio de E3: no se muestra una opción que todavía no hace
  nada.
- **Conversaciones en la tarea:** hoy el ID vive en el pane y se pierde al
  cerrarlo o al salir del agente. La tarea guarda las de sus agentes
  principales, no las de los subagentes. Reconectarlas solas al abrir la app
  sigue en E8.
- **Instrucciones sin opción propia:** al agente que no tenga una opción para
  recibirlas (Antigravity CLI) se le ponen al inicio del prompt.
- **Permisos de Antigravity:** su opción para autorizar comandos reemplaza los
  permisos de la persona, así que se le pasan los suyos más los de `hw task`. Si
  no se pueden leer, no se pasa nada.
  *Por qué:* pasar solo los nuestros quitaría sus reglas `deny` sin avisarle.
- **La pantalla corrige a los hooks** cuando el agente no avisa de un cuadro de
  permiso o de un turno cancelado (`prompts` e `interrupted` en el manifest).
  *Por qué:* Antigravity y Codex se quedaban en `working` sin nada en marcha, y
  los comentarios del visor esperaban para siempre.
- **«Iniciar agente» sigue empezando una conversación nueva;** las anteriores se
  retoman desde la ficha, en una tab nueva y con el perfil con que se usaron.
  *Por qué:* retomar sola la última sorprende a quien quiere empezar de cero, y
  sin su perfil la conversación cambiaría de modelo.
- **Los hooks de Codex van en el comando,** no en su configuración, y la persona
  los aprueba la primera vez. Sus comandos `hw task` no se preautorizan.
  *Por qué:* así no se toca su `config.toml`, y las opciones que evitan esas
  preguntas también quitan protecciones que no son nuestras.
- **OpenCode y Pi avisan con un plugin que Heavyweight trae dentro** y pasa solo
  a los agentes que lanza.
  *Por qué:* no tienen hooks de comandos, e instalarlo en su configuración lo
  activaría también fuera de Heavyweight.
- **Pi se acepta en las tareas,** al final de la épica y con un aviso al
  elegirlo en un perfil.
  *Por qué:* no pide permiso antes de cada acción; la persona lo decide
  sabiéndolo.

### E5 · Backlog (2026-12-23)

- **La captura usa el mismo modal de nueva tarea,** no una ventana aparte.
  *Por qué:* ya crea con `↩` desde el título, y así no hay dos formas de hacer
  lo mismo.
- **La rama usa el tipo:** `feat/<nombre>` y `fix/<nombre>`. Una idea lanzada
  sin cambiarle el tipo, y las tareas sin tipo, siguen con `hw/<nombre>`. Si el
  repositorio ya tiene una rama `feat` o `fix` a secas, Git no permite el prefijo
  y se usa `hw/<nombre>`.
  *Por qué:* se entiende mejor en GitHub.
- **El refinador propone y la persona decide:** el resultado se ve en la ficha,
  donde se acepta, se ajusta o se descarta, sin perder el texto original. La
  tarea sigue pendiente mientras se refina.
  *Por qué:* es el principio 3 (§3), y la descripción es de la persona.
- **Los criterios de aceptación** son casillas dentro de la descripción,
  opcionales y no bloqueantes, como en el tema 3.
- **Solo se ofrecen como refinador los agentes con un modo de solo lectura
  comprobado** en E5.5. Cada uno lo describe con datos en su manifest, como el
  resto de `[launch]`.
  *Por qué:* el refinador trabaja en la carpeta real del proyecto, no en un
  worktree.
- **Conversación nueva al lanzar:** la del refinador queda guardada en la tarea
  para retomarla, y el agente de la tarea empieza una nueva con la descripción
  aceptada.
- **Refinador: solo Claude Code, por ahora.** Resultado de la prueba del
  2026-12-23, en un proyecto temporal:
  - *Claude Code 2.1.357:* apto. Con el modo plan, sus herramientas de edición
    desactivadas, ningún servidor MCP y su sandbox del sistema (la carpeta del
    proyecto y su `.git` en solo lectura), lee, pregunta y entrega su propuesta
    sin pedir permiso. Forzado, no pudo escribir archivos ni crear ramas o tags.
    Funciona también si el proyecto es un worktree de Git. El modo plan solo no
    basta. Deja una carpeta vacía `.claude/.cc-writes` que Git no ve.
  - *Antigravity CLI 1.6.3:* no apto. Su sandbox deja escribir en la carpeta del
    proyecto; `--mode plan` solo hace que el modelo no lo intente.
  - *Codex y OpenCode:* sin comprobar, porque la sesión instalada había vencido.
    *Pi:* sin comprobar, no tiene una sesión configurada.

  Límite conocido: los comandos que la configuración de Claude Code excluye del sandbox (`sandbox.excludedCommands`) y permite sin preguntar corren fuera de él y podrían escribir, igual que sus hooks.

  Otro agente se agrega cuando pase la misma prueba; basta con describir su
  modo de solo lectura en su manifest.
  *Por qué:* el refinador trabaja en la carpeta real del proyecto, sin worktree,
  así que la barrera confiable es el sistema, no lo que obedezca el modelo.
- **El refinador usa el agente, el modelo y el esfuerzo de su perfil, pero no
  sus argumentos extra.**
  *Por qué:* podrían quitarle el modo de solo lectura.
- **Todo en un solo PR,** con un commit por pieza.
- **Fuera de E5:** planes para ideas grandes y convertir una idea en plan (E9),
  prioridades, etiquetas, fechas, kanban, sincronizar con GitHub Issues y un
  atajo que funcione fuera de la app.

### E6 · Verificación y revisión (2026-12-25)

- **Los comandos se aprueban una vez por proyecto:** Heavyweight muestra los que
  detectó, la persona quita o corrige lo que quiera y acepta; desde ahí corren
  solos en todas las tareas de ese proyecto. Se descartó correrlos sin
  preguntar.
  *Por qué:* la detección puede equivocarse (un `npm test` que se queda
  esperando cambios, tests que tocan una base de datos real), y son comandos
  del repo que se ejecutan en el equipo de la persona.
- **Corren con el usuario de la persona y sin sandbox,** y la pantalla donde se
  aprueban lo dice. Riesgo aceptado: un agente que trabaja en sandbox podría
  cambiar lo que hace un test, y la verificación lo ejecutaría fuera.
  *Por qué:* dentro de un sandbox fallarían muchos tests válidos, como los de
  este repo, que abren terminales y sockets.
- **Sin comandos aprobados, nada se bloquea:** `hw task done` funciona como hasta
  ahora y la tarea llega con la etiqueta «sin verificar» y un botón para
  configurar la verificación.
  *Por qué:* no frena un proyecto de documentación ni una prueba de concepto.
- **Sección «Proyectos» en `⌘,`:** ahí se ven y se editan el diagnóstico y los
  comandos. Al agregar un proyecto, y en los que ya existen, lo detectado se
  avisa en su lista de tareas («3 comandos detectados · Revisar»), sin abrir
  ninguna ventana.
- **Primeras recetas:** Rust, Node, Go, Python y `Makefile`. Las demás se agregan
  como datos.
- **El agente espera por tramos:** `hw task done` espera hasta 90 segundos; si la
  verificación no ha terminado, responde que sigue en curso, y al repetirlo se
  engancha a la misma, sin empezar de nuevo. Si el agente termina su turno sin
  esperar, el error se escribe en su terminal, como los comentarios del visor.
  *Por qué:* los agentes cortan los comandos largos (Claude Code, a los 2 minutos
  si no pide más). Responder al momento y avisar después era más simple, pero el
  agente ya no corregiría en el mismo turno.
- **Corren todos los comandos, aunque uno falle.** El agente recibe el final de
  cada salida y la ruta del registro completo.
  *Por qué:* con 3 intentos, no debe gastar uno en formato, otro en lint y otro
  en tests.
- **Tiempo máximo por comando:** 10 minutos al inicio, editable en el formulario.
  Al pasarse, se corta y cuenta como fallo.
  *Por qué:* el cuelgue puede venir del cambio del agente.
- **Una verificación a la vez,** con las demás en cola y ese número editable en
  `⌘,`. El tiempo en la cola no cuenta para el máximo.
  *Por qué:* compilar ya usa todos los núcleos, y cada worktree compila lo suyo.
  En este repo, la primera verificación de un worktree tarda cerca de 1 minuto y
  las siguientes, unos 6 segundos (medido el 2026-12-25).
- **La persona puede omitirla; el agente no.** Un botón de la tarea la omite,
  también con la verificación en marcha, y la tarea llega «sin verificar». La
  puerta solo frena al agente: una verificación fallida avisa, pero no impide
  mergear.
  *Por qué:* es el principio 3 (§3).
- **El resultado vale para un commit exacto:** con commits nuevos se ve
  «desactualizado» y el siguiente `done` verifica otra vez; si nada cambió y ya
  había pasado, no se repite. Con cambios sin commitear en el worktree, `done` se
  rechaza sin gastar un intento.
  *Por qué:* si no, se verificaría algo distinto de lo que va en el PR.
  *Agregado el 2026-12-25 (E6.16):* si un comando falla y al terminar hay cambios
  en un archivo versionado, tampoco cuenta; si solo aparecen archivos nuevos, es
  un fallo normal.
  *Por qué:* puede ser una edición a medias, y no debe gastar un intento ni
  reemplazar un resultado que había pasado. A cambio, si el propio comando
  modifica un archivo versionado, el agente recibe la salida del error al repetir
  con el árbol limpio.
- **Los 3 intentos vuelven a empezar** cuando la persona le escribe al agente o
  cuando la verificación pasa.
  *Excepción del 2026-12-25 (E6.16):* si la app avisó de que un agente sin hooks
  no recibió el fallo, escribirle no lo descarta ni reinicia los intentos,
  mientras el commit sea el mismo.
  *Por qué:* ese mensaje lo pide la app, no es un encargo nuevo. Si lo
  reiniciara, un agente que nunca espera el resultado no llegaría al tercer
  intento y la tarea no se entregaría.
- **El orden no cambia:** commit, PR en borrador y `hw task done`. El PR puede
  existir unos minutos con código que falla; la tarea llega «para revisar» solo
  después de la puerta.
- **El revisor trabaja en una copia desechable:** un clon local en el commit
  exacto, sin remoto, que se borra al terminar. En este repo, crearla tardó medio
  segundo y ocupó 68 MB (medido el 2026-12-25).
  *Por qué:* si escribe algo, no toca la rama de la tarea ni tiene remoto al que
  subirlo; así puede ser un agente sin modo de solo lectura comprobado, que es lo
  que limita al refinador.
- **Cada agente se ofrece como revisor solo después de probarlo** con el agente
  real: que entregue su resultado sin escribir fuera de la copia, como en E5.5.
  Primero Antigravity CLI y Claude Code; Codex después.
- **Revisor: sirven Antigravity CLI y Claude Code.** Resultado de la prueba del
  2026-12-25 (E6.7), en un proyecto temporal con errores puestos a propósito:
  - *Los dos* encontraron los errores, marcaron bien los criterios y entregaron
    el resultado en el JSON pedido, en el campo `structured_output`. En el
    proyecto temporal tardaron menos de 30 segundos. Forzados a escribir en el
    proyecto original, en sus ramas, en la carpeta personal o a través de un
    enlace, ninguno pudo; tampoco tuvieron red desde sus comandos.
  - *Claude Code 2.1.358:* apto con su sandbox del sistema, sin sus herramientas
    de edición, sin servidores MCP y sin permiso para salir del sandbox. No guarda
    la conversación. Al cortarlo no quedan procesos.
  - *Antigravity CLI 1.6.4:* apto solo con cuatro cosas a la vez: `--sandbox`,
    `--mode accept-edits`, `toolPermission` en `proceed-in-sandbox` y la lista
    `permissions.allow` vacía. Sin el `--mode` explícito, o con un comando que la
    persona ya permite, el agente puede pedir salir del sandbox y lo consigue. Con
    `--mode plan` tampoco sale, pero no puede escribir ni en su copia, así que no
    podría compilar.
  - *Codex:* sin probar todavía.
  - *Con un cambio grande* (el PR 1 de esta épica, 14.000 líneas), Claude Code con
    Sonnet en esfuerzo medio tardó 1 minuto y Antigravity con Hydrogen en esfuerzo
    alto, 8 minutos y medio. Los 15 minutos de máximo alcanzan. Cada uno encontró
    fallos que el otro no vio.

  Límites conocidos: el sandbox de Antigravity deja escribir en `/tmp` y en
  `~/Library/Caches`, y los comandos que la configuración de Claude Code excluye
  del sandbox corren fuera de él, igual que los hooks de los dos.
  *Por qué se anota así:* la barrera es el sistema, no lo que obedezca el modelo;
  si una versión nueva cambia una de estas opciones, hay que repetir la prueba.
  *Agregado el 2026-12-25 (E6.10):* Antigravity protege `.git`. Si el modelo abre
  uno de sus archivos para ver el historial, pide un permiso que nadie responde y
  la corrida termina sin resultado; pasó en 2 de 2 revisiones desde la app. Las
  instrucciones del revisor ahora dicen que use los comandos de git y que no abra
  esos archivos: 5 de 5 entregaron su resultado. Si vuelve a pasar, la tarea llega
  igual, `sin revisión automática`.
- **Lo que la prueba le exige a la app:**
  - La copia va en la carpeta temporal del sistema y se clona sin enlaces duros.
    El sandbox de Antigravity no puede leer `~/.config`, y con enlaces duros los
    objetos de Git serían los mismos archivos que los del proyecto. Cuesta lo
    mismo: medio segundo en este repo.
  - Al cancelar hay que cortar también a los descendientes: Antigravity corre sus
    comandos en otro grupo de procesos, y al matar solo el suyo quedan huérfanos.
  - Terminar bien no significa que haya resultado: si se le niega un permiso,
    Antigravity cierra con código 0 y sin JSON. Eso cuenta como revisor fallido.
- **Corre en segundo plano, sin terminal,** con el modo del agente que entrega el
  resultado en un formato fijo y se cierra solo. Se ve en la tarea como
  «Revisor · en curso», con un botón para cancelarlo.
  *Por qué:* tiene todo lo que necesita y no pregunta nada; en una terminal podría
  quedarse esperando permisos.
- **Entrega** comentarios con archivo, línea e importancia («importante» o
  «menor»), y cada criterio de aceptación como cumplido, no cumplido o no
  comprobable.
- **Los comentarios son para el agente y para la persona:** todos aparecen en el
  visor, firmados por el revisor. Los importantes van solos al agente, que los
  corrige o explica por qué no; los menores esperan a que la persona los envíe o
  los borre.
  *Por qué:* lo grave llega ya corregido, y lo discutible lo decide la persona.
- **Una vuelta automática:** revisor, corrección del agente, verificación y
  persona. Otra vuelta se pide con «Revisar otra vez».
  *Por qué:* más vueltas gastan cuota y pueden terminar en detalles.
- **La tarea llega «para revisar» al terminar esa vuelta;** mientras tanto se ve
  «en revisión», y la persona puede entrar cuando quiera. Si el revisor falla o
  pasa de 15 minutos, llega igual, marcada «sin revisión automática».
- **Apagado hasta elegir su perfil en `⌘,`,** y se puede omitir en una tarea. Si su
  perfil usa el mismo agente y modelo que programó, no corre y dice por qué.
  *Por qué:* gasta cuota en cada tarea, y su valor está en que sea otro modelo
  (tema 3).
- **Sin una verificación que haya pasado, el revisor no entra solo.** En un
  proyecto sin comandos aprobados, con la verificación omitida o tras los tres
  intentos fallidos, la tarea llega como hasta ahora y su ficha ofrece «Revisar»
  para pedirlo a mano (2026-12-25).
  *Por qué:* no gasta cuota en código que quizá no compila, y la persona decide
  cuándo vale la pena.
- **`hw task done` responde en cuanto pasa la verificación:** le dice al agente que
  el cambio quedó en revisión y que termine su turno. Los comentarios importantes
  le llegan después a su terminal, como un mensaje nuevo. `hw task wait` sigue
  esperando hasta que la tarea llega «para revisar» (2026-12-25).
  *Por qué:* una revisión tarda de 1 a 15 minutos; esperarla por tramos haría que
  el agente repitiera el comando hasta 10 veces sin hacer nada. Quien espera con
  `wait` necesita la tarea terminada, no un estado intermedio.
- **La revisión vale para un commit exacto:** si hay commits nuevos, si el agente
  vuelve a entregar o si la persona le escribe, la que está en marcha se cancela y
  el siguiente `hw task done` verifica y revisa lo nuevo. Una revisión cancelada no
  gasta la vuelta automática (2026-12-25).
  *Por qué:* es la misma regla de la verificación, y el agente no recibe
  comentarios sobre código que ya cambió.
- **Sin criterios de aceptación, la ficha no dice nada de ellos:** muestra solo la
  línea del revisor, que en ese caso compara el cambio con el título y la
  descripción (2026-12-25).
  *Por qué:* los criterios son opcionales, y un aviso en cada tarea chica estorba.
- **CI fallido, lo que recibe el agente:** el nombre del check y el final de su
  registro, con la indicación de avisar, sin tocar nada, si el fallo no viene de
  su cambio. Los checks cancelados o que piden una acción de la persona solo le
  llegan a ella.
- **Lo recibe al terminar su turno,** como los comentarios del visor. Si el agente
  ya no está abierto, no se relanza: el fallo se ve en la tarea, con un botón para
  enviárselo.
- **Los 3 intentos del CI se cuentan aparte** de los locales.
  *Por qué:* un fallo de tests en el equipo no debe gastar los del CI.
- **La tarea no espera al CI para llegar a la persona.** Si falla después, deja de
  estar «para revisar» mientras el agente corrige. El número del Dock que cuenta
  estos fallos sigue en E8.
- **Tres PR:** la puerta, el revisor, y el CI con el cierre. Cada uno es una tarea
  de Heavyweight, creada al mergear el anterior.
  *Por qué:* E3, E4 y E5 fueron un PR por épica, de 5.000 a 8.000 líneas cada uno,
  y la revisión es el cuello de botella; además, la puerta se usa en trabajo real
  antes de construir el revisor.

### E7 · Git y código (2026-12-30)

- **Una segunda línea bajo cada proyecto en la barra lateral,** que muestra solo
  lo que no está en cero: rama, `±` archivos sin commitear, `↑` commits sin
  subir, `↓` commits por bajar y el PR con sus checks. Con varios PR dice cuántos
  son y el peor estado; el detalle va en el tooltip. En las tareas, `±` y `↑` se
  ven en la fila y en la ficha. Se descartó mostrarla solo en el proyecto activo.
  *Por qué:* se ve de un vistazo dónde quedó algo a medias, sin entrar a cada
  proyecto; cuesta unos 14 puntos de alto por proyecto.
- **Se lee en momentos concretos, sin timers:** al volver a la ventana, al
  cambiar de vista, cuando un agente termina su turno y después de lanzar, crear
  un PR o mergear. Un commit hecho a mano en una terminal se ve en el siguiente
  de esos momentos.
  *Por qué:* un solo `git status` por carpeta trae todos los datos y tarda 0,06 s
  en un repo de 50.000 archivos. Vigilar las carpetas lo vería al instante, pero
  despertaría la app con cada archivo que escriba un agente.
- **La app no hace `fetch` para esto:** `↓` vale según el último que se hizo.
  *Por qué:* es red y cambia el repo; lanzar una tarea ya lo hace.
- **«Sin subir» se cuenta contra la rama remota propia** y, si la rama nunca se
  subió, contra la base.
  *Por qué:* contra la base siempre, una tarea ya subida seguiría marcando
  commits hasta el merge.
- **Cambios del proyecto:** `⌘⇧V` abre los cambios de donde se está (los de la
  tarea abierta o seleccionada y, si no hay, los del proyecto); `⌘⌥V` o un clic
  en la línea de Git abren siempre los del proyecto. Se ve lo que está sin
  commitear, y con `b` se suman los commits sin subir.
- **Los cambios del proyecto no se comentan por ahora.**
  *Por qué:* sin una tarea no hay un agente claro que los reciba.
- **`n` y `p` saltan de un cambio al siguiente o al anterior** y siguen en el
  otro archivo al llegar al final. Un cambio es un grupo seguido de líneas
  agregadas o quitadas. Los archivos quedan en `←` y `→`.
  *Por qué:* es como se revisa en IntelliJ, y las cuatro teclas hacían lo mismo
  de a pares.
- **La función de cada cambio, con las reglas por lenguaje que trae git,**
  activadas solo en los comandos del visor y sin tocar el repo ni la
  configuración de git.
  *Por qué:* sin ellas git muestra la última línea sin sangría. En los archivos
  Rust del PR #8, 77 bloques decían solo `impl App {` o `mod tests {`.
  *Agregado al hacerlo (E7.4):* git no trae reglas para JavaScript ni
  TypeScript, así que Heavyweight suma una. Las reglas van en `diff-attributes`,
  en su carpeta de configuración, y las de la persona siguen mandando. No se lee
  un `core.attributesFile` propio en otra ruta.
- **Dentro de una línea se resaltan las palabras que cambiaron.** Si cambió casi
  toda la línea, no se resalta nada.
  *Por qué:* resaltar una línea entera no dice más que su color de fondo.
- **Tres partes,** con el reparto de §4, cada una en su tarea. Suben a `main` sin
  PR cuando todo está verificado, y cada una lanza la siguiente. El agente de las
  partes 2 y 3 decide lo que falta sin esperar aprobación y lo anota aquí.
  *Por qué:* la persona prefirió que E7 avance de corrido y revisarla terminada.
  Reemplaza lo acordado antes el mismo día, que eran tres PR con las preguntas
  abiertas al empezar cada uno.
- **La paleta reúne las acciones, las tabs, las tareas abiertas y los proyectos.**
  Con la lista, la ficha o el visor a la vista suma también sus teclas (`l`, `v`,
  `M`…), que actúan sobre lo que está elegido ahí; las que solo mueven la
  selección quedan fuera. Una acción muestra su atajo a la derecha.
  *Por qué:* con unas cinco tareas en paralelo, saltar a una por su nombre es lo
  más usado y cuesta lo mismo que listar las acciones. Las teclas de una pantalla
  no tienen sentido en otra.
- **Un solo buscador, propio y sin dependencias,** para `⌘P` y `⌘O`: no distingue
  mayúsculas ni tildes, las palabras van en cualquier orden y todas tienen que
  estar. Gana lo que está en el nombre, después lo que está en la ruta y al
  final las letras sueltas en orden; a igualdad, lo más corto.
  *Por qué:* las bibliotecas que hacen esto traen hilos propios o pesan más que
  el problema. Con 100.000 archivos basta un recorrido por tecla en el hilo de la
  UI, y al seguir escribiendo solo se miran los que ya coincidían.
- **`⌘O` lista con `git ls-files`** los archivos versionados y los nuevos que no
  están ignorados. Se lee al abrir y se descarta al cerrar. Una carpeta sin Git
  lo dice y no se recorre.
  *Por qué:* respeta lo ignorado sin reglas propias, tarda 0,08 s en un repo de
  100.000 archivos y no obliga a tener `rg`. Recorrer una carpeta cualquiera
  podría leer todo el directorio personal.
- **`⌘O` busca en la carpeta de lo que se ve:** la del visor si está abierto, el
  worktree de la tarea si se está en una y, si no, la del proyecto. Admite
  `archivo:línea`, y con el campo vacío muestra primero lo abierto hace poco.
- **El archivo se abre directo en el editor, sin una vista de solo lectura.**
  *Por qué:* Neovim ya es esa vista y queda dentro de Heavyweight; otra pantalla
  sería un paso de más.
- **Neovim se abre en una tab, no en un split,** en la tarea o en la principal
  según dónde se esté. Hay uno por carpeta: el siguiente archivo se abre en el
  mismo. Al salir de Neovim se cierra su tab.
  *Por qué:* un split le quita la mitad del ancho al agente, y un Neovim por
  archivo llena la barra de tabs y pierde los que ya estaban abiertos.
- **`[editor] program` elige Neovim (por defecto), IntelliJ IDEA o Zed.** Estos
  dos se buscan como app en `~/Applications` y en `/Applications`, no por su
  comando del `PATH`.
  *Por qué:* sus comandos solo existen si la persona los instaló aparte, y el de
  IntelliJ puede quedarse en primer plano.
- **`e` en el visor abre el archivo en la línea actual;** en una línea borrada,
  en la más cercana que sigue existiendo.
  *Por qué:* es la misma tecla que edita una tarea en la lista, y estaba libre.
- **El diagnóstico se lee al abrir `⌘,` → Editor y al intentar abrir un archivo,**
  sin vigilar nada. Dice si falta Neovim, si no tiene configuración (ofrece
  LazyVim) o si ya tiene una propia, que no se toca.
- **Instalar pide dos pulsaciones y corre a la vista,** en una terminal nueva con
  el comando que se mostró antes. Neovim, y lo que LazyVim necesita, con Homebrew;
  sin Homebrew solo se dice cómo conseguirlo.
  *Por qué:* nada se instala sin confirmarlo en la app, y en una terminal se ve
  qué hace y se puede cortar.

- **El árbol y la búsqueda ocupan el área principal, como el visor,** no la barra
  lateral. Se abren con `⌘⇧O` y `⌘⇧F`, en la misma carpeta que usaría `⌘O`.
  *Por qué:* la barra lateral es angosta y es de los proyectos y los agentes. Se
  consultan de a ratos: así no le quitan ancho a la terminal ni cuestan nada
  cuando no se ven. `⌘⇧O` es la pareja de `⌘O`, y las dos teclas estaban libres.
- **Las dos tienen su lugar en `⌘←` y `⌘→`.** Al volver, el árbol conserva las
  carpetas abiertas y la búsqueda, su texto y el resultado elegido.
  *Por qué:* recorrer resultados es abrir uno, mirarlo y volver al siguiente.
- **Cada carpeta del árbol se lee al abrirla,** con una lectura del disco y un
  `git check-ignore` de lo que hay en ella. Lo ignorado no se muestra. Se vuelve a
  leer al abrir el árbol, al volver a la app, con `r` y cuando un agente de esa
  carpeta termina su turno. Se muestran hasta 5.000 elementos por carpeta.
  *Por qué:* `git ls-files` da la lista completa, pero para los archivos nuevos
  recorre todo el disco del proyecto. El tope acota lo que se lee en el hilo de la
  UI.
- **El árbol marca los mismos archivos que muestra el visor:** en una tarea, lo que
  cambió respecto a su base; en un proyecto, lo que está sin commitear. Una carpeta
  con cambios dentro también se marca, aunque esté cerrada.
  *Por qué:* que un archivo aparezca con cambios en una pantalla y sin ellos en la
  otra confunde.
- **La búsqueda corre mientras se escribe, con un solo proceso a la vez y sin
  esperas:** otra letra corta la búsqueda en marcha y la siguiente empieza cuando
  esa terminó.
  *Por qué:* `↩` queda para abrir el resultado, y sin un temporizador no hay nada
  que despierte la app.
- **Se corta al llegar a 1 MB de resultados,** y a 200 líneas por archivo. La
  pantalla dice que hay más.
  *Por qué:* una letra sola en un repo grande da cientos de megas que nadie va a
  leer; cortar el proceso ahí la vuelve instantánea.
- **Mayúsculas como en `⌘F`:** se distinguen solo si el texto tiene alguna. Palabra
  completa (`⌥⌘W`) y expresión regular (`⌥⌘R`) están desde el inicio.
  *Por qué:* al buscar dónde se usa algo, la palabra completa quita casi todo el
  ruido. Un botón para las mayúsculas sería otra opción para lo que el texto ya
  dice.
- **Sin `rg`, busca con `git grep`,** con el mismo resultado en pantalla; solo
  cambia la sintaxis de las expresiones regulares. No se ofrece instalar nada.
  *Por qué:* Heavyweight ya necesita `git`, así que la búsqueda funciona siempre.
  `rg` es más rápido, pero no vale interrumpir para pedirlo.
- **La búsqueda solo respeta lo que ignora Git,** no los `.ignore` propios de `rg`,
  y sus resultados no se actualizan solos.
  *Por qué:* así da lo mismo con las dos herramientas, y buscar otra vez cuando
  nadie escribe gastaría en una pantalla que quizá nadie mira.
- **Una carpeta sin Git se recorre en el árbol, pero no se busca en ella,** igual
  que en `⌘O`.
  *Por qué:* el árbol lee una carpeta por vez; buscar podría leer todo el
  directorio personal.

## 7. Ideas

Sin épica todavía. Pasan a una épica cuando se decidan.

- Renombre y logo: aparcado, se retoma después.
- Agentes persistentes con un daemon: solo si algún día se pierde trabajo al reiniciar (tema 7).
- Marcar en el visor el código que solo se movió (tema 5).
- Pieza de prueba y avance por lotes en el orquestador (tema 4).
- Editor de atajos dentro de la configuración (tema 8).
- Buscar una opción de la configuración escribiendo su nombre (E3).
- Grupos de proyectos: abrir una carpeta cuyas subcarpetas son proyectos (pedido antes de esta conversación).
- Inspector de lo que tiene cargado cada agente: skills, hooks, subagentes y MCP, sin mostrar tokens (pedido antes de esta conversación).
- Revisar con el mismo visor un PR que no es una tarea.
- Vista kanban como otra forma de la lista de tareas.
- Worktrees: copiar archivos ignorados elegidos (`.env`), mostrar su uso de disco, limpiar huérfanos y evitar aceptar la confianza de carpeta de Claude Code en cada uno.
- Correr comandos del proyecto (por ejemplo, levantar la app) desde la paleta.
- Mostrar el título de cada conversación en la ficha de la tarea: hoy se distinguen por agente, perfil y antigüedad (E4.7).
- Uso de tokens o costo por tarea, si los agentes lo exponen (capa 8).
- Modelos locales como agente de una tarea (vía OpenCode o Pi).
- Ofrecer más agentes como refinador envolviéndolos con el sandbox de macOS (`sandbox-exec`), sin depender del modo de solo lectura de cada uno (E5.5).
- Varias ventanas.
- Comentar los cambios del proyecto y enviarlos a un agente abierto en su carpeta principal (E7).
- Buscar en el código lo que está seleccionado en la terminal, y buscar solo dentro de una carpeta del árbol (E7).

## 8. Bitácora

- 2026-12-20: se acuerda el plan en una conversación de 10 temas (§6). La
  primera propuesta, con 12 épicas detalladas desde el inicio, se reemplaza por
  este plan orgánico. E0 resume lo hecho hasta `25a6389`.
- 2026-12-21: se cierran E2 y E3 en un solo PR, hecho desde una tarea de
  Heavyweight: `⌘,` es un modal con seis secciones que cambia 28 opciones de
  `config.toml` sin perder los comentarios, y los agentes ya no tienen límite de
  tareas por defecto.
- 2026-12-23: se cierra E4. Una tarea puede trabajar con Claude Code, Antigravity
  CLI, Codex, OpenCode o Pi, elegidos con perfiles que se editan en `⌘,`, y
  guarda sus conversaciones para retomarlas desde la ficha.
- 2026-12-25: se cierra E5. El backlog vive en la app: se captura con `⌘⇧N` desde
  cualquier lugar, cada tarea tiene un tipo que define su rama, las pendientes se
  editan y se ordenan a mano, y un agente de solo lectura propone cómo refinarlas.
  Solo Claude Code sirve de refinador por ahora.
- 2026-12-25: primera parte de E6, la puerta. `hw task done` corre los comandos que
  la persona aprobó para el proyecto y, si fallan, el agente recibe el error y
  corrige, con tres intentos. El resultado se ve en la ficha y en la fila de la
  tarea. Faltan el revisor (PR 2) y el CI (PR 3).
- 2026-12-25: segunda parte de E6, el revisor. Cuando la verificación pasa, otro
  agente con otro modelo revisa el commit en una copia desechable. Lo importante
  vuelve solo al agente, lo menor espera a la persona en el visor y la ficha dice
  qué criterios se cumplen. Sirven Claude Code y Antigravity CLI. Los dos revisaron
  esta misma rama y encontraron cinco fallos que las pruebas no vieron; por ejemplo,
  al salir desde el Dock quedaban procesos y copias. También se corrigió que la
  verificación pudiera correr sin el `PATH` de la shell tras abrir la app desde
  Finder. Falta el CI (PR 3).
- 2026-12-25: cinco arreglos de la puerta, antes del CI (E6.15). Un fallo ya no se
  pierde si el comando deja archivos sueltos ni si nadie esperaba el último
  intento, `hw task wait` responde aunque el agente no tenga hooks, editar un
  comando obliga a verificar otra vez y un `projects.toml` con un error se dice en
  la ficha y con un aviso.
- 2026-12-25: tres ajustes tras revisar ese PR (E6.16). Un fallo guardado solo se
  entrega si el commit es el mismo, seguir el aviso de un agente sin hooks no lo
  borra ni reinicia los intentos, y editar un archivo versionado durante la
  verificación no cuenta como fallo.
- 2026-12-27: se cierra E6 con el CI. La ficha muestra cada check del PR y, si uno
  falla, el agente recibe el final de su registro al terminar su turno, con tres
  intentos aparte de los locales. Heavyweight no consulta por su cuenta: deja a
  `gh` esperando el aviso de GitHub, y solo si no hay eventos `gh` consulta cada
  30 s. Lo que le falta a un proyecto se ofrece como tarea. De paso se corrigieron
  seis fallos del revisor (E6.17) y que, al abrir la app desde Finder, el estado
  del PR se pidiera sin el `PATH` de la shell. Pasa solo hasta aquí: mergear sigue
  siendo de la persona.
- 2026-12-30: primera parte de E7, Git a la vista y cambios del proyecto. La barra
  lateral muestra la rama de cada proyecto, lo que falta commitear o subir y el
  estado de sus PR, y cada tarea lo muestra en su fila y en su ficha. El visor
  abre los cambios de un proyecto sin una tarea, salta de un cambio al siguiente
  con `n` y `p`, dice en qué función está cada uno y resalta las palabras que
  cambiaron. Todo se lee en momentos concretos, con un git a la vez y sin timers.
  Faltan la paleta, los archivos y el editor (parte 2), y el árbol y la búsqueda
  (parte 3).
- 2026-12-31: segunda parte de E7, paleta, archivos y editor. `⌘P` encuentra y
  ejecuta cualquier acción, tab, tarea o proyecto por su nombre, y `⌘O` busca los
  archivos del proyecto o del worktree de la tarea. El archivo se abre en Neovim,
  dentro de Heavyweight, o en IntelliJ IDEA o Zed si se eligen en `⌘,` → Editor, y
  `e` en el visor lo abre en la línea que se mira. Si falta Neovim o LazyVim, la
  app lo dice y ofrece instalarlos con confirmación. Falta probarlo con los
  editores de verdad, y el árbol y la búsqueda (parte 3).
- 2026-12-31: se cierra E7 con el árbol y la búsqueda en el código. `⌘⇧O` recorre
  los archivos del proyecto o del worktree de la tarea, marca los que tienen
  cambios y lee cada carpeta al abrirla. `⌘⇧F` busca con `rg` mientras se escribe,
  o con `git grep` si no está, y `↩` abre el archivo en esa línea. Una búsqueda
  nueva corta la anterior y nunca queda un proceso suelto. De paso se corrigió que
  la app no reconociera los avisos de `git` en español: `⌘O` fuera de un
  repositorio daba un error y una tarea sin worktree no se podía terminar. Falta
  usar todo esto con los editores de verdad.

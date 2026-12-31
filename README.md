# Heavyweight

(Antes Vord.) Terminal nativa para macOS, escrita en Rust, para programar con agentes de IA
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
ícono por agente (hover = tooltip, click = ir a su pane). En `AGENTES` (y en
el tooltip del rail), los agentes que corren dentro de una tarea muestran el
título de la tarea y hacer clic entra directo a la tarea.

## Instalar

### Descarga directa (usuarios)

Requisitos: Mac con Apple Silicon (arm64) y macOS 14 o superior.

1. Descarga `Heavyweight-X.Y.Z-macos-arm64.zip` desde la página de
   [Releases de GitHub](https://github.com/Dellingeer1/heavyweight/releases).
2. Descomprime el archivo y mueve `Heavyweight.app` a `/Applications`.
3. La primera vez que la abras, macOS puede bloquearla porque se firma con un
   certificado propio y no con un Developer ID de Apple: permítela en
   **Configuración del Sistema → Privacidad y seguridad** (*Abrir igualmente*).

### Desde el código (desarrolladores)

```sh
./scripts/bundle.sh --install     # compila y copia Heavyweight.app a /Applications
```

Requisitos: macOS 14 o superior, `rustup` (el toolchain está fijado en
`rust-toolchain.toml` y rustup lo instala solo) y las Command Line Tools de
Xcode (no hace falta Xcode completo).

`--install` también enlaza el CLI en `~/.local/bin/hw` y deja
`~/.local/bin/vord` como alias del mismo ejecutable. No borra
`/Applications/Vord.app`: si tus hooks de Claude Code o Antigravity todavía lo
usan, el script lo avisa y basta con `hw integration install claude|agy`. Si
`~/.local/bin` no está en tu `PATH`, agrégalo o crea el enlace en otro lugar:

```sh
ln -s /Applications/Heavyweight.app/Contents/MacOS/heavyweight /usr/local/bin/hw
```

### Transición desde Vord

Heavyweight es otra app para macOS (`io.github.dellingeer1.heavyweight`), así
que se instala junto a Vord sin reemplazarlo:

1. `./scripts/bundle.sh --install`: instala `Heavyweight.app` y los comandos
   `hw` y `vord` (alias). `/Applications/Vord.app` queda intacto.
2. Cierra Vord con `⌘Q` para que guarde la sesión.
3. Abre Heavyweight. En el primer arranque copia `config.toml`,
   `session.json` y `agents/` de `~/.config/vord` a `~/.config/heavyweight`;
   `~/.config/vord` no se toca. Si Vord seguía abierto, copia igual y avisa
   con un toast que la sesión es la de ese momento.
4. `hw integration install claude` y `hw integration install agy`:
   reemplazan los hooks que apuntan a `Vord.app` (el script de instalación
   avisa si quedan). Mientras tanto, los hooks viejos siguen funcionando,
   porque cada pane exporta también `VORD_PANE_ID` y `VORD_SOCKET`.
5. Para macOS es una app nueva: vuelve a pedir el acceso a carpetas como
   Documentos o Escritorio, y si Vord tenía "Acceso total al disco" hay que
   dárselo a mano en Ajustes del Sistema → Privacidad y seguridad.
6. Cuando todo funcione, borra `/Applications/Vord.app` (y, si quieres,
   `~/.config/vord`). La 1.2 quita el alias `vord` y las variables `VORD_*`.

### Integración con Claude Code y Antigravity CLI (recomendada)

```sh
hw integration install claude      # agrega hooks a ~/.claude/settings.json (con backup)
hw integration uninstall claude    # los quita y deja intacto lo demás
hw integration install agy         # agrega hooks a ~/.gemini/config/hooks.json (con backup)
hw integration uninstall agy       # los quita y deja intacto lo demás
```

Con los hooks, el estado working, blocked o idle es exacto y Heavyweight sabe qué
conversación tiene abierta cada agente, para reanudarla (`resume_agents`). Los de
Claude también permiten contar subagentes activos mediante
`SubagentStart` y `SubagentStop` (la barra lateral muestra
`working · 3s · 2 subagentes` y la lista `trabajando · 2 subagentes`; si `Stop`
llega con `background_tasks` que incluya subagentes `running`, sigue como
working). Si los instalaste antes de esta versión, repite
`hw integration install claude` para agregar `SessionStart`, `SubagentStart` y
`SubagentStop`. Sin ellos, Heavyweight lee la pantalla del agente con reglas en
`assets/manifests/*.toml`.

### Micrófono

Heavyweight declara el uso del micrófono para que los programas de la terminal,
como el modo de voz de Claude Code, puedan usarlo. macOS pregunta la primera vez
que un programa lo usa, no al abrir la app; si no lo usas, nunca te lo pide. El
permiso es de Heavyweight y vale para todo lo que corre en sus terminales.

- Se cambia en **Ajustes del Sistema → Privacidad y seguridad → Micrófono** (en
  español latinoamericano: **Configuración del Sistema → Privacidad y
  seguridad → Micrófono**).
- Para que macOS vuelva a preguntar:
  `tccutil reset Microphone io.github.dellingeer1.heavyweight`.
- Después de instalar una versión con este cambio, reinicia Heavyweight para
  que los programas puedan pedir el permiso.

## Actualizaciones

Heavyweight comprueba automáticamente si hay una versión nueva en los releases
públicos de GitHub (`Dellingeer1/heavyweight`) al abrir la app y cuando pasan
24 h (al volver a la ventana). Si la comprobación falla, no vuelve a reintentarla
más de una vez por hora.

- **Barra de título**: cuando hay una versión nueva muestra `Actualización X`
  (clic para abrir el diálogo); durante la descarga pasa a `Instalando X…`; y al
  terminar muestra `Reiniciar para usar X`.
- **Diálogo de instalación**: ofrece **Instalar**, **Cancelar** y, si el release
  incluye notas, **Ver novedades**. La descarga e instalación ocurren en disco
  con la app abierta (las terminales siguen funcionando) y la nueva versión se
  usa al reiniciar. Hacer clic en `Reiniciar para usar X` pide confirmación si
  hay agentes o procesos en primer plano (según `confirm_quit`).
- **Menú**: **Heavyweight → Buscar actualizaciones…** e **Instalar
  actualización…** (sin atajo por defecto; configurables en `[keys]` como
  `check_updates` e `install_update`).
- **Verificación y permisos**: antes de reemplazar el paquete, Heavyweight
  comprueba el identificador (`CFBundleIdentifier`), la versión
  (`CFBundleShortVersionString`) y la firma (`codesign` respecto a la app
  instalada); si algo falla, la app actual queda intacta. Si macOS impide
  reemplazarla, habilita Heavyweight en **Configuración del Sistema → Privacidad
  y seguridad → Gestión de apps**.
- **Desactivar o usar desde la terminal**: pon `check_updates = false` en
  `config.toml` o usa el interruptor **Buscar actualizaciones** en `⌘,`. Desde
  la terminal puedes usar `hw update --check` y `hw update`.

## Atajos

| Atajo | Acción |
|---|---|
| `⌘T` / `⌘W` | Nueva terminal (en el cwd del pane activo) / cerrar |
| `⌘⇧E`, doble clic en la pestaña | Renombrar el tab (`↩` confirma, `Esc` cancela) |
| `⌘D` / `⌘⇧D` | Dividir a la derecha / hacia abajo |
| `⌘⌥←↑→↓` | Mover el foco entre splits (`⌘⌥←→` sin split hacia ese lado cambia al tab anterior/siguiente) |
| `⌘1…9`, `⌘⇧[ ]`, `⌃Tab` | Ir a un tab |
| `⌘⌥1…9`, `⌘⇧↑↓` | Ir a un proyecto |
| `⌘B` | Expandir o minimizar el panel lateral |
| `⌘⇧A` | Saltar al siguiente agente que necesita atención |
| `⌘N` / `⌘⇧W` | Abrir proyecto / cerrar sus terminales y quitarlo del panel |
| `⌘↩` | Zoom del pane |
| `⌘K`, `⌘C`, `⌘V`, `⌘A` | Limpiar, copiar, pegar, seleccionar todo |
| `⌘F` | Buscar en el scrollback (`↩`/`⇧↩` navegan, `⌥⌘R` alterna expresión regular, `Esc` cierra) |
| `⌘G` / `⌘⇧G` | Buscar siguiente (más vieja) / anterior (más nueva); sin la barra, la abren |
| `⌘=` `⌘-` `⌘0` | Tamaño de fuente |
| `⌘,` | Configuración |
| `⌘⇧R` | Recargar `config.toml` |
| `⌘L` | Abrir o cerrar la lista de tareas del proyecto |
| `⌘I` | Abrir o cerrar la ficha de la tarea |
| `⌘⇧L` | Abrir o cerrar «Todas las tareas» |
| `⌘⇧N` | Nueva tarea (desde cualquier lugar) |
| `⌘⇧V` | Ver los cambios de la tarea (o del proyecto si no hay ninguna) |
| `⌘⌥V` | Ver los cambios de la carpeta principal del proyecto |
| `⌘←` / `⌘→` | Ir atrás / adelante entre vistas visitadas (en campos de texto mueven el cursor) |
| `⌘J` | Entrar o salir del modo navegación |
| `⌘P` | Abrir o cerrar la paleta de comandos |
| `⌘O` | Buscar un archivo del proyecto o de la tarea y abrirlo |
| `⌘⇧O` | Abrir o cerrar el árbol de archivos (en la carpeta que usaría `⌘O`) |
| `⌘⇧F` | Buscar en el código (en la carpeta que usaría `⌘O`) |
| `⌘?` | Abrir o cerrar el panel de atajos |
| `⌘click` | Abrir URL (con `⌘` sobre un hipervínculo se ve su destino real) |

Todos los atajos se pueden cambiar en `[keys]` del config (incluidos
`task_list` para `⌘L`, `task_card` para `⌘I`, `dashboard` para `⌘⇧L`,
`new_task` para `⌘⇧N`, `review_task` para `⌘⇧V`, `review_project` para
`⌘⌥V`, `go_back` y `go_forward` para `⌘←`/`⌘→`, `nav_mode` para `⌘J`,
`shortcuts` para `⌘?`, `palette` para `⌘P`, `open_file` para `⌘O`,
`file_tree` para `⌘⇧O`, `search_code` para `⌘⇧F`, y `finish_task` sin atajo por
defecto); las teclas dentro del modo navegación, de la lista de tareas, del
visor de cambios, del árbol de archivos y de la búsqueda en el código son fijas.
El menú nativo y el panel de atajos se generan desde ese keymap; también se ven
en `⌘,` → **Atajos**. Como `⌘P`, `⌘O`, `⌘⇧O` y `⌘⇧F` son atajos de Heavyweight,
ya no llegan a los programas de la terminal; `"cmd+p" = "none"`,
`"cmd+o" = "none"`, `"cmd+shift+o" = "none"` y `"cmd+shift+f" = "none"` los
devuelven.

El nombre de un tab es, en este orden: el que le pongas, el título del chat que
emite el agente (OSC 0/2, sin spinners, sufijos del harness, rutas ni
comandos), el nombre del agente o la carpeta del pane.

Al arrastrar una selección por encima o por debajo del pane, el scrollback se
desplaza, más rápido cuanto más lejos del borde.

### Proyectos

Además de `⌘N`, puedes abrir una carpeta en Heavyweight desde Finder (clic
derecho en una carpeta → *Servicios* o *Acciones rápidas* → **Abrir en
Heavyweight**), con `hw open CARPETA` en la instancia actual o al arrancar con
`hw CARPETA`. En los tres casos se aplica la misma regla:

- La raíz del proyecto es el repositorio git que contiene la carpeta (o la
  propia carpeta si no hay repo): si ya hay un proyecto con esa raíz, se activa
  (si no tiene terminales, abre un tab nuevo en esa carpeta; si ya tiene y la
  carpeta es la raíz, no crea nada; si es una subcarpeta, enfoca el pane que ya
  esté en esa carpeta o, si no hay ninguno, abre un tab nuevo en ella).
- Si no hay ningún proyecto con esa raíz, se crea un proyecto nuevo.
- Desde Finder y `hw open`, la ventana pasa al frente (si la app estaba cerrada
  al usar el servicio de Finder, macOS la abre y aplica la carpeta apenas
  aparece la ventana).

Al cerrar la última terminal de un proyecto (`⌘W`, la `×` de la pestaña o
`exit` en el shell), el proyecto queda en el panel lateral sin terminales ni
procesos y se guarda en `session.json` (con `"tabs": []`): se muestra atenuado
(avatar e iniciales más tenues, sin número de tabs) tanto en el panel expandido
como en el minimizado. Seleccionarlo (clic, `⌘⌥1…9` o `⌘⇧↑↓`) nunca abre una
terminal sola; el área principal muestra su nombre, su raíz (con `~`),
`⌘T  nueva terminal` (clicable, para abrir una en su raíz) y `⌘⇧W  quitar
proyecto` (con los atajos configurados en `[keys]`). `⌘⇧W` cierra todas sus
terminales y lo quita del panel (en un proyecto sin terminales lo quita
directamente; si hay un agente trabajando, pide repetir). Al arrancar, si la
sesión no tiene ningún pane, se abre un tab en la raíz del proyecto activo.

Cada proyecto que es un repositorio muestra una segunda línea en la barra
lateral con su rama, su estado de Git y los PR abiertos de sus tareas:

- `±3` archivos sin commitear (incluye los nuevos), `↑2` commits sin subir y
  `↓1` por bajar (según el último `git fetch`: la app no baja nada por su
  cuenta); lo que está en cero no se muestra.
- `#9` con `✓`, `✗` o `…` según los checks si hay un PR abierto, o `3 PR` con
  la marca del peor si hay varios.
- Al dejar el puntero encima se lee en palabras y un clic (o una etiqueta de
  `f` en modo navegación) abre en el visor los cambios sin commitear de la
  carpeta principal del proyecto (los commits, `push` y `pull` se hacen en la
  terminal); un proyecto que no es un repositorio no tiene esa línea.

Se actualiza sin timers al volver a la ventana, cambiar de vista o de tab,
cuando un agente deja de trabajar o al lanzar, terminar o actualizar el PR de
una tarea (un cambio hecho a mano en la terminal se ve en la siguiente de esas
ocasiones).

`./scripts/bundle.sh --install` ejecuta `/System/Library/CoreServices/pbs -update`
para registrar el servicio. Si **Abrir en Heavyweight** no aparece en Finder
después de instalar, puedes ejecutar `/System/Library/CoreServices/pbs -update` o
habilitarlo en **Ajustes del Sistema → Teclado → Atajos de teclado… → Servicios**
(en español latinoamericano: **Configuración del Sistema → Teclado → Funciones
rápidas de teclado… → Servicios**).

### Búsqueda

`⌘F` abre una barra arriba a la derecha del pane; si ya está abierta, vuelve a
seleccionar su texto. Al escribir se resaltan las coincidencias visibles, la
actual en otro color, y la barra muestra su posición desde abajo ("1/17": 1 es
la más reciente) o "999+" si hay más de 999. La actual es la primera por
encima del final de la vista que había al abrir la barra; la vista se desplaza
si no se ve o queda bajo la barra.

- `↩` o `⌘G` van a la siguiente más vieja (hacia arriba) y `⇧↩` o `⌘⇧G` a la
  siguiente más nueva; en los extremos dan la vuelta. Sin la barra, `⌘G` y
  `⌘⇧G` la abren con la última consulta.
- Con alguna mayúscula distingue mayúsculas (smart case); `⌥⌘R` o el botón
  `.*` alternan expresión regular.
- `Esc` cierra la barra y deja seleccionada la coincidencia actual, sin
  copiarla: `⌘C` la copia y escribir en el pane la borra. La barra también se
  cierra (sin seleccionar nada) al cambiar de pane o de tab. Al reabrirla
  recuerda la última consulta y el modo.
- El contador se calcula al escribir o navegar: la salida nueva no lo
  actualiza hasta la próxima tecla, pero la actual y el resaltado la siguen.
  Si la salida no deja saber cuánto subió el contenido (scrollback lleno con
  la vista abajo), se pierde la actual y `↩` vuelve a buscar. `⌘K` con la
  barra abierta limpia y vuelve a buscar.
- Mientras está abierta, las teclas van a la barra y nunca al pane; los atajos
  con `⌘` siguen funcionando (`⌘End` baja al final, `⇧RePág` sube una página).
  `⌘V` pega en la barra la primera línea del portapapeles.
- Cada búsqueda revisa como máximo unos 1,5 millones de celdas (~8 ms): con
  un scrollback muy grande el contador no es exacto ("1/40+") y, si la
  siguiente coincidencia está más lejos, la barra muestra "↩ busca más atrás":
  cada `↩` sigue desde donde quedó.

Los programas pueden mostrar hipervínculos (OSC 8) cuyo texto no coincide con
el destino. Con `⌘` sobre uno, un tooltip muestra el destino real, y `⌘click`
solo abre enlaces `http`, `https` y `mailto`: los `file://` o de otras apps no
se abren.

### Paleta de comandos

`⌘P` (`palette` en `[keys]`, o **Ir → Paleta de comandos…**) abre una lista
rápida con las acciones de la app y su atajo configurado, las tabs del
proyecto activo, las tareas abiertas y los proyectos. Con la lista de tareas,
la ficha de una tarea, el visor de cambios, el árbol de archivos o la búsqueda
en el código a la vista, incluye también las teclas de esa pantalla.

Al escribir, busca partes del nombre (o de su sección, proyecto o tab) en
cualquier orden, sin distinguir mayúsculas ni tildes, y muestra hasta 200
resultados. Se recorre con `↑`/`↓`, `⌃N`/`⌃P` y `RePág`/`AvPág` (o la rueda del
mouse); `↩` o un clic ejecutan la fila elegida, y `Esc`, `⌘P` o hacer clic
fuera la cierran.

### Abrir un archivo

`⌘O` (`open_file` en `[keys]`, o **Archivo → Abrir archivo…**) busca entre los
archivos versionados y los nuevos que Git no ignora. Busca en la carpeta del
visor de cambios, del árbol de archivos o de la búsqueda en el código si está
abierto, si no en el worktree (o carpeta) de la tarea abierta, y si no en la raíz
del proyecto activo; si esa carpeta no está en un repositorio de Git, lo dice.

Al escribir, filtra por partes de la ruta en cualquier orden (hasta 200
resultados) y admite `archivo:línea` para ir directo a una línea sin afectar
la búsqueda. Con el campo vacío salen primero los archivos abiertos hace poco
en esa carpeta. Se recorre con `↑`/`↓`, `⌃N`/`⌃P`, `RePág`/`AvPág` o la rueda
del mouse, y se cierra con `Esc`, `⌘O` o haciendo clic fuera.

`↩` o un clic abren el archivo con el editor que elijas en `⌘,` → **Editor** o
con `[editor] program`: [Neovim](https://neovim.io) (por defecto, dentro de una
tab de la tarea o del proyecto), IntelliJ IDEA o Zed. Con Neovim, abrir otro
archivo de la misma carpeta enfoca y reutiliza esa instancia; si no responde,
abre una nueva. IntelliJ IDEA y Zed se buscan en `~/Applications` y en
`/Applications`.

Neovim no viene con la app. `⌘,` → **Editor** dice si Neovim está instalado y
si tiene configuración, y ofrece instalar Neovim y
[LazyVim](https://www.lazyvim.org) con Homebrew: muestra siempre el comando,
pide confirmación y lo corre a la vista en una terminal. Sin Homebrew, solo lo
dice; una configuración propia de Neovim no se toca. Si instalas Homebrew con
la app abierta, hay que reiniciarla para que lo encuentre (el `PATH` de la
shell se lee una vez).

### Árbol de archivos

`⌘⇧O` (`file_tree` en `[keys]`, o **Archivo → Árbol de archivos**) abre el árbol
en el área principal, como el visor de cambios. Muestra la carpeta que usaría
`⌘O`: la del visor si está abierto, si no el worktree (o carpeta) de la tarea
abierta, y si no la raíz del proyecto activo. Con el árbol abierto, `⌘O` busca
en su carpeta. Si la tarea no tiene carpeta de trabajo o el proyecto ya no
existe, lo dice y no abre nada. `⌘⇧O` lo cierra, y `⌘←` vuelve a la vista
anterior; al volver, el árbol conserva las carpetas abiertas y la selección.

Es de solo lectura. Cada carpeta se lee al abrirla, de a una. Lo que Git
ignora no aparece; los archivos ya versionados sí, aunque coincidan con una
regla. `.git` nunca aparece. Primero van las carpetas y después los archivos,
en orden alfabético sin distinguir mayúsculas. Un enlace a una carpeta se ve
con `→` y no se abre. Una carpeta vacía dice «Vacía», y una que no se puede
leer, «No se pudo leer la carpeta».

Los archivos con cambios llevan la letra del visor (ver
[Ver los cambios y comentar](#ver-los-cambios-y-comentar)), y las carpetas con
cambios dentro, aunque estén cerradas, un punto. En una tarea con worktree, los
cambios son los que hay desde el punto donde su rama se separó de su base. En
un proyecto, o en una tarea sin worktree, son los que no están commiteados
(contra `HEAD`). El árbol no tiene `b`, así que no suma los commits sin subir.
El encabezado dice cuántos archivos tienen cambios.

| Tecla | Acción |
|---|---|
| `↑`/`↓` o `k`/`j` | Mover la selección |
| `→` o `l` | Abrir la carpeta o entrar en ella |
| `←` o `h` | Cerrar la carpeta o ir a la que la contiene |
| `↩` o `e` | Abrir el archivo en el editor, o abrir y cerrar la carpeta |
| `Espacio`/`⇧Espacio`, `AvPág`/`RePág` | Página siguiente o anterior |
| `g`/`G`, `Inicio`/`Fin` | Ir al inicio o al final |
| `r` | Volver a leer las carpetas abiertas |
| `Esc` o `q` | Cerrar el árbol (también `⌘⇧O`) |

Un clic en una fila la selecciona y hace lo mismo que `↩`; la rueda desplaza la
lista. `↩` y `e` abren el archivo con el editor que elijas (ver
[Abrir un archivo](#abrir-un-archivo)) y lo suman a los recientes de `⌘O`.

Se vuelve a leer al abrirlo, con `r`, al volver a la ventana y cuando termina el
turno de un agente de esa tarea o proyecto. Sin timers. Una carpeta muestra
hasta 5.000 elementos; si tiene más, su última fila lo dice.

En una carpeta que no está en un repositorio de Git, el árbol muestra todo lo
que hay, también lo que Git ignoraría, y no marca nada. Si Git no responde a
tiempo al pedir lo que ignora, la carpeta se muestra sin ese filtro.

### Buscar en el código

`⌘⇧F` (`search_code` en `[keys]`, o **Editar → Buscar en el código…**) abre la
búsqueda en el área principal. Busca en la misma carpeta que `⌘O`: la del visor
de cambios, del árbol o de la búsqueda si están abiertos; si no, el worktree (o
carpeta) de la tarea abierta, y si no la raíz del proyecto activo. Con la
búsqueda abierta, `⌘⇧F` selecciona el texto, y si ya está vacío o seleccionado,
la cierra.

Busca mientras escribes. Cada cambio del texto corta la búsqueda en marcha y la
nueva empieza cuando esa termina, así que solo hay un proceso a la vez. Los resultados
no se actualizan solos: si cambian archivos, escribe la consulta otra vez.

Los resultados van por archivo, con su ruta y su número de coincidencias. Debajo
va cada línea con su número y su texto, con la coincidencia resaltada. Un
archivo que llega a 200 líneas muestra `200+`.

- `⌥⌘W` busca la palabra completa, y `⌥⌘R` usa una expresión regular, como en
  la barra de `⌘F`. Las mayúsculas se distinguen solo si la consulta tiene
  alguna. En modo regex no cuentan las letras de los escapes (`\S`, `\W`,
  `\x4E`) ni el nombre de una clase Unicode (`\p{Lu}`).
- En una carpeta que no está en un repositorio de Git no busca, y lo dice.

| Tecla | Acción |
|---|---|
| `↑`/`↓` | Resultado anterior o siguiente (salta los encabezados) |
| `⌥↑`/`⌥↓` | Archivo anterior o siguiente |
| `RePág`/`AvPág` | Página anterior o siguiente |
| `↩` | Abrir el archivo en esa línea, con el editor que elijas (ver [Abrir un archivo](#abrir-un-archivo)) |
| `⌥⌘W` | Buscar la palabra completa |
| `⌥⌘R` | Buscar con una expresión regular |
| `Esc` | Cerrar la búsqueda |

Un clic en un resultado lo abre, y la rueda desplaza la lista. `⌘F` sigue
buscando en el texto de la terminal (ver [Búsqueda](#búsqueda)); con la búsqueda
en el código abierta no hay terminal enfocada, así que `⌘F` no hace nada.

`⌘←` vuelve a la búsqueda con el texto, las opciones y el resultado elegido,
pero sin seleccionar el texto. La última búsqueda se recuerda mientras la app
está abierta, en cualquier carpeta; no se guarda en disco.

Usa `rg` si está instalado en el `PATH` de la shell; si no, `git grep`. Los dos
respetan `.gitignore` e incluyen los archivos nuevos y los ocultos. Los
resultados son los mismos, salvo la sintaxis de las expresiones regulares (`rg`
usa la de Rust y `git grep` la extendida de POSIX) y los archivos versionados que
coinciden con una regla de `.gitignore`, que solo encuentra `git grep`.

Se corta al llegar a 1 MB de resultados, y la pantalla lo dice («hay más: afina
la búsqueda»). Si una búsqueda tarda más de 30 s, lo dice también. Una
expresión regular no válida o un fallo de la herramienta se muestran en lugar de
los resultados.

### Modo navegación

Las teclas sueltas pertenecen al shell y a los agentes, así que para moverte
sin modificadores Heavyweight ofrece un modo aparte.

- **Entrar**: `⌘J` (`nav_mode` en `[keys]`) o desde el menú **Ir → Modo
  navegación** (cierra la barra de búsqueda si estaba abierta).
- **Indicador**: aparece una píldora en la barra de título (`NAVEGACIÓN`, o
  `HINTS` cuando hay etiquetas) y un borde de acento más marcado en el pane
  enfocado y en el proyecto activo del panel lateral.
- **Salir**: `Esc`, `i`, `↩`, volver a pulsar `⌘J` o hacer clic en cualquier
  parte de la ventana. También devuelven a la terminal las acciones que abren
  o piden texto (`t`, `s`, `v`, `/` dentro del modo, o `⌘T`, `⌘N`, `⌘⇧N`, `⌘D`,
  `⌘⇧D`, `⌘⇧E`, `⌘F`, `⌘G`, `⌘⇧G`, `⌘V`, `⌘,` y abrir `config.toml`).
- **Teclas**: cualquier tecla sin función se descarta (nunca llega al pane), y
  los atajos del keymap con `⌘` o `⌃` siguen funcionando. La primera `g` de `gg`
  queda pendiente sin tiempo límite (otra tecla la cancela y se ejecuta). Con
  teclados no US como el español, `?`, `G`, `H`… se reconocen por el carácter
  que producen.

| Tecla | Acción |
|---|---|
| `j` / `k` | Proyecto siguiente / anterior |
| `h` / `l` | Tab anterior / siguiente |
| `H` / `L` | Foco al split de la izquierda / derecha (sin split hacia ese lado, tab anterior / siguiente) |
| `J` / `K` | Foco al split de abajo / arriba |
| `gg` / `G` | Primer / último proyecto |
| `1…9` | Proyecto N |
| `n` / `N` | Agente siguiente / anterior |
| `a` | Agente que necesita atención |
| `f` | Hints para saltar |
| `b` | Mostrar/ocultar panel lateral |
| `z` | Zoom del pane |
| `t` | Nueva terminal (sale del modo) |
| `s` / `v` | Dividir hacia abajo / a la derecha (sale del modo) |
| `/` | Buscar en el scrollback (sale del modo) |
| `?` | Atajos de teclado |
| `Esc` / `i` / `↩` | Volver a la terminal |

#### Hints (`f`)

En el modo navegación, `f` etiqueta «Todas las tareas», los proyectos, los
agentes, los tabs visibles y los panes del tab activo (cuando hay más de uno
visible); en las vistas de tareas también etiqueta los encabezados de proyecto
en «Todas las tareas», sus filas y los botones visibles («+ Nueva tarea»,
«Terminales», «Terminadas», «Tipo: todas», «Lanzar», «Lanzar sin prompt», «Editar»,
«Refinar», «Refinador», «Aceptar», «Ajustar», «Descartar», «Texto original»,
«Iniciar agente», «Relanzar», «Abrir PR», «Terminar» y «← Tareas»), con letras del
alfabeto `asdfghjklqweruiop` (una letra hasta 17 objetivos; una o dos letras sin prefijos
ambiguos si hay más). Escribir la etiqueta enfoca ese objetivo y vuelve a la
terminal; `⌫` borra la última letra escrita y `Esc` cancela los hints y vuelve
al modo navegación.

#### Panel de atajos (`⌘?`)

Se abre con `⌘?` (`shortcuts` en `[keys]`), con `?` dentro del modo navegación
o desde **Ayuda → Atajos de teclado**. Muestra los atajos activos de `[keys]`
en `config.toml` junto con las tablas fijas de la lista de tareas, nueva tarea, tarea sin terminales, el modo navegación y los hints. Se
desplaza con `j`/`↓`, `k`/`↑`, `AvPág`/`Espacio`, `RePág` o la rueda del
mouse, y se cierra con `Esc`, `?`, `q`, `⌘?` o haciendo clic fuera de la
tarjeta. Al cerrarlo, el teclado vuelve al modo navegación si estaba activo al
abrir el panel, o a la terminal en caso contrario.

## Tareas

Cada proyecto puede tener una lista de tareas. Al lanzar una tarea, Heavyweight
abre en ella la terminal principal con el agente (Claude Code), que recibe el
título y la descripción como prompt; por defecto crea un `git worktree` con su
rama `hw/<nombre>` (o `feat/<nombre>` y `fix/<nombre>` si es feature o fix),
aunque también puedes trabajar directo en la carpeta del proyecto. Dentro de la
tarea puedes abrir más tabs y terminales.

Requisitos: `git` (para worktrees, diff y PR; sin worktree, lanzar funciona
aunque el proyecto no sea un repo). Para crear el PR desde la app, `gh` con
sesión iniciada es opcional: sin él, si el remoto es de GitHub se abre la página
de comparación.

### Lista de tareas

`⌘L` abre o cierra la lista del proyecto activo; desde una tarea, el botón
`← Tareas` de la barra de tabs también vuelve a ella, y `⌘←` / `⌘→` recorren
los lugares visitados (terminales de un proyecto, su lista, una tarea y la vista
global; hasta 50 en memoria, sin incluir tabs). La lista se desplaza también con
la rueda o el trackpad.

Dentro de una tarea con tabs, el título en la barra (después de `← Tareas`) es
una pestaña que muestra la ficha de la tarea en lugar de la terminal, sin
interrumpir a los agentes; también se abre con `⌘I` (`task_card` en `[keys]`),
**Archivo → Ficha de la tarea** o su hint `f` en modo navegación. `⌘I` otra
vez, `Esc`, un clic en cualquier tab, `⌘1`…`⌘9`, una tab nueva o cambiar de
vista vuelven a la terminal (estado transitorio, fuera de `tasks.json` y del
historial `⌘←`/`⌘→`).

Cada fila muestra el punto de estado, el tipo (en su propia columna, antes del
título), el título, la etiqueta (`necesita input`, `verificando`, `en revisión`,
`para revisar`, `para revisar · sin verificar`,
`para revisar · sin revisión automática`, `verificación fallida`,
`fallan los checks`, `cambios pedidos`, `con conflictos`, `mergeado`, `listo`,
`trabajando`, `en reposo`, `con PR`, `PR cerrado`, `falta el worktree` o
`pendiente`; con `de un agente` junto al estado si la creó un agente, y
`creada por un agente` en la ficha), la rama (`en el proyecto` si
no usa worktree, o `sin lanzar`), los contadores de Git (`±`, `↑`, `↓`), el PR
(`#12`, `borrador` y `✓`/`✗`/`…` según los checks mientras esté abierto) y la
antigüedad; la ficha los dice en palabras en la sección **Git**. Una
pendiente con refinador
muestra `refinando`, `necesita input`, `refinador en espera` o `propuesta lista`
en lugar de `pendiente` (ver [Refinar](#refinar)). Dentro de la lista:

| Tecla | Acción |
|---|---|
| `↑`/`↓` o `k`/`j` | Mover la selección |
| `⌥↑`/`⌥↓` | Mover la tarea pendiente seleccionada (orden manual) |
| `↩` | Entrar a la tarea seleccionada |
| `n` | Nueva tarea |
| `e` | Editar tarea pendiente |
| `l` | Lanzar la tarea con su descripción como prompt, o relanzar una marcada `falta el worktree` (`git worktree prune` y `git worktree add` sobre su rama existente) |
| `r` | Refinar una pendiente o crear el PR (en una tarea lanzada) |
| `v` | Ver los cambios en el visor |
| `o` | Abrir el PR en GitHub |
| `M` | Aprobar y mergear el PR (pide repetir) |
| `p` | Ir a las terminales del proyecto |
| `h` | Alternar entre tareas abiertas y terminadas (historial) |
| `t` | Filtrar las pendientes por tipo (todas, ideas, features, fixes) |
| `⌫` o `d` | Borrar tarea pendiente (pide repetir) |
| `c` | Terminar la tarea (pide repetir) |
| `x` | Descartar la tarea y sus cambios (pide repetir) |

Las confirmaciones de `⌫`, `c` y `x` piden repetir la tecla (cualquier otra
tecla cancela); `M` pide repetir antes de 3 s. Mientras `c` o `x` corren, la
fila muestra `cerrando…`, y durante el merge, `mergeando…`.

`t` cambia el filtro por tipo entre todas, ideas, features y fixes; el botón
`Tipo: todas` del encabezado de la lista hace lo mismo (y tiene hint `f`). El
filtro solo oculta pendientes: las tareas lanzadas se ven siempre, y en el
historial no se aplica. No se guarda en disco. Si no queda ninguna pendiente de
ese tipo, la lista dice «Ninguna pendiente de este tipo». Si creas una tarea con
`n` que el filtro ocultaría, el filtro se quita; la captura con `⌘⇧N` no lo toca.

La lista separa «En curso» y «Pendientes», cada una con su número y solo si
tiene tareas. `⌥↑` y `⌥↓` mueven la pendiente seleccionada; el orden se guarda
en `tasks.json` y se conserva al reiniciar. Las tareas nuevas entran al final, y
las de versiones anteriores quedan en su orden de siempre (por antigüedad) hasta
que se mueva alguna. Con un filtro por tipo activo, la tarea pasa a la anterior
o a la siguiente que se ve, y el encabezado dice, por ejemplo,
«Pendientes · ideas». Las que están en curso siguen ordenadas por urgencia:
sobre ellas `⌥↑` y `⌥↓` avisan `Solo se ordenan las tareas pendientes`.

Los botones de la vista de tareas muestran su atajo en el tooltip. Una tarea
pendiente (sin lanzar) tiene su propia pantalla, con los botones `Lanzar` (`l`),
`Lanzar sin prompt` (`a`), `Editar` (`e`) y `Refinar` (`r`). Con una propuesta
lista, en cambio, los botones son `Aceptar`, `Ajustar`, `Descartar`, `Refinar` (o
`Refinador`) y `Terminar` (ver [Refinar](#refinar)). En ese estado la barra de tabs
oculta el `+`, y `⌘T` avisa `Lanza la tarea para abrir terminales`. Una tarea
lanzada sin tabs muestra
`Iniciar agente` (`a`, abre la terminal principal con el agente por defecto y
sin prompt; `l` no hace nada ahí), `Nueva terminal` (`⌘T`, con el atajo
configurado), `Ver cambios` (`v`), `Aprobar y mergear` (`M`, si tiene un PR
abierto) y `Terminar` (`c`), o `Relanzar` (`l`) si falta la carpeta del worktree.
En tareas abiertas con worktree, la ficha muestra también su ruta (con `~`); si
la tarea tiene tabs abiertas, no ofrece `Iniciar agente` y `l`/`a` no hacen nada
(`v`, `c` y `o` siguen funcionando, y `Esc` vuelve a la terminal). Si la tarea
tiene un enlace, su ficha incluye el botón `Abrir enlace`. En tareas con
carpeta, la ficha también muestra los botones de verificación: `Verificar` (o
`Verificar otra vez`) con `t`, `Omitir verificación` con `s`, `Ver registro`
con `g` y `Configurar verificación` (ver [Verificación por
proyecto](#verificación-por-proyecto)), y los de revisión: `Revisar` (o
`Revisar otra vez`) con `r`, `Cancelar revisión`, `Omitir revisor` y
`Usar revisor` con `u` (ver
[Revisión por otro agente](#revisión-por-otro-agente)). Con un PR, la ficha
muestra también cada check de su CI y, si alguno falló, `Enviar el fallo del CI`
(`i`; ver [CI del PR](#ci-del-pr)).
En la ficha de una tarea lanzada, `r` pide la revisión (en una pendiente
refina, y en la lista refina o crea el PR) y `t` verifica (en la lista filtra
por tipo). Si el texto de la ficha no cabe, se desplaza con `↑`/`↓` o `k`/`j`,
`RePág`/`AvPág` o la rueda del mouse.

### Todas las tareas

La fila `Todas las tareas` encima de `PROYECTOS` (con el número de tareas
abiertas) y `⌘⇧L` (`dashboard` en `[keys]`) abren la vista global con las
tareas de todos los proyectos agrupadas por proyecto y un resumen arriba (que
cuenta también `para revisar`, `con verificación fallida`, `PR con problemas` y
`mergeadas`: p. ej.
`1 necesita input · 1 PR con problemas · 2 listas · 3 trabajando`; una
verificación o revisión en curso cuenta como `trabajando`). Dentro de
cada proyecto, la sección «Pendientes» aparece solo si el proyecto también tiene
tareas en curso. Pulsando `⌘⇧L` otra vez vuelves al proyecto.

Las teclas de la lista actúan sobre la tarea seleccionada, sea del proyecto que
sea (`n` abre el modal empezando en ese proyecto; `p` va a sus terminales),
y hacer clic en el nombre de un proyecto abre su lista. Lanzar una tarea desde
aquí no cambia de vista: avisa `Tarea lista: …`. La vista global no se guarda
en disco.

### Historial

`h` o el botón `Terminadas (N)` alternan entre tareas abiertas y terminadas,
ordenadas de la más reciente a la más antigua, con la etiqueta `terminada` o
`descartada` y la antigüedad desde que acabó (las cerradas por versiones
anteriores salen como `terminada`). El historial no tiene secciones.

`↩` abre su ficha (tipo, título, rama, descripción, `Abrir PR` si tiene y `Abrir
enlace` si tiene enlace; `← Tareas` vuelve al historial), `o` abre el PR en el
navegador y `⌫` o `d` dos veces la borra del historial sin borrar la rama. `e`,
`l`, `r`, `v`, `c`, `x`, `⌥↑` y `⌥↓` avisan `La tarea ya está terminada`. No se
guarda en disco en qué modo estaba la lista.

### Nueva tarea

`⌘⇧N` (`new_task` en `[keys]`, o **Archivo → Nueva tarea** en el menú) abre el
modal desde cualquier lugar de la app: una terminal, una lista, la vista global
o el historial; en una lista de tareas también lo abre `n`. Sin proyectos
abiertos avisa `Abre un proyecto para crear tareas`.

- **Proyecto**: aparece en el encabezado cuando hay dos o más proyectos
  abiertos (tanto con `⌘⇧N` como con `n`; al editar una tarea, no). Empieza en
  el proyecto activo (en la vista global, en el de la tarea seleccionada). Se
  cambia con `‹` y `›`, con un clic en el nombre o, con el foco en él, con
  `←`/`→`, `Espacio` y `↩`.
- **Tipo**: en el encabezado del modal, a la derecha del proyecto. Empieza en
  `idea`; se cambia con `‹` y `›`, con un clic en el nombre o, con el foco en
  él, con `←`/`→`, `Espacio` y `↩`. Son `idea`, `feature` y `fix`.
- **Título**: una línea, hasta 200 caracteres. Sin título no crea nada y avisa.
- **Descripción**: varias líneas, hasta 20 000 caracteres. `⇧↩` salta de línea.
- **Crear worktree**: empieza según `[tasks] worktree` (encendido por defecto;
  editable también en `⌘,`). Apagado, la tarea trabaja en la carpeta del
  proyecto sin crear worktree ni rama; la elección se guarda en la tarea y solo
  se puede cambiar mientras esté pendiente.
- **Perfil**: aparece cuando hay más de un
  [perfil de agente](#perfiles-de-agentes). Empieza en el de `[roles] task`; las
  flechas `‹` y `›` (o `←`/`→`, `Espacio` y `↩` con foco) lo cambian. Si eliges
  otro, la tarea lo guarda y lo usa al lanzar, relanzar, abrir otro agente y
  reanudar, y la ficha lo muestra.
- **Lanzar ahora**: apagado por defecto. Encendido, la tarea se lanza al crearla.

`Tab` y `⇧Tab` cambian de campo (Proyecto, Tipo, título, descripción, Crear
worktree, Perfil, Lanzar ahora, Crear y Cancelar). El foco empieza en el título,
así que `⇧Tab` pasa al tipo. En los interruptores, `Espacio` o `↩` los
alternan; en el título o la descripción, `↩` crea la tarea; en Crear o
Cancelar, `↩` o `Espacio` activan el botón. `⌘↩` crea desde cualquier campo y
`Esc` cancela.

Al crear, sigues donde estabas sin cambiar de vista ni de proyecto. Si la tarea
nueva está a la vista en la lista, queda seleccionada; si no, avisa
`Tarea creada en <proyecto>: <título>`. Una tarea sin lanzar queda pendiente:
no crea worktree ni procesos.

Con `e` en la lista de tareas o en la ficha (o con el botón `Editar` en la
ficha de una pendiente, que tiene su hint `f`), se abre el mismo modal con los
datos de la tarea bajo el título «Editar tarea» y el botón «Guardar». Permite
cambiar el título, la descripción, el tipo (las tareas de versiones anteriores
pueden quedar en «Sin tipo»), «Crear worktree» y el perfil (si no se toca el
perfil, la tarea conserva el que tenía); «Lanzar ahora» empieza apagado y,
encendido, guarda los cambios y lanza la tarea. Solo se editan tareas
pendientes: en una lanzada avisa `Solo se pueden editar tareas pendientes`, en
el historial avisa `La tarea ya está terminada` y, si la tarea se lanzó
mientras se editaba, avisa `La tarea ya no está pendiente` y el modal sigue
abierto con lo escrito.

### Refinar

Un agente puede aclarar una tarea pendiente antes de lanzarla. `r` en la lista
(sobre una pendiente), `r` en su ficha o el botón `Refinar` de la ficha (hint
`f`) abren un refinador en una tab de la tarea. Trabaja en la carpeta del
proyecto, sin worktree, y la tarea sigue pendiente.

El refinador lee el proyecto y, si le falta una decisión, te la pregunta en la
conversación. Cuando la tiene clara, entrega una propuesta. La propuesta no
cambia la descripción: la tarea pasa a `propuesta lista` y la ficha la muestra
encima de la descripción actual, bajo «Propuesta del refinador» y «Descripción
actual». Desde ahí decides:

| Tecla | Botón | Acción |
|---|---|---|
| `↩` | `Aceptar` | Usa la propuesta como descripción |
| `e` | `Ajustar` | Abre el modal con la propuesta para cambiarla antes de usarla |
| `⌫` o `d`, dos veces | `Descartar` | Descarta la propuesta |

Al aceptar o ajustar, la descripción pasa a ser qué hacer, «Cómo:» y «Criterios
de aceptación:», con casillas `- [ ]` que no bloquean nada. El texto de antes del
primer refinado se guarda como «Texto original» en la ficha; sin propuesta
pendiente, el botón `Texto original` (dos clics) lo recupera.

Estados de una pendiente en la lista:

| Etiqueta | Cuándo |
|---|---|
| `pendiente` | No hay refinador abierto |
| `refinando` | El refinador trabaja |
| `necesita input` | El refinador pregunta o terminó su turno |
| `refinador en espera` | El refinador está inactivo |
| `propuesta lista` | Hay una propuesta por revisar; tiene prioridad sobre las demás |

Reglas:

- Con una propuesta sin revisar, la tarea no se lanza y avisa
  `Revisa la propuesta antes de lanzar`.
- Una propuesta nueva reemplaza a la anterior. En total, tiene como máximo
  20 000 caracteres.
- Hay un refinador por tarea. Con su tab abierta, `r` y el botón `Refinador` te
  llevan a ella, aunque el agente ya haya terminado. Para empezar otro, cierra esa
  tab (`⌘W` o la `×` de la pestaña).
- Las notas del visor de cambios nunca van al refinador.
- Al borrar una tarea pendiente se cierra también la tab de su refinador.
- Al lanzar, el agente de la tarea empieza una conversación nueva con la
  descripción aceptada. La conversación del refinador queda en
  [Conversaciones](#conversaciones): al retomarla, o al reabrir la app con
  «Reanudar chats al abrir» activo, sigue en solo lectura.

Solo se ofrece como refinador un agente con un modo de solo lectura comprobado:
hoy, Claude Code (ver [Agentes para las tareas](#agentes-para-las-tareas)). Arranca
en modo plan, sin sus herramientas de edición, sin servidores MCP y dentro de su
sandbox, con la carpeta del proyecto y su `.git` en solo lectura. Si el sandbox no
puede arrancar, Claude Code no arranca. Los comandos que no son de lectura piden
permiso, salvo `hw task propose`, que es la forma de entregar la propuesta.

Límite conocido: los comandos que la configuración de Claude Code excluye del
sandbox (`sandbox.excludedCommands`) y permite sin preguntar corren fuera de él y
podrían escribir, igual que sus hooks. El sandbox deja una carpeta vacía
`.claude/.cc-writes` en el proyecto, que Git no ve.

El perfil del refinador se elige en `⌘,` → **Agentes** → «Perfil del refinador»
(aparece si hay más de un perfil que pueda refinar), o con `[roles] refiner` en
`config.toml`. Si está vacío, usa el de las tareas si puede; si no, el
predeterminado; si no, el primero que pueda. Usa el agente, el modelo y el
esfuerzo del perfil, pero no sus argumentos extra ni los alias o funciones de tu
shell para `claude`, que podrían quitarle el modo de solo lectura. Si ningún
perfil puede refinar, avisa `Ningún perfil usa un agente que pueda refinar (sirven: Claude)`.

### Lanzar

`l` en la lista, o en la pantalla de una tarea pendiente:

1. Si la base tiene la forma `remoto/rama` (por defecto `origin/main`), hace
   `git fetch` de esa rama usando ese remoto. Sin red avisa `Sin conexión: se usa la última copia
   de la rama base` y sigue con la copia local.
2. Ejecuta `git worktree add --no-track -b <rama> <ruta> <base>`. La rama es
   `feat/<nombre>` o `fix/<nombre>` si la tarea es feature o fix, y `hw/<nombre>`
   si es idea o no tiene tipo. El nombre es el título en minúsculas con guiones
   (`Arreglar login` → `hw/arreglar-login`; si es feature, `feat/arreglar-login`);
   si la rama ya existe (también si solo está en el remoto) o la carpeta está
   ocupada, agrega `-2`, `-3`… La ruta es `<worktrees_dir>/<proyecto>/<carpeta>`,
   donde la carpeta es el nombre con guiones: `feat/menu` va en `feat-menu`, y
   `hw/menu`, en `menu`. Si el repositorio tiene una rama `feat` o `fix` a secas,
   Git no permite esos prefijos y se usa `hw/<nombre>`.
3. Abre la terminal principal con el agente. El prompt es el título, una línea en
   blanco y la descripción, escapados para el shell. Si estabas en la lista de ese
   proyecto o ya en esa tarea, la vista pasa a la tarea; si no, aparece
   `Tarea lista: <título>`.

Si la tarea no usa worktree, se omiten los pasos 1 y 2: no ejecuta `git` ni crea
rama, funciona aunque el proyecto no sea un repo y abre el agente directo en la
carpeta del proyecto (con la rama que esté puesta).

Si el [perfil](#perfiles-de-agentes) de la tarea apunta a un agente que
Heavyweight no sabe lanzar (los que sí están en
[Agentes para las tareas](#agentes-para-las-tareas)), la terminal principal es un shell normal y avisa `Agente no soportado:
<valor>`. En una tarea pendiente, `a` lanza la tarea sin prompt; en una tarea
lanzada sin tabs, `a` abre el agente en la carpeta de la tarea sin prompt.

### Ver los cambios y comentar

Para revisar una tarea se abre con `v` en la lista o en una tarea lanzada sin
terminales, con el botón `Cambios` en la barra de la tarea (a la izquierda de
`Terminar`), con `⌘⇧V` (`review_task` en `[keys]`) o en **Archivo → Ver
cambios de la tarea**; si no estás en ninguna tarea ni hay una elegida en la
lista, `⌘⇧V` abre los cambios del proyecto. Para abrir los cambios sin
commitear de la carpeta principal de un proyecto, usa `⌘⌥V` (`review_project`
en `[keys]`), **Archivo → Ver cambios del proyecto** o un clic en la línea de
Git del proyecto en la barra lateral (también con los hints de `f`). Se cierra
con `Esc`, `q`, `⌘W`, `⌘←`, `⌘⇧V`, `⌘⌥V` (si muestra el proyecto) o el botón
`Cerrar` y vuelve a donde estabas.

En una tarea con worktree, compara la carpeta de trabajo con el punto donde la
rama se separó de su base (sus commits ya se ven siempre, además de cambios
sin commitear y archivos nuevos). En un proyecto o en una tarea que trabaja en
su carpeta, compara contra `HEAD`; con `b` suma los commits sin subir (compara
con el punto donde la rama se separó de su rama remota o, sin ella, de
`[tasks] base`) y otra vez `b` los quita. Sin tarea no se comenta, no se envía
ni se mergea: `c`, `d`, `s` y `M` lo avisan.

A la izquierda muestra los archivos con su estado (`A` nuevo, `M` modificado,
`D` borrado, `R` renombrado, `C` copiado, `T` cambio de tipo, `U` en
conflicto, `N` sin seguimiento de git) y cantidades; a la derecha muestra el
diff con números de línea y ajusta las líneas largas al ancho. El encabezado
de cada fragmento dice la función donde está el cambio, con las reglas de git
para cada lenguaje y una propia para JavaScript y TypeScript: la app escribe
esas reglas en `diff-attributes`, en `~/.config/heavyweight`, y las pasa solo
al comando que lee el diff sin tocar tu configuración de git
(`~/.config/git/attributes` y `.gitattributes` tienen prioridad). En una línea
modificada se resalta solo la parte que cambió (calculado al dibujar para las
filas visibles; si las dos líneas no se parecen o alguna pasa de 2000 bytes, no
se resalta). Se actualiza al abrirlo, al volver a la ventana, con `r` y cuando
termina un agente de la tarea o que trabaja en esa carpeta (sin timers). Las
marcas de visto (`m`) se guardan aparte para cada proyecto y cada tarea mientras
la app está abierta y vuelven a quedar sin ver si el archivo cambia después.

| Tecla | Acción |
|---|---|
| `↑`/`↓` o `k`/`j` | Mover la línea actual |
| `n`/`p` | Cambio siguiente o anterior (pasa de archivo) |
| `←`/`→` | Archivo anterior o siguiente |
| `m` | Marcar el archivo como visto y pasar al siguiente sin ver |
| `e` | Abrir el archivo en el editor, en la línea actual (y botón `Editor`; en una línea borrada, en la más cercana que sigue existiendo) |
| `Espacio`/`⇧Espacio`, `AvPág`/`RePág` | Página siguiente o anterior |
| `g`/`G`, `Inicio`/`Fin` | Ir al inicio o al final |
| `b` | Sumar o quitar commits sin subir (proyecto o tarea sin worktree) |
| `↩` o `c` | Comentar la línea actual (`↩` o `⌘↩` guarda, `⇧↩` agrega línea, `Esc` cancela) |
| `⌫` o `d` | Borrar el comentario pendiente de la línea o fuera del diff (pide repetir) |
| `s` | Enviar los comentarios pendientes al agente |
| `M` | Aprobar y mergear el PR (pide repetir) |
| `r` | Actualizar los cambios |
| `Esc` o `q` | Cerrar el visor (también `⌘W`, `⌘←`, `⌘⇧V` y `⌘⌥V`) |

Los comentarios se guardan con la tarea en `tasks.json`. Con `s` o el botón
`Enviar N comentarios` (o `Enviar 1 comentario`) se mandan todos los
pendientes juntos al agente de la tarea: si está en reposo (confirmado por los
hooks) salen de inmediato; si trabaja o espera una respuesta, quedan en cola
hasta que termine su turno; si su estado no está confirmado por los hooks (por
ejemplo, un Claude recién abierto), pide pulsar `s` otra vez; y sin agente
activo no se escribe nada. Si el agente se cierra sin recibirlos, vuelven a
pendientes. Los comentarios enviados se ven atenuados y desaparecen cuando esa
línea cambia.

Los del revisor llevan su etiqueta (`Revisor · importante` o `Revisor · menor`,
con `· la línea cambió` si esa línea cambió), se envían con `s` y se borran
como los tuyos. Si la línea de un comentario pendiente (tuyo o del revisor) ya
no está en el diff, aparece arriba del archivo (como
`Comentario en la línea N · ya no está en el diff`,
`Revisor · importante · línea N` o `Revisor · menor · línea N`) y también se
puede borrar con `⌫` o `d` dos veces cuando la línea actual no tiene ningún
comentario pendiente. Al enviarse pasan a `Revisor · importante · enviado al
agente` o `Revisor · menor · enviado al agente` y desaparecen si esa línea
cambia.

### Pedir el PR

`r` requiere una tarea activa con worktree (sin worktree avisa `Sin worktree no
hay rama propia: haz el push y el PR desde su terminal`). Heavyweight no
commitea: los commits los hace el agente. Si quedan cambios sin commitear, avisa
`Hay cambios sin commitear: pide al agente que los commitee`; si la rama no
tiene commits nuevos respecto de la base, avisa y no hace nada más. Si todo
está bien:

1. `git push -u <remoto> <rama>`.
2. Si el remoto es de GitHub, `gh pr create` con el título y la descripción (o
   `Tarea creada con Heavyweight.`). Avisa `PR #N creado` y la tarea pasa a «con
   PR». Si ya existía un PR para la rama, usa ese. Si `gh` no está o falla, abre la
   página de comparación de GitHub.
3. Si el remoto no es de GitHub, solo queda la rama subida: `Rama <rama> subida;
   crea el PR en tu servidor`.

`o` abre el PR en el navegador; si la tarea no tiene PR, avisa.

### Aprobar y mergear

`M` dos veces (en 3 s) en la lista o en el visor de cambios, o el botón
`Aprobar y mergear` (dos clics; en el visor y en la ficha de la tarea cuando
tiene un PR abierto):

1. Comprueba que la tarea tenga worktree activo, no tenga otra operación en curso
   ni el agente esté trabajando o esperando input, que no haya cambios sin
   commitear, que el commit local coincida con el del PR y que el PR esté abierto
   sin conflictos, cambios pedidos ni checks fallidos o en curso. Si hay
   comentarios sin enviar en el visor, lo avisa en la confirmación.
2. Si el PR estaba en borrador lo marca listo (`gh pr ready`), ejecuta
   `gh pr merge --squash --match-head-commit <commit>`, confirma que quedó
   mergeado y termina la tarea (quitando el worktree y la rama local). Si
   GitHub lo deja en cola, avisa y la tarea sigue abierta.

### Cuando el agente termina

Al lanzar o relanzar una tarea, Heavyweight le pasa instrucciones al agente para
que, al terminar y verificar su trabajo, haga lo de abajo. Claude Code las recibe
con `--append-system-prompt`, también al reanudar (si ya usas esa opción en los
argumentos del perfil, gana la tuya). Antigravity CLI no tiene una opción para
eso: van al inicio del prompt, así que no las recibe si lanzas sin prompt.

1. Commitee todo sin dejar cambios sueltos.
2. Si la tarea tiene rama propia, ejecute `hw task pr` para subir la rama y
   abrir el PR en borrador con el título y el cuerpo que redacte (si la tarea ya
   tiene PR, solo sube los commits nuevos). Si el PR no se puede abrir, igual
   marca la tarea `para revisar` y el motivo va en el resumen; no se abre el
   navegador.
3. Ejecute `hw task done --summary "…"`, que corre las verificaciones aprobadas
   del proyecto (ver [Verificación por proyecto](#verificación-por-proyecto)),
   marca la tarea como `para revisar` cuando pasa (o al agotar los intentos;
   justo después de `necesita input` en la lista, y contada en «Todas las
   tareas») y guarda un resumen de hasta 2000 caracteres visible al pie de la
   columna de archivos del visor y en la ficha de la tarea (también en el
   historial). Si elegiste un revisor (ver
   [Revisión por otro agente](#revisión-por-otro-agente)), el comando responde
   enseguida que la verificación pasó y que otro agente revisa el cambio, para
   que el agente termine su turno. La tarea queda `en revisión` y pasa a
   `para revisar` cuando esa revisión acaba.

Si la tarea es feature o fix, las instrucciones también le piden el tipo de
commit (`feat` o `fix`) en los commits y en el título del PR, salvo que el
proyecto pida otro formato. Con idea o sin tipo no se le dice nada sobre el
formato.

La marca `para revisar` se quita sola cuando el agente de la tab principal
vuelve a trabajar por un mensaje nuevo (incluidos los comentarios enviados desde
el visor) o al terminar la tarea; responder un permiso en el mismo turno no la
quita. El resumen se conserva siempre.

Heavyweight preautoriza los comandos `hw task pr`, `done`, `list`, `show` y
`wait` solo en los agentes que lanza o reanuda dentro de una tarea, sin tocar los
ajustes de ninguno; `hw task new` sigue pidiendo permiso porque delega trabajo en
otros agentes. Si prefieres que también pida
permiso para esos comandos, pon `[tasks] allow_task_commands = false`. Aprobar
el PR, quitar el borrador y mergear siguen siendo acciones tuyas (desde la app
con `M` o en GitHub).

### Conversaciones

La ficha de la tarea (`⌘I`) lista las conversaciones que tuvieron sus agentes,
de la más reciente a la más antigua, con el agente, el perfil y cuánto hace que
se usaron. Siguen ahí aunque cierres la tab o el agente termine.

Un clic retoma la conversación en una tab nueva de la tarea, en su misma carpeta
y con el perfil con que se usó. Si ya está abierta (`abierta`), te lleva a su
tab. Se ven las 5 más recientes y se guardan hasta 50 por tarea; en una tarea
terminada quedan solo como registro.

Las del refinador (ver [Refinar](#refinar)) llevan `· refinador` al final (por
ejemplo, `Claude · refi · refinador`) y se retoman en solo lectura, en la tab
del refinador de la tarea. Si ya hay una abierta, te lleva a ella: avisa
`Ya hay un refinador abierto`.

Hacen falta los hooks del agente, que son los que dicen qué conversación tiene
abierta (`hw integration install claude|agy`). `Iniciar agente` sigue empezando
una conversación nueva.

### Delegar en otros agentes

Un agente puede crear y seguir tareas desde su terminal en el proyecto de su
pane (`--pane` es opcional dentro de Heavyweight):

- `hw task new --title T [--type idea|feature|fix] [--description D | --description-file F] [--launch] [--worktree | --no-worktree] [--link URL] [--profile NOMBRE]`:
  crea la tarea; con `--launch`, arranca de inmediato su agente usando la
  descripción como prompt aunque nadie esté mirando esa tarea. `--link` guarda
  un enlace `http://` o `https://` a un ticket externo (sin sincronizar estados)
  y `--profile` elige el [perfil de agente](#perfiles-de-agentes) (si no existe,
  falla sin crear nada y lista los que hay). `--type` elige el tipo; sin la
  opción, es `idea`.
- `hw task list [--all]`, `hw task show ID` y `hw task wait ID [--timeout SEG]`:
  `wait` espera sin polling hasta que la tarea queda para revisar, necesita
  input, pasa a reposo tras haber trabajado (salvo que siga verificándose, en
  revisión o con un fallo pendiente que pueda entregarse en su terminal; si el
  agente no reporta su estado con hooks, ese fallo no frena la espera y devuelve
  el estado real, p. ej. «en reposo») o termina (código `3` si vence el plazo,
  24 h por defecto). Todos aceptan `--json`. `list` y `show` muestran el tipo;
  en `--json` es el campo `kind`.

Las tareas creadas por un agente aparecen en la lista como las demás y nunca
cambian tu vista actual. Por defecto no hay límite para las tareas que lanzan;
si quieres acotar cuántas pueden estar abiertas a la vez, fija
`[tasks] max_agent_tasks` (o «Limitar tareas lanzadas por agentes» en `⌘,`;
`0` impide lanzar): al superarlo, `--launch` falla sin crear nada. Aprobar,
mergear, descartar y borrar siguen siendo solo de la persona (no tienen comando
en `hw task`).

Ejemplo de orquestación (crear dos tareas, esperarlas y leer el resumen):

```sh
id1=$(hw task new --title "Validar tokens" --description "Revisar caducidad y tests" --launch --json | python3 -c 'import json,sys; print(json.load(sys.stdin)["id"])')
id2=$(hw task new --title "Cubrir casos borde" --description "Probar entradas vacías" --launch --json | python3 -c 'import json,sys; print(json.load(sys.stdin)["id"])')
hw task wait "$id1"          # devuelve estado y Resumen cuando termina o pide input
hw task wait "$id2" --json   # o en JSON para leer state y summary
```

Si quieres evitar confirmaciones de permisos en Claude Code para todo `hw task`,
puedes habilitar `Bash(hw task:*)` (en lugar de limitarte a `Bash(hw task pr:*)`
y `Bash(hw task done:*)`). Conviene decidirlo a conciencia porque autoriza al
agente a crear y lanzar otros agentes por su cuenta.

### Terminar y descartar

- `c` termina cualquier tarea abierta (pendiente, activa o con PR; el PR no es
  obligatorio). Con worktree ejecuta `git worktree remove` y conserva la rama
  local salvo que el PR figure como mergeado; si hay cambios sin commitear, no
  lo quita y avisa (`El worktree tiene cambios sin commitear: haz commit antes de
  terminar, o descarta la tarea con x`). Sin worktree solo cierra sus terminales
  y nunca toca archivos. Al acabar avisa `Tarea terminada: <título>`.
- También puedes terminar la tarea abierta desde dentro con el botón `Terminar`
  (en la barra de tabs junto al título cuando tiene terminales —con el botón
  `Cambios` a su izquierda—, o en su pantalla sin terminales; el primer clic
  cambia el texto a `¿Terminar?` durante 3 segundos para confirmar), desde el
  menú **Archivo** o con la acción `finish_task` de `[keys]` (sin atajo por
  defecto).
- `x` descarta la tarea: cierra sus terminales y, si tiene worktree, lo quita
  aunque tenga cambios (`git worktree remove --force`); sin worktree tampoco toca
  archivos.
- Si el agente de la terminal principal está trabajando o necesita input, el
  primer `c` o `x` antepone `El agente está trabajando:` o
  `El agente necesita input:` al aviso de confirmación.
- Si borraste a mano la carpeta del worktree, al abrir la lista la fila queda
  marcada como `falta el worktree` (puedes relanzarla con `l`), y `c` ejecuta
  `git worktree prune` y termina la tarea igual.
- Si al terminar (`c` o `Terminar`) el PR figura como mergeado (desde la app o
  desde la web), Heavyweight quita el worktree y borra la rama local de forma
  segura con `git update-ref -d refs/heads/<rama> <commit del PR>`: si la rama
  tiene algo más que no está en el PR, `git` se niega y la rama se conserva. La
  rama remota no se toca. En los demás casos (sin PR mergeado o al descartar con
  `x`) la rama local se conserva; tras un squash merge sin estado de PR,
  bórrala a mano con `git branch -D <rama>`.

### Verificación por proyecto

Heavyweight inspecciona la carpeta de cada proyecto abierto (sin ejecutar nada)
para detectar comandos de tests, linter, formateador y archivos de CI en Rust,
Node, Go, Python y `Makefile`. Cuando un proyecto aún no tiene decisión
guardada y se detectan comandos, la cabecera de su lista de tareas muestra el
botón `N comandos detectados · Revisar` (o `1 comando detectado · Revisar`), que
abre `⌘,` en la sección **Proyectos**.

Nada corre hasta que lo apruebes una vez por proyecto con **Aprobar**. Los
comandos aprobados correrán con tu usuario y sin sandbox (igual que en tu
terminal), dentro de la carpeta de la tarea con `sh`.

Cuando un agente entrega con `hw task done`, corren todos los comandos aprobados
en orden (una tarea a la vez por defecto; las demás esperan en cola,
configurable con `[tasks] verify_parallel`). Si pasan, la tarea queda
`para revisar`; si alguno falla o supera su tiempo máximo, el agente recibe el
final de su salida y la ruta del registro en `~/.config/heavyweight/verify/<id>/`
para corregirlo y repetir la entrega. Si un comando falla y además deja archivos
nuevos sin commit, cuenta como fallo igual; si mientras tanto cambió un archivo
versionado, el resultado no sirve y no gasta un intento. Al tercer fallo (`[tasks] verify_attempts`,
`3` por defecto), la tarea te llega igual como `para revisar` con la verificación
fallida, y eso no impide mergear. Los intentos vuelven a empezar cuando le
escribes al agente, cuando la verificación pasa o cuando la omites. Si hay
cambios sin commit, la entrega se rechaza sin gastar un intento; si el commit
actual ya pasó con los mismos comandos, no se repite (cambiar solo el tiempo
máximo tampoco obliga a repetirla).

`hw task done` espera hasta 90 s antes de pedir al agente que lo repita para
seguir esperando. Si termina su turno sin esperar el resultado y la verificación
falla (antes del último intento), el fallo se escribe en su terminal cuando quede
en reposo; si tienes un mensaje sin enviar ahí, no se escribe y la app te avisa
(si lo envías, ese fallo se descarta, los intentos vuelven a cero y la próxima
entrega verifica de nuevo). Si el agente no reporta su estado con hooks,
tampoco se escribe; la app avisa una vez y el agente lo recibe al repetir
`hw task done`. Escribirle para pedírselo no descarta ese fallo ni reinicia los
intentos, salvo que haya hecho otro commit. Si el que falla es el último intento, no se escribe en la
terminal; lo recibe si repite `hw task done`. En cualquiera de los dos casos, si
el agente ya hizo otro commit, ese fallo se descarta y la entrega se verifica.
En una tarea sin worktree propio y con cambios sin commitear no hay un commit
exacto que comparar, así que la entrega siguiente también verifica de nuevo.

En la ficha de la tarea (`⌘I`), la sección **Verificación** muestra el resultado
con su commit y cada comando con su tiempo (`✓` o `✗`). Si el código cambió
después (cambios sin commitear u otro commit), la línea añade
`desactualizada: hay cambios posteriores`. Se revisa al abrir la ficha y al
volver a la app, y solo si la tarea ya tiene un resultado; sin commit guardado,
nunca se marca. Sin resultado, la sección dice `Sin verificar` si la tarea está
lista y el proyecto tiene comandos aprobados, `Sin verificar: projects.toml
tiene un error` si el archivo es inválido, o `Sin verificar: el proyecto no
tiene comandos aprobados` si no los tiene.

Los botones de verificación de la ficha dependen del estado:

- `Verificar` (`t`) aparece con comandos aprobados y sin verificación en curso.
  Si ya hay un resultado, dice `Verificar otra vez`.
- `Omitir verificación` (`s`) aparece mientras la verificación se prepara, está
  en cola o corre, y después de un fallo que todavía no agota los intentos.
- `Ver registro` (`g`) aparece si el último resultado tiene pasos. Abre el
  registro del primer paso que falló, o del último si todos pasaron.
- Sin comandos aprobados (y sin error en `projects.toml`), en lugar de
  `Verificar` aparece `Configurar verificación`, que abre **Proyectos** en `⌘,`.

Ninguno aparece mientras la tarea se lanza, se cierra, crea su PR o se mergea,
ni en tareas pendientes, terminadas o sin carpeta.

Lo que pides con `t` solo cambia el resultado que ves. Si falla, no gasta
intentos, no le escribe al agente y la tarea sigue `para revisar`, aunque la
fila y el resumen pasen a `verificación fallida`. Si pasa, reinicia los
intentos y descarta el fallo que estaba pendiente de entregar al agente. Con
worktree propio y cambios sin commitear, avisa y no guarda nada.

`Omitir verificación` detiene la que corre, deja la tarea `para revisar` sin
verificar (la fila dice `para revisar · sin verificar`), vuelve a cero los
intentos, descarta el fallo pendiente de entregar al agente y responde `ok` al
agente que esperaba la entrega.

En `⌘,` → **Proyectos** puedes elegir el proyecto y:

- **Editar, agregar o quitar comandos**: elige un comando en **Comando** para
  cambiar su **Nombre**, **Qué ejecuta** y **Tiempo máximo** (en minutos, de `1`
  a `120`; pasarse cuenta como fallo), selecciona **Nuevo comando…** para
  agregar otro (hasta 20 por proyecto) o pulsa **Quitar** dos veces para
  sacarlo. Antes de aprobar (o tras **Detectar**), los cambios esperan en
  borrador hasta pulsar **Aprobar**; en un proyecto ya decidido, los cambios
  válidos se guardan al momento.
- **No verificar**: guarda el proyecto sin comandos para no verificarlo y
  oculta el aviso de la lista.
- **Volver a detectar**: vuelve a revisar la carpeta y muestra lo detectado sin
  cambiar los comandos aprobados hasta que vuelvas a aprobar.
- **Lo que le falta**: si al proyecto le faltan tests, linter, formateador o CI,
  **Crear tarea** abre la ventana de tarea nueva ya escrita, con lo que falta y
  sus criterios de aceptación. Heavyweight no crea archivos: tú revisas el texto
  y decides si se crea.

Las decisiones se guardan por ruta del proyecto en
`~/.config/heavyweight/projects.toml`, en este equipo y no en el repositorio
(sigue funcionando aunque `config.toml` tenga algún error). Si `projects.toml`
tiene un error, la app muestra un aviso al arrancar, al volver a la ventana si
cambió y al llegar cada tarea (el error completo está en `⌘,` → **Proyectos**),
la ficha muestra `Sin verificar: projects.toml tiene un error` y las entregas
nuevas llegan sin verificar hasta que se corrija.

Para sumar o reemplazar detectores propios, agrega archivos `*.toml` en
`~/.config/heavyweight/recipes/` (se cargan en orden alfabético después de las
recetas incluidas; un `name` repetido reemplaza a la anterior; el formato
completo está en
[Diagnóstico del proyecto](docs/ARCHITECTURE.md#diagnóstico-del-proyecto)):

```toml
name = "Just"
markers = ["justfile"]

[[check]]
kind = "tests"
command = "just test"
```

### Revisión por otro agente

Cuando la verificación pasa, otro agente puede revisar el cambio en segundo
plano antes de que la tarea pase a `para revisar`. Los comentarios que deja se
guardan en la tarea y se ven en el visor de cambios.

- **Cómo se activa**: viene apagado (`Ninguno`). Se elige en `⌘,` → **Agentes**
  → «Perfil del revisor» (cuando hay algún perfil capaz de revisar) o con
  `[roles] reviewer` en `config.toml`. Solo pueden revisar los agentes con
  `[launch.review]` (Claude Code y Antigravity CLI). Conviene elegir otro
  modelo u otro agente: si usa el mismo agente y modelo que programó, no corre
  y lo dice.
- **Cuándo corre**: de forma automática, solo si la verificación pasó con
  comandos aprobados, en tareas con worktree propio. Sin comandos aprobados,
  con la verificación omitida o fallida, no entra sola. Pedirla a mano desde la
  ficha sirve también sin una verificación que pasara (siempre que no haya
  cambios sin commitear) y vuelve a revisar un commit ya revisado.
- **Qué recibe**: el cambio desde la rama base, el título, la descripción y los
  criterios de aceptación si la descripción incluye una lista bajo el título
  «Criterios de aceptación».
- **Dónde trabaja**: en una copia desechable en el commit exacto, sin remoto y
  con los permisos cerrados del agente. Se borra al terminar, al cancelar y al
  cerrar la app.
- **Estado y espera**: `hw task done` responde enseguida que la verificación
  pasó y otro agente está revisando el cambio, y el estado es `en revisión`
  hasta que termina; `hw task wait` espera a que acabe.
- **Vuelta automática**: los comentarios importantes llegan solos a la terminal
  del agente cuando queda en reposo, una vez por entrega; el agente corrige o
  explica por qué no, vuelve a entregar con `hw task done` y la tarea llega
  `para revisar` sin otra revisión automática. Los menores se quedan en el visor
  hasta que tú los envíes o los borres. Si el agente repite `hw task done` con
  comentarios importantes esperando, los recibe como respuesta del comando; si
  ya hizo otro commit, se quedan en el visor y se verifica y revisa lo nuevo.
  Enviarlos tú desde el visor con `s` cuenta como esa vuelta. Si
  tienes un mensaje sin enviar en su terminal, no se escribe nada y la app avisa
  (`El revisor dejó comentarios importantes y el agente no los recibió: hay un
  mensaje sin enviar en su terminal`; si lo borras con `Ctrl+C` o `Ctrl+U`, se
  escriben al instante). Sin un agente abierto que pueda recibirlos, si se
  cierra justo al recibirlos o si no reporta su estado con hooks, la app avisa y
  la tarea llega igual a `para revisar`, con los comentarios pendientes en el
  visor. La vuelta vuelve a empezar cuando le escribes al agente.
- **Cuándo se cancela**: con un commit nuevo entregado, con un mensaje tuyo al
  agente, al omitir la verificación, con `Cancelar revisión` o al cerrar la
  tarea.
- **Si falla, tarda o usa el mismo modelo**: si el revisor falla, pasa de
  15 minutos o coincide con el agente y modelo que programó, la tarea llega
  igual a `para revisar` (la fila dice `para revisar · sin revisión automática`
  cuando la verificación pasó) y el motivo queda guardado.

En la ficha de la tarea (`⌘I`), las secciones **Revisión** y **Criterios de
aceptación** muestran el estado o resultado (en tareas lanzadas, o terminadas
con resultado):

- **Revisión**: mientras corre dice `Revisando · <perfil>` (o `Revisando`); si
  hay comentarios importantes esperando turno dice `1 comentario importante
  espera a que el agente termine su turno` o `N comentarios importantes esperan a
  que el agente termine su turno`. Con resultado, muestra `Sin comentarios` o el
  conteo (`1 importante`, `N importantes`, `1 menor`, `N menores`, o ambos
  separados por coma) junto con ` · <revisor>` y ` · commit <7 caracteres>`, y
  añade ` · desactualizada: hay cambios posteriores` si hubo cambios después. Si
  falló dice `Sin revisión automática: <motivo>` (o `Sin revisión automática`),
  si coincide con quien programó dice `Sin revisión automática: el revisor usa el
  mismo agente y modelo que programó`, si se canceló dice `Revisión cancelada`
  (con ` · commit <7 caracteres>` si lo había), y si la omitiste en la tarea
  agrega `Omitida en esta tarea`.
- **Criterios de aceptación**: aparece cuando termina una revisión válida, no
  hay otra en curso y la descripción tenía criterios bajo «Criterios de
  aceptación». Cada criterio lleva `✓ <criterio>` si se cumplió, `✗ <criterio>`
  (o `✗ <criterio> — <motivo>`) si no se cumplió, y `? <criterio>` (o
  `? <criterio> — <motivo>`) si no se pudo comprobar.

Los botones de revisión de la ficha dependen del estado:

- `Revisar` (`r`) aparece con un perfil de revisor configurado, worktree propio
  y sin revisión en curso ni comentarios importantes esperando. Si ya hay un
  resultado de revisión, dice `Revisar otra vez`. Si falla tras pedirla a mano,
  conserva un resultado válido anterior; si deja comentarios importantes con un
  agente que pueda recibirlos, también se los envía.
- `Cancelar revisión` (`u`) aparece mientras el revisor está en curso o hay
  comentarios importantes esperando a que el agente termine su turno. Detiene la
  revisión (o cancela la entrega pendiente, dejando los comentarios en el visor)
  y, si era automática, deja la tarea `para revisar`.
- `Omitir revisor` (`u`) aparece con un perfil de revisor configurado, worktree
  propio, sin revisión en curso ni comentarios esperando y antes de que la
  tarea esté `para revisar`. Si el revisor estaba omitido en la tarea, en su
  lugar aparece `Usar revisor` (`u`), también cuando la tarea ya está
  `para revisar`.

Ninguno aparece mientras la tarea se lanza, se cierra, crea su PR o se mergea,
ni en tareas pendientes, terminadas o si falta el worktree.

### CI del PR

Cuando una tarea tiene un PR abierto, su ficha (`⌘I`) suma la sección **CI**, con
una línea por check:

- `✓ CI / test`: pasó.
- `✗ CI / test · falló`, `· cancelado` o `· pide una acción tuya`.
- `… CI / test · en curso` y `– CI / test · omitido`.

Los fallidos van primero. Un clic en la línea (o su hint `f`) abre el check en el
navegador. Se ven hasta 20; el resto se cuenta en `y N más en el PR`. Mientras no
aparece ninguno, la sección dice `Esperando los checks del PR`; si el proyecto no
tiene CI, desaparece sola.

Heavyweight se entera sin consultar cada pocos segundos: al crear el PR o subir
commits deja a `gh` esperando en segundo plano y vuelve a leer el estado cuando
termina. Si tu cuenta de GitHub tiene los eventos de `gh` (`gh event listen`, en
vista previa), espera el aviso de GitHub; si no, o si hay un check de un servicio
externo, `gh pr checks --watch` consulta cada 30 s. Para escuchar, `gh` crea en tu
cuenta una suscripción por PR, que se reutiliza y vence sola a las 24 h (se ven
con `gh event subscription list`). La espera se corta al terminar
la tarea o cerrar la app y se retoma al volver a abrirla. La tarea no espera al
CI para llegar a `para revisar`.

Si un check falla, el fallo vuelve solo al agente de la tarea cuando termina su
turno: recibe el nombre de cada check fallido, su enlace y el final del registro
de hasta tres de ellos. Si el fallo viene de su cambio, lo corrige y vuelve a
entregar; si no, no toca nada y lo explica en el resumen. Al recibirlo, la tarea
deja de estar `para revisar`.

- **Intentos**: se cuentan aparte de los de la verificación, con el mismo límite
  (`[tasks] verify_attempts`, `3` por defecto). El último ya no va al agente: la
  app te avisa. Vuelven a empezar cuando el CI pasa o cuando le escribes al
  agente.
- **Solo para ti**: un check cancelado o que pide una acción no le llega al
  agente; la app te avisa.
- **Un commit exacto**: si el agente ya hizo otro commit, ese fallo se descarta.
- **Cuándo no se escribe solo**: con el agente cerrado (no se relanza), si no
  reporta su estado con hooks o si tienes un mensaje sin enviar en su terminal
  (al borrarlo, se escribe). La app avisa en los tres casos.
- **`Enviar el fallo del CI`** (`i`), en la ficha, se lo envía cuando tú quieras,
  también después del último intento. Si el agente está trabajando, espera a que
  termine su turno. Si no reporta su estado, pide repetir la tecla.

El registro se lee con `gh` y solo si el check es de GitHub Actions en el mismo
repositorio del PR; de los demás, el agente recibe el nombre y el enlace.

### Notas

- Cada worktree es una copia del árbol de trabajo (en proyectos Rust, también su
  `target/`): termina las tareas acabadas para liberar disco.
- Cada tarea recuerda sus conversaciones: ver
  [Conversaciones](#conversaciones).
- Las tareas se guardan en `~/.config/heavyweight/tasks.json`. Si ese archivo no se
  puede leer, se renombra a `tasks.json.bad` y la app arranca sin tareas.
- Si la carpeta de un worktree ya no existe, la fila queda marcada como
  `falta el worktree` (se comprueba al abrir la lista y al usar la tarea); `a`, `⌘T`,
  los splits y `v` avisan `La tarea no tiene un worktree activo`, y `l` recrea el
  worktree sobre la rama existente (abre el agente sin prompt si no tenía tabs).
- Al reiniciar se restauran las tareas, su vista, sus tabs y el cwd de cada pane,
  pero no los procesos (como en el resto de la sesión).

## Configuración

`⌘,` abre el modal de configuración (también desde Heavyweight →
"Configuración…"): una tarjeta de hasta 760×520 puntos con una columna de
secciones a la izquierda (**Agentes**, **Tareas**, **Proyectos**, **Editor**, **Apariencia**, **Avisos**,
**Atajos** y **General**, con el botón "Abrir config.toml" al pie) y las opciones de la
sección a la derecha, con scroll si no caben. Se cierra con `Esc`, `⌘,` o un
clic fuera, y se abre en la última sección vista mientras siga abierta la app.

| Sección | Opciones |
|---|---|
| **Agentes** | Perfil de las tareas (`[roles] task`), Perfil del refinador (`[roles] refiner`, si hay más de uno que pueda refinar), Perfil del revisor (`[roles] reviewer`, si hay algún perfil que pueda revisar), el [perfil](#perfiles-de-agentes) que se edita con su nombre, agente, modelo, esfuerzo y argumentos (`[profiles.<nombre>]`), Reanudar chats al abrir (`resume_agents`), Comandos hw task sin permiso (`[tasks] allow_task_commands`), Confirmar al cerrar un agente (`confirm_close_working`) |
| **Tareas** | Worktree en tareas nuevas (`[tasks] worktree`), Carpeta de worktrees (`[tasks] worktrees_dir`), Rama base (`[tasks] base`), Remoto (`[tasks] remote`), Limitar tareas lanzadas por agentes (`[tasks] max_agent_tasks`), Verificaciones a la vez (`[tasks] verify_parallel`), Intentos del agente (`[tasks] verify_attempts`) |
| **Proyectos** | Proyecto, Verificación, Aprobar estos comandos, No verificar este proyecto, Volver a detectar, Comando, Nombre, Qué ejecuta, Tiempo máximo y Quitar comando (se guarda en `projects.toml`; ver [Verificación por proyecto](#verificación-por-proyecto)) |
| **Editor** | Editor (`[editor] program`), Estado, Instalar Neovim e Instalar LazyVim (según lo que falte) |
| **Apariencia** | Fuente de la terminal (`font_family`), Tamaño de la fuente (`font_size`), Interlineado (`line_height`), Tamaño de la interfaz (`ui_font_size`), Ancho de la barra lateral (`sidebar_width`), Fondo de la terminal (`[colors] background`), Texto de la terminal (`[colors] foreground`), Color de acento (`[colors] accent`), Animaciones (`animations`) |
| **Avisos** | Sonido de aviso (`notify_sound`), Rebote en el Dock (`notify_bounce`) |
| **Atajos** | Solo lectura: los mismos grupos de `⌘?` y, al final, «Solo con <agente>» con las traducciones de `[agent_keys]` (de fábrica, Claude). Se cambian en `config.toml`, en `[keys]` y `[agent_keys]` |
| **General** | Shell (`shell`), Carpeta de las tabs nuevas (`new_tab_cwd`), Option como Alt (`option_as_alt`), Líneas de historial (`scrollback`), Copiar al seleccionar (`copy_on_select`), Confirmar al salir (`confirm_quit`), Buscar actualizaciones (`check_updates`) |

Con el teclado, `⌘↑`/`⌘↓` cambian de sección. En las demás secciones, `↑`/`↓` y
`Tab`/`⇧Tab` recorren las opciones y el botón; en **Atajos**, `↑`/`↓` y
`RePág`/`AvPág` desplazan y `↩` abre `config.toml`:

- **Interruptor**: `Espacio` o `↩` activan o desactivan la opción.
- **Número**: llevan botones `−` y `+` (`←`/`→` bajan o suben un paso). `↩`,
  `Espacio`, un clic en el número o escribir una cifra abren la edición (se
  aceptan coma y punto decimal); al editar, `↩` guarda, `Tab` o `↑`/`↓` guardan
  y pasan a otra opción, y `Esc` descarta.
- **Texto**: llevan un campo bajo su etiqueta. `↩`, `Espacio` o un clic abren
  la edición con todo seleccionado, con las mismas teclas para guardar o
  descartar.
- **Lista**: `↩`, `Espacio` o un clic abren la lista; `↑`/`↓` eligen, una letra
  salta a la siguiente opción que empieza así, `↩` guarda y `Esc` cierra sin
  cambiar. `←`/`→` cambian al valor anterior o siguiente sin abrirla. Si el
  valor escrito en el archivo no está en la lista, se agrega al principio
  («Agente por defecto» lista los agentes que Heavyweight conoce, con `claude`
  primero; los que Heavyweight no sabe lanzar en una tarea abren un shell—, y
  «Fuente de la terminal», las fuentes monoespaciadas instaladas).
- **Límite**: un interruptor que al encenderlo muestra un número (empieza en
  `5`, de `0` a `99`) y al apagarlo quita la clave. `Espacio` o `↩` lo alternan;
  cuando está encendido, `←`/`→` y las cifras cambian el número.
- **Color**: llevan una muestra y un campo con el hex; se editan como un
  texto. Acepta 6 cifras hex con o sin `#` y guarda `#rrggbb`; vacío quita la
  clave y vuelve al color del tema. Si no es un hex de 6 cifras, muestra el
  error y no se guarda.

Un valor inválido o fuera de rango muestra el error debajo y no se guarda: la
carpeta debe ser una ruta completa o empezar con `~/`; la rama y el remoto no
pueden quedar vacíos, llevar espacios ni empezar con `-`; y `shell` debe estar
vacío (usa `$SHELL`) o ser la ruta de un programa ejecutable. Cambiar otra
opción conserva el zoom temporal de `⌘+`/`⌘−`, y `shell` y `scrollback` valen
para las terminales que se abran después.

Cada cambio se aplica al momento y escribe `~/.config/heavyweight/config.toml` de
forma atómica conservando el resto del archivo y sus comentarios; el archivo se
crea la primera vez y se recarga al volver a la ventana o con `⌘⇧R`. Si
`config.toml` tiene un error, una franja en el modal lo avisa con el número de
línea (clic para abrir el archivo) y no deja cambiar opciones hasta arreglarlo
(fuera del modal avisa con un toast). Las opciones principales son estas:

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
- `resume_agents = false`: al abrir, reanuda los chats que estaban abiertos en
  cada pane restaurado (por ejemplo `claude --resume <id>`, cuando el pane se
  muestra por primera vez, y al salir del agente deja un shell de login).
  Funciona con los [agentes para las tareas](#agentes-para-las-tareas) y requiere
  sus hooks (`hw integration install claude|agy`); corta cualquier tarea en curso
  (al reanudar se ve la conversación) y no conserva los flags con que se lanzó el
  agente, salvo los del perfil en los panes de una tarea, ni restaura otros
  procesos.
- `animations = true`, `notify_sound = true`, `notify_bounce = true`.
- `check_updates = true`: buscar actualizaciones al abrir y una vez al día.

- `[agent_keys.<agente>]`: atajos que se traducen solo cuando el pane enfocado
  corre ese agente. Por defecto, en Claude, `ctrl+m` → `alt+p` (selector de
  modelo; Claude recibe Ctrl+M como Enter y no permite asignarlo).

- `[tasks]`: worktrees y agente de las tareas (ver [Tareas](#tareas)).
  - `worktree = true`: valor inicial del interruptor «Crear worktree» al crear
    una tarea (también editable desde `⌘,` como «Worktree en tareas nuevas»).
  - `agent = "claude"`: agente del perfil «predeterminado», que usa la terminal
    principal de cada tarea si no eliges otro (ver
    [Perfiles de agentes](#perfiles-de-agentes)). Vale cualquiera de los
    [agentes para las tareas](#agentes-para-las-tareas) o uno propio con tabla
    `[launch]` en su manifest. Con otro valor la terminal es un shell normal y se
    avisa.
  - `agent_args = "--model opus"`: flags del perfil «predeterminado», que se
    agregan tal cual al comando del agente, sin escapar.
  - `worktrees_dir = "~/heavyweight-worktrees"`: carpeta de los worktrees, que
    quedan en `<worktrees_dir>/<proyecto>/<nombre>`. `~` se expande.
  - `base = "origin/main"`: rama base del worktree; si tiene la forma
    `remoto/rama`, el `git fetch` previo usa su remoto.
  - `remote = "origin"`: remoto para el `git push` del PR y para detectar si es GitHub.
  - `max_agent_tasks` (sin límite si falta en `config.toml`): máximo de tareas
    abiertas a la vez lanzadas por agentes con `hw task new --launch`
    (incluidas las que se están preparando); `0` impide lanzar. Un valor ya
    escrito en `config.toml` se respeta; también editable desde `⌘,` como
    «Limitar tareas lanzadas por agentes» (al encenderlo empieza en `5`, de
    `0` a `99`, y al apagarlo quita la clave).
  - `allow_task_commands = true`: preautoriza `hw task pr`, `done`, `list`, `show` y `wait` al lanzar, relanzar o
    reanudar una tarea (`hw task new` sigue pidiendo permiso; también editable
    desde `⌘,` como «Comandos hw task sin permiso»).
  - `verify_parallel = 1`: verificaciones que corren a la vez, de `1` a `8`;
    las demás esperan su turno (también editable desde `⌘,` como
    «Verificaciones a la vez»).
  - `verify_attempts = 3`: cuántas veces se devuelve un fallo al agente antes
    de avisarte, de `1` a `10`. Los de la verificación y los del CI se cuentan
    por separado (también editable desde `⌘,` como «Intentos del agente»).

- `[editor]`: editor que abre los archivos (`⌘O` y `e` en el visor de cambios):

  ```toml
  # Editor que abre los archivos (⌘O, el árbol, la búsqueda y «e» en el visor).
  [editor]
  program = "neovim"         # "neovim" (dentro de Heavyweight), "intellij" o "zed"
  ```

### Perfiles de agentes

Un perfil es un nombre con un agente, su modelo, su esfuerzo y argumentos
extra. Se crean, cambian y borran en `⌘,` → **Agentes**, y las tareas se lanzan
con el de `[roles] task`:

```toml
[profiles.rapido]
agent = "claude"
model = "haiku"
effort = "low"
args = ""

[roles]
task = "rapido"
```

- Sin `[roles] task`, o si nombra un perfil que no existe, se usa
  «predeterminado», que sale de `[tasks] agent` y `[tasks] agent_args`: un
  `config.toml` anterior sigue lanzando el mismo comando. Definir
  `[profiles.predeterminado]` lo reemplaza.
- `[roles] refiner` es el perfil que refina las tareas pendientes (ver
  [Refinar](#refinar)). Si está vacío o no puede refinar, se usa el de
  `[roles] task` si puede, y si no, el predeterminado o el primero que pueda.
- `[roles] reviewer` es el perfil que revisa cada tarea cuando pasa la
  verificación (ver [Revisión por otro agente](#revisión-por-otro-agente)).
  Viene apagado hasta elegir un perfil, y no corre si usa el mismo agente y
  modelo que la tarea.
- Una tarea puede usar otro perfil: se elige en el modal (al crearla o al
  editarla mientras esté pendiente) o con `hw task new --profile NOMBRE`. Si lo
  renombras o lo borras en `⌘,`, la tarea
  se actualiza; si lo borras del archivo, avisa y usa el de `[roles] task`.
- `model` y `effort` se escriben como los nombra cada agente y se pasan con la
  opción que indica su manifest (en Claude Code, `--model` y `--effort`). Vacíos
  no agregan nada y el agente usa los suyos. `args` se agrega tal cual, después.
- Al reanudar un pane de una tarea se repiten el modelo, el esfuerzo y los
  argumentos de su perfil, si el agente es el mismo.
- El nombre admite hasta 32 caracteres; con espacios o acentos va entre
  comillas: `[profiles."Revisión rápida"]`.

### Agentes para las tareas

| Agente | En el perfil | Qué necesita | Al usarlo |
|---|---|---|---|
| Claude Code | `claude` | `hw integration install claude` | Los comandos `hw task` van preautorizados con `--allowedTools` |
| Antigravity CLI | `antigravity` | `hw integration install agy` | Los comandos `hw task` van preautorizados. Al reanudar no repite las instrucciones, que ya están en la conversación. Pregunta si confías en cada carpeta nueva, también en cada worktree |
| Codex | `codex` | Una versión reciente (probado con 0.178; la 0.44 ignora las instrucciones y los hooks) | La primera vez pide revisar los hooks de Heavyweight («Hooks need review») y confiar en la carpeta. Pide permiso para los comandos `hw task`, porque su sandbox los bloquea |
| OpenCode | `opencode` | Nada más (probado con 1.19.6) | Un plugin de Heavyweight, solo en esa sesión, le da las instrucciones y avisa su estado. No tiene opción de esfuerzo y los permisos son los de tu configuración |
| Pi | `pi` | Iniciar sesión con `/login` (probado con 1.10.0) | **No pide permiso** antes de ejecutar comandos ni de editar archivos: la configuración lo avisa al elegirlo |

Solo Claude Code puede refinar una tarea pendiente: es el único con un modo de solo
lectura comprobado (ver [Refinar](#refinar)).

Claude Code y Antigravity CLI pueden revisar el cambio de una tarea cuando pasa
la verificación (ver [Revisión por otro agente](#revisión-por-otro-agente)).

Heavyweight no cambia los ajustes de ninguno al lanzarlo. La opción de permisos
de Antigravity (`--settings`) reemplaza los tuyos en esa sesión, así que
Heavyweight copia los de `~/.gemini/antigravity-cli/settings.json` (también
`deny` y `ask`), suma los de `hw task` y los guarda en
`~/.config/heavyweight/integrations/antigravity-permisos.json`. Si no puede
leerlos, no pasa nada y Antigravity pregunta.

Las combinaciones con ⌘ que no son atajos de Heavyweight llegan al programa si éste
activó el protocolo de teclado kitty (Claude Code lo hace); así funcionan los
bindings con ⌘ de `~/.claude/keybindings.json`. Como `⌘P`, `⌘O`, `⌘⇧O`,
`⌘⇧F`, `⌘←` y `⌘→` son atajos de Heavyweight (`palette`, `open_file`,
`file_tree`, `search_code`, `go_back` y `go_forward`), ya no llegan al programa;
para devolverlas pon `"cmd+p" = "none"`, `"cmd+o" = "none"`,
`"cmd+shift+o" = "none"`, `"cmd+shift+f" = "none"`, `"cmd+left" = "none"` y
`"cmd+right" = "none"` en `[keys]`.

Los manifests propios de agentes van en `~/.config/heavyweight/agents/<agente>.toml`
y tienen prioridad sobre los incluidos; si editas o agregas uno, hace falta
reiniciar Heavyweight. Un manifest propio con tabla `[launch]` permite usar en
`[tasks] agent` un agente que Heavyweight no incluye (si comparte `name` con un
manifest incluido y omite `[launch]`, hereda el `[launch]` del incluido):

```toml
name = "mi-agente"
process = ["mi-agente"]

[launch]
command = "mi-agente"
prompt = ["{prompt}"]
resume = ["--resume", "{session}"]
```

En `[launch]`, `command` y `prompt` son obligatorios; el resto es opcional:

- `args`: argumentos que van siempre. `{hw}` es la ruta de Heavyweight, para
  definir hooks que llamen a `hw hook`.
- `allow`: argumentos que autorizan `hw task pr`, `done`, `list`, `show` y
  `wait`.
- `instructions`: cómo recibe las instrucciones para `hw task pr` y
  `hw task done`, con `{instructions}`. Sin ella van al inicio del prompt.
- `model` y `effort`: cómo recibe el modelo y el esfuerzo del perfil, con
  `{model}` y `{effort}`. `efforts` lista los esfuerzos que acepta.
- `resume`: cómo se retoma una conversación, con `{session}`. Sin ella no se
  reanuda.
- `note`: un aviso propio del agente que se suma a las instrucciones.
- `warning`: un aviso para ti, que se ve en `⌘,` al elegir el agente en un
  perfil.
- `[launch.env]`: variables de entorno, con `{instructions}` y `{hw}`. Si falta
  el valor de un marcador, la variable no se pone.
- `integration`: un plugin que Heavyweight trae dentro y escribe en
  `~/.config/heavyweight/integrations/` al lanzar; su ruta es `{integration}` en
  `args` y en `[launch.env]`.
- `[launch.permissions]`: para agentes cuya opción de permisos reemplaza los de
  la persona. `file` es el JSON con sus ajustes, `allow` las reglas que se suman
  a `permissions.allow` y `args` cómo se pasa el archivo combinado, con
  `{permissions}`.
- `[launch.refine]`: cómo arranca el agente como refinador, en solo lectura. `args`
  son sus argumentos, con `{settings}`, que se sustituye por el JSON de `settings`.
  En `settings`, `{protected}` son las rutas que no se pueden escribir (la carpeta
  del proyecto y su `.git`) y `{sockets}` el socket de la app. `allow` son los
  argumentos que autorizan `hw task propose`; se omiten con
  `allow_task_commands = false`. Sin `[launch.refine]`, el agente no se ofrece como
  refinador.
- `[launch.review]`: cómo arranca el agente como revisor, en segundo plano.
  `args` son sus argumentos, con `{prompt}`, `{instructions}` y `{schema}` (y
  `{settings}` si define `settings`, un JSON con los permisos cerrados del
  agente). Si `settings` usa `{permissions}`, `permissions` indica el archivo
  JSON de permisos del agente para vaciar `allow` conservando el resto. Sin
  `[launch.review]`, el agente no se ofrece como revisor.

Fuera de `[launch]`, `working` y `blocked` reconocen el estado en la pantalla
cuando no hay hooks. Con hooks, `prompts` reconoce un cuadro que espera una
respuesta (pasa a blocked) e `interrupted` un turno cancelado (pasa a idle), para
los agentes que no avisan de eso.

Un `[launch]` inválido descarta el manifest con un `WARN` en el log.

## CLI e IPC

Dentro de cada pane están definidas `HEAVYWEIGHT_PANE_ID` y
`HEAVYWEIGHT_SOCKET`, y `TERM_PROGRAM=Heavyweight`. Durante la 1.1 también se
exportan `VORD_PANE_ID` y `VORD_SOCKET` con los mismos valores, para que los
hooks instalados por Vord sigan funcionando. El CLI lee `HEAVYWEIGHT_*` y, si
falta, `VORD_*`.

```sh
hw [CARPETA]                              # abre la app (y el proyecto CARPETA; subcarpeta de repo abierto: tab nuevo)
hw open CARPETA                           # abre CARPETA en la instancia actual (misma regla; error si no es carpeta)
hw agents                                 # agentes y estado
hw panes                                  # panes, cwd, agente
hw report --state blocked --agent mi-agente
hw new-tab --cwd ~/Proyectos/x --command claude
hw send --pane 12 "npm test"
hw rename-tab "API"                       # renombra el tab del pane actual (sin nombre: automático)
hw task pr --title "Arreglar foco" --body "Qué cambia y cómo se verificó"   # abre el PR en borrador (solo sube si ya existe; también --body-file ARCHIVO o -)
hw task done --summary "Arreglé el foco y pasaron los tests"                # corre las verificaciones aprobadas (espera hasta 90 s); si pasan y hay revisor activo, responde enseguida que el cambio está en revisión; si no, marca «para revisar» (deduce la tarea del pane, o --pane N)
hw task propose --what TEXTO [--how TEXTO] [--criterion TEXTO]… [--pane N]
                                          # entrega la propuesta del refinador (solo desde su tab, en una tarea pendiente)
hw task new --title "…" [--type idea|feature|fix] [--description "…" | --description-file F] [--launch] [--worktree | --no-worktree] [--link URL] [--profile NOMBRE] [--pane N] [--json]
                                          # crea una tarea en el proyecto del pane (con --launch arranca el agente)
hw task list [--all] [--pane N] [--json]  # lista tareas abiertas del proyecto (o todas con --all o sin pane)
hw task show ID [--json]                  # muestra la ficha completa de una tarea
hw task wait ID [--timeout SEG] [--json]  # espera sin polling hasta que quede para revisar (también espera al revisor), pida input o termine (24 h por defecto; código 3 si vence)
hw snapshot /tmp/hw.png                   # depuración: PNG de la ventana
hw key "cmd+t cmd+d"                      # automatización: atajos (con un campo abierto, enter/escape/backspace y alt+cmd+r; en modo navegación o panel de atajos las teclas van al modo/panel, p. ej. hw key "cmd+j j G")
hw type "API"                             # pruebas: escribe en el campo de texto abierto; sin campo no hace nada
hw stats [--reset]                        # contadores internos (frames, reactor, atlas, latencia de entrada)
hw update --check                         # comprueba si hay una versión nueva en GitHub
hw update                                 # descarga e instala la actualización disponible
```

Heavyweight reconoce al agente aunque corra detrás de un wrapper (`node` con flags,
`env VAR=… claude` o un script): revisa todos los procesos del grupo en primer
plano. Si aun así no lo reconoce, se puede indicar por entorno:
`HEAVYWEIGHT_AGENT=claude mi-wrapper` (también se acepta `VORD_AGENT`).

El protocolo es JSON por líneas sobre un socket Unix (ver `crates/hw-core/src/ipc.rs`).

## Rendimiento (MacBook Air M4, Retina)

| Métrica | Resultado |
|---|---|
| CPU en reposo | 0,0 %, 0–0,2 wake-ups/s |
| Primer frame | ~58 ms (con la caché de shaders caliente) |
| Memoria (footprint) | ~58 MB con 1 terminal en reposo (33 MB son los 2 drawables Retina); ~1,1 MB por agente extra. Mientras dibuja de forma sostenida, el driver de Metal reserva ~49 MB que se liberan ~15 s después |
| Procesos por pane | Solo el shell: `zsh` ~7 MB (depende del `.zshrc`). Sin `login`, que sumaba ~2,6 MB |
| Throughput | `cat` de 30 MB en ~0,17 s |
| Binario / .app | 2,4 MB / 2,5 MB |
| Hilos | 5–8 (principal, reactor y los del sistema), sin importar cuántas terminales haya |

`./scripts/bench.sh` repite estas mediciones sobre una instancia aislada.

La escala (40 panes, 20 agentes y un soak de 4 h) está en [docs/ARCHITECTURE.md](docs/ARCHITECTURE.md#escala).

## Limitaciones conocidas

- Banderas (🇨🇱) y emoji compuestos con ZWJ (👨‍👩‍👧) se ven como piezas separadas:
  `alacritty_terminal` no agrupa grafemas en una sola celda.
- Búsqueda:
  - una coincidencia no cruza saltos de línea reales (sí líneas envueltas);
  - `^` vale al inicio de la línea solo al comienzo del patrón (`^error`);
    dentro de una alternativa (`a|^b`) puede coincidir en medio de la línea;
  - `$` es el final del texto de la línea, sin los espacios del final;
  - `\b` y `\B` son límites de palabra ASCII;
  - los acentos combinantes no se ven: `e` seguida de un acento combinante se
    encuentra con `e`, no con `é`.
- Sin daemon: al reiniciar Heavyweight, también para usar una versión nueva instalada,
  terminan todos los procesos, incluidos los agentes. Se restauran el layout, los
  nombres que pusiste a los tabs y el cwd de cada pane, pero no los procesos. Con
  `resume_agents = true`, los chats de Claude Code se reanudan con
  `claude --resume` (no el proceso en sí: una tarea en curso se corta y no se
  conservan los flags).
- Una sola ventana. Varias ventanas quedan para 1.x.
- Shell directo: los panes lanzan el shell sin `/usr/bin/login`, así que no hay
  mensaje "Last login" ni registro en `who` ni en `last`.
- Firma: `scripts/bundle.sh` firma con el certificado local autofirmado
  `Dellingeer` (otro con `SIGN_IDENTITY=nombre`; ad hoc si no existe), así
  macOS conserva los permisos entre versiones. No hay Developer ID ni
  notarización; la distribución queda fuera de la 1.0.
- Visor de diffs: si hay texto a medio escribir en el prompt del agente, el
  envío de comentarios se suma a ese texto; cada archivo se muestra hasta 1 MiB
  de diff; no hay resaltado de sintaxis ni vista lado a lado; si defines
  `core.attributesFile` con otra ruta, el visor no lee ese archivo para los
  nombres de función.

## Pruebas

- `AGENTS.md`: reglas para agentes de código (verificación, instalación y
  cómo no tocar la app que tengas abierta).
- `scripts/hw-test.sh`: arnés que lanza y controla una **instancia aislada**
  (config, sesión, socket y PID propios). Nunca toca la app que tengas
  abierta. Ver `./scripts/hw-test.sh help`.
- `scripts/fake_agent.py`: agente falso que imita la pantalla de Claude Code
  (working, blocked, idle) para probar la detección sin gastar cuota.
- `docs/TEST_PLAN.md`: plan de pruebas por bloques (A–U), centrado en eficiencia,
  con umbrales, y una lista de pruebas manuales.
- `.claude/agents/hw-qa.md`: subagente de Claude Code (Haiku) que
  ejecuta el plan. Desde Claude Code en este repo: *"usa el subagente
  hw-qa para ejecutar los bloques A y B de docs/TEST_PLAN.md"*.
  Escribe el reporte en `test-results/REPORT.md`. La arquitectura está en
[docs/ARCHITECTURE.md](docs/ARCHITECTURE.md).

## Contribuir

Consulta [CONTRIBUTING.md](CONTRIBUTING.md) para ver los requisitos, las
comprobaciones antes de abrir un PR y las metas de eficiencia. Para reportar
vulnerabilidades en privado, sigue [SECURITY.md](SECURITY.md).

El rumbo del proyecto (qué se va a construir y en qué orden) está en [docs/PLAN.md](docs/PLAN.md).

## Licencia

Heavyweight se distribuye bajo la licencia MIT (ver [LICENSE](LICENSE)).
`vendor/alacritty_terminal` conserva su licencia Apache-2.0.

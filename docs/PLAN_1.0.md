# Plan hacia Vord 1.0

Punto de partida: `9bb83f0` (2026-11-24), versión 0.1.0.

## Qué significa 1.0

Una versión estable para el uso diario propio en un solo Mac. La
distribución queda fuera: firma con Developer ID, notarización, archivos de
licencia y CI.

Vord es 1.0 cuando se cumplen los criterios de salida (§6). Este documento
dice qué validar, corregir y construir para llegar ahí. Los pasos y umbrales
de cada prueba van en [TEST_PLAN.md](TEST_PLAN.md), que se actualiza en la
Fase 1.

## 1. Validación de la arquitectura

Revisión del código en `9bb83f0`.

**Veredicto:** la arquitectura sirve para la 1.0 sin rediseños. Escala bien
en el eje que más importa: un pane inactivo cuesta casi cero en CPU,
wake-ups y render. Sus límites están identificados y se pueden medir.

### Lo que está bien resuelto

| Área | Diseño | Por qué escala |
|---|---|---|
| Hilos | UI + reactor kqueue, siempre 2 propios | No crece con los panes: 5–8 hilos en total con 1 a 13 panes |
| Reposo | `ControlFlow::Wait`, sin cursor parpadeante, timers solo con un deadline real | 0 fps y 0,4 wake-ups/s con 10 panes |
| Panes ocultos | Se parsean pero no se dibujan; al restaurar se lanzan cuando se ven por primera vez | El arranque y el render no dependen de la cantidad de panes |
| Render | Caché de instancias por fila con `damage`; 3 draw calls por capa | El costo es proporcional a lo que cambia |
| Detección de agentes | Como máximo 4 evaluaciones/s por pane con salida y ninguna sin salida; los hooks tienen prioridad | El costo es proporcional a la actividad |
| IPC | JSON por líneas; escritura sin bloqueo con un tope de 4 MB por cliente | Un cliente lento no frena el reactor (E6.4) |
| Hooks | `vord hook` tiene un timeout de 300 ms y no hace nada fuera de Vord | Nunca frena a Claude Code ni a Antigravity |
| Persistencia | `session.json` con `version`, escritura atómica, debounce de 2 s y recuperación si está corrupto | Probado en E4.3 y E4.4 |
| Núcleo | `vord-core` sin código de plataforma | La costura para un futuro daemon ya existe |

También se validaron sin cambios:

- El pegado con bracketed paste filtra ESC.
- El socket tiene permisos 0600.
- OSC 52 solo copia y no deja leer el portapapeles.
- Los hooks toleran que la app no esté corriendo.

### Límites

| # | Límite | Dónde | Impacto | Acción |
|---|---|---|---|---|
| L1 | Un solo hilo parsea la salida de todos los panes (~170 MB/s medidos) | `reactor.rs:39` | Cada vuelta procesa hasta 1 MB por pane (~6 ms cada uno) antes de volver a atender el teclado. Con varios panes de salida masiva, el eco en el pane enfocado podría tardar varias decenas de ms | Medir la latencia de eco bajo carga (Fase 1). Si no cumple la meta, Fase 5 |
| L2 | La escena completa (tabs, panel lateral, overlays) se reconstruye en cada frame | `view.rs:325` | Con un agente escribiendo a ~30 fps, el panel con todos los agentes se rehace en cada frame. Hoy el build tarda como máximo ~3 ms | Medir con 20 agentes. Si no cumple la meta, Fase 5 |
| L3 | La memoria por pane la domina el scrollback: 5000 líneas × 120 columnas × 24 B ≈ 15 MB cuando está lleno. Ya no hay un `/usr/bin/login` por pane (D1) | `Cell` de alacritty | 20 panes con el scrollback lleno: ~300 MB solo de grid | Medir el escenario de escala y decidir D2 (§4) |
| L4 | El atlas de glifos tiene un máximo de 8192 px de alto y no desaloja | `text.rs:88`, `text.rs:757` | En sesiones largas con mucho CJK o emoji, los glifos nuevos dejan de dibujarse hasta cambiar la fuente | R4 |
| L5 | `App` es un objeto único de ~40 campos que asume una sola ventana | `vord-ui/src/lib.rs` | Tener varias ventanas obligaría a reestructurarlo | Fuera de la 1.0 (D4) |
| L6 | `lib.rs` (2715 líneas) mezcla teclado, mouse, selección, acciones, IPC, edición de tabs y sesión. `view.rs` (2098) mezcla dibujo y heurísticas de títulos. Hay 12 tests en ~6700 líneas | `vord-ui` | Cada función nueva (p. ej. `⌘F`) agranda los mismos archivos, y la lógica de UI casi no tiene tests | Fase 3 |
| L7 | Al reiniciar Vord se restauran el layout y los cwd, pero los procesos terminan, incluidos los agentes | Todo corre en un solo proceso | Instalar una versión nueva corta los agentes en curso | Fuera de la 1.0 (D4); es el "camino al daemon" de ARCHITECTURE.md. Documentarlo como limitación |

### Robustez y seguridad

| # | Hallazgo | Dónde | Prioridad |
|---|---|---|---|
| H1 | `⌘click` en un hipervínculo OSC 8 abre cualquier URI con `NSWorkspace`, sin filtrar el esquema. El texto visible puede no coincidir con el destino: una salida maliciosa (p. ej. contenido web que imprime un agente) puede mostrar `https://…` y apuntar a `file:///…/algo.command` o al esquema de otra app | `lib.rs:2598` | Alta |
| H2 | No hay panic hook. Con `panic = "abort"` y el binario sin símbolos, un panic cierra la app sin dejar nada en `vord.log` | `crates/vord/src/main.rs` | Alta |
| H3 | Si `poll` falla, el reactor sale de su bucle en silencio: la ventana sigue abierta y todas las terminales quedan congeladas | `reactor.rs:510` | Media |
| H4 | El hilo del reactor todavía se llama `gt-reactor` (resto de GerTerm) | `reactor.rs:303` | Baja |

## 2. Fases

El orden mide antes de cambiar: la línea base de la Fase 1 permite detectar
regresiones del refactor y de las funciones nuevas.

### Fase 1: instrumentación y plan de pruebas

1. **Contadores nuevos en `vord stats`.** Se actualizan solo cuando hay
   trabajo, así que no agregan timers ni costo en reposo:
   - `input_latency_us`: de la tecla al primer frame que muestra salida
     nueva del pane enfocado (máximo y últimas N muestras, para el p95).
   - `reactor_turn_us_max`: la vuelta más larga del reactor.
   - `term_lock_wait_us_max`: la espera más larga de la UI por el lock del
     `Term`.
   - `agent_check_us_max`: la evaluación de agente más larga.
2. **Actualizar `TEST_PLAN.md`:**
   - Casos para lo agregado desde la última corrida completa (tabla de abajo).
   - Bloque nuevo **I: Escala**, con el escenario y las metas de §3.
   - Un soak de 4 h, además del de 30 min.
   - Una lista corta de pruebas manuales.
3. **Ejecutar todo sobre `HEAD`.** El resultado es la línea base. Los FAIL que
   aparezcan pasan a la Fase 2.

**Resultado (24–25 de noviembre de 2026).** Bloques A–I ejecutados; las pruebas
manuales siguen pendientes. Los FAIL de E2.4, E2.5, E3.1, E6.4a, E11.7, E10.1 y
E10.2 eran del plan, no del producto: esperas cortas para que Metal libere su
reserva, ventanas de conteo, el costo real por celda (~29 B: la celda de 24 B más
el redondeo de malloc por fila) y el Mac suspendido durante el soak. Ya se
corrigieron en `TEST_PLAN.md`. Quedan dos hallazgos del producto, que pasan a la
Fase 2 como R6 y R7.

Cambios posteriores a la última corrida completa (19–20 de noviembre):

| Cambio | Qué probar |
|---|---|
| PTY nativo y cierre de panes | E7.x completos; `shell = "/bin/bash"` y `shell = ""`; cerrar un pane con un agente corriendo |
| Render con caché por fila y atlas sin copia en CPU | Que no queden filas sin redibujar con scroll, selección o cambio de foco durante la salida; bloque G completo con capturas |
| Agentes dentro de wrappers | `env VAR=… claude`, `node` con flags, un script como wrapper, `VORD_AGENT` |
| IPC con half-close | Un cliente que hace `SHUT_WR` recibe su respuesta |
| Auto-scroll de la selección | 0 frames después de soltar; la velocidad aumenta con la distancia al borde |
| Títulos y renombrar tabs | El nombre manual y el título del agente sobreviven al reinicio |
| Confirmaciones al cerrar y salir | `⌘Q` con un agente, con un proceso en primer plano y sin nada; `⌘W` repetido dentro y fuera de los 3 s |
| Reordenar proyectos | El orden persiste; 0 frames después de soltar |

Pruebas manuales:

- Teclas muertas y `option_as_alt` en teclado latinoamericano.
- IME (p. ej. japonés).
- Monitor externo sin Retina y mover la ventana entre pantallas.
- Suspensión y reactivación del Mac.
- Pantalla completa.

### Fase 2: robustez (bloqueante)

| ID | Cambio |
|---|---|
| R1 | Panic hook que escriba en `vord.log` el mensaje, la ubicación y el hilo antes de abortar (H2) |
| R2 | Si el reactor muere (H3), avisar a la UI para que registre el error, guarde la sesión y cierre de forma controlada |
| R3 | Hipervínculos OSC 8 (H1): abrir solo `http`, `https` y `mailto`, y no abrir los demás esquemas. Al pasar el mouse con `⌘`, mostrar el destino real en un tooltip |
| R4 | Atlas lleno (L4): vaciarlo e invalidar los panes en vez de omitir glifos |
| R5 | Renombrar el hilo a `vord-reactor` (H4) |
| R6 | Memoria tras muchos glifos (E2.6): 6 000 CJK y 500 emoji suben el footprint 65 MB y quedan 48 MB después de 20 s. Medir con `footprint -v` cuánto es del atlas (mono 2048×4096) y cuánto de las fuentes de fallback de Core Text; achicar el atlas cuando se vacía (R4) o documentar el costo. **Resultado:** el atlas son ~8 MB (IOAccelerator); CoreGraphics guarda su propia copia de cada glifo rasterizado (~1 KB c/u, reclamable por el sistema); y lo que no bajaba eran buffers grandes ya liberados que malloc retiene (`MALLOC_LARGE`): el temporal de CPU con que crecía el atlas y los de `vord snapshot`. El atlas ahora crece copiando en la GPU: 27 000 ideogramas pasan de +96 MB a +9 MB |
| R7 | Memoria al apagarse la pantalla (E10.2): +17 MB de una vez, justo cuando la ventana perdió el foco al apagarse la pantalla; antes estuvo 2 h plano en 284 MB. Repetir con la prueba manual de suspensión y, si crece en cada ciclo, liberar los drawables al quedar oculta |

Agregar un test de regresión donde se pueda; por ejemplo, para R3, un test de
la función que filtra los esquemas.

**Estado (25 de noviembre de 2026).** R1–R6 hechos y verificados: tests nuevos
(registro de panics, evento `Fatal` del reactor, filtro de esquemas,
compatibilidad del IPC) y bloques A, B, C, F y G sin regresiones, más E2.9
(atlas lleno) y E8.11 (destino del hipervínculo). Además, R7 deja de dibujar con
las pantallas apagadas (antes seguía a ~4 fps). M5b (automatizada con `pmset
displaysleepnow` y `caffeinate -u`, con un agente escribiendo 30 líneas/s):
0 frames y 0,4–0,5 % de CPU en los tres apagados, contra 14,8 fps con la
pantalla encendida. El footprint baja de 112 a 60 MB en el primer apagado y
después sube ~2,5 MB por ciclo, lo que corresponde al scrollback que sigue
llenándose (~100 000 celdas por ciclo). El salto de +17 MB no se repitió. Los
emoji tienen un costo del sistema que no controlamos: ImageIO y CoreGraphics
guardan cada emoji decodificado por tamaño de fuente (~20 MB con 500 emoji en 4
tamaños, acotado).

### Fase 3: refactor de `vord-ui`, sin cambios de comportamiento

Objetivo: que las funciones nuevas no sigan agrandando dos archivos y que la
lógica de la UI se pueda probar sin ventana.

- Dividir `lib.rs`: `app.rs` (estado y ciclo de eventos), `actions.rs`,
  `keyboard.rs`, `mouse.rs` (selección, auto-scroll, arrastres, reporte de
  mouse), `tab_edit.rs`, `ipc_ui.rs` y `session_io.rs`.
- Dividir `view.rs`: `titles.rs` (heurísticas de título, funciones puras),
  `sidebar.rs`, `tabs.rs` y `overlays.rs`.
- Extraer a funciones o structs puros, con tests: la confirmación al cerrar
  y salir, el estado agregado de los agentes, el hit-testing y el destino de
  un arrastre.

Criterios: commits chicos que compilan y pasan los tests, y bloques A y C
iguales a la línea base.

**Estado (25 de noviembre de 2026): hecha.** `view.rs` pasó a `view/` (escena,
tabs, panel lateral, overlays y títulos) y `lib.rs`, de 2 960 a 257 líneas, a
nueve módulos (detalle en ARCHITECTURE). Se extrajeron con tests la
confirmación al cerrar (`close_guard`), el hit-testing y el estado agregado; el
destino de un arrastre ya era una función pura con test, y la confirmación al
salir es solo `confirm_quit` y "hay trabajo activo", así que no se extrajo.
Regresión: bloques A y C, E7.5, E7.6, E4.7, E8.2, E8.10 y E8.11 en PASS. E3.5
había fallado por el plan: pegaba en el split de E3.3, donde zsh tarda minutos
en procesar 1 MB; ya enfoca el pane del `cat` antes de pegar.

### Fase 4: búsqueda en el scrollback (`⌘F`)

Es la única función que falta para la 1.0. `alacritty_terminal` ya trae
búsqueda por regex (`RegexSearch`, `Term::search_next`), así que no agrega
dependencias.

- Barra de búsqueda en el pane enfocado: `↩` y `⇧↩` van a la siguiente y a la
  anterior; `Esc` la cierra.
- Resaltar las coincidencias visibles y desplazar el scrollback hasta la
  actual.
- Distinguir mayúsculas solo si el texto buscado las tiene; opción de regex.
- Sin timers ni costo en reposo: busca solo al escribir o al navegar.
- Acción `find` en `[keys]`, en el menú y en el README.

**Estado (27 de noviembre de 2026): hecha.** T1: editor de línea común
(`line_edit`) y `vord type`. T2: núcleo `find.rs` (recorrido por línea lógica,
smart case, presupuesto, tope 999+). T3: barra `⌘F` con búsqueda al escribir y
resaltado. T4: navegación con `↩`/`⇧↩` y `⌘G`/`⌘⇧G` (más viejas hacia arriba,
índice 1 = la más reciente, vuelta en los extremos, "↩ busca más atrás" si se
agota el presupuesto), origen fijo al escribir, `Esc` deja seleccionada la
actual, la actual sigue a la salida nueva y se recupera tras un resize, y `⌘K`
vuelve a buscar. Con el arnés pasaron E1.9, E2.10, E3.7, E3.8, E6.7, E7.7,
E8.10 y E8.12–E8.15: reposo con la barra abierta en 0 frames, 3–5 ms por tecla
con 6 000 líneas largas, 7,8–8,7 ms con 20 000 y +0 MB en 50 ciclos de
abrir/cerrar. Pendiente para la Fase 6: M11 (teclas muertas e IME en la barra)
y M12 (clic en `.*`, rueda, clic en el pane y `⌘V`) con el teclado y el mouse
reales. La instancia de prueba que terminó sola una vez (26 de noviembre, ~23:17,
sin log ni informe de crash) no se repitió en la regresión del 28 de noviembre.

### Fase 5: ajustes de escala, solo si el bloque I no cumple

- L1: atender primero el pane enfocado en cada vuelta del reactor y bajar el
  tope de lectura de los panes ocultos.
- L2: cachear el panel lateral y la barra de tabs, como ya se hace con las
  filas de la terminal.
- L3: según lo que se decida en D2 (D1 ya está decidida: shell directo).

**Estado (28 de noviembre de 2026): no hizo falta.** El bloque I cumplió todas
las metas de §3, así que no se hizo ningún ajuste.

### Fase 6: cierre

1. Regresión completa (bloques A–I y pruebas manuales) sobre el commit
   candidato.
2. Cinco días de uso diario con la build candidata.
3. Documentación al día: README (limitaciones y decisiones), ARCHITECTURE
   (resultados de escala) y TEST_PLAN.
4. `version = "1.0.0"` en `Cargo.toml` y tag local `v1.0.0`.

**Estado (28 de noviembre de 2026): hecha**, salvo las pruebas manuales M11 y M12
del paso 1 (pendientes) y el paso 2 (dispensado por decisión del usuario el mismo
día). Versión 1.0.0 en `e34540e` y tag `v1.0.0`.

Regresión completa sobre `3483c5c` (build con la Fase 4 completa), del 28 de
noviembre de 01:01 a 06:20, con `caffeinate -dimsu` durante toda la corrida:

| Bloque | Resultado |
|---|---|
| A–C | 28 PASS. E1.4 con OBS; E2.7 (10,0 MB, límite 10) y E3.8 (mediana 8,6 ms, límite 10) cerca del umbral |
| D–F | 27 PASS y 1 BLOCKED parcial: E5.4, mitad "idle tras ver" |
| G y E10.1 | 16 PASS, 4 OBS |
| I | Sin FAIL; E11.2 y E11.5 (c) con OBS |
| E10.2 (4 h, 10 agentes) | PASS |

Ningún FAIL ni hallazgo S1 a S3. OBS, que no bloquean:

- E1.4: 13,9 fps con un agente trabajando (OBS si supera 11).
- E4.6 y E4.7: el proyecto se llama `~` y el tab automático, `dellingeer`.
- E8.2: la bandera y la familia emoji se ven en piezas (limitación de D4; README).
- E8.7: la selección de E8.6 sigue visible tras `clear` y el pegado, hasta Enter.
- E8.15: el contador de la búsqueda va atrasado con salida continua (por diseño).
- E10.1: `idle_wakeups` con mediana 8,6/s y carga mixta, sin tendencia.
- E11.2: ratio 1,18 (1,24 en MiB): pasa 1,3 × y supera 1,15 ×.
- E11.5 (c): p95 33,3 ms con un `cat` en el pane visible vecino (sin meta).

Pendiente: M11 y M12 no se ejecutaron (la barra `⌘F` con teclas muertas e IME, y
clic en `.*`, rueda, clic en el pane y `⌘V`). El usuario verificó a mano renombrar
un tab con el teclado real. Si M11 o M12 muestran un problema, va a una 1.0.x.

## 3. Metas de escala (bloque I)

Escenario de referencia: 10 proyectos, 40 panes lanzados y 20 agentes, 10 de
ellos trabajando a la vez (~30 líneas/s cada uno), con el scrollback lleno.

| Métrica | Meta | Línea base (bloques I y H) |
|---|---|---|
| Reposo con 40 panes | 0 fps, CPU ≤ 0,5 %, ≤ 2 wake-ups/s | 0 fps, 0,0 %, 0,2 wake-ups/s ✅ |
| 10 agentes trabajando, 1 visible | CPU ≤ 10 % | 6,7 % con 20 agentes (10 escribiendo) ✅ |
| Latencia de entrada en el pane enfocado (de la tecla al frame enviado a la GPU) con esa carga más un `cat` de 100 MB en un pane oculto | p95 ≤ 20 ms, máximo ≤ 50 ms | p95 4,7 ms, máximo 9,5 ms ✅ (E11.5 b). Sin meta: p95 33 ms con el `cat` en un pane visible vecino |
| Construcción del frame con 20 agentes en el panel | Promedio ≤ 4 ms, máximo ≤ 8 ms | Promedio 0,37 ms, máximo 0,65 ms ✅ |
| Memoria con el scrollback lleno | ≤ base + celdas × 24 B × 1,3 | Ratio 1,18 (E11.2; 1,24 en MiB); ~29 B por celda en los soaks ✅ |
| Arranque con una sesión de 40 panes | Primer frame ≤ 150 ms | 58,6 ms; listo en 146 ms ✅ |
| Soak de 4 h con 10 agentes | Footprint plano una vez lleno el scrollback; fds, hilos y zombies estables; 0 ERROR | 4 h completas con `caffeinate -dimsu` (49 muestras): plano en 282 MB desde ~40 min, Δneto −4,1 MB; fds 69, 8 hilos, 0 zombies, CPU mediana 2,8 %. Sin apagados de pantalla ✅ |
| Hilos | 2 propios, sin importar la carga | 5–8 en total ✅ |

Además se mide, sin meta, dónde se rompe (100 panes, 20 `cat` simultáneos),
para documentar el límite. Resultado en [ARCHITECTURE.md](ARCHITECTURE.md#escala).

## 4. Decisiones

| ID | Decisión | Recomendación |
|---|---|---|
| D1 | `login` por pane o shell directo con `argv[0] = "-zsh"` | **Decidida (25 de noviembre de 2026): shell directo, sin `login`.** Medición previa (MEM de `top`): `login` ocupaba ~2,6 MB por pane (no 7–10 MB: eso era RSS con páginas compartidas); el `zsh` del usuario, ~7 MB. Se ahorran ~2,6 MB por pane y se pierden el mensaje "Last login" y el registro en `who`/`last` (utmp/lastlog). E11.6 verifica el costo por pane |
| D2 | `scrollback` por defecto (5000) | Mantenerlo, salvo que el bloque I muestre lo contrario |
| D3 | `⌘F` en la 1.0 | Sí |
| D4 | Fuera de la 1.0: daemon (agentes que sobreviven al reinicio), varias ventanas, emoji con ZWJ y banderas, distribución | Documentarlos como limitaciones y dejarlos para 1.x |

## 5. Orden

```
Fase 1 (contadores + TEST_PLAN + línea base)
   └─► Fase 2 (robustez) ─► Fase 3 (refactor UI) ─► Fase 4 (⌘F)
                                                       └─► Fase 5 (si hace falta) ─► Fase 6
```

Las fases 2 y 3 no dependen entre sí. Conviene hacer la 2 primero, porque
reduce el riesgo durante el resto del trabajo.

## 6. Criterios de salida

1. R1–R5 hechos, con tests de regresión donde aplique.
2. `⌘F` implementado y documentado.
3. Plan de pruebas completo (A–I y pruebas manuales) sobre el commit
   candidato: 0 FAIL S1 o S2, y los S3 y OBS documentados.
4. Metas de escala cumplidas, o la excepción documentada con su motivo.
5. Cinco días de uso diario con la build candidata, sin crashes ni ERROR en
   `vord.log`.
6. `cargo fmt`, `clippy -D warnings` y `cargo test` en verde; documentación
   al día.
7. `1.0.0` en `Cargo.toml` y tag `v1.0.0`.

**Estado (28 de noviembre de 2026):**

| # | Estado |
|---|---|
| 1 | Hecho: R1–R6 en la Fase 2, con tests de regresión. |
| 2 | Hecho: `⌘F` en la Fase 4, documentado en README y ARCHITECTURE. |
| 3 | Cumplido salvo M11 y M12, que no se ejecutaron: sin FAIL ni S1/S2, y los OBS documentados (Fase 6). E5.4 tiene una mitad BLOCKED, que se verifica a mano. |
| 4 | Cumplido: todas las metas de la tabla de §3. |
| 5 | Dispensado por decisión del usuario (28 de noviembre de 2026). |
| 6 | Hecho: `cargo fmt --check`, `clippy -D warnings` y `cargo test` en verde sobre `e34540e` (112 pruebas). Documentación al día. |
| 7 | Hecho: `1.0.0` en `e34540e` y tag `v1.0.0`. |

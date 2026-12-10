# Contribuir a Heavyweight

Gracias por querer contribuir a Heavyweight. Todo el proyecto (código, comentarios, textos de la interfaz y documentación) está en español.

## Requisitos

- macOS (14 o superior).
- Toolchain de Rust fijado en `rust-toolchain.toml` (`1.100.0`, edición `2024`, con los componentes `clippy` y `rustfmt`).
- `cargo` en el `PATH` (si no aparece en un shell no interactivo: `export PATH="$HOME/.cargo/bin:$PATH"`).
- Command Line Tools de Xcode (necesarias para compilar y firmar el bundle).

## Verificar antes de abrir un PR

Ejecuta los siguientes comandos en orden y asegúrate de que pasen sin avisos ni errores:

```sh
cargo fmt --all --check
cargo clippy --workspace --all-targets -- -D warnings
cargo test --workspace
```

Los tests de `hw-term` abren PTYs y sockets reales; dentro de un entorno con sandbox pueden fallar sin que sea un bug, por lo que conviene correrlos fuera de él antes de darlos por válidos.

## Probar sin tocar tu instancia

Si usas Heavyweight en el día a día, no ejecutes `hw`, `vord` ni `target/release/heavyweight` directamente contra el socket de tu sesión ni modifiques `~/.config/heavyweight`. Para probar cambios usa siempre el arnés aislado:

```sh
./scripts/hw-test.sh help
```

El arnés levanta una instancia aislada en `/tmp/hw-test-$USER`. El plan de pruebas de eficiencia está documentado en `docs/TEST_PLAN.md`.

### Metas de eficiencia

Heavyweight prioriza el menor consumo posible:

- **En reposo:** 0 fps, CPU prácticamente nula (con 1 pane en reposo: 0 fps, CPU ≤ 0,5 % y ≤ 2 wake-ups/s) y ningún timer activo mientras no haya actividad visible.
- **Hilos:** mantener dos hilos propios (UI y reactor), sin importar cuántas terminales haya abiertas.
- **Memoria y fluidez:** memoria mínima por pane y respuesta fluida con muchas terminales y agentes activos.
- **Dependencias:** no agregar dependencias pesadas (`tokio`, `wgpu`, `egui`, etc.); cualquier dependencia nueva debe justificarse por su costo en tamaño, hilos y wake-ups.

## Scripts de empaquetado y actualización

- `./scripts/bundle.sh`: compila en release y arma `target/release/Heavyweight.app` firmado con `SIGN_IDENTITY` (por defecto `"Dellingeer"`, o firma ad-hoc si ese certificado no existe).
- `./scripts/bundle.sh --install`: además reemplaza `/Applications/Heavyweight.app`, ejecuta `/System/Library/CoreServices/pbs -update` para refrescar los servicios de Finder y crea los enlaces `~/.local/bin/hw` y `~/.local/bin/vord` (alias). No modifica `/Applications/Vord.app`.
- `./scripts/test-update.sh`: prueba el flujo de actualización en una carpeta temporal. Requiere un certificado de firma; por defecto usa `"Dellingeer"`, y puedes indicar otro con `SIGN_IDENTITY`:

  ```sh
  SIGN_IDENTITY="Mi Certificado" ./scripts/test-update.sh
  ```

## Mensajes de commit

Usa Conventional Commits en español (`feat(ui): …`, `fix(ipc): …`, `docs: …`), con un cuerpo en viñetas que explique qué cambia y por qué. Mantén un tema por commit; cada commit debe compilar y pasar los tests por sí solo.

## Compatibilidad del IPC

Los hooks de agentes (`hw hook`, `hw report`, `hw clear`) pueden comunicarse con una instancia de la app compilada con una versión anterior:

- En `hw_core::ipc`, agrega campos nuevos con `#[serde(default)]`; no renombres ni quites variantes ni campos existentes.
- Los hooks no deben depender de peticiones nuevas que fallen en una versión anterior de la app.
- `Response` usa `#[serde(untagged)]`: gana la primera variante que encaje, así que las variantes más específicas deben ir primero.

## Documentación

Si tu cambio afecta alguna de estas áreas, actualiza la documentación en el mismo PR:

- Hilos, flujo de datos, render, detección de agentes o persistencia → `docs/ARCHITECTURE.md`
- Opciones de configuración → `Config::TEMPLATE` en `crates/hw-core/src/config.rs` y la sección «Configuración» de `README.md`
- Atajos, comandos del CLI o integraciones → `README.md`
- Pruebas nuevas de eficiencia → `docs/TEST_PLAN.md`
- Cambios en `vendor/` (evítalos si hay otra forma) → `vendor/alacritty_terminal/VORD.md`

## Licencia

Al contribuir a Heavyweight, aceptas publicar tu aporte bajo la licencia MIT del proyecto (consulta `LICENSE`).

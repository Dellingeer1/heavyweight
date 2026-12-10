# Política de seguridad

## Cómo reportar una vulnerabilidad

Reporta cualquier vulnerabilidad en privado a través de la función de reporte privado de GitHub en `Dellingeer1/heavyweight` (pestaña **Security** → **Report a vulnerability**). No abras issues públicos para fallos de seguridad.

Incluye en el reporte:

- Versión de Heavyweight y versión de macOS.
- Pasos para reproducir el problema o prueba de concepto.
- Impacto estimado y componentes implicados, si los conoces.

## Versiones con soporte

Solo recibe soporte de seguridad la última versión publicada.

## Modelo de confianza

- **Socket IPC.** El socket escucha en `~/.config/heavyweight/heavyweight.sock` (o en `$TMPDIR/heavyweight-$USER.sock` si la ruta supera los 100 bytes; se puede indicar otro con `HEAVYWEIGHT_SOCKET`). Al crear el directorio del socket se fija en `0700` y se verifica que pertenezca al usuario actual; el socket se crea con permisos `0600`, solo acepta conexiones del mismo usuario (`getpeereid`) y aplica un límite de 64 clientes concurrentes. Cualquier proceso del mismo usuario puede controlar la app (por ejemplo, abrir tabs con comandos o escribir en panes), y los programas que corren dentro de Heavyweight heredan `HEAVYWEIGHT_SOCKET`. No ejecutes en Heavyweight código en el que no confíes esperando aislamiento.
- **Actualizaciones.** La única conexión de red de la app es la consulta a `https://api.github.com/repos/Dellingeer1/heavyweight/releases/latest` (se desactiva con `check_updates = false` en `config.toml` o desde `⌘,`). No hay telemetría. Antes de instalar una actualización, Heavyweight comprueba que el paquete descargado tenga el mismo `CFBundleIdentifier`, la misma versión anunciada (`CFBundleShortVersionString`) y una firma válida que cumpla el *designated requirement* de la app instalada (`codesign --verify --strict --deep`); si no coincide, la rechaza sin tocar la app.
- **Enlaces.** `⌘clic` solo abre los esquemas `http`, `https` y `mailto`; cualquier otro esquema se muestra con aviso y no se abre.
- **Integraciones.** `hw integration install` edita `~/.claude/settings.json` (Claude Code) y `~/.gemini/config/hooks.json` (Antigravity CLI), generando un respaldo previo antes de modificarlos.
- **Firma de la app.** La app se firma con un certificado propio (no con Developer ID de Apple). La primera vez que la abras, macOS puede pedir que la permitas en **Configuración del Sistema → Privacidad y seguridad**.

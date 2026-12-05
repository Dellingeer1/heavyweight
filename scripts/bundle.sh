#!/bin/sh
# Construye Heavyweight.app en target/release, firmado con el certificado
# estable SIGN_IDENTITY (por defecto "Dellingeer"; ad-hoc si no existe).
#   ./scripts/bundle.sh            → target/release/Heavyweight.app
#   ./scripts/bundle.sh --install  → además lo copia a /Applications y enlaza
#                                    ~/.local/bin/hw y ~/.local/bin/vord (alias)
set -eu
cd "$(dirname "$0")/.."
VERSION=$(sed -n 's/^version = "\(.*\)"/\1/p' Cargo.toml | head -1)
cargo build --release -p heavyweight

APP=target/release/Heavyweight.app
EXE=/Applications/Heavyweight.app/Contents/MacOS/heavyweight
rm -rf "$APP"
mkdir -p "$APP/Contents/MacOS" "$APP/Contents/Resources"
cp target/release/heavyweight "$APP/Contents/MacOS/heavyweight"
sed "s/__VERSION__/$VERSION/g" assets/Info.plist > "$APP/Contents/Info.plist"

# Ícono: PNG 1024 → iconset → icns.
ICONSET=target/release/AppIcon.iconset
rm -rf "$ICONSET" && mkdir -p "$ICONSET"
for s in 16 32 128 256 512; do
  sips -z $s $s assets/AppIcon.png --out "$ICONSET/icon_${s}x${s}.png" >/dev/null
  d=$((s * 2))
  sips -z $d $d assets/AppIcon.png --out "$ICONSET/icon_${s}x${s}@2x.png" >/dev/null
done
iconutil -c icns "$ICONSET" -o "$APP/Contents/Resources/AppIcon.icns"
rm -rf "$ICONSET"

# Firma estable: con el mismo certificado, macOS reconoce cada compilación
# como la misma app y conserva los permisos (TCC) entre versiones.
SIGN_IDENTITY="${SIGN_IDENTITY:-Dellingeer}"
if codesign --force --sign "$SIGN_IDENTITY" "$APP" >/dev/null 2>&1; then
  echo "firmado con el certificado \"$SIGN_IDENTITY\""
else
  echo "aviso: no se encontró el certificado \"$SIGN_IDENTITY\"; se usa firma ad-hoc"
  codesign --force --sign - "$APP" >/dev/null 2>&1 || echo "aviso: no se pudo firmar (ad-hoc)"
fi
echo "listo: $APP ($(du -sh "$APP" | cut -f1))"

if [ "${1:-}" = "--install" ]; then
  # /Applications/Vord.app no se toca: Vord 1.0 puede estar abierto y los
  # hooks ya instalados apuntan a su ejecutable. Se quita en la 1.2.
  rm -rf "/Applications/Heavyweight.app" "/Applications/GerTerm.app" "$HOME/Applications/GerTerm.app"
  cp -R "$APP" "/Applications/"
  # Refresca el registro de servicios de Finder ("Abrir en Heavyweight").
  /System/Library/CoreServices/pbs -update >/dev/null 2>&1 || true
  mkdir -p "$HOME/.local/bin"
  ln -sf "$EXE" "$HOME/.local/bin/hw"
  ln -sf "$EXE" "$HOME/.local/bin/vord"
  echo "instalado en /Applications/Heavyweight.app (CLI: ~/.local/bin/hw; vord es un alias)"
  # Hooks que todavía llaman al binario de Vord: se reemplazan reinstalando
  # la integración. Solo se busca el texto; no se muestra el contenido.
  if grep -q 'Vord.app/Contents/MacOS/vord hook' "$HOME/.claude/settings.json" 2>/dev/null; then
    echo "Claude Code tiene hooks de Vord: ejecuta \`hw integration install claude\`"
  fi
  if grep -q 'Vord.app/Contents/MacOS/vord hook' "$HOME/.gemini/config/hooks.json" 2>/dev/null; then
    echo "Antigravity CLI tiene hooks de Vord: ejecuta \`hw integration install agy\`"
  fi
fi

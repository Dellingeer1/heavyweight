#!/bin/sh
# Construye Vord.app en target/release (firma ad-hoc).
#   ./scripts/bundle.sh            → target/release/Vord.app
#   ./scripts/bundle.sh --install  → además lo copia a /Applications
set -eu
cd "$(dirname "$0")/.."
VERSION=$(sed -n 's/^version = "\(.*\)"/\1/p' Cargo.toml | head -1)
cargo build --release -p heavyweight

APP=target/release/Vord.app
rm -rf "$APP"
mkdir -p "$APP/Contents/MacOS" "$APP/Contents/Resources"
cp target/release/vord "$APP/Contents/MacOS/vord"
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

codesign --force --sign - "$APP" >/dev/null 2>&1 || echo "aviso: no se pudo firmar (ad-hoc)"
echo "listo: $APP ($(du -sh "$APP" | cut -f1))"

if [ "${1:-}" = "--install" ]; then
  rm -rf "/Applications/Vord.app" "/Applications/GerTerm.app" "$HOME/Applications/GerTerm.app"
  cp -R "$APP" "/Applications/"
  mkdir -p "$HOME/.local/bin"
  ln -sf "/Applications/Vord.app/Contents/MacOS/vord" "$HOME/.local/bin/vord"
  echo "instalado en /Applications/Vord.app"
fi

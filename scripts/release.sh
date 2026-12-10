#!/usr/bin/env bash
set -euo pipefail

usage() {
  cat >&2 <<'EOF'
Uso: ./scripts/release.sh

Publica la versión indicada en Cargo.toml ([workspace.package]) en GitHub Releases.

Variables de entorno opcionales:
  SIGN_IDENTITY  Certificado para firmar el bundle (por defecto: Dellingeer)
  RELEASE_REPO   Repositorio de GitHub destino (por defecto: Dellingeer1/heavyweight)
EOF
}

die() {
  printf 'error: %s\n' "$1" >&2
  exit 1
}

read_workspace_version() {
  awk '
    /^\[workspace\.package\][[:space:]]*$/ { in_section = 1; next }
    /^\[/ { in_section = 0 }
    in_section && /^version[[:space:]]*=[[:space:]]*"/ {
      sub(/^version[[:space:]]*=[[:space:]]*"/, "")
      sub(/".*$/, "")
      print
      exit
    }
  ' Cargo.toml
}

if [[ $# -ne 0 ]]; then
  usage
  exit 1
fi

cd "$(dirname "${BASH_SOURCE[0]}")/.."

SIGN_IDENTITY="${SIGN_IDENTITY:-Dellingeer}"
RELEASE_REPO="${RELEASE_REPO:-Dellingeer1/heavyweight}"

VERSION="$(read_workspace_version)"
if [[ ! "$VERSION" =~ ^(0|[1-9][0-9]*)\.(0|[1-9][0-9]*)\.(0|[1-9][0-9]*)$ ]]; then
  die "no se pudo leer una versión X.Y.Z válida en [workspace.package] de Cargo.toml (leído: '${VERSION}')"
fi

TAG="v${VERSION}"
NOTES_FILE="docs/releases/${VERSION}.md"

if [[ -n "$(git status --porcelain)" ]]; then
  die "el árbol de git está sucio; guarda o descarta los cambios antes de publicar"
fi

CURRENT_BRANCH="$(git symbolic-ref --quiet --short HEAD || true)"
if [[ "$CURRENT_BRANCH" != "main" ]]; then
  die "debes estar en la rama main (rama actual: '${CURRENT_BRANCH:-HEAD desacoplado}')"
fi

if ! git fetch origin; then
  die "falló 'git fetch origin'"
fi

HEAD_SHA="$(git rev-parse HEAD)"
ORIGIN_MAIN_SHA="$(git rev-parse origin/main)"
if [[ "$HEAD_SHA" != "$ORIGIN_MAIN_SHA" ]]; then
  die "HEAD (${HEAD_SHA}) no coincide con origin/main (${ORIGIN_MAIN_SHA})"
fi

if git rev-parse --verify --quiet "refs/tags/${TAG}" >/dev/null; then
  die "el tag ${TAG} ya existe en el repositorio local"
fi

ls_remote_status=0
git ls-remote --exit-code --tags origin "refs/tags/${TAG}" >/dev/null 2>&1 || ls_remote_status=$?
if [[ "$ls_remote_status" -eq 0 ]]; then
  die "el tag ${TAG} ya existe en origin"
elif [[ "$ls_remote_status" -ne 2 ]]; then
  die "no se pudo comprobar si el tag ${TAG} existe en origin"
fi

if [[ ! -f "$NOTES_FILE" ]]; then
  die "falta el archivo de notas de la versión: ${NOTES_FILE}"
fi
if [[ ! -s "$NOTES_FILE" ]]; then
  die "el archivo de notas de la versión está vacío: ${NOTES_FILE}"
fi

if ! command -v gh >/dev/null 2>&1; then
  die "no se encontró la herramienta gh en PATH"
fi
if ! gh auth status >/dev/null 2>&1; then
  die "gh no está autenticado; ejecuta 'gh auth login'"
fi

APP_BUNDLE="target/release/Heavyweight.app"
APP_BINARY="${APP_BUNDLE}/Contents/MacOS/heavyweight"
INFO_PLIST="${APP_BUNDLE}/Contents/Info.plist"

SIGN_IDENTITY="$SIGN_IDENTITY" ./scripts/bundle.sh

if ! codesign --verify --strict --deep "$APP_BUNDLE"; then
  die "la firma de ${APP_BUNDLE} no es válida"
fi
if codesign -dv "$APP_BUNDLE" 2>&1 | grep -Fq "Signature=adhoc"; then
  die "${APP_BUNDLE} se firmó en modo ad-hoc; falta el certificado '${SIGN_IDENTITY}' en el llavero"
fi

BUNDLE_VERSION="$(/usr/libexec/PlistBuddy -c 'Print :CFBundleShortVersionString' "$INFO_PLIST")"
if [[ "$BUNDLE_VERSION" != "$VERSION" ]]; then
  die "CFBundleShortVersionString del bundle (${BUNDLE_VERSION}) no coincide con ${VERSION}"
fi

BINARY_ARCHS="$(lipo -archs "$APP_BINARY")"
if [[ " ${BINARY_ARCHS} " != *" arm64 "* ]]; then
  die "el binario ${APP_BINARY} no contiene arquitectura arm64 (arquitecturas: '${BINARY_ARCHS}')"
fi

ZIP_PATH="target/release/Heavyweight-${VERSION}-macos-arm64.zip"
rm -f target/release/Heavyweight-*-macos-arm64.zip
ditto -c -k --sequesterRsrc --keepParent "$APP_BUNDLE" "$ZIP_PATH"

ZIP_SHA256="$(shasum -a 256 "$ZIP_PATH" | awk '{print $1}')"
printf 'SHA-256 (%s): %s\n' "$ZIP_PATH" "$ZIP_SHA256"

RELEASE_URL="$(gh release create "$TAG" "$ZIP_PATH" \
  --repo "$RELEASE_REPO" \
  --target "$HEAD_SHA" \
  --title "Heavyweight ${VERSION}" \
  --notes-file "$NOTES_FILE")"
git fetch --tags
printf 'Release publicado: %s\n' "$RELEASE_URL"

#!/usr/bin/env bash
set -euo pipefail

REPO_ROOT="$(cd "$(dirname "$0")/.." && pwd)"
export PATH="$HOME/.cargo/bin:$PATH"

TMP_DIR="$(mktemp -d)"
cleanup() {
  rm -rf "$TMP_DIR"
}
trap cleanup EXIT

TEST_HOME="$TMP_DIR/home"
APPS_DIR="$TMP_DIR/apps"
INSTALLED_APP="$APPS_DIR/Heavyweight.app"
RELEASES_DIR="$TMP_DIR/releases"
BIN="$REPO_ROOT/target/release/heavyweight"
BUNDLE_APP="$REPO_ROOT/target/release/Heavyweight.app"
SIGN_IDENTITY="${SIGN_IDENTITY:-Dellingeer}"

mkdir -p "$TEST_HOME" "$APPS_DIR" "$RELEASES_DIR"

"$REPO_ROOT/scripts/bundle.sh"

CURRENT_VERSION="$(sed -n 's/^version = "\(.*\)"/\1/p' "$REPO_ROOT/Cargo.toml" | head -1)"
NEXT_VERSION="99.0.0"
MISMATCH_VERSION="99.0.1"

PASS_COUNT=0
FAIL_COUNT=0

reset_installed_app() {
  rm -rf "$APPS_DIR" "$TEST_HOME/.config"
  mkdir -p "$APPS_DIR"
  cp -R "$BUNDLE_APP" "$INSTALLED_APP"
}

app_version() {
  plutil -extract CFBundleShortVersionString raw -o - "$1/Contents/Info.plist"
}

app_signature() {
  local app="$1"
  local cdhash
  local req
  cdhash="$(codesign -dv "$app" 2>&1 | grep '^CDHash=' || true)"
  req="$(codesign -d -r- "$app" 2>&1 | grep 'designated =>' || true)"
  printf '%s|%s\n' "$cdhash" "$req"
}

json_field() {
  local json="$1"
  local key="$2"
  python3 -c 'import json, sys; data = json.loads(sys.argv[1]); print(data.get(sys.argv[2], ""))' "$json" "$key"
}

build_fake_release() {
  local name="$1"
  local tag_version="$2"
  local bundle_version="$3"
  local identity="$4"
  local bundle_id="$5"
  local include_asset="$6"

  local case_dir="$RELEASES_DIR/$name"
  rm -rf "$case_dir"
  mkdir -p "$case_dir/src"
  cp -R "$BUNDLE_APP" "$case_dir/src/Heavyweight.app"

  local plist="$case_dir/src/Heavyweight.app/Contents/Info.plist"
  plutil -replace CFBundleShortVersionString -string "$bundle_version" "$plist"
  plutil -replace CFBundleVersion -string "$bundle_version" "$plist"
  if [ -n "$bundle_id" ]; then
    plutil -replace CFBundleIdentifier -string "$bundle_id" "$plist"
  fi

  codesign --force --sign "$identity" "$case_dir/src/Heavyweight.app" >/dev/null 2>&1

  local asset_name="Heavyweight-${tag_version}-macos-arm64.zip"
  local zip_path="$case_dir/$asset_name"
  ditto -c -k --keepParent "$case_dir/src/Heavyweight.app" "$zip_path"
  local zip_size
  zip_size="$(stat -f%z "$zip_path")"

  local feed_path="$case_dir/release.json"
  python3 - "$feed_path" "$tag_version" "$asset_name" "$zip_path" "$zip_size" "$include_asset" <<'PY'
import json, sys

feed_path, tag_version, asset_name, zip_path, zip_size, include_asset = sys.argv[1:]
assets = []
if include_asset == "yes":
    assets.append({
        "name": asset_name,
        "browser_download_url": f"file://{zip_path}",
        "size": int(zip_size),
    })
payload = {
    "tag_name": f"v{tag_version}",
    "html_url": f"https://github.com/Dellingeer1/heavyweight/releases/tag/v{tag_version}",
    "assets": assets,
}
with open(feed_path, "w", encoding="utf-8") as fh:
    json.dump(payload, fh)
PY

  printf '%s\n' "$feed_path"
}

record_pass() {
  local name="$1"
  PASS_COUNT=$((PASS_COUNT + 1))
  printf 'PASS: %s\n' "$name"
}

record_fail() {
  local name="$1"
  local reason="$2"
  FAIL_COUNT=$((FAIL_COUNT + 1))
  printf 'FAIL: %s (%s)\n' "$name" "$reason"
}

run_case_happy() {
  local name="feliz"
  reset_installed_app
  local feed
  feed="$(build_fake_release "happy" "$NEXT_VERSION" "$NEXT_VERSION" "$SIGN_IDENTITY" "" "yes")"

  local out=""
  local rc=0
  out="$(HOME="$TEST_HOME" XDG_CONFIG_HOME="$TEST_HOME/.config" HEAVYWEIGHT_UPDATE_FEED="file://$feed" HEAVYWEIGHT_UPDATE_TARGET="$INSTALLED_APP" "$BIN" update --json)" || rc=$?

  local state
  state="$(json_field "$out" "state" 2>/dev/null || true)"
  local installed_ver
  installed_ver="$(app_version "$INSTALLED_APP")"
  local leftover_staging
  leftover_staging="$(find "$APPS_DIR" -maxdepth 1 -name '.Heavyweight-update-*' -print)"
  local lock_path="$TEST_HOME/.config/heavyweight/update.lock"

  if [ "$rc" -ne 0 ] || [ "$state" != "installed" ]; then
    record_fail "$name" "rc=$rc state=$state out=$out"
  elif [ "$installed_ver" != "$NEXT_VERSION" ]; then
    record_fail "$name" "version=$installed_ver expected=$NEXT_VERSION"
  elif [ -n "$leftover_staging" ]; then
    record_fail "$name" "leftover staging: $leftover_staging"
  elif [ -e "$lock_path" ]; then
    record_fail "$name" "leftover lock: $lock_path"
  else
    record_pass "$name"
  fi
}

run_case_adhoc() {
  local name="ad-hoc"
  reset_installed_app
  local before_ver before_sig
  before_ver="$(app_version "$INSTALLED_APP")"
  before_sig="$(app_signature "$INSTALLED_APP")"

  local feed
  feed="$(build_fake_release "adhoc" "$NEXT_VERSION" "$NEXT_VERSION" "-" "" "yes")"

  local out=""
  local rc=0
  out="$(HOME="$TEST_HOME" XDG_CONFIG_HOME="$TEST_HOME/.config" HEAVYWEIGHT_UPDATE_FEED="file://$feed" HEAVYWEIGHT_UPDATE_TARGET="$INSTALLED_APP" "$BIN" update --json)" || rc=$?

  local state message after_ver after_sig
  state="$(json_field "$out" "state" 2>/dev/null || true)"
  message="$(json_field "$out" "message" 2>/dev/null || true)"
  after_ver="$(app_version "$INSTALLED_APP")"
  after_sig="$(app_signature "$INSTALLED_APP")"
  local expected_msg="La actualización no está firmada igual que esta app; no se instaló."

  if [ "$rc" -eq 0 ] || [ "$state" != "error" ]; then
    record_fail "$name" "rc=$rc state=$state out=$out"
  elif [ "$message" != "$expected_msg" ]; then
    record_fail "$name" "message=$message"
  elif [ "$after_ver" != "$before_ver" ] || [ "$after_sig" != "$before_sig" ]; then
    record_fail "$name" "app modified"
  else
    record_pass "$name"
  fi
}

run_case_bundle_id() {
  local name="bundle ID distinto"
  reset_installed_app
  local before_ver before_sig
  before_ver="$(app_version "$INSTALLED_APP")"
  before_sig="$(app_signature "$INSTALLED_APP")"

  local feed
  feed="$(build_fake_release "bundle-id" "$NEXT_VERSION" "$NEXT_VERSION" "$SIGN_IDENTITY" "io.github.dellingeer1.otra" "yes")"

  local out=""
  local rc=0
  out="$(HOME="$TEST_HOME" XDG_CONFIG_HOME="$TEST_HOME/.config" HEAVYWEIGHT_UPDATE_FEED="file://$feed" HEAVYWEIGHT_UPDATE_TARGET="$INSTALLED_APP" "$BIN" update --json)" || rc=$?

  local state after_ver after_sig
  state="$(json_field "$out" "state" 2>/dev/null || true)"
  after_ver="$(app_version "$INSTALLED_APP")"
  after_sig="$(app_signature "$INSTALLED_APP")"

  if [ "$rc" -eq 0 ] || [ "$state" != "error" ]; then
    record_fail "$name" "rc=$rc state=$state out=$out"
  elif [ "$after_ver" != "$before_ver" ] || [ "$after_sig" != "$before_sig" ]; then
    record_fail "$name" "app modified"
  else
    record_pass "$name"
  fi
}

run_case_version_mismatch() {
  local name="versión anunciada distinta de la del bundle"
  reset_installed_app
  local before_ver before_sig
  before_ver="$(app_version "$INSTALLED_APP")"
  before_sig="$(app_signature "$INSTALLED_APP")"

  local feed
  feed="$(build_fake_release "version-mismatch" "$NEXT_VERSION" "$MISMATCH_VERSION" "$SIGN_IDENTITY" "" "yes")"

  local out=""
  local rc=0
  out="$(HOME="$TEST_HOME" XDG_CONFIG_HOME="$TEST_HOME/.config" HEAVYWEIGHT_UPDATE_FEED="file://$feed" HEAVYWEIGHT_UPDATE_TARGET="$INSTALLED_APP" "$BIN" update --json)" || rc=$?

  local state after_ver after_sig
  state="$(json_field "$out" "state" 2>/dev/null || true)"
  after_ver="$(app_version "$INSTALLED_APP")"
  after_sig="$(app_signature "$INSTALLED_APP")"

  if [ "$rc" -eq 0 ] || [ "$state" != "error" ]; then
    record_fail "$name" "rc=$rc state=$state out=$out"
  elif [ "$after_ver" != "$before_ver" ] || [ "$after_sig" != "$before_sig" ]; then
    record_fail "$name" "app modified"
  else
    record_pass "$name"
  fi
}

run_case_missing_asset() {
  local name="asset ausente"
  reset_installed_app
  local before_ver before_sig
  before_ver="$(app_version "$INSTALLED_APP")"
  before_sig="$(app_signature "$INSTALLED_APP")"

  local feed
  feed="$(build_fake_release "missing-asset" "$NEXT_VERSION" "$NEXT_VERSION" "$SIGN_IDENTITY" "" "no")"

  local out=""
  local rc=0
  out="$(HOME="$TEST_HOME" XDG_CONFIG_HOME="$TEST_HOME/.config" HEAVYWEIGHT_UPDATE_FEED="file://$feed" HEAVYWEIGHT_UPDATE_TARGET="$INSTALLED_APP" "$BIN" update --json)" || rc=$?

  local state after_ver after_sig
  state="$(json_field "$out" "state" 2>/dev/null || true)"
  after_ver="$(app_version "$INSTALLED_APP")"
  after_sig="$(app_signature "$INSTALLED_APP")"

  if [ "$rc" -eq 0 ] || [ "$state" != "error" ]; then
    record_fail "$name" "rc=$rc state=$state out=$out"
  elif [ "$after_ver" != "$before_ver" ] || [ "$after_sig" != "$before_sig" ]; then
    record_fail "$name" "app modified"
  else
    record_pass "$name"
  fi
}

run_case_up_to_date() {
  local name="al día"
  reset_installed_app
  local feed
  feed="$(build_fake_release "up-to-date" "$CURRENT_VERSION" "$CURRENT_VERSION" "$SIGN_IDENTITY" "" "yes")"

  local out=""
  local rc=0
  out="$(HOME="$TEST_HOME" XDG_CONFIG_HOME="$TEST_HOME/.config" HEAVYWEIGHT_UPDATE_FEED="file://$feed" HEAVYWEIGHT_UPDATE_TARGET="$INSTALLED_APP" "$BIN" update --check --json)" || rc=$?

  local state
  state="$(json_field "$out" "state" 2>/dev/null || true)"

  if [ "$rc" -ne 0 ] || [ "$state" != "up_to_date" ]; then
    record_fail "$name" "rc=$rc state=$state out=$out"
  else
    record_pass "$name"
  fi
}

run_case_no_target() {
  local name="sin destino"
  reset_installed_app
  local feed
  feed="$(build_fake_release "no-target" "$NEXT_VERSION" "$NEXT_VERSION" "$SIGN_IDENTITY" "" "yes")"

  local out=""
  local rc=0
  out="$(env -u HEAVYWEIGHT_UPDATE_TARGET HOME="$TEST_HOME" XDG_CONFIG_HOME="$TEST_HOME/.config" HEAVYWEIGHT_UPDATE_FEED="file://$feed" "$BIN" update --json)" || rc=$?

  local state message
  state="$(json_field "$out" "state" 2>/dev/null || true)"
  message="$(json_field "$out" "message" 2>/dev/null || true)"
  local expected_msg="Solo se puede actualizar la app instalada."

  if [ "$rc" -eq 0 ] || [ "$state" != "error" ]; then
    record_fail "$name" "rc=$rc state=$state out=$out"
  elif [ "$message" != "$expected_msg" ]; then
    record_fail "$name" "message=$message"
  else
    record_pass "$name"
  fi
}

run_case_happy
run_case_adhoc
run_case_bundle_id
run_case_version_mismatch
run_case_missing_asset
run_case_up_to_date
run_case_no_target

printf 'Resumen: %d PASS, %d FAIL\n' "$PASS_COUNT" "$FAIL_COUNT"
[ "$FAIL_COUNT" -eq 0 ]

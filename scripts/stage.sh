#!/usr/bin/env bash
# Builds the plugin and copies only its package files into a stage directory that the IDE links,
# so edits and builds in the worktree no longer reload the linked plugin (OpenIDEA reloads a linked
# plugin on any change in the linked folder, which drops its run operations).
#
# Everything is copied to a temporary directory next to the stage directory first, then swapped
# into it by renames, so the IDE sees one change. Override the target with RCM_STAGE_DIR.
#
# Safety: the stage directory must be missing, empty, or an earlier stage of this plugin (its
# plugin.toml has `id = "bigbasti.run-config-manager"`). It may not contain the worktree or lie
# inside it. Anything else is refused before anything is built, created or deleted.
set -euo pipefail
export PATH="$HOME/.cargo/bin:$PATH"
PLUGIN_ID="bigbasti.run-config-manager"
src="$(cd "$(dirname "$0")/.." && pwd -P)"
raw="${RCM_STAGE_DIR:-$HOME/.rcm-openidea-dev/$PLUGIN_ID}"

refuse() {
  echo "stage.sh: refusing stage dir '$raw': $1" >&2
  exit 1
}

[ -n "$raw" ] || refuse "empty path"
# Canonical path (symlinks and `..` resolved) without GNU realpath: an existing directory through
# `cd … && pwd -P`, a missing one through its nearest existing ancestor.
canonical() {
  local path="$1" rest=""
  while [ ! -d "$path" ]; do
    [ -e "$path" ] && return 1 # exists but is not a directory
    case "$(basename "$path")" in . | ..) return 1 ;; esac
    rest="/$(basename "$path")$rest"
    path="$(dirname "$path")"
  done
  local base
  base="$(cd "$path" && pwd -P)" || return 1
  [ "$base" = "/" ] && base=""
  printf '%s%s\n' "$base" "$rest"
}
dest="$(canonical "$raw")" || refuse "not a directory"
case "$dest" in
  "" | "/") refuse "the filesystem root" ;;
esac
case "$dest/" in
  "$src/"*) refuse "inside the worktree $src" ;;
esac
case "$src/" in
  "$dest/"*) refuse "it contains the worktree $src" ;;
esac
if [ -d "$dest" ]; then
  if [ -n "$(ls -A "$dest")" ]; then
    grep -Eq "^id[[:space:]]*=[[:space:]]*\"$PLUGIN_ID\"" "$dest/plugin.toml" 2>/dev/null \
      || refuse "not empty and not an earlier stage of $PLUGIN_ID (no matching plugin.toml)"
  fi
fi

"$src/build.sh"

parent="$(dirname "$dest")"
mkdir -p "$parent"
tmp="$(mktemp -d "$parent/.rcm-stage.XXXXXX")"
trap 'rm -rf "$tmp"' EXIT
mkdir -p "$tmp/dist"

cp "$src/plugin.toml" "$tmp/"
cp "$src/dist/plugin.wasm" "$tmp/dist/"
cp -R "$src/web" "$tmp/web"
cp -R "$src/icons" "$tmp/icons"
for f in icon.svg LICENSE README.md; do
  if [ -f "$src/$f" ]; then cp "$src/$f" "$tmp/"; fi
done
if [ -d "$src/locales" ]; then cp -R "$src/locales" "$tmp/locales"; fi

# Swap: the stage directory itself stays (the IDE's watch is on it); its entries are replaced by
# renames from the staged copy, which the watcher coalesces into one change. Only reached for a
# missing, empty or own stage directory (checked above).
mkdir -p "$dest"
for entry in "$dest"/* "$dest"/.[!.]* "$dest"/..?*; do
  [ -e "$entry" ] || [ -L "$entry" ] || continue
  name="$(basename "$entry")"
  [ -e "$tmp/$name" ] || rm -rf "$entry"
done
for entry in "$tmp"/*; do
  name="$(basename "$entry")"
  rm -rf "${dest:?}/$name"
  mv "$entry" "$dest/$name"
done
echo "staged into $dest"

#!/usr/bin/env bash
# Builds the plugin and copies only its package files into a stage directory that the IDE links,
# so edits and builds in the worktree no longer reload the linked plugin (OpenIDEA reloads a linked
# plugin on any change in the linked folder, which drops its run operations).
#
# Everything is copied to `<dir>.tmp` first, then swapped into the stage directory by renames, so
# the IDE sees one change. Override the target with RCM_STAGE_DIR.
set -euo pipefail
export PATH="$HOME/.cargo/bin:$PATH"
src="$(cd "$(dirname "$0")/.." && pwd)"
dest="${RCM_STAGE_DIR:-$HOME/.rcm-openidea-dev/bigbasti.run-config-manager}"
dest="${dest%/}"
case "$dest" in
  "" | "/" | "$src" | "$src"/*) echo "stage.sh: refusing stage dir '$dest'" >&2; exit 1 ;;
esac

"$src/build.sh"

tmp="$dest.tmp"
rm -rf "$tmp"
mkdir -p "$tmp/dist"

cp "$src/plugin.toml" "$tmp/"
cp "$src/dist/plugin.wasm" "$tmp/dist/"
cp -R "$src/web" "$tmp/web"
cp -R "$src/icons" "$tmp/icons"
for f in icon.svg LICENSE README.md; do
  [ -f "$src/$f" ] && cp "$src/$f" "$tmp/"
done
[ -d "$src/locales" ] && cp -R "$src/locales" "$tmp/locales"

# Swap: the stage directory itself stays (the IDE's watch is on it); its entries are replaced by
# renames from the staged copy, which the watcher coalesces into one change.
mkdir -p "$dest"
for entry in "$dest"/* "$dest"/.[!.]*; do
  [ -e "$entry" ] || continue
  name="$(basename "$entry")"
  [ -e "$tmp/$name" ] || rm -rf "$entry"
done
for entry in "$tmp"/*; do
  name="$(basename "$entry")"
  rm -rf "$dest/$name"
  mv "$entry" "$dest/$name"
done
rm -rf "$tmp"
echo "staged into $dest"

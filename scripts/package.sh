#!/usr/bin/env bash
# Builds the plugin and packs it into an unsigned `<id>-<version>.oiplugin` in dist-pkg/ (git-ignored).
# Nothing is signed, published or installed: install the file from Settings > Plugins > gear >
# "Install Plugin from Package File...".
set -euo pipefail
export PATH="$HOME/.cargo/bin:$PATH"
cd "$(dirname "$0")/.."
./build.sh
mkdir -p dist-pkg
rm -f dist-pkg/*.oiplugin
openidea-plugin pack . --out "dist-pkg/$(sed -n 's/^id = "\(.*\)"/\1/p' plugin.toml | head -1)-$(sed -n 's/^version = "\(.*\)"/\1/p' plugin.toml | head -1).oiplugin"
openidea-plugin check dist-pkg/*.oiplugin
ls -l dist-pkg

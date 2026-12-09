#!/usr/bin/env bash
set -euo pipefail
export PATH="$HOME/.cargo/bin:$PATH"
cd "$(dirname "$0")"
if [ -d web-src ]; then
  (cd web-src && pnpm install && pnpm build)
fi
openidea-plugin build

#!/usr/bin/env bash
# The phone bundle carries no simulation code (DESIGN.md §5, §8). `rand` is
# the tracer: `Simulatable` needs it, and nothing else in the demo does
# (aimdb's `make check-no-sim` uses the same tracer). live-web, the
# computer page's bundle, enables contracts-r3/simulatable; node-web must
# not, directly or through any dependency.
#
# Prints node-web's dependency graph for the browser and fails if any
# version of `rand` is in it. As a control, the same check must find
# `rand` in live-web's graph, or the tracer would prove nothing.
set -euo pipefail
cd "$(dirname "$0")/.."
deps() {
  cargo tree --locked -p "$1" --target wasm32-unknown-unknown -e normal,build \
    --prefix none --format '{p}' | awk '{print $1}' | sort -u
}
if ! deps live-web | grep -qx rand; then
  echo "check-no-sim: rand not found in live-web: the tracer is broken" >&2
  exit 1
fi
if deps node-web | grep -qx rand; then
  echo "check-no-sim: node-web (the phone bundle) depends on rand:" >&2
  cargo tree --locked -p node-web --target wasm32-unknown-unknown -e normal,build -i rand >&2 || true
  exit 1
fi
echo "check-no-sim: node-web carries no simulation code (no rand)"

#!/usr/bin/env bash
# Idempotent post-create setup for the dev container.
set -euo pipefail

cd "$(dirname "$0")/.."

# target/ may be a named volume owned by root
if [ -d target ]; then
    sudo chown -R "$(id -u):$(id -g)" target
fi

rustup show

if [ ! -d .venv ]; then
    python3 -m venv .venv
fi
TORCH_INDEX_URL="${TORCH_INDEX_URL:-https://download.pytorch.org/whl/cpu}"
.venv/bin/pip install --quiet --upgrade pip
.venv/bin/pip install --quiet numpy pytest onnx
.venv/bin/pip install --quiet torch --index-url "$TORCH_INDEX_URL"
for d in training tools/collector; do
    if [ -d "$d" ]; then
        .venv/bin/pip install --quiet -e "$d"
    fi
done

cargo fetch
.venv/bin/python tools/reference/dsp_ref.py --check

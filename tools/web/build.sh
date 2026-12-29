#!/usr/bin/env bash
# Builds the wasm decoder for the browser (M13, T13.7).
#
#   tools/web/build.sh            both variants: web/dist/pkg (baseline) and web/dist/pkg-simd (+simd128)
#   tools/web/build.sh baseline   only the baseline
#   tools/web/build.sh simd       only the SIMD variant
#   SCP_SOURCE=site tools/web/build.sh
#                                 the callsign book from the Super Check Partial site instead of
#                                 databases/MASTER.SCP (tools/scp/update.py, cached in data/scp/,
#                                 at most one check per 24 h; the build stops if the download fails)
#   SCP_SOURCE=repo tools/web/build.sh
#                                 the callsign book from databases/MASTER.SCP (the pinned copy); the
#                                 build stops if the file is not there
#   tools/web/build.sh            without SCP_SOURCE: databases/MASTER.SCP when it is there, else the site
#                                 (a public tree has no databases/MASTER.SCP)
#
# Needs: rustup target wasm32-unknown-unknown and `cargo install wasm-bindgen-cli --version <the
# version of the wasm-bindgen crate in Cargo.lock> --locked`. No wasm-opt, no npm.
set -euo pipefail

cd "$(dirname "$0")/../.."
which="${1:-both}"
case "$which" in both | baseline | simd) ;; *) echo "usage: $0 [both|baseline|simd]" >&2; exit 2 ;; esac
if [ -n "${SCP_SOURCE:-}" ]; then
  scp_source="$SCP_SOURCE"
elif [ -f databases/MASTER.SCP ]; then
  scp_source=repo
else
  scp_source=site
fi
case "$scp_source" in repo | site) ;; *) echo "SCP_SOURCE must be repo or site" >&2; exit 2 ;; esac
if [ "$scp_source" = repo ] && [ ! -f databases/MASTER.SCP ]; then
  echo "SCP_SOURCE=repo, but databases/MASTER.SCP is not there: place the file at databases/MASTER.SCP, or use SCP_SOURCE=site (it downloads the file with: python3 tools/scp/update.py fetch --name MASTER.SCP --out data/scp/MASTER.SCP)" >&2
  exit 1
fi

# the CLI must be exactly the version of the crate (the generated glue and the wasm must agree)
lock_version="$(awk '/^name = "wasm-bindgen"$/ {getline; gsub(/[^0-9.]/, "", $0); print; exit}' Cargo.lock)"
if ! command -v wasm-bindgen >/dev/null; then
  echo "wasm-bindgen CLI not found: cargo install wasm-bindgen-cli --version ${lock_version} --locked" >&2
  exit 1
fi
cli_version="$(wasm-bindgen --version | awk '{print $2}')"
if [ "$lock_version" != "$cli_version" ]; then
  echo "wasm-bindgen CLI is ${cli_version} but Cargo.lock has the crate ${lock_version}:" >&2
  echo "  cargo install wasm-bindgen-cli --version ${lock_version} --locked --force" >&2
  exit 1
fi

# no debug info and no name section: a smaller file (the build does not need either)
export CARGO_PROFILE_DIST_STRIP=symbols

build() { # name, rustflags, target dir
  local name="$1" flags="$2" target_dir="$3"
  echo "== building $name"
  CARGO_TARGET_DIR="$target_dir" RUSTFLAGS="$flags" \
    cargo build -p cw-web --target wasm32-unknown-unknown --profile dist --locked
  rm -rf "web/dist/$name"
  mkdir -p "web/dist/$name"
  # (with strip the target_features section is gone and wasm-bindgen says so; nothing depends on it)
  wasm-bindgen --target web --no-typescript --out-name cw_web --out-dir "web/dist/$name" \
    "$target_dir/wasm32-unknown-unknown/dist/cw_web.wasm" 2>&1 | grep -v "target_features" || true
  ls -l "web/dist/$name/cw_web_bg.wasm"
}

# the default model of the page: the one place that names it (build-id.js passes it on to the
# service worker and the decoder worker)
MODEL=cw-v1-s-v7
# the language model of the "revise as it goes" configuration, on by default (T48.10, T48.13); the page names the same file
ROLLING_LM=lm-ragchew-open-v2.json
# the one of the conversations that are not in English (T74.5); the page fetches it when it hears one, and works without it
FOREIGN_LM=lm-ragchew-foreign-v2.json

# the default model, next to the wasm (the page fetches it; nothing is embedded in the wasm)
copy_models() {
  # the models come from the zip of the public repository when models/ has no unpacked copy, or one of a zip from before T48.13
  # (without $ROLLING_LM); the files that are there already stay as they are
  if { [ ! -f "models/$MODEL/model.json" ] || [ ! -f "models/$ROLLING_LM" ]; } && [ -f models/v7/modern-cw-model-v7.zip ]; then
    python3 tools/models/unpack.py
  fi
  if [ ! -f "models/$MODEL/model.json" ]; then
    echo "models/$MODEL/model.json is missing: models/$MODEL is part of the repository (git pull) (or unpack the zip: python3 tools/models/unpack.py; docs/models.md)" >&2
    exit 1
  fi
  if [ ! -f "models/$ROLLING_LM" ]; then
    echo "models/$ROLLING_LM is missing: it is part of the repository (git pull), or of the model zip models/v7/modern-cw-model-v7.zip since T48.13 (an older zip does not have it)" >&2
    exit 1
  fi
  rm -rf web/dist/models
  mkdir -p "web/dist/models/$MODEL"
  cp "models/$MODEL/model.json" "models/$MODEL/model-stream.onnx" "web/dist/models/$MODEL/"
  cp models/lm-v1.json web/dist/models/
  cp "models/$ROLLING_LM" web/dist/models/
  if [ -f "models/$FOREIGN_LM" ]; then
    cp "models/$FOREIGN_LM" web/dist/models/
  else
    echo "note: models/$FOREIGN_LM is missing (a model zip from before T74.5 does not have it): every conversation is read as an English one" >&2
  fi
  # context data for the local copy of the page (public lists kept in databases/; check their
  # licences before the page is published anywhere: databases/cty-LICENSE.txt)
  # the contest catalogue and the exchange lists it names (T18.6)
  rm -rf web/dist/contests
  mkdir -p web/dist/contests
  cp contests/contests.json web/dist/contests/
  cp -r contests/lists web/dist/contests/
  rm -rf web/dist/data
  mkdir -p web/dist/data
  # scowl-60.txt, its licence and cw-abbrev.txt: the word lists of the "revise as it goes" configuration (T48.10)
  for f in MASTER.SCP active-calls.txt cty.dat cty-LICENSE.txt scowl-60.txt scowl-LICENSE.txt cw-abbrev.txt; do
    [ -f "databases/$f" ] && cp "databases/$f" web/dist/data/ || true
  done
  if [ "$scp_source" = site ]; then
    # serving this copy from a public server redistributes the file
    python3 tools/scp/update.py fetch --name MASTER.SCP --out data/scp/MASTER.SCP
    cp data/scp/MASTER.SCP web/dist/data/MASTER.SCP
  fi
}

[ "$which" != simd ] && build pkg "" target
[ "$which" != baseline ] && build pkg-simd "-C target-feature=+simd128" target/wasm-simd
copy_models

# the build id names the cache of the service worker: the commit, and for a tree with changes in
# the sources also a hash of the web files and the wasm, so a development build never reuses an old cache
commit="$(git rev-parse --short HEAD 2>/dev/null || echo unknown)"
if [ -n "$(git status --porcelain -- crates web tools Cargo.toml Cargo.lock 2>/dev/null)" ]; then
  tree="$( (cat web/*.js web/*.html web/*.css web/manifest.webmanifest; cat web/dist/pkg*/cw_web_bg.wasm) | sha256sum | cut -c1-8)"
  commit="${commit}-${tree}"
fi
# a callsign book from the site is not in git: its hash goes into the build id, so the service
# worker does not keep serving an older copy from the cache of the same commit
if [ "$scp_source" = site ]; then
  commit="${commit}-scp$(sha256sum web/dist/data/MASTER.SCP | cut -c1-8)"
fi
printf "self.CW_BUILD = '%s';\nself.CW_MODEL = '%s';\n" "$commit" "$MODEL" > web/dist/build-id.js
# the hashes of the files of the context: the service worker of the next build copies those that did not change from the cache of this one (T67.39)
(cd web && for f in dist/models/lm-v1.json "dist/models/$ROLLING_LM" dist/data/scowl-60.txt dist/data/cw-abbrev.txt dist/data/MASTER.SCP dist/data/active-calls.txt; do
  if [ -f "$f" ]; then sha256sum "$f"; fi
done) | awk 'BEGIN { printf "self.CW_FILES = {" } { printf "%s\"%s\": \"%s\"", (NR > 1 ? ", " : " "), $2, $1 } END { print " };" }' >> web/dist/build-id.js
echo "build id: $commit, model: $MODEL, callsign book: $scp_source"
echo "done: web/dist"

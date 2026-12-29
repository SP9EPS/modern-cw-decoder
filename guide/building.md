# Building

[Back to the README](../README.md)

Everything here is built from source with the stable Rust toolchain (pinned by `rust-toolchain.toml`). Two files
are not stored as source:

- **The model.** It ships as `models/v7/modern-cw-model-v7.zip` with `models/v7/SHA256SUMS.txt`. Unpack it once;
  the script checks the checksums and refuses unsafe paths:
  ```
  python3 tools/models/unpack.py
  ```
  This creates `models/cw-v1-s-v7/` (the default model), `models/cw-v1-s-v6/` (the older model that some tests are anchored on) and the language model files `models/lm-*.json`. The tests need them and stop
  with a message if they are missing.
- **The callsign database** `MASTER.SCP` from [Super Check Partial](https://supercheckpartial.com). It is
  downloaded when needed (at most one check per 24 hours) into `data/scp/MASTER.SCP`:
  ```
  python3 tools/scp/update.py fetch --name MASTER.SCP --out data/scp/MASTER.SCP
  ```
  The Windows package script and the web build do this for you. Without the file the decoder still works, but
  callsign checks (the √ and ≈ marks) are off, and the program says why. A few tests of the workspace
  (`cw-cli` `perf`, `cw-iq` `job` and `layer`) read it from `databases/MASTER.SCP`, so before `cargo test --workspace`
  also copy it there (`databases/MASTER.SCP` is ignored by git):
  ```
  cp data/scp/MASTER.SCP databases/MASTER.SCP
  ```

Python 3 with only its standard library is enough for both scripts.

## Desktop app for Windows

One-time set-up on Windows:

1. **Build Tools for Visual Studio 2022** with the "Desktop development with C++" workload (the MSVC compiler, linker and CMake).
2. **Rust** from [rustup.rs](https://rustup.rs) with the default settings (`stable-x86_64-pc-windows-msvc`).
3. **Git**, **Python 3** and **PowerShell 7**.

Then, in the repository folder (PowerShell):

```powershell
python tools\models\unpack.py
cargo build --profile dist -p cw-app -p cw-cli --features cw-cli/audio
.\target\dist\cw-cli.exe selftest --model models\cw-v1-s-v7
pwsh -File tools\package-windows.ps1
```

The `dist` profile is the one for programs you hand to people (with link-time optimization); `--release` builds
faster and decodes the same, and is meant for day-to-day work. The package script collects `cw-app.exe`,
`cw-cli.exe`, the model and the data files into `modern-cw-decoder-<version>-windows-x64\` and a ZIP of the same name, then
unpacks the zip into an empty folder and runs the self-tests from there (`docs\SELFTEST.txt`).
It also makes `modern-cw-decoder-<version>-windows-x64-sdr.zip` (the same program with the SDR libraries) and
`modern-cw-decoder-<version>-windows-x64-web-bridge.zip` (only the bridge for the web page):
[which file is for whom](sdr.md#which-windows-file), [what is inside](../tools/windows-sdr.md).

`<version>` is the version of `Cargo.toml`. Start `cw-app.exe` from that folder.

### Command-line tool

`cw-cli` decodes WAV files and live input from the command line, and runs the quality checks:

```
cw-cli decode recording.wav --decoder neural
cw-cli listen --decoder neural                       # live sound card input (needs the "audio" feature)
cw-cli decode recording.wav --decoder neural --tnc-port COM16
cw-cli selftest --model models/cw-v1-s-v7
cw-cli --help
```

`cw-cli` uses the classic decoder unless you pass `--decoder neural` (the model folder defaults to
`models/cw-v1-s-v7`). It writes the first reading, letter by letter. For the text that the programs show at the end, with context and the
[second opinion](features.md#second-opinion), add:

```
cw-cli decode recording.wav --decoder neural --context --lm models/lm-v1.json --scp data/scp/MASTER.SCP --second-lm models/lm-v1.json
```

(In the folder of the package the list of callsigns is `data/MASTER.SCP`.) After a contest `cw-cli log-check` compares your log with what was
read: [Check your log after the contest](features.md#check-your-log-after-the-contest).

## Web version

Needs Rust, the WebAssembly target, the `wasm-bindgen` command line tool in the same version as the `wasm-bindgen`
crate in `Cargo.lock`, Node.js (only for the local server) and Python 3. No npm packages and no bundler.

```
rustup target add wasm32-unknown-unknown
cargo install wasm-bindgen-cli --version <version from Cargo.lock> --locked
python3 tools/models/unpack.py
bash tools/web/build.sh          # builds web/dist/ (two variants: with and without WebAssembly SIMD)
node tools/web/serve.mjs         # http://localhost:8080/
```

Open `http://localhost:8080/` in Chrome or Edge. The microphone and Web Serial need a secure context: `localhost`
counts as one; from another computer the page must be served over HTTPS.

## Linux

The code builds and the tests run on Linux (Ubuntu 24.04 was used). The desktop app needs these libraries:

```
sudo apt-get install -y libasound2-dev libxkbcommon-dev libwayland-dev libx11-dev libxcursor-dev libxi-dev \
    libxrandr-dev libgl1-mesa-dev libfontconfig1-dev
```

Linux is not an official platform: live audio there has not been tested. The repository also has a dev container
(`.devcontainer/`) with everything installed.

## SDR receiver helper (`cw-sdr-soapy`)

`tools\package-windows.ps1` builds the helper `cw-sdr-soapy.exe` against the pinned SoapySDR build from `tools\build-windows-sdr.ps1`.
`-SkipSdr` builds only the standard package and omits the helper:

```
pwsh -File tools\package-windows.ps1 -SkipSdr
```

A plain `cargo build` of the workspace does not need SoapySDR: without the `soapy` feature the crate builds as a stub that
receives nothing (`--version` says "stub"). To build the helper by hand:

```
cargo build --profile dist -p cw-sdr-soapy --features soapy
target\dist\cw-sdr-soapy.exe --version
```

`--version` must say "with SoapySDR". Put it into the folder `sdr` beside `cw-app.exe` and `cw-cli.exe`. A helper built by hand needs SoapySDR and the module of your receiver on the computer; the two SDR packages
have them inside. See [SDR](sdr.md).

## Checks

Before a pull request, run the checks for what you changed:

```
cargo fmt --all
cargo clippy --workspace --all-targets -- -D warnings
cargo test --workspace
```

If you changed anything that affects decoding (signal processing, the engine, the decoders, the context or the
model), also run the quality gates. They compare the decoder with stored results and must pass:

```
cargo run --release -p cw-cli -- gate --baseline testdata/gates/classic.json
cargo run --release -p cw-cli -- gate --decoder neural --model models/cw-v1-s-v7 --baseline testdata/gates/cw-v1-s-v7.json
cargo run --release -p cw-cli -- selftest --model models/cw-v1-s-v7
python3 tools/reference/dsp_ref.py --check      # after a change in cw-dsp
```

For the web version (`web/`, `crates/cw-web`): `cargo build --release -p cw-cli` (the radio, SDR and spots bridge tests
use it; without it `test-all.sh` prints them as `SKIP`), `bash tools/web/build.sh`, then `bash tools/web/test-all.sh`
(browser tests with Playwright and Chromium). The tests `require('playwright')` and the repository has no `package.json`,
so install it outside the repository once and point `NODE_PATH` at it (in Git Bash, with a Windows-style path):

```
npm install --prefix ~/playwright playwright@1
~/playwright/node_modules/.bin/playwright install chromium
export NODE_PATH=~/playwright/node_modules      # Git Bash on Windows: export NODE_PATH=/c/Users/<you>/playwright/node_modules
```

The checks of the layout are written for the font Noto Sans (on Debian and Ubuntu the package `fonts-noto-core`). With a wider
font, such as DejaVu Sans, a few of them fail although the page works; `test-all.sh` says so at the end.

Changes to the user interface go into both the desktop app and the web version, with the same layout and wording.

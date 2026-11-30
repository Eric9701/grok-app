#!/usr/bin/env bash
# Build a headless Tabularis and copy it into src-tauri/resources/tabularis
# before `tauri build`. The installer and the in-app updater only ship files
# that are in that directory at package time.
set -euo pipefail

ROOT="$(cd "$(dirname "$0")/.." && pwd)"
REF="${TABULARIS_REF:-feat-atlas}"
REPO="${TABULARIS_REPO:-https://github.com/Eric9701/tabularis.git}"
SRC="${TABULARIS_SRC:-${RUNNER_TEMP:-/tmp}/tabularis-src}"
DEST="$ROOT/src-tauri/resources/tabularis"

case "${RUNNER_OS:-}$(uname -s)" in
  Windows* | MINGW* | MSYS* | CYGWIN*)
    NAME="tabularis.exe"
    ;;
  *)
    NAME="tabularis"
    ;;
esac

# Git for Windows puts /usr/bin/perl first. OpenSSL's Configure needs
# Locale::Maketext::Simple, which that stub perl does not ship.
if [[ "${RUNNER_OS:-}" == "Windows" ]]; then
  strawberry="/c/Strawberry/perl/bin"
  if [[ ! -x "$strawberry/perl.exe" && ! -x "$strawberry/perl" ]]; then
    echo "error: Strawberry Perl is required at C:\\Strawberry\\perl\\bin" >&2
    exit 1
  fi
  export PATH="$strawberry:$PATH"
  hash -r
  echo "Strawberry Perl is present; Windows cargo runs from cmd after vcvars64"
fi

mkdir -p "$DEST"

if [[ ! -d "$SRC/.git" ]]; then
  echo "cloning $REPO @ $REF"
  # actions/checkout installs a credential helper and an Authorization header
  # for this repository only. Reusing them against Tabularis makes Git ask for
  # a username, and the Windows runner has no /dev/tty.
  export GIT_TERMINAL_PROMPT=0
  export GCM_INTERACTIVE=Never
  clone_args=(-c credential.helper= -c "http.https://github.com/.extraheader=")
  if [[ -n "${TABULARIS_TOKEN:-}" ]]; then
    clone_args+=(-c "http.https://github.com/.extraheader=AUTHORIZATION: bearer ${TABULARIS_TOKEN}")
  fi
  if ! git "${clone_args[@]}" clone --depth 1 --branch "$REF" "$REPO" "$SRC"; then
    echo "error: could not clone $REPO @ $REF" >&2
    echo "The workflow token cannot read another repository. If Tabularis is private, add a PAT secret named TABULARIS_TOKEN with contents read access to that repo." >&2
    exit 1
  fi
fi

echo "building Tabularis web UI"
(
  cd "$SRC"
  case "${NODE_OPTIONS:-}" in
    *max-old-space-size*) ;;
    *) export NODE_OPTIONS="${NODE_OPTIONS:+$NODE_OPTIONS }--max-old-space-size=6144" ;;
  esac
  echo "NODE_OPTIONS=$NODE_OPTIONS"
  export COREPACK_ENABLE_DOWNLOAD_PROMPT=0
  corepack enable
  corepack prepare pnpm@10.30.3 --activate
  pnpm install --frozen-lockfile
  pnpm build
)

echo "building headless Tabularis (${CARGO_TARGET:-host})"
if [[ "${RUNNER_OS:-}" == "Windows" ]]; then
  # cargo must be a Windows process. From Git Bash, "perl" is /usr/bin/perl.
  powershell.exe -NoProfile -ExecutionPolicy Bypass \
    -File "$ROOT/scripts/build-tabularis-windows.ps1" \
    -Src "$SRC" -Dest "$DEST"
else
  (
    cd "$SRC/src-tauri"
    args=(--release --locked --no-default-features --features embed-web-ui)
    out="target/release/$NAME"
    if [[ -n "${CARGO_TARGET:-}" ]]; then
      rustup target add "$CARGO_TARGET"
      args+=(--target "$CARGO_TARGET")
      out="target/${CARGO_TARGET}/release/$NAME"
    fi
    cargo build "${args[@]}"
    if [[ ! -f "$out" ]]; then
      echo "error: Tabularis binary missing at $PWD/$out" >&2
      exit 1
    fi
    cp -f "$out" "$DEST/$NAME"
  )
fi

bytes="$(wc -c < "$DEST/$NAME" | tr -d ' ')"
if [[ "$bytes" -lt 1000000 ]]; then
  echo "error: $DEST/$NAME is only $bytes bytes" >&2
  exit 1
fi
echo "staged $DEST/$NAME ($bytes bytes)"

#!/usr/bin/env bash
# Install only for the current user. Never copy a profile or a credentials file.
set -euo pipefail
umask 077
cd "$(dirname "$0")"
browser=0
bundle=0
for option in "$@"; do
  case "$option" in
    --with-browser) browser=1 ;;
    --bundle-rust) bundle=1 ;;
    --help|-h) echo 'Usage: ./install.sh [--with-browser] [--bundle-rust]'; exit 0 ;;
    *) echo 'Unknown option. Run ./install.sh --help.' >&2; exit 2 ;;
  esac
done
case "$(uname -s)" in
  Darwin) test -x /usr/bin/sandbox-exec && xcrun --find git >/dev/null || {
    echo 'Install the command line tools and verify sandbox-exec.' >&2; exit 1; } ;;
  Linux) test -x /usr/bin/bwrap && test -x /usr/bin/systemd-run && test "$(id -u)" != 0 || {
    echo 'Use a non-root user with bubblewrap and a systemd user manager.' >&2; exit 1; } ;;
  *) echo 'This sandbox supports macOS and Linux.' >&2; exit 1 ;;
esac

bin="$HOME/.local/bin"
state="$HOME/.local/share/kea"
# Retain absolute workspace bindings and credentials in an existing profile.
if [[ ! -e "$state" && -d "$HOME/.local/share/fde-agent" ]]; then
  state="$HOME/.local/share/fde-agent"
fi
runtime="$state/runtime"
if [[ ! -x "$(command -v cargo || true)" && -x "$runtime/rust/bin/cargo" ]];then
  export PATH="$runtime/rust/bin:$PATH"
fi
command -v cargo >/dev/null || { echo 'Install a current Rust toolchain with cargo.' >&2; exit 1; }
for dir in "$state" "$runtime" "$runtime/bin"; do
  if [[ -L "$dir" || ( -e "$dir" && ! -O "$dir" ) ]]; then
    echo 'Check ownership of the private runtime directory.' >&2
    exit 1
  fi
  mkdir -p "$dir"
  chmod 700 "$dir"
done
mkdir -p "$bin"
build_dir="$PWD/target"
cargo build --release --locked --target-dir "$build_dir"
stage=$(mktemp -d "$runtime/.install-XXXXXXXX")
binary=$(mktemp "$bin/.kea-XXXXXXXX")
trap 'rm -rf -- "$stage"; rm -f -- "$binary"' EXIT

replace_dir() {
  local name=$1
  if [[ -e "$runtime/$name" ]]; then mv "$runtime/$name" "$stage/$name.previous"; fi
  if ! mv "$stage/$name" "$runtime/$name"; then
    if [[ -d "$stage/$name.previous" ]]; then mv "$stage/$name.previous" "$runtime/$name"; fi
    exit 1
  fi
}
if (( bundle )); then
  root=$(rustc --print sysroot)
  if [[ "$root" != "$runtime/rust" ]]; then
    case "$root" in ''|/|/opt|/opt/homebrew|/usr|/usr/local|"$HOME"|"$state"|"$runtime")
       echo 'Bundle only a dedicated Rust toolchain. Otherwise omit --bundle-rust.' >&2; exit 1 ;;
    esac
    test -x "$root/bin/rustc" && test -d "$root/lib/rustlib" || exit 1
    mkdir "$stage/rust"
    for folder in bin lib libexec etc share; do
      if [[ -d "$root/$folder" ]]; then cp -R "$root/$folder" "$stage/rust/"; fi
    done
    "$stage/rust/bin/rustc" --version
    replace_dir rust
  fi
fi
if [[ "$(uname -s)" == Darwin ]]; then
  xcrun swiftc -O -file-prefix-map "$PWD=." src/agent/sandbox/computer/macOS/*.swift -o "$stage/kea-input"
  printf '%s\n' '{"action":"status"}' | "$stage/kea-input" >/dev/null
  install -m 700 "$stage/kea-input" "$runtime/bin/.kea-input-$$"
  mv -f "$runtime/bin/.kea-input-$$" "$runtime/bin/kea-input"
fi
if (( browser )); then
  command -v node >/dev/null && command -v npm >/dev/null || {
    echo 'The browser extension needs Node.js and npm.' >&2; exit 1; }
  install -m 700 "$(node -p 'process.execPath')" "$stage/node"
  mkdir "$stage/web"
  cp web/package.json web/package-lock.json "$stage/web/"
  npm ci --prefix "$stage/web" --ignore-scripts --no-audit --no-fund
  case "$(uname -s)" in
    Darwin)
      PLAYWRIGHT_BROWSERS_PATH="$runtime/browsers" "$stage/node" \
        "$stage/web/node_modules/playwright-core/cli.js" install --only-shell --no-remove chromium ;;
    Linux)
      if [[ ! -x /usr/lib/chromium/chromium-headless-shell ]]; then
        echo 'Install chromium-headless-shell in /usr/lib/chromium before enabling the browser.' >&2; exit 1
      fi ;;
  esac
  replace_dir web
  mv -f "$stage/node" "$runtime/bin/node"
fi
install -m 700 "$build_dir/release/kea" "$binary"
mv -f "$binary" "$bin/kea"
"$bin/kea" --version
printf 'Installed %s\n' "$bin/kea"
case ":$PATH:" in *":$bin:"*) ;; *) printf 'Add %s to PATH.\n' "$bin" ;; esac
printf 'Run kea or kea web. Use kea init to change provider settings.\n'

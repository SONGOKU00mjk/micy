#!/usr/bin/env bash
# Micy installer — builds the app from source and installs it for the current
# user. Safe to re-run: it upgrades in place.
#
#   curl -fsSL https://raw.githubusercontent.com/SONGOKU00mjk/micy/main/install.sh | bash
#   ./install.sh              # from a checkout
#   ./install.sh --uninstall  # remove installed files
#   PREFIX=/usr/local ./install.sh

set -euo pipefail

REPO="SONGOKU00mjk/micy"
BRANCH="${MICY_BRANCH:-main}"
PREFIX="${PREFIX:-$HOME/.local}"
BINDIR="$PREFIX/bin"
DATA_HOME="${XDG_DATA_HOME:-$HOME/.local/share}"
APPDIR="$DATA_HOME/applications"
ICONDIR="$DATA_HOME/icons/hicolor/scalable/apps"
UDEV_RULE="/etc/udev/rules.d/99-micy-mouse.rules"

say()  { printf '\033[1;32m==>\033[0m %s\n' "$*"; }
warn() { printf '\033[1;33mwarning:\033[0m %s\n' "$*" >&2; }
die()  { printf '\033[1;31merror:\033[0m %s\n' "$*" >&2; exit 1; }

usage() {
    cat <<'EOF'
Micy installer

Usage:
  ./install.sh              build and install for the current user
  ./install.sh --uninstall  remove installed files
  PREFIX=/usr/local ./install.sh
                            install under a different prefix (needs write access)

Environment:
  PREFIX        install prefix (default: ~/.local)
  MICY_BRANCH   git branch to download when not run from a checkout (default: main)
EOF
}

uninstall() {
    say "Removing Micy"
    rm -f "$BINDIR/micy" "$BINDIR/micyctl"
    rm -f "$APPDIR/micy.desktop" "$ICONDIR/micy.svg"
    if [[ -f "$UDEV_RULE" ]]; then
        if [[ -w "$UDEV_RULE" ]]; then
            rm -f "$UDEV_RULE"
        elif command -v sudo >/dev/null; then
            sudo rm -f "$UDEV_RULE" 2>/dev/null || warn "Could not remove $UDEV_RULE"
        fi
    fi
    update-desktop-database "$APPDIR" >/dev/null 2>&1 || true
    gtk-update-icon-cache -f "$DATA_HOME/icons/hicolor" >/dev/null 2>&1 || true
    say "Done. Your mouse settings stay stored on the device."
}

# --- arguments --------------------------------------------------------------
case "${1:-}" in
    --uninstall|-u) uninstall; exit 0 ;;
    --help|-h) usage; exit 0 ;;
    "") ;;
    *) die "unknown argument: $1 (try --help)" ;;
esac

# --- find the source --------------------------------------------------------
tmp=""
cleanup() { [[ -n "$tmp" ]] && rm -rf "$tmp"; }
trap cleanup EXIT

script_path="${BASH_SOURCE[0]:-}"
if [[ -n "$script_path" && -f "$script_path" ]]; then
    script_dir="$(cd -- "$(dirname -- "$script_path")" && pwd)"
else
    script_dir=""
fi

if [[ -n "$script_dir" && -f "$script_dir/Cargo.toml" && -d "$script_dir/crates/micy" ]]; then
    SRC="$script_dir"
    say "Using source in $SRC"
else
    command -v curl >/dev/null || die "curl is required to download Micy"
    command -v tar  >/dev/null || die "tar is required to unpack Micy"
    tmp="$(mktemp -d)"
    say "Downloading Micy ($BRANCH)"
    curl -fsSL "https://codeload.github.com/$REPO/tar.gz/refs/heads/$BRANCH" \
        | tar -xz -C "$tmp" --strip-components=1
    SRC="$tmp"
fi

# --- toolchain --------------------------------------------------------------
if ! command -v cargo >/dev/null 2>&1; then
    if [[ -x "$HOME/.cargo/bin/cargo" ]]; then
        export PATH="$HOME/.cargo/bin:$PATH"
    elif command -v rustup >/dev/null 2>&1; then
        say "Installing the stable Rust toolchain"
        rustup toolchain install stable --profile minimal
    else
        say "Rust is not installed; installing it with rustup into ~/.cargo"
        curl --proto '=https' --tlsv1.2 -sSf https://sh.rustup.rs \
            | sh -s -- -y --profile minimal --default-toolchain stable
        export PATH="$HOME/.cargo/bin:$PATH"
    fi
fi
command -v cargo >/dev/null 2>&1 || die "cargo is still unavailable; open a new shell and re-run"

# --- build ------------------------------------------------------------------
say "Building Micy (release)"
(
    cd "$SRC"
    cargo build --release --locked --workspace
)

# --- install ----------------------------------------------------------------
say "Installing to $PREFIX"
install -Dm0755 "$SRC/target/release/micy"    "$BINDIR/micy"
install -Dm0755 "$SRC/target/release/micyctl" "$BINDIR/micyctl"
install -Dm0644 "$SRC/packaging/micy.svg"     "$ICONDIR/micy.svg"

desktop_tmp="$(mktemp)"
sed "s|^Exec=.*|Exec=$BINDIR/micy|" "$SRC/packaging/micy.desktop" > "$desktop_tmp"
install -Dm0644 "$desktop_tmp" "$APPDIR/micy.desktop"
rm -f "$desktop_tmp"

update-desktop-database "$APPDIR" >/dev/null 2>&1 || true
gtk-update-icon-cache -f "$DATA_HOME/icons/hicolor" >/dev/null 2>&1 || true

# --- udev (optional) --------------------------------------------------------
# Most desktop distributions already grant hidraw access through `uaccess`.
# Install the rule as a fallback when we can do so without a password prompt.
if [[ ! -f "$UDEV_RULE" ]]; then
    if [[ -w "$(dirname "$UDEV_RULE")" ]]; then
        install -m0644 "$SRC/packaging/99-micy-mouse.rules" "$UDEV_RULE"
        udevadm control --reload-rules 2>/dev/null || true
        udevadm trigger --subsystem-match=hidraw 2>/dev/null || true
        say "Installed udev rule"
    elif command -v sudo >/dev/null 2>&1 && sudo -n true 2>/dev/null; then
        sudo install -m0644 "$SRC/packaging/99-micy-mouse.rules" "$UDEV_RULE"
        sudo udevadm control --reload-rules 2>/dev/null || true
        sudo udevadm trigger --subsystem-match=hidraw 2>/dev/null || true
        say "Installed udev rule"
    else
        warn "Skipped the optional udev rule (needs sudo)."
        warn "If Micy cannot open the mouse, run:"
        warn "  curl -fsSL https://raw.githubusercontent.com/$REPO/$BRANCH/packaging/99-micy-mouse.rules \\"
        warn "    | sudo tee $UDEV_RULE >/dev/null"
        warn "  sudo udevadm control --reload-rules && sudo udevadm trigger"
    fi
fi

# --- done -------------------------------------------------------------------
say "Micy is installed"
printf '\n  Start it from your app menu, or run: %s\n' "$BINDIR/micy"
printf '  Command line: %s info\n\n' "$BINDIR/micyctl"

case ":$PATH:" in
    *":$BINDIR:"*) ;;
    *) warn "$BINDIR is not in PATH; add it to run \`micy\` and \`micyctl\` by name." ;;
esac

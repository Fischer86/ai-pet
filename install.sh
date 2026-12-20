#!/bin/sh
# Installe Kaze sur macOS et Linux, sans droits administrateur.
#   ./install.sh              installe ou met à jour
#   ./install.sh --source     compile le code de ce dossier
#   ./install.sh --uninstall  désinstalle (les données sont conservées)
set -eu

REPO="Fischer86/ai-pet"
OS=$(uname -s)
ARCH=$(uname -m)
BIN="$HOME/.local/bin/ai-pet"
SHARE="${XDG_DATA_HOME:-$HOME/.local/share}"
DESKTOP="$SHARE/applications/ai-pet.desktop"
ICON="$SHARE/icons/hicolor/512x512/apps/ai-pet.png"

say() { printf '%s\n' "$*"; }
die() { printf 'Erreur : %s\n' "$*" >&2; exit 1; }

case "$OS" in
    Darwin) ASSET="kaze-macos-universal.zip" ;;
    Linux)
        case "$ARCH" in
            x86_64) ASSET="kaze-linux-x86_64.tar.gz" ;;
            *) ASSET="" ;;
        esac ;;
    *) die "système non pris en charge : $OS (sous Windows, utilise install.ps1)" ;;
esac

if [ -w /Applications ]; then APPS=/Applications; else APPS="$HOME/Applications"; fi

if [ "${1:-}" = "--uninstall" ]; then
    if [ "$OS" = Darwin ]; then
        rm -rf "/Applications/Kaze.app" "$HOME/Applications/Kaze.app"
        rm -f "$HOME/Library/LaunchAgents/"*kaze*.plist
    else
        rm -f "$BIN" "$DESKTOP" "$ICON" "${XDG_CONFIG_HOME:-$HOME/.config}/autostart/ai-pet.desktop"
    fi
    say "Kaze est désinstallé. Tes données sont conservées."
    exit 0
fi

TMP=$(mktemp -d)
trap 'rm -rf "$TMP"' EXIT INT TERM

# Place dans $TMP/out le contenu de l'archive publiée, après vérification.
download() {
    [ -n "$ASSET" ] || return 1
    url="https://github.com/$REPO/releases/latest/download"
    curl -fsSL "$url/$ASSET" -o "$TMP/$ASSET" 2>/dev/null || return 1
    curl -fsSL "$url/SHA256SUMS" -o "$TMP/SHA256SUMS" || die "somme de contrôle introuvable"
    expected=$(awk -v f="$ASSET" '$2 == f { print $1 }' "$TMP/SHA256SUMS")
    if command -v sha256sum >/dev/null; then
        actual=$(sha256sum "$TMP/$ASSET" | cut -d' ' -f1)
    else
        actual=$(shasum -a 256 "$TMP/$ASSET" | cut -d' ' -f1)
    fi
    [ -n "$expected" ] && [ "$expected" = "$actual" ] || die "archive corrompue, réessaie"
    mkdir "$TMP/out"
    case "$ASSET" in
        *.zip) ditto -x -k "$TMP/$ASSET" "$TMP/out" ;;
        *) tar -xzf "$TMP/$ASSET" -C "$TMP/out" ;;
    esac
}

build() {
    command -v cargo >/dev/null || die "il faut Rust pour compiler : https://rustup.rs"
    src=$(cd "$(dirname "$0")" 2>/dev/null && pwd) || src=""
    if ! grep -q '^name = "ai-pet"' "$src/Cargo.toml" 2>/dev/null; then
        command -v git >/dev/null || die "il faut git pour récupérer le code"
        git clone --depth 1 "https://github.com/$REPO.git" "$TMP/src"
        src="$TMP/src"
    fi
    say "Compilation, quelques minutes…"
    (cd "$src" && CARGO_TARGET_DIR="$src/target" cargo build --release --locked)
    mkdir "$TMP/out"
    if [ "$OS" = Darwin ]; then
        bash "$src/packaging/macos/bundle.sh" "$src/target/release/ai-pet" "$TMP/out" >/dev/null
    else
        cp "$src/target/release/ai-pet" "$src/assets/icon.png" \
            "$src/packaging/linux/ai-pet.desktop" "$TMP/out/"
    fi
}

if [ "${1:-}" = "--source" ]; then
    build
else
    say "Téléchargement de Kaze…"
    download || { say "Pas de version prête à l'emploi pour ce système."; build; }
fi

if [ "$OS" = Darwin ]; then
    mkdir -p "$APPS"
    rm -rf "$APPS/Kaze.app"
    ditto "$TMP/out/Kaze.app" "$APPS/Kaze.app"
    say "Installé : $APPS/Kaze.app"
    say "Lance Kaze depuis le Launchpad, Spotlight, ou : open \"$APPS/Kaze.app\""
else
    mkdir -p "$(dirname "$BIN")" "$(dirname "$DESKTOP")" "$(dirname "$ICON")"
    # Remplacement atomique : fonctionne même si Kaze est en cours d'utilisation.
    cp "$TMP/out/ai-pet" "$BIN.new"
    chmod 755 "$BIN.new"
    mv -f "$BIN.new" "$BIN"
    cp "$TMP/out/icon.png" "$ICON"
    sed "s|@BIN@|\"$BIN\"|" "$TMP/out/ai-pet.desktop" > "$DESKTOP"
    command -v update-desktop-database >/dev/null && update-desktop-database "$SHARE/applications" 2>/dev/null || true
    say "Installé : $BIN"
    say "Lance Kaze depuis le menu des applications."
fi
command -v ollama >/dev/null || [ -d /Applications/Ollama.app ] ||
    say "Pour discuter avec Kaze, installe aussi Ollama : https://ollama.com/download"

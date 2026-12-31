#!/usr/bin/env bash
set -euo pipefail

# Locket — Ubuntu / Debian installer
# Installs system dependencies, builds the release binary, installs icons,
# and registers Locket in the Applications menu.

APP_ID="io.local.Locket"
APP_NAME="Locket"
SCRIPT_DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
BIN_DIR="${HOME}/.local/bin"
ICON_BASE="${HOME}/.local/share/icons/hicolor"
DESKTOP_DIR="${HOME}/.local/share/applications"
DESKTOP_FILE="${DESKTOP_DIR}/${APP_ID}.desktop"

echo "==> Installing system dependencies (requires sudo)..."
if command -v apt-get >/dev/null 2>&1; then
    sudo apt-get update
    sudo apt-get install -y \
        build-essential \
        curl \
        pkg-config \
        libgtk-4-dev \
        libmpv-dev \
        libsqlite3-dev \
        libepoxy-dev \
        ffmpeg \
        libgdk-pixbuf2.0-bin
else
    echo "Warning: apt-get not found. Please install GTK4, libmpv, sqlite3, epoxy, pkg-config, ffmpeg, and gdk-pixbuf tools manually."
fi

echo "==> Checking Rust toolchain..."
if ! command -v cargo >/dev/null 2>&1; then
    if [[ -f "${HOME}/.cargo/env" ]]; then
        # shellcheck disable=SC1091
        source "${HOME}/.cargo/env"
    fi
fi

if ! command -v cargo >/dev/null 2>&1; then
    echo "Installing Rust via rustup..."
    curl --proto '=https' --tlsv1.2 -sSf https://sh.rustup.rs | sh -s -- -y --profile minimal --default-toolchain stable
    # shellcheck disable=SC1091
    source "${HOME}/.cargo/env"
fi

echo "==> Building ${APP_NAME} (release)..."
cd "${SCRIPT_DIR}"
cargo build --release

echo "==> Installing binary to ${BIN_DIR}/locket..."
mkdir -p "${BIN_DIR}"
install -m 755 "${SCRIPT_DIR}/target/release/locket" "${BIN_DIR}/locket"

echo "==> Installing icons..."
mkdir -p "${ICON_BASE}/scalable/apps"
install -m 644 "${SCRIPT_DIR}/resources/locket.svg" "${ICON_BASE}/scalable/apps/${APP_ID}.svg"

if command -v gdk-pixbuf-thumbnailer >/dev/null 2>&1; then
    for sz in 48 64 128 256; do
        mkdir -p "${ICON_BASE}/${sz}x${sz}/apps"
        gdk-pixbuf-thumbnailer -s "${sz}" \
            "${SCRIPT_DIR}/resources/locket.svg" \
            "${ICON_BASE}/${sz}x${sz}/apps/${APP_ID}.png"
    done
fi

echo "==> Registering ${APP_NAME} in the Applications menu..."
mkdir -p "${DESKTOP_DIR}"
cat > "${DESKTOP_FILE}" << EOF
[Desktop Entry]
Type=Application
Name=${APP_NAME}
Comment=Fast, minimalist media viewer for photos, GIFs, and videos
Exec=${BIN_DIR}/locket %U
Icon=${APP_ID}
Terminal=false
Categories=Graphics;AudioVideo;Viewer;
MimeType=image/jpeg;image/jpg;image/png;image/gif;image/webp;image/bmp;image/tiff;image/avif;video/mp4;video/x-matroska;video/webm;video/quicktime;video/x-msvideo;video/x-m4v;video/x-flv;video/x-ms-wmv;video/3gpp;video/mp2t;video/mpeg;video/ogg;video/x-ogm+ogg;
StartupWMClass=${APP_ID}
StartupNotify=true
EOF

# Refresh icon theme cache and desktop application database
if command -v gtk-update-icon-cache >/dev/null 2>&1; then
    gtk-update-icon-cache -f -t "${ICON_BASE}" >/dev/null 2>&1 || true
fi
if command -v update-desktop-database >/dev/null 2>&1; then
    update-desktop-database "${DESKTOP_DIR}" >/dev/null 2>&1 || true
fi

echo ""
echo "Done! ${APP_NAME} has been installed."
echo "  - Launch from your Applications menu (press Super and search '${APP_NAME}')"
echo "  - Or run from terminal: ${BIN_DIR}/locket"
if [[ ":${PATH}:" != *":${BIN_DIR}:"* ]]; then
    echo ""
    echo "Tip: Add ~/.local/bin to your PATH to launch with just 'locket':"
    echo "  echo 'export PATH=\"\$HOME/.local/bin:\$PATH\"' >> ~/.bashrc && source ~/.bashrc"
fi

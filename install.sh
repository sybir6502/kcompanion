#!/bin/sh
# Builds kcompanion and adds it to the desktop's menu for the current user.
set -e
cd "$(dirname "$0")"
cargo build --release
data=${XDG_DATA_HOME:-$HOME/.local/share}
bin="$HOME/.local/bin"
install -Dm755 target/release/kcompanion "$bin/kcompanion"
install -Dm644 assets/kcompanion.svg "$data/icons/hicolor/scalable/apps/kcompanion.svg"
mkdir -p "$data/applications"
cat > "$data/applications/kcompanion.desktop" <<DESKTOP
[Desktop Entry]
Type=Application
Name=kcompanion
Comment=Syntezator analogowy dla recordera w sieci
Icon=kcompanion
Exec=pw-jack $bin/kcompanion
Terminal=false
Categories=AudioVideo;Audio;Midi;
StartupWMClass=kcompanion
DESKTOP
gtk-update-icon-cache -q "$data/icons/hicolor" 2>/dev/null || true
update-desktop-database -q "$data/applications" 2>/dev/null || true
echo "Gotowe: kcompanion jest w menu programów ($bin/kcompanion)."

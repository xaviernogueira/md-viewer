#!/bin/sh
# Builds mdv, installs it to ~/.local/bin, makes it the default markdown opener and starts the
# resident server at login (that's what makes opening instant).
set -eu
cd "$(dirname "$0")"
cargo build --release
bin="$HOME/.local/bin"
install -Dm755 target/release/mdv "$bin/mdv"
install -Dm755 target/release/mdv-server "$bin/mdv-server"

apps="${XDG_DATA_HOME:-$HOME/.local/share}/applications"
mkdir -p "$apps"
sed "s|^Exec=mdv|Exec=$bin/mdv|" data/mdv.desktop > "$apps/mdv.desktop"
update-desktop-database "$apps" 2>/dev/null || true
xdg-mime default mdv.desktop text/markdown text/x-markdown

autostart="${XDG_CONFIG_HOME:-$HOME/.config}/autostart"
mkdir -p "$autostart"
cat > "$autostart/mdv-server.desktop" <<DESKTOP
[Desktop Entry]
Type=Application
Name=mdv server
Comment=Keeps mdv warm so markdown files open instantly
Exec=$bin/mdv-server
NoDisplay=true
X-GNOME-Autostart-enabled=true
DESKTOP

# Restart the server on the new binary (closes open mdv windows).
pkill -x mdv-server 2>/dev/null || true
nohup "$bin/mdv-server" >/dev/null 2>&1 &
echo "installed; default for text/markdown: $(xdg-mime query default text/markdown)"

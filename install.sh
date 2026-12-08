#!/bin/sh
# Builds mdv, installs it to ~/.local/bin and makes it the default markdown opener.
# The server starts on the first open and exits after 10 idle minutes (no autostart).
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

# Older installs autostarted the server at login; drop that.
rm -f "${XDG_CONFIG_HOME:-$HOME/.config}/autostart/mdv-server.desktop"

# Stop a running server so the next open uses the new binary (closes open mdv windows).
pkill -x mdv-server 2>/dev/null || true
echo "installed; default for text/markdown: $(xdg-mime query default text/markdown)"

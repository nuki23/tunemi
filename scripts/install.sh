#!/usr/bin/env bash
# Instala tunemi-daemon y tunemi (CLI) y activa el servicio.
# Uso:  cargo build --release && sudo scripts/install.sh
#       sudo scripts/install.sh --uninstall
set -euo pipefail

ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
PKG="$ROOT/packaging"
BIN_DIR=/usr/local/bin
SHARE_DIR=/usr/local/share
APP_ID=io.github.nuki23.Tunemi

if [[ $EUID -ne 0 ]]; then
    echo "Ejecuta este script con sudo." >&2
    exit 1
fi

if [[ "${1:-}" == "--uninstall" ]]; then
    systemctl disable --now tunemi-daemon.service 2>/dev/null || true
    rm -f "$BIN_DIR/tunemi-daemon" "$BIN_DIR/tunemi" "$BIN_DIR/tunemi-gui" \
        "$SHARE_DIR/applications/$APP_ID.desktop" \
        "$SHARE_DIR/icons/hicolor/scalable/apps/$APP_ID.svg" \
        /etc/systemd/system/tunemi-daemon.service \
        /usr/share/dbus-1/system.d/io.github.nuki23.Tunemi.conf \
        /usr/share/dbus-1/system-services/io.github.nuki23.Tunemi.service \
        /usr/share/polkit-1/actions/io.github.nuki23.Tunemi.policy
    systemctl daemon-reload
    systemctl reload dbus.service || true
    gtk-update-icon-cache -q -t "$SHARE_DIR/icons/hicolor" 2>/dev/null || true
    update-desktop-database -q "$SHARE_DIR/applications" 2>/dev/null || true
    echo "tunemi desinstalado (el estado en /var/lib/tunemi se conserva)."
    exit 0
fi

for b in tunemi-daemon tunemi tunemi-gui; do
    if [[ ! -x "$ROOT/target/release/$b" ]]; then
        echo "Falta target/release/$b. Compila antes (sin sudo): cargo build --release" >&2
        exit 1
    fi
done

install -Dm755 "$ROOT/target/release/tunemi-daemon" "$BIN_DIR/tunemi-daemon"
install -Dm755 "$ROOT/target/release/tunemi"        "$BIN_DIR/tunemi"
install -Dm755 "$ROOT/target/release/tunemi-gui"    "$BIN_DIR/tunemi-gui"
install -Dm644 "$PKG/$APP_ID.desktop" "$SHARE_DIR/applications/$APP_ID.desktop"
install -Dm644 "$PKG/$APP_ID.svg"     "$SHARE_DIR/icons/hicolor/scalable/apps/$APP_ID.svg"
gtk-update-icon-cache -q -t "$SHARE_DIR/icons/hicolor" 2>/dev/null || true
update-desktop-database -q "$SHARE_DIR/applications" 2>/dev/null || true
install -Dm644 "$PKG/tunemi-daemon.service"            /etc/systemd/system/tunemi-daemon.service
install -Dm644 "$PKG/io.github.nuki23.Tunemi.conf"     /usr/share/dbus-1/system.d/io.github.nuki23.Tunemi.conf
install -Dm644 "$PKG/io.github.nuki23.Tunemi.service"  /usr/share/dbus-1/system-services/io.github.nuki23.Tunemi.service
install -Dm644 "$PKG/io.github.nuki23.Tunemi.policy"   /usr/share/polkit-1/actions/io.github.nuki23.Tunemi.policy

systemctl daemon-reload
systemctl reload dbus.service
systemctl enable tunemi-daemon.service
systemctl restart tunemi-daemon.service

echo "Listo. Estado del servicio:"
systemctl --no-pager --lines=5 status tunemi-daemon.service || true

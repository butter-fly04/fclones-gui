#!/bin/sh

set -eu

APPID=io.github.pkolaczk.Fclones

echo "Installing package dependencies..."
echo "---------------------------------------------------------------"
pacman -Syu --noconfirm --needed \
	adwaita-icon-theme \
	gtk4               \
	libadwaita         \
	librsvg            \
	poppler            \
	rust

echo "Installing debloated packages..."
echo "---------------------------------------------------------------"
get-debloated-pkgs --add-common --prefer-nano

echo "Building fclones-gui from this checkout..."
echo "---------------------------------------------------------------"
cargo build --release --locked -p fclones-gui

install -Dm755 ./target/release/fclones-gui /usr/bin/fclones-gui
install -Dm644 ./snap/gui/fclones-gui.png /usr/share/icons/hicolor/256x256/apps/$APPID.png
install -Dm644 ./appimage/$APPID.desktop /usr/share/applications/$APPID.desktop

sed -n 's/^version = "\(.*\)"/\1/p' ./fclones-gui/Cargo.toml | head -n 1 > "$HOME"/version

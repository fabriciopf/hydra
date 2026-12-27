#!/bin/zsh
# Builds the libtorrent bridge for macOS against Homebrew's libtorrent-rasterbar
# (2.1.3) into crates/hydra-torrent/bridge/prebuilt/macos/lib.
# Not committed: run it once before `cargo build`. Needs: brew install cmake libtorrent-rasterbar
set -e
cd "$(dirname "$0")/../crates/hydra-torrent/bridge"
B=$(mktemp -d)
cmake -S . -B "$B" -DCMAKE_BUILD_TYPE=Release -DCMAKE_PREFIX_PATH="$(brew --prefix)"
cmake --build "$B"
mkdir -p prebuilt/macos/lib
cp "$B/libhydra_torrent_bridge.dylib" prebuilt/macos/lib/
echo "prebuilt/macos/lib/libhydra_torrent_bridge.dylib"

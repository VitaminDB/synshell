#!/usr/bin/env bash
# One-shot 310.8 -> 310.9 upgrade (or rollback) for the direct-NGX path.
#
# The helper detects the installed nvngx_dlssnr.dll by size and picks the right
# NGX contract and model preset automatically, so an upgrade is just:
#   1. put the 310.9 DLL in the binaries folder (backing up the old one),
#   2. rebuild + install the three host processes,
#   3. run the smoke validation.
# No game folder, registry override or launch option is touched.
set -euo pipefail

cd "$(dirname "$0")/.."
ROOT="$PWD"
CONFIG="${XDG_CONFIG_HOME:-$HOME/.config}/dlssnr/config.ini"
DATA="${XDG_DATA_HOME:-$HOME/.local/share}/dlssnr"

fail() { echo "[upgrade-3109] FAIL: $*" >&2; exit 1; }

BIN_DIR=$(awk -F= '/^binaries=/{print $2; exit}' "$CONFIG" 2>/dev/null || true)
[ -n "$BIN_DIR" ] || BIN_DIR="$DATA/binaries"
TARGET="$BIN_DIR/nvngx_dlssnr.dll"
SOURCE="${1:-$TARGET}"

[ -f "$SOURCE" ] || fail "DLL not found: $SOURCE"
SIZE=$(stat -c %s "$SOURCE")
[ "$SIZE" -ge 200000000 ] || fail "$SOURCE is $SIZE bytes; expected a ~266 MB 310.9 DLL"

mkdir -p "$BIN_DIR"
if [ "$(readlink -f "$SOURCE")" != "$(readlink -f "$TARGET")" ]; then
    STAMP=$(date +%Y%m%d-%H%M%S)
    if [ -f "$TARGET" ]; then
        BACKUP="$TARGET.bak-$(basename "${SOURCE%.dll}")-$STAMP"
        cp -a "$TARGET" "$BACKUP"
        echo "[upgrade-3109] backed up $(stat -c %s "$TARGET") byte DLL to $BACKUP"
    fi
    cp -a "$SOURCE" "$TARGET.new.$$"
    mv -f "$TARGET.new.$$" "$TARGET"
fi

echo "[upgrade-3109] installed $(stat -c %s "$TARGET") byte nvngx_dlssnr.dll in $BIN_DIR"
echo "[upgrade-3109] rebuilding host processes"
./tools/meson-build.sh >/dev/null
./local_install.sh >/dev/null

echo "[upgrade-3109] validating"
./tools/smoke-3109.sh

echo
echo "[upgrade-3109] done. The helper auto-detects the DLL on every start:"
echo "  [ngx] nvngx_dlssnr.dll ... MB -> 310.9/WWM contract"
echo "  [params] PopulateParameters_Impl -> 0x1"
echo "  [params] create tuning: preset=1 (requested=0)   # original model, same as 310.8"
echo "Rollback: copy any .bak-* DLL back over nvngx_dlssnr.dll; no rebuild needed --"
echo "the helper re-detects the contract on its next start."

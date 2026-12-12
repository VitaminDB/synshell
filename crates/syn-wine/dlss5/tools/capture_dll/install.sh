#!/usr/bin/env bash
# Stage the in-engine NGX capture proxy for Where Winds Meet and make the
# WINMM native override permanent in the game's Proton prefix, so users do not
# have to add WINEDLLOVERRIDES to Steam launch options.
set -euo pipefail

cd "$(dirname "$0")/../.."

APP_ID=3564740
DLL=build/windows/winmm.dll
if [ ! -f "$DLL" ]; then
  echo "missing $DLL -- run tools/capture_dll/build.sh first" >&2
  exit 1
fi

STEAM_ROOTS=("$HOME/.local/share/Steam")
if [ -f "$HOME/.local/share/Steam/steamapps/libraryfolders.vdf" ]; then
  while IFS= read -r path; do
    [ -n "$path" ] && STEAM_ROOTS+=("$path")
  done < <(grep -oE '"path"[[:space:]]+"[^"]+"' \
             "$HOME/.local/share/Steam/steamapps/libraryfolders.vdf" |
           sed 's/.*"path"[[:space:]]*"//; s/"$//')
fi

found=0
for root in "${STEAM_ROOTS[@]}"; do
  common="$root/steamapps/common/Where Winds Meet/Engine/Binaries/Win64r"
  [ -d "$common" ] || continue
  found=1

  install -m 644 "$DLL" "$common/winmm.dll"
  echo "staged $common/winmm.dll"

  prefix="$root/steamapps/compatdata/$APP_ID/pfx"
  [ -d "$prefix" ] || { echo "no prefix at $prefix; launch the game once first" >&2; continue; }

  # config_info names the Proton compatibility tool this prefix was created with.
  cfg="$root/steamapps/compatdata/$APP_ID/config_info"
  wine=""
  if [ -f "$cfg" ]; then
    libdir="$(sed -n '3p' "$cfg")"
    if [ -n "$libdir" ] && [ -d "$libdir" ]; then
      candidate="$(dirname "$(dirname "$libdir")")/bin/wine"
      [ -x "$candidate" ] && wine="$candidate"
    fi
  fi
  if [ -z "$wine" ]; then
    for candidate in "$HOME"/.local/share/Steam/compatibilitytools.d/*/files/bin/wine; do
      [ -x "$candidate" ] && wine="$candidate" && break
    done
  fi
  if [ -z "$wine" ]; then
    echo "no Proton wine found to set the DLL override" >&2
    continue
  fi

  WINEPREFIX="$prefix" WINEDLLOVERRIDES= "$wine" reg add \
    'HKCU\Software\Wine\DllOverrides' /v winmm /t REG_SZ /d native,builtin /f >/dev/null 2>&1
  echo "set winmm=native,builtin in $prefix/user.reg"
done

if [ "$found" = 0 ]; then
  echo "Where Winds Meet not found in any Steam library" >&2
  exit 1
fi

echo "done: launch with VKLayer_DLSS5=1 only (no WINEDLLOVERRIDES needed)"

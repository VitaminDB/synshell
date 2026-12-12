#!/usr/bin/env bash
# Build the in-game NGX parameter capture prototype and its WINMM loader proxy.
set -euo pipefail
cd "$(dirname "$0")/../.."

# The DLL logs this banner on load, so a deployed binary can be identified without guessing.
STAMP="$(date -u +%Y-%m-%dT%H:%M:%SZ)"
HASH="$(git rev-parse --short=8 HEAD 2>/dev/null || echo nogit)-$(sha256sum tools/capture_dll/capture.cpp | cut -c1-12)"
DEFS=(-DCAPTURE_BUILD_STAMP="\"${STAMP}\"" -DCAPTURE_BUILD_HASH="\"${HASH}\"")
LIBS=(-static-libstdc++ -static-libgcc -lpsapi -ld3d12 -ldxgi -ldxguid)

x86_64-w64-mingw32-g++ -std=c++17 -O2 "${DEFS[@]}" -Icommon -shared \
  -o build/windows/dlssnr_capture.asi tools/capture_dll/capture.cpp "${LIBS[@]}"
x86_64-w64-mingw32-g++ -std=c++17 -O2 "${DEFS[@]}" -Icommon -shared \
  -o build/windows/winmm.dll tools/capture_dll/winmm_proxy.cpp tools/capture_dll/winmm_proxy.def "${LIBS[@]}"
echo "built build/windows/dlssnr_capture.asi and build/windows/winmm.dll ($STAMP $HASH)"

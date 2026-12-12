#!/usr/bin/env bash
# Reproducible smoke validation for the direct-NGX DLSS-NR path.
#
# Builds the three processes, installs them with local_install.sh, starts the
# helper, runs the headless Vulkan smoke program through the configured Proton
# runner, and checks the helper log for the contract / parameter / model-write
# evidence. Nothing here launches a game or touches proprietary DLLs.
#
# The synthetic test frame gives the model detail and a small pan, but it cannot
# reproduce a game's real depth and motion guides. A zero "model in/out patch
# mean absolute difference" therefore still means identity for BOTH 310.8 and
# 310.9; it is reported, not asserted. The poison check is the useful signal: a
# non-zero value means the model did write its output surface at all.
set -euo pipefail

cd "$(dirname "$0")/.."
ROOT="$PWD"
LOG="${DLSSNR_LOG:-$HOME/.local/state/dlssnr/helper.log}"
SHM="${DLSSNR_SHM:-/tmp/dlssnr-$(id -u)/shm.bin}"
FRAMES="${DLSSNR_SMOKE_FRAMES:-130}"
W="${DLSSNR_SMOKE_W:-1000}"
H="${DLSSNR_SMOKE_H:-820}"

fail() { echo "[smoke-3109] FAIL: $*" >&2; exit 1; }

command -v meson >/dev/null || fail "meson not found"
[ -f "$ROOT/build/windows/windows/smoke.exe" ] || true

echo "[smoke-3109] building all three processes"
./tools/meson-build.sh >/dev/null

echo "[smoke-3109] installing built artifacts"
./local_install.sh >/dev/null

# Always stop first. A grep in a pipeline under `pipefail` can miss a running
# helper when grep exits early, which leaves a stale process answering frames
# without our environment (including DLSSNR_POISON_OUT).
./dlssnr-helper stop >/dev/null 2>&1 || true

# The helper inherits these from this script's environment. Poison the first
# pass's output so the diagnostic can distinguish "wrote input" from "wrote
# nothing"; disable scene-cut resets so the moving pattern does not reset every
# frame.
export DLSSNR_POISON_OUT=1 DLSSNR_VERBOSE=1 DLSSNR_TIME=1 DLSSNR_SCENE_CUT=0

OFFSET=$(stat -c %s "$LOG" 2>/dev/null || echo 0)
echo "[smoke-3109] starting helper (log offset $OFFSET)"
./dlssnr-helper start >/dev/null
STATUS_TEXT=$(./dlssnr-helper status 2>/dev/null || true)
case "$STATUS_TEXT" in
    *"helper running"*) ;;
    *) fail "helper did not come up: $STATUS_TEXT" ;;
esac

RUNNER=$(awk -F= '/^runner_path=/{print $2; exit}' "$HOME/.config/dlssnr/config.ini")
[ -n "$RUNNER" ] && [ -x "$RUNNER" ] || fail "no runner_path in config.ini"
PREFIX_DIR="$HOME/.local/share/dlssnr/prefix"

# Only force a GPU architecture when the operator asks for it. Blackwell systems
# may need GB200; other GPUs must keep DXVK-NVAPI's own detection.
ARCH_ENV=()
[ -n "${DXVK_NVAPI_GPU_ARCH:-}" ] && ARCH_ENV+=("DXVK_NVAPI_GPU_ARCH=$DXVK_NVAPI_GPU_ARCH")

echo "[smoke-3109] running $FRAMES frames through $RUNNER"
set +e
env "${ARCH_ENV[@]}" \
WINEPREFIX="$PREFIX_DIR/pfx" \
PROTON_ENABLE_NVAPI=1 \
STEAM_COMPAT_DATA_PATH="$PREFIX_DIR" \
STEAM_COMPAT_CLIENT_INSTALL_PATH="${STEAM_COMPAT_CLIENT_INSTALL_PATH:-$HOME/.local/share/Steam}" \
VKLayer_DLSS5=1 \
DLSSNR_SMOKE_FRAMES="$FRAMES" DLSSNR_SMOKE_W="$W" DLSSNR_SMOKE_H="$H" \
timeout 300 "$RUNNER" run "$ROOT/build/windows/windows/smoke.exe" >/tmp/opencode/smoke-3109.out 2>&1
SMOKE_RC=$?
set -e
[ "$SMOKE_RC" -eq 0 ] || fail "smoke.exe exited $SMOKE_RC (see /tmp/opencode/smoke-3109.out)"

NEW=$(dd if="$LOG" bs=1 skip="$OFFSET" status=none | tr -d '\r')
printf '%s\n' "$NEW" > /tmp/opencode/smoke-3109-helper.log

echo
grep -a -E 'nvngx_dlssnr.dll .* MB ->|effective contract|float vtable slots|round-trip self-test|create tuning|CreateFeature\(18\)|STATUS:|\[diag\]|\[time\] passes' /tmp/opencode/smoke-3109-helper.log | head -30 || true
echo

grep -q 'float vtable slots:' /tmp/opencode/smoke-3109-helper.log || fail "no parameter vtable probe"
grep -q 'round-trip self-test (float): PASS' /tmp/opencode/smoke-3109-helper.log || fail "float parameter round-trip failed"
grep -q 'CreateFeature(18) pass 0 -> 0x1' /tmp/opencode/smoke-3109-helper.log || fail "feature 18 was not created"
grep -q 'model output vs poison patch mean absolute difference' /tmp/opencode/smoke-3109-helper.log || fail "no poison diagnostic (need at least 120 frames)"

if grep -q 'nvngx_dlssnr.dll 266 MB -> 310.9' /tmp/opencode/smoke-3109-helper.log; then
    grep -q 'create tuning: preset=1 ' /tmp/opencode/smoke-3109-helper.log || \
        fail "310.9 did not select the original model (preset 1)"
    echo "[smoke-3109] 310.9 contract + original-model preset: OK"
else
    echo "[smoke-3109] 310.8 model loaded (no 310.9 preset mapping expected)"
fi

IN_OUT=$(grep -a -o 'model in/out patch mean absolute difference = [0-9.]*' /tmp/opencode/smoke-3109-helper.log | tail -1 | awk '{print $NF}')
POISON=$(grep -a -o 'model output vs poison patch mean absolute difference = [0-9.]*' /tmp/opencode/smoke-3109-helper.log | tail -1 | awk '{print $NF}')
echo "[smoke-3109] model in/out difference: ${IN_OUT:-n/a}"
echo "[smoke-3109] output vs poison:       ${POISON:-n/a} (0 = model never wrote its output)"
awk -v v="${IN_OUT:-0}" 'BEGIN { exit !(v > 0.1) }' || \
    fail "model returned an identity image (in/out difference ${IN_OUT:-n/a}); a real edit is required"

./dlssnr-helper stop >/dev/null || true
echo "[smoke-3109] done; helper stopped"

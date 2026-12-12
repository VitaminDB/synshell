# DLSS5VKLayer

**English** · [简体中文](README.zh-CN.md)

DLSS5VKLayer is a Linux Vulkan layer plus helper service that forwards presented frames to a Windows NGX neural-rendering helper running under Wine or a custom Proton compatibility tool.

This project is experimental. It is intended for local testing and research.

## This Fork

This repository is a fork of [bmitch87/DLSS5VKLayer](https://github.com/bmitch87/DLSS5VKLayer),
with upstream tracked at the `0.3.2-1` tag. It carries local changes on top of that base, and the
rest of this README describes the fork rather than upstream.

- **The present path no longer takes the application's wait semaphores.** The capture copy is
  ordered behind the application's own submit by queue order instead, which consumes nothing, and
  the application's semaphores go back to it unchanged. Taking them starved the other consumers of
  the present path -- Steam's overlay, and the frame generation that sits in the same chain when
  the game has it enabled -- and a wait that never completes is a frame that never arrives.
- **Steam's auxiliary processes are left alone.** The layer stands aside in `gameoverlayui`,
  `steamoverlayrenderer`, `steamwebhelper`, `steamerrorreporter` and `steamfossilize`, where
  nothing needs neural rendering. Set `DLSSNR_ALLOW_OVERLAY=1` for the old behaviour.
- **The present path's waits are bounded.** A fence on the present path is given one second; on
  timeout the swapchain passes the frame through untouched instead of parking the game's render
  thread for the rest of the session.
- **GUI numeric fields are a slider plus a text input.** Every integer and float setting is a
  slider with an editable number beside it, rather than a spinbox.
- **Per-pass settings really compound.** Each pass blends its model output with its input, so a
  low intensity is a gentle refinement instead of a flattened picture. A toggle in the Passes
  dialog shares strength across active passes; another enables per-pass mode for a pass and makes
  the main model controls read-only while it is on. Turning that toggle **off** clears all that
  pass's override bits — leaving the field checkboxes ticked while the master was off used to pin
  every pass to `1.0` and silently defeat the main sliders.
- **Sharpness is applied by the layer.** `nvngx_dlssnr.dll` has no sharpening parameter, so the
  GUI slider drives an unsharp mask on the composed frame rather than an NGX key nobody reads.
- **Model sliders reach the running feature.** Intensity, tone, structure, skin structure, style,
  preset, auto mask and mask blend mode are written at feature creation *and* before every
  evaluate, as the reference Vulkan forwarder does. The helper also probes the driver parameter
  block for the real `Set(float)` / `Get(float)` vtable slots; the header's declared slots silently
  dropped every float write, which made all the strength controls look dead.
- **The model actually edits the frame again.** `DLSSNR.Intensity` and
  `DLSSNR.LocalStructureStrength` must stay at the DLL's own defaults: writing them through the
  probed float slots flips feature 18 into an identity answer on both 310.8 and 310.9. Those two
  keys are deliberately written through the declared C++ slot, which this DLL ignores; the GUI's
  Intensity still controls the layer's blend weight, so the slider behaves as before. The smoke
  test now asserts a non-zero model in/out difference, so this regression cannot come back
  unnoticed.
- **Global tone is a composition control.** WWM's `DLSSNRGlobalToneStrength` is not an NGX key; the
  layer applies it as a multiplier on the composition's tone transfer, with `1.0` preserving the
  old picture. Performance mode is shown for WWM parity only — the model has no matching parameter.
- **Motion units are effective.** The selected scale now reaches the model at create and evaluate
  time instead of being overwritten with `1.0` on every frame.
- **310.9 works through the same direct-NGX path as 310.8.** The installed `nvngx_dlssnr.dll`
  selects its own NGX contract by file size: 310.8 (~166 MB) uses the generic app id / SDK 14 /
  `UICorrection=0` that the published profiles were calibrated on, 310.9 (~266 MB) uses app id
  `0x24480451` / SDK 15 / `UICorrection=1`, matching the reference Vulkan forwarder. No launch
  options are needed. The experimental Streamline host, in-engine capture DLL and engine-guide
  plumbing are deliberately absent from this branch.
- **Preset 0 means "original model" on 310.9.** 310.9 ships two networks behind
  `DLSSNR.Hint.Render.Preset`: preset 1 is the original AARDWOLD weights that 310.8 also has, and
  preset 2 is the smaller FP8 model, which preset 0 selects by default. Auto therefore writes
  preset 1 on 310.9 so the 310.8 profiles keep behaving the same way; pick **Optimized FP8
  (Model B)** in the GUI to try the 310.9-only network. All 310.9 values are logged as
  `create tuning: preset=N (requested=M)`.
- **Game profiles are published** under [`game_profiles/`](game_profiles/), grouped by the GPU they
  were calibrated on.
- **Browser-video support lives in a separate project**,
  [van-thieu/DLSSNR-Video](https://github.com/van-thieu/DLSSNR-Video). This repository is for games.

Fork-specific environment controls:

```text
DLSSNR_ALLOW_OVERLAY=1          keep the layer active in Steam's auxiliary processes
DLSSNR_NGX_CONTRACT=auto|generic|wwm   one-line preset for the NGX contract
DLSSNR_NGX_APP_ID=0x...         override the auto-detected NGX app id
DLSSNR_NGX_SDK=13|14|15        override the auto-detected NGX SDK version
DLSSNR_NGX_UICORRECTION=0|1    override the auto-detected UI-correction setting
DLSSNR_POISON_OUT=1             diagnostic: fill pass 0's output before EvaluateFeature
```

`DLSSNR_NGX_CONTRACT` is for A/B testing one DLL under another contract; the normal path needs none
of these variables. The auto-detected values appear in the helper log as
`[ngx] nvngx_dlssnr.dll … MB -> … contract` and `[ngx] effective contract: …`.

### Smoke validation

`tools/smoke-3109.sh` builds, installs, starts the helper, runs the headless Vulkan smoke program
through the configured Proton runner, and checks the log for the contract, the real parameter
vtable slots, a successful `CreateFeature(18)`, the 310.9 model selection and the poison diagnostic.
The smoke program now uploads a detailed, slowly panning pattern instead of a flat clear, so the
model has something to work on.

A zero `model in/out patch mean absolute difference` means the model returned an identity image;
the smoke test now fails on that. A working run reports about 9/255 on the test pattern, and the
same difference appears in `shm proxy/answer` — i.e. the edit reaches the presented frame. The
poison check distinguishes a real edit from a write of the input image: zero there means the model
never wrote its output at all.

### Upgrading from 310.8 to 310.9

The upgrade is a DLL swap plus rebuilt host binaries — nothing is installed into
any game folder:

```bash
./tools/upgrade-3109.sh /path/to/nvngx_dlssnr.dll
```

The script backs up the installed DLL, installs the new one, rebuilds and
installs the layer/helper/GUI, then runs `tools/smoke-3109.sh`. On every helper
start the contract is re-detected from the DLL size: 310.8 gets the generic
app id / SDK 14 / `UICorrection=0`, 310.9 gets `0x24480451` / SDK 15 /
`UICorrection=1`, and preset 0 maps to the original model (preset 1) so the
310.8 profiles keep their behaviour. Rollback is just copying a `.bak-*` DLL
back over `nvngx_dlssnr.dll`; no rebuild is needed.

Note that this upgrades the *delivery path*, not the game's own NR toggle. A
title that never calls NGX evaluate on Linux still presents synthetic-guide
frames, which both DLL versions return unchanged.

### Known-good 310.9 profile

`game_profiles/rtx5090/3109-natural.ini` is the direct-NGX equivalent of the
OptiScaler configuration that was stable in the Cyberpunk session: **Preset 1**
(original AARDWOLD model, not the FP8 network), **one pass** (three passes made
the image metallic), `transfer=2` (native + edit), detail/colour 1.0, guard 2,
debug view and compare off, and Intensity 0.5 as the layer blend weight. With the
two-float workaround this produces a real edit on the smoke pattern and carries
it through to the presented frame.

Two rules from that session still matter: a game must be actually running its
own upscaler for NR to have a finished picture to edit, and debug/compare modes
or a disabled apply-model setting can make a working NR path look like a no-op.
Our layer's equivalent is `bypass=0` (composition enabled), `debug_view=0` and
`compare=0`, which are the defaults in this profile.

### Which control path affects which game

The desktop helper has two separate control paths, and only one applies to a
given game:

- **OptiScaler DLSS-NR control...** edits `OptiScaler.ini` and only affects games
  that actually run OptiScaler (e.g. Cyberpunk 2077). It is file-based: a game
  restart is required. It cannot affect a game running through our Vulkan layer.
- The **main settings tabs** write the shared-memory header and affect games
  running with `VKLayer_DLSS5=1` (e.g. ArcheAge Chronicles). Most values take
  effect on the next frame; model/preset/pass changes rebuild the feature.

The `[diag] model in/out patch mean absolute difference` line samples one 16x16
patch in the centre of the frame. A flat area there can report `0.0000` while
the rest of the frame is being edited. For a reliable check use **Capture frames**
and compare the full-size `before_*.png` / `after_*.png` pairs in
`$XDG_STATE_HOME/dlssnr/captures/`.

Live-game A/B on ArcheAge Chronicles found two settings that can silently kill
the edit: **Auto skin mask** (on gave ~1/255 model output, off ~5/255) and
**Cinematic style** (nearly zero). Composition must also be left with sane
values: Detail/transfer strength 1, Colour strength ~1.2 and Highlight guard 2.
Setting Detail to 0 makes the composition shader discard the edit even when the
model produced one. `bypass=1` shows the raw model answer (~7/255); `bypass=0`
composes it (~5.6/255, peaks ~116).

### OptiScaler control in the desktop helper

`dlssnr-gui` now has **OptiScaler DLSS-NR control...** in its gear menu. It is
the desktop equivalent of the Cyberpunk CET panel, but limited to the settings
that actually change the picture or can silently suppress it:

- **Model** — 1 = original AARDWOLD weights (same as 310.8), 2 = the 310.9 FP8 network.
- **Style**, **Passes**, **Transfer strength**, **Colour strength**, **Highlight guard**.
- **NR enabled**, **Apply model**, **Compare mode**, **Debug: amplified x20** — the four gates that
  produced every "no difference" state in the Cyberpunk session.

Three presets are provided: NR Off, Natural (original model, one pass) and Debug x20. The presets
also keep the keys that made NR apply at all (`RunBeforeSR=false`, `DeferredDLSS=false`,
`Transfer=4`, `WorkingScale=1.0`, `ApplyModel=true`, `Compare=0`, `DebugView=0`) while leaving the
rest of `OptiScaler.ini` untouched. The file is backed up before the first write, and the interface
reminds you that the game must be restarted — and that editing while it is running gets undone on
shutdown.

### Read-only in-game capture

`tools/capture_dll/build.sh` builds a diagnostic `winmm.dll` that loads an NGX
evaluate hook into the game. It logs the `DLSSNR.Color / Depth / MVec / Output`
pointers, Vulkan resource descriptions and D3D12 resource descriptions the game
passes to its own upscaler, so the helper's contract can be compared with a real
one. `tools/capture_dll/install.sh` stages it beside `wwm.exe` and sets
`winmm=native,builtin` in the game's prefix; launch with `VKLayer_DLSS5=1` only.
The log goes to `/tmp/dlssnr-capture.log` (`Z:\tmp\dlssnr-capture.log` in Wine).

This build is strictly **read-only**: it never copies pixels, never emits a
barrier, never changes a game image layout and never writes to shared memory.
The guide-copy experiments and their protocol-v23 SHM regions are not included.
Its WINMM exports are local stubs (to avoid a Wine loader deadlock), so audio
may be affected while it is installed. Back up the game's existing `winmm.dll`
before installing. The game must be restarted to load the new DLL.

## Where Winds Meet / DLSS 5 NR

Detailed findings, WWM's default parameters, enum meanings, the tested model
versions and the current limitations are documented in [`NR_FINDINGS.md`](NR_FINDINGS.md).

Short version: DLSS 5 NR **does** execute under Proton (the helper creates NGX
feature 18 in a Windows PE under Wine), but a clearly visible composed result in
Where Winds Meet is still unconfirmed. The in-game Neural Rendering toggle never
appears on Linux. With 310.9 installed, the helper selects WWM's contract and
runs the original model (preset 1) by default; the 310.9-only FP8 model is an
explicit choice. The model sliders reach the running feature at both create and
evaluate time, and WWM's global tone is applied by the layer's composition;
restart the helper and the game to load the rebuilt binaries before judging the
picture.

GUI controls are typed: toggles for booleans, dropdowns for enums (Style, Model /
preset, Performance mode, Mask blend mode, motion/HDR/compare modes, etc.) and
sliders for numeric values. Shared-memory protocol is version 22; all three
processes (layer, helper, GUI) must be rebuilt together when it changes.

## Features

- Vulkan implicit layer for native Linux games and Proton games.
- Fail-open design: if the helper is missing or neural initialization fails, games continue presenting original frames.
- Windows NGX helper runs under:
  - custom Steam compatibility tools such as Proton-CachyOS, Proton-GE, Wine-GE, and similar tools
  - system Wine with a managed prefix and vendored DXVK 2.7.1
- Synthetic motion vectors generated with `VK_NV_optical_flow` when available.
- HDR input: on an HDR swapchain the model is shown a float16 proxy of the frame's real light --
  PQ-decoded first when the swapchain carries PQ -- instead of a tone-mapped 8-bit copy.
- Qt GUI for live controls:
  - enable/disable neural processing
  - multi-pass rendering
  - DLSS5 Native/Natural/Cinematic presets
  - intensity, tone, structure, skin structure, and sharpness
  - per-pass overrides with a per-pass enable switch and shared-strength averaging
  - synthetic motion-vector enable, scale mode, and quality
  - saving and loading named setting profiles
  - importing the NVIDIA NGX DLLs (gear menu -> **NGX binaries**)
- CLI helper manager:
  - runner discovery
  - start/stop/status
  - diagnostics
  - NVIDIA NGX binary import
- XDG-aware paths:
  - config: `$XDG_CONFIG_HOME/dlssnr/config.ini`
  - runtime/SHM/PID: `/tmp/dlssnr-$UID/` (not `$XDG_RUNTIME_DIR`, which Steam's container makes private)
  - logs/state: `$XDG_STATE_HOME/dlssnr/`, fallback `~/.local/state/dlssnr/`
  - managed prefix: `~/.local/share/dlssnr/prefix/`

## Requirements

- NVIDIA GPU and NVIDIA driver.
- Vulkan loader.
- Qt 6 for the GUI.
- One of:
  - a custom Steam compatibility tool that bundles DXVK-NVAPI, such as Proton-CachyOS or Proton-GE
  - system Wine for the fallback path

Valve's official Proton releases and Proton Experimental are not targeted as primary runners because they do not bundle the required DXVK-NVAPI stack. System Wine can obtain the open-source runtime DLLs automatically.

## Wine Runtime DLLs

The system-Wine path needs `dxgi.dll` from DXVK and `nvapi64.dll` from DXVK-NVAPI. The helper resolves them in this order:

1. Existing files in the configured binaries folder (`$XDG_DATA_HOME/dlssnr/binaries` by default).
2. An installed compatible Proton tool.
3. Pinned releases downloaded from the official DXVK and DXVK-NVAPI GitHub projects, with SHA256 verification.

Downloaded files are cached in `$XDG_DATA_HOME/dlssnr/binaries` and are not NVIDIA NGX files. Set `DLSSNR_AUTO_DOWNLOAD=0` to require users to provide them manually. The upstream projects' licenses apply to these components; the project does not redistribute them in its packages.

## NVIDIA NGX DLLs

The public package does not include NVIDIA proprietary NGX DLLs.

Only `nvngx_dlssnr.dll` is required -- neural processing stays off without it. The rest are optional and
depend on the runner:

- `nvngx_dlssnr.dll` -- required (the model itself)
- `nvngx.dll`, `nvapi64.dll` -- used by the core/NVAPI path; optional under Proton, where DXVK-NVAPI
  already supplies NVAPI (the helper skips the vendored `nvapi64.dll` there)
- `sl.*.dll` -- Streamline DLLs; not loaded by this build

Import them with the CLI:

```bash
dlssnr-helper import-binaries /path/to/dlls
```

or from the GUI: gear menu -> **NGX binaries** -> **Import binaries...**. On first launch the GUI also
prompts to import when `nvngx_dlssnr.dll` is missing. Either way the files are copied into
`$XDG_DATA_HOME/dlssnr/binaries`; restart the helper afterwards to load them.

The personal package variant includes these DLLs. Only redistribute the personal variant if you have the rights to do so.

## Install From RPM

The RPMs are the packaged builds under `dist/`, produced by [Packaging](#packaging). Install with
`dnf` so the dependencies (Qt 6, the Vulkan loader) come with it:

Public package:

```bash
sudo dnf install ./dist/dlssnr-[0-9]*.x86_64.rpm
```

Personal package:

```bash
sudo dnf install ./dist/dlssnr-personal-*.x86_64.rpm
```

`wine` is a recommended package, not a hard dependency, so Proton-only users are not forced to install host Wine.

Installing also writes `~/.config/environment.d/dlssnr.conf` for each user -- a systemd user-session
snippet pinning `VK_INSTANCE_LAYERS="VK_LAYER_NV_dlssnr:VK_LAYER_NV_present"` so this layer orders
correctly alongside Smooth Motion. It takes effect on the next login, never overwrites an existing
file, and is removed on uninstall if you have not edited it.

### Updating an RPM Install

Stop the helper first if it is running, then upgrade in place -- user config, state and the managed
prefix survive the update:

```bash
dlssnr-helper stop
sudo dnf upgrade ./dist/dlssnr-[0-9]*.x86_64.rpm
```

(`rpm -Uvh ./dist/dlssnr-[0-9]*.x86_64.rpm` does the same job on systems without `dnf`.)
Relaunch any game that was presenting through the layer so it picks up the new layer library.

The two variants carry the same files and conflict with each other, so switching between them is a
swap, not an install:

```bash
sudo dnf swap dlssnr dlssnr-personal      # or the other way round
```

## Install From Tarball

The tarball runs on any x86_64 glibc distro -- Fedora, openSUSE, Debian and friends, and Arch and
CachyOS. Since `0.2.5-2` the GUI binary reaches Qt's meta-object data symbols through the GOT, so it
loads against both the default-visibility Qt (Fedora) and the protected-visibility Qt (Arch/CachyOS);
older tarballs die at exec on Arch-based systems with
`GNU_PROPERTY_1_NEEDED_INDIRECT_EXTERN_ACCESS`.

Extract the tarball (`*` matches whatever version you just built; use the
`dlssnr-personal-*` tarball for the personal variant):

```bash
tar -xzf dist/dlssnr-[0-9]*-linux-x86_64.tar.gz
cd dlssnr-*-linux-x86_64
```

User install, no root required:

```bash
./install.sh --user
```

System install:

```bash
sudo ./install.sh --system
```

For user installs, make sure `~/.local/bin` is in your `PATH`.

`install.sh` also writes `~/.config/environment.d/dlssnr.conf` (system installs:
`/etc/environment.d/dlssnr.conf`) pinning `VK_INSTANCE_LAYERS="VK_LAYER_NV_dlssnr:VK_LAYER_NV_present"`
so this layer orders correctly alongside Smooth Motion. It takes effect on the next login.

### Updating a Tarball Install

`install.sh` overwrites the files it owns in place, so an update is just the new tarball installed
over the old one -- user config, state and the managed prefix are not touched:

```bash
dlssnr-helper stop
tar -xzf dist/dlssnr-[0-9]*-linux-x86_64.tar.gz
cd dlssnr-*-linux-x86_64
./install.sh --user        # or: sudo ./install.sh --system
```

Relaunch any game that was presenting through the layer so it picks up the new layer library.

Stick to one install mode and one packaging format. The `--user` and `--system` trees and the tarball
and the RPM all own the same layer manifest, and the loader reads whichever it finds first -- if you
switched modes or came from the RPM, remove the other copy first (`sudo ./uninstall.sh --system`, or
`sudo dnf remove dlssnr`).

## First Run

Initialize configuration:

```bash
dlssnr-helper init
dlssnr-helper doctor
```

Start the helper:

```bash
dlssnr-helper start
```

Check status:

```bash
dlssnr-helper status
```

Stop the helper:

```bash
dlssnr-helper stop
```

GUI:

```bash
dlssnr-gui
```

## Game Usage

Launch a game with the layer enabled:

```bash
VKLayer_DLSS5=1 ./your_native_game
```

For Steam:

```text
VKLayer_DLSS5=1 %command%
```

The layer is disabled unless `VKLayer_DLSS5=1` is present.

The layer is intended to coexist with the Steam overlay. In Steam's own auxiliary processes it
stands aside rather than presenting through them -- see [This Fork](#this-fork). If a game crashes
during Vulkan device creation, make sure you are using `0.2.1-3` or newer.

## Game Profiles

Tuned settings for individual games live in [`game_profiles/`](game_profiles/), grouped by the GPU
they were calibrated on — currently an RTX 5090. Each file is a profile as written by `dlssnr_gui`,
so it can be copied straight into the folder the GUI reads:

```bash
cp game_profiles/rtx5090/AION2.ini ~/.config/dlssnr/profiles/
```

Restart `dlssnr-gui` afterwards and pick the profile from the dropdown. See
[`game_profiles/README.md`](game_profiles/README.md) for the list and for how to refresh a profile
after changing it in the GUI.

## Steam / Proton Containers

Steam games run inside the Steam Linux Runtime / `pressure-vessel` container, which gives the game a
**private** `tmpfs` at `$XDG_RUNTIME_DIR`. Anything the helper puts there is simply not present inside
the game, so the layer would create its own empty mapping at a path that reads identically in the log
and then wait forever for a helper that is answering on the other file:

```text
[dlssnr-layer] [shm] attached /run/user/1000/dlssnr/shm.bin seq_req=0 seq_resp=0
[dlssnr-layer] [shm] no answer in 20 ms x4 (helper not running); passing frames through
```

For that reason the mapping lives in **`/tmp/dlssnr-$UID/`**, which the container bind-mounts from the
host. Nothing needs to be added to the launch options for this; `VKLayer_DLSS5=1 %command%` is enough.

If you saw the symptom above with an older build, remove the mapping it left behind:

```bash
rm -rf "$XDG_RUNTIME_DIR/dlssnr"
```

`dlssnr-helper doctor` reports a leftover if one is still there.

### Custom `DLSSNR_SHM` paths

If you point `DLSSNR_SHM` somewhere else, that directory has to be visible inside the container as
well. Either keep it under `/tmp`, or expose it:

```text
PRESSURE_VESSEL_FILESYSTEMS_RW=/home/USERNAME/.local/share/dlssnr VKLayer_DLSS5=1 %command%
```

## Runner Discovery

Custom compatibility tools are discovered from:

```text
$XDG_DATA_HOME/Steam/compatibilitytools.d
~/.var/app/com.valvesoftware.Steam/data/Steam/compatibilitytools.d
~/snap/steam/common/.local/share/Steam/compatibilitytools.d
$XDG_DATA_DIRS/steam/compatibilitytools.d (each entry, plus /usr/local/share and /usr/share always)
```

System-wide tools (CachyOS ships Proton-CachyOS under `/usr/share/steam/compatibilitytools.d`) are
discovered from every directory in `$XDG_DATA_DIRS` and, because Steam Runtime rewrites that
variable inside its container, from the XDG defaults `/usr/local/share` and `/usr/share` regardless.
User directories are scanned first, so a user-installed tool wins ties against a system copy.

List discovered runners:

```bash
dlssnr-helper runners
```

You can also set a custom runner path manually in:

```text
~/.config/dlssnr/config.ini
```

Example:

```ini
runner_type=proton
runner_path=/path/to/compatibilitytools.d/Proton-CachyOS/proton
```

## Diagnostics

Useful commands:

```bash
dlssnr-helper doctor
dlssnr-helper runners
dlssnr-helper status
dlssnr-helper config
```

If you previously used an older build, remove stale shared-memory files:

```bash
rm -f /tmp/dlssnr_shm.bin
rm -rf "${XDG_RUNTIME_DIR:-/nonexistent}/dlssnr"
```

Current builds use `/tmp/dlssnr-$UID/shm.bin` by default, so neither games nor the helper need `DLSSNR_SHM` set manually -- including under Steam's container.

Logs are written to the XDG state directory:

```text
$XDG_STATE_HOME/dlssnr/helper.log
```

Fallback:

```text
~/.local/state/dlssnr/helper.log
```

## Building From Source

Install build dependencies:

- `clang`, `clang++`, `llvm-ar`, and `llvm-strip`
- `meson` and `ninja`
- `mingw64-gcc-c++` (MinGW headers, libraries, and runtime sysroot for the Clang Windows target)
- `qt6-qtbase-devel` for the GUI
- `qt6-linguist` (Fedora), `qt6-l10n-tools` (Debian/Ubuntu) or `qt6-tools` (Arch) for the compiled UI
  translations -- optional; without `lrelease` the build just skips them and the interface keeps its
  built-in English strings
- `rpm-build` if you want the RPMs
- `glibc-devel.i686`, `libstdc++-devel.i686`, `libgcc.i686`, and `libatomic.i686` for the
  required 32-bit layer

Vulkan headers are vendored, so no Vulkan devel package is needed.

The build does not need any NVIDIA binary. A top-level `dlssnr/` directory -- the NGX DLLs and the
OptiScaler drop the helper is pointed at -- is imported per machine and is gitignored for that
reason; it must never be committed.

Build everything with Clang:

```bash
tools/meson-build.sh
```

This coordinates native 64-bit Linux, 32-bit Linux, and Windows GNU PE targets. The Windows
binaries are intended to run under Wine or Proton and do not require a native Windows SDK or
compiler. Builds are side-effect free; install a package or use the packaging scripts to install
the Vulkan layer manifest. The Linux command-line tools are fully static, and the layer/GUI embed
their C++ runtimes where supported. The Vulkan loader, Qt, graphics, and system C libraries remain
dynamic system dependencies.

Build and package in one step:

```bash
./packaging/make-dist.sh tar     # + the .tar.gz tarballs (public + personal)
./packaging/make-dist.sh rpm     # + RPMs (public + personal)
./packaging/make-dist.sh deb     # + DEBs (public + personal)
./packaging/make-dist.sh         # + tarballs and RPMs
./packaging/make-dist.sh all     # + tarballs, RPMs, and DEBs
```

Outputs:

```text
build/native/layer_linux/libVkLayer_NV_dlssnr.so  64-bit layer
build/linux32/layer_linux/libVkLayer_NV_dlssnr.so 32-bit layer
build/windows/windows/dlssnr_helper.exe           Windows NGX helper
build/windows/windows/smoke.exe                   smoke-test program
build/native/tools/runner_probe                   runner discovery probe
build/native/tools/dlssnr-shmctl                  shared-memory settings CLI
build/native/gui/dlssnr_gui                       Qt GUI
build/native/test_gui/binder_test                 GUI binder regression test
```

## GUI Settings

Start the GUI with:

```bash
dlssnr-gui
```

Every setting is a row in the scrolling list, grouped by what it acts on. Numeric settings are a
slider with an editable number beside it: drag the slider to approximate the value, or type an
exact one into the box and press Enter. The two stay in step. The model's own profile is under
**Model**, as `Style`:

```text
Default     maps to DLSSNR.Style 0
Natural     maps to DLSSNR.Style 1
Cinematic   maps to DLSSNR.Style 2
```

Motion vectors are under **Motion**:

```text
Estimate motion vectors   on by default
Motion quality            Fast, Balanced (default), Quality
Motion units              Normalised, Pixels (default), UV 0..1
```

The generated optical-flow field is in pixel units, so **Pixels** is the matching choice;
Normalised and UV scale the field for a model that expects those units.

**Sharpness** (Rendering → Neural rendering) is an unsharp mask applied by the layer to the final
composed frame, not a model parameter — the DLSS-NR DLL has no sharpening input. **Global tone** in
the same group is likewise applied by the layer, as a multiplier on the tone transfer: `1.0` is
neutral, `0` keeps the game's own light, and values above `1` push the model's relighting further.
**Performance mode** is a WWM-config parity control with no matching NGX key, so it does not change
the image. The **Model mask** and **Auto skin mask** controls were removed: the mask has no NGX
counterpart, and Auto skin mask suppressed the model edit on the synthetic guides this helper
supplies. Both fields remain in the shared-memory header at their benign defaults for profile
compatibility.

The profile dropdown above the list holds saved profiles. **Save** writes the current settings under
the name it asks for, pre-filled with the selected profile's name; the **✕** beside an entry
deletes it. Profiles live in `~/.config/dlssnr/profiles/` as plain `.ini` files, and the dropdown is
filled once at startup, so a file copied in while the GUI is running appears only after a restart.
See [Game Profiles](#game-profiles) for ready-made ones.

The **Per-pass settings** dialog has a toggle at the top, **Average pass strengths**: on, each
active pass contributes `intensity / active passes` to the chain, so a gentle final pass cannot set
the whole picture's strength; off, each pass uses its own intensity directly.

Each pass tab has **Use per-pass settings for this pass**. Turn it on to take that pass over from
the main controls: the main model controls then become read-only (with a note explaining why), so
the two sets cannot disagree. Inside a tab, fields are sparse: each row has its own checkbox, and a
field left unchecked follows the global value rather than restating it.

Settings are written to shared memory and take effect on the next processed frame. Closing the GUI requests a helper stop, so the helper does not need to be stopped manually.

The gear menu (bottom right) also holds **NGX binaries**: import the NVIDIA DLLs into
`$XDG_DATA_HOME/dlssnr/binaries`, or open that folder to place them yourself. On first launch, if
`nvngx_dlssnr.dll` is not there, the GUI prompts to import it -- otherwise the helper can only report
"no NGX binaries" and games keep presenting their own frames.

## Synthetic Motion Vectors

The helper can generate screen-space motion vectors between `Frame[N-1]` and `Frame[N]` and bind them to `DLSSNR.MVec` before calling Feature 18.

Current behavior:

- `DLSSNR.Depth` is left as `nullptr`.
- `DLSSNR.UseAutoMask` is no longer exposed in the GUI and is written as `0`: a live-game A/B measured ~1/255 model output with it on versus ~5/255 off. Cinematic style also reduced the edit to nearly zero, so the published profile uses Standard style.
- `DLSSNR.Reset` is set on the first frame and on simple CPU-detected scene cuts.
- NVIDIA Optical Flow (`VK_NV_optical_flow`) is used when available.
- The helper keeps optical-flow input images in VRAM and runs the flow pass before `VULKAN_EvaluateFeature(18)`.
- `DLSSNR.MVec` is filled as `R16G16_SFLOAT` half-float vectors in source-pixel units, current-frame-to-previous-frame by default.
- The flow output is decoded, deadzone-filtered and upscaled entirely on the GPU by a compute pass (one shader variant per flow format, `R16G16_SFIXED5_NV` or `R16G16_SFLOAT`). If that pass cannot be built, estimated motion vectors are disabled rather than converted on the CPU.
- Motion-vector quality controls the NVOF performance level and output grid: Fast prefers a smaller grid, Balanced uses a medium grid, and Quality prefers full-resolution flow.

Environment controls:

```text
DLSSNR_MVEC=0                 disable synthetic motion vectors
DLSSNR_MVEC_DIRECTION=0       use previous-to-current flow direction instead of current-to-previous
DLSSNR_MVEC_COMPUTE=0         disable the GPU deadzone pass (disables estimated motion vectors)
DLSSNR_MVEC_DEBUG=1           log first few flow/MVec statistics
DLSSNR_SCENE_CUT=0            disable scene-cut reset detection
DLSSNR_SCENE_CUT_THRESHOLD=55 mean luma difference threshold
```

Transport controls (read by both the layer and the helper):

```text
DLSSNR_DMABUF=0               disable the dma-buf zero-copy transport (host copies instead)
```

Build:

```bash
tools/meson-build.sh
```

Test parameter ingestion:

```bash
DLSSNR_HELPER_EXE="$PWD/build/windows/windows/dlssnr_helper.exe" DLSSNR_VERBOSE=1 DLSSNR_TIME=1 ./dlssnr-helper start
WINEPREFIX="$HOME/.local/share/dlssnr/prefix/pfx" \
PROTON_ENABLE_NVAPI=1 \
STEAM_COMPAT_DATA_PATH="$HOME/.local/share/dlssnr/prefix" \
VKLayer_DLSS5=1 \
DLSSNR_SMOKE_FRAMES=5 \
"$HOME/.local/share/Steam/compatibilitytools.d/Proton-CachyOS Latest/proton" run "$PWD/build/windows/windows/smoke.exe"
```

Expected helper log lines:

```text
[mvec] NV optical flow enabled ... gpu_convert=1 dir=1 xfer=1
[params] evaluate contract set: ok ... UseAutoMask=1 ... depth=null
[params] MVecScaleX=<selected mode> MVecScaleY=<selected mode>
[mvec] first optical-flow pass completed
[time] passes=1 ... flow=... eval=... total=... ms
```

If optical flow is unavailable, the helper falls back to zero motion vectors and continues without disabling neural processing.

## HDR Input

A game presenting in HDR used to be shown to the model as an 8-bit tone-mapped copy: the highlights
the model exists to judge were compressed away before it ever saw them. With the HDR path on, the
proxy crosses as `R16G16B16A16_SFLOAT` carrying linear light normalised by the white point, and the
model -- asked to create itself as HDR -- works on the frame's real range.

Detection is automatic. A float swapchain (`R16G16B16A16_SFLOAT`) is linear light; a 10-bit swapchain
whose colour space is HDR10/PQ carries ST 2084 code, which is decoded to linear nits on the way in
and re-encoded on the way out. A 10-bit swapchain in an SDR colour space is just more precision on a
finished picture and stays on the 8-bit path.

The GUI's **HDR input** row (Composition tab, Color group) decides what happens with that:

```text
Auto              HDR when the swapchain is HDR (default)
Off               8-bit proxy whatever the game presents
Force float16     float proxy even for an SDR swapchain -- an A/B tool, not a preference
```

`dlssnr-shmctl <shm> set hdrmode 0|1|2` does the same from a shortcut.

Three things have the last word over the layer's detection, in this order: the device (it must be
able to hold a float16 storage surface), the model (its feature contract is asked for HDR, and if it
refuses the helper rebuilds everything 8-bit on its own and says so in the log), and the frame
(it is never read at the wrong width -- the frame that switches formats is presented as the game
drew it, one frame, rather than misread). The GUI status line shows what was detected and which
proxy is live.

The white point means the same thing on both paths -- the composition works in units where 1.0 is
paper white -- but on a PQ frame it acts as a multiplier on the fixed 203-nit reference rather than
dividing an unknown game scale. Measured white point works on HDR frames too: the meter measures
light, not code.

## Packaging

Everything lands in `dist/`. The tarballs are staged from the coordinated Meson build directories
(running `make-dist.sh` builds first if the artifacts are missing), and the RPMs install the staged
tarball as their payload, so an RPM build also leaves the tar.gz behind.

```bash
./packaging/make-dist.sh          # tarballs + RPMs
./packaging/make-dist.sh tar      # tarballs only
./packaging/make-dist.sh rpm      # RPMs only
./packaging/make-dist.sh deb      # DEBs only
./packaging/make-dist.sh all      # tarballs + RPMs + DEBs
```

Both variants are always staged: `dlssnr` (public, no NVIDIA DLLs) and `dlssnr-personal` (bundles the
DLLs from `binaries/`). The public package does not include NVIDIA DLLs. The personal package does --
only redistribute it if you have the rights to do so.

Artifacts:

```text
dist/dlssnr-<version>-<release>-linux-x86_64.tar.gz
dist/dlssnr-personal-<version>-<release>-linux-x86_64.tar.gz
dist/dlssnr-<version>-<release>.fcXX.x86_64.rpm
dist/dlssnr-personal-<version>-<release>.fcXX.x86_64.rpm
```

### Making a Release

1. Bump `Version:` in both specs and the `DLSSNR_VERSION` default in `packaging/make-dist.sh`.
2. Bump `%global pkg_release` in **both** specs together. The tarball name is read from
   `dlssnr.spec` and both specs unpack that same tarball, so the two releases must match.
   `DLSSNR_VERSION` / `DLSSNR_RELEASE` env-var overrides are available for throwaway builds.
3. Add a `%changelog` entry to both specs.
4. Build everything and package it:

   ```bash
   ./packaging/make-dist.sh
   ```

   Meson tracks compiler and linker changes and rebuilds affected targets, so stale GCC-built
   binaries cannot slip into a tarball.

## Uninstall

RPM:

```bash
sudo dnf remove dlssnr
```

or:

```bash
sudo dnf remove dlssnr-personal
```

Tarball installs -- the scripts ship inside the tarball, so run them from the extracted tree (the
same tree you installed from; an update's tree removes the files fine too):

```bash
./uninstall.sh --user
```

Tarball system install:

```bash
sudo ./uninstall.sh --system
```

Both modes remove the binaries, the desktop entry, the per-architecture layer manifests
(`VK_LAYER_NV_dlssnr.*.json`) and the `environment.d/dlssnr.conf` layer-order snippet, so the loader
stops looking for the layer. Add `--purge` to also remove user config, state, runtime data, and the
managed prefix. The RPM removes the snippet too, but only if it is still exactly what the package
wrote.

## Troubleshooting

If the helper starts and immediately logs `shutting down`, update to `0.2.1-3` or newer and remove stale runtime state:

```bash
rm -f "/tmp/dlssnr-$UID/shm.bin"
```

If a Steam game crashes in `steamoverlayvulkanlayer.so`, update to `0.2.1-3` or newer.

If the layer logs that it is standing aside, that is Steam's own process rather than the game, and
it is expected:

```text
[dlssnr-layer] [layer] standing aside: this is gameoverlayui, not the game
```

If the layer logs that the frame was not submitted to the queue being presented, that frame's work
went to a different queue, so it cannot be ordered behind the capture copy here and is passed
through untouched:

```text
[dlssnr-layer] [layer] frame was not submitted to this queue; passing it through rather than taking the application's wait semaphores
```

If the game stops on its render thread and then reports a watchdog crash, with the layer logging a
fence that never landed, the present path gave the frame up rather than waiting on it forever:

```text
[dlssnr-layer] [layer] leg2 fence still pending after 1000 ms; swapchain passes through
[dlssnr-layer] [layer] present fence still pending after 1000 ms; swapchain passes through
```

The frame is presented untouched -- the application keeps its wait semaphores either way -- so the
game keeps running; that frame is simply not neural-rendered.

If a Steam/Proton game logs `no answer ... (helper not running)` while the helper is waiting for
frames, it is on a different mapping than the helper -- see [Steam / Proton
Containers](#steam--proton-containers).

If you run Smooth Motion alongside this layer, the two implicit layers can end up in the wrong order
and the frames are layered incorrectly. The installers pin the order via
`VK_INSTANCE_LAYERS="VK_LAYER_NV_dlssnr:VK_LAYER_NV_present"` in `~/.config/environment.d/dlssnr.conf`
(see [Install From Tarball](#install-from-tarball)); if you installed before `0.2.5-3`, add that file
yourself and log out and back in.

## Important Notes

- The helper and game run in separate processes. Where the driver allows it, frames cross as
  dma-buf memory (`VK_EXT_external_memory_dma_buf`) and stay in VRAM end to end;
  `DLSSNR_DMABUF=0` turns that off. The helper exports both images that cross the boundary and
  names them in the shared header; the layer adopts each descriptor with `pidfd_getfd` (falling
  back to `/proc/<pid>/fd` on older kernels), which needs the same uid and a permissive yama
  setting (`ptrace_scope` 0). Any step that cannot be honoured -- no extension, a refused export,
  a blocked descriptor adoption -- falls back to the
  host-transport path, and then to plain staging copies, so the frame always crosses somehow.
- The layer currently assumes a present-time swapchain layout that works for the tested games and emulators. Some games may need layout handling work.
- The present path does not consume the application's wait semaphores; they are handed back on the
  present unchanged. The capture copy is ordered behind the application's own submit by queue
  order, and only when that submit went to the queue being presented -- otherwise the frame is
  passed through untouched.
- Steam runtime issues may require per-game or per-runtime debugging.
- Do not use the personal package publicly unless you are certain you may redistribute the bundled NVIDIA binaries.

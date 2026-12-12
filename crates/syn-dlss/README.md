<div align="center">

# syn-dlss

**DLSS 5 for the synshell desktop — NVIDIA's neural rendering for Linux games, Wine games and the video player: one window to switch it on, tune the picture and run the NGX helper.**

[Русский](README.ru.md) · [Website](https://alexeyev.dev/synshell/syn-dlss/)

</div>

syn-dlss is the window of the `syn-wine-dlss5` package — a fork of [DLSS5VKLayer](https://github.com/bmitch87/DLSS5VKLayer) that lives in [`crates/syn-wine/dlss5`](../syn-wine/README.md#dlss-5-dlss5). The Vulkan layer `VK_LAYER_NV_dlssnr` (64 and 32 bit) hands the frames of a game to the `dlssnr_helper.exe` helper, which runs under [syn-wine](../syn-wine/README.md) and loads NVIDIA NGX and the DLSS 5 model; the edited frame goes back to the game. syn-dlss replaces the Qt window of the fork.

## Features

- **Presets** — built-in (Standard, Natural, Cinematic, Soft, Two passes), game profiles of the [van-thieu](https://github.com/van-thieu/DLSS5VKLayer/tree/main/game_profiles) fork (RTX 5090: “Natural 310.9”, “Cinema ×3” for Marvel Rivals, ArcheAge, Aion 2), sets from community discussions (“Cinema, one pass”, “Cinema ×2 at half strength”, Visual Enhancer, “Restrained” after a ReShade guide) and your own: save the current settings, update, rename, delete (`~/.config/dlssnr/profiles`, compatible with the fork's Qt window). Changes after picking one are marked “modified” — undo them or write them into the preset. On/off, the toggle key and comparison are not part of a preset.
- **Model passes** — a chain of passes: add, duplicate, reorder, remove; any field of a pass (style, strength, local structure and tone, skin, sharpness, model variant, auto mask) is either its own or taken from the shared settings — “own”/“shared” shows at the field, ↺ returns it to shared. Every pass is one more full model run, so the time grows with each.
- **Super Resolution** — upscaling with the DLSS SR model. In the [video player](../syn-video-player/README.md) a clip is shown at the mode's size (DLAA, ×1.5, ×1.7, ×2, ×3). In games the layer upscales on the game's own device when the game picked a resolution smaller than its window (Wine's fullscreen mode): the real swapchain is window-sized, the game gets images of its own size, and DLSS SR replaces the driver's stretch. Order: DLSS 5 on the small frame (faster) or on the upscaled one (more detail). The models are NVIDIA's proprietary files: `nvngx_dlss.dll` (video) and `libnvidia-ngx-dlss.so.*` (games, from the [DLSS SDK](https://github.com/NVIDIA/DLSS)); “Connect…” takes the whole SDK folder, “Find on disk” picks the newest version. A finished frame carries neither camera jitter nor engine motion vectors, so this upscale is sharper than a stretch but below DLSS inside a game. 32-bit games get no SR (the NGX SDK has no 32-bit loader).
- **New fork settings** — model variant (310.9: original or the lighter FP8 network), mask blend, global tone, “Split strength across passes”; sharpness works for video too (an unsharp mask, like the layer's).
- **Resets** — every settings group has its own reset button, passes reset to “one, like the shared settings”, plus “Reset everything”.
- **Main page** — neural rendering on or off, style (Default, Natural — gentler with faces, Cinematic — with a film tone), motion quality (Fast, Balanced, Maximum), effect strength, “Develop” (the model's local tone) and sharpness, a before/after wipe in the frame.
- **Where it works** — “syn-wine games”: the layer in every program of syn-wine without any variable, from its next start; Steam games: a launch-options line `VKLayer_DLSS5=1 %command%` to copy; the [video player](../syn-video-player/README.md): the “Filters” button in its header, with its own video profile.
- **Per-game settings** — the layer reports the running game; “Save for this game” keeps its own settings, “Forget” returns it to the shared ones. Game profiles live next to the presets.
- **All settings** — tabs for fine tuning: Rendering (model variant, intensity, local structure and tone, skin, passes, model resolution up to supersampling), Quality (motion vectors estimated by the GPU optical flow, HDR input, 16-bit intermediates), Composition (detail and colour strength, colour bound, highlight guard, how the answer is applied, white point), Inspect (side-by-side and wipe comparison, hold frame, debug views, toggle key, before/after frame captures), Helper (runner, rebuild spacing, log, reset).
- **Helper status** — start, stop and restart the helper; the model time per frame, upload and readback, video memory and NGX features. When the synaptixd neural networks keep the video memory busy, “Free” asks synaptixd to unload them.
- **Model import** — the model `nvngx_dlssnr.dll` is NVIDIA's proprietary file and is not shipped: “Import…” takes a folder or file (with `nvngx.dll`, `nvapi64.dll`, `sl.*.dll` and licenses if present), “Find on disk” looks for it in Steam games and downloads.
- **Computer window** — its own title bar, the desktop theme follows live; 14 languages.

## Install

`syn-wine-dlss5` is not published to AUR; it is built from the synshell repository (x86_64, NVIDIA):

```sh
cd crates/syn-wine/dlss5/packaging
makepkg -si
```

Depends on `syn-wine`, `nvidia-utils`, `vulkan-icd-loader`, `pciutils`; optional `lib32-vulkan-icd-loader` for 32-bit Vulkan games. DXVK comes from syn-wine (`/usr/share/dxvk`), DXVK-NVAPI is in the package, the NGX core comes from the NVIDIA driver. **The window alone, from source:** `cargo build --release -p syn-dlss`.

## Usage

A game needs Vulkan frames: for Direct3D 8–11 — DXVK (Proton has it; in syn-wine — `setup-dxvk install`).

```sh
syn-dlss                          # the window
dlssnr-helper start               # start the helper (the layer also starts it itself; DLSSNR_AUTOSTART=0 — off)
dlssnr-helper status | stop | doctor
dlssnr-helper import-binaries DIR # import nvngx_dlssnr.dll and companions
VKLayer_DLSS5=1 game              # the layer in a Linux game; in Steam: VKLayer_DLSS5=1 %command%
syn-dlss --screenshot shot.png --size 760x860 --tab quality
                                  # window snapshot (tabs: rendering, quality, composition, inspect, helper)
syn-dlss --screenshot shot.png --dialog pass:2   # snapshot with a pass dialog (or presets, save-preset)
```

## Part of synshell

syn-dlss is one of the applications of [synshell](../../README.md) — a Wayland desktop environment in Rust for computers and phones, built on the [syngui](https://github.com/VitaminDB/syngui) UI framework.

## License

syn-dlss — GPL-3.0-only; the `syn-wine-dlss5` package (layer and helper of the DLSS5VKLayer fork) — AGPL-3.0-only, with DXVK (Zlib) and DXVK-NVAPI (MIT).

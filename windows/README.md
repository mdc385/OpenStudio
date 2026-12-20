# OpenStudio for Windows — v1.8.1

100% Rust desktop image studio (egui / eframe 0.38, wgpu) that runs local AI models on your own
PC and serves the OpenStudio Android client over Wi‑Fi. Created by **themdc (mdc385 · Xoventic)**.

- `studio/` — the app crate (`src/main.rs`, `src/prompt_algo.rs`, embedded fonts / icons / model icons / 7zr)
- `installer/` — installer & uninstaller crate (`OpenStudio-Setup-1.8.1.exe`)
- `sana_sprint_server.py` — local diffusers worker for Sana-Sprint (`127.0.0.1:8189`)

## How it works

The installer ships **only the app** (≈25 MB). Everything heavy is downloaded on demand into the
app's own folder, so the same `OpenStudio.exe` works from the installed location or a dev checkout:

```
OpenStudio\
  OpenStudio.exe                 the app
  sana_sprint_server.py          SANA-Sprint worker (run by the embedded Python)
  uninstall.exe                  uninstaller (copy of the setup exe)
  runtimes\ComfyUI_windows_portable\   ComfyUI 0.49 + embedded Python 3.13 + PyTorch CUDA + diffusers + GGUF loader
  models\checkpoints\waiIllustriousSDXL_v170.safetensors
  models\checkpoints\NoobAI-XL-v1.1.safetensors
  models\diffusion_models\z-image-turbo-Q4_K_M.gguf
  models\text_encoders\qwen_3_4b_fp8_mixed.safetensors
  models\vae\ae.safetensors
  models\sana-sprint-0.6b\...    Sana-Sprint 0.6B diffusers folder (Gemma‑2 text encoder, transformer, VAE…)
  data\                          settings.cfg, prompt_history.jsonl, conversations\, workspaces\,
                                 comfy.log, sana_sprint.log, runtime_install.log, comfy_output\…
```

- ComfyUI is started with `--models-directory <app>\models` and its output/temp/input redirected to `data\`.
- Generated images are saved to **`Pictures\Library`** (`<name>.png` + `<name>.json` sidecar with prompt,
  model, seed, size, time and NSFW flag).
- The app resolves every path from `std::env::current_exe()` — there are no hard-coded drive paths.

## Runtimes & Models (in-app download manager)

Click the **download icon** left of the VRAM meter in the title bar (amber dot = setup incomplete,
green dot = update available) or let the app open the popup automatically on first launch:

- **THIS PC strip** — at the top of the popup the app shows the hardware the models will run on:
  GPU name + VRAM + driver with a **CUDA ready** / **GPU not supported** chip (no NVIDIA GPU ⇒ the
  runtime warns that CUDA is unavailable), plus CPU model (cores/threads), RAM (total/free) and free
  space on the drive that holds the app folder.
- **Per-model fit check** — every model row carries a compatibility chip and a per-component check
  line against your real hardware:
  | Model | VRAM min / recommended | RAM | Notes |
  |---|---|---|---|
  | Z-Image-Turbo 6B | 8 GB / 12 GB | 16 GB | `Low VRAM · slower` on 8 GB cards (offloads text encoder) |
  | Illustrious XL v17 | 6 GB / 8 GB | 16 GB | SDXL checkpoint |
  | Sana-Sprint 0.6B | 6 GB / 8 GB | 16 GB | 0.6B DiT + Gemma-2 |
  | NoobAI-XL v1.1 | 6 GB / 8 GB | 16 GB | SDXL, Danbooru + e621 tags |
  Chips: **Fits your PC** (green), **Low VRAM · slower** (amber), **VRAM too low** / **Needs more RAM** /
  **Not enough disk** / **GPU not supported** (red). The third line shows each part separately, e.g.
  `VRAM 8/12 GB: tight (offload) · RAM 32/16 GB: OK · Disk 226 GB: OK · CPU 12T: OK`.
  The *Download* button is disabled when the free disk space cannot hold the model (the text line shows
  the reason). The model dropdown in the composer appends the same short fit hint, and the
  **Model & System** popup lists all four models with their chips under **MODEL FIT — THIS PC**.
- **RUNTIME** — one click downloads the official ComfyUI portable Nvidia build (`Comfy-Org/ComfyUI`
  latest release, ≈2 GB), extracts it with the bundled 7zr, installs the `ComfyUI-GGUF` custom node
  (needed by Z-Image-Turbo) and runs `pip install diffusers accelerate gguf sentencepiece protobuf`
  for Sana-Sprint. Progress shows download bytes / percentage and the current step. Can be removed again.
- **MODELS** — each model has its own *Download* and *Remove* button, plus *Download all*:
  | Model | Files (from Hugging Face) | Size |
  |---|---|---|
  | Z-Image-Turbo 6B | `unsloth/Z-Image-Turbo-GGUF` (Q4_K_M) + `Comfy-Org/Z-Image-Turbo` (qwen_3_4b fp8 text encoder, ae VAE) | 9.8 GB |
  | Illustrious XL v17 | `LyliaEngine/waiIllustriousSDXL_v170` | 6.9 GB |
  | Sana-Sprint 0.6B | `Efficient-Large-Model/Sana_Sprint_0.6B_1024px_diffusers` (14 files) | 7.8 GB |
  | NoobAI-XL v1.1 | `Laxhar/noobai-XL-1.1` (SDXL checkpoint, NSFW-capable anime / cartoon) | 7.1 GB |
  Downloads stream into `*.part` files with HTTP-Range resume and retries, verify the exact byte
  size, then move into `models\`. Removing a model deletes its files (freeing the space) and the
  model disappears from the model menu and from the phone's list.
- **UPDATE** — the app checks `https://api.github.com/repos/mdc385/OpenStudio/releases/latest`
  a few seconds after launch (and on *Check for updates*). If a newer release exists, the popup shows
  *“Update available: vX.Y.Z”* with an **Update to X.Y.Z** button: it downloads the new
  `OpenStudio-Setup-*.exe` from the GitHub release, runs it with `--update --dir <app folder>` and
  exits. The installer kills the old process, replaces the app files (keeping `models\` and `runtimes\`)
  and launches the new version.
- Footer: *Open folder*, *Uninstall* (when installed) and *Done*.

The phone's `/api/ping` reports only the **installed** model keys plus `runtime: true/false`, so the
Android app shows exactly the models this PC can run.

## App features

- Borderless custom title bar, sidebar with workspaces + saved conversations, tabs, command palette (Ctrl+K),
  settings popup, light/dark themes, full English + العربية (RTL, IBM Plex Sans Arabic).
- Models: **Z-Image-Turbo 6B** (ComfyUI GGUF, 8 steps), **Illustrious XL v17** (ComfyUI SDXL, 28 steps,
  anime tags), **Sana-Sprint 0.6B** (diffusers worker `sana_sprint_server.py`, 2 steps, 1024 px) and
  **NoobAI-XL v1.1** (SDXL checkpoint, Euler, CFG 5, 30 steps, CLIP layer −2;
  full Danbooru + e621 knowledge — anime, cartoon, furry and NSFW-capable, with the strongest prompt
  understanding of the four). For NoobAI the app prepends the recommended quality tags
  (`masterpiece, best quality, newest, absurdres, highres`) unless your prompt already contains quality
  tags, and uses a quality / censorship negative prompt (censored, mosaic, bar censor, bad hands, text…)
  instead of the model's official SFW negative so anime + cartoon + NSFW content is not suppressed.
  Models that are not installed are marked *“not installed — open Runtimes & Models”*.
- **Library** (`Pictures\Library`): justified gallery with a toolbar — **model filter chips with counts**
  (All / Z-Image / Illustrious / Sana / NoobAI), **prompt search** (with clear button), **newest/oldest sort** —
  and a live “showing X of Y” subtitle. Viewer: keyboard ←/→ follows the filtered order (skipping locked
  NSFW items), counter, copy prompt, reveal in Explorer, share, NSFW toggle, full metadata line with the
  creation date and a **Delete** pill (first click arms *Confirm delete?*, second click moves the PNG and
  its sidecar JSON to the Windows Recycle Bin and advances to the next image). Share dialog
  (image / image + prompt, copy, save a copy to `Pictures\Library\Shared`, reveal in folder).
- **NSFW lock** (secret code **385**): mark any image NSFW; locked images are hidden in chat and library
  until unlocked for the session (re-lock button). State is stored in the sidecar JSON.
- **Model & System popup** (click the VRAM meter): CPU / GPU / RAM / VRAM / disk bars, hardware identity
  line (CPU model / cores / threads, RAM, app-disk free space), current model, ComfyUI status,
  **Model fit — this PC** (all four models vs your VRAM/RAM/disk), model log.
- **Power card** (click the online pill): stop the servers & free GPU VRAM (ComfyUI + SANA worker + LAN
  server) or shut down Windows. The phone gets a clear “servers are stopped” message.
- **Android link**: LAN server on `:8765` (access code protected), UDP discovery on `:45678`.
  Endpoints: `/api/ping`, `/api/generate`, `/api/job`, `/api/image`, `/api/stop`.
- Self-test CLI: `OpenStudio.exe --selftest sana|zimage|illustrious "prompt"` writes a test image to the
  library and prints the timing.

## Installer & uninstaller (`installer/`)

Single Rust binary, also embedded in the app folder as `uninstall.exe`:

- **GUI wizard**: License & Terms (must accept) → Installing (step list with live progress) →
  *“All done — OpenStudio is installed!”* with checkboxes **Add a shortcut to the Desktop** and
  **Launch OpenStudio**. Also creates a Start Menu shortcut, `Pictures\Library`, and registers
  *Apps & Features* (`HKCU\…\Uninstall\OpenStudio`).
- Default folder: `%LOCALAPPDATA%\Programs\OpenStudio` (no administrator rights needed). `--dir <path>`
  overrides it.
- **Update mode**: `OpenStudio-Setup-x.y.z.exe --update --dir <app folder>` skips the terms (already
  accepted), updates in place and launches the app.
- **Uninstall** (`uninstall.exe` or `--uninstall`): asks **Keep models & runtime (recommended)** —
  removes the app, data, shortcuts & registry entry but leaves `models\` and `runtimes\` inside the
  OpenStudio folder so a reinstall reuses them — or **Uninstall everything** (deletes them too).
  `Pictures\Library` is always kept.
- Silent/scripted mode: `--silent [--no-launch] [--no-shortcut | --desktop-shortcut] [--dir <path>]`,
  and for uninstall `--silent --uninstall [--keep-models]`.

## Build

```powershell
# 1) the app (release profile: opt-level 2 + thin LTO)
cd windows\studio
cargo build --release --bin OpenStudio

# 2) stage the app binary for the installer (installer embeds ..\..\dist\OpenStudio.exe)
Copy-Item target\release\OpenStudio.exe ..\..\dist\OpenStudio.exe -Force

# 3) installer / uninstaller
cd ..\installer
cargo build --release
# -> target\release\OpenStudio-Setup.exe  (copy as dist\OpenStudio-Setup-1.8.1.exe for a release)
```

Build-time assets: `studio/assets/` (fonts, Lucide icon font, model icons, app icon) and
`studio/assets/tools/7zr.exe` (7-Zip standalone, LGPL, embedded for runtime extraction).

## License

[Open Studio License 1.1](../LICENSE) — © 2026 themdc (mdc385 · Xoventic). Personal non-commercial use only; no selling or redistribution. Third-party components retain their own licenses (see [THIRD_PARTY_NOTICES.md](../THIRD_PARTY_NOTICES.md)).

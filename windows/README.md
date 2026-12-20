# OpenStudio for Windows — v1.9.3

Local AI image studio for Windows (Rust · `eframe`/`egui` · 100% native). Generates NSFW-capable anime images locally with ComfyUI (Z-Image-Turbo, Illustrious XL, Sana-Sprint, NoobAI-XL) and NSFW anime **animation clips** with Wan 2.2 Anime NSFW 5B (3.0Pro LoRA).

## Layout

```
windows/
├── studio/                 Windows app (Rust)
│   ├── src/main.rs         UI + ComfyUI/SANA orchestration, Runtimes & Models, Model & System card
│   ├── src/ai_assist.rs    AI Studio (optional helpers), LoRAs, prompt planning, generation loop
│   ├── src/anim_assist.rs  Animation section: Wan 2.2 Anime NSFW 5B clips (model files + job + UI)
│   ├── src/prompt_algo.rs  Prompt history suggestions
│   ├── build.rs            Windows resources (version 1.9.3.0, icon, company)
│   └── assets/             Fonts, Lucide icon font, model icons, app icon
├── installer/              Standard NSIS setup wizard (replaces the old custom Rust installer)
│   ├── openstudio_installer.nsi
│   ├── build.ps1
│   └── README.md
├── sana_sprint_server.py   SANA-Sprint diffusers worker (copied next to OpenStudio.exe)
└── README.md
```

## Build

```powershell
cd windows\studio
cargo build --release --bin OpenStudio
Copy-Item target\release\OpenStudio.exe ..\..\dist\OpenStudio.exe -Force

cd ..\..
.\windows\installer\build.ps1 -Version 1.9.3      # needs NSIS 3 (winget install NSIS.NSIS)
# -> dist\openstudio_installer.exe  (standard NSIS wizard, ~6 MB)
```

The installer bundles only `OpenStudio.exe` (~17 MB) and `sana_sprint_server.py`. AI runtime, image models and the animation model files are downloaded from inside the app.

## Installer (`openstudio_installer.exe`)

Standard **NSIS Modern UI 2** wizard — the same look and steps as regular Windows apps:

1. Welcome
2. License agreement (Open Studio License 1.1)
3. Components — OpenStudio (required) + Desktop shortcut (optional)
4. Install location — default `%LOCALAPPDATA%\Programs\OpenStudio` (per-user, no admin rights)
5. Start Menu folder
6. Installing (progress)
7. Finish — *Launch OpenStudio*

- Upgrades / reinstalls keep `models\`, `runtimes\` and `data\`.
- While OpenStudio is open, a manual install asks you to close it (or Cancel).
- **In-app updates:** the app checks GitHub Releases, downloads `openstudio_installer.exe` and runs `openstudio_installer.exe /S /D=<app folder>` — silent install, waits for the app to exit, updates in place and relaunches.
- **Uninstall** (`uninstall.exe`, also in *Apps & Features*): asks **keep downloaded models, runtime and settings (recommended)** or **remove everything**, removes shortcuts and the registry entry.
- Installer exe metadata: version 1.9.3, publisher `themdc (mdc385 · Xventic)`… see `openstudio_installer.nsi`.

## What the app installs / stores (app folder)

```
OpenStudio.exe              the app
sana_sprint_server.py       SANA-Sprint worker (localhost:8189)
uninstall.exe               NSIS uninstaller
data\                       settings, sessions, prompt history, logs, ComfyUI output
models\                     downloaded models (the only place models live)
  ├─ checkpoints\ diffusion_models\ text_encoders\ vae\ loras\
  ├─ llm\                   optional AI Studio helpers (director / vision)
  └─ sana-sprint-0.6b\
runtimes\                   ComfyUI portable (embedded Python + PyTorch CUDA) + optional llama.cpp
```

Generated images: `Pictures\Library`. Animation clips: `Pictures\Library\animations` (`.mp4` + `.json` sidecar).
`data\` and `models\` / `runtimes\` live inside the app folder (`%LOCALAPPDATA%\Programs\OpenStudio` by default).

## Model & System card

A dropdown under the VRAM meter pill (not a centered modal): the model really loaded in VRAM (image model, SANA, or Wan Anime 5B; from the PC, the phone, or already in ComfyUI), Stop button for any running job (desktop, phone or animation), live CPU/GPU/RAM/VRAM/disk bars, model fit and model log. Hidden scrollbar, everything scrolls, height never exceeds the window.

## Animation section (new in 1.9.3)

Sidebar → **Animation** (under Library). Uses **Wan 2.2 TI2V-5B GGUF Q4_K_M + NSFW Anime 5B 3.0Pro LoRA + UMT5-XXL + Wan 2.2 VAE** (~12.2 GB, downloaded from the page itself into `models\`):

- **Text → video** (prompt only) and **picture → video** (attach a start picture; the `+` button in the prompt bar also imports one and opens Animation).
- Duration **2 / 3 / 4 / 5 s** (49 / 73 / 97 / 121 frames @ 24 fps), sizes **9:16 480p (480×832)**, **9:16 720p (704×1280)**, **16:9 480p (832×480)**.
- Speed preset: **Fast** 8 steps · **Normal** 20 · **High** 28 (UniPC · simple · CFG 5 · shift 8). Output: H.264 `.mp4`.
- The animation model is a separate GPU owner: before a clip starts the idle image model is evicted from VRAM (and RAM cache freed), the GPU is locked while it renders, and the **Stop** button works from the page or the Model & System card.

## Colisiumos section (new in 1.9.3)

Sidebar → **Colisiumos** (under Animation): curated **NSFW character collections** for adults — **Android 18** and **Chun-Li** for now. Pick 4 / 6 / 8 pictures; the app generates portrait 832×1216 PNGs (26 steps, DPM++ 2M Karras) with the installed NoobAI-XL (or Illustrious XL), saves them in `Pictures\Library\Colisiumos\<character>\` and shows a gallery with open / delete / open-folder and a Stop button.

# OpenStudio

**Local AI image studio for Windows + Android remote.** 100% Rust (egui/eframe + wgpu). Your images are generated on **your own PC** with local models — the phone is just the remote control over Wi‑Fi. No cloud, no accounts, no telemetry.

Created & maintained by **mdc385 (Xoventic)** · [Free to use with credit](LICENSE)

[![License: free use with credit](https://img.shields.io/badge/license-free%20use%20with%20credit-ffa94d)](#license)
[![Windows](https://img.shields.io/badge/Windows%2010%2F11-x64-3b82f6)](#-download)
[![Android](https://img.shields.io/badge/Android%207.0%2B-3ddc84)](#-download)
[![Rust](https://img.shields.io/badge/Rust-100%25-b7410e)](#repository-layout)

---

## ✨ Features

| | |
|---|---|
| 🖥️ **Windows app** | Borderless custom title bar, tabs, command palette (Ctrl+K), light/dark themes, full **English + العربية (RTL)** with IBM Plex Sans Arabic. |
| 🎨 **4 great models** | **Z-Image-Turbo 6B** (fast · 8 steps), **Illustrious XL v17** (anime · 28 steps), **Sana-Sprint 0.6B** (ultra fast · 2 steps · 1024 px, via a local diffusers worker) and **NoobAI-XL v1.1** (SDXL · 30 steps · trained on the full Danbooru + e621 tag sets — best-in-class anime / cartoon / NSFW detail and the strongest prompt understanding, with natural language and tags both working). |
| 📦 **Runtimes & Models screen** | The installer ships only the app. Open the download button in the title bar → **one click** installs the runtime (ComfyUI + Python + PyTorch + diffusers + GGUF loader) and downloads any or all of the four models. Remove a model at any time to free space. Everything lives inside the app folder. |
| 🖼️ **Local Library** | Every generated image is saved automatically in `Pictures\Library` with a sidecar JSON (prompt, model, size, seed, time). Justified gallery with **model filter chips + counts**, **prompt search**, **newest/oldest sort**, model chips for Z-Image / Illustrious / Sana / NoobAI, viewer with keyboard ←/→, copy prompt, reveal in Explorer, NSFW toggle, created date and **Delete** (confirm tap → PNG + sidecar moved to the Recycle Bin). |
| 🩺 **PC fit check for every model** | **Runtimes & Models** reads your real hardware — GPU name + VRAM + driver, CPU model/cores/threads, RAM and free space on the app drive — and labels **each model**: **Fits your PC**, **Low VRAM · slower**, **VRAM too low**, **Needs more RAM**, **Not enough disk** or **GPU not supported**, with a per-part check line (VRAM 8/12 GB · RAM 32/16 GB · Disk 226/10 GB · CPU 12T). Downloads are disabled when the disk can't hold the model, the model dropdown shows the same fit hint, and the Model & System popup adds a **Model fit** section. |
| 📱 **Android app** | Connects to your PC automatically on the same Wi‑Fi (UDP discovery + saved endpoint), shows **only the models your PC actually has installed** — download a model on the PC and it appears on the phone instantly. Native device keyboard with a **real selectable prompt editor** — tap to move the caret, drag / double-tap / long-press to select, **Cut · Copy · Paste · Select all · Clear** pills, a one-tap **× Clear** button, reliable backspace/delete and composing (also in Rename chat). Background generation with notification, full-screen viewer, share/download to `Pictures/Library`. Runs on **Android 7.0 (API 24) and newer**, with a GLES fallback for devices without Vulkan. |
| 🔤 **Prompt editor polish (Android 1.7.0)** | Typing, deleting and Backspace in the prompt stay rock-solid (native keyboard edits always resync, no stale-echo races); **tap outside the composer to close the keyboard**, Back closes the selection menu first, then the keyboard, then minimizes; overlays (sheets, pickers, menus, viewer) never pass taps through to the prompt below them; redesigned draggable **Settings / About** sheets (no X — drag the top handle or tap outside), compact organized notifications, a new Searching-for-PC card and an in-app update installer. |
| 🤖 **AI Studio (internal, uncensored)** | Optional local assistants for **NoobAI / Illustrious**, reachable from **Settings → AI Studio**: **Prompt Director** (Huihui-Qwen3.5-4B-abliterated, 2.7 GB) turns English/Arabic requests — explicit NSFW included, never refuses or censors — into proper Danbooru tags and **follow-up edits** of the previous picture (same seed + img2img, keeps the character/pose you liked); **Vision Researcher & Judge** (Huihui-Qwen3-VL-4B-abliterated, 3.3 GB) looks at Danbooru samples when a character is named (wiki + tags + samples cached locally), writes the design, and picks the best of **3 takes** (Best of 3 ON by default). They are **tools only — no chat, no persona**, killed after each step, never listed as image models or exposed to the phone. **LoRA** support: drop `.safetensors` into `models\loras` (or import in AI Studio) — the Director auto-picks compatible ones by trigger words (`models/loras` → `LoraLoader`, up to 3, with weights). Without the assistants a built-in rule planner still handles common follow-ups and colours. |
| 🧩 **Home-screen widgets** | **OpenStudio Quick** (4×2): live status (`● PC connected` + current model) with **+ Create**, **Voice** and **Library** buttons — Create opens a fresh chat with the keyboard, Voice starts dictation immediately, Library opens your gallery. **OpenStudio Recent** (3×2): shows your newest generated image, updates automatically when a new image lands, tap to open the Library. |
| 💬 **Conversations** | Every chat is saved on the phone and restored on the next launch (text + metadata in `chats.json`, images loaded lazily from your Library). A **3-dot button** on each chat in the sidebar offers **Rename** (with the device keyboard) and **Delete** (tap again to confirm; deleting the chat that is generating stops its job first). The active chat's title shows in the top bar, and the first prompt names the chat automatically. |
| ◀️ **Back button** | The Android Back button / gesture closes the top-most surface first — rename dialog, 3-dot menu, viewer, Library, sheet, sidebar or keyboard — and only sends the app to the background when nothing is open, instead of closing it. |
| 🎤 **Voice → text** | Tap the microphone button in the composer (or the widget's *Voice* button) and speak — partial words appear live in a listening pill, the final text is inserted into the prompt, in English or Arabic. Uses the device's own speech recognizer, asks for microphone permission the first time, and degrades with clear messages when no recognizer is available (you can still use your keyboard's mic key). |
| 🔒 **NSFW lock** | Mark any image NSFW; locked images are hidden until you enter the secret code **385** (session unlock, also re-lock). Same on desktop, phone and in the gallery. |
| 📊 **Model & System monitor** | Live CPU, GPU (load + temperature), RAM, VRAM, disk bars, current model + ComfyUI status, rolling model log (click the VRAM meter in the title bar). |
| 🔌 **Power card** | Stop the servers & free GPU VRAM, or shut down the PC, straight from the title bar. |
| 🔄 **Built-in updates** | Windows app checks GitHub Releases and offers an **Update** button right inside the app (downloads and runs the new installer). Android shows the available version in **Settings → Update** (or a green **✓ No update** when you're on the latest version; it re-checks automatically when you open Settings) and opens the new APK download from the GitHub release. | Android 1.7.0 downloads the new APK **inside the app** with a progress bar and opens the system installer directly — no browser, no leaving the app — after a one-time *Install unknown apps* permission; when you are already up to date Settings just shows a green **up to date** card (checked automatically in the background, with a redirect-based fallback when the GitHub API is rate-limited).
| 🧹 **Clean installer & uninstaller** | Terms & license page → extract/install screen ("All done") → checkboxes for a Desktop shortcut and Launch. Uninstall from Windows *Apps & Features* or the app: choose **keep models & runtime** (reinstall reuses them instantly) or **remove everything**. `Pictures\Library` is never deleted. |
| ⚡ **Smooth & fast** | 100% Rust on both ends; the Android client is event-driven (0 frames idle, 60 fps while animating, instant typing wake, cached thumbnails). |

## 📥 Download

Grab the latest builds from **[GitHub Releases](https://github.com/mdc385/OpenStudio/releases/latest)**:

| Platform | File | Notes |
|---|---|---|
| Windows 10/11 x64 | `OpenStudio-Setup-1.7.0.exe` | Installer (≈25 MB). No admin rights needed — installs to `%LOCALAPPDATA%\Programs\OpenStudio`. |
| Android 7.0+ | `OpenStudio-1.7.0.apk` | Signed APK (arm64-v8a phones + x86_64 emulator). |

> **Models and runtimes are not bundled.** After installing the Windows app, press the **download icon** next to the VRAM meter in the title bar → **Runtimes & Models** → *Install* the runtime (~2 GB download) and *Download* the models you want (Z-Image-Turbo 9.8 GB, Illustrious XL 6.9 GB, Sana-Sprint 7.8 GB, NoobAI-XL 7.1 GB). Downloads are resumable and can be removed individually at any time. A CUDA/NVIDIA GPU with ~8 GB VRAM is recommended.

## 🚀 Quick start

1. **PC** — run `OpenStudio-Setup-1.7.0.exe`, accept the terms, pick Desktop shortcut / Launch, then in the app's **Runtimes & Models** screen install the runtime and download a model. The app automatically starts ComfyUI (and the SANA worker when needed) and opens the LAN server on `:8765`.
2. **Phone** — install `OpenStudio-1.7.0.apk`. Open it: it finds the PC on the same Wi‑Fi automatically (or set the IP in *Settings → PC Connection*). The model chip in the composer lists only the models installed on your PC.
3. Type a prompt and hit send — the image is generated on the PC, shown on the phone, and saved to the phone's own Library and to `Pictures\Library` on the PC.
4. New versions appear in-app (Windows: **Runtimes & Models → Update**; Android: **Settings → Update**). You can also star/watch this repo on GitHub.

## 📁 Repository layout

```
windows/
  studio/              Windows app — Rust crate (src/main.rs, assets/fonts/icons/model icons)
  installer/           Installer + uninstaller — Rust crate (License → Install → Done wizard)
  sana_sprint_server.py  local diffusers worker for Sana-Sprint (127.0.0.1:8189)
  README.md            Windows app, runtime & model details, build instructions
android/
  OpenStudioMobile/    Android app — Rust crate (src/lib.rs, JNI bridge, device IME)
  build_apk.py         builds classes.dex, packages both ABIs, aligns & signs the APK
  README.md            Android details, API, build instructions
assets/                Shared source assets (app icons, fonts, model icons)
docs/screenshots/      Screenshots used in this README
LICENSE                OpenStudio License 1.0 — free use with credit
```

## 🛠️ Build from source

Prerequisites: Rust (stable) and, for Android, the Android SDK/NDK 28 + JDK 17.

```powershell
# Windows app + installer
cd windows\studio
cargo build --release --bin OpenStudio
..\..\dist\mkdir            # keep the built app where the installer embeds it from
Copy-Item target\release\OpenStudio.exe ..\..\dist\OpenStudio.exe
cd ..\installer
cargo build --release       # -> OpenStudio-Setup.exe (embeds dist\OpenStudio.exe + the worker script)
```

```powershell
# Android APK (arm64-v8a + x86_64)
cd android\OpenStudioMobile
$ndk = "D:\Android\sdk\ndk\28.2.13676358\toolchains\llvm\prebuilt\windows-x86_64\bin"
$env:CC_aarch64_linux_android = "$ndk\aarch64-linux-android24-clang.cmd"; $env:AR_aarch64_linux_android = "$ndk\llvm-ar.exe"
cargo build --release --lib --target aarch64-linux-android
$env:CC_x86_64_linux_android = "$ndk\x86_64-linux-android24-clang.cmd"; $env:AR_x86_64_linux_android = "$ndk\llvm-ar.exe"
cargo build --release --lib --target x86_64-linux-android
cd ..
python build_apk.py         # -> ..\dist\android\OpenStudio-<version>.apk
```

How everything is laid out at runtime (Windows): the app resolves **everything relative to `OpenStudio.exe`**, so the same binary runs from the installed location `%LOCALAPPDATA%\Programs\OpenStudio` or from a dev folder:

```
OpenStudio\
  OpenStudio.exe             sana_sprint_server.py        uninstall.exe
  runtimes\ComfyUI_windows_portable\   ComfyUI + Python + PyTorch (downloaded in-app)
  models\                              the four models (ComfyUI layout + sana-sprint-0.6b)
  data\                                settings.cfg, prompt_history.jsonl, conversations\, workspaces\, logs
```

Generated images always go to `%USERPROFILE%\Pictures\Library`.

## 📱 Phone ⇄ PC protocol (LAN only)

- UDP `45678`: `OPENSTUDIO_DISCOVER` → `{service:"openstudio", name, port, busy, version}`
- `GET  /api/ping?code=…` → `{ok, busy, comfy_up, sana_ready, stopped, runtime, models:[…installed only…], sizes}`
- `POST /api/generate {code, prompt, model, size}` → `{job}` · `409` busy · `503` runtime/model missing or servers stopped
- `GET  /api/job?id=…&code=…` → live stage, progress, ETA, steps · `GET /api/image?id=…&code=…` → PNG · `POST /api/stop`

## 📄 License

[**OpenStudio License 1.0 — Free Use with Credit**](LICENSE): use, modify, redistribute and sell it freely (personal or commercial, open or closed source). The only condition: **credit the original author “mdc385 (Xoventic)”** (a link to this repo is appreciated). Bundled/downloaded third‑party pieces (ComfyUI, ComfyUI‑GGUF, Python/PyTorch/diffusers, 7‑Zip, fonts/icons, the AI models) keep their own licenses.

## 👤 Author

**mdc385 (Xoventic)** — creator, designer and developer of OpenStudio · [@mdc385](https://github.com/mdc385)

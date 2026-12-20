<p align="center">
  <img src="docs/branding/banner.png" alt="OpenStudio — Local AI Image Studio for Windows + Android Remote" width="100%" />
</p>

<h1 align="center">OpenStudio</h1>

<p align="center">
  <b>Local AI image studio for Windows with an Android remote — 100% Rust, private, LAN-only.</b><br/>
  Your PC generates the images; your phone writes the prompts, picks the model and keeps the results.
</p>

<p align="center">
  <a href="https://github.com/mdc385/OpenStudio/releases/latest"><img src="https://img.shields.io/badge/release-v1.9.6-ffa94d?style=for-the-badge&logo=github&logoColor=white" alt="Latest release" /></a>
  <img src="https://img.shields.io/badge/Windows-10%20%7C%2011%20x64-3b82f6?style=for-the-badge&logo=windows&logoColor=white" alt="Windows 10/11 x64" />
  <img src="https://img.shields.io/badge/Android-7.0%2B-3ddc84?style=for-the-badge&logo=android&logoColor=white" alt="Android 7.0+" />
  <img src="https://img.shields.io/badge/Rust-100%25-b7410e?style=for-the-badge&logo=rust&logoColor=white" alt="100% Rust" />
</p>

<p align="center">
  <img src="https://img.shields.io/badge/license-Custom%20non--commercial-8b5cf6?style=flat-square" alt="License" />
  <img src="https://img.shields.io/badge/owner-themdc%20%C2%B7%20mdc385%20%C2%B7%20Xoventic-ffa94d?style=flat-square" alt="Owner" />
  <img src="https://img.shields.io/badge/models-4%20families-22d3ee?style=flat-square" alt="4 model families" />
  <img src="https://img.shields.io/badge/cloud-none-4ade80?style=flat-square" alt="No cloud" />
</p>

<p align="center">
  <a href="#about">About</a> ·
  <a href="#download">Download</a> ·
  <a href="#screenshots">Screenshots</a> ·
  <a href="#features">Features</a> ·
  <a href="#quick-start">Quick start</a> ·
  <a href="#usage">Usage</a> ·
  <a href="#architecture">Architecture</a> ·
  <a href="#tech-stack">Tech stack</a> ·
  <a href="#build--release">Build</a> ·
  <a href="#changelog">Changelog</a> ·
  <a href="#license--ownership">License</a> ·
  <a href="#-العربية">العربية</a>
</p>

---

## About

**OpenStudio** is a complete local AI image studio made of two apps:

- **Windows app** — manages runtimes and models, generates images with ComfyUI on your own GPU, keeps a local Library, and offers an optional offline **AI Studio** assistant.
- **Android app** — a fast native remote that connects to the PC over Wi‑Fi, mirrors only the installed models, generates in the background, edits follow-ups and keeps its own Library.

No cloud, no accounts, no telemetry — everything runs on your own hardware.

---

## Download

Get the latest build from **[GitHub Releases](https://github.com/mdc385/OpenStudio/releases/latest)**. Every release contains exactly four files:

| # | File | Platform | Notes |
|---|---|---|---|
| 1 | `openstudio_installer.exe` | Windows 10/11 x64 | Standard setup wizard (NSIS), no admin rights needed |
| 2 | `OpenStudio-1.9.6-universal.apk` | Android 7.0+ | arm64-v8a + armeabi-v7a + x86_64 |
| 3 | `OpenStudio-1.9.6-arm64-v8a.apk` | Android 7.0+ | ARM64 phones (smaller) |
| 4 | `OpenStudio-1.9.6-armeabi-v7a.apk` | Android 7.0+ | 32-bit ARM devices |

> **Windows installer** — `openstudio_installer.exe` is a standard wizard: Welcome → License agreement → Components (Desktop shortcut) → Install folder → Start Menu folder → Installing → Finish (launch OpenStudio). Upgrades and reinstalls keep your models, runtime and settings; *Apps & Features* / `uninstall.exe` removes it (with a choice to keep or remove downloaded models, runtime and settings).

**Requirements:** Windows 10/11 x64 · NVIDIA GPU with CUDA (6 GB VRAM minimum, 8 GB+ recommended) · 16 GB RAM (32 GB recommended) · Android 7.0+ on the same Wi‑Fi. Models, ComfyUI and the optional AI Studio runtimes are **not bundled** — they are downloaded inside the app from their original publishers.

---

## Screenshots

### Desktop

<table>
  <tr>
    <td align="center" width="50%">
      <img src="docs/screenshots/windows-runtimes.jpg" alt="Runtimes & Models" width="100%" /><br/>
      <sub><b>Runtimes &amp; Models</b> — runtime, 4 image models, PC fit check and updates</sub>
    </td>
    <td align="center" width="50%">
      <img src="docs/screenshots/windows-system.jpg" alt="Model & System" width="100%" /><br/>
      <sub><b>Model &amp; System</b> — dropdown under the VRAM meter: the model really loaded in VRAM (PC / phone), Stop button, live bars &amp; model log</sub>
    </td>
  </tr>
  <tr>
    <td align="center" colspan="2">
      <img src="docs/screenshots/windows-animation.jpg" alt="Animation" width="100%" /><br/>
      <sub><b>Animation</b> — its own section under Library: Wan 2.2 Anime NSFW 5B + 3.0Pro LoRA · 2–5 s NSFW anime clips · text→video or picture→video</sub>
    </td>
  </tr>
</table>

### Android

<table>
  <tr>
    <td align="center" width="25%">
      <img src="docs/screenshots/android-home.jpg" alt="Home" width="100%" /><br/>
      <sub><b>Home</b> — prompt &amp; smart suggestions</sub>
    </td>
    <td align="center" width="25%">
      <img src="docs/screenshots/android-chat.jpg" alt="Generation result" width="100%" /><br/>
      <sub><b>Result</b> — image generated on the PC</sub>
    </td>
    <td align="center" width="25%">
      <img src="docs/screenshots/android-models.jpg" alt="Model picker" width="100%" /><br/>
      <sub><b>Models</b> — only what your PC has installed</sub>
    </td>
    <td align="center" width="25%">
      <img src="docs/screenshots/android-chats.jpg" alt="Chats" width="100%" /><br/>
      <sub><b>Chats</b> — saved conversations &amp; PC status</sub>
    </td>
  </tr>
  <tr>
    <td align="center" width="25%">
      <img src="docs/screenshots/android-library.jpg" alt="Library" width="100%" /><br/>
      <sub><b>Library</b> — every image saved on the phone</sub>
    </td>
    <td align="center" width="25%">
      <img src="docs/screenshots/android-viewer.jpg" alt="Viewer" width="100%" /><br/>
      <sub><b>Viewer</b> — share, save, use prompt, delete</sub>
    </td>
    <td align="center" width="25%">
      <img src="docs/screenshots/android-settings.jpg" alt="Settings" width="100%" /><br/>
      <sub><b>Settings</b> — connection, theme, language, updates</sub>
    </td>
    <td align="center" width="25%">
      <img src="docs/screenshots/android-about.jpg" alt="About" width="100%" /><br/>
      <sub><b>About</b> — app info &amp; creator</sub>
    </td>
  </tr>
</table>

---

## Features

### Windows app
- Borderless window, tabs, command palette (`Ctrl+K`), light/dark themes, **English + العربية (RTL)**.
- **Runtimes & Models**: one-click ComfyUI runtime install, resumable model downloads, remove, PC fit check (GPU/VRAM/RAM/disk/CPU), built-in updates.
- **Local Library** in `Pictures\Library`: justified gallery, model filters, prompt search, sorting, viewer, Recycle Bin delete, NSFW lock.
- **Model & System dropdown** (opens under the VRAM meter): the model actually resident in VRAM — image model, SANA or the animation model, loaded from the PC, the phone or already in ComfyUI — plus live CPU/GPU/RAM/VRAM/disk bars, model fit, the model log, a hidden scrollbar, full-card scrolling (never taller than the window) and a **Stop** button for any running job (desktop, phone or animation). Everything scrolls inside the window.
- **Speed & quality modes** in the prompt bar: **Fast** (1 image · fewest steps), **Normal** (default · single take · no helper models) and **High quality** (more steps + optional Prompt Director / web research / Best-of-3 vision judge, only when installed and enabled in AI Studio). One model owns the GPU at a time: model switching is locked while it works, and a different model evicts the idle one from VRAM first (host-RAM cache is kept for image models, so switching back is fast).
- **LoRA popover** in the prompt bar: download LoRAs from a direct link (Hugging Face `/blob/` links are converted automatically), enable/disable, set strength, delete — enabled LoRAs compatible with the chosen model are **injected automatically** into every prompt (trigger words + `LoraLoader` chain, up to 3).
- **Animation** — a separate section under **Library** (not mixed with the image models): **Wan 2.2 Anime NSFW 5B · 3.0Pro** for **2–5 s NSFW anime clips**. Works **text→video** (prompt) and **picture→video** (animate your own picture — the **+** button in the prompt bar imports one too). Duration 2/3/4/5 s, sizes 9:16 480p · 9:16 720p · 16:9 480p, Fast 20 / Normal 30 / High 40 steps, Stop button; the model files (~12.2 GB) are downloaded from the Animation page itself. Clips are saved as `.mp4` in `Pictures\Library\animations` (the NSFW 3.0Pro LoRA is injected into every clip).
**Colisiumos** — new sidebar section (under Animation): curated **NSFW character collections** for adults (**Android 18**, **Chun-Li**) — imports existing NSFW art from the Danbooru public gallery (explicit, loli/shota/child/young excluded) for personal offline viewing, 8/12/20 pictures, saved to `Pictures\Library\Colisiumos\<character>\`.
- **Model & System monitor** and Power card (stop servers, shut down PC).

### AI Studio (optional, internal — never chats with you)
- **Prompt Director** — Huihui‑Qwen3.5‑4B‑abliterated: turns English/Arabic requests (explicit NSFW included, never refuses) into Danbooru tags for NoobAI / Illustrious.
- **Vision Researcher & Judge** — Huihui‑Qwen3‑VL‑4B‑Instruct‑abliterated: studies real character samples, writes design sheets and judges the best of 3 takes.
- **Character research** — Danbooru wiki/tags + Wikipedia + web + sample images, cached locally.
- **Follow-up edits** — “make her hair red”, “remove the dress”, “same girl on a beach” edit the previous image (same seed, img2img, old attribute moved to the negative).
- **Best of 3** with vision judge and the helper models are **optional** — they only run in **High quality** mode; **LoRA** download, import and automatic injection into prompts.
- **Tuned NSFW prompts**: stronger quality tags and anatomy/censor negatives for NoobAI / Illustrious, automatic `nsfw, explicit` intent tags for adult requests, DPM++ 2M Karras sampler with fewer steps (Fast 14 · Normal 22/20 · High 30/28).

### Android app
- Auto-discovery over Wi‑Fi (UDP + saved endpoint), models mirrored from the PC.
- Native keyboard with a real selectable prompt editor: caret tap, drag / double-tap / long-press select, **Cut · Copy · Paste · Select all · Clear**, × Clear button; tap outside the composer to close the keyboard.
- Background generation with foreground service + notification; saved conversations (`chats.json`) with rename/delete; local Library; save to `Pictures/Library`; share sheet.
- Home-screen widgets (Quick 4×2, Recent 3×2), voice→text dictation, NSFW lock, full Arabic RTL.
- **In-app update installer**: checks GitHub automatically, downloads the new APK inside the app with progress and opens the system installer directly.

### Models

| Model | Type | Notes |
|---|---|---|
| **Z-Image-Turbo 6B** | GGUF + Qwen3‑4B encoder | Fast natural-language generation, 8 steps |
| **Illustrious XL v17** | SDXL anime checkpoint | Danbooru tags, character accuracy · 14 / 20 / 28 steps (Fast / Normal / High) |
| **Sana-Sprint 0.6B** | Diffusers worker | Ultra-fast 2-step generation |
| **NoobAI-XL v1.1** | SDXL anime/cartoon checkpoint | Danbooru + e621 tags, NSFW capable · 14 / 22 / 30 steps |

**Animation section (separate from the image models):** **Wan 2.2 Anime NSFW 5B · 3.0Pro** — Wan 2.2 TI2V-5B GGUF Q4_K_M + NSFW Anime 3.0Pro LoRA (rank 128) + UMT5-XXL text encoder + Wan 2.2 VAE (~12.2 GB). Official Wan 2.2 TI2V-5B resolutions: 480×832, 704×1280, 832×480; 24 fps; 49 / 73 / 97 / 121 frames (2–5 s).

---

## Quick start

1. **PC** — run `openstudio_installer.exe` (standard wizard: Welcome → License → Components → folder → Start Menu → Install → Finish), open **Runtimes & Models**, install the runtime and download a model. For NSFW anime clips open **Animation** under Library and download its model files there.
2. **Phone** — install the APK for your device, open it: it finds the PC automatically on the same Wi‑Fi (or set the IP in *Settings → PC connection*).
3. Send a prompt — the image is generated on the PC, shown on the phone and saved to both libraries.
4. Update from inside the apps: **Runtimes & Models → Check for updates** (Windows) or **Settings → Software Update** (Android).

---

## Usage

### Windows
| Where | Action |
|---|---|
| Title bar **download icon** | Runtimes & Models: install runtime/models, PC fit, update, uninstall |
| **Model chip** | Choose model, aspect ratio, quality mode (Fast / Normal / High quality), generate |
| **+ button** | Import a picture to animate (opens the Animation section with it attached) |
| **LoRA button** | Download LoRAs, enable/disable, strength — injected automatically into prompts |
| **Library** | Filter, search, sort, open viewer, delete to Recycle Bin, NSFW lock |
| **Animation** (under Library) | Wan 2.2 Anime NSFW 5B clips: download the model files, write a prompt and/or attach a picture, pick duration 2–5 s and size, Generate — play / open folder / delete saved clips |
| **Settings** | Theme, language, default model, updates, **Open AI Studio** |
| **Settings → Open AI Studio** | Optional assistants: Prompt Director, Vision, research, Best of 3, LoRAs |

### Android
- **Prompt**: tap the field to type or dictate; drag / long-press to select text; use the floating edit pills.
- **Follow-ups**: reply in the same chat (“make her hair red”) to edit the previous picture on the PC.
- **Chats**: hamburger menu → new chat, library, saved chats (3‑dot menu to rename/delete), connection card, Settings.
- **Library & viewer**: tap an image for the viewer; Download saves to `Pictures/Library`; Use prompt puts its prompt in the composer.
- **Widgets**: add *OpenStudio Quick* or *OpenStudio Recent* from your launcher’s widget picker.

---

## Architecture

```
┌──────────────────────────── PC (Windows) ────────────────────────────┐
│  OpenStudio.exe  (Rust · egui/eframe · wgpu)                         │
│   ├─ Studio UI (chat, Library, Runtimes & Models, AI Studio)         │
│   ├─ Model/runtime manager → <app>\models, <app>\runtimes            │
│   ├─ Local HTTP API 127.0.0.1:8765  ← phone over LAN (code auth)     │
│   ├─ ComfyUI manager (8188) + Sana-Sprint worker (8189)              │
│   ├─ AI Studio on demand: llama-server (random port, killed after)   │
│   └─ Library: %USERPROFILE%\Pictures\Library  (PNG + JSON sidecar)   │
└──────────────────────────────────────────────────────────────────────┘
             ▲  Wi-Fi (LAN only): UDP discovery 45678 · HTTP 8765
             ▼
┌──────────────────── Android phone (Rust · egui · wgpu) ──────────────┐
│  MainActivity (NativeActivity) → libopenstudio_mobile.so             │
│   ├─ Chat UI, prompt editor (hidden EditText IME bridge), sidebar    │
│   ├─ Library, viewer, share/download, widgets, notifications         │
│   └─ Java bridge: Bridge · ApkProvider · Widgets · KeepAliveService  │
└──────────────────────────────────────────────────────────────────────┘
```

```
OpenStudio/
├── windows/
│   ├── studio/            Windows app (src/main.rs, ai_assist.rs, anim_assist.rs, prompt_algo.rs, assets/)
│   ├── installer/         Standard NSIS setup wizard (openstudio_installer.nsi, build.ps1, README.md)
│   ├── sana_sprint_server.py
│   └── README.md
├── android/
│   ├── OpenStudioMobile/  Android app crate (src/lib.rs, abridge_android.rs, android/java/…)
│   ├── build_apk.py       Packages universal / arm64-v8a / armeabi-v7a APKs
│   └── README.md
├── assets/                Master icon, fonts, icons, model icons
├── docs/
│   ├── branding/banner.png
│   └── screenshots/
├── .github/workflows/release.yml   CI: builds all four release files
├── LICENSE · THIRD_PARTY_NOTICES.md · SECURITY.md · CONTRIBUTORS.md
└── README.md
```

---

## Tech stack

| Layer | Technology | License |
|---|---|---|
| Windows & Android apps | Rust · `eframe`/`egui` · `wgpu` | MIT / Apache‑2.0 |
| Helpers | `image` · `ureq` (rustls) · `serde`/`serde_json` · `tungstenite` · `unicode-bidi` · `jni` · `android-activity` | MIT / Apache‑2.0 |
| Image generation (downloaded runtime) | ComfyUI · PyTorch · diffusers | GPL‑3.0 · BSD‑3‑Clause · Apache‑2.0 |
| AI Studio (optional downloads) | `llama.cpp` · Qwen abliterated GGUF models | MIT · Apache‑2.0 |
| Fonts & icons | IBM Plex Sans Arabic · Inter · JetBrains Mono · Lucide | SIL OFL 1.1 · ISC |
| Build tooling | Android SDK/NDK · JDK 17 | Apache‑2.0 · GPL‑2.0 + CPE |

Full details: [THIRD_PARTY_NOTICES.md](THIRD_PARTY_NOTICES.md).

---

## Build & release

### Windows
```powershell
cd windows\studio
cargo build --release --bin OpenStudio
Copy-Item target\release\OpenStudio.exe ..\..\dist\OpenStudio.exe -Force

cd ..\..
.\windows\installer\build.ps1 -Version 1.9.6      # needs NSIS 3 (winget install NSIS.NSIS / choco install nsis)
# -> dist\openstudio_installer.exe (standard NSIS wizard, ~6 MB)
```

### Android
```powershell
# ANDROID_HOME = Android SDK · JAVA_HOME = JDK 17 · rustup targets: aarch64-linux-android, armv7-linux-androideabi, x86_64-linux-android
$ndk = "$env:ANDROID_HOME\ndk\28.2.13676358\toolchains\llvm\prebuilt\windows-x86_64\bin"
$targets = @(
  @{ t = "aarch64-linux-android";   cc = "aarch64-linux-android24-clang.cmd" },
  @{ t = "armv7-linux-androideabi"; cc = "armv7a-linux-androideabi24-clang.cmd" },
  @{ t = "x86_64-linux-android";    cc = "x86_64-linux-android24-clang.cmd" }
)
foreach ($x in $targets) {
  $v = $x.t.Replace("-", "_"); $u = $x.t.ToUpper().Replace("-", "_")
  Set-Item "Env:CC_$v" "$ndk\$($x.cc)"
  Set-Item "Env:AR_$v" "$ndk\llvm-ar.exe"
  Set-Item "Env:CARGO_TARGET_${u}_LINKER" "$ndk\$($x.cc)"
  cargo build --release --lib --target $x.t --manifest-path android\OpenStudioMobile\Cargo.toml
}
python android\build_apk.py
```

Version sources: Windows `APP_VERSION` in `windows/studio` (installer version passed to `windows/installer/build.ps1 -Version`, VI version derived); Android `versionCode`/`versionName` in `AndroidManifest.xml` (read by `build_apk.py`) and `APP_VERSION` in `src/lib.rs`.

### CI release workflow
`.github/workflows/release.yml` runs on every `v*` tag (or manually) and publishes **exactly four files** to the GitHub Release:

1. `openstudio_installer.exe` (standard NSIS setup wizard, built with NSIS 3 on the runner)
2. `OpenStudio-<ver>-universal.apk`
3. `OpenStudio-<ver>-arm64-v8a.apk`
4. `OpenStudio-<ver>-armeabi-v7a.apk`

The APKs are signed with the same certificate as previous releases (keystore provided via the `ANDROID_KEYSTORE_B64` repository secret) so in-place updates work.

---

## Changelog

| Version | Summary |
|---|---|
| **v1.9.6** | **Colisiumos on the phone**: the Android app now has the **Colisiumos** section too (sidebar, under Library): import **Android 18** / **Chun-Li** NSFW collections (8 / 12 / 20 pictures) straight to the phone from the Danbooru public gallery (full-resolution originals, comics/manga/animated/low-res skipped, adult-only filter), with locked NSFW tiles (code 385), fullscreen viewer, save to phone Pictures, share, delete and browse; stored offline in the app's private storage. Same quality filter as the Windows 1.9.5 importer. |
| **v1.9.5** | **Colisiumos high-quality import**: uses the **full-resolution original** files (not the compressed sample), skips comics / manga / monochrome / sketches / animated / under-1000px files and picks the **highest-scored** pictures first; adult-only tag filter unchanged |
| **v1.9.4** | **Colisiumos** (sidebar, under Animation) — curated NSFW character collections for adults, **Android 18** and **Chun-Li**, imported from the public internet gallery (Danbooru, `rating:explicit`, loli/shota/child/young/underage tags excluded), saved to `Pictures\Library\Colisiumos\<character>\` with gallery, open/delete/open-folder and Stop |
| **v1.9.3** | First **Colisiumos** draft (locally generated sets — replaced in 1.9.4 by importing existing collections) |
| **v1.9.2** | Animation clips saved as **H.264 `.mp4`** instead of VP9 `.webm` (auto-transcoded with the bundled PyAV/libx264; old `.webm` clips still listed) |
| **v1.9.1** | **Animation quality fix**: real Wan 2.2 5B steps (**Fast 20 · Normal 30 · High 40**, CFG 5, UniPC, shift 8) instead of the broken 8-step preset, stronger automatic motion prompts for picture→video + English/motion hints |
| **v1.9.0** | **Animation section** under Library: **Wan 2.2 Anime NSFW 5B · 3.0Pro** (Wan 2.2 TI2V-5B GGUF + NSFW Anime 3.0Pro LoRA) for 2–5 s NSFW anime clips — text→video and **picture→video** (`+` in the prompt bar imports a picture); own model downloads (~12.2 GB), duration 2–5 s, sizes 480p/720p, Fast/Normal/High, Stop button. **Speed & quality modes** (Fast / Normal / High quality) with optional helper models only in High; **LoRA downloader + automatic injection** in the prompt bar; **Model & System dropdown** (under the VRAM meter) with the real VRAM owner (PC / phone / ComfyUI / animation), Stop button, model lock while working, fast model swap and hidden-scrollbar full-card scrolling; stronger NSFW prompts & DPM++ 2M Karras speed tuning; **standard NSIS installer `openstudio_installer.exe`** (Welcome → License → Components → folder → Start Menu → Install → Finish, silent auto-update, keep/remove uninstaller) |
| **v1.8.1** | New **OpenStudio** brand icon across the whole project (Windows app/installer, Android launcher, widgets, in-app About, README banner), fresh Android & desktop screenshots, organized README, contributor attribution for **themdc (mdc385)**, sidebar chat-tap fix |
| v1.8.0 | Rebrand **themdc (mdc385 · Xoventic)**, custom Open Studio License 1.1, cleaned repository & history, GitHub Actions CI, four-file releases (Windows + universal / arm64 / armv7 APKs) |
| v1.7.0 | Android in-app APK update installer, keyboard/IME fixes, overlay click-through fixes, redesigned draggable Settings/About, cleaner notifications |
| v1.6.0 | AI Studio: uncensored Prompt Director + Vision researcher/judge, character research, Best of 3, follow-up edits, LoRAs |
| v1.5.0 | Android prompt editor rewrite: caret tap, selection gestures, edit pills, IME sync |
| v1.4.0 | NoobAI‑XL v1.1 model, 4-model manager / library / fit UI |
| v1.3.0 | Runtimes & Models redesign, PC fit check, Library filters/search/sort/Recycle Bin |
| v1.2.0 | Android chat 3‑dot menu, saved chats, Back handling |
| v1.1.0 | Android widgets, voice dictation, Android 7.0+ support |
| v1.0.0–1.0.1 | First release: Windows app + installer, Android remote, runtime/model manager, updates |

---

## License & ownership

**Open Studio License 1.1** — © 2026 **themdc (mdc385 · Xoventic)**. See [LICENSE](LICENSE).

- ✅ View, run and modify the source for **personal, non-commercial use**.
- ❌ No selling, commercial exploitation, redistribution or publishing without written permission.
- ❌ No use in unauthorized products/services or misrepresenting origin.
- ℹ️ All original code, design, documentation and branding belong to **themdc (mdc385 · Xoventic)**. Third-party components keep their own licenses ([THIRD_PARTY_NOTICES.md](THIRD_PARTY_NOTICES.md)).

---

## Contributors

| | |
|---|---|
| **themdc** (mdc385) | **Owner, creator, designer & developer** of OpenStudio — Xoventic · [@mdc385](https://github.com/mdc385) |

See [CONTRIBUTORS.md](CONTRIBUTORS.md). Reports and suggestions are welcome via GitHub Issues.

### Credits
ComfyUI · PyTorch · diffusers · llama.cpp · egui/eframe · wgpu · IBM Plex · Inter · JetBrains Mono · Lucide · and the model publishers on Hugging Face. All third-party rights remain with their respective owners.

<p align="center"><sub>OpenStudio · made with Rust by <b>themdc (mdc385)</b> · Xoventic</sub></p>

---

<h2 id="-العربية">🇸🇦 العربية</h2>

**OpenStudio** استوديو صور محلي بالذكاء الاصطناعي: تطبيق لويندوز يولّد الصور على حاسوبك، وتطبيق أندرويد يتحكم به عن بُعد عبر الواي فاي. مكتوب بالكامل بلغة **Rust**، بلا سحابة وبلا حسابات.

### التحميل

من **[صفحة الإصدارات](https://github.com/mdc385/OpenStudio/releases/latest)** — كل إصدار يحتوي **4 ملفات** فقط:

| # | الملف | النظام |
|---|---|---|
| 1 | `openstudio_installer.exe` | ويندوز 10/11 (64 بت) — مثبّت قياسي (NSIS) بدون صلاحيات مدير |
| 2 | `OpenStudio-1.9.6-universal.apk` | أندرويد 7.0+ — arm64-v8a + armeabi-v7a + x86_64 |
| 3 | `OpenStudio-1.9.6-arm64-v8a.apk` | أندرويد 7.0+ — الهواتف الحديثة (64 بت) |
| 4 | `OpenStudio-1.9.6-armeabi-v7a.apk` | أندرويد 7.0+ — الأجهزة القديمة (32 بت) |

> **مثبّت ويندوز:** `openstudio_installer.exe` معالج تثبيت قياسي: مرحبًا ← الترخيص ← المكوّنات (اختصار سطح المكتب) ← مجلد التثبيت ← مجلد قائمة ابدأ ← التثبيت ← إنهاء (تشغيل OpenStudio). التحديث وإعادة التثبيت يحتفظان بالنماذج والبرامج والإعدادات، والإزالة من «التطبيقات والميزات» أو `uninstall.exe` تخيّرك بين الاحتفاظ بكل ذلك أو حذفه.

> النماذج وبرنامج ComfyUI **غير مضمّنة**؛ تُنزَّل من داخل التطبيق من مصادرها الأصلية وتخضع لتراخيص أصحابها.

### المميزات

- **ويندوز**: واجهة بلا إطار، تبويبات، لوحة أوامر (`Ctrl+K`)، وضع داكن/فاتح، لغة عربية كاملة، مدير برامج ونماذج مع فحص توافق الجهاز، مكتبة محلية مع بحث وفلاتر وحذف إلى سلة المحذوفات، ومراقب للنظام.
- **أوضاع السرعة والجودة في شريط الأمر**: **سريع / عادي / جودة عالية** (النماذج المساعدة اختيارية ولا تعمل إلا في «جودة عالية»)، زر **LoRA** لتنزيل الـ LoRA وحقنها تلقائيًا في الأوامر، وبطاقة **«النموذج والنظام»** المنسدلة أسفل عدّاد VRAM تعرض النموذج المحمّل فعليًا في الذاكرة (من الحاسوب أو الهاتف أو نموذج الأنيميشن) مع زر **إيقاف** لأي عملية جارية وقفل تبديل النماذج أثناء العمل وإخراج النموذج الخامل من الذاكرة قبل تحميل الجديد.
- **قسم الأنيميشن (جديد — تحت المكتبة، منفصل عن نماذج الصور):** نموذج **Wan 2.2 Anime NSFW 5B · 3.0Pro** لإنشاء مقاطع أنمي NSFW للبالغين (2–5 ثوانٍ) من **النص** أو بتحريك **صورة** (زر **+** في شريط الأمر يستورد صورة)؛ تحميل ملفات النموذج (~12.2 GB) من صفحة الأنيميشن نفسها، اختيار المدة (2/3/4/5 ث)، المقاس (9:16 480p/720p أو 16:9 480p)، السرعة (8/20/28 خطوة)، وزر إيقاف. تُحفظ المقاطع `.mp4` في `Pictures\Library\animations` مع حقن LoRA 3.0Pro في كل مقطع.
- **استوديو AI (اختياري)**: مدير أوامر غير خاضع للرقابة يحوّل طلباتك (بما فيها المحتوى الصريح) إلى وسوم Danbooru، ونموذج رؤية يبحث عن الشخصيات من عيّنات حقيقية ويختار الأفضل من 3 نتائج، مع تعديل الصورة السابقة («اجعل شعرها أحمر») ودعم LoRA.
- **أندرويد**: اتصال تلقائي بالحاسوب عبر الواي فاي، يعرض النماذج المثبّتة على الحاسوب فقط، محرر نصوص كامل (تحديد، قص/نسخ/لصق/تحديد الكل/مسح)، محادثات محفوظة، مكتبة محلية، مشاركة وحفظ، أدوات ويدجت، إدخال صوتي، **تحديث داخل التطبيق** ينزّل APK ويفتح المثبّت مباشرة.

### الترخيص والملكية

**ترخيص Open Studio الإصدار 1.1** — © 2026 **themdc (mdc385 · Xoventic)**. راجع [LICENSE](LICENSE).

- ✅ يُسمح بعرض الكود وتشغيله وتعديله للاستخدام الشخصي **غير التجاري** فقط.
- ❌ يُمنع البيع أو الاستغلال التجاري أو إعادة التوزيع أو النشر دون إذن كتابي.
- ❌ يُمنع الاستخدام في منتجات أو خدمات غير مصرّح بها أو نسبته إلى غير صاحبه.
- ℹ️ جميع الحقوق الأصلية تعود إلى **themdc (mdc385 · Xoventic)**، والمكونات الخارجية تبقى تحت تراخيصها ([THIRD_PARTY_NOTICES.md](THIRD_PARTY_NOTICES.md)).

### المساهمون

**themdc** (mdc385) — المالك والمُنشئ والمطوّر الوحيد لـ OpenStudio · Xoventic · [@mdc385](https://github.com/mdc385). راجع [CONTRIBUTORS.md](CONTRIBUTORS.md).

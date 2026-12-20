<p align="center">
  <img src="docs/branding/banner.png" alt="OpenStudio — Local AI Image Studio for Windows + Android Remote" width="100%" />
</p>

<h1 align="center">OpenStudio</h1>

<p align="center">
  <b>Local AI image studio for Windows with an Android remote — 100% Rust, private, LAN-only.</b><br/>
  Your images are generated on your own PC; your phone writes the prompts, picks the model and keeps the results.
</p>

<p align="center">
  <a href="https://github.com/mdc385/OpenStudio/releases/latest"><img src="https://img.shields.io/badge/release-v1.8.0-ffa94d?style=for-the-badge&logo=github&logoColor=white" alt="Release v1.8.0" /></a>
  <img src="https://img.shields.io/badge/Windows-10%20%7C%2011%20x64-3b82f6?style=for-the-badge&logo=windows&logoColor=white" alt="Windows 10/11 x64" />
  <img src="https://img.shields.io/badge/Android-7.0%2B-3ddc84?style=for-the-badge&logo=android&logoColor=white" alt="Android 7.0+" />
  <img src="https://img.shields.io/badge/Rust-100%25-b7410e?style=for-the-badge&logo=rust&logoColor=white" alt="100% Rust" />
</p>

<p align="center">
  <img src="https://img.shields.io/badge/license-Custom%20non--commercial-8b5cf6?style=flat-square&logo=opensourceinitiative&logoColor=white" alt="License" />
  <img src="https://img.shields.io/badge/owner-mdc385%20%C2%B7%20Xoventic-ffa94d?style=flat-square" alt="Owner mdc385 · Xoventic" />
  <img src="https://img.shields.io/badge/models-4%20families-22d3ee?style=flat-square" alt="4 model families" />
  <img src="https://img.shields.io/badge/cloud-none-4ade80?style=flat-square" alt="No cloud" />
</p>

<p align="center">
  <a href="#features">Features</a> ·
  <a href="#screenshots">Screenshots</a> ·
  <a href="#download--install">Install</a> ·
  <a href="#usage-guide">Usage</a> ·
  <a href="#architecture">Architecture</a> ·
  <a href="#technologies--dependencies">Tech</a> ·
  <a href="#build-from-source">Build</a> ·
  <a href="#changelog">Changelog</a> ·
  <a href="#license--ownership">License</a> ·
  <a href="#-العربية">العربية</a>
</p>

---

## Overview

**OpenStudio** is a complete local AI image studio. The **Windows app** manages the runtimes, models, prompt editing, generation, the image Library and an optional offline **AI Studio** assistant. The **Android app** is a fast native remote that connects to the PC over Wi‑Fi, mirrors only the models actually installed on the PC, and lets you generate, edit follow-ups, save, share and keep everything in one place.

- **No cloud, no accounts** — every image is generated on your own GPU/PC with ComfyUI.
- **100% Rust** on both ends (egui/eframe + wgpu, zero WebView on Android).
- **4 model families**: Z‑Image‑Turbo 6B, Illustrious XL v17, Sana‑Sprint 0.6B and NoobAI‑XL v1.1.
- **Optional AI Studio (1.6+)**: an internal uncensored Prompt Director (Qwen3.5‑4B abliterated) and Vision researcher/judge (Qwen3‑VL‑4B abliterated) that understand English & Arabic prompts, research characters, edit previous images and pick the best of 3 takes.
- **True in-app updates** on Android (1.7+): downloads the new APK and opens the system installer directly.

<p align="right"><sub>Created & maintained by <b>mdc385</b> · Xoventic</sub></p>

---

## Features

<table>
<tr><td width="50%" valign="top">

### 🖥️ Windows app
- Borderless custom window, tabs, command palette (`Ctrl+K`), light/dark themes
- Full **English + العربية (RTL)** with IBM Plex Sans Arabic
- **Runtimes & Models** manager: one-click ComfyUI runtime install, per-model download with resume/progress, remove
- **PC fit check** for every model (GPU + VRAM + driver, CPU, RAM, disk)
- **Local Library** in `Pictures\Library`: justified gallery, model filters + counts, prompt search, sorting, full viewer, Recycle Bin delete, NSFW lock
- Live **Model & System monitor**, Power card (stop servers / shut down PC)
- Built-in update downloader (GitHub Releases)

### 🤖 AI Studio (1.6+, internal offline assistants — never chat)
- **Prompt Director** — Qwen3.5‑4B‑abliterated GGUF: turns English/Arabic requests (explicit NSFW included, never refuses) into proper Danbooru tags for NoobAI / Illustrious
- **Vision Researcher & Judge** — Qwen3‑VL‑4B‑abliterated: studies real sample images, writes character design sheets, judges the best of 3 takes
- **Character research** — Danbooru wiki/tags + Wikipedia + DuckDuckGo + sample images, cached locally
- **Follow-up edits** — “make her hair red”, “remove the dress”, “same girl on a beach” edit the previous image (same seed, img2img, old attribute moved to the negative)
- **Best of 3** (ON by default) with vision judge, configurable
- **LoRA support** — drop `.safetensors` into `models\loras` or import in AI Studio, auto-picked by trigger words
- Optional models: `llama.cpp` runtime 31 MB · Director 2.7 GB · Vision 3.3 GB

</td><td width="50%" valign="top">

### 📱 Android remote
- Connects automatically over Wi‑Fi (UDP discovery + saved endpoint)
- Shows **only the models installed on the PC**
- Native device keyboard with a real selectable prompt editor (tap caret, drag / double-tap / long-press select, **Cut · Copy · Paste · Select all · Clear**, × Clear button)
- **Tap outside the composer to close the keyboard**; robust IME sync that survives different keyboards
- Background generation with foreground service + completion notification
- **Conversations** saved (`chats.json`) with lazy image reload, 3‑dot menu (rename / delete)
- **Local Library** on the phone, save to `Pictures/Library`, share sheet
- **Home-screen widgets**: Quick 4×2 (status + Create/Voice/Library), Recent 3×2
- **Voice → text** dictation (English & Arabic)
- NSFW content lock
- **In-app update installer (1.7+)**: auto-checks GitHub, downloads the APK with progress and opens the system package installer directly — no browser
- Full Arabic RTL, light/dark themes, **Android 7.0+ (API 24)**, arm64‑v8a · armeabi‑v7a · x86_64

</td></tr>
</table>

### Model families

| Model | Size | Type | Strengths |
|---|---|---|---|
| **Z‑Image‑Turbo 6B** | ~11.5 GB | GGUF + Qwen3‑4B encoder | Fast natural-language generation, 8 steps |
| **Illustrious XL v17** | ~6.9 GB | SDXL anime checkpoint | Danbooru tags, character accuracy, 28 steps |
| **Sana‑Sprint 0.6B** | ~7.8 GB | Diffusers worker | Ultra-fast 2-step generation via local Python worker |
| **NoobAI‑XL v1.1** | ~7.1 GB | SDXL anime/cartoon checkpoint | Danbooru + e621 tags, NSFW capable, 30 steps |

> Models, ComfyUI and optional AI runtimes are **not bundled** — they are downloaded on demand from their original publishers by the app.

---

## Screenshots

<table>
<tr>
  <td align="center" width="33%"><img src="docs/screenshots/windows-runtimes.jpg" alt="Runtimes & Models" /><br/><sub><b>Runtimes & Models</b> — install runtime, models, PC fit check</sub></td>
  <td align="center" width="33%"><img src="docs/screenshots/windows-library.jpg" alt="Windows Library" /><br/><sub><b>Library</b> — filters, search, sort, viewer</sub></td>
  <td align="center" width="33%"><img src="docs/screenshots/windows-system.jpg" alt="Model & System monitor" /><br/><sub><b>Model & System</b> — CPU/GPU/VRAM live monitor</sub></td>
</tr>
<tr>
  <td align="center" width="20%"><img src="docs/screenshots/android-home.jpg" alt="Android home" /><br/><sub><b>Android home</b></sub></td>
  <td align="center" width="20%"><img src="docs/screenshots/android-result.jpg" alt="Android result" /><br/><sub><b>Generated result</b></sub></td>
  <td align="center" width="20%"><img src="docs/screenshots/android-library.jpg" alt="Android library" /><br/><sub><b>Phone Library</b></sub></td>
  <td align="center" width="20%"><img src="docs/screenshots/android-chat-menu.jpg" alt="Android chat menu" /><br/><sub><b>Chat menu</b></sub></td>
  <td align="center" width="20%"><img src="docs/screenshots/android-widgets.jpg" alt="Home-screen widgets" /><br/><sub><b>Home-screen widgets</b></sub></td>
</tr>
</table>

---

## Download & Install

Grab the latest build from **[GitHub Releases](https://github.com/mdc385/OpenStudio/releases/latest)**. Every release ships exactly four files:

| # | File | Platform | Description |
|---|---|---|---|
| 1 | `OpenStudio-Setup-1.8.0-win-x64.exe` | Windows 10/11 x64 | Standard installer (no admin rights — installs to `%LOCALAPPDATA%\Programs\OpenStudio`) |
| 2 | `OpenStudio-1.8.0-universal.apk` | Android 7.0+ | Universal APK — arm64-v8a + armeabi-v7a + x86_64 |
| 3 | `OpenStudio-1.8.0-arm64-v8a.apk` | Android 7.0+ | ARM64 only — modern phones |
| 4 | `OpenStudio-1.8.0-armeabi-v7a.apk` | Android 7.0+ | ARMv7 only — older 32-bit devices |

### Requirements

| | Minimum | Recommended |
|---|---|---|
| PC GPU | NVIDIA with CUDA (6 GB VRAM) | 8 GB+ VRAM (e.g. RTX 3060 / 4070) |
| PC RAM / Disk | 16 GB / 30 GB free | 32 GB / 80 GB free (all models + AI Studio) |
| OS | Windows 10 x64 | Windows 11 x64 |
| Phone | Android 7.0 (API 24), same Wi‑Fi | Android 10+ |

### Quick start

1. **PC** — run `OpenStudio-Setup-1.8.0-win-x64.exe`, accept the license, choose **Desktop shortcut** / **Launch**, then in **Runtimes & Models** install the runtime and download a model.
2. **Phone** — install the APK that matches your device (or the universal one). Open it: it finds the PC automatically on the same Wi‑Fi (or set the IP in *Settings → PC connection*).
3. Type a prompt and press send — the image is generated on the PC, shown on the phone and saved to both libraries.
4. Keep apps updated: Windows via **Runtimes & Models → Update**, Android via **Settings → Software Update** (downloads and installs right inside the app).

---

## Usage guide

### Windows

| Step | Where | What happens |
|---|---|---|
| 1 | Title bar **download icon** | Opens **Runtimes & Models** (runtime, models, THIS PC fit check, update, uninstall) |
| 2 | Runtimes & Models → **Install** | Installs ComfyUI + Python + PyTorch (CUDA) + diffusers + GGUF loader |
| 3 | Runtimes & Models → **Download** | Downloads a model into `<app>\models` (restart-safe, resumable) |
| 4 | **Model chip** in composer | Choose model · aspect ratio · generate |
| 5 | **Library** (sidebar) | Browse, filter, search, open viewer, delete to Recycle Bin |
| 6 | **Settings** | Theme, language (EN/AR), default model, update check |
| 7 | **Settings → Open AI Studio** | Optional assistants: Prompt Director, Vision, research, Best of 3, LoRAs |

**Prompt tips**
- NoobAI / Illustrious: write what you want in English or Arabic — the Director turns it into Danbooru tags. Without it, simple tag prompts work.
- Follow-ups in the same chat: “make her hair red”, “remove her jacket”, “put her on a beach at sunset” edit the previous picture.
- Named characters (“Ganyu in a red dress”): the app researches them once (wiki + sample images) and caches the design sheet.

### Android

- **Generate**: model chip → pick only models installed on your PC; size chip → aspect ratio; type or dictate the prompt; send.
- **Prompt editor**: tap to place the caret, drag or double-tap / long-press to select, use the floating **Cut · Copy · Paste · Select all · Clear** menu; the leading button becomes **×** to clear everything.
- **Keyboard**: tap anywhere outside the composer to dismiss it; Back closes menus → keyboard → then minimizes the app.
- **Chats**: hamburger menu → chats with 3‑dot menu (rename / delete); tap + for a new chat.
- **Library**: everything generated is saved on the phone; viewer offers Download (to `Pictures/Library`), Share, NSFW lock and Use prompt.
- **Widgets**: add *OpenStudio Quick* or *OpenStudio Recent* from your launcher's widget picker.
- **Settings**: connection card (Find again / Forget PC / manual IP), appearance, language, animations, **Software Update** (auto-checks; shows *You're up to date* or *Update available → Download & install*) and About.

---

## Architecture

```
┌──────────────────────────── PC (Windows) ────────────────────────────┐
│  OpenStudio.exe  (Rust · egui/eframe · wgpu)                         │
│   ├─ Studio UI (chat, Library, Runtimes & Models, AI Studio)         │
│   ├─ Model / runtime manager → downloads into <app>\models, <app>\runtimes
│   ├─ Local HTTP API (127.0.0.1:8765)  ← phone over LAN (code auth)   │
│   ├─ ComfyUI manager (port 8188) + Sana-Sprint worker (port 8189)    │
│   ├─ AI Studio (optional, on demand):                                │
│   │    llama-server (Vulkan/CPU, random port, killed after each step)│
│   │    Prompt Director · Vision Researcher & Judge                   │
│   └─ Library: %USERPROFILE%\Pictures\Library  (PNG + JSON sidecar)   │
└──────────────────────────────────────────────────────────────────────┘
             ▲  Wi-Fi (LAN only): UDP discovery 45678 · HTTP 8765
             ▼
┌──────────────────── Android phone (Rust · egui · wgpu) ──────────────┐
│  MainActivity (NativeActivity) → libopenstudio_mobile.so             │
│   ├─ Chat UI, Prompt editor (hidden EditText IME bridge), sidebar    │
│   ├─ Library (local files), viewer, share/download                     │
│   ├─ Service & notifications, widgets (Quick / Recent)               │
│   └─ Java bridge: Bridge.java · MainActivity · Widgets · ApkProvider │
└──────────────────────────────────────────────────────────────────────┘
```

### Repository layout

```
OpenStudio/
├── windows/
│   ├── studio/                  Windows app (Rust crate)
│   │   ├── src/main.rs          UI, HTTP API, generation pipeline, manager
│   │   ├── src/ai_assist.rs     Prompt Director, Vision, research, LoRAs, edits
│   │   ├── src/prompt_algo.rs   shared smart prompt-suggestion engine
│   │   ├── build.rs · Cargo.toml · assets/
│   ├── installer/               Installer & uninstaller crate
│   │   ├── src/main.rs · build.rs · Cargo.toml
│   ├── sana_sprint_server.py    Local diffusers worker for Sana-Sprint
│   └── README.md
├── android/
│   ├── OpenStudioMobile/        Android app crate (cdylib)
│   │   ├── src/lib.rs           UI, networking, chats, library, updates
│   │   ├── src/abridge_android.rs  JNI bridge (Rust side)
│   │   ├── src/prompt_algo.rs · src/main.rs
│   │   ├── android/AndroidManifest.xml · java/ · res/
│   ├── build_apk.py             Packages universal / arm64-v8a / armeabi-v7a APKs
│   └── README.md
├── assets/                      Shared source icons, fonts, model icons
├── docs/
│   ├── branding/banner.png      GitHub banner
│   └── screenshots/             App screenshots
├── .github/workflows/release.yml  CI: builds all 4 release artifacts
├── LICENSE                      Open Studio License 1.1 (custom, mdc385 / Xoventic)
├── THIRD_PARTY_NOTICES.md       Third-party components & licenses
└── README.md
```

---

## Technologies & dependencies

| Layer | Technology | License |
|---|---|---|
| Windows app | Rust · `eframe` / `egui` · `wgpu` | MIT / Apache‑2.0 |
| Windows app helpers | `image` · `ureq` (rustls) · `serde` / `serde_json` · `tungstenite` · `unicode-bidi` · `winresource` | MIT / Apache‑2.0 |
| Android app | Rust · `eframe` / `egui` · `wgpu` · `jni` · `android-activity` | MIT / Apache‑2.0 |
| Android build | `aapt2` · `d8` · `apksigner` · `zipalign` (Android SDK) · JDK 17 | Apache‑2.0 / GPL‑2.0 (OpenJDK) |
| Image generation | ComfyUI + PyTorch + diffusers (downloaded runtime) | GPL‑3.0 / BSD‑3‑Clause / Apache‑2.0 |
| Models | Z‑Image‑Turbo, Illustrious XL, Sana‑Sprint, NoobAI‑XL (downloaded) | Their respective model licenses |
| AI Studio (optional) | `llama.cpp` · Huihui‑Qwen3.5‑4B‑abliterated · Huihui‑Qwen3‑VL‑4B‑Instruct‑abliterated (downloaded) | MIT · Apache‑2.0 |
| Fonts | IBM Plex Sans Arabic (SIL OFL 1.1) · Inter (SIL OFL 1.1) · JetBrains Mono (SIL OFL 1.1) | SIL OFL 1.1 |
| Icons | Lucide icons | ISC |
| Utility | 7‑Zip console `7zr.exe` (runtime extraction on Windows) | LGPL‑2.1 (unRAR restriction) |

See **[THIRD_PARTY_NOTICES.md](THIRD_PARTY_NOTICES.md)** for details and links.

---

## Build from source

### Prerequisites
- Rust stable (`rustup`), targets: `x86_64-pc-windows-msvc`, `aarch64-linux-android`, `armv7-linux-androideabi`, `x86_64-linux-android`
- Visual Studio C++ build tools (Windows)
- Android SDK + NDK 28 + JDK 17 (for the APKs) — set `ANDROID_HOME` and `JAVA_HOME`

### Windows app + installer

```powershell
# 1) app
cd windows\studio
cargo build --release --bin OpenStudio
copy target\release\OpenStudio.exe ..\..\dist\OpenStudio.exe

# 2) installer (embeds ..\..\dist\OpenStudio.exe)
cd ..\installer
$env:CARGO_TARGET_DIR = "..\studio\target"
cargo build --release
copy ..\studio\target\release\OpenStudio-Setup.exe ..\..\dist\OpenStudio-Setup-1.8.0-win-x64.exe
```

### Android APKs

```powershell
# NDK toolchain (set for each target)
$ndk = "$env:ANDROID_HOME\ndk\28.2.13676358\toolchains\llvm\prebuilt\windows-x86_64\bin"
$targets = @(
  @{ t = "x86_64-linux-android";    cc = "x86_64-linux-android24-clang.cmd" },
  @{ t = "aarch64-linux-android";   cc = "aarch64-linux-android24-clang.cmd" },
  @{ t = "armv7-linux-androideabi"; cc = "armv7a-linux-androideabi24-clang.cmd" }
)
foreach ($x in $targets) {
  $u = $x.t.ToUpper().Replace("-", "_")
  $env:CC_$($x.t.Replace("-", "_").Replace(".", "_")) = "$ndk\$($x.cc)"
  $env:AR_$($x.t.Replace("-", "_").Replace(".", "_")) = "$ndk\llvm-ar.exe"
  Set-Item "Env:CARGO_TARGET_${u}_LINKER" "$ndk\$($x.cc)"
  cargo build --release --lib --target $x.t --manifest-path android\OpenStudioMobile\Cargo.toml
}

# package: universal + arm64-v8a + armeabi-v7a
python android\build_apk.py
# or one variant:  python android\build_apk.py --only arm64-v8a
```

Version numbers live in one place for Android: `android/OpenStudioMobile/android/AndroidManifest.xml` (`versionCode`, `versionName`). `build_apk.py` reads them automatically. Outputs go to `dist/android/`.

### Continuous delivery

`.github/workflows/release.yml` builds **all four release artifacts** on push of a `v*` tag (or manually via *Run workflow*) and attaches them to the GitHub Release:

1. `OpenStudio-Setup-<ver>-win-x64.exe` (windows-latest)
2. `OpenStudio-<ver>-universal.apk` (ubuntu-latest: arm64-v8a + armeabi-v7a + x86_64)
3. `OpenStudio-<ver>-arm64-v8a.apk` (ARM64 only)
4. `OpenStudio-<ver>-armeabi-v7a.apk` (ARMv7 only)

Sign the APKs with the same key as previous releases by adding the base64 of `android/debug.keystore` as the repository secret `ANDROID_KEYSTORE_B64` (if missing, CI generates a throwaway debug key).

---

## Changelog

| Version | Highlights |
|---|---|
| **v1.8.0** | Rebrand to **mdc385 / Xoventic**, custom license, security & privacy audit, clean repository, CI release workflow with **4 artifacts** (Windows Setup, universal / arm64-v8a / armeabi-v7a APKs), premium documentation & banner |
| v1.7.0 | Android **in-app update installer** (APK download + system installer, permission flow, GitHub redirect fallback), keyboard/IME hardening (tap-outside closes keyboard, IME-hidden sync), overlay click-through fixes, redesigned draggable Settings/About without X, cleaner About, compact toasts, new Searching-for-PC card |
| v1.6.0 | **AI Studio**: uncensored Prompt Director + Vision researcher/judge, character research & vision design sheets, Best-of-3 judge, follow-up img2img edits with job records, custom negatives, LoRA registry + auto-pick |
| v1.5.0 | Android prompt editor rewrite: caret tap, drag / double-tap / long-press selection, Cut/Copy/Paste/Select all/Clear pills, × Clear, generation-tagged IME sync |
| v1.4.0 | NoobAI‑XL v1.1 model (Danbooru + e621 tags), 4-model manager / library / fit UI |
| v1.3.0 | Runtimes & Models redesign with PC fit check, Library filters/search/sort, Recycle Bin delete, created date |
| v1.2.0 | Android 3‑dot chat menu (rename/delete), saved conversations, Back button handling, stale-job guards |
| v1.1.0 | Android home-screen widgets, voice→text dictation, Android 7.0+ support |
| v1.0.1 | Android performance pass (O(n) wrapping, cached bubbles, async suggestions, panic isolation) |
| v1.0.0 | First release: Windows app + installer, Android remote, runtime/model manager, updates |

---

## License & Ownership

**Open Studio License 1.1 — © 2026 mdc385 (Xoventic).** See [LICENSE](LICENSE).

- ✅ You may view, run and modify the source for **personal, non-commercial use**.
- ❌ You may **not sell**, commercially exploit, redistribute or publish the source or derivative works without written permission.
- ❌ You may not use the project in unauthorized products/services or misrepresent its origin.
- ℹ️ All original code, design, documentation and branding remain the property of **mdc385 (Xoventic)**.
- ℹ️ Third-party components (crates, fonts, icons, tools, models, runtimes) remain under their own licenses and are not claimed as ours — see [THIRD_PARTY_NOTICES.md](THIRD_PARTY_NOTICES.md).

---

## Credits & Acknowledgements

- **Created, designed & developed by [mdc385](https://github.com/mdc385) — Xoventic.**
- Built with [egui / eframe](https://github.com/emilk/egui), [wgpu](https://wgpu.rs), [ComfyUI](https://github.com/comfyanonymous/ComfyUI), [llama.cpp](https://github.com/ggml-org/llama.cpp), [PyTorch](https://pytorch.org), [diffusers](https://github.com/huggingface/diffusers).
- Fonts: IBM Plex Sans Arabic, Inter, JetBrains Mono (SIL OFL 1.1). Icons: Lucide (ISC).
- Model authors & publishers: Z‑Image‑Turbo, Illustrious XL, Sana‑Sprint, NoobAI‑XL, and the Huihui Qwen abliterated assistant models — all downloaded from their original publishers under their own licenses.

<p align="center"><sub>OpenStudio · made by mdc385 · Xoventic</sub></p>

---

<h2 id="-العربية" align="right">🇸🇦 العربية</h2>

<div dir="rtl">

**OpenStudio** هو استوديو صور محلي كامل بالذكاء الاصطناعي: تطبيق سطح مكتب لويندوز مع تطبيق أندرويد للتحكم عن بُعد عبر الواي فاي. الصور تُنشأ على حاسوبك الخاص فقط — دون سحابة ودون حسابات، وبكود **Rust 100%** على الطرفين.

### المميزات

- **تطبيق ويندوز**: واجهة بلا إطار، تبويبات، لوحة أوامر (`Ctrl+K`)، وضع داكن/فاتح، ولغة عربية كاملة مع خط IBM Plex Sans Arabic.
- **مدير البرامج والنماذج**: تثبيت ComfyUI بضغطة، تنزيل النماذج الأربعة (Z‑Image‑Turbo 6B · Illustrious XL v17 · Sana‑Sprint 0.6B · NoobAI‑XL v1.1) مع استكمال التنزيل، وفحص توافق جهازك (كرت الشاشة، الذاكرة، القرص).
- **المكتبة المحلية** في `Pictures\Library`: معرض صور مع فلاتر وبحث وترتيب وعارض كامل وحذف إلى سلة المحذوفات وقفل المحتوى غير المناسب.
- **استوديو AI (اختياري)**: مساعد داخلي غير خاضع للرقابة (لا يدردش معك أبدًا):
  - **مدير الأوامر** يحوّل طلباتك بالعربية أو الإنجليزية (بما فيها المحتوى الصريح) إلى وسوم Danbooru دقيقة لنماذج NoobAI / Illustrious.
  - **باحث ورؤية**: يدرس صور الشخصيات الحقيقية ويكتب بطاقة تصميمها، ثم **يختار الأفضل من 3 نتائج**.
  - **بحث عن الشخصيات** تلقائيًا (Danbooru + ويكيبيديا + عيّنات صور) مع حفظ النتائج محليًا.
  - **تعديل الصورة السابقة**: «اجعل شعرها أحمر»، «اخلع السترة»، «نفس الشخصية على الشاطئ» — بنفس البذرة (seed) و img2img.
  - **دعم LoRA**: ضع ملفات `.safetensors` في `models\loras` أو استوردها من الاستوديو.
- **تطبيق أندرويد**: يتصل بحاسوبك تلقائيًا على نفس شبكة الواي فاي، ويعرض النماذج المثبّتة على الحاسوب فقط.
  - لوحة مفاتيح الجهاز مع محرر نصوص حقيقي (تحديد، **قص · نسخ · لصق · تحديد الكل · مسح**، زر × للمسح).
  - أغلق لوحة المفاتيح بالضغط خارج مربع الكتابة.
  - **تحديث داخل التطبيق (1.7+)**: يكتشف الإصدار الجديد، ينزّل ملف APK مع شريط تقدّم، ويفتح مثبّت النظام مباشرة.
  - محادثات محفوظة، مكتبة على الهاتف، حفظ ومشاركة، أدوات ويدجت للشاشة الرئيسية (سريعة 4×2 وأخيرة 3×2)، إدخال صوتي، وقفل NSFW.
  - يعمل من **أندرويد 7.0+** بصيغ: `universal` · `arm64-v8a` · `armeabi-v7a`.

### التحميل والتثبيت

من **[صفحة الإصدارات](https://github.com/mdc385/OpenStudio/releases/latest)** — كل إصدار يحتوي **4 ملفات** فقط:

| # | الملف | النظام |
|---|---|---|
| 1 | `OpenStudio-Setup-1.8.0-win-x64.exe` | ويندوز 10/11 x64 — مثبّت عادي بدون صلاحيات مدير |
| 2 | `OpenStudio-1.8.0-universal.apk` | أندرويد 7.0+ — يحتوي arm64-v8a + armeabi-v7a + x86_64 |
| 3 | `OpenStudio-1.8.0-arm64-v8a.apk` | أندرويد 7.0+ — الهواتف الحديثة (64 بت) |
| 4 | `OpenStudio-1.8.0-armeabi-v7a.apk` | أندرويد 7.0+ — الأجهزة القديمة (32 بت) |

**الخطوات:**
1. الحاسوب: شغّل المثبّت ← اقبل الترخيص ← افتح **البرامج والنماذج** ← ثبّت البرنامج ↔ نزّل نموذجًا.
2. الهاتف: ثبّت ملف APK المناسب ← افتح التطبيق ليجد الحاسوب تلقائيًا (أو أدخل عنوان IP من الإعدادات).
3. اكتب وصفًا واضغط إرسال — ستُنشأ الصورة على حاسوبك وتظهر على الهاتف وتُحفظ في المكتبتين.
4. التحديثات: ويندوز من **البرامج والنماذج ← تحديث**، وأندرويد من **الإعدادات ← تحديث البرنامج**.

### الترخيص والملكية

**ترخيص Open Studio الإصدار 1.1 — © 2026 mdc385 (Xoventic).** راجع ملف [LICENSE](LICENSE):

- ✅ يُسمح بعرض الكود وتشغيله وتعديله للاستخدام الشخصي **غير التجاري** فقط.
- ❌ يُمنع بيع الكود أو استغلاله تجاريًا أو إعادة توزيعه أو نشره دون إذن كتابي.
- ❌ يُمنع استخدامه في منتجات أو خدمات غير مصرّح بها أو نسبته إلى غير صاحبه.
- ℹ️ جميع الحقوق الأصلية للكود والتصميم والتوثيق والهوية البصرية تعود حصريًا إلى **mdc385 (Xoventic)**.
- ℹ️ المكونات الخارجية (المكتبات، الخطوط، الأيقونات، النماذج، البرامج) تبقى تحت تراخيصها الخاصة — راجع [THIRD_PARTY_NOTICES.md](THIRD_PARTY_NOTICES.md).

### تنبيه

النماذج وبرنامج ComfyUI **غير مضمّنة** في التطبيق؛ يحمّلها المستخدم من مصادرها الأصلية من داخل التطبيق وتخضع لتراخيص أصحابها.

<p align="center"><sub>صنع بواسطة <b>mdc385</b> · <b>Xoventic</b></sub></p>

</div>

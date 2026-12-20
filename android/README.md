# OpenStudio Mobile for Android — v1.9.6 (100% Rust + tiny JNI bridge)

Android client for the **OpenStudio PC** desktop app. Images are generated on the PC's local models
over Wi‑Fi (LAN only); the phone is the remote front-end and keeps a local library of everything you
create. Created by **themdc (mdc385 · Xoventic)**.

## Files
- `OpenStudioMobile/` — Rust crate (`libopenstudio_mobile.so`): app in `src/lib.rs`, Android JNI bridge in
  `src/abridge_android.rs` + `android/java/com/openstudio/mobile/Bridge.java`, `MainActivity.java` (NativeActivity subclass: routes Back to Rust), `ApkProvider.java` (secure read-only provider for the in-app update installer), `KeepAliveService.java`, widgets (`Widgets.java`, `QuickWidgetProvider.java`, `RecentWidgetProvider.java`, `WidgetActionActivity.java`)
- `build_apk.py` — compiles the Java layer with javac + d8 (`classes.dex`), links resources with aapt2, and packages three variants into `dist/android/` (versionCode/versionName are read from `AndroidManifest.xml`):
  - `OpenStudio-1.9.6-universal.apk` (arm64-v8a + armeabi-v7a + x86_64)
  - `OpenStudio-1.9.6-arm64-v8a.apk`
  - `OpenStudio-1.9.6-armeabi-v7a.apk`
  Environment: `ANDROID_HOME` (SDK), `JAVA_HOME` (JDK 17), optional `OPENSTUDIO_KEYSTORE`.

- `debug.keystore` — local debug signing key (created automatically by `build_apk.py` if missing)

## Requirements
- **Android 7.0 (API 24) and newer** (minSdk 24, NDK target API 24). Older devices without Vulkan fall back to the GLES backend.
- Wi‑Fi on the same network as the PC running OpenStudio.

## Home-screen widgets
Two widgets (long-press the home screen → *Widgets* → *OpenStudio*):
- **OpenStudio Quick** (4×2) — app icon, current model, live connection status (`● PC connected` green / `○ Searching for PC` amber) and three buttons:
  **+ Create** → opens a new chat with the keyboard up · **Voice** → starts voice dictation immediately · **Library** → opens your image gallery.
  Tapping the card itself opens the app. The status + model are pushed by the app whenever the connection or selected model changes (`Bridge.updateWidgetStatus`), so the widget is always in sync.
- **OpenStudio Recent** (3×2) — shows the newest generated image (decoded small, cropped and rounded for RemoteViews), refreshed automatically each time a generation is saved; tap to open the Library. Shows the app icon + “No images yet” before your first image.
- Widget buttons go through a tiny invisible `WidgetActionActivity` that stores the action for the Rust UI (`Bridge.setPendingAction`) and brings the app task to the front — works for a cold start and while the app is already open.
- Widget code (`Widgets.java`, `QuickWidgetProvider`, `RecentWidgetProvider`) is fully wrapped in try/catch so a widget can never crash the app.

## Voice → text (dictation)
- Tap the **microphone button** in the composer (bottom corner, replaces the send arrow while the prompt is empty) or the widget's **Voice** button.
- While listening: the mic button turns accent-coloured and pulses, and a pill above the composer shows `Listening… speak now`, then live partial words as you speak (or `Recognizing…` while the result is finalized). Tap the mic again to stop.
- The final text is inserted into the composer prompt (English → `en-US`, Arabic → `ar-SA`). The first use asks for the **microphone** permission; if no speech recognizer exists on the device, or there is no network, or nothing was understood, a clear toast explains what happened. There is also a 22 s safety timeout so the mic can never get stuck on “listening”.
- Implemented with Android's `SpeechRecognizer` (`Bridge.startVoice/stopVoice`); results are delivered to Rust through the registered native callback `nativeVoice(kind, text)`.

## Conversations (saved on device)
- **Chats persist across restarts** — up to 60 recent chats (80 items each) are saved to `files/chats.json` when you send, finish, stop, rename, delete or toggle NSFW. Text and metadata are stored; generated images stay in your Library and are re-decoded **lazily on a worker thread** the first time the chat is shown again (soft pulsing placeholder while they load). Jobs interrupted by closing the app come back as “tap Try again”.
- **3-dot chat menu** — every row in the sidebar has a **⋮** button: **Rename** opens a dialog typed with the device keyboard (auto-focused, Save / Cancel, max 48 chars), **Delete** switches to *Tap again to delete* (so a single stray tap can't wipe a chat; deleting the chat that is currently generating stops its job first and re-points pending work safely at the remaining chats). Home also shows a toast (“Chat deleted” / “Chat renamed”).
- **Chat title** — the active chat's title appears in the top bar (truncated to 26 chars); a new chat is named after its first prompt automatically. **New chat** reuses an existing empty chat instead of piling up empty rows.
- **Stale job events are ignored** — progress/done/failed/accepted events that arrive after a stop or delete can no longer touch another chat or resurrect a stopped job.

## Back button & gestures
- Pressing system **Back** is handled in Rust (winit delivers it as `BrowserBack`; `MainActivity.onBackPressed` is a belt-and-braces fallback) and closes the top-most surface in order: rename dialog → chat menu → voice dictation → image viewer → library viewer → Library → sheet (About returns to Settings first) → sidebar → keyboard. Only when nothing is open does it call `Bridge.minimizeApp()` (`moveTaskToBack`) so the app stays alive in the background instead of exiting.

## Features
- **Opens straight into the app** — no passcode / lock screen (the LAN protocol still authenticates
  with the built-in access code automatically).
- **Automatic PC discovery** — remembers the last PC, probes it first on every reconnect, and falls
  back to UDP discovery (`255.255.255.255`, the subnet broadcast `x.y.z.255`, emulator loopback and a
  unicast probe to the saved IP). Three missed pings are tolerated; manual IP, *Find PC again* and
  *Forget this PC* live in Settings.
- **In-app update installer (1.7.0+)** — the GitHub release check runs automatically (with a redirect fallback when the API is rate-limited). When a newer version exists a prominent card in Settings shows **Download & install**: the APK is downloaded into the app's private folder with a live progress bar and the system package installer is opened directly (no browser; needs *Install unknown apps* once, which the app takes you to). When up to date, the card simply shows a green *You're up to date* state.
- **Keyboard & overlays** — tap outside the prompt to dismiss the keyboard; IME edits always resync with the native field; taps on sheets, pickers, menus or the viewer can never reach the prompt underneath.
- **Settings / About sheets** — draggable top handle, no close button (drag down or tap outside), redesigned cards for connection, appearance, updates and about.
- **Follow-up edits** — every image remembers its PC job id; your next message in the same chat is sent with `base` = that job, so asking *“make her hair red”* or *“remove the dress”* edits the previous picture on the PC (same seed, img2img) instead of starting from scratch. Works with the PC's Prompt Director when installed, and with built-in tag rules otherwise.
- **Models come from the PC** — `/api/ping` reports only the models installed on the PC (`models`
  list). The composer chip and the model picker show exactly those models (with brand icons and
  descriptions). The app ships support for all four PC models — Z-Image-Turbo 6B, Illustrious XL v17,
  Sana-Sprint 0.6B and **NoobAI-XL v1.1** (NSFW-capable anime / cartoon, Danbooru + e621 tags).
  Download a new model in the PC app's **Runtimes & Models** screen and it appears on the phone
  automatically. When the PC has no model yet, the app tells you where to download one.
- **Default device keyboard (IME) + prompt editor** — a hidden native EditText owns the real IME
  connection (composing, predictions, clipboard) while Rust paints the field. Typing, **deleting /
  backspace** and composing are rock-solid: every user edit or selection change is pushed to Rust
  with a generation tag (`Bridge.nativeImeEvent`, registered with `RegisterNatives`), and Rust drops
  events older than its last programmatic edit — so clearing after send, suggestion chips or voice
  dictation can never be overwritten by a stale echo, and a delayed key can never erase fresh text.
  - **Caret & selection**: tap anywhere in the prompt to move the caret; **drag** to select text;
    **double-tap** or **long-press** a word to select it (and drag to extend). The selection is also
    set on the native EditText, so typing replaces it and Backspace deletes it natively.
  - **Editing menu**: Cut · Copy · Paste · Select all · Clear in a floating pill bar above the
    field, clipboard read/write through Android's ClipboardManager; long-press on an empty prompt
    offers Paste. Works in the composer **and** the *Rename chat* dialog.
  - **Clear buttons**: the leading composer button turns into **×** whenever there is text (one tap
    clears the whole prompt); every field also has Clear in the selection menu.
  - The composer follows the keyboard slide at 60 fps and sits exactly above it; tapping the field
    after the keyboard was dismissed with Back re-opens it instantly.
- **True full-screen / immersive** with system bars hidden (swipe from an edge reveals them briefly).
- **ChatGPT-inspired UI**: top bar, greeting + 3 smart prompt suggestions (personalized from your
  prompt history), user bubbles, assistant thread with the dot-matrix loading card + live percent and
  step/timer readout, rounded composer, sliding sidebar, bottom sheets, full-screen viewer.
- **Background generation + notifications**: a foreground service keeps job polling alive when you
  leave the app; a system notification announces the finished image (Android 13+ asks for notification
  permission once). The image is saved in the app's library even if the app is in the background.
- **Local Library**: every generated image is saved on the device (PNG + metadata), shown in a
  justified gallery with real aspect ratios; viewer with prompt, model, *Use prompt* and *Delete*.
- **Image viewer (chat + library)**: Download (saves the PNG to `Pictures/Library` on the phone) and
  Share (Android share sheet) next to close.
- **NSFW lock (secret code 385)**: mark any generated image NSFW from the image chip in chat or the
  lock button in the library viewer. Locked images show a placeholder; enter **385** to unlock for
  the session; *Lock NSFW* re-locks. Same behaviour on the PC.
- **Dark + Light themes**, **English + العربية (RTL, IBM Plex Sans Arabic)**.
- **Settings sheet**: theme, language, animations toggle, PC connection status/ping, *Find PC again*,
  *Forget this PC*, manual IP connect, traffic stats, **Update**, **About**.
- **Stability & older Android**: release builds unwind on panic (logged + recovered, never killed silently), the job thread converts any unexpected error into a clean “try again” message, the network + thumbnail worker threads self-heal, lazy chat image decoding runs off the UI thread with per-file error isolation, `largeHeap` is enabled for low-RAM phones, and the app targets **Android 7.0+** with GLES fallback.
- **Updates**: the app checks the latest release of `github.com/mdc385/OpenStudio` a few
  seconds after launch, again whenever you open Settings (if the last check failed or hasn't run yet),
  and on tapping the Update button. When a newer version exists the Update button turns accent-coloured
  (`Update vX.Y.Z`), a toast announces it, and tapping it opens the GitHub release APK download in the
  device browser for installation. When you already have the latest version the button shows a green
  **✓ No update** state, and tapping it re-checks and confirms “OpenStudio is up to date”.

## Performance (0.6.0+)
- **Instant typing** — `Bridge.java` TextWatcher → `nativeWake` → `request_repaint()` on the next frame.
- **Event-driven frame pacing** — idle screen = 0 frames (measured ~0.2 % CPU on the emulator); running
  jobs animate at 60 fps; toasts fade at 30 fps; network updates only wake the UI when they change or
  when a screen showing the ping is visible.
- **Fast library** — thumbnails (384 px) are cached on disk as raw RGBA (`files/thumbs/*.rgba`,
  validated against the PNG mtime), decoded by two worker threads that wake the UI when ready; the
  library scan runs off the UI thread; newly generated images are written straight from the downloaded
  PNG bytes (no re-encode) with the thumbnail pre-built.
- **Memoised bidi / text wrapping / font handles** and NSFW state kept in memory instead of reading
  the JSON sidecar every frame.
- **Release profile tuned for speed** — `opt-level = 3` + thin LTO.
- **Network**: manual connect / rediscover / forget wake the network thread within ~50 ms; jobs are
  polled every 120–320 ms (adaptive); ping timeout 900 ms; job polling tolerates ~30 s of Wi‑Fi blips,
  image downloads retry 5 times, a lost job (404) fails fast.

## Install
1. Keep **OpenStudio on the PC** open (LAN server on port `8765`, discovery UDP `45678`).
2. Install the APK matching your phone (`OpenStudio-1.9.6-arm64-v8a.apk` for modern phones, `-armeabi-v7a` for 32-bit devices, `-universal` for everything).
3. Phone and PC on the same Wi‑Fi. Open the app — it finds the PC and connects automatically.
4. Models shown on the phone are exactly the models installed on the PC (PC → **Runtimes & Models**).

## PC ↔ phone API (LAN, access-code protected)
- `GET /api/ping?code=…` → `{ok, busy, comfy_up, sana_ready, stopped, runtime, models:[installed keys], sizes, version}`
- `POST /api/generate {code, prompt, model, size}` → `{job}` or `409 {busy:true}` / `503 {error}` (runtime/model missing, servers stopped)
- `GET /api/job?id=…&code=…`, `GET /api/image?id=…&code=…`, `POST /api/stop {code, id}`
- UDP `45678`: `OPENSTUDIO_DISCOVER` → `{service:"openstudio", name, port, busy, version}`

## Colisiumos (new in 1.9.6)
Sidebar -> **Colisiumos**: import existing **NSFW character collections** (Android 18, Chun-Li) straight to the phone from the Danbooru public gallery (`rating:explicit`, full-resolution originals >= 1000 px and >= 250 KB, comics / manga / monochrome / sketch / chibi / lowres / animated skipped, adult-only filter skips loli / shota / child / young / underage tags). Pick **8 / 12 / 20** pictures and press **Import** - files are stored offline in the app's private storage (`colisiumos/<character>/`), shown in a locked gallery (NSFW unlock code 385), with a fullscreen viewer (browse, save to phone Pictures, share, delete) and a progress bar + Stop button. Needs internet for the import only.

## Rebuild
```powershell
# Prerequisites: Rust + rustup targets aarch64-linux-android, armv7-linux-androideabi, x86_64-linux-android
# ANDROID_HOME = Android SDK (platforms;android-35, build-tools;37.0.0, ndk;28.2.13676358)
# JAVA_HOME   = JDK 17
$ndk = "$env:ANDROID_HOME\ndk\28.2.13676358\toolchains\llvm\prebuilt\windows-x86_64\bin"
$targets = @(
  @{ t = "aarch64-linux-android";   cc = "aarch64-linux-android24-clang.cmd" },
  @{ t = "armv7-linux-androideabi"; cc = "armv7a-linux-androideabi24-clang.cmd" },
  @{ t = "x86_64-linux-android";    cc = "x86_64-linux-android24-clang.cmd" }
)
foreach ($x in $targets) {
  $u = $x.t.ToUpper().Replace("-", "_")
  $v = $x.t.Replace("-", "_")
  Set-Item "Env:CC_$v" "$ndk\$($x.cc)"
  Set-Item "Env:AR_$v" "$ndk\llvm-ar.exe"
  Set-Item "Env:CARGO_TARGET_${u}_LINKER" "$ndk\$($x.cc)"
  cargo build --release --lib --target $x.t --manifest-path android\OpenStudioMobile\Cargo.toml
}
cd android
python build_apk.py                 # universal + arm64-v8a + armeabi-v7a
python build_apk.py --only arm64-v8a
```
Version sources: `android/AndroidManifest.xml` (`versionCode`, `versionName` read by `build_apk.py`) and `src/lib.rs` (`APP_VERSION`). The release check compares the GitHub release tag (`vX.Y.Z`) with `APP_VERSION`.

## License
[Open Studio License 1.1](../LICENSE) — © 2026 themdc (mdc385 · Xoventic). Personal non-commercial use only; no selling or redistribution. Third-party components retain their own licenses (see [THIRD_PARTY_NOTICES.md](../THIRD_PARTY_NOTICES.md)).

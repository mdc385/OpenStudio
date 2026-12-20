#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]
//! OPEN STUDIO — 100% Rust local image studio (egui/eframe), OpenCode-inspired UI:
//! sidebar with workspaces + sessions, browser-style tabs, command palette (Ctrl+K), settings, toasts, animations.
//! Models: Z-Image-Turbo 6B (GGUF), waiIllustriousSDXL v17 (SDXL anime), Sana-Sprint 0.6B (diffusers worker) and NoobAI-XL v1.1 (SDXL anime, NSFW-capable, Danbooru + e621 tags).

use eframe::egui;
use egui::{Align, Align2, Color32, CornerRadius, FontFamily, FontId, Layout, Margin, Rect, RichText, Stroke, Vec2};
use serde_json::json;
use std::collections::HashMap;
use std::io::{BufRead, BufReader, Read, Write as IoWrite};
use std::net::{TcpListener, TcpStream, UdpSocket};
use std::os::windows::process::CommandExt;
use std::path::PathBuf;
use std::process::{Command, Stdio};
use std::sync::atomic::{AtomicBool, AtomicU32, AtomicU64, AtomicU8, Ordering};
use std::sync::mpsc::{self, Receiver, Sender};
use std::sync::{Arc, Mutex, OnceLock};
use std::thread;
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

// shared prompt-suggestion engine (same file is included by the Android app)
include!("prompt_algo.rs");
// AI Assist (1.6.0): Prompt Director + Vision researcher/judge + LoRA registry + generation orchestrator
include!("ai_assist.rs");
// Animation studio (Wan 2.2 Anime NSFW 5B): model files, job runner, clips and UI
include!("anim_assist.rs");
// Colisiumos: curated NSFW character collections (Android 18, Chun-Li)
include!("col_assist.rs");

// ------------------------------------------------------------------ constants
const COMFY_URL: &str = "http://127.0.0.1:8188";
/// Version shown in the UI, sent to the phone and compared with the latest GitHub release.
const APP_VERSION: &str = "1.9.4";
const APP_AUTHOR: &str = "themdc (mdc385 · Xoventic)";
const GITHUB_REPO: &str = "mdc385/OpenStudio";

// ------------------------------------------------------------------ generation speed / quality presets
/// Fast = fewest steps, single take, no helper models. Normal = balanced steps, single take, no helpers.
/// High = more steps + optional helpers (director / research / best-of-3 judge) when installed & enabled.
const GEN_FAST: u8 = 0;
const GEN_NORMAL: u8 = 1;
const GEN_HIGH: u8 = 2;
static GEN_MODE: AtomicU8 = AtomicU8::new(GEN_NORMAL);
fn gen_mode_label(mode: u8) -> &'static str {
    match mode {
        GEN_FAST => tr("Fast", "سريع"),
        GEN_HIGH => tr("High quality", "جودة عالية"),
        _ => tr("Normal", "عادي"),
    }
}
fn gen_mode_short(mode: u8) -> &'static str {
    match mode {
        GEN_FAST => "fast",
        GEN_HIGH => "high",
        _ => "normal",
    }
}
/// KSampler steps per model and speed preset (also drives the ETA / step readout).
fn gen_steps(model: ModelKind, mode: u8) -> u32 {
    match model {
        ModelKind::ZImage => 8,
        ModelKind::SanaSprint => 2,
        ModelKind::NoobAI => match mode {
            GEN_FAST => 14,
            GEN_HIGH => 30,
            _ => 22,
        },
        ModelKind::Illustrious => match mode {
            GEN_FAST => 14,
            GEN_HIGH => 28,
            _ => 20,
        },
    }
}

// ------------------------------------------------------------------ app paths
// Everything is resolved from the folder that holds OpenStudio.exe, so the exact same binary runs
// from a dev checkout (<repo>\App) and from the installed location
// (%LOCALAPPDATA%\Programs\OpenStudio):
//
//   <app>\OpenStudio.exe        this binary
//   <app>\sana_sprint_server.py SANA-Sprint diffusers worker
//   <app>\runtimes\...          downloaded runtime (ComfyUI portable + embedded Python)
//   <app>\models\...            downloaded models (the only place models live)
//   <app>\data\...              settings, prompt history, conversations, workspaces, logs
//
fn app_dir() -> PathBuf {
    static D: OnceLock<PathBuf> = OnceLock::new();
    D.get_or_init(|| {
        std::env::current_exe()
            .ok()
            .and_then(|p| p.parent().map(|x| x.to_path_buf()))
            .unwrap_or_else(|| PathBuf::from("."))
    })
    .clone()
}
fn runtimes_dir() -> PathBuf {
    app_dir().join("runtimes")
}
fn portable_dir() -> PathBuf {
    runtimes_dir().join("ComfyUI_windows_portable")
}
fn python_exe() -> PathBuf {
    portable_dir().join("python_embeded").join("python.exe")
}
fn models_dir() -> PathBuf {
    app_dir().join("models")
}
fn sana_model_dir() -> PathBuf {
    models_dir().join("sana-sprint-0.6b")
}
fn data_dir() -> PathBuf {
    app_dir().join("data")
}
fn workspaces_dir() -> PathBuf {
    data_dir().join("workspaces")
}
fn output_dir() -> PathBuf {
    data_dir().join("output")
}
fn ui_prefs_path() -> PathBuf {
    data_dir().join("settings.cfg")
}
fn prompt_history_path() -> PathBuf {
    data_dir().join("prompt_history.jsonl")
}
fn conv_dir() -> PathBuf {
    data_dir().join("conversations")
}
fn sana_script_path() -> PathBuf {
    app_dir().join("sana_sprint_server.py")
}
fn comfy_log_path() -> PathBuf {
    data_dir().join("comfy.log")
}
fn sana_log_path() -> PathBuf {
    data_dir().join("sana_sprint.log")
}

const MOBILE_PORT: u16 = 8765;
const DISCOVERY_PORT: u16 = 45678;
const ACCESS_CODE: &str = "385i22722939";
/// LAN link port; `OPENSTUDIO_MOBILE_PORT` only overrides it for dev / self-tests.
fn mobile_port() -> u16 {
    static PORT: OnceLock<u16> = OnceLock::new();
    *PORT.get_or_init(|| std::env::var("OPENSTUDIO_MOBILE_PORT").ok().and_then(|s| s.parse::<u16>().ok()).unwrap_or(MOBILE_PORT))
}

/// true while any generation (desktop UI or phone request) is running
static ACTIVE_GEN: AtomicBool = AtomicBool::new(false);
/// set by the Stop button (desktop job, phone job, or the Model & System card) — long-running
/// orchestration steps poll it and bail out with "stopped"; cleared when the next job begins.
static GEN_CANCEL: AtomicBool = AtomicBool::new(false);

// ------------------------------------------------------------------ live VRAM model (PC + phone)
/// Who loaded / is using the model that occupies the GPU right now.
const VRAM_BY_PC: u8 = 1;
const VRAM_BY_PHONE: u8 = 2;
const VRAM_BY_COMFY: u8 = 3; // already loaded in ComfyUI (previous session / direct use)

/// Which kind of model currently owns the GPU: an image model, or the animation (video) model.
#[derive(Clone, Copy, PartialEq, Eq)]
enum VramOwnerKind {
    Image(ModelKind),
    Animation,
}
impl VramOwnerKind {
    fn label(self) -> &'static str {
        match self {
            VramOwnerKind::Image(m) => m.short(),
            VramOwnerKind::Animation => "Wan Anime NSFW 5B",
        }
    }
    fn key(self) -> &'static str {
        match self {
            VramOwnerKind::Image(m) => m.key(),
            VramOwnerKind::Animation => "wan-anime-nsfw-5b",
        }
    }
}

/// Single source of truth for "which model is loaded in VRAM" and "is it working right now".
/// Every generation (desktop UI, phone request, animation job, self-test) marks itself active for
/// its whole run so the UI can show the real model and lock model switching until it finishes.
#[derive(Clone, Default)]
struct VramNow {
    /// model actually resident in GPU memory (ComfyUI cache, SANA worker or the video model)
    resident: Option<VramOwnerKind>,
    /// who loaded it (VRAM_BY_*)
    origin: u8,
    /// unix millis when it became resident
    since: u64,
    /// a job is running right now with this model: no other model may load meanwhile
    active: Option<VramOwnerKind>,
    active_origin: u8,
    /// unix millis when the running job started
    active_since: u64,
    /// job token of the active job (late results of stopped jobs must not unlock a new one)
    active_token: u64,
    /// while active: the requested model is not resident yet (still loading into the GPU)
    loading: bool,
}
static VRAM_NOW: OnceLock<Mutex<VramNow>> = OnceLock::new();
static VRAM_TOKEN_SEQ: AtomicU64 = AtomicU64::new(1);
fn vram_now() -> &'static Mutex<VramNow> {
    VRAM_NOW.get_or_init(|| Mutex::new(VramNow::default()))
}
fn vram_snapshot() -> VramNow {
    vram_now().lock().map(|v| v.clone()).unwrap_or_default()
}
/// The model + requester of the job running right now (the model lock).
fn vram_active() -> Option<(VramOwnerKind, u8)> {
    let v = vram_snapshot();
    v.active.map(|m| (m, v.active_origin))
}
/// True while any work is running, whether started on the PC or on the phone.
fn gen_busy_any() -> bool {
    ACTIVE_GEN.load(Ordering::SeqCst) || vram_active().is_some()
}
/// A job begins: lock its model for the whole run. Returns the job token for `vram_end`.
fn vram_begin(kind: VramOwnerKind, origin: u8) -> u64 {
    let token = VRAM_TOKEN_SEQ.fetch_add(1, Ordering::SeqCst);
    if let Ok(mut v) = vram_now().lock() {
        v.active = Some(kind);
        v.active_origin = origin;
        v.active_since = now_millis() as u64;
        v.active_token = token;
        v.loading = v.resident != Some(kind);
    }
    token
}
/// The model is actually being loaded / used on the GPU (ComfyUI prompt queued, SANA worker ready).
fn vram_resident(kind: VramOwnerKind, origin: u8) {
    if let Ok(mut v) = vram_now().lock() {
        let changed = v.resident != Some(kind) || v.origin != origin;
        v.resident = Some(kind);
        v.origin = origin;
        if changed || v.since == 0 {
            v.since = now_millis() as u64;
        }
        v.loading = false;
    }
}
/// The job finished (success, error or stop): unlock the model. It stays marked as resident
/// until ComfyUI/SANA frees it or a different model replaces it.
fn vram_end(token: u64) {
    if let Ok(mut v) = vram_now().lock() {
        if v.active_token == token {
            v.active = None;
            v.active_origin = 0;
            v.active_since = 0;
            v.active_token = 0;
            v.loading = false;
        }
    }
}
/// `/free` was sent to ComfyUI: its cached model(s) are no longer in VRAM.
fn vram_comfy_freed() {
    if let Ok(mut v) = vram_now().lock() {
        if !matches!(v.resident, Some(VramOwnerKind::Image(ModelKind::SanaSprint))) {
            v.resident = None;
            v.origin = 0;
            v.since = 0;
        }
    }
}
/// ComfyUI went offline: whatever it had cached is gone (the SANA worker is independent).
fn vram_comfy_down() {
    if let Ok(mut v) = vram_now().lock() {
        if !matches!(v.resident, Some(VramOwnerKind::Image(ModelKind::SanaSprint))) && v.active.is_none() {
            v.resident = None;
            v.origin = 0;
            v.since = 0;
        }
    }
}
fn vram_clear() {
    if let Ok(mut v) = vram_now().lock() {
        *v = VramNow::default();
    }
}
/// Stop the SANA-Sprint worker so the VRAM it holds is released before another model loads.
fn stop_sana_worker() {
    SANA_READY.store(false, Ordering::SeqCst);
    let a = ureq::AgentBuilder::new().timeout(Duration::from_millis(800)).build();
    let _ = a.post(&format!("{SANA_URL}/shutdown")).send_string("{}");
    if let Some(slot) = SANA_SPAWNED_AT.get() {
        if let Ok(mut s) = slot.lock() {
            *s = None;
        }
    }
    // wait (max ~2.5s) until the worker exits and releases the GPU
    let probe = ureq::AgentBuilder::new().timeout(Duration::from_millis(300)).build();
    for _ in 0..24 {
        if probe.get(&format!("{SANA_URL}/health")).call().is_err() {
            break;
        }
        thread::sleep(Duration::from_millis(110));
    }
    if let Ok(mut v) = vram_now().lock() {
        if matches!(v.resident, Some(VramOwnerKind::Image(ModelKind::SanaSprint))) {
            v.resident = None;
            v.origin = 0;
            v.since = 0;
        }
    }
}
/// Before a job with `next` starts: if a different model is sitting idle in VRAM, free it first
/// (SANA worker shut down, ComfyUI's cached model unloaded) so the new one gets the whole GPU.
/// Video jobs need the host RAM too, so switching to/from the animation model frees the RAM cache.
fn vram_prepare_switch(next: VramOwnerKind) {
    let v = vram_snapshot();
    if v.active.is_some() {
        return;
    }
    let Some(prev) = v.resident else { return };
    if prev == next {
        return;
    }
    match prev {
        VramOwnerKind::Image(ModelKind::SanaSprint) => {
            stop_sana_worker();
            // SANA did not use ComfyUI's VRAM cache; nothing more to free here
        }
        _ => {
            // ComfyUI unloads its cached model from VRAM before the new one is requested.
            // free_memory stays false for image?image swaps (fast switching back thanks to the
            // host-RAM copy) and is true when the animation model is involved (needs the RAM).
            let video = matches!(prev, VramOwnerKind::Animation) || matches!(next, VramOwnerKind::Animation);
            let a = ureq::AgentBuilder::new().timeout(Duration::from_millis(1500)).build();
            let _ = a.post(&format!("{COMFY_URL}/free")).send_json(json!({"unload_models": true, "free_memory": video}));
            vram_comfy_freed();
            thread::sleep(Duration::from_millis(if video { 450 } else { 250 }));
        }
    }
}

// ---- ComfyUI log probe: picks up models ComfyUI already holds (previous app session / direct use) ----
#[derive(Default)]
struct ComfyLogProbe {
    primed: bool,
    /// timestamp ("t") of the newest ComfyUI log entry we already saw (restart = it goes backwards)
    last_t: String,
    /// timestamp of the newest model-load line we already accounted for
    seen_load_t: String,
}
static COMFY_LOG_PROBE: OnceLock<Mutex<ComfyLogProbe>> = OnceLock::new();

/// Main model file of `kind` referenced by a ComfyUI log line ("Model storage policy: ? paths=[?]").
fn comfy_log_model_of(msg: &str) -> Option<ModelKind> {
    if !msg.contains("Model storage policy") {
        return None;
    }
    for kind in [ModelKind::ZImage, ModelKind::Illustrious, ModelKind::SanaSprint, ModelKind::NoobAI] {
        for sp in model_specs(kind) {
            if !(sp.rel.starts_with("checkpoints/") || sp.rel.starts_with("diffusion_models/")) {
                continue;
            }
            let fname = sp.rel.rsplit('/').next().unwrap_or("");
            if !fname.is_empty() && msg.contains(fname) {
                return Some(kind);
            }
        }
    }
    None
}

/// Apply a model load seen in ComfyUI's log. `legacy` is the first-contact / restart case where
/// whatever ComfyUI holds becomes the shown owner. In-app jobs (active or already attributed to
/// the PC / phone) are never overwritten.
fn comfy_log_apply_model(kind: ModelKind, legacy: bool) {
    let Ok(mut st) = vram_now().lock() else { return };
    if st.active.is_some() {
        return;
    }
    if st.resident == Some(VramOwnerKind::Image(kind)) && !legacy {
        return; // our own load (already attributed to PC / phone) or same model
    }
    // a SANA worker that is still alive keeps owning its own VRAM note
    if st.resident == Some(VramOwnerKind::Image(ModelKind::SanaSprint)) && sana_health().is_some() {
        return;
    }
    st.resident = Some(VramOwnerKind::Image(kind));
    st.origin = VRAM_BY_COMFY;
    st.since = now_millis() as u64;
}

/// Runs on the background comfy-manager thread (never the UI thread). Keeps the VRAM owner
/// honest even when ComfyUI already had a model loaded before this app started, or when a model
/// is loaded outside OpenStudio. In-app jobs keep their own PC / phone attribution.
fn vram_probe_comfy_log() {
    let a = ureq::AgentBuilder::new().timeout(Duration::from_millis(900)).build();
    let Ok(resp) = a.get(&format!("{COMFY_URL}/internal/logs/raw")).call() else { return };
    let Ok(v) = resp.into_json::<serde_json::Value>() else { return };
    let Some(entries) = v.get("entries").and_then(|e| e.as_array()) else { return };
    let Some(last) = entries.last() else { return };
    let last_t_new = last.get("t").and_then(|x| x.as_str()).unwrap_or("").to_string();
    if last_t_new.is_empty() {
        return;
    }
    // every model-load line in the current log window, in order (ComfyUI keeps the last ~300 lines)
    let mut loads: Vec<(String, ModelKind)> = Vec::new();
    for e in entries {
        let raw = e.get("m").and_then(|x| x.as_str()).unwrap_or("");
        if let Some(k) = comfy_log_model_of(raw) {
            let t = e.get("t").and_then(|x| x.as_str()).unwrap_or("").to_string();
            if !t.is_empty() {
                loads.push((t, k));
            }
        }
    }
    let probe = COMFY_LOG_PROBE.get_or_init(|| Mutex::new(ComfyLogProbe::default()));
    let Ok(mut p) = probe.lock() else { return };
    // ISO timestamps sort chronologically: going backwards means ComfyUI was restarted
    let restarted = p.primed && last_t_new.as_str() < p.last_t.as_str();
    if restarted {
        vram_comfy_down();
        p.primed = false;
        p.seen_load_t.clear();
    }
    if !p.primed {
        // first contact with this ComfyUI process: adopt whatever it already has loaded
        p.primed = true;
        p.last_t = last_t_new;
        if let Some((t, k)) = loads.last() {
            p.seen_load_t = t.clone();
            comfy_log_apply_model(*k, true);
        }
        return;
    }
    p.last_t = last_t_new;
    let mut newest: Option<(String, ModelKind)> = None;
    for (t, k) in &loads {
        if *t > p.seen_load_t {
            newest = Some((t.clone(), *k));
        }
    }
    if let Some((t, k)) = newest {
        p.seen_load_t = t;
        comfy_log_apply_model(k, false);
    }
}

static MOBILE_SERVER_OK: AtomicBool = AtomicBool::new(false);
/// set when the user shuts the servers down: comfy_manager stops (re)spawning ComfyUI
static STOP_SERVERS: AtomicBool = AtomicBool::new(false);
// Cached readiness flags so /api/ping is instant. Never probe closed localhost ports from ping:
// on Windows a refused loopback connect can stall ~2 s, which made the phone's 1.1 s ping time out.
static COMFY_UP_NOW: AtomicBool = AtomicBool::new(false);
static SANA_READY: AtomicBool = AtomicBool::new(false);
/// PID of the ComfyUI child process spawned by this app (0 = none)
static COMFY_PID: AtomicU32 = AtomicU32::new(0);
/// kill the ComfyUI server process tree and let the GPU free its VRAM
fn stop_comfy_server() {
    STOP_SERVERS.store(true, Ordering::SeqCst);
    SANA_READY.store(false, Ordering::SeqCst);
    COMFY_UP_NOW.store(false, Ordering::SeqCst);
    // politely shut down the SANA-Sprint worker so its GPU memory is released immediately
    let _ = ureq::AgentBuilder::new().timeout(Duration::from_millis(700)).build().post(&format!("{SANA_URL}/shutdown")).send_string("{}");
    thread::sleep(Duration::from_millis(200));
    let mut pids: Vec<u32> = Vec::new();
    let own = COMFY_PID.swap(0, Ordering::SeqCst);
    if own > 0 {
        pids.push(own);
    }
    // also find whatever process is listening on ComfyUI's port (covers a server started outside this app)
    if let Ok(out) = Command::new("netstat")
        .args(["-ano", "-p", "TCP"])
        .creation_flags(0x08000000)
        .stdin(Stdio::null())
        .stderr(Stdio::null())
        .output()
    {
        let s = String::from_utf8_lossy(&out.stdout);
        for line in s.lines() {
            let cols: Vec<&str> = line.split_whitespace().collect();
            if cols.len() >= 5 && cols[0].eq_ignore_ascii_case("TCP") && (cols[1].ends_with(":8188") || cols[1].ends_with(":8189")) && cols[3].eq_ignore_ascii_case("LISTENING") {
                if let Ok(pid) = cols[4].parse::<u32>() {
                    if !pids.contains(&pid) {
                        pids.push(pid);
                    }
                }
            }
        }
    }
    for pid in pids {
        let _ = Command::new("taskkill")
            .args(["/PID", &pid.to_string(), "/T", "/F"])
            .creation_flags(0x08000000)
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .status();
    }
    vram_clear();
}
/// mode 1 = stop servers & free GPU only; mode 2 = stop everything, free GPU and power off Windows.
fn power_action(mode: u8) {
    thread::spawn(move || {
        stop_comfy_server();
        thread::sleep(Duration::from_millis(900));
        if mode == 2 {
            let _ = Command::new("shutdown")
                .args(["/s", "/t", "2", "/f"])
                .creation_flags(0x08000000)
                .stdin(Stdio::null())
                .stdout(Stdio::null())
                .stderr(Stdio::null())
                .status();
            thread::sleep(Duration::from_millis(700));
            std::process::exit(0);
        }
    });
}


const ILLUS_NEG: &str = "lowres, bad anatomy, bad proportions, bad hands, deformed, disfigured, malformed limbs, extra limbs, missing limbs, fused fingers, too many fingers, long neck, duplicate, multiple views, text, error, cropped, worst quality, low quality, low score, bad score, average score, signature, watermark, username, logo, blurry, jpeg artifacts, censored, mosaic censoring, bar censor";
// NoobAI-XL 1.1: quality prefix + anatomy/censor negative (keeps anime + cartoon + NSFW free, while
// cleaning the usual SDXL anatomy artifacts and pushing away the censored look).
const NOOB_PREFIX: &str = "masterpiece, best quality, newest, absurdres, highres, ultra-detailed, ";
const NOOB_NEG: &str = "worst quality, old, early, low quality, lowres, bad anatomy, bad proportions, bad hands, mutated hands, deformed, disfigured, malformed limbs, ambiguous form, extra digits, fewer digits, extra limbs, missing limbs, fused fingers, too many fingers, long neck, duplicate, signature, username, logo, watermark, text, error, cropped, jpeg artifacts, overly saturated, blurry, censored, mosaic censoring, bar censor";
const SIZES: [(&str, (u32, u32)); 3] = [("1:1", (1024, 1024)), ("16:9", (1344, 768)), ("9:16", (768, 1344))];


static ANIMS_UNUSED_MARKER: bool = true;
static LIGHT: AtomicBool = AtomicBool::new(false);
static ARABIC: AtomicBool = AtomicBool::new(false);

fn is_ar() -> bool {
    ARABIC.load(Ordering::Relaxed)
}
fn is_light() -> bool {
    LIGHT.load(Ordering::Relaxed)
}
fn tr(en: &'static str, ar: &'static str) -> &'static str {
    if is_ar() { ar } else { en }
}
fn ms(en: &'static str, ar: &'static str) -> String {
    if is_ar() { ar.to_string() } else { en.to_string() }
}
/// Reorder mixed-direction text into visual order (egui lays runs left-to-right and shapes
/// Arabic per run with HarfBuzz, so this gives correct RTL sentences with embedded Latin/numbers).
fn is_ar_letter(c: char) -> bool {
    matches!(c as u32, 0x0600..=0x06FF | 0x0750..=0x077F | 0x08A0..=0x08FF | 0xFB50..=0xFDFF | 0xFE70..=0xFEFF)
}
fn vis_tokens(run: &str, rtl: bool, out: &mut Vec<String>) {
    let mut toks: Vec<String> = Vec::new();
    let mut cur = String::new();
    let edge_punct = |c: char| matches!(c, '.' | ':' | '!' | ',' | ';' | '?' | '%' | '+' | '=' | '-' | '/' | '"' | '\'' | '\u{2026}');
    for ch in run.chars() {
        if ch.is_whitespace() {
            if !cur.is_empty() {
                toks.push(std::mem::take(&mut cur));
            }
        } else if matches!(ch, '(' | ')' | '[' | ']' | '{' | '}' | '«' | '»' | '<' | '>') {
            if !cur.is_empty() {
                toks.push(std::mem::take(&mut cur));
            }
            toks.push(ch.to_string());
        } else {
            cur.push(ch);
        }
    }
    if !cur.is_empty() {
        toks.push(cur);
    }
    let mut final_toks: Vec<String> = Vec::new();
    for t in toks {
        if !rtl || !t.chars().any(is_ar_letter) {
            final_toks.push(t);
            continue;
        }
        // Arabic word with ASCII punctuation glued to its edges: split the punctuation off so it
        // lands on the correct visual side after the RTL reversal below (e.g. "فاي." -> ".", "فاي").
        let chars: Vec<char> = t.chars().collect();
        let mut lead: Vec<char> = Vec::new();
        let mut trail: Vec<char> = Vec::new();
        let mut a = 0usize;
        let mut b = chars.len();
        while a < b && edge_punct(chars[a]) {
            lead.push(chars[a]);
            a += 1;
        }
        while b > a && edge_punct(chars[b - 1]) {
            trail.push(chars[b - 1]);
            b -= 1;
        }
        if a == b {
            final_toks.push(t);
            continue;
        }
        for c in lead {
            final_toks.push(c.to_string());
        }
        final_toks.push(chars[a..b].iter().collect());
        for c in trail.into_iter().rev() {
            final_toks.push(c.to_string());
        }
    }
    if rtl {
        final_toks.reverse();
    }
    out.extend(final_toks);
}
fn vis_is_punct_tok(t: &str) -> bool {
    let mut it = t.chars();
    match (it.next(), it.next()) {
        (Some(c), None) => matches!(c, '.' | ':' | '!' | ',' | ';' | '?' | '%' | '+' | '=' | '"' | '\'' | '\u{2026}'),
        _ => false,
    }
}
/// Turn mixed Arabic/Latin text into a left-to-right sequence of visual word tokens.
/// Each token is a single word (Arabic word, Latin/digit word, punctuation or bracket) that
/// HarfBuzz shapes correctly on its own; RTL runs have their word order reversed so the whole
/// line can be laid out left-to-right. Arabic words are separated with U+2002 EN SPACE, a glyph
/// that exists only in Inter (not in IBM Plex Sans Arabic), so consecutive Arabic words never
/// merge into one RTL face-run (which HarfBuzz would re-reverse); it also gives natural spacing.
fn vis(text: &str, base_rtl: bool) -> String {
    if text.is_empty() || text.is_ascii() || !base_rtl {
        return text.to_string();
    }
    let info = unicode_bidi::BidiInfo::new(text, Some(unicode_bidi::Level::rtl()));
    let mut out_tokens: Vec<String> = Vec::new();
    for para in &info.paragraphs {
        let (_lv, runs) = info.visual_runs(para, para.range.clone());
        for r in runs {
            let raw = &text[r];
            let rtl = raw.chars().any(is_ar_letter);
            vis_tokens(raw, rtl, &mut out_tokens);
        }
    }
    let mut out = String::with_capacity(text.len() + 8);
    let mut prev_punct = false;
    for (i, tok) in out_tokens.iter().enumerate() {
        let punct = vis_is_punct_tok(tok);
        if i > 0 && !punct && !prev_punct {
            let first_ar = tok.chars().next().map(is_ar_letter).unwrap_or(false);
            let prev_ar = out_tokens[i - 1].chars().last().map(is_ar_letter).unwrap_or(false);
            if first_ar && prev_ar {
                // only two adjacent Arabic words need the Inter-only EN SPACE to stay separate
                out.push('\u{2002}');
            } else {
                out.push(' ');
            }
        }
        out.push_str(tok);
        prev_punct = punct;
    }
    out
}
fn T(s: &str) -> String {
    vis(s, is_ar())
}
/// Truncate a raw (logical) string so its visual form fits max_w, adding an ellipsis.
fn trunc_vis_os(ui: &egui::Ui, raw: &str, font: &FontId, col: Color32, max_w: f32) -> String {
    let full = T(raw);
    if ui.fonts_mut(|f| f.layout_no_wrap(full.clone(), font.clone(), col).size().x) <= max_w {
        return full;
    }
    let chars: Vec<char> = raw.chars().collect();
    for n in (1..chars.len()).rev() {
        let cut: String = chars[..n].iter().collect();
        let cand = format!("{}\u{2026}", cut.trim_end());
        let v = T(&cand);
        if ui.fonts_mut(|f| f.layout_no_wrap(v.clone(), font.clone(), col).size().x) <= max_w {
            return v;
        }
    }
    "\u{2026}".to_string()
}
fn load_ui_prefs() -> (bool, bool, u8) {
    let mut light = false;
    let mut arabic = false;
    let mut mode = GEN_NORMAL;
    if let Ok(txt) = std::fs::read_to_string(ui_prefs_path()) {
        for line in txt.lines() {
            if let Some((k, v)) = line.split_once('=') {
                let on = v.trim() == "1" || v.trim() == "true";
                match k.trim() {
                    "light" => light = on,
                    "arabic" => arabic = on,
                    "mode" => mode = v.trim().parse::<u8>().unwrap_or(GEN_NORMAL).min(GEN_HIGH),
                    _ => {}
                }
            }
        }
    }
    (light, arabic, mode)
}
fn save_ui_prefs() {
    let _ = std::fs::write(ui_prefs_path(), format!("light={}\narabic={}\nmode={}\n", if is_light() { 1 } else { 0 }, if is_ar() { 1 } else { 0 }, GEN_MODE.load(Ordering::Relaxed)));
}

// ------------------------------------------------------------------ prompt history + smart suggestions
/// Every prompt ever sent to the model (desktop + phone) is kept here, newest last.
fn load_prompt_history() -> Vec<PromptSample> {
    let mut out: Vec<PromptSample> = Vec::new();
    if let Ok(txt) = std::fs::read_to_string(prompt_history_path()) {
        for line in txt.lines() {
            let line = line.trim();
            if line.is_empty() {
                continue;
            }
            if let Ok(v) = serde_json::from_str::<serde_json::Value>(line) {
                let text = v.get("prompt").and_then(|x| x.as_str()).unwrap_or("").trim().to_string();
                if !text.is_empty() {
                    out.push(PromptSample { text, ts: v.get("ts").and_then(|x| x.as_u64()).unwrap_or(0) });
                }
            }
        }
    }
    out.sort_by_key(|s| s.ts);
    out
}
fn push_prompt_history(prompt: &str) {
    let text = prompt.trim();
    if text.is_empty() {
        return;
    }
    let _ = std::fs::create_dir_all(data_dir());
    let line = json!({"ts": now_millis() as u64, "prompt": text}).to_string();
    if let Ok(mut f) = std::fs::OpenOptions::new().create(true).append(true).open(prompt_history_path()) {
        let _ = writeln!(f, "{line}");
    }
}
/// Merge existing history + library metadata (also covers prompts sent from the phone)
/// + saved conversations into one de-duplicated, timestamp-sorted history file.
fn sync_prompt_history() {
    let mut map: std::collections::HashMap<(String, u64), ()> = std::collections::HashMap::new();
    let mut put = |text: &str, ts: u64| {
        let s = text.trim();
        if !s.is_empty() {
            map.insert((s.to_string(), ts), ());
        }
    };
    for s in load_prompt_history() {
        put(&s.text, s.ts);
    }
    let lib = library_dir();
    if let Ok(rd) = std::fs::read_dir(&lib) {
        for e in rd.flatten() {
            let p = e.path();
            if p.extension().and_then(|x| x.to_str()) != Some("json") {
                continue;
            }
            if let Ok(txt) = std::fs::read_to_string(&p) {
                if let Ok(v) = serde_json::from_str::<serde_json::Value>(&txt) {
                    if let Some(pr) = v.get("prompt").and_then(|x| x.as_str()) {
                        put(pr, v.get("created").and_then(|x| x.as_u64()).unwrap_or(0));
                    }
                }
            }
        }
    }
    let cdir = conv_dir();
    if let Ok(rd) = std::fs::read_dir(&cdir) {
        for e in rd.flatten() {
            let p = e.path();
            if p.extension().and_then(|x| x.to_str()) != Some("json") {
                continue;
            }
            if let Ok(txt) = std::fs::read_to_string(&p) {
                if let Ok(v) = serde_json::from_str::<serde_json::Value>(&txt) {
                    let base = v.get("created").and_then(|x| x.as_u64()).unwrap_or(0);
                    if let Some(arr) = v.get("items").and_then(|x| x.as_array()) {
                        for (i, it) in arr.iter().enumerate() {
                            if it.get("type").and_then(|x| x.as_str()) == Some("asst") {
                                if let Some(pr) = it.get("prompt").and_then(|x| x.as_str()) {
                                    put(pr, base.saturating_add(i as u64));
                                }
                            }
                        }
                    }
                }
            }
        }
    }
    let mut all: Vec<(u64, String)> = map.into_keys().map(|(tm, ts)| (ts, tm)).collect();
    all.sort_by(|a, b| a.0.cmp(&b.0).then(a.1.cmp(&b.1)));
    if all.len() > 800 {
        let start = all.len() - 800;
        all.drain(0..start);
    }
    let mut out = String::new();
    for (ts, tm) in all {
        out.push_str(&json!({"ts": ts, "prompt": tm}).to_string());
        out.push('\n');
    }
    let _ = std::fs::write(prompt_history_path(), out);
}
fn default_suggestions() -> Vec<String> {
    vec![
        ms("Ink wash mountain lake", "بحيرة جبلية بأسلوب الحبر"),
        ms("Anime portrait, cherry blossoms", "بورتريه أنمي وزهور الكرز"),
        ms("Cinematic lighthouse at dusk", "منارة سينمائية عند الغروب"),
    ]
}
/// 3 suggestions generated from the prompt history and specialized to the user's taste.
fn compute_suggestions() -> Vec<String> {
    let hist = load_prompt_history();
    match generate_prompt_suggestions(&hist, is_ar()) {
        Some(v) if v.len() >= 3 => v.into_iter().take(3).collect(),
        _ => default_suggestions(),
    }
}

/// Theme-aware colour constructor: dark values are the originals; in light theme each known
/// dark surface is mapped to a hand-picked light equivalent.
fn rgb(r: u8, g: u8, b: u8) -> Color32 {
    if !is_light() {
        return Color32::from_rgb(r, g, b);
    }
    let m: (u8, u8, u8) = match (r, g, b) {
        (11, 12, 14) => (255, 255, 255),
        (15, 17, 19) => (249, 249, 250),
        (20, 22, 25) => (240, 240, 243),
        (27, 30, 34) => (232, 232, 237),
        (18, 19, 22) => (247, 247, 249),
        (22, 24, 27) => (241, 241, 244),
        (24, 27, 31) => (236, 236, 240),
        (27, 30, 35) => (232, 232, 237),
        (18, 20, 23) => (246, 246, 248),
        (22, 23, 25) => (240, 240, 243),
        (20, 14, 6) => (255, 255, 255),
        (13, 15, 17) => (250, 250, 252),
        (36, 40, 46) => (226, 226, 231),
        (58, 64, 72) => (198, 200, 208),
        (233, 231, 227) => (20, 20, 24),
        (138, 144, 152) => (92, 96, 104),
        (96, 102, 110) => (142, 146, 155),
        (255, 169, 77) => (217, 119, 6),
        (122, 82, 40) => (236, 188, 128),
        (40, 31, 20) => (253, 243, 227),
        (74, 222, 128) => (22, 163, 74),
        (248, 113, 113) => (220, 38, 38),
        (251, 191, 36) => (202, 138, 4),
        (69, 51, 29) => (253, 232, 203),
        (28, 24, 18) => (247, 244, 238),
        (38, 42, 47) => (228, 228, 233),
        (196, 43, 28) => (196, 43, 28),
        (40, 43, 48) => (225, 225, 230),
        (178, 181, 186) => (40, 42, 48),
        (18, 21, 24) => (245, 245, 247),
        (26, 29, 33) => (238, 238, 242),
        (36, 31, 25) => (253, 243, 227),
        (32, 35, 40) => (234, 234, 238),
        (44, 34, 30) => (254, 226, 226),
        (14, 15, 17) => (246, 246, 248),
        (20, 22, 26) => (240, 240, 244),
        (52, 32, 28) => (254, 226, 226),
        (214, 212, 208) => (30, 30, 34),
        (14, 15, 18) => (246, 246, 248),
        (29, 32, 37) => (236, 236, 240),
        (30, 33, 38) => (236, 236, 240),
        (255, 224, 170) => (245, 158, 11),
        (92, 44, 44) => (252, 165, 165),
        (104, 80, 48) => (234, 170, 90),
        (50, 52, 56) => (214, 214, 220),
        (38, 40, 43) => (222, 222, 228),
        (24, 25, 27) => (244, 244, 246),
        (112, 116, 122) => (132, 136, 144),
        (196, 198, 200) => (38, 38, 42),
        (255, 255, 255) => (255, 255, 255),
        (52, 54, 58) => (232, 232, 236),
        (118, 122, 128) => (160, 164, 172),
        (20, 21, 24) => (255, 255, 255),
        (52, 55, 60) => (208, 210, 216),
        (20, 21, 23) => (255, 255, 255),
        (26, 28, 32) => (240, 240, 244),
        (28, 22, 14) => (253, 243, 227),
        (232, 202, 162) => (146, 86, 10),
        _ => {
            let l = (0.299 * r as f32 + 0.587 * g as f32 + 0.114 * b as f32) / 255.0;
            if l < 0.5 {
                let v = (248.0 - l * 130.0).clamp(0.0, 255.0) as u8;
                (v, v, v.saturating_add(2))
            } else {
                let v = (l * 40.0).clamp(0.0, 60.0) as u8;
                (v, v, v.saturating_add(4))
            }
        }
    };
    Color32::from_rgb(m.0, m.1, m.2)
}

fn c_bg() -> Color32 { rgb(11, 12, 14) }
fn c_panel() -> Color32 { rgb(15, 17, 19) }
fn c_card() -> Color32 { rgb(20, 22, 25) }
fn c_card_hi() -> Color32 { rgb(27, 30, 34) }
fn c_input_bg() -> Color32 { rgb(13, 15, 17) }
fn c_border() -> Color32 { rgb(36, 40, 46) }
fn c_border_hi() -> Color32 { rgb(58, 64, 72) }
fn c_text() -> Color32 { rgb(233, 231, 227) }
fn c_muted() -> Color32 { rgb(138, 144, 152) }
fn c_dim() -> Color32 { rgb(96, 102, 110) }
fn c_accent() -> Color32 { rgb(255, 169, 77) }
fn c_accent_soft() -> Color32 { rgb(122, 82, 40) }
fn c_accent_bg() -> Color32 { rgb(40, 31, 20) }
fn c_green() -> Color32 { rgb(74, 222, 128) }
fn c_red() -> Color32 { rgb(248, 113, 113) }
fn c_amber() -> Color32 { rgb(251, 191, 36) }

fn apply_fonts(ctx: &egui::Context) {
    // Inter (Latin UI), IBM Plex Sans Arabic (Arabic UI), JetBrains Mono (meta), Lucide (icons)
    let mut fonts = egui::FontDefinitions::default();
    fonts.font_data.insert("lucide".to_owned(), Arc::new(egui::FontData::from_static(include_bytes!("../assets/icons/lucide.ttf"))));
    fonts.font_data.insert("inter".to_owned(), Arc::new(egui::FontData::from_static(include_bytes!("../assets/fonts/inter400.ttf"))));
    fonts.font_data.insert("inter-medium".to_owned(), Arc::new(egui::FontData::from_static(include_bytes!("../assets/fonts/inter500.ttf"))));
    fonts.font_data.insert("plex-ar".to_owned(), Arc::new(egui::FontData::from_static(include_bytes!("../assets/fonts/plex-ar-400.ttf"))));
    fonts.font_data.insert("plex-ar-medium".to_owned(), Arc::new(egui::FontData::from_static(include_bytes!("../assets/fonts/plex-ar-500.ttf"))));
    fonts.font_data.insert("jbmono".to_owned(), Arc::new(egui::FontData::from_static(include_bytes!("../assets/fonts/jbmono400.ttf"))));
    fonts.font_data.insert("jbmono-medium".to_owned(), Arc::new(egui::FontData::from_static(include_bytes!("../assets/fonts/jbmono500.ttf"))));
    fonts.families.insert(FontFamily::Name(Arc::from(ICON_FAMILY)), vec!["lucide".to_owned()]);
    fonts.families.insert(FontFamily::Name(Arc::from("sans-medium")), vec!["inter-medium".to_owned(), "plex-ar-medium".to_owned(), "inter".to_owned()]);
    fonts.families.insert(FontFamily::Name(Arc::from("mono-medium")), vec!["jbmono-medium".to_owned(), "jbmono".to_owned(), "plex-ar".to_owned()]);
    fonts.families.insert(FontFamily::Name(Arc::from("ar")), vec!["plex-ar".to_owned(), "inter".to_owned()]);
    fonts.families.insert(FontFamily::Name(Arc::from("ar-medium")), vec!["plex-ar-medium".to_owned(), "inter-medium".to_owned()]);
    let prop = fonts.families.entry(FontFamily::Proportional).or_default();
    if is_ar() {
        prop.insert(0, "plex-ar".to_owned());
        prop.insert(1, "inter".to_owned());
    } else {
        prop.insert(0, "inter".to_owned());
        prop.insert(1, "plex-ar".to_owned());
    }
    let mono_f = fonts.families.entry(FontFamily::Monospace).or_default();
    mono_f.insert(0, "jbmono".to_owned());
    mono_f.insert(1, "plex-ar".to_owned());
    ctx.set_fonts(fonts);
}

static ANIMS: AtomicBool = AtomicBool::new(true);

// ------------------------------------------------------------------ lucide icons (ISC) — embedded icon font
const ICON_FAMILY: &str = "icons";
const IC_PANEL_LEFT: &str = "\u{e12a}";
const IC_PLUS: &str = "\u{e13d}";
const IC_FOLDER: &str = "\u{e0d7}";
const IC_FOLDER_OPEN: &str = "\u{e247}";
const IC_SEARCH: &str = "\u{e151}";
const IC_X: &str = "\u{e1b2}";
const IC_SETTINGS: &str = "\u{e154}";
const IC_ARROW_UP: &str = "\u{e04a}";
const IC_CHECK: &str = "\u{e06c}";
const IC_CHEVRON_DOWN: &str = "\u{e06d}";
const IC_CHEVRON_UP: &str = "\u{e070}";
const IC_IMAGE: &str = "\u{e0f6}";
const IC_SPARKLES: &str = "\u{e412}";
const IC_ZAP: &str = "\u{e1b4}";
const IC_TRASH: &str = "\u{e18e}";
const IC_REFRESH: &str = "\u{e145}";
const IC_SQUARE: &str = "\u{e167}";
const IC_MSGSQ: &str = "\u{e117}";
const IC_CPU: &str = "\u{e0a9}";
const IC_MONITOR: &str = "\u{e11d}";
const IC_SMARTPHONE: &str = "\u{e163}";
const IC_MEMORY_STICK: &str = "\u{e445}";
const IC_GAUGE: &str = "\u{e1bf}";
const IC_CLAPPERBOARD: &str = "\u{e29b}";
const IC_PLAY: &str = "\u{e13c}";
const IC_FILM: &str = "\u{e0d0}";
const IC_COMMAND: &str = "\u{e09a}";
const IC_LOADER: &str = "\u{e10a}";
const IC_WAND: &str = "\u{e357}";
const IC_ALERT: &str = "\u{e193}";
const IC_CIRCLE_CHECK: &str = "\u{e226}";
const IC_IMAGES: &str = "\u{e5c4}";
const IC_FOLDER_PLUS: &str = "\u{e0d9}";
const IC_CHEVRON_LEFT: &str = "\u{e06e}";
const IC_CHEVRON_RIGHT: &str = "\u{e06f}";
const IC_COPY: &str = "\u{e09e}";
const IC_ELLIPSIS: &str = "\u{e0b6}";
const IC_BOOKMARK: &str = "\u{e060}";
const IC_BOOKMARK_PLUS: &str = "\u{e23d}";
const IC_PENCIL: &str = "\u{e1f9}";
const IC_LOCK: &str = "\u{e10b}";
const IC_SHARE: &str = "\u{e155}";
const IC_DOWNLOAD: &str = "\u{e0b2}";
const IC_GLOBE: &str = "\u{e0e8}";
const IC_EYE: &str = "\u{e0ba}";

fn ifont(size: f32) -> FontId {
    FontId::new(size, FontFamily::Name(Arc::from(ICON_FAMILY)))
}
fn icon(glyph: &str, size: f32, col: Color32) -> RichText {
    RichText::new(glyph.to_string()).font(ifont(size)).color(col)
}
fn paint_icon(p: &egui::Painter, center: egui::Pos2, glyph: &str, size: f32, col: Color32) {
    p.text(center, Align2::CENTER_CENTER, glyph, ifont(size), col);
}

// ---- model brand icons (vector SVGs rasterized to 64px PNGs in assets/models_icons) ----
const MODEL_ICON_Z: &[u8] = include_bytes!("../assets/models_icons/z-image-turbo-icon.png");
const MODEL_ICON_ILL: &[u8] = include_bytes!("../assets/models_icons/illustrious-xl-icon.png");
const MODEL_ICON_SANA: &[u8] = include_bytes!("../assets/models_icons/sana-sprint-icon.png");
const MODEL_ICON_NOOB: &[u8] = include_bytes!("../assets/models_icons/noobai-xl-icon.png");
fn model_icon_tex(ctx: &egui::Context, m: ModelKind) -> egui::TextureHandle {
    let idx = match m {
        ModelKind::ZImage => 0,
        ModelKind::Illustrious => 1,
        ModelKind::SanaSprint => 2,
        ModelKind::NoobAI => 3,
    };
    let id = egui::Id::new(("model_icon_tex", idx));
    if let Some(t) = ctx.data_mut(|d| d.get_temp::<egui::TextureHandle>(id)) {
        return t;
    }
    let bytes: &[u8] = match idx {
        0 => MODEL_ICON_Z,
        1 => MODEL_ICON_ILL,
        2 => MODEL_ICON_SANA,
        _ => MODEL_ICON_NOOB,
    };
    let img = image::load_from_memory(bytes).expect("model icon");
    let rgba = img.to_rgba8();
    let col = egui::ColorImage::from_rgba_unmultiplied([rgba.width() as usize, rgba.height() as usize], rgba.as_raw());
    let tex = ctx.load_texture(format!("model-icon-{idx}"), col, egui::TextureOptions::LINEAR);
    ctx.data_mut(|d| d.insert_temp(id, tex.clone()));
    tex
}
fn paint_model_icon(ui: &egui::Ui, center: egui::Pos2, m: ModelKind, size: f32) {
    let tex = model_icon_tex(ui.ctx(), m);
    let rect = Rect::from_center_size(center, Vec2::splat(size));
    let img = egui::Image::new(egui::load::SizedTexture::new(tex.id(), rect.size())).corner_radius((size * 0.24).round() as u8);
    img.paint_at(ui, rect);
}

fn anim_bool(ctx: &egui::Context, id: impl std::hash::Hash + Copy + std::fmt::Debug, on: bool, t: f32) -> f32 {
    if ANIMS.load(Ordering::Relaxed) {
        ctx.animate_bool_with_time(egui::Id::new(id), on, t)
    } else if on {
        1.0
    } else {
        0.0
    }
}

// ------------------------------------------------------------------ model
#[derive(Clone, Copy, PartialEq, Eq)]
enum ModelKind {
    ZImage,
    Illustrious,
    SanaSprint,
    NoobAI,
}

impl ModelKind {
    fn key(self) -> &'static str {
        match self {
            ModelKind::ZImage => "z-image-turbo",
            ModelKind::Illustrious => "illustrious-xl-v17",
            ModelKind::SanaSprint => "sana-sprint",
            ModelKind::NoobAI => "noobai-xl-v11",
        }
    }
    fn title(self) -> &'static str {
        match self {
            ModelKind::ZImage => "Z-IMAGE-TURBO",
            ModelKind::Illustrious => "ILLUSTRIOUS XL · V17",
            ModelKind::SanaSprint => "SANA-SPRINT · 0.6B",
            ModelKind::NoobAI => "NOOBAI-XL · V1.1",
        }
    }
    fn blurb(self) -> &'static str {
        match self {
            ModelKind::ZImage => "Alibaba Tongyi · 6B single-stream DiT · 8 steps · fast, painterly, ink, manga, poster art",
            ModelKind::Illustrious => "WAI Illustrious SDXL merge · 28 steps · anime / illustration, danbooru tags, expressive line",
            ModelKind::SanaSprint => "NVIDIA Sana · 0.6B linear DiT · 1-4 steps · ultra-fast 1024px · Gemma-2 text encoder",
            ModelKind::NoobAI => "NoobAI-XL 1.1 · SDXL anime · 30 steps · full Danbooru + e621 tags · top anime / NSFW / cartoon detail & prompt understanding",
        }
    }
    fn badge(self) -> &'static str {
        match self {
            ModelKind::ZImage => "FAST · 8 STEPS",
            ModelKind::Illustrious => "ANIME · DETAIL",
            ModelKind::SanaSprint => "ULTRA FAST · 2 STEPS",
            ModelKind::NoobAI => "ANIME · NSFW+ · TAGS",
        }
    }
    fn short(self) -> &'static str {
        match self {
            ModelKind::ZImage => "Z-Image-Turbo 6B",
            ModelKind::Illustrious => "Illustrious XL v17",
            ModelKind::SanaSprint => "Sana-Sprint 0.6B",
            ModelKind::NoobAI => "NoobAI-XL v1.1",
        }
    }
}

fn chevron(p: &egui::Painter, center: egui::Pos2, col: Color32) {
    let s = 3.4_f32;
    p.line_segment([egui::pos2(center.x - s, center.y - s * 0.45), egui::pos2(center.x, center.y + s * 0.55)], Stroke::new(1.5, col));
    p.line_segment([egui::pos2(center.x, center.y + s * 0.55), egui::pos2(center.x + s, center.y - s * 0.45)], Stroke::new(1.5, col));
}

// ------------------------------------------------------------------ state types
#[derive(Clone)]
struct GenParams {
    prompt: String,
    model: ModelKind,
    width: u32,
    height: u32,
    seed: u64,
    negative: String,
    base_image: Option<String>,
    mask_image: Option<String>,
    denoise: f32,
    loras: Vec<LoraRef>,
    quality: bool,
    user_prompt: String,
    /// who started this job: VRAM_BY_PC (desktop UI / self-test) or VRAM_BY_PHONE (remote app)
    origin: u8,
    /// GEN_FAST / GEN_NORMAL / GEN_HIGH (see the prompt-bar selector)
    mode: u8,
}
impl GenParams {
    fn new(prompt: String, model: ModelKind, width: u32, height: u32, seed: u64) -> Self {
        let user_prompt = prompt.clone();
        GenParams { prompt, model, width, height, seed, negative: String::new(), base_image: None, mask_image: None, denoise: 1.0, loras: Vec::new(), quality: false, user_prompt, origin: VRAM_BY_PC, mode: GEN_NORMAL }
    }
}

struct AsstMsg {
    prompt: String,
    model: ModelKind,
    width: u32,
    height: u32,
    seed: u64,
    state: AsstState,
}

enum AsstState {
    Pending {
        started: Instant,
        /// live progress streamed from ComfyUI (websocket): stage label, progress 0..1, eta seconds, step (value, max)
        live: bool,
        stage: &'static str,
        prog: f32,
        eta: Option<f32>,
        step: (u32, u32),
    },
    Done { tex: egui::TextureHandle, path: String, secs: f32, seed: u64 },
    Failed { err: String },
    Stopped,
}

enum ChatItem {
    User(String),
    Asst(AsstMsg),
}

struct Session {
    id: usize,
    title: String,
    items: Vec<ChatItem>,
    saved: bool,
    saved_file: Option<String>,
    created: u64,
    updated: u64,
}

struct Workspace {
    name: String,
    dir: PathBuf,
    sessions: Vec<usize>,
}

struct Toast {
    text: String,
    born: Instant,
}

enum UiEvent {
    Generated { sid: usize, idx: usize, res: Result<GenOk, String> },
    ComfyStatus { up: bool, starting: bool },
    Progress { sid: usize, idx: usize, stage: &'static str, prog: f32, eta: Option<f32>, step: (u32, u32) },
}

struct GenOk {
    path: String,
    secs: f32,
    seed: u64,
}

#[derive(Clone)]
enum Cmd {
    NewSession,
    NewWorkspace,
    ToggleSidebar,
    SetModel(ModelKind),
    SetSize(usize),
    OpenOutput,
    OpenSettings,
    ClearSession,
    SetTheme(bool),
    SetLang(bool),
    RestartComfy,
}

#[derive(Clone)]
enum Action {
    Submit,
    Stop,
    /// Stop whatever is generating right now — desktop job or phone job (from the Model & System card).
    StopAny,
    SelectModel(ModelKind),
    SizePreset(usize),
    /// Prompt-bar speed / quality preset (GEN_FAST / GEN_NORMAL / GEN_HIGH).
    SelectGenMode(u8),
    // Animation section (Wan 2.2 Anime NSFW 5B clips)
    OpenAnim,
    AnimPickImage { open_view: bool },
    AnimClearImage,
    AnimDownload(usize),
    AnimDownloadAll,
    AnimRemove(usize),
    AnimGenerate,
    AnimPlayClip(String),
    AnimShowClip(String),
    AnimDeleteClip(String),
    AnimOpenFolder,
    // Colisiumos — NSFW character collections
    OpenCol,
    ColOpen(String),
    ColDelete(String),
    ColOpenFolder,
    ColImport,
    ColStop,
    // LoRA popover (download + inject)
    LoraClose,
    LoraSetEnabled(String, bool),
    LoraSetStrength(String, f32),
    LoraRemove(String),
    LoraDownload { url: String, triggers: String, strength: f32 },
    Regenerate(usize, usize), // sid, idx
    OpenFolder(String),
    ClearSession(usize),
    NewSession,
    SelectTab(usize),
    OpenSessionTab(usize),
    CloseTab(usize),
    SelectWorkspace(usize),
    NewWorkspaceDialog,
    CreateWorkspace(String),
    CancelWorkspaceDialog,
    ToggleSidebar,
    OpenPalette,
    ClosePalette,
    RunCmd(Cmd),
    OpenSettings,
    CloseSettings,
    OpenAi,
    ToggleAnimations,
    ToggleAutoscroll,
    SetTheme(bool),
    SetLang(bool),
    Toast(String),
    CloseSession(usize),
    OpenLibrary,
    OpenLibraryFolder,
    SaveSession(usize),
    RenameSession(usize, String),
    CancelRename,
    DeleteSavedSession(usize),
    ShareImage { path: String, prompt: String, w: u32, h: u32 },
    AskPin,
    ToggleNsfw { path: String, on: bool },
    ClosePowerCard,
    StopServers,
    ShutdownPc,
}

// ------------------------------------------------------------------ app
struct StudioApp {
    model: ModelKind,
    size_idx: usize,
    /// prompt-bar speed / quality preset (GEN_FAST / GEN_NORMAL / GEN_HIGH)
    gen_mode: u8,
    /// LoRA manager popover in the prompt bar (download + inject into prompts)
    lora_open: bool,
    lora_anchor: Rect,
    lora_url: String,
    lora_triggers: String,
    lora_strength: String,
    /// Animation section (own view under Library): Wan 2.2 Anime NSFW 5B clip generator.
    anim_open: bool,
    anim_input: Option<String>,
    anim_input_tex: Option<(String, egui::TextureHandle)>,
    anim_dur: u32,
    anim_size_idx: u8,
    /// Colisiumos section: curated NSFW character collections.
    col_open: bool,
    col_char: usize,
    col_count: u32,
    col_tex: HashMap<PathBuf, egui::TextureHandle>,
    input: String,

    workspaces: Vec<Workspace>,
    active_ws: usize,
    sessions: HashMap<usize, Session>,
    next_sid: usize,
    tabs: Vec<usize>,
    active_tab: usize,

    rx: Receiver<UiEvent>,
    tx: Sender<UiEvent>,
    comfy_up: bool,
    comfy_starting: bool,
    comfy_wait_since: Option<Instant>,
    busy: bool,
    focus_composer: bool,
    composer_focus: bool,
    menu: u8, // 0 = none, 1 = model menu, 2 = size menu
    menu_anchor: Rect,

    sidebar_open: bool,
    palette_open: bool,
    palette_query: String,
    palette_sel: usize,
    palette_focus: bool,
    settings_open: bool,
    ws_dialog_open: bool,
    ws_name: String,
    ws_focus: bool,

    animations: bool,
    autoscroll: bool,
    toasts: Vec<Toast>,
    library_open: bool,
    lib_files: Vec<LibItem>,
    lib_tex: HashMap<(PathBuf, u32), egui::TextureHandle>,
    lib_pending: HashMap<(PathBuf, u32), Instant>,
    lib_failed: std::collections::HashSet<(PathBuf, u32)>,
    lib_req_tx: Sender<LibReq>,
    lib_res_rx: Receiver<LibRes>,
    lib_viewer: Option<usize>,
    lib_copied: Option<usize>,
    lib_filter_model: u8, // 0 = all, 1 = Z-Image, 2 = Illustrious, 3 = Sana-Sprint
    lib_sort_old: bool,
    lib_query: String,
    lib_view_list: Vec<usize>,
    lib_delete_confirm: bool,
    share_open: bool,
    share_with_prompt: bool,
    share_path: String,
    share_prompt: String,
    share_w: u32,
    share_h: u32,
    share_copied_at: Option<Instant>,
    share_status: Option<(String, Instant)>,
    nsfw_unlocked: bool,
    pin_open: bool,
    pin_input: String,
    pin_focus: bool,
    pin_error: bool,
    power_open: bool,
    chat_menu: Option<(usize, Rect)>,
    chat_menu_confirm: bool,
    rename_open: bool,
    rename_sid: usize,
    rename_text: String,
    rename_focus: bool,
    suggestions: Vec<String>,
    gpu_open: bool,
    /// on-screen rect of the top-bar VRAM meter pill: the Model & System dropdown anchors under it
    gpu_anchor: Rect,
    mgr_open: bool,
    ai_open: bool,
    started_at: Instant,
    logo_tex: Option<egui::TextureHandle>,
    est_z: f32,
    est_i: f32,
    est_s: f32,
    est_n: f32,
}

impl StudioApp {
    fn new(cc: &eframe::CreationContext<'_>) -> Self {
        let ctx = cc.egui_ctx.clone();
        let _ = MGR_CTX.set(ctx.clone());
        // check GitHub releases a few seconds after launch (never blocks the UI)
        thread::spawn(|| {
            thread::sleep(Duration::from_secs(3));
            spawn_update_check();
        });
        let (ui_light, ui_arabic, ui_mode) = load_ui_prefs();
        LIGHT.store(ui_light, Ordering::Relaxed);
        ARABIC.store(ui_arabic, Ordering::Relaxed);
        GEN_MODE.store(ui_mode, Ordering::Relaxed);
        style(&ctx);
        let (tx, rx) = mpsc::channel::<UiEvent>();
        {
            let tx = tx.clone();
            thread::spawn(move || comfy_manager(tx));
        }
        // LAN server for the OpenStudio Android beta app (Wi-Fi only, passcode protected)
        thread::spawn(mobile_server);
        // library thumbnail / full-res background decoder + one-time migration of older outputs
        let (lreq_tx, lreq_rx) = mpsc::channel::<LibReq>();
        let (lres_tx, lres_rx) = mpsc::channel::<LibRes>();
        thread::spawn(move || lib_loader(lreq_rx, lres_tx));
        // live GPU / VRAM / temperature poller
        thread::spawn(gpu_monitor);
        migrate_old_outputs();
        let mut app = Self {
            model: first_installed_model().unwrap_or(ModelKind::ZImage),
            size_idx: 0,
            gen_mode: ui_mode,
            lora_open: false,
            lora_anchor: Rect::NOTHING,
            lora_url: String::new(),
            lora_triggers: String::new(),
            lora_strength: "0.85".into(),
            anim_open: false,
            anim_input: None,
            anim_input_tex: None,
            anim_dur: 4,
            anim_size_idx: 0,
            col_open: false,
            col_char: 0,
            col_count: 6,
            col_tex: HashMap::new(),
            input: String::new(),
            workspaces: Vec::new(),
            active_ws: 0,
            sessions: HashMap::new(),
            next_sid: 1,
            tabs: Vec::new(),
            active_tab: 0,
            rx,
            tx,
            comfy_up: false,
            comfy_starting: false,
            comfy_wait_since: None,
            busy: false,
            focus_composer: false,
            composer_focus: false,
            menu: 0,
            menu_anchor: Rect::NOTHING,
            sidebar_open: true,
            palette_open: false,
            palette_query: String::new(),
            palette_sel: 0,
            palette_focus: false,
            settings_open: false,
            ws_dialog_open: false,
            ws_name: String::new(),
            ws_focus: false,
            animations: true,
            autoscroll: true,
            toasts: Vec::new(),
            library_open: false,
            lib_files: Vec::new(),
            lib_tex: HashMap::new(),
            lib_pending: HashMap::new(),
            lib_failed: std::collections::HashSet::new(),
            lib_req_tx: lreq_tx,
            lib_res_rx: lres_rx,
            lib_viewer: None,
            lib_copied: None,
            lib_filter_model: 0,
            lib_sort_old: false,
            lib_query: String::new(),
            lib_view_list: Vec::new(),
            lib_delete_confirm: false,
            share_open: false,
            share_with_prompt: false,
            share_path: String::new(),
            share_prompt: String::new(),
            share_w: 0,
            share_h: 0,
            share_copied_at: None,
            share_status: None,
            nsfw_unlocked: false,
            pin_open: false,
            pin_input: String::new(),
            pin_focus: false,
            pin_error: false,
            power_open: false,
            chat_menu: None,
            chat_menu_confirm: false,
            rename_open: false,
            rename_sid: 0,
            rename_text: String::new(),
            rename_focus: false,
            suggestions: Vec::new(),
            gpu_open: false,
            gpu_anchor: Rect::NOTHING,
            mgr_open: std::env::args().any(|a| a == "--open-mgr") || !runtime_present() || installed_count() == 0,
    ai_open: std::env::args().any(|a| a == "--open-ai"),
            started_at: Instant::now(),
            logo_tex: None,
            est_z: 42.0,
            est_i: 95.0,
            est_s: 8.0,
            est_n: 55.0,
        };
        // SVG logo rasterized to PNG -> texture (also used as the window icon)
        if let Ok(img) = image::load_from_memory(include_bytes!("../assets/app_icon_512.png")) {
            let rgba = img.to_rgba8();
            let col = egui::ColorImage::from_rgba_unmultiplied([rgba.width() as usize, rgba.height() as usize], rgba.as_raw());
            app.logo_tex = Some(ctx.load_texture("logo", col, egui::TextureOptions::LINEAR));
        }
        // default workspace on disk
        let dir = workspaces_dir().join("default");
        let _ = std::fs::create_dir_all(&dir);
        app.workspaces.push(Workspace { name: "default".into(), dir, sessions: Vec::new() });
        app.new_session(false);
        load_saved_sessions(&mut app, &ctx);
        sync_prompt_history();
        app.suggestions = compute_suggestions();
        // hidden diagnostics: open specific UI states at launch for screenshots / self-tests
        {
            let args: Vec<String> = std::env::args().collect();
            if args.iter().any(|a| a == "--open-lib") {
                app.library_open = true;
                app.lib_files = scan_library();
            }
            if let Some(p) = args.iter().position(|a| a == "--lib-filter") {
                app.lib_filter_model = args.get(p + 1).and_then(|x| x.parse::<u8>().ok()).unwrap_or(0);
            }
            if args.iter().any(|a| a == "--lib-old") {
                app.lib_sort_old = true;
            }
            if let Some(p) = args.iter().position(|a| a == "--lib-query") {
                app.lib_query = args.get(p + 1).cloned().unwrap_or_default();
            }
            if args.iter().any(|a| a == "--gpu-open") {
                app.gpu_open = true;
            }
            if args.iter().any(|a| a == "--mgr-close") {
                app.mgr_open = false;
            }
            if args.iter().any(|a| a == "--model-menu") {
                app.menu = 1;
                app.menu_anchor = egui::Rect::from_min_size(egui::pos2(560.0, 700.0), Vec2::new(372.0, 40.0));
            }
            if let Some(p) = args.iter().position(|a| a == "--lib-view") {
                let want = args.get(p + 1).and_then(|x| x.parse::<usize>().ok()).unwrap_or(0);
                let n = app.lib_files.len();
                if n > 0 {
                    app.library_open = true;
                    app.lib_viewer = Some(want.min(n - 1));
                }
                if args.iter().any(|a| a == "--lib-delconfirm") {
                    app.lib_delete_confirm = true;
                }
            }
        }
        app
    }

    fn lib_item_locked(&self, idx: usize) -> bool {
        self.lib_files.get(idx).map(|it| it.meta.as_ref().map(|m| m.nsfw).unwrap_or(false)).unwrap_or(false) && !self.nsfw_unlocked
    }

    /// Navigation order for the library viewer: the library as currently filtered + sorted.
    fn lib_nav_order(&self) -> Vec<usize> {
        let valid: Vec<usize> = self.lib_view_list.iter().copied().filter(|&i| i < self.lib_files.len()).collect();
        if valid.is_empty() {
            (0..self.lib_files.len()).collect()
        } else {
            valid
        }
    }

    fn poll_library(&mut self, ctx: &egui::Context) {
        while let Ok(res) = self.lib_res_rx.try_recv() {
            let key = (res.path.clone(), res.max_side);
            self.lib_pending.remove(&key);
            match res.img {
                Some((rgba, w, h)) => {
                    let col = egui::ColorImage::from_rgba_unmultiplied([w, h], &rgba);
                    let tex = ctx.load_texture(format!("lib-{}-{w}x{h}-{}", res.max_side, key.0.display()), col, egui::TextureOptions::LINEAR);
                    self.lib_tex.insert(key, tex);
                }
                None => {
                    self.lib_failed.insert(key);
                }
            }
        }
        if !self.lib_pending.is_empty() {
            ctx.request_repaint_after(Duration::from_millis(140));
        }
    }

    fn toast(&mut self, _msg: impl Into<String>) {
        // snackbars removed by request
    }

    fn new_session(&mut self, focus: bool) {
        self.suggestions = compute_suggestions();
        let sid = self.next_sid;
        self.next_sid += 1;
        let now_ms = now_millis() as u64;
        self.sessions.insert(sid, Session { id: sid, title: "New chat".into(), items: Vec::new(), saved: false, saved_file: None, created: now_ms, updated: now_ms });
        let ws = self.active_ws;
        self.workspaces[ws].sessions.push(sid);
        if self.tabs.len() >= 9 {
            // keep the tab strip bounded: drop the oldest non-active tab
            if let Some(pos) = self.tabs.iter().position(|t| *t != self.tabs[self.active_tab]) {
                self.tabs.remove(pos);
                if pos < self.active_tab {
                    self.active_tab -= 1;
                }
            }
        }
        self.tabs.push(sid);
        self.active_tab = self.tabs.len() - 1;
        if focus {
            self.focus_composer = true;
        }
    }

    fn close_tab(&mut self, pos: usize) {
        if pos >= self.tabs.len() {
            return;
        }
        self.tabs.remove(pos);
        if self.tabs.is_empty() {
            self.active_tab = 0;
        } else if self.active_tab >= self.tabs.len() {
            self.active_tab = self.tabs.len() - 1;
        } else if pos < self.active_tab {
            self.active_tab -= 1;
        }
    }

    fn select_workspace(&mut self, ws: usize) {
        if ws >= self.workspaces.len() {
            return;
        }
        self.active_ws = ws;
        // open a tab for the first session of this workspace (or create one)
        if let Some(first) = self.workspaces[ws].sessions.first().copied() {
            if let Some(pos) = self.tabs.iter().position(|t| *t == first) {
                self.active_tab = pos;
            } else {
                self.tabs.push(first);
                self.active_tab = self.tabs.len() - 1;
            }
        } else {
            self.new_session(true);
        }
    }

    fn create_workspace(&mut self, raw: &str) {
        let mut name: String = raw.trim().chars().filter(|c| c.is_ascii_alphanumeric() || *c == '-' || *c == '_' || *c == ' ').collect();
        name = name.trim().replace(' ', "-").to_lowercase();
        if name.is_empty() {
            name = format!("workspace-{}", self.workspaces.len() + 1);
        }
        if self.workspaces.iter().any(|w| w.name == name) {
            self.toast(if is_ar() { format!("مساحة العمل «{name}» موجودة بالفعل") } else { format!("workspace “{name}” already exists") });
            return;
        }
        let dir = workspaces_dir().join(&name);
        let _ = std::fs::create_dir_all(&dir);
        self.workspaces.push(Workspace { name: name.clone(), dir, sessions: Vec::new() });
        let idx = self.workspaces.len() - 1;
        self.active_ws = idx;
        self.new_session(true);
        self.toast(if is_ar() { format!("تم إنشاء مساحة العمل «{name}»") } else { format!("workspace “{name}” created") });
        let _ = idx;
    }

    fn active_sid(&self) -> Option<usize> {
        self.tabs.get(self.active_tab).copied()
    }

    fn estimate_for(&self, m: ModelKind) -> f32 {
        match m {
            ModelKind::ZImage => self.est_z,
            ModelKind::Illustrious => self.est_i,
            ModelKind::SanaSprint => self.est_s,
            ModelKind::NoobAI => self.est_n,
        }
    }

    fn poll_events(&mut self, ctx: &egui::Context) {
        while let Ok(ev) = self.rx.try_recv() {
            match ev {
                UiEvent::ComfyStatus { up, starting } => {
                    let was_up = self.comfy_up;
                    let was_starting = self.comfy_starting;
                    self.comfy_up = up;
                    self.comfy_starting = starting;
                    if up != was_up || starting != was_starting {
                        let msg = if up {
                            ms("ComfyUI online", "ComfyUI متصل")
                        } else if starting {
                            ms("ComfyUI starting…", "جارٍ تشغيل ComfyUI…")
                        } else {
                            ms("ComfyUI offline", "ComfyUI غير متصل")
                        };
                        log_model_event(msg);
                    }
                    if !up {
                        if self.comfy_wait_since.is_none() {
                            self.comfy_wait_since = Some(Instant::now());
                        }
                    } else {
                        self.comfy_wait_since = None;
                    }
                }
                UiEvent::Progress { sid, idx, stage, prog, eta, step } => {
                    if let Some(sess) = self.sessions.get_mut(&sid) {
                        if let Some(ChatItem::Asst(m)) = sess.items.get_mut(idx) {
                            if let AsstState::Pending { live, stage: st, prog: pr, eta: et, step: sp, .. } = &mut m.state {
                                *live = true;
                                *st = stage;
                                *pr = prog;
                                *et = eta;
                                *sp = step;
                            }
                        }
                    }
                }
                UiEvent::Generated { sid, idx, res } => {
                    self.busy = false;
                    let gen_ok = res.is_ok();
                    let mut toast_msg: Option<String> = None;
                    let mut est_update: Option<(ModelKind, f32)> = None;
                    let mut was_pending = false;
                    let mut log_msg: Option<String> = None;
                    if let Some(sess) = self.sessions.get_mut(&sid) {
                        if let Some(ChatItem::Asst(m)) = sess.items.get_mut(idx) {
                            let mdl = m.model;
                            was_pending = matches!(m.state, AsstState::Pending { .. });
                            if !was_pending {
                                // the user stopped this generation; ignore late result
                            } else {
                            match res {
                                Ok(ok) => match std::fs::read(&ok.path).ok().and_then(|b| image::load_from_memory(&b).ok()) {
                                    Some(img) => {
                                        let rgba = img.to_rgba8();
                                        let (w, h) = (rgba.width() as usize, rgba.height() as usize);
                                        let col = egui::ColorImage::from_rgba_unmultiplied([w, h], rgba.as_raw());
                                        let tex = ctx.load_texture(format!("gen-{sid}-{idx}-{}", ok.seed), col, egui::TextureOptions::LINEAR);
                                        toast_msg = Some(if is_ar() { format!("تم حفظ الصورة  ·  {:.1} ث", ok.secs) } else { format!("image saved  ·  {:.1}s", ok.secs) });
                                        if ok.secs < 900.0 {
                                            est_update = Some((mdl, ok.secs));
                                        }
                                        log_msg = Some(format!("{} · {} {:.1}{}", mdl.short(), tr("image saved in", "تم حفظ الصورة في"), ok.secs, tr("s", "ث")));
                                        m.state = AsstState::Done { tex, path: ok.path, secs: ok.secs, seed: ok.seed };
                                    }
                                    None => {
                                        log_msg = Some(format!("{} · {}", mdl.short(), tr("could not decode the image file", "تعذّر فك ترميز ملف الصورة")));
                                        m.state = AsstState::Failed { err: format!("could not decode image file: {}", ok.path) };
                                    }
                                },
                                Err(e) => {
                                    log_msg = Some(format!("{} · {}: {}", mdl.short(), tr("generation failed", "فشل التوليد"), truncate_chars(&e, 44)));
                                    m.state = AsstState::Failed { err: e };
                                }
                            }
                            }
                        }
                    }
                    if was_pending {
                        ACTIVE_GEN.store(false, Ordering::SeqCst);
                        if let Some(l) = log_msg {
                            log_model_event(l);
                        }
                        if let Some((mdl, secs)) = est_update {
                            // exponential moving average of real generation time -> better ETA next time
                            match mdl {
                                ModelKind::ZImage => self.est_z = self.est_z * 0.4 + secs * 0.6,
                                ModelKind::Illustrious => self.est_i = self.est_i * 0.4 + secs * 0.6,
                                ModelKind::SanaSprint => self.est_s = self.est_s * 0.4 + secs * 0.6,
                                ModelKind::NoobAI => self.est_n = self.est_n * 0.4 + secs * 0.6,
                            }
                        }
                    }
                    if let Some(t) = toast_msg {
                        self.toast(t);
                    }
                    if was_pending {
                        self.write_session(sid);
                    }
                    if gen_ok && self.library_open {
                        self.lib_files = scan_library();
                    }
                }
            }
        }
    }

    /// Stop the desktop generation: interrupt ComfyUI / SANA, unlock the Create button and mark the
    /// pending message as stopped (the worker thread sees GEN_CANCEL and returns "stopped").
    fn stop_pc_generation(&mut self) {
        GEN_CANCEL.store(true, Ordering::SeqCst);
        thread::spawn(|| {
            let _ = ureq::post(&format!("{COMFY_URL}/interrupt")).call();
        });
        // SANA-Sprint has its own worker without an interrupt endpoint: stop it so the job ends
        if matches!(vram_active(), Some((VramOwnerKind::Image(ModelKind::SanaSprint), _))) {
            thread::spawn(stop_sana_worker);
        }
        self.busy = false;
        ACTIVE_GEN.store(false, Ordering::SeqCst);
        if let Some(sid) = self.active_sid() {
            if let Some(sess) = self.sessions.get_mut(&sid) {
                if let Some(ChatItem::Asst(m)) = sess.items.last_mut() {
                    if matches!(m.state, AsstState::Pending { .. }) {
                        m.state = AsstState::Stopped;
                    }
                }
            }
            self.write_session(sid);
        }
        log_model_event(ms("generation stopped", "تم إيقاف التوليد"));
        self.toast(ms("generation stopped", "تم إيقاف التوليد"));
    }

    fn submit(&mut self, ctx: &egui::Context) {
        if !model_present(self.model) {
            self.mgr_open = true;
            self.toast(ms("This model is not downloaded yet — use Runtimes & Models to install it", "هذا النموذج غير منزّل بعد — استخدم البرامج والنماذج لتثبيته"));
            return;
        }
        // one model owns the GPU at a time: never start another model while one is still working
        if let Some((owner, by)) = vram_active() {
            match owner {
                VramOwnerKind::Animation => {
                    self.toast(ms("The animation model is still working — wait for it to finish", "نموذج الأنيميشن ما زال يعمل — انتظر حتى ينتهي"));
                }
                VramOwnerKind::Image(m) => {
                    if by == VRAM_BY_PHONE {
                        self.toast(T(&format!("{} is still generating on your phone — wait for it to finish", m.short())));
                    } else if m != self.model {
                        self.toast(T(&format!("{} is still generating — wait for it to finish before loading another model", m.short())));
                    } else {
                        self.toast(ms("PC is busy generating another image — wait for it to finish", "الحاسوب مشغول بإنشاء صورة أخرى — انتظر حتى تنتهي"));
                    }
                }
            }
            return;
        }
        if !self.comfy_up {
            if !runtime_present() {
                self.mgr_open = true;
                self.toast(ms("Install the runtime first (Runtimes & Models → Install)", "ثبّت البرامج المطلوبة أولًا (البرامج والنماذج ← تثبيت)"));
            } else {
                self.toast(ms("ComfyUI is still loading — the Create button unlocks automatically", "ما زال ComfyUI قيد التحميل — سيُفتح زر الإنشاء تلقائيًا عند الجاهزية"));
            }
            return;
        }
        let prompt = self.input.trim().to_string();
        if prompt.is_empty() || self.busy {
            return;
        }
        if ACTIVE_GEN.compare_exchange(false, true, Ordering::SeqCst, Ordering::SeqCst).is_err() {
            self.toast(ms("PC is busy generating another image — wait for it to finish", "الحاسوب مشغول بإنشاء صورة أخرى — انتظر حتى تنتهي"));
            return;
        }
        if self.tabs.is_empty() {
            self.new_session(false);
        }
        let sid = match self.tabs.get(self.active_tab) {
            Some(s) => *s,
            None => return,
        };
        self.input.clear();
        if let Some(sess) = self.sessions.get_mut(&sid) {
            if sess.items.is_empty() {
                sess.title = truncate_chars(&prompt, 30);
            }
            sess.items.push(ChatItem::User(prompt.clone()));
        }
        push_prompt_history(&prompt);
        self.suggestions = compute_suggestions();
        log_model_event(format!("{} · {}", self.model.short(), tr("generation started", "بدأ التوليد")));
        let (w, h) = SIZES[self.size_idx].1;
        let mut gp = GenParams::new(prompt, self.model, w, h, new_seed());
        gp.mode = self.gen_mode;
        gp.quality = self.gen_mode == GEN_HIGH; // best-of-3 only in the opt-in High quality mode
        if let Some(sess) = self.sessions.get(&sid) {
            if let Some(prev_img) = sess.items.iter().rev().find_map(|it| match it {
                ChatItem::Asst(m) => match &m.state {
                    AsstState::Done { path, .. } => Some(path.clone()),
                    _ => None,
                },
                _ => None,
            }) {
                gp.base_image = Some(prev_img);
            }
        }
        self.start_generation(sid, gp, ctx);
        self.write_session(sid);
    }

    /// Switch the model used for the next generation — refused while another model is still
    /// working on the GPU (PC or phone): a new model may only load after the current one finishes.
    fn set_model_checked(&mut self, m: ModelKind) -> bool {
        if !model_present(m) {
            self.mgr_open = true;
            self.toast(ms("That model is not downloaded yet — download it in Runtimes & Models", "هذا النموذج غير منزّل بعد — نزّله من البرامج والنماذج"));
            return false;
        }
        if let Some((cur, by)) = vram_active() {
            if cur != VramOwnerKind::Image(m) {
                let msg = if is_ar() {
                    format!("{} ما زال يعمل على {} — انتظر حتى ينتهي قبل تحميل نموذج آخر", cur.label(), if by == VRAM_BY_PHONE { "الهاتف" } else { "الحاسوب" })
                } else {
                    format!("{} is still working on the {} — wait for it to finish before loading another model", cur.label(), if by == VRAM_BY_PHONE { "phone" } else { "PC" })
                };
                self.toast(msg);
                return false;
            }
        } else if ACTIVE_GEN.load(Ordering::SeqCst) && m != self.model {
            // a job was just accepted and has not registered its model yet
            self.toast(ms("A model is still working — wait for it to finish before loading another model", "ما زال أحد النماذج يعمل — انتظر حتى ينتهي قبل تحميل نموذج آخر"));
            return false;
        }
        self.model = m;
        true
    }

    fn start_generation(&mut self, sid: usize, p: GenParams, ctx: &egui::Context) {
        self.busy = true;
        let idx = if let Some(sess) = self.sessions.get_mut(&sid) {
            sess.items.push(ChatItem::Asst(AsstMsg {
                prompt: p.prompt.clone(),
                model: p.model,
                width: p.width,
                height: p.height,
                seed: p.seed,
                state: AsstState::Pending { started: Instant::now(), live: false, stage: "starting", prog: 0.0, eta: None, step: (0, 0) },
            }));
            sess.items.len() - 1
        } else {
            self.busy = false;
            return;
        };
        let ws_dir = self.workspaces.iter().find(|w| w.sessions.contains(&sid)).map(|w| w.dir.clone()).unwrap_or_else(|| output_dir());
        let tx = self.tx.clone();
        let ctx2 = ctx.clone();
        let est = self.estimate_for(p.model);
        thread::spawn(move || {
            let prog_tx = tx.clone();
            let ctx3 = ctx2.clone();
            let cb = move |stage: &'static str, prog: f32, eta: Option<f32>, step: (u32, u32)| {
                let _ = prog_tx.send(UiEvent::Progress { sid, idx, stage, prog, eta, step });
                ctx3.request_repaint();
            };
            let res = run_generation(&p, &ws_dir, false, Some(&cb), est);
            let _ = tx.send(UiEvent::Generated { sid, idx, res });
            ctx2.request_repaint();
        });
    }

    fn run_cmd(&mut self, cmd: Cmd, ctx: &egui::Context) {
        match cmd {
            Cmd::NewSession => self.new_session(true),
            Cmd::NewWorkspace => {
                self.ws_dialog_open = true;
                self.ws_name = String::new();
                self.ws_focus = true;
                self.palette_open = false;
            }
            Cmd::ToggleSidebar => self.sidebar_open = !self.sidebar_open,
            Cmd::SetModel(m) => {
                if self.set_model_checked(m) {
                    self.toast(T(&format!("model  ·  {}", m.short())));
                }
            }
            Cmd::SetSize(i) => self.size_idx = i.min(SIZES.len() - 1),
            Cmd::SetTheme(light) => {
                LIGHT.store(light, Ordering::Relaxed);
                style(ctx);
                save_ui_prefs();
                self.toast(if light { ms("Light theme on", "تم تفعيل الوضع الفاتح") } else { ms("Dark theme on", "تم تفعيل الوضع الداكن") });
            }
            Cmd::SetLang(arabic) => {
                ARABIC.store(arabic, Ordering::Relaxed);
                style(ctx);
                save_ui_prefs();
                self.toast(if arabic { "تم تفعيل اللغة العربية".to_string() } else { "Language: English".to_string() });
            }
            Cmd::OpenOutput => {
                if let Some(ws) = self.workspaces.get(self.active_ws) {
                    let _ = Command::new("explorer.exe").arg(&ws.dir).spawn();
                }
            }
            Cmd::OpenSettings => self.settings_open = true,
            Cmd::ClearSession => {
                if let Some(sid) = self.active_sid() {
                    if !self.busy {
                        if let Some(s) = self.sessions.get_mut(&sid) {
                            s.items.clear();
                            s.title = "New chat".into();
                        }
                    }
                }
            }
            Cmd::RestartComfy => {
                thread::spawn(|| {
                    let _ = Command::new("powershell.exe")
                        .args([
                            "-NoProfile",
                            "-Command",
                            "Get-CimInstance Win32_Process -Filter \"Name='python.exe'\" | Where-Object { $_.CommandLine -match 'ComfyUI\\\\main\\.py' } | ForEach-Object { Stop-Process -Id $_.ProcessId -Force }",
                        ])
                        .creation_flags(0x08000000)
                        .stdout(Stdio::null())
                        .stderr(Stdio::null())
                        .status();
                });
                self.toast(ms("restarting comfyui…", "جارٍ إعادة تشغيل ComfyUI…"));
                let _ = ctx;
            }
        }
    }
}

// ------------------------------------------------------------------ style / helpers
fn style(ctx: &egui::Context) {
    apply_fonts(ctx);
    let light = is_light();
    let mut style = egui::Style::default();
    ctx.set_theme(if light { egui::Theme::Light } else { egui::Theme::Dark });
    style.text_styles = [
        (egui::TextStyle::Body, FontId::new(16.0, FontFamily::Proportional)),
        (egui::TextStyle::Button, FontId::new(13.5, FontFamily::Monospace)),
        (egui::TextStyle::Small, FontId::new(12.5, FontFamily::Proportional)),
        (egui::TextStyle::Heading, FontId::new(34.0, FontFamily::Proportional)),
        (egui::TextStyle::Monospace, FontId::new(13.5, FontFamily::Monospace)),
    ]
    .into();
    style.spacing.item_spacing = Vec2::new(9.0, 9.0);
    style.spacing.button_padding = Vec2::new(11.0, 7.0);
    let mut scroll = egui::style::ScrollStyle::floating();
    scroll.bar_width = 6.0;
    scroll.floating_width = 4.0;
    scroll.foreground_color = !light;
    scroll.dormant_handle_opacity = 0.0;
    scroll.dormant_background_opacity = 0.0;
    scroll.active_handle_opacity = 0.9;
    scroll.active_background_opacity = 0.0;
    scroll.interact_handle_opacity = 1.0;
    scroll.interact_background_opacity = 0.0;
    style.spacing.scroll = scroll;

    let mut v = if light { egui::Visuals::light() } else { egui::Visuals::dark() };
    v.panel_fill = c_bg();
    v.window_fill = c_panel();
    v.extreme_bg_color = c_input_bg();
    v.faint_bg_color = c_card();
    v.override_text_color = Some(c_text());
    v.widgets.noninteractive.bg_stroke = Stroke::new(1.0, c_border());
    v.widgets.noninteractive.fg_stroke = Stroke::new(1.0, c_muted());
    v.widgets.inactive.bg_fill = Color32::TRANSPARENT;
    v.widgets.inactive.weak_bg_fill = Color32::TRANSPARENT;
    v.widgets.inactive.bg_stroke = Stroke::new(1.0, c_border());
    v.widgets.hovered.bg_fill = c_card_hi();
    v.widgets.hovered.weak_bg_fill = c_card_hi();
    v.widgets.hovered.bg_stroke = Stroke::new(1.0, c_border_hi());
    v.widgets.active.bg_fill = c_card_hi();
    v.widgets.active.weak_bg_fill = c_card_hi();
    v.widgets.active.bg_stroke = Stroke::new(1.0, c_accent_soft());
    v.selection.bg_fill = rgb(69, 51, 29);
    v.selection.stroke = Stroke::new(1.0, c_accent());
    v.window_stroke = Stroke::new(1.0, c_border());
    v.window_corner_radius = CornerRadius::same(12);
    style.visuals = v;
    ctx.all_styles_mut(move |s| {
        *s = style.clone();
    });
}

fn mono(s: impl Into<String>, size: f32, col: Color32) -> RichText {
    RichText::new(s.into()).font(FontId::new(size, FontFamily::Monospace)).color(col)
}
fn prop(s: impl Into<String>, size: f32, col: Color32) -> RichText {
    RichText::new(s.into()).font(FontId::new(size, FontFamily::Proportional)).color(col)
}
fn lerp_color(a: Color32, b: Color32, k: f32) -> Color32 {
    let k = k.clamp(0.0, 1.0);
    let l = |x: u8, y: u8| (x as f32 + (y as f32 - x as f32) * k) as u8;
    Color32::from_rgb(l(a.r(), b.r()), l(a.g(), b.g()), l(a.b(), b.b()))
}
fn now_millis() -> u128 {
    SystemTime::now().duration_since(UNIX_EPOCH).map(|d| d.as_millis()).unwrap_or(0)
}
fn new_seed() -> u64 {
    let d = SystemTime::now().duration_since(UNIX_EPOCH).unwrap_or_default();
    ((d.as_nanos() as u64).wrapping_mul(6364136223846793005).wrapping_add(1442695040888963407) >> 17) % 9_000_000 + 1000
}
fn truncate_chars(s: &str, n: usize) -> String {
    let chars: Vec<char> = s.chars().collect();
    if chars.len() <= n {
        s.to_string()
    } else {
        let mut out: String = chars[..n.saturating_sub(1)].iter().collect();
        out.push('…');
        out
    }
}
fn file_name(path: &str) -> String {
    PathBuf::from(path).file_name().map(|s| s.to_string_lossy().to_string()).unwrap_or_default()
}
fn ease_out(t: f32) -> f32 {
    let t = t.clamp(0.0, 1.0);
    1.0 - (1.0 - t) * (1.0 - t) * (1.0 - t)
}
/// display size of the image/generation card inside the chat column (keeps aspect ratio, max width 860, max height 480)
fn fit_size(w: f32, h: f32, col_w: f32) -> Vec2 {
    let max_w = (col_w - 16.0).min(880.0);
    let max_h = 460.0;
    let mut s = max_w / w;
    if h * s > max_h {
        s = max_h / h;
    }
    Vec2::new((w * s).round().max(120.0), (h * s).round().max(120.0))
}

fn logo_mark(ui: &mut egui::Ui, size: f32, t: f64) -> egui::Response {
    let (rect, resp) = ui.allocate_exact_size(Vec2::new(size, size), egui::Sense::hover());
    let p = ui.painter();
    p.rect_filled(rect, CornerRadius::same((size * 0.27) as u8), rgb(28, 24, 18));
    p.rect_stroke(rect, CornerRadius::same((size * 0.27) as u8), Stroke::new(1.0, c_accent_soft()), egui::StrokeKind::Inside);
    let blink = if ((t * 1.4) as i64) % 2 == 0 { 1.0 } else { 0.25 };
    let c = rect.center();
    let k = size / 30.0;
    p.text(egui::pos2(c.x - 3.0 * k, c.y - 2.0 * k), Align2::CENTER_CENTER, ">", FontId::new(15.0 * k, FontFamily::Monospace), c_accent().gamma_multiply(blink));
    p.text(egui::pos2(c.x + 6.0 * k, c.y + 1.0 * k), Align2::CENTER_CENTER, "_", FontId::new(13.0 * k, FontFamily::Monospace), c_accent());
    resp
}

/// OpenCode-style flat icon button: lucide glyph, rounded hover bg with animated fade + press feedback.
fn icon_button(ui: &mut egui::Ui, id: impl std::hash::Hash + Copy + std::fmt::Debug, size: f32, active: bool, glyph: &str) -> egui::Response {
    let (rect, resp) = ui.allocate_exact_size(Vec2::new(size, size), egui::Sense::click());
    let resp = resp.on_hover_cursor(egui::CursorIcon::PointingHand);
    let down = resp.is_pointer_button_down_on();
    let hv = anim_bool(ui.ctx(), ui.id().with(id), resp.hovered() || active, 0.12);
    let p = ui.painter();
    if hv > 0.01 {
        let bg = if down { rgb(38, 42, 47) } else { c_card_hi().gamma_multiply(hv) };
        p.rect_filled(rect, CornerRadius::same(7), bg);
    }
    let col = lerp_color(c_muted(), c_text(), hv.max(if active { 0.6 } else { 0.0 }));
    paint_icon(p, rect.center(), glyph, size * 0.62, col);
    resp
}

/// small keyboard-key chip like "Ctrl K"
fn kbd(ui: &mut egui::Ui, label: &str) {
    egui::Frame::default()
        .fill(rgb(22, 24, 27))
        .stroke(Stroke::new(1.0, c_border()))
        .corner_radius(5)
        .inner_margin(Margin::symmetric(5, 1))
        .show(ui, |ui| ui.label(mono(label, 9.5, c_dim())));
}

// ------------------------------------------------------------------ custom window title bar
/// Windows 11 DWM: round the corners of the borderless window and blend the 1px frame with the app.
#[cfg(windows)]
fn apply_rounded_corners() -> bool {
    #[link(name = "user32")]
    unsafe extern "system" {
        fn FindWindowW(lp_class_name: *const u16, lp_window_name: *const u16) -> isize;
    }
    #[link(name = "dwmapi")]
    unsafe extern "system" {
        fn DwmSetWindowAttribute(hwnd: isize, attr: u32, pv: *const core::ffi::c_void, cb: u32) -> i32;
    }
    let title: Vec<u16> = "Open Studio\0".encode_utf16().collect();
    unsafe {
        let hwnd = FindWindowW(std::ptr::null(), title.as_ptr());
        if hwnd == 0 {
            return false;
        }
        // DWMWA_WINDOW_CORNER_PREFERENCE = 33, DWMWCP_ROUND = 2
        let pref: u32 = 2;
        let _ = DwmSetWindowAttribute(hwnd, 33, &pref as *const u32 as *const core::ffi::c_void, 4);
        // DWMWA_BORDER_COLOR = 34, DWMWA_COLOR_NONE (0xFFFFFFFE) removes the system accent outline
        let none: u32 = 0xFFFF_FFFE;
        let _ = DwmSetWindowAttribute(hwnd, 34, &none as *const u32 as *const core::ffi::c_void, 4);
        // DWMWA_USE_IMMERSIVE_DARK_MODE = 20 (keeps the shadow / frame in dark mode)
        let dark: u32 = 1;
        let _ = DwmSetWindowAttribute(hwnd, 20, &dark as *const u32 as *const core::ffi::c_void, 4);
        true
    }
}
#[cfg(not(windows))]
fn apply_rounded_corners() -> bool {
    true
}

/// Invisible resize grips for the borderless window (left/right/bottom edges + corners).
fn window_resize_edges(ctx: &egui::Context) {
    let screen = ctx.content_rect();
    let e = 5.0_f32;
    let (pos, pressed) = ctx.input(|i| (i.pointer.hover_pos(), i.pointer.any_pressed() && i.pointer.primary_down()));
    let Some(pos) = pos else { return };
    let l = pos.x <= screen.left() + e;
    let r = pos.x >= screen.right() - e;
    let t = pos.y <= screen.top() + e;
    let b = pos.y >= screen.bottom() - e;
    // the middle of the top edge belongs to the title bar drag area; corners still resize
    let dir = match (l, r, t, b) {
        (true, _, true, _) => Some((egui::viewport::ResizeDirection::NorthWest, egui::CursorIcon::ResizeNwSe)),
        (_, true, true, _) => Some((egui::viewport::ResizeDirection::NorthEast, egui::CursorIcon::ResizeNeSw)),
        (true, _, _, true) => Some((egui::viewport::ResizeDirection::SouthWest, egui::CursorIcon::ResizeNeSw)),
        (_, true, _, true) => Some((egui::viewport::ResizeDirection::SouthEast, egui::CursorIcon::ResizeNwSe)),
        (true, _, _, _) => Some((egui::viewport::ResizeDirection::West, egui::CursorIcon::ResizeHorizontal)),
        (_, true, _, _) => Some((egui::viewport::ResizeDirection::East, egui::CursorIcon::ResizeHorizontal)),
        (_, _, _, true) => Some((egui::viewport::ResizeDirection::South, egui::CursorIcon::ResizeVertical)),
        _ => None,
    };
    if let Some((d, icon)) = dir {
        ctx.set_cursor_icon(icon);
        if pressed {
            ctx.send_viewport_cmd(egui::ViewportCommand::BeginResize(d));
        }
    }
}

/// Windows-style caption buttons drawn inside the app's own top bar (sidebar toggle / minimize / maximize-restore / close).
fn draw_window_buttons(ui: &mut egui::Ui, bar: Rect, sidebar_open: bool, actions: &mut Vec<Action>) {
    let ctx = ui.ctx().clone();
    let maximized = ctx.input(|i| i.viewport().maximized.unwrap_or(false));
    let bw = 46.0_f32;
    let accent = c_accent();
    for i in 0..4usize {
        let rect = Rect::from_min_size(egui::pos2(bar.right() - (4 - i) as f32 * bw, bar.top()), Vec2::new(bw, bar.height()));
        let resp = ui.interact(rect, ui.id().with(("wbtn", i)), egui::Sense::click());
        let resp = resp.on_hover_cursor(egui::CursorIcon::PointingHand);
        let hovered = resp.hovered() || resp.is_pointer_button_down_on();
        let p = ui.painter();
        if hovered {
            let bg = if i == 3 { rgb(196, 43, 28) } else { rgb(40, 43, 48) };
            p.rect_filled(rect, CornerRadius::same(0), bg);
        }
        if i == 0 {
            if resp.clicked() {
                actions.push(Action::ToggleSidebar);
            }
            let col = if hovered { c_text() } else if sidebar_open { accent } else { rgb(178, 181, 186) };
            paint_icon(p, rect.center(), IC_PANEL_LEFT, 15.5, col);
            continue;
        }
        let i2 = i - 1; // 0 = minimize, 1 = maximize, 2 = close
        let col = if hovered { Color32::WHITE } else { rgb(178, 181, 186) };
        let c = rect.center();
        match i2 {
            0 => {
                p.line_segment([egui::pos2(c.x - 5.5, c.y), egui::pos2(c.x + 5.5, c.y)], Stroke::new(1.2, col));
            }
            1 => {
                if maximized {
                    // restore: two overlapping windows
                    let back = Rect::from_min_size(egui::pos2(c.x - 3.5, c.y - 5.5), Vec2::new(8.0, 8.0));
                    p.rect_stroke(back, CornerRadius::same(1), Stroke::new(1.2, col), egui::StrokeKind::Inside);
                    let front = Rect::from_min_size(egui::pos2(c.x - 5.5, c.y - 3.0), Vec2::new(8.0, 8.0));
                    p.rect_filled(front, CornerRadius::same(1), c_panel());
                    p.rect_stroke(front, CornerRadius::same(1), Stroke::new(1.2, col), egui::StrokeKind::Inside);
                } else {
                    let r = Rect::from_center_size(c, Vec2::new(11.0, 11.0));
                    p.rect_stroke(r, CornerRadius::same(1), Stroke::new(1.2, col), egui::StrokeKind::Inside);
                }
            }
            _ => {
                paint_icon(p, c, IC_X, 14.0, col);
            }
        }
        if resp.clicked() {
            match i2 {
                0 => ctx.send_viewport_cmd(egui::ViewportCommand::Minimized(true)),
                1 => ctx.send_viewport_cmd(egui::ViewportCommand::Maximized(!maximized)),
                _ => ctx.send_viewport_cmd(egui::ViewportCommand::Close),
            }
        }
    }
}

// ------------------------------------------------------------------ top bar (also acts as the window title bar)
fn top_ws_chip(ui: &mut egui::Ui, ws_name: &str) {
    egui::Frame::default()
        .fill(rgb(20, 22, 25))
        .stroke(Stroke::new(1.0, c_border()))
        .corner_radius(7)
        .inner_margin(Margin::symmetric(8, 4))
        .show(ui, |ui| {
            if is_ar() {
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    ui.spacing_mut().item_spacing.x = 5.0;
                    ui.label(icon(IC_CHEVRON_DOWN, 10.0, c_dim()));
                    ui.label(mono(ws_name, 11.5, c_text()));
                    ui.label(icon(IC_FOLDER, 12.0, c_accent()));
                });
            } else {
                ui.horizontal(|ui| {
                    ui.spacing_mut().item_spacing.x = 5.0;
                    ui.label(icon(IC_FOLDER, 12.0, c_accent()));
                    ui.label(mono(ws_name, 11.5, c_text()));
                    ui.label(icon(IC_CHEVRON_DOWN, 10.0, c_dim()));
                });
            }
        });
}

fn top_status_chip(ui: &mut egui::Ui, t: f64, comfy_up: bool, comfy_starting: bool) {
    let (label, col) = if comfy_up {
        (tr("online", "متصل"), c_green())
    } else if comfy_starting {
        (tr("starting", "جارٍ التشغيل"), c_amber())
    } else {
        (tr("offline", "غير متصل"), c_red())
    };
    egui::Frame::default()
        .fill(rgb(18, 21, 24))
        .stroke(Stroke::new(1.0, c_border()))
        .corner_radius(12)
        .inner_margin(Margin::symmetric(10, 4))
        .show(ui, |ui| {
            let rtl = is_ar();
            ui.with_layout(if rtl { Layout::right_to_left(Align::Center) } else { Layout::left_to_right(Align::Center) }, |ui| {
                ui.spacing_mut().item_spacing.x = 6.0;
                let (r, _) = ui.allocate_exact_size(Vec2::new(7.0, 7.0), egui::Sense::hover());
                let pulse = if comfy_up { 0.72 + 0.28 * ((t * 2.2).sin() as f32) } else { 1.0 };
                ui.painter().circle_filled(r.center(), 3.2, col.gamma_multiply(pulse));
                ui.label(mono(T(label), 10.5, col));
            });
        });
}

fn top_session_title(app: &StudioApp) -> String {
    if app.library_open {
        return T(tr("Library", "المكتبة"));
    }
    let raw = app.active_sid().and_then(|s| app.sessions.get(&s)).map(|s| s.title.clone()).unwrap_or_else(|| "—".into());
    if raw == "New chat" || raw == "New session" {
        T(tr("New chat", "محادثة جديدة"))
    } else {
        T(&raw)
    }
}

fn draw_top_bar(app: &mut StudioApp, ui: &mut egui::Ui, actions: &mut Vec<Action>) {
    let t = ui.ctx().input(|i| i.time);
    let bar = ui.max_rect();
    let drag = ui.interact(bar, ui.id().with("titlebar_drag"), egui::Sense::click_and_drag());
    if drag.drag_started() {
        ui.ctx().send_viewport_cmd(egui::ViewportCommand::StartDrag);
    }
    if drag.double_clicked() {
        let mx = ui.ctx().input(|i| i.viewport().maximized.unwrap_or(false));
        ui.ctx().send_viewport_cmd(egui::ViewportCommand::Maximized(!mx));
    }
    let rtl = is_ar();
    let caps_w = 4.0 * 46.0; // sidebar toggle + minimize + maximize + close stay on the physical right
    let p = ui.painter().clone();
    let cy = bar.center().y;

    // ---- compact VRAM meter pill at the reading-end side — click → Model & System dropdown below ----
    let gs = gpu_stats().lock().map(|g| g.clone()).unwrap_or_default();
    let meter_w = 116.0_f32;
    let pill_x = if rtl { bar.left() + 10.0 } else { bar.right() - caps_w - 10.0 - meter_w };
    let pill = Rect::from_min_size(egui::pos2(pill_x, cy - 13.0), Vec2::new(meter_w, 26.0));
    app.gpu_anchor = pill;
    // live VRAM owner: dot = dim (nothing loaded) · green (model idle in VRAM) · amber pulse (working)
    let vnow = vram_snapshot();
    let (mtip, mdot_col, mdot_pulse) = if let Some(am) = vnow.active {
        let by = vnow.active_origin;
        let who = if by == VRAM_BY_PHONE { tr("from phone", "من الهاتف") } else { tr("from PC", "من الحاسوب") };
        let head = if vnow.resident == Some(am) { tr("Generating now", "جارٍ التوليد الآن") } else { tr("Loading into VRAM", "جارٍ التحميل إلى الذاكرة") };
        (format!("{head}: {} · {who} · {}", am.label(), tr("click for details", "اضغط للتفاصيل")), c_accent(), 0.55 + 0.45 * ((t * 4.0).sin() as f32).abs())
    } else if let Some(rm) = vnow.resident {
        let who = match vnow.origin {
            VRAM_BY_PHONE => tr("loaded from phone", "محمّل من الهاتف"),
            VRAM_BY_COMFY => tr("already loaded in ComfyUI", "محمّل مسبقًا في ComfyUI"),
            _ => tr("loaded from PC", "محمّل من الحاسوب"),
        };
        (format!("{}: {} · {who} · {}", tr("In VRAM", "في ذاكرة كارت الشاشة"), rm.label(), tr("idle", "خامل")), c_green(), 1.0)
    } else {
        (format!("{} — {}", tr("No model loaded in VRAM", "لا يوجد نموذج محمّل في ذاكرة كارت الشاشة"), tr("click to inspect", "اضغط للاستعراض")), rgb(84, 90, 98), 1.0)
    };
    let presp = ui
        .interact(pill, ui.id().with("gpu_meter"), egui::Sense::click())
        .on_hover_cursor(egui::CursorIcon::PointingHand)
        .on_hover_text(T(&mtip));
    let phv = anim_bool(ui.ctx(), "gpu_meter_hv", presp.hovered() || app.gpu_open, 0.12);
    p.rect_filled(pill, CornerRadius::same(10), lerp_color(rgb(18, 20, 23), c_card_hi(), phv));
    let mstroke = if app.gpu_open { c_accent_soft() } else { lerp_color(c_border(), c_border_hi(), phv) };
    p.rect_stroke(pill, CornerRadius::same(10), Stroke::new(1.0, mstroke), egui::StrokeKind::Inside);
    p.circle_filled(egui::pos2(if rtl { pill.right() - 10.0 } else { pill.left() + 10.0 }, cy), 3.0, mdot_col.gamma_multiply(mdot_pulse));
    let barrect = Rect::from_min_size(egui::pos2(if rtl { pill.left() + 8.0 } else { pill.left() + 18.0 }, cy - 3.5), Vec2::new(meter_w - 26.0, 7.0));
    p.rect_filled(barrect, CornerRadius::same(4), rgb(38, 40, 45));
    if gs.ok {
        let tot_gb = gs.total_mb as f32 / 1024.0;
        let used_gb = gs.used_mb as f32 / 1024.0;
        let frac = (used_gb / tot_gb.max(0.1)).clamp(0.02, 1.0);
        let fill = if rtl {
            Rect::from_min_max(egui::pos2(barrect.right() - barrect.width() * frac, barrect.top()), barrect.max)
        } else {
            Rect::from_min_max(barrect.min, egui::pos2(barrect.left() + barrect.width() * frac, barrect.bottom()))
        };
        p.rect_filled(fill, CornerRadius::same(4), rgb(232, 179, 60));
    }
    if presp.clicked() {
        app.gpu_open = !app.gpu_open;
        if app.gpu_open {
            app.mgr_open = false;
        }
    }
    // keep the live meter fresh
    ui.ctx().request_repaint_after(Duration::from_millis(if vnow.active.is_some() { 120 } else { 1400 }));

    // ---- Runtimes & Models button (icon-only, sits next to the VRAM meter; dot = setup needed / update)
    let mgr_w = 28.0_f32;
    let mgr_x = if rtl { pill.right() + 6.0 } else { pill.left() - 6.0 - mgr_w };
    let mgr_btn = Rect::from_min_size(egui::pos2(mgr_x, cy - 13.0), Vec2::new(mgr_w, 26.0));
    let setup_needed = !runtime_present() || installed_count() < 3;
    let mresp = ui
        .interact(mgr_btn, ui.id().with("mgr_btn"), egui::Sense::click())
        .on_hover_cursor(egui::CursorIcon::PointingHand)
        .on_hover_text(T(tr("Runtimes & Models - download / remove models & runtime, updates", "البرامج والنماذج - تنزيل أو حذف النماذج والبرامج والتحديثات")));
    let mhv = anim_bool(ui.ctx(), "mgr_btn_hv", mresp.hovered() || app.mgr_open, 0.12);
    p.rect_filled(mgr_btn, CornerRadius::same(10), lerp_color(rgb(18, 20, 23), c_card_hi(), mhv));
    p.rect_stroke(mgr_btn, CornerRadius::same(10), Stroke::new(1.0, if app.mgr_open { c_accent_soft() } else { lerp_color(c_border(), c_border_hi(), mhv) }), egui::StrokeKind::Inside);
    paint_icon(&p, mgr_btn.center(), IC_DOWNLOAD, 14.0, lerp_color(c_muted(), c_text(), mhv));
    if setup_needed {
        p.circle_filled(egui::pos2(mgr_btn.right() - 6.0, mgr_btn.top() + 6.0), 3.2, c_accent());
    } else if mgr().lock().map(|s| s.latest.is_some()).unwrap_or(false) {
        p.circle_filled(egui::pos2(mgr_btn.right() - 6.0, mgr_btn.top() + 6.0), 3.2, c_green());
    }
    if mresp.clicked() {
        app.mgr_open = !app.mgr_open;
        if app.mgr_open {
            app.gpu_open = false;
        }
    }

    // ---- "save conversation" pill (only while the active conversation is not saved yet) ----
    let active_sid = if app.library_open { None } else { app.active_sid() };
    let unsaved_sid = active_sid.filter(|sid| app.sessions.get(sid).map(|s| !s.saved).unwrap_or(false));
    let mut save_rect: Option<Rect> = None;
    if let Some(sid) = unsaved_sid {
        let save_lbl = T(tr("Save", "حفظ"));
        let sz = pill_size(ui, Some(IC_BOOKMARK_PLUS), &save_lbl, 26.0);
        let sx = if rtl { mgr_btn.right() + 8.0 } else { mgr_btn.left() - 8.0 - sz.x };
        let sr = Rect::from_min_size(egui::pos2(sx, cy - 13.0), sz);
        if pill_button(ui, sr, "top_save_chat", Some(IC_BOOKMARK_PLUS), &save_lbl, false).clicked() {
            actions.push(Action::SaveSession(sid));
        }
        save_rect = Some(sr);
    }
    // tabs must stay between the reading-end controls and the reading-start controls
    let tabs_limit = if rtl {
        save_rect.map(|r| r.right()).unwrap_or(mgr_btn.right()) + 10.0
    } else {
        save_rect.map(|r| r.left()).unwrap_or(mgr_btn.left()) - 10.0
    };

    // ---- reading-start cursor: title → online capsule → vertical divider → conversation tabs → "+" ----
    let mut cur_x = if rtl { bar.right() - caps_w - 12.0 } else { bar.left() + 12.0 };

    // (session title label removed from the top bar)

    // online / offline capsule
    let (label, col) = if app.comfy_up {
        (tr("online", "متصل"), c_green())
    } else if app.comfy_starting {
        (tr("starting", "جارٍ التشغيل"), c_amber())
    } else {
        (tr("offline", "غير متصل"), c_red())
    };
    let sfont = FontId::new(10.5, FontFamily::Monospace);
    let slabel = T(label);
    let stw = ui.fonts_mut(|f| f.layout_no_wrap(slabel.clone(), sfont.clone(), col).size().x);
    let sw = 10.0 + 7.0 + 6.0 + stw + 10.0;
    let srect = if rtl {
        Rect::from_min_size(egui::pos2(cur_x - sw, cy - 12.0), Vec2::new(sw, 24.0))
    } else {
        Rect::from_min_size(egui::pos2(cur_x, cy - 12.0), Vec2::new(sw, 24.0))
    };
    let oresp = ui
        .interact(srect, ui.id().with("online_pill"), egui::Sense::click())
        .on_hover_cursor(egui::CursorIcon::PointingHand)
        .on_hover_text(T(tr("Power · shut down servers & PC", "الطاقة · إيقاف الخوادم والحاسوب")));
    let ohv = anim_bool(ui.ctx(), "online_pill_hv", oresp.hovered() || app.power_open, 0.12);
    p.rect_filled(srect, CornerRadius::same(12), lerp_color(rgb(18, 21, 24), rgb(30, 33, 38), ohv));
    p.rect_stroke(srect, CornerRadius::same(12), Stroke::new(1.0, if app.power_open { c_accent_soft() } else { lerp_color(c_border(), c_border_hi(), ohv) }), egui::StrokeKind::Inside);
    let pulse = if app.comfy_up { 0.72 + 0.28 * ((t * 2.2).sin() as f32) } else { 1.0 };
    if rtl {
        p.circle_filled(egui::pos2(srect.right() - 12.5, cy), 3.2, col.gamma_multiply(pulse));
        p.text(egui::pos2(srect.right() - 22.0, cy), Align2::RIGHT_CENTER, slabel, sfont.clone(), col);
    } else {
        p.circle_filled(egui::pos2(srect.left() + 12.5, cy), 3.2, col.gamma_multiply(pulse));
        p.text(egui::pos2(srect.left() + 22.0, cy), Align2::LEFT_CENTER, slabel, sfont.clone(), col);
    }
    if oresp.clicked() {
        app.power_open = !app.power_open;
    }
    cur_x += if rtl { -(sw + 10.0) } else { sw + 10.0 };

    // vertical line |
    let dx = cur_x;
    p.line_segment([egui::pos2(dx, cy - 10.0), egui::pos2(dx, cy + 10.0)], Stroke::new(1.0, c_border_hi()));
    cur_x += if rtl { -10.0 } else { 10.0 };

    // ---- conversation tabs ----
    let tab_h = 28.0_f32;
    let tab_gap = 5.0_f32;
    let hover_pos = ui.ctx().pointer_hover_pos();
    let mut close_req: Option<usize> = None;
    let mut i = 0usize;
    while i < app.tabs.len() {
        let avail_now = if rtl { cur_x - tabs_limit } else { tabs_limit - cur_x };
        if avail_now < 80.0 {
            break;
        }
        let sid = app.tabs[i];
        let raw_title = app.sessions.get(&sid).map(|s| s.title.clone()).unwrap_or_else(|| "…".into());
        let title = if raw_title == "New session" || raw_title == "New chat" { T(tr("New chat", "محادثة جديدة")) } else { T(&raw_title) };
        let tfont = FontId::new(11.5, FontFamily::Monospace);
        let full_tw = ui.fonts_mut(|f| f.layout_no_wrap(title.clone(), tfont.clone(), c_text()).size().x);
        let tab_w = (full_tw + 54.0).clamp(88.0, 174.0).min(avail_now);
        let rect = if rtl {
            Rect::from_min_size(egui::pos2(cur_x - tab_w, cy - tab_h * 0.5), Vec2::new(tab_w, tab_h))
        } else {
            Rect::from_min_size(egui::pos2(cur_x, cy - tab_h * 0.5), Vec2::new(tab_w, tab_h))
        };
        let active = i == app.active_tab && !app.library_open;
        let tab_resp = ui.interact(rect, ui.id().with(("top_tab", sid)), egui::Sense::click()).on_hover_cursor(egui::CursorIcon::PointingHand);
        let hv = anim_bool(ui.ctx(), ("top_tabh", sid), tab_resp.hovered(), 0.12);
        let act = anim_bool(ui.ctx(), ("top_taba", sid), active, 0.16);
        let bg = if act > 0.01 {
            lerp_color(rgb(20, 22, 26).gamma_multiply(hv), rgb(27, 30, 35), act)
        } else {
            rgb(20, 22, 26).gamma_multiply(hv)
        };
        if bg.a() > 0 || act > 0.01 {
            p.rect_filled(rect, CornerRadius::same(9), bg);
        }
        if act > 0.01 {
            p.rect_stroke(rect, CornerRadius::same(9), Stroke::new(1.0, lerp_color(c_border(), c_border_hi(), act)), egui::StrokeKind::Inside);
        }
        let ic_col = lerp_color(lerp_color(c_dim(), c_muted(), hv * 0.6), c_accent(), act);
        let label_col = lerp_color(lerp_color(c_muted(), c_text(), 0.25 + 0.75 * hv), c_text(), act);
        let max_chars = ((tab_w - 52.0) / 6.7).max(4.0) as usize;
        let shown = truncate_chars(&title, max_chars);
        let text_clip = Rect::from_min_max(egui::pos2(rect.left() + 24.0, rect.top()), egui::pos2(rect.right() - 24.0, rect.bottom()));
        let tp2 = p.with_clip_rect(text_clip);
        if rtl {
            paint_icon(&p, egui::pos2(rect.right() - 13.0, cy), IC_MSGSQ, 12.0, ic_col);
            tp2.text(egui::pos2(rect.right() - 25.0, cy), Align2::RIGHT_CENTER, shown, tfont.clone(), label_col);
        } else {
            paint_icon(&p, egui::pos2(rect.left() + 13.0, cy), IC_MSGSQ, 12.0, ic_col);
            tp2.text(egui::pos2(rect.left() + 25.0, cy), Align2::LEFT_CENTER, shown, tfont.clone(), label_col);
        }
        let xc = egui::pos2(if rtl { rect.left() + 13.0 } else { rect.right() - 13.0 }, cy);
        let x_hover = tab_resp.hovered() && hover_pos.map(|pp| if rtl { pp.x < rect.left() + 26.0 } else { pp.x > rect.right() - 26.0 }).unwrap_or(false);
        if x_hover {
            p.rect_filled(Rect::from_center_size(xc, Vec2::new(17.0, 17.0)), CornerRadius::same(5), rgb(52, 32, 28));
            paint_icon(&p, xc, IC_X, 11.0, c_red());
        } else if act > 0.2 || tab_resp.hovered() {
            paint_icon(&p, xc, IC_X, 10.5, lerp_color(c_dim(), c_muted(), act.max(hv)));
        }
        if tab_resp.clicked() {
            let on_x = tab_resp.interact_pointer_pos().map(|pp| if rtl { pp.x < rect.left() + 26.0 } else { pp.x > rect.right() - 26.0 }).unwrap_or(false);
            if on_x {
                close_req = Some(i);
            } else {
                actions.push(Action::SelectTab(i));
            }
        }
        if rtl {
            cur_x -= tab_w + tab_gap;
        } else {
            cur_x += tab_w + tab_gap;
        }
        i += 1;
    }
    if let Some(i) = close_req {
        actions.push(Action::CloseTab(i));
    }
    // "+" new conversation tab
    let plus_avail = if rtl { cur_x - tabs_limit } else { tabs_limit - cur_x };
    if plus_avail >= 28.0 {
        let prect = if rtl {
            Rect::from_min_size(egui::pos2(cur_x - 28.0, cy - 14.0), Vec2::new(28.0, 28.0))
        } else {
            Rect::from_min_size(egui::pos2(cur_x, cy - 14.0), Vec2::new(28.0, 28.0))
        };
        let pr = ui.interact(prect, ui.id().with("top_newtab"), egui::Sense::click()).on_hover_cursor(egui::CursorIcon::PointingHand);
        let phv2 = anim_bool(ui.ctx(), "top_newtab_hv", pr.hovered(), 0.12);
        if phv2 > 0.01 {
            p.rect_filled(prect, CornerRadius::same(8), c_card_hi().gamma_multiply(phv2));
        }
        paint_icon(&p, prect.center(), IC_PLUS, 13.5, lerp_color(c_muted(), c_text(), phv2));
        if pr.clicked() {
            actions.push(Action::NewSession);
        }
    }

    ui.painter().line_segment([bar.left_bottom(), bar.right_bottom()], Stroke::new(1.0, c_border()));
    draw_window_buttons(ui, bar, app.sidebar_open, actions);
}

// ------------------------------------------------------------------ sidebar
fn section_label(ui: &mut egui::Ui, text: &str, trailing: Option<&mut egui::Ui>) {
    let _ = trailing;
    ui.label(mono(T(text), 10.5, c_dim()));
}

fn draw_sidebar(app: &mut StudioApp, ui: &mut egui::Ui, actions: &mut Vec<Action>, w: f32) {
    let rtl = is_ar();
    // header: wordmark only
    ui.add_space(10.0);
    if rtl {
        let row_w = ui.available_width();
        ui.allocate_ui_with_layout(Vec2::new(row_w, 30.0), Layout::right_to_left(Align::Center), |ui| {
            ui.add_space(12.0);
            ui.label(RichText::new("open studio").font(FontId::new(16.5, FontFamily::Monospace)).color(c_text()));
            ui.with_layout(Layout::left_to_right(Align::Center), |ui| {
                ui.add_space(10.0);
                egui::Frame::default()
                    .fill(rgb(20, 22, 25))
                    .stroke(Stroke::new(1.0, c_border()))
                    .corner_radius(6)
                    .inner_margin(Margin::symmetric(6, 2))
                    .show(ui, |ui| ui.label(mono("v0.8", 9.5, c_dim())));
            });
        });
    } else {
        ui.horizontal(|ui| {
            ui.add_space(12.0);
            ui.label(RichText::new("open").font(FontId::new(16.5, FontFamily::Monospace)).color(c_muted()));
            ui.add_space(-6.0);
            ui.label(RichText::new("studio").font(FontId::new(16.5, FontFamily::Monospace)).color(c_text()));
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                ui.add_space(10.0);
                egui::Frame::default()
                    .fill(rgb(20, 22, 25))
                    .stroke(Stroke::new(1.0, c_border()))
                    .corner_radius(6)
                    .inner_margin(Margin::symmetric(6, 2))
                    .show(ui, |ui| ui.label(mono("v0.8", 9.5, c_dim())));
            });
        });
    }
    ui.add_space(14.0);
    // New chat button
    {
        let bw = w - 20.0;
        let (rect, resp) = ui.allocate_exact_size(Vec2::new(bw, 34.0), egui::Sense::click());
        let resp = resp.on_hover_cursor(egui::CursorIcon::PointingHand);
        let hv = anim_bool(ui.ctx(), ui.id().with("newsess"), resp.hovered(), 0.12);
        let p = ui.painter();
        p.rect_filled(rect, CornerRadius::same(9), if resp.is_pointer_button_down_on() { rgb(36, 31, 25) } else { lerp_color(rgb(22, 24, 27), rgb(32, 35, 40), hv) });
        p.rect_stroke(rect, CornerRadius::same(9), Stroke::new(1.0, lerp_color(c_border(), c_accent_soft(), hv)), egui::StrokeKind::Inside);
        let label = T(tr("New chat", "محادثة جديدة"));
        if rtl {
            paint_icon(p, egui::pos2(rect.right() - 19.0, rect.center().y), IC_PLUS, 14.0, lerp_color(c_muted(), c_accent(), hv));
            p.text(egui::pos2(rect.right() - 34.0, rect.center().y), Align2::RIGHT_CENTER, label, FontId::new(12.5, FontFamily::Monospace), lerp_color(c_text(), c_accent(), hv * 0.6));
            p.text(egui::pos2(rect.left() + 10.0, rect.center().y), Align2::LEFT_CENTER, "Ctrl N", FontId::new(9.5, FontFamily::Monospace), c_dim());
        } else {
            paint_icon(p, egui::pos2(rect.left() + 19.0, rect.center().y), IC_PLUS, 14.0, lerp_color(c_muted(), c_accent(), hv));
            p.text(egui::pos2(rect.left() + 34.0, rect.center().y), Align2::LEFT_CENTER, label, FontId::new(12.5, FontFamily::Monospace), lerp_color(c_text(), c_accent(), hv * 0.6));
            p.text(egui::pos2(rect.right() - 10.0, rect.center().y), Align2::RIGHT_CENTER, "Ctrl N", FontId::new(9.5, FontFamily::Monospace), c_dim());
        }
        if resp.clicked() {
            actions.push(Action::NewSession);
        }
        ui.add_space(2.0);
    }
    // Library nav row
    {
        ui.add_space(6.0);
        let bw = w - 20.0;
        let (rect, resp) = ui.allocate_exact_size(Vec2::new(bw, 32.0), egui::Sense::click());
        let resp = resp.on_hover_cursor(egui::CursorIcon::PointingHand);
        let active = app.library_open;
        let hv = anim_bool(ui.ctx(), ui.id().with("libnav"), resp.hovered() || active, 0.12);
        let p = ui.painter();
        if active {
            p.rect_filled(rect, CornerRadius::same(9), c_card_hi());
            let bx = if rtl { rect.right() - 3.0 } else { rect.left() + 1.0 };
            p.rect_filled(Rect::from_min_size(egui::pos2(bx, rect.top() + 7.0), Vec2::new(2.5, rect.height() - 14.0)), CornerRadius::same(2), c_accent());
        } else if hv > 0.01 {
            p.rect_filled(rect, CornerRadius::same(9), c_card_hi().gamma_multiply(hv * 0.7));
        }
        let col = lerp_color(c_muted(), c_text(), if active { 1.0 } else { hv });
        let icol = if active { c_accent() } else { col };
        let label = T(tr("Library", "المكتبة"));
        if rtl {
            paint_icon(p, egui::pos2(rect.right() - 20.0, rect.center().y), IC_IMAGES, 14.0, icol);
            p.text(egui::pos2(rect.right() - 36.0, rect.center().y), Align2::RIGHT_CENTER, label, FontId::new(12.5, FontFamily::Monospace), col);
        } else {
            paint_icon(p, egui::pos2(rect.left() + 20.0, rect.center().y), IC_IMAGES, 14.0, icol);
            p.text(egui::pos2(rect.left() + 36.0, rect.center().y), Align2::LEFT_CENTER, label, FontId::new(12.5, FontFamily::Monospace), col);
        }
        if resp.clicked() {
            actions.push(Action::OpenLibrary);
        }
        ui.add_space(2.0);
    }
    // Animation nav row (Wan 2.2 Anime NSFW 5B clips) — its own section under Library
    {
        let bw = w - 20.0;
        let (rect, resp) = ui.allocate_exact_size(Vec2::new(bw, 32.0), egui::Sense::click());
        let resp = resp.on_hover_cursor(egui::CursorIcon::PointingHand);
        let active = app.anim_open;
        let hv = anim_bool(ui.ctx(), ui.id().with("animnav"), resp.hovered() || active, 0.12);
        let p = ui.painter();
        if active {
            p.rect_filled(rect, CornerRadius::same(9), c_card_hi());
            let bx = if rtl { rect.right() - 3.0 } else { rect.left() + 1.0 };
            p.rect_filled(Rect::from_min_size(egui::pos2(bx, rect.top() + 7.0), Vec2::new(2.5, rect.height() - 14.0)), CornerRadius::same(2), c_accent());
        } else if hv > 0.01 {
            p.rect_filled(rect, CornerRadius::same(9), c_card_hi().gamma_multiply(hv * 0.7));
        }
        let col = lerp_color(c_muted(), c_text(), if active { 1.0 } else { hv });
        let icol = if active { c_accent() } else { col };
        let label = T(tr("Animation", "الأنيميشن"));
        let run_dot = anim_running();
        if rtl {
            paint_icon(p, egui::pos2(rect.right() - 20.0, rect.center().y), IC_CLAPPERBOARD, 14.0, icol);
            p.text(egui::pos2(rect.right() - 36.0, rect.center().y), Align2::RIGHT_CENTER, label, FontId::new(12.5, FontFamily::Monospace), col);
            if run_dot {
                p.circle_filled(egui::pos2(rect.left() + 14.0, rect.center().y), 3.2, c_amber());
            }
        } else {
            paint_icon(p, egui::pos2(rect.left() + 20.0, rect.center().y), IC_CLAPPERBOARD, 14.0, icol);
            p.text(egui::pos2(rect.left() + 36.0, rect.center().y), Align2::LEFT_CENTER, label, FontId::new(12.5, FontFamily::Monospace), col);
            if run_dot {
                p.circle_filled(egui::pos2(rect.right() - 14.0, rect.center().y), 3.2, c_amber());
            }
        }
        if resp.clicked() {
            actions.push(Action::OpenAnim);
        }
        ui.add_space(2.0);
    }
    // Colisiumos nav row (NSFW character collections)
    {
        let bw = w - 20.0;
        let (rect, resp) = ui.allocate_exact_size(Vec2::new(bw, 32.0), egui::Sense::click());
        let resp = resp.on_hover_cursor(egui::CursorIcon::PointingHand);
        let active = app.col_open;
        let hv = anim_bool(ui.ctx(), ui.id().with("colnav"), resp.hovered() || active, 0.12);
        let p = ui.painter();
        if active {
            p.rect_filled(rect, CornerRadius::same(9), c_card_hi());
            let bx = if rtl { rect.right() - 3.0 } else { rect.left() + 1.0 };
            p.rect_filled(Rect::from_min_size(egui::pos2(bx, rect.top() + 7.0), Vec2::new(2.5, rect.height() - 14.0)), CornerRadius::same(2), c_accent());
        } else if hv > 0.01 {
            p.rect_filled(rect, CornerRadius::same(9), c_card_hi().gamma_multiply(hv * 0.7));
        }
        let col = lerp_color(c_muted(), c_text(), if active { 1.0 } else { hv });
        let icol = if active { c_accent() } else { col };
        let label = T(tr("Colisiumos", "كوليسيوموس"));
        let run_dot = col_running();
        if rtl {
            paint_icon(p, egui::pos2(rect.right() - 20.0, rect.center().y), IC_SPARKLES, 14.0, icol);
            p.text(egui::pos2(rect.right() - 36.0, rect.center().y), Align2::RIGHT_CENTER, label, FontId::new(12.5, FontFamily::Monospace), col);
            if run_dot { p.circle_filled(egui::pos2(rect.left() + 14.0, rect.center().y), 3.2, c_amber()); }
        } else {
            paint_icon(p, egui::pos2(rect.left() + 20.0, rect.center().y), IC_SPARKLES, 14.0, icol);
            p.text(egui::pos2(rect.left() + 36.0, rect.center().y), Align2::LEFT_CENTER, label, FontId::new(12.5, FontFamily::Monospace), col);
            if run_dot { p.circle_filled(egui::pos2(rect.right() - 14.0, rect.center().y), 3.2, c_amber()); }
        }
        if resp.clicked() {
            actions.push(Action::OpenCol);
        }
        ui.add_space(2.0);
    }
    // Chats header
    ui.add_space(10.0);
    if rtl {
        let row_w = ui.available_width();
        ui.allocate_ui_with_layout(Vec2::new(row_w, 18.0), Layout::right_to_left(Align::Center), |ui| {
            ui.add_space(12.0);
            ui.label(mono(T(tr("CONVERSATIONS", "المحادثات")), 10.0, c_dim()));
        });
    } else {
        ui.horizontal(|ui| {
            ui.add_space(12.0);
            ui.label(mono(tr("CONVERSATIONS", "المحادثات"), 10.0, c_dim()));
        });
    }
    ui.add_space(4.0);
    // saved conversations only (newest first) — click to reopen and continue, "⋯" for rename / delete
    let active_sid = if app.library_open || app.anim_open || app.col_open { None } else { app.active_sid() };
    let mut sids: Vec<usize> = app.sessions.values().filter(|s| s.saved).map(|s| s.id).collect();
    sids.sort_by(|a, b| {
        let ua = app.sessions.get(a).map(|s| s.updated).unwrap_or(0);
        let ub = app.sessions.get(b).map(|s| s.updated).unwrap_or(0);
        ub.cmp(&ua)
    });
    let max_h = (ui.available_height() - 52.0).max(60.0);
    let list_rect = Rect::from_min_size(ui.cursor().min, Vec2::new(w, max_h));
    ui.allocate_rect(list_rect, egui::Sense::hover());
    let mut any = false;
    let mut row_y = list_rect.top();
    for sid in sids {
        let title = match app.sessions.get(&sid) {
            Some(s) => s.title.clone(),
            None => continue,
        };
        if row_y + 34.0 > list_rect.bottom() {
            break;
        }
        any = true;
        let active = Some(sid) == active_sid;
        let row = Rect::from_min_size(egui::pos2(list_rect.left() + 8.0, row_y), Vec2::new(w - 16.0, 32.0));
        let resp = ui.interact(row, ui.id().with(("sess", sid)), egui::Sense::click()).on_hover_cursor(egui::CursorIcon::PointingHand);
        let hv = anim_bool(ui.ctx(), ui.id().with(("sesshv", sid)), resp.hovered(), 0.12);
        let menu_open = app.chat_menu.map(|(m, _)| m == sid).unwrap_or(false);
        let p = ui.painter();
        if active {
            p.rect_filled(row, CornerRadius::same(8), c_card_hi());
            let bx = if rtl { row.right() - 3.5 } else { row.left() + 1.0 };
            p.rect_filled(Rect::from_min_size(egui::pos2(bx, row.top() + 8.0), Vec2::new(2.5, row.height() - 16.0)), CornerRadius::same(2), c_accent());
        } else if hv > 0.01 || menu_open {
            p.rect_filled(row, CornerRadius::same(8), c_card_hi().gamma_multiply(if menu_open { 0.85 } else { hv * 0.7 }));
        }
        let disp_title = if title == "New chat" || title == "New session" { T(tr("New chat", "محادثة جديدة")) } else { T(&title) };
        let title_col = if active { c_text() } else { lerp_color(c_muted(), c_text(), hv) };
        let icon_col = if active { c_accent() } else { lerp_color(c_dim(), c_muted(), hv) };
        let dots_c = if rtl { egui::pos2(row.left() + 15.0, row.center().y) } else { egui::pos2(row.right() - 15.0, row.center().y) };
        let dots_hover = resp.hovered() && ui.ctx().pointer_hover_pos().map(|pp| if rtl { pp.x < row.left() + 27.0 } else { pp.x > row.right() - 27.0 }).unwrap_or(false);
        if rtl {
            paint_icon(p, egui::pos2(row.right() - 17.0, row.center().y), IC_MSGSQ, 13.0, icon_col);
            let clip = Rect::from_min_max(egui::pos2(row.left() + 28.0, row.top()), egui::pos2(row.right() - 28.0, row.max.y));
            p.with_clip_rect(clip).text(egui::pos2(row.right() - 28.0, row.center().y), Align2::RIGHT_CENTER, truncate_chars(&disp_title, 24), FontId::new(13.0, FontFamily::Proportional), title_col);
        } else {
            paint_icon(p, egui::pos2(row.left() + 17.0, row.center().y), IC_MSGSQ, 13.0, icon_col);
            let clip = Rect::from_min_max(egui::pos2(row.left() + 28.0, row.top()), egui::pos2(row.right() - 28.0, row.max.y));
            p.with_clip_rect(clip).text(egui::pos2(row.left() + 28.0, row.center().y), Align2::LEFT_CENTER, truncate_chars(&disp_title, 24), FontId::new(13.0, FontFamily::Proportional), title_col);
        }
        let show_dots = hv > 0.03 || menu_open || dots_hover;
        if show_dots {
            if dots_hover || menu_open {
                p.rect_filled(Rect::from_center_size(dots_c, Vec2::new(20.0, 20.0)), CornerRadius::same(6), rgb(38, 42, 47));
            }
            paint_icon(p, dots_c, IC_ELLIPSIS, 14.0, if dots_hover || menu_open { c_text() } else { c_dim() });
        }
        if resp.clicked() {
            let on_dots = resp.interact_pointer_pos().map(|pp| if rtl { pp.x < row.left() + 27.0 } else { pp.x > row.right() - 27.0 }).unwrap_or(false);
            if on_dots {
                if menu_open {
                    app.chat_menu = None;
                    app.chat_menu_confirm = false;
                } else {
                    app.chat_menu = Some((sid, row));
                    app.chat_menu_confirm = false;
                }
            } else {
                app.library_open = false;
                app.chat_menu = None;
                app.chat_menu_confirm = false;
                if let Some(pos) = app.tabs.iter().position(|x| *x == sid) {
                    actions.push(Action::SelectTab(pos));
                } else {
                    actions.push(Action::OpenSessionTab(sid));
                }
            }
        }
        row_y += 36.0;
    }
    if !any {
        let p = ui.painter();
        let txt = T(tr("No saved conversations yet", "لا توجد محادثات محفوظة بعد"));
        let hint = T(tr("Start a chat and press Save to keep it here.", "ابدأ محادثة واضغط حفظ لتظهر هنا."));
        if rtl {
            p.text(egui::pos2(list_rect.right() - 14.0, list_rect.top() + 14.0), Align2::RIGHT_CENTER, txt, FontId::new(12.0, FontFamily::Proportional), c_dim());
            p.text(egui::pos2(list_rect.right() - 14.0, list_rect.top() + 34.0), Align2::RIGHT_CENTER, hint, FontId::new(11.0, FontFamily::Proportional), c_dim().gamma_multiply(0.8));
        } else {
            p.text(egui::pos2(list_rect.left() + 14.0, list_rect.top() + 14.0), Align2::LEFT_CENTER, txt, FontId::new(12.0, FontFamily::Proportional), c_dim());
            p.text(egui::pos2(list_rect.left() + 14.0, list_rect.top() + 34.0), Align2::LEFT_CENTER, hint, FontId::new(11.0, FontFamily::Proportional), c_dim().gamma_multiply(0.8));
        }
    }

    // bottom pinned footer: settings only
    let footer_h = 46.0;
    let bottom_rect = Rect::from_min_max(egui::pos2(ui.max_rect().left(), ui.max_rect().bottom() - footer_h), ui.max_rect().right_bottom());
    let fp = ui.painter();
    fp.line_segment([egui::pos2(bottom_rect.left() + 1.0, bottom_rect.top()), egui::pos2(bottom_rect.right(), bottom_rect.top())], Stroke::new(1.0, c_border()));
    let mut child = ui.new_child(egui::UiBuilder::new().max_rect(bottom_rect.shrink2(Vec2::new(8.0, 6.0))));
    let settings_btn = |ui: &mut egui::Ui, actions: &mut Vec<Action>| {
        let (rect, resp) = ui.allocate_exact_size(Vec2::new(98.0, 30.0), egui::Sense::click());
        let resp = resp.on_hover_cursor(egui::CursorIcon::PointingHand);
        let hv = anim_bool(ui.ctx(), ui.id().with("settingsbtn"), resp.hovered(), 0.12);
        let p = ui.painter();
        p.rect_filled(rect, CornerRadius::same(8), c_card_hi().gamma_multiply(hv));
        let label = T(tr("Settings", "الإعدادات"));
        if is_ar() {
            paint_icon(p, egui::pos2(rect.right() - 16.0, rect.center().y), IC_SETTINGS, 14.0, lerp_color(c_muted(), c_text(), hv));
            p.text(egui::pos2(rect.right() - 31.0, rect.center().y), Align2::RIGHT_CENTER, label, FontId::new(12.5, FontFamily::Monospace), lerp_color(c_muted(), c_text(), hv));
        } else {
            paint_icon(p, egui::pos2(rect.left() + 16.0, rect.center().y), IC_SETTINGS, 14.0, lerp_color(c_muted(), c_text(), hv));
            p.text(egui::pos2(rect.left() + 31.0, rect.center().y), Align2::LEFT_CENTER, label, FontId::new(12.5, FontFamily::Monospace), lerp_color(c_muted(), c_text(), hv));
        }
        if resp.clicked() {
            actions.push(Action::OpenSettings);
        }
    };
    if rtl {
        child.with_layout(Layout::right_to_left(Align::Center), |ui| {
            ui.add_space(4.0);
            settings_btn(ui, actions);
        });
    } else {
        child.horizontal(|ui| {
            settings_btn(ui, actions);
        });
    }
}

// ------------------------------------------------------------------ tabs bar
fn draw_tabs(app: &mut StudioApp, ui: &mut egui::Ui, actions: &mut Vec<Action>) {
    let row_h = 46.0;
    let full = ui.available_width();
    let (row_rect, _) = ui.allocate_exact_size(Vec2::new(full, row_h), egui::Sense::hover());
    let p = ui.painter().clone();
    let rtl = is_ar();
    // tab strip background + hairline bottom edge
    p.rect_filled(row_rect, CornerRadius::same(0), rgb(14, 15, 17));
    p.line_segment([egui::pos2(row_rect.left(), row_rect.bottom() - 0.5), egui::pos2(row_rect.right(), row_rect.bottom() - 0.5)], Stroke::new(1.0, c_border()));

    let pad_x = 10.0_f32;
    let gap = 6.0_f32;
    let tab_h = 30.0_f32;
    let tab_y = row_rect.center().y - tab_h * 0.5;
    let n = app.tabs.len();
    let reserve_right = 176.0_f32;
    let avail = (row_rect.width() - pad_x * 2.0 - reserve_right).max(120.0);
    let tab_w = ((avail - gap * (n.saturating_sub(1)) as f32) / n.max(1) as f32).clamp(96.0, 208.0);
    let tabs_x0 = if rtl { row_rect.right() - pad_x - avail - 44.0 } else { row_rect.left() };
    let tabs_clip = Rect::from_min_max(egui::pos2(tabs_x0, row_rect.top()), egui::pos2(tabs_x0 + avail + 44.0, row_rect.bottom()));
    let tab_x = |i: usize| -> f32 {
        if rtl {
            row_rect.right() - pad_x - (i as f32 + 1.0) * tab_w - i as f32 * gap
        } else {
            row_rect.left() + pad_x + i as f32 * (tab_w + gap)
        }
    };

    let mut close_req: Option<usize> = None;
    let hover_pos = ui.ctx().pointer_hover_pos();
    for i in 0..n {
        let sid = app.tabs[i];
        let raw_title = app.sessions.get(&sid).map(|s| s.title.clone()).unwrap_or_else(|| "…".into());
        let title = if raw_title == "New session" || raw_title == "New chat" { T(tr("New chat", "محادثة جديدة")) } else { T(&raw_title) };
        let active = i == app.active_tab;
        let rect = Rect::from_min_size(egui::pos2(tab_x(i), tab_y), Vec2::new(tab_w, tab_h));
        let resp = ui.interact(rect, ui.id().with(("tabc", sid)), egui::Sense::click()).on_hover_cursor(egui::CursorIcon::PointingHand);
        let hv = anim_bool(ui.ctx(), ui.id().with(("tabh", sid)), resp.hovered(), 0.12);
        let act = anim_bool(ui.ctx(), ui.id().with(("taba", sid)), active, 0.18);
        let tp = p.with_clip_rect(tabs_clip);
        let active_bg = rgb(27, 30, 35);
        let hover_bg = rgb(20, 22, 26);
        let bg = if act > 0.01 {
            lerp_color(hover_bg.gamma_multiply(hv), active_bg, act)
        } else {
            hover_bg.gamma_multiply(hv)
        };
        if bg.a() > 0 {
            tp.rect_filled(rect, CornerRadius::same(10), bg);
        }
        if act > 0.01 {
            let border = lerp_color(c_border(), c_border_hi(), act);
            tp.rect_stroke(rect, CornerRadius::same(10), Stroke::new(1.0, border), egui::StrokeKind::Inside);
        }
        let ic_col = lerp_color(lerp_color(c_dim(), c_muted(), hv * 0.6), c_accent(), act);
        let label_col = lerp_color(lerp_color(c_muted(), c_text(), 0.25 + 0.75 * hv), c_text(), act);
        let max_chars = ((tab_w - 58.0) / 7.1).max(6.0) as usize;
        let shown = truncate_chars(&title, max_chars);
        if rtl {
            let text_clip = Rect::from_min_max(egui::pos2(rect.left() + 26.0, rect.top()), egui::pos2(rect.right() - 26.0, rect.bottom()));
            let tp2 = p.with_clip_rect(text_clip.intersect(tabs_clip));
            paint_icon(&tp, egui::pos2(rect.right() - 14.0, rect.center().y), IC_MSGSQ, 12.5, ic_col);
            tp2.text(egui::pos2(rect.right() - 27.0, rect.center().y - 0.5), Align2::RIGHT_CENTER, shown, FontId::new(12.0, FontFamily::Monospace), label_col);
        } else {
            let text_clip = Rect::from_min_max(egui::pos2(rect.left() + 26.0, rect.top()), egui::pos2(rect.right() - 26.0, rect.bottom()));
            let tp2 = p.with_clip_rect(text_clip.intersect(tabs_clip));
            paint_icon(&tp, egui::pos2(rect.left() + 14.0, rect.center().y), IC_MSGSQ, 12.5, ic_col);
            tp2.text(egui::pos2(rect.left() + 27.0, rect.center().y - 0.5), Align2::LEFT_CENTER, shown, FontId::new(12.0, FontFamily::Monospace), label_col);
        }
        // close × (always for the active tab, on hover for the rest)
        let xc = egui::pos2(if rtl { rect.left() + 15.0 } else { rect.right() - 15.0 }, rect.center().y);
        let x_hover = resp.hovered() && hover_pos.map(|pp| if rtl { pp.x < rect.left() + 28.0 } else { pp.x > rect.right() - 28.0 }).unwrap_or(false);
        if x_hover {
            tp.rect_filled(Rect::from_center_size(xc, Vec2::new(18.0, 18.0)), CornerRadius::same(6), rgb(52, 32, 28));
            paint_icon(&tp, xc, IC_X, 12.0, c_red());
        } else if act > 0.2 || resp.hovered() {
            paint_icon(&tp, xc, IC_X, 11.5, lerp_color(c_dim(), c_muted(), act.max(hv)));
        }
        if resp.clicked() {
            let on_x = resp.interact_pointer_pos().map(|pp| if rtl { pp.x < rect.left() + 28.0 } else { pp.x > rect.right() - 28.0 }).unwrap_or(false);
            if on_x {
                close_req = Some(i);
            } else {
                actions.push(Action::SelectTab(i));
            }
        }
    }
    if let Some(i) = close_req {
        actions.push(Action::CloseTab(i));
    }
    // "+" new tab button right after the last tab (on the left side in RTL)
    let plus_left = if rtl {
        row_rect.right() - pad_x - n as f32 * (tab_w + gap) - 27.0 + gap
    } else {
        row_rect.left() + pad_x + n as f32 * (tab_w + gap) + 2.0
    };
    let plus_ok = if rtl { plus_left > row_rect.left() + pad_x + 4.0 } else { plus_left + 28.0 < row_rect.left() + pad_x + avail + 40.0 };
    if plus_ok || n == 0 {
        let prect = Rect::from_min_size(egui::pos2(plus_left, tab_y + 1.0), Vec2::new(28.0, tab_h - 2.0));
        let presp = ui.interact(prect, ui.id().with("newtab"), egui::Sense::click()).on_hover_cursor(egui::CursorIcon::PointingHand);
        let phv = anim_bool(ui.ctx(), ui.id().with("newtab_hv"), presp.hovered(), 0.12);
        if phv > 0.01 {
            p.rect_filled(prect, CornerRadius::same(9), c_card_hi().gamma_multiply(phv));
        }
        paint_icon(&p, prect.center(), IC_PLUS, 14.0, lerp_color(c_muted(), c_text(), phv));
        if presp.clicked() {
            actions.push(Action::NewSession);
        }
    }
    // opposite side: current model pill
    let name = app.model.short();
    let font = FontId::new(10.5, FontFamily::Monospace);
    let tw = ui.fonts_mut(|f| f.layout_no_wrap(name.to_string(), font.clone(), c_muted()).size().x);
    let pill_w = tw + 40.0;
    let pill_x = if rtl { row_rect.left() + pad_x } else { row_rect.right() - pad_x - pill_w };
    let pill = Rect::from_min_size(egui::pos2(pill_x, tab_y + 3.0), Vec2::new(pill_w, tab_h - 6.0));
    p.rect_filled(pill, CornerRadius::same(11), rgb(18, 20, 23));
    p.rect_stroke(pill, CornerRadius::same(11), Stroke::new(1.0, c_border()), egui::StrokeKind::Inside);
    if rtl {
        paint_icon(&p, egui::pos2(pill.right() - 15.0, pill.center().y), IC_CPU, 11.5, lerp_color(c_muted(), c_accent(), 0.35));
        p.text(egui::pos2(pill.right() - 25.0, pill.center().y), Align2::RIGHT_CENTER, name, font, c_muted());
    } else {
        paint_icon(&p, egui::pos2(pill.left() + 15.0, pill.center().y), IC_CPU, 11.5, lerp_color(c_muted(), c_accent(), 0.35));
        p.text(egui::pos2(pill.left() + 25.0, pill.center().y), Align2::LEFT_CENTER, name, font, c_muted());
    }
}

// ------------------------------------------------------------------ empty state (no messages in session)
fn model_card(ui: &mut egui::Ui, m: ModelKind, selected: bool, w: f32, h: f32, t: f64, idx: usize) -> egui::Response {
    let rtl = is_ar();
    let (rect, resp) = ui.allocate_exact_size(Vec2::new(w, h), egui::Sense::click());
    let resp = resp.on_hover_cursor(egui::CursorIcon::PointingHand);
    let hover = anim_bool(ui.ctx(), ui.id().with(("mcard", idx)), resp.hovered(), 0.15);
    let lift = hover * 3.0;
    let rect = rect.translate(Vec2::new(0.0, -lift));
    let p = ui.painter().clone();
    let bg = lerp_color(c_card(), c_card_hi(), hover);
    let border = if selected {
        lerp_color(c_accent_soft(), c_accent(), 0.5 + 0.5 * ((t * 2.2).sin() as f32))
    } else {
        lerp_color(c_border(), c_border_hi(), hover)
    };
    p.rect_filled(rect, CornerRadius::same(16), bg);
    p.rect_stroke(rect, CornerRadius::same(16), Stroke::new(if selected { 1.4 } else { 1.0 }, border), egui::StrokeKind::Inside);
    let x = rect.left() + 18.0;
    let xr = rect.right() - 18.0;
    let mut y = rect.top() + 16.0;
    let title_col = if selected { c_accent() } else { c_text() };
    if rtl {
        paint_model_icon(ui, egui::pos2(xr - 9.0, y + 9.0), m, 18.0);
        p.text(egui::pos2(xr - 24.0, y), Align2::RIGHT_TOP, m.title(), FontId::new(17.0, FontFamily::Monospace), title_col);
    } else {
        paint_model_icon(ui, egui::pos2(x + 9.0, y + 9.0), m, 18.0);
        p.text(egui::pos2(x + 24.0, y), Align2::LEFT_TOP, m.title(), FontId::new(17.0, FontFamily::Monospace), title_col);
    }
    let badge = T(if is_ar() {
        match m {
            ModelKind::ZImage => "سريع · 8 خطوات",
            ModelKind::Illustrious => "أنمي · تفاصيل",
            ModelKind::SanaSprint => "فائق السرعة · خطوتان",
            ModelKind::NoobAI => "أنمي · NSFW+ · 30 خطوة",
        }
    } else {
        m.badge()
    });
    let badge_font = FontId::new(9.5, FontFamily::Monospace);
    let badge_w = ui.fonts_mut(|f| f.layout_no_wrap(badge.clone(), badge_font.clone(), c_muted()).size().x) + 14.0;
    let bx = if rtl { rect.left() + 16.0 } else { rect.right() - 16.0 - badge_w };
    let brect = Rect::from_min_size(egui::pos2(bx, y + 1.0), Vec2::new(badge_w, 20.0));
    p.rect_filled(brect, CornerRadius::same(6), rgb(24, 27, 31));
    p.rect_stroke(brect, CornerRadius::same(6), Stroke::new(1.0, c_border()), egui::StrokeKind::Inside);
    p.text(brect.center(), Align2::CENTER_CENTER, badge, badge_font, c_muted());
    y += 30.0;
    let blurb_font = FontId::new(12.5, FontFamily::Proportional);
    let max_w = w - 36.0;
    let blurb_text: String = if is_ar() {
        match m {
            ModelKind::ZImage => "Alibaba Tongyi · 6B DiT · 8 خطوات · سريع، حبر، مانغا، بوستر".to_string(),
            ModelKind::Illustrious => "دمج WAI Illustrious SDXL · 28 خطوة · أنمي ورسم توضيحي، وسوم دانبورو".to_string(),
            ModelKind::SanaSprint => "NVIDIA Sana · 0.6B · 1-4 خطوات · سرعة فائقة 1024px · Gemma-2".to_string(),
            ModelKind::NoobAI => "NoobAI-XL 1.1 · SDXL · 30 خطوة · وسوم Danbooru وe621 · أنمي وكرتون وNSFW بتفاصيل وفهم أفضل للوصف".to_string(),
        }
    } else {
        m.blurb().to_string()
    };
    let mut line = String::new();
    let mut lines: Vec<String> = Vec::new();
    for word in blurb_text.split(' ') {
        let probe = if line.is_empty() { word.to_string() } else { format!("{line} {word}") };
        let lw = ui.fonts_mut(|f| f.layout_no_wrap(T(&probe), blurb_font.clone(), c_muted()).size().x);
        if lw > max_w && !line.is_empty() {
            lines.push(std::mem::take(&mut line));
            line = word.to_string();
        } else {
            line = probe;
        }
    }
    if !line.is_empty() {
        lines.push(line);
    }
    for (li, ln) in lines.iter().enumerate() {
        let ly = y + li as f32 * 17.0;
        if rtl {
            p.text(egui::pos2(xr, ly), Align2::RIGHT_TOP, T(ln), blurb_font.clone(), c_muted());
        } else {
            p.text(egui::pos2(x, ly), Align2::LEFT_TOP, ln.clone(), blurb_font.clone(), c_muted());
        }
    }
    let mark = T(if selected { tr("selected", "محدد") } else { tr("click to select", "اضغط للاختيار") });
    let mark_font = FontId::new(10.5, FontFamily::Monospace);
    if rtl {
        if selected {
            let mw = ui.fonts_mut(|f| f.layout_no_wrap(mark.clone(), mark_font.clone(), c_accent()).size().x);
            paint_icon(&p, egui::pos2(xr - mw - 6.0, rect.bottom() - 18.0), IC_CHECK, 13.0, c_accent());
            p.text(egui::pos2(xr, rect.bottom() - 13.0), Align2::RIGHT_BOTTOM, mark, mark_font, c_accent());
        } else {
            p.text(egui::pos2(xr, rect.bottom() - 13.0), Align2::RIGHT_BOTTOM, mark, mark_font, c_dim());
        }
    } else if selected {
        paint_icon(&p, egui::pos2(x + 6.0, rect.bottom() - 18.0), IC_CHECK, 13.0, c_accent());
        p.text(egui::pos2(x + 17.0, rect.bottom() - 13.0), Align2::LEFT_BOTTOM, mark, mark_font, c_accent());
    } else {
        p.text(egui::pos2(x, rect.bottom() - 13.0), Align2::LEFT_BOTTOM, mark, mark_font, c_dim());
    }
    resp
}

fn draw_empty_state(app: &mut StudioApp, ui: &mut egui::Ui, actions: &mut Vec<Action>, avail_w: f32, avail_h: f32) {
    let t = ui.ctx().input(|i| i.time);
    let rtl = is_ar();
    let _ = actions;
    // vertically center the heading + 3 suggestion chips in the middle of the body area
    let content_h = 244.0; // measured height of heading + gap + 3 suggestion chips
    let top = ((avail_h - content_h) * 0.5).max(16.0);
    ui.add_space(top);
    ui.vertical_centered(|ui| {
        if rtl {
            // visual left-to-right order of the words: إنشاءه؟ / تريد / الذي / ما  → reads "ما الذي تريد إنشاءه؟" in RTL
            let words: [&str; 4] = ["إنشاءه؟", "تريد", "الذي", "ما"];
            let font = FontId::new(34.0, FontFamily::Proportional);
            let ws: Vec<f32> = words.iter().map(|w| ui.fonts_mut(|f| f.layout_no_wrap(w.to_string(), font.clone(), c_text()).size().x)).collect();
            let total_w: f32 = ws.iter().sum::<f32>() + 10.0 * (words.len() as f32 - 1.0);
            ui.horizontal(|ui| {
                ui.add_space(((avail_w - total_w) * 0.5).max(0.0));
                ui.spacing_mut().item_spacing.x = 10.0;
                for (i, w) in words.iter().enumerate() {
                    let phase = (i as f32 / 3.0) * 6.0;
                    let wv = (t * 1.6 - phase as f64).sin() as f32;
                    let k = (0.5 + 0.5 * wv).powf(3.0) * 0.85;
                    let col = lerp_color(rgb(214, 212, 208), c_accent(), k);
                    ui.label(RichText::new(*w).font(font.clone()).color(col));
                }
            });
        } else {
            let full = "What do you want to create?";
            let n = full.chars().count().max(1) as f32;
            let galley_w = ui.fonts_mut(|f| f.layout_no_wrap(full.to_string(), FontId::new(34.0, FontFamily::Proportional), c_text()).size().x);
            ui.horizontal(|ui| {
                ui.add_space(((avail_w - galley_w) * 0.5).max(0.0));
                ui.spacing_mut().item_spacing.x = 0.0;
                for (i, ch) in full.chars().enumerate() {
                    let phase = (i as f32 / n) * 6.28;
                    let wv = (t * 1.6 - phase as f64).sin() as f32;
                    let col = if ch == ' ' {
                        c_text()
                    } else {
                        let k = (0.5 + 0.5 * wv).powf(3.0) * 0.65;
                        lerp_color(rgb(214, 212, 208), c_accent(), k)
                    };
                    ui.label(RichText::new(ch.to_string()).font(FontId::new(34.0, FontFamily::Proportional)).color(col));
                }
            });
        }
        ui.add_space(26.0);
        // three prompt suggestions — smart engine personalized from the user's prompt history
        let chips: Vec<String> = if app.suggestions.len() >= 3 { app.suggestions.clone() } else { default_suggestions() };
        let font = FontId::new(13.5, FontFamily::Proportional);
        let max_chip_w = (avail_w - 8.0).max(120.0);
        let max_tw = (max_chip_w - 44.0).max(60.0);
        for ch in chips.into_iter().take(3) {
            let shown = trunc_vis_os(ui, &ch, &font, c_text(), max_tw);
            let tw = ui.fonts_mut(|f| f.layout_no_wrap(shown.clone(), font.clone(), c_text()).size().x);
            let chip_w = (tw + 40.0).min(max_chip_w);
            let (rect, resp) = ui.allocate_exact_size(Vec2::new(chip_w, 36.0), egui::Sense::click());
            let resp = resp.on_hover_cursor(egui::CursorIcon::PointingHand).on_hover_text(T(&ch));
            let hv = anim_bool(ui.ctx(), ui.id().with(("suggcard", ch.as_str())), resp.hovered(), 0.12);
            let p = ui.painter();
            p.rect_filled(rect, CornerRadius::same(18), lerp_color(rgb(20, 22, 25), c_card_hi(), hv));
            p.rect_stroke(rect, CornerRadius::same(18), Stroke::new(1.0, lerp_color(c_border(), c_border_hi(), hv)), egui::StrokeKind::Inside);
            p.with_clip_rect(rect).text(rect.center(), Align2::CENTER_CENTER, shown, font.clone(), c_text());
            if resp.clicked() {
                app.input = ch.clone();
                app.focus_composer = true;
            }
            ui.add_space(4.0);
        }
    });
}

// ------------------------------------------------------------------ messages
fn draw_messages(app: &mut StudioApp, ui: &mut egui::Ui, actions: &mut Vec<Action>, sid: usize, col_w: f32) {
    let t = ui.ctx().input(|i| i.time);
    let rtl = is_ar();
    let len = match app.sessions.get(&sid) {
        Some(s) => s.items.len(),
        None => return,
    };
    for i in 0..len {
        let appear = anim_bool(ui.ctx(), egui::Id::new(("appear", sid, i)), true, 0.30);
        if appear < 0.999 {
            ui.add_space((1.0 - appear) * 10.0);
        }
        let alpha = 0.15 + 0.85 * appear;
        ui.scope(|ui| {
            ui.multiply_opacity(alpha);
            let Some(sess) = app.sessions.get(&sid) else { return };
            match &sess.items[i] {
                ChatItem::User(text) => {
                    let txt = T(text);
                    ui.add_space(6.0);
                    let layout = if rtl { Layout::left_to_right(Align::TOP) } else { Layout::right_to_left(Align::TOP) };
                    ui.with_layout(layout, |ui| {
                        egui::Frame::default()
                            .fill(rgb(27, 30, 35))
                            .stroke(Stroke::new(1.0, c_border()))
                            .corner_radius(14)
                            .inner_margin(Margin::symmetric(14, 10))
                            .show(ui, |ui| {
                                ui.set_max_width(col_w * 0.76);
                                ui.label(prop(txt.clone(), 15.5, c_text()));
                            });
                    });
                }
                ChatItem::Asst(m) => {
                    if rtl {
                        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                            ui.spacing_mut().item_spacing.x = 6.0;
                            let mtex = model_icon_tex(ui.ctx(), m.model);
                            ui.add(egui::Image::new(egui::load::SizedTexture::new(mtex.id(), Vec2::splat(15.0))).corner_radius(4));
                            ui.label(mono("open studio", 11.5, c_muted()));
                            ui.label(mono(format!("·  {}", m.model.short()), 11.0, c_dim()));
                        });
                    } else {
                        ui.with_layout(Layout::left_to_right(Align::Center), |ui| {
                            ui.spacing_mut().item_spacing.x = 6.0;
                            let mtex = model_icon_tex(ui.ctx(), m.model);
                            ui.add(egui::Image::new(egui::load::SizedTexture::new(mtex.id(), Vec2::splat(15.0))).corner_radius(4));
                            ui.label(mono("open studio", 11.5, c_muted()));
                            ui.label(mono(format!("·  {}", m.model.short()), 11.0, c_dim()));
                        });
                    }
                    match &m.state {
                        AsstState::Pending { started, live, stage, prog, eta, step } => {
                            let secs = started.elapsed().as_secs_f32();
                            let est = app.estimate_for(m.model).max(8.0);
                            let disp = fit_size(m.width as f32, m.height as f32, col_w);
                            let layout = if rtl { Layout::right_to_left(Align::TOP) } else { Layout::left_to_right(Align::TOP) };
                            ui.with_layout(layout, |ui| {
                                let (rect, _) = ui.allocate_exact_size(disp, egui::Sense::hover());
                                let p = ui.painter_at(rect);
                                let rad = CornerRadius::same(22);
                                p.rect_filled(rect, rad, rgb(16, 17, 20));
                                p.rect_stroke(rect, rad, Stroke::new(1.0, c_border()), egui::StrokeKind::Inside);
                                // ChatGPT-style living dot matrix: orbiting plasma lobes, an expanding ripple,
                                // a diagonal shimmer sweep and per-dot twinkle, with a soft glow on hot dots.
                                let tt = t as f32;
                                let sp = 13.5_f32;
                                let mx = 22.0_f32;
                                let top_pad = 60.0_f32;
                                let bot_pad = 72.0_f32;
                                let cols = (((rect.width() - mx * 2.0) / sp).floor() as i32).max(1);
                                let rows = (((rect.height() - top_pad - bot_pad) / sp).floor() as i32).max(1);
                                let used_w = (cols as f32 - 1.0) * sp;
                                let used_h = (rows as f32 - 1.0) * sp;
                                let gx0 = rect.center().x - used_w * 0.5;
                                let gy0 = rect.top() + top_pad + ((rect.height() - top_pad - bot_pad) - used_h) * 0.5;
                                let midx = gx0 + used_w * 0.5;
                                let midy = gy0 + used_h * 0.5;
                                // two main lobes orbiting each other (binary orbit, drifting together and apart)
                                let ang = tt * 0.82 + 0.35 * (tt * 0.37).sin();
                                let sep = 0.72 + 0.28 * (tt * 0.53).sin();
                                let orb_rx = used_w * 0.215;
                                let orb_ry = used_h * 0.235;
                                let c1x = midx + orb_rx * sep * ang.cos();
                                let c1y = midy + orb_ry * sep * ang.sin();
                                let a2 = ang + 0.65 + 0.25 * (tt * 0.41).cos();
                                let c2x = midx - orb_rx * sep * a2.cos();
                                let c2y = midy - orb_ry * sep * a2.sin();
                                // small fast spark racing on a wide Lissajous path
                                let c3x = midx + used_w * 0.36 * (tt * 0.95 + 0.6).sin();
                                let c3y = midy + used_h * 0.32 * (tt * 1.3 + 1.7).cos();
                                let s1 = 40.0_f32 * (0.92 + 0.16 * (tt * 1.15).sin());
                                let s2 = 34.0_f32 * (0.92 + 0.16 * (tt * 1.25 + 1.3).sin());
                                let s3 = 17.0_f32 * (0.9 + 0.2 * (tt * 1.7 + 0.4).sin());
                                let sig1 = 2.0 * s1 * s1;
                                let sig2 = 2.0 * s2 * s2;
                                let sig3 = 2.0 * s3 * s3;
                                // expanding ripple from the centre
                                let max_r = used_w.max(used_h) * 0.60;
                                let ph = (tt * 0.44) % 1.0;
                                let ring_r = ph * max_r;
                                let ring_w = max_r * 0.15 * (0.55 + 0.45 * (1.0 - ph));
                                let ring_amp = (1.0 - ph) * 0.30;
                                // diagonal shimmer sweep
                                let sw = ((tt * 0.21) % 1.55) - 0.28;
                                let bright = if *live { 1.0_f32 } else { 0.55_f32 };
                                let light = is_light();
                                let base_dot = if light { Color32::from_rgb(201, 203, 209) } else { Color32::from_rgb(68, 70, 78) };
                                let accent = c_accent();
                                let hot = if light { Color32::from_rgb(176, 84, 4) } else { Color32::from_rgb(255, 236, 202) };
                                let glow_a = if light { 0.10_f32 } else { 0.14_f32 };
                                let r0 = 1.35_f32;
                                for j in 0..rows {
                                    for i in 0..cols {
                                        let px = gx0 + i as f32 * sp;
                                        let py = gy0 + j as f32 * sp;
                                        let hsh = (((i * 37 + j * 91) % 23) as f32) / 23.0;
                                        let d1 = (px - c1x) * (px - c1x) + (py - c1y) * (py - c1y);
                                        let d2 = (px - c2x) * (px - c2x) + (py - c2y) * (py - c2y);
                                        let d3 = (px - c3x) * (px - c3x) + (py - c3y) * (py - c3y);
                                        let g1 = (-d1 / sig1).exp();
                                        let g2 = 0.88 * (-d2 / sig2).exp();
                                        let g3 = 0.85 * (-d3 / sig3).exp();
                                        let ddx = px - midx;
                                        let ddy = py - midy;
                                        let dc = (ddx * ddx + ddy * ddy).sqrt();
                                        let dr = dc - ring_r;
                                        let ring = ring_amp * (-(dr * dr) / (2.0 * ring_w * ring_w)).exp();
                                        let u = if used_w > 1.0 { (px - gx0) / used_w } else { 0.5 };
                                        let v = if used_h > 1.0 { (py - gy0) / used_h } else { 0.5 };
                                        let sd = u * 0.85 + v * 0.45 - sw;
                                        let sweep = 0.30 * (-(sd * sd) / (2.0 * 0.065 * 0.065)).exp();
                                        let shimmer = 0.045 + 0.04 * (tt * 1.9 + u * 5.2 + v * 3.4).sin();
                                        let tw = 0.86 + 0.14 * (tt * 2.3 + hsh * 6.2831).sin();
                                        let e = ((g1 + g2 + g3 + ring + sweep + shimmer) * bright * tw).clamp(0.0, 1.3);
                                        let pos = egui::pos2(px, py);
                                        if e > 0.06 {
                                            let k = e.min(1.0);
                                            if e > 0.38 {
                                                let ga = ((e - 0.38) / 0.62).clamp(0.0, 1.0) * glow_a;
                                                p.circle_filled(pos, r0 + 2.1 * e.powf(0.8) + 3.6, Color32::from_rgba_unmultiplied(accent.r(), accent.g(), accent.b(), (ga * 255.0) as u8));
                                            }
                                            let warm = lerp_color(base_dot, accent, (e * 1.75).clamp(0.0, 1.0));
                                            let col = if e > 0.62 { lerp_color(warm, hot, ((e - 0.62) / 0.5).clamp(0.0, 1.0)) } else { warm };
                                            p.circle_filled(pos, r0 + 2.05 * e.powf(0.78), col);
                                        } else {
                                            let b = 0.80 + 0.20 * (tt * 1.7 + hsh * 6.2831).sin();
                                            p.circle_filled(pos, r0, base_dot.gamma_multiply(b));
                                        }
                                    }
                                }
                                // title (top, reading-start side) + model (other side)
                                let title = T(tr("Creating image…", "جارٍ إنشاء الصورة…"));
                                let tfont = FontId::new(15.5, FontFamily::Proportional);
                                let ty = rect.top() + 28.0;
                                if rtl {
                                    p.text(egui::pos2(rect.right() - 22.0, ty), Align2::RIGHT_CENTER, title, tfont, c_text());
                                    p.text(egui::pos2(rect.left() + 22.0, ty), Align2::LEFT_CENTER, T(m.model.short()), FontId::new(12.0, FontFamily::Proportional), c_muted());
                                } else {
                                    p.text(egui::pos2(rect.left() + 22.0, ty), Align2::LEFT_CENTER, title, tfont, c_text());
                                    p.text(egui::pos2(rect.right() - 22.0, ty), Align2::RIGHT_CENTER, T(m.model.short()), FontId::new(12.0, FontFamily::Proportional), c_muted());
                                }
                                // bottom reading-start: elapsed / stage detail
                                let detail: String = if *live && *stage == "sampling" && step.1 > 0 {
                                    if is_ar() { T(&format!("خطوة {}/{} · {:.0} ث", step.0, step.1, secs)) } else { format!("step {}/{} · {:.0}s", step.0, step.1, secs) }
                                } else if *live && *stage == "loading model" {
                                    if is_ar() { format!("تحميل النموذج · {:.0} ث", secs) } else { format!("loading model · {:.0}s", secs) }
                                } else if is_ar() {
                                    format!("{:.0} ث", secs)
                                } else {
                                    format!("{:.0}s", secs)
                                };
                                let dy = rect.bottom() - 36.0;
                                if rtl {
                                    p.text(egui::pos2(rect.right() - 22.0, dy), Align2::RIGHT_CENTER, detail, FontId::new(12.0, FontFamily::Monospace), c_dim());
                                } else {
                                    p.text(egui::pos2(rect.left() + 22.0, dy), Align2::LEFT_CENTER, detail, FontId::new(12.0, FontFamily::Monospace), c_dim());
                                }
                                // percent capsule on the other side
                                let disp_prog = if *live && *prog > 0.0 {
                                    prog.clamp(0.0, 1.0)
                                } else if *live {
                                    let e2 = if *stage == "loading model" { est * 1.6 } else { est };
                                    (secs / e2.max(6.0)).clamp(0.02, 0.95)
                                } else if secs <= est {
                                    (secs / est).clamp(0.02, 0.92)
                                } else {
                                    0.92 + 0.07 * (1.0 - (-(secs - est) / est).exp())
                                };
                                let pct_txt = format!("{:.0}%", disp_prog * 100.0);
                                let pf = FontId::new(13.5, FontFamily::Proportional);
                                let pw = ui.fonts_mut(|f| f.layout_no_wrap(pct_txt.clone(), pf.clone(), c_accent()).size().x) + 30.0;
                                let cw = pw.max(64.0);
                                let cap = if rtl {
                                    Rect::from_min_size(egui::pos2(rect.left() + 22.0, rect.bottom() - 36.0 - 16.0), Vec2::new(cw, 32.0))
                                } else {
                                    Rect::from_min_size(egui::pos2(rect.right() - 22.0 - cw, rect.bottom() - 36.0 - 16.0), Vec2::new(cw, 32.0))
                                };
                                p.rect_filled(cap, CornerRadius::same(16), rgb(28, 30, 35));
                                p.rect_stroke(cap, CornerRadius::same(16), Stroke::new(1.0, c_border()), egui::StrokeKind::Inside);
                                p.text(cap.center(), Align2::CENTER_CENTER, pct_txt, pf, c_accent());
                                let _ = eta;
                            });
                        }

                        AsstState::Failed { err } => {
                            egui::Frame::default()
                                .fill(c_card())
                                .stroke(Stroke::new(1.0, rgb(92, 44, 44)))
                                .corner_radius(14)
                                .inner_margin(Margin::same(14))
                                .show(ui, |ui| {
                                    ui.set_width(col_w);
                                    if rtl {
                                        ui.with_layout(Layout::top_down(Align::Max), |ui| {
                                            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                                                ui.label(icon(IC_ALERT, 14.0, c_red()));
                                                ui.label(mono(T(tr("generation failed", "فشل التوليد")), 12.5, c_red()));
                                            });
                                            ui.add_space(2.0);
                                            ui.label(prop(T(err), 13.0, c_muted()));
                                            ui.add_space(6.0);
                                            let lbl = T(tr("retry", "إعادة المحاولة"));
                                            if chip_button(ui, IC_REFRESH, &lbl).clicked() {
                                                actions.push(Action::Regenerate(sid, i));
                                            }
                                        });
                                    } else {
                                        ui.horizontal(|ui| {
                                            ui.label(icon(IC_ALERT, 14.0, c_red()));
                                            ui.label(mono("generation failed", 12.5, c_red()));
                                        });
                                        ui.add_space(2.0);
                                        ui.label(prop(err.clone(), 13.0, c_muted()));
                                        ui.add_space(6.0);
                                        if chip_button(ui, IC_REFRESH, "retry").clicked() {
                                            actions.push(Action::Regenerate(sid, i));
                                        }
                                    }
                                });
                        }
                        AsstState::Stopped => {
                            egui::Frame::default()
                                .fill(c_card())
                                .stroke(Stroke::new(1.0, c_border()))
                                .corner_radius(14)
                                .inner_margin(Margin::same(14))
                                .show(ui, |ui| {
                                    ui.set_width(col_w);
                                    let lbl = T(tr("retry", "إعادة المحاولة"));
                                    if rtl {
                                        ui.with_layout(Layout::top_down(Align::Max), |ui| {
                                            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                                                ui.label(icon(IC_SQUARE, 12.0, c_muted()));
                                                ui.label(mono(T(tr("generation stopped", "تم إيقاف التوليد")), 12.5, c_muted()));
                                            });
                                            ui.add_space(6.0);
                                            if chip_button(ui, IC_REFRESH, &lbl).clicked() {
                                                actions.push(Action::Regenerate(sid, i));
                                            }
                                        });
                                    } else {
                                        ui.horizontal(|ui| {
                                            ui.label(icon(IC_SQUARE, 12.0, c_muted()));
                                            ui.label(mono("generation stopped", 12.5, c_muted()));
                                        });
                                        ui.add_space(6.0);
                                        if chip_button(ui, IC_REFRESH, "retry").clicked() {
                                            actions.push(Action::Regenerate(sid, i));
                                        }
                                    }
                                });
                        }
                        AsstState::Done { tex, path, secs, seed } => {
                            let disp = fit_size(m.width as f32, m.height as f32, col_w);
                            let item_nsfw = path_is_nsfw(path);
                            let locked = item_nsfw && !app.nsfw_unlocked;
                            let layout = if rtl { Layout::right_to_left(Align::TOP) } else { Layout::left_to_right(Align::TOP) };
                            if locked {
                                ssui_with_layout(ui, layout, |ui| {
                                    let (card, resp) = ui.allocate_exact_size(disp, egui::Sense::click());
                                    let resp = resp.on_hover_cursor(egui::CursorIcon::PointingHand);
                                    let hv = anim_bool(ui.ctx(), ui.id().with(("nsfwcard", sid, i)), resp.hovered(), 0.12);
                                    let p = ui.painter();
                                    let rad = CornerRadius::same(22);
                                    p.rect_filled(card, rad, rgb(18, 19, 22));
                                    p.rect_stroke(card, rad, Stroke::new(1.0, lerp_color(c_border(), c_accent_soft(), hv)), egui::StrokeKind::Inside);
                                    let pulse = 0.82 + 0.18 * ((t * 2.0).sin() as f32).abs();
                                    paint_icon(p, egui::pos2(card.center().x, card.center().y - 16.0), IC_LOCK, 30.0, c_accent().gamma_multiply(pulse));
                                    p.text(egui::pos2(card.center().x, card.center().y + 24.0), Align2::CENTER_CENTER, T(tr("NSFW · locked", "NSFW · مقفل")), FontId::new(14.0, FontFamily::Proportional), c_muted());
                                    p.text(egui::pos2(card.center().x, card.center().y + 46.0), Align2::CENTER_CENTER, T(tr("enter the secret code to view", "أدخل الرمز السري للعرض")), FontId::new(11.5, FontFamily::Monospace), c_dim());
                                    if resp.clicked() {
                                        actions.push(Action::AskPin);
                                    }
                                });
                            } else {
                                ssui_with_layout(ui, layout, |ui| {
                                    egui::Frame::default()
                                        .fill(rgb(18, 19, 22))
                                        .stroke(Stroke::new(1.0, c_border()))
                                        .corner_radius(16)
                                        .inner_margin(Margin::same(8))
                                        .show(ui, |ui| {
                                            let (r0, _) = ui.allocate_exact_size(disp, egui::Sense::hover());
                                            let img = egui::Image::new(egui::load::SizedTexture::new(tex.id(), disp)).corner_radius(10);
                                            img.paint_at(ui, r0);
                                            if item_nsfw {
                                                let br = Rect::from_min_size(egui::pos2(r0.left() + 8.0, r0.top() + 8.0), Vec2::new(48.0, 20.0));
                                                let pp = ui.painter();
                                                pp.rect_filled(br, CornerRadius::same(10), Color32::from_rgba_unmultiplied(10, 10, 12, 205));
                                                pp.text(br.center(), Align2::CENTER_CENTER, "NSFW", FontId::new(9.5, FontFamily::Monospace), c_accent());
                                            }
                                        });
                                });
                            }
                            ui.add_space(2.0);
                            let share_lbl = T(tr("share", "مشاركة"));
                            let folder_lbl = T(tr("open folder", "فتح المجلد"));
                            let regen_lbl = T(tr("regenerate", "إعادة التوليد"));
                            let nsfw_lbl = if item_nsfw { T(tr("NSFW ✓", "NSFW ✓")) } else { T("NSFW") };
                            let meta_txt = T(&format!("{}×{} · {} {} · {:.1}s", m.width, m.height, tr("seed", "بذرة"), seed, secs));
                            let meta_font = FontId::new(11.0, FontFamily::Monospace);
                            let meta_w = ui.fonts_mut(|f| f.layout_no_wrap(meta_txt.clone(), meta_font.clone(), c_dim()).size().x);
                            let file_txt = file_name(path);
                            let file_font = FontId::new(11.0, FontFamily::Monospace);
                            let file_w = ui.fonts_mut(|f| f.layout_no_wrap(file_txt.clone(), file_font.clone(), c_dim()).size().x);
                            let nf_w = ui.fonts_mut(|f| f.layout_no_wrap(nsfw_lbl.clone(), FontId::new(11.0, FontFamily::Monospace), c_muted()).size().x) + 36.0;
                            let sh_w = ui.fonts_mut(|f| f.layout_no_wrap(share_lbl.clone(), FontId::new(11.0, FontFamily::Monospace), c_muted()).size().x) + 36.0;
                            let fl_w = ui.fonts_mut(|f| f.layout_no_wrap(folder_lbl.clone(), FontId::new(11.0, FontFamily::Monospace), c_muted()).size().x) + 36.0;
                            let rg_w = ui.fonts_mut(|f| f.layout_no_wrap(regen_lbl.clone(), FontId::new(11.0, FontFamily::Monospace), c_muted()).size().x) + 36.0;
                            let (row, _) = ui.allocate_exact_size(Vec2::new(col_w, 28.0), egui::Sense::hover());
                            let p = ui.painter();
                            let mut x = if rtl { row.right() } else { row.left() };
                            if rtl {
                                x -= 1.0;
                                p.text(egui::pos2(x, row.center().y), Align2::RIGHT_CENTER, meta_txt, meta_font, c_dim());
                                x -= meta_w + 10.0;
                                p.text(egui::pos2(x, row.center().y), Align2::RIGHT_CENTER, "·", FontId::new(11.0, FontFamily::Monospace), c_dim());
                                x -= 6.0;
                                p.text(egui::pos2(x, row.center().y), Align2::RIGHT_CENTER, file_txt, file_font, c_dim());
                                x -= file_w + 8.0;
                                if chip_button_at(ui, Rect::from_min_size(egui::pos2(x - rg_w, row.top() + 1.0), Vec2::new(rg_w, 26.0)), IC_REFRESH, &regen_lbl).clicked() {
                                    actions.push(Action::Regenerate(sid, i));
                                }
                                x -= rg_w + 6.0;
                                if chip_button_at(ui, Rect::from_min_size(egui::pos2(x - nf_w, row.top() + 1.0), Vec2::new(nf_w, 26.0)), IC_LOCK, &nsfw_lbl).clicked() {
                                    actions.push(Action::ToggleNsfw { path: path.clone(), on: !item_nsfw });
                                }
                                x -= nf_w + 6.0;
                                if chip_button_at(ui, Rect::from_min_size(egui::pos2(x - sh_w, row.top() + 1.0), Vec2::new(sh_w, 26.0)), IC_SHARE, &share_lbl).clicked() {
                                    actions.push(Action::ShareImage { path: path.clone(), prompt: m.prompt.clone(), w: m.width, h: m.height });
                                }
                                x -= sh_w + 6.0;
                                if chip_button_at(ui, Rect::from_min_size(egui::pos2(x - fl_w, row.top() + 1.0), Vec2::new(fl_w, 26.0)), IC_FOLDER_OPEN, &folder_lbl).clicked() {
                                    actions.push(Action::OpenFolder(path.clone()));
                                }
                            } else {
                                p.text(egui::pos2(x, row.center().y), Align2::LEFT_CENTER, meta_txt, meta_font, c_dim());
                                x += meta_w + 10.0;
                                p.text(egui::pos2(x, row.center().y), Align2::LEFT_CENTER, "·", FontId::new(11.0, FontFamily::Monospace), c_dim());
                                x += 6.0;
                                p.text(egui::pos2(x, row.center().y), Align2::LEFT_CENTER, file_txt, file_font, c_dim());
                                x += file_w + 8.0;
                                if chip_button_at(ui, Rect::from_min_size(egui::pos2(x, row.top() + 1.0), Vec2::new(fl_w, 26.0)), IC_FOLDER_OPEN, &folder_lbl).clicked() {
                                    actions.push(Action::OpenFolder(path.clone()));
                                }
                                x += fl_w + 6.0;
                                if chip_button_at(ui, Rect::from_min_size(egui::pos2(x, row.top() + 1.0), Vec2::new(sh_w, 26.0)), IC_SHARE, &share_lbl).clicked() {
                                    actions.push(Action::ShareImage { path: path.clone(), prompt: m.prompt.clone(), w: m.width, h: m.height });
                                }
                                x += sh_w + 6.0;
                                if chip_button_at(ui, Rect::from_min_size(egui::pos2(x, row.top() + 1.0), Vec2::new(nf_w, 26.0)), IC_LOCK, &nsfw_lbl).clicked() {
                                    actions.push(Action::ToggleNsfw { path: path.clone(), on: !item_nsfw });
                                }
                                x += nf_w + 6.0;
                                if chip_button_at(ui, Rect::from_min_size(egui::pos2(x, row.top() + 1.0), Vec2::new(rg_w, 26.0)), IC_REFRESH, &regen_lbl).clicked() {
                                    actions.push(Action::Regenerate(sid, i));
                                }
                            }
                        }
                    }
                    ui.add_space(14.0);
                }
            }
        });
    }
}

fn ssui_with_layout<R>(ui: &mut egui::Ui, layout: Layout, add: impl FnOnce(&mut egui::Ui) -> R) -> R {
    ui.allocate_ui_with_layout(Vec2::new(ui.available_width(), 0.0), layout, add).inner
}

fn ghost_button(ui: &mut egui::Ui, label: &str) -> egui::Response {
    let resp = ui.add(
        egui::Button::new(mono(label, 11.5, c_muted()))
            .fill(Color32::TRANSPARENT)
            .stroke(Stroke::new(1.0, c_border()))
            .corner_radius(8)
            .min_size(Vec2::new(0.0, 26.0)),
    );
    let resp = resp.on_hover_cursor(egui::CursorIcon::PointingHand);
    resp
}

/// OpenCode-style small bordered chip button with a lucide icon + label, animated hover.
fn chip_button(ui: &mut egui::Ui, glyph: &str, label: &str) -> egui::Response {
    let font = FontId::new(11.0, FontFamily::Monospace);
    let tw = ui.fonts_mut(|f| f.layout_no_wrap(label.to_string(), font.clone(), c_muted()).size().x);
    let w = 25.0 + tw + 9.0;
    let (rect, _) = ui.allocate_exact_size(Vec2::new(w, 26.0), egui::Sense::hover());
    chip_button_at(ui, rect, glyph, label)
}

fn chip_button_at(ui: &mut egui::Ui, rect: Rect, glyph: &str, label: &str) -> egui::Response {
    let rtl = is_ar();
    let resp = ui.interact(rect, ui.id().with(("chipat", glyph, rect.min.x as i32, rect.min.y as i32, label)), egui::Sense::click()).on_hover_cursor(egui::CursorIcon::PointingHand);
    let hv = anim_bool(ui.ctx(), ui.id().with(("chiphv", glyph, rect.min.x as i32, rect.min.y as i32, label)), resp.hovered(), 0.12);
    let p = ui.painter();
    p.rect_filled(rect, CornerRadius::same(8), lerp_color(rgb(20, 22, 25), c_card_hi(), hv));
    p.rect_stroke(rect, CornerRadius::same(8), Stroke::new(1.0, lerp_color(c_border(), c_border_hi(), hv)), egui::StrokeKind::Inside);
    let col = lerp_color(c_muted(), c_text(), hv);
    if rtl {
        paint_icon(p, egui::pos2(rect.right() - 14.0, rect.center().y), glyph, 12.0, col);
        p.text(egui::pos2(rect.right() - 25.0, rect.center().y), Align2::RIGHT_CENTER, label, FontId::new(11.0, FontFamily::Monospace), col);
    } else {
        paint_icon(p, egui::pos2(rect.left() + 14.0, rect.center().y), glyph, 12.0, col);
        p.text(egui::pos2(rect.left() + 25.0, rect.center().y), Align2::LEFT_CENTER, label, FontId::new(11.0, FontFamily::Monospace), col);
    }
    resp
}

// ------------------------------------------------------------------ custom dropdown menus (OpenCode-style flat triggers)
fn select_trigger(ui: &mut egui::Ui, id: impl std::hash::Hash + Copy + std::fmt::Debug, glyph: Option<&str>, label: &str, muted: bool, open: bool) -> egui::Response {
    let rtl = is_ar();
    let font = FontId::new(13.0, FontFamily::Monospace);
    let text_w = ui.fonts_mut(|f| f.layout_no_wrap(label.to_string(), font, c_text()).size().x);
    let ic_w = if glyph.is_some() { 19.0 } else { 0.0 };
    let w = 10.0 + ic_w + text_w + 21.0;
    let (rect, resp) = ui.allocate_exact_size(Vec2::new(w, 28.0), egui::Sense::click());
    let resp = resp.on_hover_cursor(egui::CursorIcon::PointingHand);
    let hv = anim_bool(ui.ctx(), ui.id().with((("seltrig", id), label)), resp.hovered() || open, 0.12);
    let p = ui.painter();
    if hv > 0.01 {
        p.rect_filled(rect, CornerRadius::same(7), c_card_hi().gamma_multiply(hv));
    }
    let base = if muted { c_muted() } else { c_text() };
    let col = lerp_color(base, Color32::WHITE, hv * 0.35);
    if rtl {
        if let Some(g) = glyph {
            paint_icon(p, egui::pos2(rect.right() - 17.0, rect.center().y), g, 13.5, lerp_color(c_muted(), c_text(), hv));
        }
        p.text(egui::pos2(rect.right() - 10.0 - ic_w, rect.center().y), Align2::RIGHT_CENTER, label, FontId::new(13.0, FontFamily::Monospace), col);
        paint_icon(p, egui::pos2(rect.left() + 12.0, rect.center().y), if open { IC_CHEVRON_UP } else { IC_CHEVRON_DOWN }, 13.0, lerp_color(c_muted(), c_text(), hv));
    } else {
        if let Some(g) = glyph {
            paint_icon(p, egui::pos2(rect.left() + 17.0, rect.center().y), g, 13.5, lerp_color(c_muted(), c_text(), hv));
        }
        p.text(egui::pos2(rect.left() + 10.0 + ic_w, rect.center().y), Align2::LEFT_CENTER, label, FontId::new(13.0, FontFamily::Monospace), col);
        paint_icon(p, egui::pos2(rect.right() - 12.0, rect.center().y), if open { IC_CHEVRON_UP } else { IC_CHEVRON_DOWN }, 13.0, lerp_color(c_muted(), c_text(), hv));
    }
    resp
}

fn model_readout_trigger(ui: &mut egui::Ui, id: impl std::hash::Hash + Copy + std::fmt::Debug, model: ModelKind, open: bool) -> egui::Response {
    let rtl = is_ar();
    let font = FontId::new(13.0, FontFamily::Monospace);
    let short = model.short();
    let local = T(tr("Local", "محلي"));
    let w_local = ui.fonts_mut(|f| f.layout_no_wrap(local.clone(), font.clone(), c_muted()).size().x);
    let w_slash = ui.fonts_mut(|f| f.layout_no_wrap(" / ".into(), font.clone(), c_dim()).size().x);
    let w_name = ui.fonts_mut(|f| f.layout_no_wrap(short.to_string(), font.clone(), c_text()).size().x);
    let w = 10.0 + w_local + w_slash + w_name + 8.0 + 16.0 + 20.0 + 21.0;
    let (rect, resp) = ui.allocate_exact_size(Vec2::new(w, 28.0), egui::Sense::click());
    let resp = resp.on_hover_cursor(egui::CursorIcon::PointingHand);
    let hv = anim_bool(ui.ctx(), ui.id().with((("seltrig", id), short)), resp.hovered() || open, 0.12);
    let p = ui.painter();
    if hv > 0.01 {
        p.rect_filled(rect, CornerRadius::same(7), c_card_hi().gamma_multiply(hv));
    }
    let cy = rect.center().y;
    let name_col = lerp_color(c_muted(), c_text(), 0.55 + 0.45 * hv);
    if rtl {
        let mut x = rect.right() - 10.0;
        p.text(egui::pos2(x, cy), Align2::RIGHT_CENTER, local, font.clone(), c_muted());
        x -= w_local;
        p.text(egui::pos2(x, cy), Align2::RIGHT_CENTER, " / ", font.clone(), c_dim());
        x -= w_slash;
        p.text(egui::pos2(x, cy), Align2::RIGHT_CENTER, short, font, name_col);
        x -= w_name + 8.0;
        paint_model_icon(ui, egui::pos2(x - 8.0, cy), model, 16.0);
        paint_icon(p, egui::pos2(rect.left() + 12.0, cy), if open { IC_CHEVRON_UP } else { IC_CHEVRON_DOWN }, 13.0, lerp_color(c_muted(), c_text(), hv));
    } else {
        let mut x = rect.left() + 10.0;
        p.text(egui::pos2(x, cy), Align2::LEFT_CENTER, local, font.clone(), c_muted());
        x += w_local;
        p.text(egui::pos2(x, cy), Align2::LEFT_CENTER, " / ", font.clone(), c_dim());
        x += w_slash;
        p.text(egui::pos2(x, cy), Align2::LEFT_CENTER, short, font, name_col);
        x += w_name + 8.0;
        paint_model_icon(ui, egui::pos2(x + 8.0, cy), model, 16.0);
        paint_icon(p, egui::pos2(rect.right() - 12.0, cy), if open { IC_CHEVRON_UP } else { IC_CHEVRON_DOWN }, 13.0, lerp_color(c_muted(), c_text(), hv));
    }
    resp
}

struct MenuOpt {
    label: String,
    hint: String,
    selected: bool,
    action: Action,
    model: Option<ModelKind>,
}

fn draw_menu(app: &mut StudioApp, ctx: &egui::Context, id: &'static str, anchor: Rect, width: f32, opts: Vec<MenuOpt>, actions: &mut Vec<Action>) {
    let screen = ctx.content_rect();
    let rtl = is_ar();
    let est_h = opts.len() as f32 * 35.0 + 11.0;
    let below = anchor.bottom() + 6.0;
    let py = if below + est_h > screen.bottom() - 6.0 { anchor.top() - est_h - 6.0 } else { below };
    let px = (if rtl { anchor.right() - width } else { anchor.left() }).clamp(6.0, (screen.right() - width - 6.0).max(6.0));
    let pos = egui::pos2(px, py);
    let mut clicked_out = false;
    let area = egui::Area::new(egui::Id::new(id)).order(egui::Order::Foreground).fixed_pos(pos).constrain(false).show(ctx, |ui| {
        ui.set_width(width);
        egui::Frame::default()
            .fill(rgb(22, 24, 27))
            .stroke(Stroke::new(1.0, c_border_hi()))
            .corner_radius(12)
            .inner_margin(Margin::same(5))
            .show(ui, |ui| {
                ui.vertical(|ui| {
                    ui.spacing_mut().item_spacing.y = 1.0;
                    for opt in opts {
                        let (rect, resp) = ui.allocate_exact_size(Vec2::new(width - 10.0, 34.0), egui::Sense::click());
                        let resp = resp.on_hover_cursor(egui::CursorIcon::PointingHand);
                        let hv = anim_bool(ui.ctx(), ui.id().with(&opt.label), resp.hovered(), 0.10);
                        let p = ui.painter();
                        if hv > 0.01 || opt.selected {
                            p.rect_filled(rect, CornerRadius::same(8), c_card_hi().gamma_multiply(if opt.selected { 0.9 } else { hv }));
                        }
                        let label_col = if opt.selected { c_accent() } else { lerp_color(c_text(), Color32::WHITE, hv * 0.4) };
                        let label = T(&opt.label);
                        let hint = if opt.hint.is_empty() { String::new() } else { T(&opt.hint) };
                        let has_model = opt.model.is_some();
                        if rtl {
                            if opt.selected {
                                p.rect_filled(Rect::from_min_size(egui::pos2(rect.right() - 2.5, rect.top() + 8.0), Vec2::new(2.5, 18.0)), CornerRadius::same(2), c_accent());
                                if !has_model {
                                    paint_icon(p, egui::pos2(rect.right() - 16.0, rect.center().y), IC_CHECK, 13.0, c_accent());
                                }
                            }
                            if let Some(mk) = opt.model {
                                paint_model_icon(ui, egui::pos2(rect.right() - 20.0, rect.center().y), mk, 18.0);
                            }
                            let lx = if has_model { 36.0 } else { 30.0 };
                            p.text(egui::pos2(rect.right() - lx, rect.center().y), Align2::RIGHT_CENTER, label, FontId::new(12.5, FontFamily::Monospace), label_col);
                            if !hint.is_empty() {
                                p.text(egui::pos2(rect.left() + 10.0, rect.center().y), Align2::LEFT_CENTER, hint, FontId::new(10.0, FontFamily::Monospace), c_dim());
                            }
                        } else {
                            if opt.selected {
                                p.rect_filled(Rect::from_min_size(egui::pos2(rect.left(), rect.top() + 8.0), Vec2::new(2.5, 18.0)), CornerRadius::same(2), c_accent());
                                if !has_model {
                                    paint_icon(p, egui::pos2(rect.left() + 16.0, rect.center().y), IC_CHECK, 13.0, c_accent());
                                }
                            }
                            if let Some(mk) = opt.model {
                                paint_model_icon(ui, egui::pos2(rect.left() + 20.0, rect.center().y), mk, 18.0);
                            }
                            let lx = if has_model { 36.0 } else { 30.0 };
                            p.text(egui::pos2(rect.left() + lx, rect.center().y), Align2::LEFT_CENTER, label, FontId::new(12.5, FontFamily::Monospace), label_col);
                            if !hint.is_empty() {
                                p.text(egui::pos2(rect.right() - 10.0, rect.center().y), Align2::RIGHT_CENTER, hint, FontId::new(10.0, FontFamily::Monospace), c_dim());
                            }
                        }
                        if resp.clicked() {
                            actions.push(opt.action.clone());
                            clicked_out = true;
                        }
                    }
                });
            });
    });
    let popup_rect = area.response.rect;
    let pressed = ctx.input(|i| i.pointer.any_pressed());
    let ptr = ctx.input(|i| i.pointer.interact_pos());
    if clicked_out || (pressed && ptr.map(|p| !popup_rect.contains(p) && !anchor.contains(p)).unwrap_or(false)) {
        app.menu = 0;
    }
    let _ = screen;
}

// ------------------------------------------------------------------ composer (OpenCode-style)
fn draw_composer(app: &mut StudioApp, ui: &mut egui::Ui, actions: &mut Vec<Action>, col_w: f32) {
    let rtl = is_ar();
    let has_text = !app.input.trim().is_empty();
    let border_col = if app.composer_focus {
        rgb(104, 80, 48)
    } else if has_text {
        rgb(50, 52, 56)
    } else {
        rgb(38, 40, 43)
    };
    egui::Frame::default()
        .fill(rgb(24, 25, 27))
        .stroke(Stroke::new(1.0, border_col))
        .corner_radius(20)
        .inner_margin(Margin { left: 18, right: 14, top: 11, bottom: 10 })
        .show(ui, |ui| {
            ui.set_width(col_w - 32.0);
            let mut edit = egui::TextEdit::multiline(&mut app.input)
                .frame(egui::Frame::NONE)
                .hint_text(RichText::new(T(tr("Describe the image you want to create…", "اوصف الصورة التي تريد إنشاءها…"))).font(FontId::new(16.5, FontFamily::Proportional)).color(rgb(112, 116, 122)))
                .desired_rows(1)
                .desired_width(f32::INFINITY)
                .font(FontId::new(16.5, FontFamily::Proportional));
            if rtl {
                edit = edit.horizontal_align(egui::Align::RIGHT);
            }
            let resp = ui.add(edit);
            app.composer_focus = resp.has_focus();
            if app.focus_composer {
                resp.request_focus();
                app.focus_composer = false;
            }
            let enter = resp.has_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter) && !i.modifiers.shift);
            if enter {
                app.input = app.input.trim_end_matches('\n').trim_end_matches('\r').to_string();
                actions.push(Action::Submit);
            }
            ui.add_space(3.0);
            let mut create_rect: Option<Rect> = None;
            let row_layout = if rtl { Layout::right_to_left(Align::Center) } else { Layout::left_to_right(Align::Center) };
            ui.with_layout(row_layout, |ui| {
                ui.spacing_mut().item_spacing.x = 3.0;
                // [+] imports a picture and opens it in the Animation section (picture -> NSFW animation)
                if icon_button(ui, "plusbtn", 28.0, false, IC_PLUS).on_hover_text(T(tr("Import a picture to animate it (Animation)", "استيراد صورة لتحريكها (الأنيميشن)"))).clicked() {
                    actions.push(Action::AnimPickImage { open_view: true });
                }
                ui.add_space(3.0);
                // speed / quality preset: Fast · Normal · High quality (helpers only in High)
                let mode_label = T(gen_mode_label(app.gen_mode));
                let r = select_trigger(ui, "mode_trig", Some(IC_GAUGE), &mode_label, app.gen_mode == GEN_NORMAL, app.menu == 3);
                if r.clicked() {
                    app.menu = if app.menu == 3 { 0 } else { 3 };
                    app.menu_anchor = r.rect;
                    app.lora_open = false;
                }
                create_rect = Some(r.rect);
                ui.add_space(2.0);
                // "Local / model [cpu] ⌄"
                let r = model_readout_trigger(ui, "model_trig", app.model, app.menu == 1);
                if r.clicked() {
                    app.menu = if app.menu == 1 { 0 } else { 1 };
                    app.lora_open = false;
                    if rtl {
                        app.menu_anchor = Rect::from_min_size(egui::pos2(r.rect.left(), r.rect.top()), egui::Vec2::new((create_rect.map(|c| c.right()).unwrap_or(r.rect.right()) - r.rect.left()).max(r.rect.width()), r.rect.height()));
                    } else {
                        app.menu_anchor = Rect::from_min_size(egui::pos2(create_rect.map(|c| c.left()).unwrap_or(r.rect.left()), r.rect.top()), r.rect.size());
                    }
                }
                ui.add_space(2.0);
                // size preset selector "1:1 ⌄"
                let r = select_trigger(ui, "size_trig", None, SIZES[app.size_idx].0, true, app.menu == 2);
                if r.clicked() {
                    app.menu = if app.menu == 2 { 0 } else { 2 };
                    app.menu_anchor = r.rect;
                    app.lora_open = false;
                }
                ui.add_space(2.0);
                // LoRA manager: download + inject enabled LoRAs into the prompt
                let lora_count = load_loras().iter().filter(|l| l.enabled && lora_compatible(l, app.model)).count();
                let lora_lbl = if lora_count > 0 { T(&format!("LoRA {}", lora_count.min(3))) } else { T(tr("LoRA", "LoRA")) };
                let r = select_trigger(ui, "lora_trig", Some(IC_SPARKLES), &lora_lbl, lora_count == 0, app.lora_open);
                if r.clicked() {
                    app.lora_open = !app.lora_open;
                    app.lora_anchor = r.rect;
                    if app.lora_open {
                        app.menu = 0;
                    }
                }
                // send / stop button on the opposite edge
                let send_layout = if rtl { Layout::left_to_right(Align::Center) } else { Layout::right_to_left(Align::Center) };
                ui.with_layout(send_layout, |ui| {
                    let light = is_light();
                    let can_send = has_text && !app.busy && app.comfy_up && vram_active().is_none();
                    let (rect, resp) = ui.allocate_exact_size(Vec2::new(32.0, 32.0), egui::Sense::click());
                    let resp = resp.on_hover_cursor(if can_send || app.busy { egui::CursorIcon::PointingHand } else { egui::CursorIcon::Default });
                    let hv = anim_bool(ui.ctx(), ui.id().with("sendbtn"), resp.hovered(), 0.10);
                    let p = ui.painter();
                    let idle = if light { rgb(30, 30, 34) } else { rgb(196, 198, 200) };
                    let hover = if light { rgb(10, 10, 12) } else { Color32::WHITE };
                    let fg = if light { Color32::WHITE } else { rgb(22, 23, 25) };
                    let lightcol = lerp_color(idle, hover, hv);
                    if app.busy {
                        p.rect_filled(rect, CornerRadius::same(9), lightcol);
                        paint_icon(p, rect.center(), IC_SQUARE, 11.0, fg);
                        if resp.clicked() {
                            actions.push(Action::Stop);
                        }
                    } else {
                        let bg = if can_send { lightcol } else { rgb(52, 54, 58) };
                        p.rect_filled(rect, CornerRadius::same(9), bg);
                        paint_icon(p, rect.center(), IC_ARROW_UP, 16.0, if can_send { fg } else { rgb(118, 122, 128) });
                        if resp.clicked() {
                            if can_send {
                                actions.push(Action::Submit);
                            } else if has_text {
                                if let Some((owner, by)) = vram_active() {
                                    let who = if by == VRAM_BY_PHONE { tr("phone", "الهاتف") } else { tr("PC", "الحاسوب") };
                                    actions.push(Action::Toast(T(&format!("{} is still working on the {} — wait for it to finish", owner.label(), who))));
                                } else if !app.comfy_up && !app.busy {
                                    actions.push(Action::Toast(ms("ComfyUI is still loading — the Create button unlocks automatically", "ما زال ComfyUI قيد التحميل — سيُفتح زر الإنشاء تلقائيًا عند الجاهزية")));
                                }
                            }
                        }
                    }
                });
            });
        });
    // ---- dropdown menus rendered above the composer ----
    let ctx = ui.ctx().clone();
    if app.menu == 1 {
        let present = [model_present(ModelKind::ZImage), model_present(ModelKind::Illustrious), model_present(ModelKind::SanaSprint), model_present(ModelKind::NoobAI)];
        let busy_model = vram_active();
        let hint = |kind: ModelKind, ok: bool, en: &'static str, ar: &'static str| -> String {
            if let Some((cur, by)) = busy_model {
                if cur != VramOwnerKind::Image(kind) {
                    // another model (image or animation) owns the GPU until its job finishes
                    let who = if by == VRAM_BY_PHONE { tr("phone", "الهاتف") } else { tr("PC", "الحاسوب") };
                    return if is_ar() {
                        format!("مقفل · {} يعمل على {}", cur.label(), who)
                    } else {
                        format!("locked · {} is working on {}", cur.label(), who)
                    };
                }
            }
            if ok {
                let gs = gpu_stats().lock().map(|g| g.clone()).unwrap_or_default();
                let fit = fit_model(kind, &gs);
                let tag = match fit.level {
                    FitLevel::Fits => tr("fits your PC", "مناسب لجهازك"),
                    FitLevel::Tight => tr("low VRAM", "VRAM منخفض"),
                    FitLevel::NoGpu => tr("no NVIDIA GPU", "بلا كرت NVIDIA"),
                    FitLevel::NoFit => tr("won't fit", "لا يتناسب"),
                };
                if is_ar() {
                    format!("{ar} · {tag}")
                } else {
                    format!("{en} · {tag}")
                }
            } else {
                ms("not installed — open Runtimes & Models", "غير مثبت — افتح البرامج والنماذج")
            }
        };
        let opts = vec![
            MenuOpt { label: "Z-Image-Turbo 6B".into(), hint: hint(ModelKind::ZImage, present[0], "fast · 8 steps", "سريع · 8 خطوات"), selected: app.model == ModelKind::ZImage, action: Action::SelectModel(ModelKind::ZImage), model: Some(ModelKind::ZImage) },
            MenuOpt { label: "Illustrious XL v17".into(), hint: hint(ModelKind::Illustrious, present[1], "anime · 28 steps", "أنمي · 28 خطوة"), selected: app.model == ModelKind::Illustrious, action: Action::SelectModel(ModelKind::Illustrious), model: Some(ModelKind::Illustrious) },
            MenuOpt { label: "Sana-Sprint 0.6B".into(), hint: hint(ModelKind::SanaSprint, present[2], "ultra fast · 2 steps", "فائق السرعة · خطوتان"), selected: app.model == ModelKind::SanaSprint, action: Action::SelectModel(ModelKind::SanaSprint), model: Some(ModelKind::SanaSprint) },
            MenuOpt { label: "NoobAI-XL v1.1".into(), hint: hint(ModelKind::NoobAI, present[3], "NSFW anime · 30 steps", "أنمي NSFW · 30 خطوة"), selected: app.model == ModelKind::NoobAI, action: Action::SelectModel(ModelKind::NoobAI), model: Some(ModelKind::NoobAI) },
        ];
        draw_menu(app, &ctx, "menu_model", app.menu_anchor, 430.0, opts, actions);
    }
    if app.menu == 2 {
        let opts = SIZES
            .iter()
            .enumerate()
            .map(|(i, (label, (w, h)))| MenuOpt { label: format!("{}  ·  {}×{}", label, w, h), hint: ms(if i == 0 { "square" } else if i == 1 { "landscape" } else { "portrait" }, if i == 0 { "مربع" } else if i == 1 { "عرضي" } else { "طولي" }), selected: app.size_idx == i, action: Action::SizePreset(i), model: None })
            .collect();
        draw_menu(app, &ctx, "menu_size", app.menu_anchor, 232.0, opts, actions);
    }
    if app.menu == 3 {
        let opts = vec![
            MenuOpt { label: tr("Fast", "سريع").to_string(), hint: ms("1 image · fewest steps · no helpers", "صورة واحدة · أقل خطوات · بلا مساعدات"), selected: app.gen_mode == GEN_FAST, action: Action::SelectGenMode(GEN_FAST), model: None },
            MenuOpt { label: tr("Normal", "عادي").to_string(), hint: ms("1 image · balanced steps · no helpers", "صورة واحدة · خطوات متوازنة · بلا مساعدات"), selected: app.gen_mode == GEN_NORMAL, action: Action::SelectGenMode(GEN_NORMAL), model: None },
            MenuOpt { label: tr("High quality", "جودة عالية").to_string(), hint: ms("more steps · best-of-3 & helpers if installed", "خطوات أكثر · أفضل 3 ومساعدات إن وُجدت"), selected: app.gen_mode == GEN_HIGH, action: Action::SelectGenMode(GEN_HIGH), model: None },
        ];
        draw_menu(app, &ctx, "menu_mode", app.menu_anchor, 392.0, opts, actions);
    }
}

// ------------------------------------------------------------------ command palette
fn command_list() -> Vec<(Cmd, String, &'static str)> {
    vec![
        (Cmd::NewSession, T(tr("New session", "جلسة جديدة")), "Ctrl N"),
        (Cmd::NewWorkspace, T(tr("New workspace", "مساحة عمل جديدة")), ""),
        (Cmd::ToggleSidebar, T(tr("Toggle sidebar", "إظهار/إخفاء الشريط الجانبي")), "Ctrl B"),
        (Cmd::SetModel(ModelKind::ZImage), T(tr("Model: Z-Image-Turbo 6B  ·  fast", "النموذج: Z-Image-Turbo 6B  ·  سريع")), ""),
        (Cmd::SetModel(ModelKind::Illustrious), T(tr("Model: Illustrious XL v17  ·  anime", "النموذج: Illustrious XL v17  ·  أنمي")), ""),
        (Cmd::SetModel(ModelKind::SanaSprint), T(tr("Model: Sana-Sprint 0.6B  ·  ultra fast", "النموذج: Sana-Sprint 0.6B  ·  فائق السرعة")), ""),
        (Cmd::SetModel(ModelKind::NoobAI), T(tr("Model: NoobAI-XL v1.1  ·  anime NSFW + tags", "النموذج: NoobAI-XL v1.1  ·  أنمي NSFW + وسوم")), ""),
        (Cmd::SetSize(0), T(tr("Size: 1:1  ·  1024×1024", "المقاس: 1:1  ·  1024×1024")), ""),
        (Cmd::SetSize(1), T(tr("Size: 16:9  ·  1344×768", "المقاس: 16:9  ·  1344×768")), ""),
        (Cmd::SetSize(2), T(tr("Size: 9:16  ·  768×1344", "المقاس: 9:16  ·  768×1344")), ""),
        (Cmd::OpenOutput, T(tr("Open workspace folder", "فتح مجلد مساحة العمل")), ""),
        (Cmd::ClearSession, T(tr("Clear current session", "تفريغ الجلسة الحالية")), ""),
        (Cmd::OpenSettings, T(tr("Settings", "الإعدادات")), ""),
        (Cmd::SetTheme(false), T(tr("Theme: Dark", "المظهر: داكن")), ""),
        (Cmd::SetTheme(true), T(tr("Theme: Light", "المظهر: فاتح")), ""),
        (Cmd::SetLang(false), T(tr("Language: English", "اللغة: الإنجليزية")), ""),
        (Cmd::SetLang(true), T(tr("Language: العربية", "اللغة: العربية")), ""),
        (Cmd::RestartComfy, T(tr("Restart ComfyUI server", "إعادة تشغيل خادم ComfyUI")), ""),
    ]
}

fn filtered_commands(query: &str) -> Vec<(Cmd, String, &'static str)> {
    let q = query.trim().to_lowercase();
    command_list().into_iter().filter(|(_, label, _)| q.is_empty() || label.to_lowercase().contains(&q)).collect()
}

fn draw_palette(app: &mut StudioApp, ctx: &egui::Context, actions: &mut Vec<Action>) {
    if !app.palette_open {
        return;
    }
    let rtl = is_ar();
    let screen = ctx.content_rect();
    let dim = anim_bool(ctx, egui::Id::new("palette_dim"), true, 0.14);
    ctx.layer_painter(egui::LayerId::new(egui::Order::Middle, egui::Id::new("palette_dim_layer"))).rect_filled(screen, CornerRadius::same(0), Color32::from_black_alpha((120.0 * dim) as u8));
    let cmds = filtered_commands(&app.palette_query);
    let sel = app.palette_sel.min(cmds.len().saturating_sub(1));
    egui::Area::new(egui::Id::new("palette_area"))
        .order(egui::Order::Foreground)
        .fixed_pos(egui::pos2(screen.center().x - 290.0, 96.0))
        .show(ctx, |ui| {
            ui.set_width(580.0);
            ui.multiply_opacity(dim);
            egui::Frame::default()
                .fill(rgb(20, 21, 24))
                .stroke(Stroke::new(1.0, c_border_hi()))
                .corner_radius(14)
                .inner_margin(Margin::same(10))
                .show(ui, |ui| {
                    if rtl {
                        let hw = ui.available_width();
                        ui.allocate_ui_with_layout(Vec2::new(hw, 34.0), Layout::right_to_left(Align::Center), |ui| {
                            paint_icon(ui.painter(), egui::pos2(ui.max_rect().right() - 4.0, ui.max_rect().top() + 17.0), IC_SEARCH, 14.0, c_muted());
                            let mut edit = egui::TextEdit::singleline(&mut app.palette_query)
                                .frame(egui::Frame::NONE)
                                .hint_text(RichText::new(T(tr("Type a command or search…", "اكتب أمرًا أو ابحث…"))).font(FontId::new(14.0, FontFamily::Monospace)).color(c_dim()))
                                .desired_width(f32::INFINITY)
                                .font(FontId::new(14.0, FontFamily::Monospace));
                            edit = edit.horizontal_align(egui::Align::RIGHT);
                            ui.add_space(20.0);
                            let r = ui.add(edit);
                            if app.palette_focus {
                                r.request_focus();
                                app.palette_focus = false;
                            }
                        });
                    } else {
                        ui.horizontal(|ui| {
                            paint_icon(ui.painter(), ui.max_rect().left_top() + Vec2::new(18.0, 17.0), IC_SEARCH, 14.0, c_muted());
                            ui.add_space(16.0);
                            let edit = egui::TextEdit::singleline(&mut app.palette_query)
                                .frame(egui::Frame::NONE)
                                .hint_text(RichText::new(tr("Type a command or search…", "اكتب أمرًا أو ابحث…")).font(FontId::new(14.0, FontFamily::Monospace)).color(c_dim()))
                                .desired_width(f32::INFINITY)
                                .font(FontId::new(14.0, FontFamily::Monospace));
                            let r = ui.add(edit);
                            if app.palette_focus {
                                r.request_focus();
                                app.palette_focus = false;
                            }
                        });
                    }
                    ui.add_space(2.0);
                    ui.separator();
                    ui.add_space(2.0);
                    if cmds.is_empty() {
                        ui.add_space(8.0);
                        ui.label(prop(T(tr("No commands match. Try “model”, “workspace”, “size”…", "لا توجد أوامر مطابقة. جرّب «نموذج» أو «مساحة» أو «مقاس»…")), 12.5, c_dim()));
                        ui.add_space(6.0);
                    }
                    for (i, (cmd, label, hint)) in cmds.iter().enumerate() {
                        let selected = i == sel;
                        let (rect, resp) = ui.allocate_exact_size(Vec2::new(ui.available_width(), 32.0), egui::Sense::click());
                        let resp = resp.on_hover_cursor(egui::CursorIcon::PointingHand);
                        let hovered = resp.hovered();
                        let p = ui.painter();
                        if selected || hovered {
                            p.rect_filled(rect, CornerRadius::same(8), if selected { c_accent_bg() } else { c_card_hi() });
                        }
                        let col = if selected { c_accent() } else if hovered { c_text() } else { lerp_color(c_muted(), c_text(), 0.4) };
                        if rtl {
                            if selected {
                                p.rect_filled(Rect::from_min_size(egui::pos2(rect.right() - 2.5, rect.top() + 7.0), Vec2::new(2.5, 18.0)), CornerRadius::same(2), c_accent());
                            }
                            p.text(egui::pos2(rect.right() - 14.0, rect.center().y), Align2::RIGHT_CENTER, label.clone(), FontId::new(12.5, FontFamily::Monospace), col);
                            if !hint.is_empty() {
                                p.text(egui::pos2(rect.left() + 10.0, rect.center().y), Align2::LEFT_CENTER, *hint, FontId::new(10.5, FontFamily::Monospace), c_dim());
                            }
                        } else {
                            if selected {
                                p.rect_filled(Rect::from_min_size(rect.left_top() + Vec2::new(0.0, 7.0), Vec2::new(2.5, 18.0)), CornerRadius::same(2), c_accent());
                            }
                            p.text(egui::pos2(rect.left() + 14.0, rect.center().y), Align2::LEFT_CENTER, label.clone(), FontId::new(12.5, FontFamily::Monospace), col);
                            if !hint.is_empty() {
                                p.text(egui::pos2(rect.right() - 10.0, rect.center().y), Align2::RIGHT_CENTER, *hint, FontId::new(10.5, FontFamily::Monospace), c_dim());
                            }
                        }
                        if resp.clicked() {
                            let c = cmd.clone();
                            actions.push(Action::ClosePalette);
                            actions.push(Action::RunCmd(c));
                        }
                    }
                    ui.add_space(4.0);
                    if rtl {
                        let fw = ui.available_width();
                        ui.allocate_ui_with_layout(Vec2::new(fw, 16.0), Layout::right_to_left(Align::Center), |ui| {
                            ui.add_space(4.0);
                            ui.label(mono("↑↓ تنقّل  ·  ↵ تشغيل  ·  esc إغلاق", 10.0, c_dim()));
                            ui.with_layout(Layout::left_to_right(Align::Center), |ui| {
                                ui.label(mono(format!("{}/{}", sel + 1, cmds.len().max(1)), 10.0, c_dim()));
                            });
                        });
                    } else {
                        ui.horizontal(|ui| {
                            ui.add_space(4.0);
                            ui.label(mono("↑↓ navigate", 10.0, c_dim()));
                            ui.add_space(6.0);
                            ui.label(mono("↵ run", 10.0, c_dim()));
                            ui.add_space(6.0);
                            ui.label(mono("esc close", 10.0, c_dim()));
                            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                                ui.label(mono(format!("{}/{}", sel + 1, cmds.len().max(1)), 10.0, c_dim()));
                            });
                        });
                    }
                });
        });
}

// ------------------------------------------------------------------ settings modal
fn toggle_switch(ui: &mut egui::Ui, on: &mut bool) -> egui::Response {
    let (rect, resp) = ui.allocate_exact_size(Vec2::new(36.0, 20.0), egui::Sense::click());
    let resp = resp.on_hover_cursor(egui::CursorIcon::PointingHand);
    let k = anim_bool(ui.ctx(), ui.id().with("toggle"), *on, 0.15);
    let p = ui.painter();
    let bg = lerp_color(rgb(52, 55, 60), c_accent(), k);
    p.rect_filled(rect, CornerRadius::same(10), bg);
    let cx = rect.left() + 10.0 + (rect.width() - 20.0) * k;
    p.circle_filled(egui::pos2(cx, rect.center().y), 7.0, rgb(20, 21, 23));
    if resp.clicked() {
        *on = !*on;
    }
    resp
}

fn setting_row(ui: &mut egui::Ui, label: &str, ctrl_w: f32, add: impl FnOnce(&mut egui::Ui)) {
    let rtl = is_ar();
    let txt = T(label);
    let w = ui.available_width();
    ui.allocate_ui_with_layout(Vec2::new(w, 28.0), if rtl { Layout::right_to_left(Align::Center) } else { Layout::left_to_right(Align::Center) }, |ui| {
        if !txt.is_empty() {
            ui.label(prop(txt, 14.0, c_text()));
        }
        let rem = ui.available_width();
        if rem > ctrl_w {
            ui.add_space(rem - ctrl_w);
        }
        ui.allocate_ui_with_layout(Vec2::new(ctrl_w.min(rem).max(1.0), 28.0), if rtl { Layout::left_to_right(Align::Center) } else { Layout::right_to_left(Align::Center) }, |ui| {
            add(ui);
        });
    });
}

fn setting_section(ui: &mut egui::Ui, label: &str) {
    let rtl = is_ar();
    let txt = T(label);
    let w = ui.available_width();
    ui.allocate_ui_with_layout(Vec2::new(w, 16.0), if rtl { Layout::right_to_left(Align::Center) } else { Layout::left_to_right(Align::Center) }, |ui| {
        ui.label(mono(txt, 10.5, c_dim()));
    });
}

fn word_wrap_lines(ui: &egui::Ui, text: &str, font: FontId, max_w: f32) -> Vec<String> {
    let mut lines: Vec<String> = Vec::new();
    for para in text.split('\n') {
        let mut cur = String::new();
        for word in para.split(' ').filter(|w| !w.is_empty()) {
            let cand = if cur.is_empty() { word.to_string() } else { format!("{cur} {word}") };
            let w = ui.fonts_mut(|f| f.layout_no_wrap(T(&cand), font.clone(), Color32::WHITE).size().x);
            if w > max_w && !cur.is_empty() {
                lines.push(std::mem::take(&mut cur));
                cur = word.to_string();
            } else {
                cur = cand;
            }
        }
        if !cur.is_empty() {
            lines.push(cur);
        }
    }
    lines
}

fn draw_settings(app: &mut StudioApp, ctx: &egui::Context, actions: &mut Vec<Action>) {
    if !app.settings_open {
        return;
    }
    let rtl = is_ar();
    let screen = ctx.content_rect();
    let k = anim_bool(ctx, egui::Id::new("settings_k"), true, 0.16);
    ctx.layer_painter(egui::LayerId::new(egui::Order::Middle, egui::Id::new("settings_dim_layer"))).rect_filled(screen, CornerRadius::same(0), Color32::from_black_alpha((130.0 * k) as u8));
    let _ = screen;
    egui::Area::new(egui::Id::new("settings_area"))
        .order(egui::Order::Foreground)
        .anchor(Align2::CENTER_CENTER, Vec2::ZERO)
        .show(ctx, |ui| {
            ui.set_width(620.0);
            ui.multiply_opacity(k);
            egui::Frame::default()
                .fill(rgb(18, 19, 22))
                .stroke(Stroke::new(1.0, c_border_hi()))
                .corner_radius(16)
                .inner_margin(Margin::same(20))
                .show(ui, |ui| {
                    // header
                    let hw = ui.available_width();
                    ui.allocate_ui_with_layout(Vec2::new(hw, 30.0), if rtl { Layout::right_to_left(Align::Center) } else { Layout::left_to_right(Align::Center) }, |ui| {
                        ui.label(RichText::new(T(tr("Settings", "الإعدادات"))).font(FontId::new(20.0, FontFamily::Proportional)).color(c_text()));
                        let rem = ui.available_width();
                        if rem > 30.0 {
                            ui.add_space(rem - 30.0);
                        }
                        if icon_button(ui, "settings_close", 28.0, false, IC_X).clicked() {
                            actions.push(Action::CloseSettings);
                        }
                    });
                    ui.add_space(8.0);
                    // ---- appearance & language ----
                    setting_section(ui, tr("APPEARANCE & LANGUAGE", "المظهر واللغة"));
                    ui.add_space(2.0);
                    setting_row(ui, tr("Appearance", "المظهر"), 150.0, |ui| {
                        let light = is_light();
                        let mut edit = |ui: &mut egui::Ui, label: String, sel: bool, target: bool| {
                            if ui.selectable_label(sel, RichText::new(label).font(FontId::new(12.0, FontFamily::Monospace)).color(if sel { c_accent() } else { c_muted() })).clicked() && !sel {
                                actions.push(Action::SetTheme(target));
                            }
                        };
                        if rtl {
                            edit(ui, T(tr("Dark", "داكن")), !light, false);
                            edit(ui, T(tr("Light", "فاتح")), light, true);
                        } else {
                            edit(ui, T(tr("Light", "فاتح")), light, true);
                            edit(ui, T(tr("Dark", "داكن")), !light, false);
                        }
                    });
                    setting_row(ui, tr("Language", "اللغة"), 166.0, |ui| {
                        let ar = is_ar();
                        let mut edit = |ui: &mut egui::Ui, label: String, sel: bool, target: bool| {
                            if ui.selectable_label(sel, RichText::new(label).font(FontId::new(12.0, FontFamily::Monospace)).color(if sel { c_accent() } else { c_muted() })).clicked() && !sel {
                                actions.push(Action::SetLang(target));
                            }
                        };
                        if rtl {
                            edit(ui, "English".into(), !ar, false);
                            edit(ui, "العربية".into(), ar, true);
                        } else {
                            edit(ui, "العربية".into(), ar, true);
                            edit(ui, "English".into(), !ar, false);
                        }
                    });
                    ui.add_space(8.0);
                    setting_section(ui, tr("DEFAULTS", "الافتراضيات"));
                    ui.add_space(2.0);
                    setting_row(ui, tr("Default model", "النموذج الافتراضي"), 380.0, |ui| {
                        ui.spacing_mut().item_spacing.x = 6.0;
                        for (mk, lbl) in [(ModelKind::Illustrious, "Illustrious"), (ModelKind::ZImage, "Z-Image"), (ModelKind::SanaSprint, "Sana-Sprint"), (ModelKind::NoobAI, "NoobAI-XL")] {
                            let sel = app.model == mk;
                            if ui.selectable_label(sel, RichText::new(lbl).font(FontId::new(12.0, FontFamily::Monospace)).color(if sel { c_accent() } else { c_muted() })).clicked() {
                                actions.push(Action::SelectModel(mk));
                            }
                        }
                    });
                    setting_row(ui, tr("Default size", "المقاس الافتراضي"), 190.0, |ui| {
                        for i in (0..SIZES.len()).rev() {
                            let sel = app.size_idx == i;
                            if ui.selectable_label(sel, RichText::new(SIZES[i].0).font(FontId::new(12.0, FontFamily::Monospace)).color(if sel { c_accent() } else { c_muted() })).clicked() {
                                actions.push(Action::SizePreset(i));
                            }
                        }
                    });
                    ui.add_space(8.0);
                    setting_section(ui, tr("BEHAVIOUR", "السلوك"));
                    ui.add_space(2.0);
                    setting_row(ui, tr("Animations", "الحركات والانتقالات"), 44.0, |ui| {
                        let mut on = app.animations;
                        if toggle_switch(ui, &mut on).changed() {
                            actions.push(Action::ToggleAnimations);
                        }
                    });
                    setting_row(ui, tr("Auto-scroll chat to newest", "التمرير التلقائي إلى الأحدث"), 44.0, |ui| {
                        let mut on = app.autoscroll;
                        if toggle_switch(ui, &mut on).changed() {
                            actions.push(Action::ToggleAutoscroll);
                        }
                    });
                    ui.add_space(8.0);
                    setting_section(ui, tr("COMFYUI BACKEND", "خادم ComfyUI"));
                    ui.add_space(2.0);
                    {
                        let (lbl, col) = if app.comfy_up {
                            (format!("● {}  ·  http://127.0.0.1:8188", tr("online", "متصل")), c_green())
                        } else if app.comfy_starting {
                            (format!("● {}", tr("starting…", "جارٍ التشغيل…")), c_amber())
                        } else {
                            (format!("● {}", tr("offline", "غير متصل")), c_red())
                        };
                        let restart_lbl = T(tr("restart comfyui", "إعادة تشغيل comfyui"));
                        let chip_w = ui.fonts_mut(|f| f.layout_no_wrap(restart_lbl.clone(), FontId::new(11.0, FontFamily::Monospace), c_muted()).size().x) + 34.0;
                        let w = ui.available_width();
                        ui.allocate_ui_with_layout(Vec2::new(w, 28.0), if rtl { Layout::right_to_left(Align::Center) } else { Layout::left_to_right(Align::Center) }, |ui| {
                            ui.label(mono(T(&lbl), 12.0, col));
                            let rem = ui.available_width();
                            if rem > chip_w {
                                ui.add_space(rem - chip_w);
                            }
                            if chip_button(ui, IC_REFRESH, &restart_lbl).clicked() {
                                actions.push(Action::RunCmd(Cmd::RestartComfy));
                            }
                        });
                    }
                    ui.add_space(8.0);
                    setting_section(ui, tr("MOBILE LINK · WI-FI ONLY", "ربط الموبايل · واي فاي فقط"));
                    ui.add_space(2.0);
                    let desc_font = FontId::new(12.3, FontFamily::Proportional);
                    let wrap_w = ui.available_width();
                    if MOBILE_SERVER_OK.load(Ordering::Relaxed) {
                        let line = T(&format!("● {}  http://{}:{}", tr("listening on", "يستمع على"), local_ip(), mobile_port()));
                        ui.label(mono(line, 12.0, c_green()));
                        let desc = tr("Open the OpenStudio Android app on the same Wi-Fi. It finds this PC automatically (UDP 45678) and connects right away.", "افتح تطبيق OpenStudio للأندرويد على نفس شبكة الواي فاي. سيجد هذا الحاسوب تلقائيًا (UDP 45678) ويتصل مباشرة.");
                        let lines = word_wrap_lines(ui, &desc, desc_font.clone(), wrap_w - 8.0);
                        let (rect, _) = ui.allocate_exact_size(Vec2::new(wrap_w, lines.len() as f32 * 17.0 + 2.0), egui::Sense::hover());
                        let p = ui.painter();
                        for (li, ln) in lines.iter().enumerate() {
                            let ly = rect.top() + li as f32 * 17.0 + 8.0;
                            if rtl {
                                p.text(egui::pos2(rect.right() - 2.0, ly), Align2::RIGHT_CENTER, T(ln), desc_font.clone(), c_muted());
                            } else {
                                p.text(egui::pos2(rect.left() + 2.0, ly), Align2::LEFT_CENTER, ln.clone(), desc_font.clone(), c_muted());
                            }
                        }
                    } else {
                        ui.label(mono(T(tr("● LAN server failed to start (port 8765 in use?)", "● تعذّر تشغيل خادم الشبكة المحلية (المنفذ 8765 مستخدم؟)")), 12.0, c_red()));
                    }
                    ui.add_space(8.0);
                    setting_section(ui, tr("LIBRARY", "المكتبة"));
                    ui.add_space(2.0);
                    {
                        let path_txt = T(&library_dir().display().to_string());
                        let open_lbl = T(tr("open folder", "فتح المجلد"));
                        let chip_w = ui.fonts_mut(|f| f.layout_no_wrap(open_lbl.clone(), FontId::new(11.0, FontFamily::Monospace), c_muted()).size().x) + 34.0;
                        let w = ui.available_width();
                        ui.allocate_ui_with_layout(Vec2::new(w, 28.0), if rtl { Layout::right_to_left(Align::Center) } else { Layout::left_to_right(Align::Center) }, |ui| {
                            ui.label(mono(path_txt, 12.0, c_muted()));
                            let rem = ui.available_width();
                            if rem > chip_w {
                                ui.add_space(rem - chip_w);
                            }
                            if chip_button(ui, IC_FOLDER_OPEN, &open_lbl).clicked() {
                                actions.push(Action::OpenLibraryFolder);
                            }
                        });
                    }
                    ui.add_space(8.0);
                    setting_section(ui, tr("AI STUDIO", "AI Studio"));
                    ui.add_space(2.0);
                    setting_row(ui, tr("Assistant tools", "Assistant tools"), 150.0, |ui| {
                        if chip_button(ui, IC_FOLDER_OPEN, tr("Open AI Studio", "Open AI Studio")).clicked() {
                            actions.push(Action::OpenAi);
                        }
                    });
                    ui.add_space(8.0);
                    setting_section(ui, tr("ABOUT", "حول"));
                    ui.add_space(2.0);
                    let about_en = format!("OpenStudio v{APP_VERSION} - 100% Rust (egui / eframe) - Created by themdc (mdc385 · Xoventic). Models: Z-Image-Turbo 6B, Illustrious XL v17, Sana-Sprint 0.6B and NoobAI-XL v1.1 (download them in Runtimes & Models). Local LAN server on port 8765 for the Android app. Free to use with credit - see LICENSE.");
                    let about_ar = format!("OpenStudio v{APP_VERSION} - Rust بالكامل (egui / eframe) - من تطوير themdc (mdc385 · Xoventic). النماذج: Z-Image-Turbo 6B و Illustrious XL v17 و Sana-Sprint 0.6B و NoobAI-XL v1.1 (نزّلها من البرامج والنماذج). خادم شبكة محلية على المنفذ 8765 لتطبيق الأندرويد. مجاني للاستخدام مع ذكر المصدر - راجع LICENSE.");
                    let about = if is_ar() { about_ar } else { about_en };
                    let lines = word_wrap_lines(ui, &about, desc_font.clone(), wrap_w - 8.0);
                    let (rect, _) = ui.allocate_exact_size(Vec2::new(wrap_w, lines.len() as f32 * 17.0 + 4.0), egui::Sense::hover());
                    let p = ui.painter();
                    for (li, ln) in lines.iter().enumerate() {
                        let ly = rect.top() + li as f32 * 17.0 + 8.0;
                        if rtl {
                            p.text(egui::pos2(rect.right() - 2.0, ly), Align2::RIGHT_CENTER, T(ln), desc_font.clone(), c_muted());
                        } else {
                            p.text(egui::pos2(rect.left() + 2.0, ly), Align2::LEFT_CENTER, ln.clone(), desc_font.clone(), c_muted());
                        }
                    }
                });
        });
}

// ------------------------------------------------------------------ new workspace dialog
fn draw_ws_dialog(app: &mut StudioApp, ctx: &egui::Context, actions: &mut Vec<Action>) {
    if !app.ws_dialog_open {
        return;
    }
    let rtl = is_ar();
    let screen = ctx.content_rect();
    let dim = anim_bool(ctx, egui::Id::new("ws_dim"), true, 0.14);
    ctx.layer_painter(egui::LayerId::new(egui::Order::Middle, egui::Id::new("ws_dim_layer"))).rect_filled(screen, CornerRadius::same(0), Color32::from_black_alpha((120.0 * dim) as u8));
    egui::Area::new(egui::Id::new("ws_dialog_area"))
        .order(egui::Order::Foreground)
        .fixed_pos(egui::pos2(screen.center().x - 210.0, screen.center().y - 100.0))
        .show(ctx, |ui| {
            ui.set_width(420.0);
            ui.multiply_opacity(dim);
            egui::Frame::default()
                .fill(rgb(18, 19, 22))
                .stroke(Stroke::new(1.0, c_border_hi()))
                .corner_radius(14)
                .inner_margin(Margin::same(18))
                .show(ui, |ui| {
                    ui.label(RichText::new(T(tr("New workspace", "مساحة عمل جديدة"))).font(FontId::new(17.0, FontFamily::Proportional)).color(c_text()));
                    ui.add_space(2.0);
            ui.label(prop(T(tr("Creates a folder under OpenStudio\\data\\workspaces\\ where this workspace's images are saved.", "ينشئ مجلدًا داخل OpenStudio\\data\\workspaces\\ حيث تُحفظ صور مساحة العمل هذه.")), 12.0, c_muted()));
                    ui.add_space(6.0);
                    let mut edit = egui::TextEdit::singleline(&mut app.ws_name)
                        .frame(egui::Frame::default().fill(rgb(20, 22, 25)).stroke(Stroke::new(1.0, c_border())).corner_radius(8).inner_margin(Margin::symmetric(10, 8)))
                        .hint_text(RichText::new(T(tr("workspace name…  e.g. thumbnails", "اسم مساحة العمل…  مثال: thumbnails"))).font(FontId::new(13.5, FontFamily::Proportional)).color(c_dim()))
                        .desired_width(f32::INFINITY)
                        .font(FontId::new(13.5, FontFamily::Proportional));
                    if rtl {
                        edit = edit.horizontal_align(egui::Align::RIGHT);
                    }
                    let r = ui.add(edit);
                    if app.ws_focus {
                        r.request_focus();
                        app.ws_focus = false;
                    }
                    let enter = r.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter));
                    ui.add_space(8.0);
                    let create_lbl = T(tr("Create workspace", "إنشاء مساحة العمل"));
                    let cancel_lbl = T(tr("cancel", "إلغاء"));
                    let btn_layout = if rtl { Layout::left_to_right(Align::Center) } else { Layout::right_to_left(Align::Center) };
                    ui.with_layout(btn_layout, |ui| {
                        let create_btn = egui::Button::new(mono(create_lbl, 12.0, rgb(20, 14, 6))).fill(c_accent()).stroke(Stroke::new(1.0, c_accent())).corner_radius(8).min_size(Vec2::new(0.0, 30.0));
                        if ui.add(create_btn).clicked() || enter {
                            actions.push(Action::CreateWorkspace(app.ws_name.clone()));
                        }
                        ui.add_space(6.0);
                        if ghost_button(ui, &cancel_lbl).clicked() {
                            actions.push(Action::CancelWorkspaceDialog);
                        }
                    });
                });
        });
}

// ------------------------------------------------------------------ toasts
fn draw_toasts(app: &mut StudioApp, ctx: &egui::Context) {
    let screen = ctx.content_rect();
    let rtl = is_ar();
    let mut y = screen.bottom() - 150.0;
    for (i, toast) in app.toasts.iter().enumerate().rev() {
        let age = toast.born.elapsed().as_secs_f32();
        let k_in = (age / 0.22).clamp(0.0, 1.0);
        let k_out = ((3.0 - age) / 0.35).clamp(0.0, 1.0);
        let a = ease_out(k_in) * k_out;
        if a <= 0.01 {
            continue;
        }
        let slide = (1.0 - ease_out(k_in)) * 24.0;
        let px = if rtl { screen.left() + 20.0 - slide } else { screen.right() - 320.0 + slide };
        egui::Area::new(egui::Id::new(("toast", i, toast.born.elapsed().as_millis() / 500)))
            .order(egui::Order::Tooltip)
            .fixed_pos(egui::pos2(px, y - (i as f32) * 42.0))
            .show(ctx, |ui| {
                ui.multiply_opacity(a);
                egui::Frame::default()
                    .fill(rgb(26, 28, 32))
                    .stroke(Stroke::new(1.0, c_border_hi()))
                    .corner_radius(10)
                    .inner_margin(Margin::symmetric(12, 8))
                    .show(ui, |ui| {
                        let layout = if rtl { Layout::right_to_left(Align::Center) } else { Layout::left_to_right(Align::Center) };
                        ui.with_layout(layout, |ui| {
                            ui.label(icon(IC_CIRCLE_CHECK, 13.0, c_accent()));
                            ui.label(mono(T(&toast.text), 11.5, c_text()));
                        });
                    });
            });
    }
    // expire
    app.toasts.retain(|t| t.born.elapsed().as_secs_f32() < 3.1);
}

// ------------------------------------------------------------------ eframe update
impl eframe::App for StudioApp {
    fn ui(&mut self, root_ui: &mut egui::Ui, _frame: &mut eframe::Frame) {
        let ctx = root_ui.ctx().clone();
        let ctx = &ctx;
        ANIMS.store(self.animations, Ordering::Relaxed);
        {
            static ROUNDED: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);
            if !ROUNDED.load(Ordering::Relaxed) && apply_rounded_corners() {
                ROUNDED.store(true, Ordering::Relaxed);
            }
        }
        window_resize_edges(ctx);
        self.poll_events(ctx);
        self.poll_library(ctx);
        let has_pending = self.busy;
        let remote_busy = gen_busy_any() && !self.busy;
        let anim_busy = anim_running() || anim_any_download() || col_running();
        if has_pending || remote_busy || anim_busy || self.gpu_open || self.lora_open || self.anim_open || self.col_open || self.menu != 0 || self.palette_open || self.settings_open || self.ws_dialog_open || self.sidebar_open || self.library_open || self.lib_viewer.is_some() || self.share_open || self.pin_open || self.power_open || self.mgr_open {
            ctx.request_repaint_after(Duration::from_millis(if has_pending || remote_busy || anim_busy { 60 } else { 120 }));
        }
        // downloads / update check: keep the progress bars alive
        if mgr_any_active() || ai_installing() || anim_any_download() || anim_running() || col_running() || self.ai_open {
            ctx.request_repaint_after(Duration::from_millis(140));
        }
        // keyboard shortcuts
        let (ctrl_b, ctrl_n, esc, arrow_l, arrow_r) = ctx.input(|i| {
            let ctrl = i.modifiers.command;
            (
                ctrl && i.key_pressed(egui::Key::B),
                ctrl && i.key_pressed(egui::Key::N),
                i.key_pressed(egui::Key::Escape),
                i.key_pressed(egui::Key::ArrowLeft),
                i.key_pressed(egui::Key::ArrowRight),
            )
        });
        let mut actions: Vec<Action> = Vec::new();
        if ctrl_b {
            actions.push(Action::ToggleSidebar);
        }
        if ctrl_n {
            actions.push(Action::NewSession);
        }
        if self.lib_viewer.is_some() && !self.share_open && !self.pin_open && (arrow_l || arrow_r) {
            if let Some(cur) = self.lib_viewer {
                let order = self.lib_nav_order();
                if let Some(pos) = order.iter().position(|&x| x == cur) {
                    if let Some(next) = lib_step(self, &order, pos, if arrow_l { -1 } else { 1 }) {
                        self.lib_viewer = Some(next);
                        self.lib_copied = None;
                        self.lib_delete_confirm = false;
                    }
                }
            }
        }
        if esc {
            if self.power_open {
                self.power_open = false;
            } else if self.pin_open {
                self.pin_open = false;
                self.pin_input.clear();
                self.pin_error = false;
            } else if self.share_open {
                self.share_open = false;
            } else if self.ai_open {
                self.ai_open = false;
            } else if self.mgr_open {
                self.mgr_open = false;
            } else if self.lora_open {
                self.lora_open = false;
            } else if self.gpu_open {
                self.gpu_open = false;
            } else if self.rename_open {
                actions.push(Action::CancelRename);
            } else if self.chat_menu.is_some() {
                self.chat_menu = None;
                self.chat_menu_confirm = false;
            } else if self.menu != 0 {
                self.menu = 0;
            } else if self.lib_viewer.is_some() {
                self.lib_viewer = None;
                self.lib_delete_confirm = false;
            } else if self.palette_open {
                actions.push(Action::ClosePalette);
            } else if self.settings_open {
                actions.push(Action::CloseSettings);
            } else if self.ws_dialog_open {
                actions.push(Action::CancelWorkspaceDialog);
            }
        }

        // ---- top bar (doubles as the borderless window title bar) ----
        egui::Panel::top("topbar")
            .frame(egui::Frame::default().fill(c_panel()).inner_margin(Margin::same(0)))
            .exact_size(44.0)
            .show(root_ui, |ui| {
                draw_top_bar(self, ui, &mut actions);
            });

        // ---- sidebar ----
        let sb_anim = anim_bool(ctx, egui::Id::new("sidebar_anim"), self.sidebar_open, 0.15);
        let sb_w = 292.0 * sb_anim;
        if sb_w > 2.0 {
            let side_panel = if is_ar() { egui::Panel::right("sidebar") } else { egui::Panel::left("sidebar") };
            side_panel
                .resizable(false)
                .exact_size(sb_w)
                .frame(egui::Frame::default().fill(c_panel()))
                .show(root_ui, |ui| {
                    if sb_anim > 0.92 {
                        ui.multiply_opacity((sb_anim - 0.92) / 0.08);
                        draw_sidebar(self, ui, &mut actions, sb_w);
                    }
                });
        }

        // ---- composer (bottom) ----
        if !self.library_open && !self.anim_open && !self.col_open {
        egui::Panel::bottom("composer_panel")
            .frame(egui::Frame::default().fill(c_bg()).inner_margin(Margin { left: 0, right: 0, top: 10, bottom: 12 }))
            .show(root_ui, |ui| {
                let total = ui.available_width();
                let col = (total - 28.0).min(1000.0);
                let pad = ((total - col) * 0.5).max(14.0);
                let tt = ui.ctx().input(|i| i.time);
                ui.horizontal(|ui| {
                    ui.add_space(pad);
                    ui.vertical(|ui| {
                        ui.set_width(col);
                        // clear "ComfyUI is loading in the background" banner; creating is gated until online
                        if !self.comfy_up {
                            let el = self.comfy_wait_since.map(|t| t.elapsed().as_secs_f32()).unwrap_or(0.0);
                            let starting = self.comfy_starting || el < 4.0;
                            let pulse = 0.45 + 0.55 * ((tt * 4.0).sin() as f32).abs();
                            egui::Frame::default()
                                .fill(rgb(28, 22, 14))
                                .stroke(Stroke::new(1.0, c_accent_soft()))
                                .corner_radius(10)
                                .inner_margin(Margin::symmetric(12, 8))
                                .show(ui, |ui| {
                                    ui.set_width(col - 24.0);
                                    ui.horizontal(|ui| {
                                        ui.spacing_mut().item_spacing.x = 8.0;
                                        ui.label(icon(IC_LOADER, 15.0, c_accent().gamma_multiply(pulse)));
                                        let msg = if STOP_SERVERS.load(Ordering::SeqCst) {
                                            if is_ar() { "تم إيقاف الخوادم وتفريغ كارت الشاشة — أعد تشغيل التطبيق للعودة.".to_string() } else { "Servers stopped & GPU freed — restart the app to generate again.".to_string() }
                                        } else if starting {
                                            if is_ar() { format!("جارٍ تشغيل ComfyUI في الخلفية…  {:.0} ث  ·  سيُفتح زر الإنشاء تلقائيًا عند الجاهزية", el) } else { format!("starting ComfyUI in the background…  {:.0}s  ·  the Create button unlocks automatically when it's ready", el) }
                                        } else if is_ar() {
                                            "ComfyUI غير متصل — تتم إعادة المحاولة في الخلفية…  سيُفتح زر الإنشاء عند عودته".to_string()
                                        } else {
                                            "ComfyUI is offline — retrying in the background…  the Create button unlocks when it's back".to_string()
                                        };
                                        ui.label(mono(T(&msg), 12.0, rgb(232, 202, 162)));
                                    });
                                });
                            ui.add_space(10.0);
                        }
                        draw_composer(self, ui, &mut actions, col);
                    });
                });
            });
        }

        // ---- central: tabs + chat  (or the full library) ----
        egui::CentralPanel::default()
            .frame(egui::Frame::default().fill(c_bg()).inner_margin(Margin { left: 0, right: 0, top: 0, bottom: 0 }))
            .show(root_ui, |ui| {
                if self.col_open {
                    draw_col_view(self, ui, &mut actions, ctx);
                    return;
                }
                if self.anim_open {
                    draw_anim_view(self, ui, &mut actions, ctx);
                    return;
                }
                if self.library_open {
                    draw_library(self, ui, &mut actions, ctx);
                    return;
                }
                let total = ui.available_width();
                let col = (total - 28.0).min(1000.0);
                let pad = ((total - col) * 0.5).max(14.0);
                if let Some(sid) = self.active_sid() {
                    let item_count = self.sessions.get(&sid).map(|s| s.items.len()).unwrap_or(0);
                    let body_h = ui.available_height();
                    let inner_w = col.max(120.0);
                    egui::ScrollArea::vertical()
                        .id_salt(("chatscroll", sid))
                        .auto_shrink([false, false])
                        .stick_to_bottom(self.autoscroll)
                        .show(ui, |ui| {
                            // Explicit width-bounded column: egui's right-to-left layouts otherwise drift past
                            // the panel's right edge (under the sidebar) when the window is narrow.
                            ui.horizontal(|ui| {
                                ui.add_space(pad);
                                ui.allocate_ui_with_layout(Vec2::new(inner_w, 0.0), Layout::top_down(Align::Min), |ui| {
                                    if item_count == 0 {
                                        draw_empty_state(self, ui, &mut actions, inner_w, body_h);
                                    } else {
                                        ui.add_space(12.0);
                                        draw_messages(self, ui, &mut actions, sid, inner_w);
                                    }
                                    ui.add_space(18.0);
                                });
                            });
                        });
                } else {
                    // no conversation open — centered empty state in the middle of the body
                    let rtl = is_ar();
                    let area = ui.max_rect();
                    let content_h = 210.0_f32;
                    let top_y = area.top() + ((area.height() - content_h) * 0.5).max(16.0);
                    let cx = area.center().x;
                    let p = ui.painter().clone();
                    // icon tile
                    let tile = Rect::from_center_size(egui::pos2(cx, top_y + 36.0), Vec2::splat(72.0));
                    p.rect_filled(tile, CornerRadius::same(22), c_card());
                    p.rect_stroke(tile, CornerRadius::same(22), Stroke::new(1.0, c_border()), egui::StrokeKind::Inside);
                    paint_icon(&p, tile.center(), IC_MSGSQ, 28.0, c_accent());
                    // title
                    let title = T(tr("No conversation open", "لا توجد محادثة مفتوحة"));
                    p.text(egui::pos2(cx, top_y + 100.0), Align2::CENTER_CENTER, title, FontId::new(20.0, FontFamily::Proportional), c_text());
                    // subtitle
                    let sub = T(tr("Start a new chat — or pick a saved conversation from the sidebar.", "ابدأ محادثة جديدة — أو اختر محادثة محفوظة من الشريط الجانبي."));
                    p.text(egui::pos2(cx, top_y + 132.0), Align2::CENTER_CENTER, sub, FontId::new(12.0, FontFamily::Monospace), c_muted());
                    // accent pill button with a real icon + label centered as one group
                    let lbl = T(tr("New chat", "محادثة جديدة"));
                    let font = FontId::new(13.0, FontFamily::Monospace);
                    let tw = ui.fonts_mut(|f| f.layout_no_wrap(lbl.clone(), font.clone(), Color32::WHITE).size().x);
                    let bw = tw + 16.0 + 7.0 + 44.0;
                    let brect = Rect::from_center_size(egui::pos2(cx, top_y + 186.0), Vec2::new(bw, 38.0));
                    let resp = ui.interact(brect, ui.id().with("empty_newchat"), egui::Sense::click()).on_hover_cursor(egui::CursorIcon::PointingHand);
                    let hv = anim_bool(ui.ctx(), "empty_newchat_hv", resp.hovered(), 0.12);
                    let fg = rgb(20, 14, 6);
                    p.rect_filled(brect, CornerRadius::same(19), lerp_color(c_accent(), rgb(255, 190, 110), hv));
                    let group_w = 16.0 + 7.0 + tw;
                    let gx = cx - group_w * 0.5;
                    if rtl {
                        paint_icon(&p, egui::pos2(gx + tw + 7.0 + 8.0, brect.center().y), IC_PLUS, 15.0, fg);
                        p.text(egui::pos2(gx + tw, brect.center().y), Align2::RIGHT_CENTER, lbl, font.clone(), fg);
                    } else {
                        paint_icon(&p, egui::pos2(gx + 8.0, brect.center().y), IC_PLUS, 15.0, fg);
                        p.text(egui::pos2(gx + 16.0 + 7.0, brect.center().y), Align2::LEFT_CENTER, lbl, font.clone(), fg);
                    }
                    if resp.clicked() {
                        actions.push(Action::NewSession);
                    }
                }
            });

        // ---- overlays ----
        draw_settings(self, ctx, &mut actions);
        draw_lib_viewer(self, ctx, &mut actions);
        draw_share_dialog(self, ctx, &mut actions);
        draw_pin_dialog(self, ctx, &mut actions);
        draw_power_card(self, ctx, &mut actions);
        draw_chat_menu(self, ctx, &mut actions);
        draw_rename_dialog(self, ctx, &mut actions);
        draw_gpu_popup(self, ctx, &mut actions);
        draw_lora_popup(self, ctx, &mut actions);
        draw_mgr_popup(self, ctx, &mut actions);
        draw_ai_window(self, ctx);

        // ---- apply actions ----
        for a in actions {
            match a {
                Action::Submit => self.submit(ctx),
                Action::Stop => {
                    if self.busy {
                        self.stop_pc_generation();
                    }
                }
                Action::StopAny => {
                    if self.busy {
                        self.stop_pc_generation();
                    } else if let Some((owner, _)) = vram_active() {
                        match owner {
                            VramOwnerKind::Animation => {
                                GEN_CANCEL.store(true, Ordering::SeqCst);
                                thread::spawn(|| {
                                    let _ = ureq::post(&format!("{COMFY_URL}/interrupt")).call();
                                });
                                log_model_event(ms("animation stopped", "تم إيقاف الأنيميشن"));
                                self.toast(ms("animation stopped", "تم إيقاف الأنيميشن"));
                            }
                            VramOwnerKind::Image(m) => {
                                if col_running() {
                                    GEN_CANCEL.store(true, Ordering::SeqCst);
                                    thread::spawn(|| {
                                        let _ = ureq::post(&format!("{COMFY_URL}/interrupt")).call();
                                    });
                                    log_model_event(ms("collection stopped", "تم إيقاف المجموعة"));
                                    self.toast(ms("collection stopped", "تم إيقاف المجموعة"));
                                    continue;
                                }
                                // phone / remote job: cancel every unfinished phone job and interrupt the GPU work
                                let mut any = false;
                                if let Ok(all) = jobs().lock() {
                                    for j in all.iter() {
                                        if let Ok(mut st) = j.state.lock() {
                                            if !st.done {
                                                st.canceled = true;
                                                any = true;
                                            }
                                        }
                                    }
                                }
                                if any {
                                    GEN_CANCEL.store(true, Ordering::SeqCst);
                                    thread::spawn(|| {
                                        let _ = ureq::post(&format!("{COMFY_URL}/interrupt")).call();
                                    });
                                    if m == ModelKind::SanaSprint {
                                        // SANA runs in its own worker: stop it so the VRAM is released and the job ends
                                        thread::spawn(stop_sana_worker);
                                    }
                                    log_model_event(ms("generation stopped", "تم إيقاف التوليد"));
                                    self.toast(ms("generation stopped", "تم إيقاف التوليد"));
                                }
                            }
                        }
                    }
                }
                Action::SelectModel(m) => {
                    self.menu = 0;
                    self.set_model_checked(m);
                }
                Action::SizePreset(i) => {
                    self.size_idx = i.min(SIZES.len() - 1);
                    self.menu = 0;
                }
                Action::SelectGenMode(m) => {
                    let m = m.min(GEN_HIGH);
                    self.menu = 0;
                    self.gen_mode = m;
                    GEN_MODE.store(m, Ordering::Relaxed);
                    save_ui_prefs();
                    let hint = match m {
                        GEN_FAST => tr("1 image · fewest steps · no helper models", "صورة واحدة · أقل عدد خطوات · بدون نماذج مساعدة"),
                        GEN_HIGH => tr("best quality · more steps · helpers if installed", "أفضل جودة · خطوات أكثر · النماذج المساعدة إن وُجدت"),
                        _ => tr("1 image · balanced steps · no helper models", "صورة واحدة · خطوات متوازنة · بدون نماذج مساعدة"),
                    };
                    self.toast(T(&format!("{}  ·  {}", gen_mode_label(m), hint)));
                }
                Action::LoraClose => self.lora_open = false,
                Action::LoraSetEnabled(file, on) => {
                    let mut list = load_loras();
                    let mut msg: Option<String> = None;
                    if let Some(l) = list.iter_mut().find(|l| l.file == file) {
                        l.enabled = on;
                        msg = Some(if on {
                            if is_ar() { format!("سيُحقن {} في الأوامر القادمة", l.name) } else { format!("{} will be injected into the next prompts", l.name) }
                        } else if is_ar() {
                            format!("تم إيقاف حقن {}", l.name)
                        } else {
                            format!("{} is no longer injected", l.name)
                        });
                    }
                    if let Some(msg) = msg {
                        save_loras(&list);
                        self.toast(msg);
                    }
                }
                Action::LoraSetStrength(file, strength) => {
                    let mut list = load_loras();
                    if let Some(l) = list.iter_mut().find(|l| l.file == file) {
                        l.strength = strength.clamp(0.0, 1.5);
                        l.clip_strength = l.strength;
                        save_loras(&list);
                    }
                }
                Action::LoraRemove(file) => {
                    let mut list = load_loras();
                    if list.iter().any(|l| l.file == file) {
                        let _ = std::fs::remove_file(loras_pc_dir().join(&file));
                        list.retain(|l| l.file != file);
                        save_loras(&list);
                        self.toast(ms("LoRA removed", "تم حذف الـ LoRA"));
                    }
                }
                Action::LoraDownload { url, triggers, strength } => {
                    if url.trim().is_empty() {
                        self.toast(ms("Paste a direct LoRA download link first (.safetensors)", "الصق رابط تنزيل مباشر للـ LoRA أولًا (.safetensors)"));
                    } else {
                        start_lora_download(url.trim().to_string(), triggers, strength, &mut self.lora_url, &mut self.lora_triggers);
                        self.toast(ms("Downloading LoRA… it will be injected automatically once ready", "جارٍ تنزيل الـ LoRA… سيُحقن تلقائيًا فور الجاهزية"));
                    }
                }
                Action::NewSession => {
                    self.library_open = false;
                    self.anim_open = false;
                    self.col_open = false;
                    self.new_session(true);
                }
                Action::SelectTab(pos) => {
                    self.library_open = false;
                    self.anim_open = false;
                    self.col_open = false;
                    if pos < self.tabs.len() {
                        self.active_tab = pos;
                    }
                }
                Action::CloseTab(pos) => self.close_tab(pos),
                Action::OpenSessionTab(sid) => {
                    self.library_open = false;
                    self.anim_open = false;
                    self.col_open = false;
                    if let Some(pos) = self.tabs.iter().position(|t| *t == sid) {
                        self.active_tab = pos;
                    } else {
                        self.tabs.push(sid);
                        self.active_tab = self.tabs.len() - 1;
                    }
                }
                Action::CloseSession(sid) => {
                    if self.busy {
                        continue;
                    }
                    if let Some(pos) = self.tabs.iter().position(|t| *t == sid) {
                        self.close_tab(pos);
                    }
                    self.sessions.remove(&sid);
                    for ws in &mut self.workspaces {
                        ws.sessions.retain(|s| *s != sid);
                    }
                }
                Action::SelectWorkspace(ws) => self.select_workspace(ws),
                Action::NewWorkspaceDialog => {
                    self.ws_dialog_open = true;
                    self.ws_name.clear();
                    self.ws_focus = true;
                }
                Action::CreateWorkspace(name) => {
                    self.ws_dialog_open = false;
                    self.create_workspace(&name);
                }
                Action::CancelWorkspaceDialog => self.ws_dialog_open = false,
                Action::ToggleSidebar => self.sidebar_open = !self.sidebar_open,
                Action::OpenPalette => {
                    self.palette_open = true;
                    self.palette_query.clear();
                    self.palette_sel = 0;
                    self.palette_focus = true;
                }
                Action::ClosePalette => {
                    self.palette_open = false;
                }
                Action::RunCmd(c) => self.run_cmd(c, ctx),
                Action::OpenSettings => self.settings_open = true,
            Action::OpenAi => {
                self.settings_open = false;
                self.ai_open = true;
            }
                Action::CloseSettings => self.settings_open = false,
                Action::ToggleAnimations => {
                    self.animations = !self.animations;
                }
                Action::ToggleAutoscroll => {
                    self.autoscroll = !self.autoscroll;
                }
                Action::SetTheme(light) => {
                    LIGHT.store(light, Ordering::Relaxed);
                    style(ctx);
                    save_ui_prefs();
                    self.toast(if light { ms("Light theme on", "تم تفعيل الوضع الفاتح") } else { ms("Dark theme on", "تم تفعيل الوضع الداكن") });
                }
                Action::SetLang(arabic) => {
                    ARABIC.store(arabic, Ordering::Relaxed);
                    style(ctx);
                    save_ui_prefs();
                    self.suggestions = compute_suggestions();
                    self.toast(if arabic { "تم تفعيل اللغة العربية".to_string() } else { "Language: English".to_string() });
                }
                Action::ClearSession(sid) => {
                    if !self.busy {
                        if let Some(s) = self.sessions.get_mut(&sid) {
                            s.items.clear();
                            s.title = "New chat".into();
                        }
                        self.write_session(sid);
                    }
                }
                Action::Regenerate(sid, idx) => {
                    if self.busy {
                        continue;
                    }
                    if ACTIVE_GEN.compare_exchange(false, true, Ordering::SeqCst, Ordering::SeqCst).is_err() {
                        self.toast(ms("PC is busy generating another image — wait for it to finish", "الحاسوب مشغول بإنشاء صورة أخرى — انتظر حتى تنتهي"));
                        continue;
                    }
                    let prev = match self.sessions.get(&sid).and_then(|s| s.items.get(idx)) {
                        Some(ChatItem::Asst(m)) => Some((m.prompt.clone(), m.model, m.width, m.height)),
                        _ => None,
                    };
                    if let Some((prompt, model, width, height)) = prev {
                        let mut gp = GenParams::new(prompt, model, width, height, new_seed());
                        gp.mode = self.gen_mode;
                        gp.quality = self.gen_mode == GEN_HIGH;
                        self.start_generation(sid, gp, ctx);
                    } else {
                        ACTIVE_GEN.store(false, Ordering::SeqCst);
                    }
                }
                Action::OpenFolder(path) => {
                    let _ = Command::new("explorer.exe").arg(format!("/select,{}", path)).spawn();
                }
                Action::OpenCol => {
                    self.col_open = true;
                    self.anim_open = false;
                    self.library_open = false;
                    self.lib_viewer = None;
                    self.menu = 0;
                    self.gpu_open = false;
                    self.lora_open = false;
                    ctx.request_repaint();
                }
                Action::ColImport => match col_import(self.col_char, self.col_count, ctx) {
                    Ok(()) => {}
                    Err(e) => self.toast(e),
                },
                Action::ColStop => {
                    GEN_CANCEL.store(true, Ordering::SeqCst);
                }
                Action::ColOpen(p) => open_path_default(&p),
                Action::ColDelete(p) => {
                    let _ = std::fs::remove_file(&p);
                    self.col_tex.remove(&PathBuf::from(&p));
                }
                Action::ColOpenFolder => {
                    let idx = self.col_char.min(COL_CHARS.len() - 1);
                    let d = col_dir(COL_CHARS[idx].slug);
                    let _ = std::fs::create_dir_all(&d);
                    let _ = Command::new("explorer.exe").arg(&d).spawn();
                }
                Action::OpenAnim => {
                    self.anim_open = true;
                    self.library_open = false;
                    self.col_open = false;
                    self.lib_viewer = None;
                    self.menu = 0;
                    self.gpu_open = false;
                    self.lora_open = false;
                    ctx.request_repaint();
                }
                Action::AnimPickImage { open_view } => {
                    if let Some(p) = pick_anim_image_file() {
                        self.anim_input = Some(p);
                        self.anim_input_tex = None;
                        if open_view {
                            self.anim_open = true;
                            self.library_open = false;
                            self.menu = 0;
                        }
                        self.toast(ms("Picture attached — describe the motion and press Generate animation", "تم إرفاق الصورة — صف الحركة واضغط إنشاء الأنيميشن"));
                    }
                }
                Action::AnimClearImage => {
                    self.anim_input = None;
                    self.anim_input_tex = None;
                }
                Action::AnimDownload(i) => start_anim_download(i),
                Action::AnimDownloadAll => {
                    let missing = anim_missing();
                    if missing.is_empty() {
                        self.toast(ms("Animation model files are already downloaded", "ملفات نموذج الأنيميشن منزّلة بالفعل"));
                    } else {
                        for i in missing {
                            start_anim_download(i);
                        }
                        self.toast(ms("Downloading the animation model files… (~12.2 GB, resumable)", "جارٍ تنزيل ملفات نموذج الأنيميشن… (~12.2 GB، قابل للاستكمال)"));
                    }
                }
                Action::AnimRemove(i) => {
                    if remove_anim_file(i) {
                        self.toast(ms("Removed", "تم الحذف"));
                    } else {
                        self.toast(ms("Cannot remove a model file while an animation is running", "لا يمكن حذف ملف نموذج أثناء تشغيل أنيميشن"));
                    }
                }
                Action::AnimGenerate => match start_animation_job(&self.input, self.anim_input.clone(), self.anim_dur, self.anim_size_idx, self.gen_mode, ctx) {
                    Ok(()) => {
                        // keep the start picture attached so the user can tweak the prompt / duration and run again
                        log_model_event(format!("{} · {}s · {}", ANIM_MODEL_TITLE, self.anim_dur, tr("animation started", "بدأ إنشاء الأنيميشن")));
                    }
                    Err(e) => self.toast(e),
                },
                Action::AnimPlayClip(p) => open_path_default(&p),
                Action::AnimShowClip(p) => show_in_folder(&p),
                Action::AnimDeleteClip(p) => {
                    let path = PathBuf::from(&p);
                    let _ = std::fs::remove_file(&path);
                    let _ = std::fs::remove_file(path.with_extension("json"));
                }
                Action::AnimOpenFolder => {
                    let d = anim_clips_dir();
                    let _ = std::fs::create_dir_all(&d);
                    let _ = Command::new("explorer.exe").arg(&d).spawn();
                }
                Action::OpenLibrary => {
                    self.anim_open = false;
                    self.col_open = false;
                    self.library_open = true;
                    self.lib_viewer = None;
                    self.lib_filter_model = 0;
                    self.lib_query.clear();
                    self.lib_copied = None;
                    self.lib_delete_confirm = false;
                    self.lib_files = scan_library();
                }
                Action::OpenLibraryFolder => {
                    open_folder_path(&library_dir());
                }
                Action::SaveSession(sid) => {
                    self.save_session_now(sid);
                }
                Action::RenameSession(sid, name) => {
                    if let Some(s) = self.sessions.get_mut(&sid) {
                        s.title = name;
                    }
                    self.write_session(sid);
                }
                Action::ShareImage { path, prompt, w, h } => {
                    if path_is_nsfw(&path) && !self.nsfw_unlocked {
                        self.pin_open = true;
                        self.pin_input.clear();
                        self.pin_focus = true;
                        self.pin_error = false;
                    } else {
                        self.share_open = true;
                        self.share_with_prompt = false;
                        self.share_path = path;
                        self.share_prompt = prompt;
                        self.share_w = w;
                        self.share_h = h;
                        self.share_copied_at = None;
                        self.share_status = None;
                    }
                }
                Action::ClosePowerCard => {
                    self.power_open = false;
                }
                Action::StopServers => {
                    self.power_open = false;
                    self.comfy_up = false;
                    self.comfy_starting = false;
                    power_action(1);
                }
                Action::ShutdownPc => {
                    self.power_open = false;
                    power_action(2);
                }
                Action::AskPin => {
                    self.pin_open = true;
                    self.pin_input.clear();
                    self.pin_focus = true;
                    self.pin_error = false;
                }
                Action::ToggleNsfw { path, on } => {
                    set_lib_nsfw(&path, on);
                    self.lib_files = scan_library();
                    if on {
                        if self.lib_viewer.is_some() {
                            self.lib_viewer = None;
                        }
                        if self.share_open && self.share_path == path {
                            self.share_open = false;
                        }
                    }
                }
                Action::CancelRename => {
                    self.rename_open = false;
                    self.rename_text.clear();
                }
                Action::DeleteSavedSession(sid) => {
                    self.delete_saved_chat(sid);
                }
                Action::Toast(t) => self.toast(t),
            }
        }
    }
}

// ------------------------------------------------------------------ library (all generated images)
fn library_dir() -> PathBuf {
    let base = std::env::var("USERPROFILE").map(PathBuf::from).unwrap_or_else(|_| PathBuf::from(r"C:\Users"));
    base.join("Pictures").join("Library")
}
fn ensure_library_dir() -> PathBuf {
    let d = library_dir();
    let _ = std::fs::create_dir_all(&d);
    d
}
fn open_folder_path(dir: &PathBuf) {
    let _ = std::fs::create_dir_all(dir);
    let _ = Command::new("explorer.exe").arg(dir).spawn();
}
fn reveal_in_explorer(path: &str) {
    let _ = Command::new("explorer.exe").arg(format!("/select,{}", path)).spawn();
}
/// Copy any older outputs (from the pre-library workspaces / output folders) into Pictures\Library once.
fn migrate_old_outputs() {
    let lib = ensure_library_dir();
    let mut dirs: Vec<PathBuf> = vec![output_dir()];
    if let Ok(rd) = std::fs::read_dir(workspaces_dir()) {
        for e in rd.flatten() {
            let p = e.path();
            if p.is_dir() {
                dirs.push(p);
            }
        }
    }
    for d in dirs {
        if let Ok(rd) = std::fs::read_dir(&d) {
            for e in rd.flatten() {
                let p = e.path();
                if !p.is_file() {
                    continue;
                }
                let ext = p.extension().and_then(|x| x.to_str()).unwrap_or("").to_ascii_lowercase();
                if ext != "png" {
                    continue;
                }
                if let Some(name) = p.file_name() {
                    let dst = lib.join(name);
                    if !dst.exists() {
                        let _ = std::fs::copy(&p, &dst);
                    }
                }
            }
        }
    }
}

#[derive(Clone, Default)]
struct LibMeta {
    prompt: String,
    model: String,
    model_key: String,
    width: u32,
    height: u32,
    seed: u64,
    created: u64,
    nsfw: bool,
}
const NSFW_CODE: &str = "385";
/// True when the image's sidecar JSON is flagged NSFW.
fn path_is_nsfw(path: &str) -> bool {
    std::fs::read_to_string(PathBuf::from(path).with_extension("json"))
        .ok()
        .and_then(|txt| serde_json::from_str::<serde_json::Value>(&txt).ok())
        .and_then(|v| v.get("nsfw").and_then(|x| x.as_bool()))
        .unwrap_or(false)
}
/// Persist (or clear) the NSFW flag in the image's sidecar JSON.
fn set_lib_nsfw(path: &str, on: bool) {
    let jp = PathBuf::from(path).with_extension("json");
    let mut v = std::fs::read_to_string(&jp)
        .ok()
        .and_then(|t| serde_json::from_str::<serde_json::Value>(&t).ok())
        .unwrap_or_else(|| json!({}));
    if let Some(o) = v.as_object_mut() {
        o.insert("nsfw".to_string(), json!(on));
    }
    let _ = std::fs::write(&jp, v.to_string());
}
fn read_lib_meta(path: &PathBuf) -> Option<LibMeta> {
    let txt = std::fs::read_to_string(path.with_extension("json")).ok()?;
    let v: serde_json::Value = serde_json::from_str(&txt).ok()?;
    Some(LibMeta {
        prompt: v.get("prompt").and_then(|x| x.as_str()).unwrap_or("").to_string(),
        model: v.get("model").and_then(|x| x.as_str()).unwrap_or("").to_string(),
        model_key: v.get("model_key").and_then(|x| x.as_str()).unwrap_or("").to_string(),
        width: v.get("width").and_then(|x| x.as_u64()).unwrap_or(0) as u32,
        height: v.get("height").and_then(|x| x.as_u64()).unwrap_or(0) as u32,
        seed: v.get("seed").and_then(|x| x.as_u64()).unwrap_or(0),
        created: v.get("created").and_then(|x| x.as_u64()).unwrap_or(0),
        nsfw: v.get("nsfw").and_then(|x| x.as_bool()).unwrap_or(false),
    })
}

#[derive(Clone)]
struct LibItem {
    path: PathBuf,
    name: String,
    w: u32,
    h: u32,
    mtime: u64,
    meta: Option<LibMeta>,
}
fn scan_library() -> Vec<LibItem> {
    let dir = ensure_library_dir();
    let mut items: Vec<LibItem> = Vec::new();
    if let Ok(rd) = std::fs::read_dir(&dir) {
        for e in rd.flatten() {
            let p = e.path();
            if !p.is_file() {
                continue;
            }
            let ext = p.extension().and_then(|x| x.to_str()).unwrap_or("").to_ascii_lowercase();
            if ext != "png" {
                continue;
            }
            let (w, h) = image::image_dimensions(&p).unwrap_or((1024, 1024));
            let mtime = e
                .metadata()
                .ok()
                .and_then(|m| m.modified().ok())
                .and_then(|t| t.duration_since(UNIX_EPOCH).ok())
                .map(|d| d.as_millis() as u64)
                .unwrap_or(0);
            let name = p.file_name().map(|s| s.to_string_lossy().to_string()).unwrap_or_default();
            let meta = read_lib_meta(&p);
            items.push(LibItem { path: p, name, w: w.max(1), h: h.max(1), mtime, meta });
        }
    }
    // newest first
    items.sort_by(|a, b| b.mtime.cmp(&a.mtime).then(b.name.cmp(&a.name)));
    items
}

struct LibReq {
    path: PathBuf,
    max_side: u32,
}
struct LibRes {
    path: PathBuf,
    max_side: u32,
    img: Option<(Vec<u8>, usize, usize)>,
}
/// Background decoder: thumbnails (max_side = 480) and full-res copies (max_side = 0) never block the UI thread.
fn lib_loader(rx: Receiver<LibReq>, tx: Sender<LibRes>) {
    while let Ok(req) = rx.recv() {
        let img = image::open(&req.path).ok().map(|im| {
            let im = if req.max_side > 0 && (im.width() > req.max_side || im.height() > req.max_side) {
                im.resize(req.max_side, req.max_side, image::imageops::FilterType::Triangle)
            } else {
                im
            };
            let rgba = im.to_rgba8();
            (rgba.as_raw().clone(), rgba.width() as usize, rgba.height() as usize)
        });
        let _ = tx.send(LibRes { path: req.path, max_side: req.max_side, img });
    }
}

fn lib_request_tex(
    ctx: &egui::Context,
    tex: &HashMap<(PathBuf, u32), egui::TextureHandle>,
    pending: &mut HashMap<(PathBuf, u32), Instant>,
    failed: &std::collections::HashSet<(PathBuf, u32)>,
    req_tx: &Sender<LibReq>,
    path: &PathBuf,
    max_side: u32,
) -> Option<egui::TextureHandle> {
    let key = (path.clone(), max_side);
    if let Some(t) = tex.get(&key) {
        return Some(t.clone());
    }
    if failed.contains(&key) {
        return None;
    }
    let send = match pending.get(&key) {
        None => true,
        Some(t0) => t0.elapsed() > Duration::from_secs(12),
    };
    if send {
        pending.insert(key, Instant::now());
        let _ = req_tx.send(LibReq { path: path.clone(), max_side });
    }
    ctx.request_repaint_after(Duration::from_millis(130));
    None
}

fn pill_size(ui: &egui::Ui, glyph: Option<&str>, label: &str, h: f32) -> Vec2 {
    let font = FontId::new(12.0, FontFamily::Monospace);
    let tw = ui.fonts_mut(|f| f.layout_no_wrap(label.to_string(), font, c_text()).size().x);
    let w = tw + if glyph.is_some() { 28.0 + 14.0 } else { 28.0 };
    Vec2::new(w.ceil(), h)
}

/// Rounded capsule button used in the library header and image viewer.
fn pill_button(ui: &mut egui::Ui, rect: Rect, id: impl std::hash::Hash + Copy + std::fmt::Debug, glyph: Option<&str>, label: &str, primary: bool) -> egui::Response {
    let resp = ui.interact(rect, ui.id().with(id), egui::Sense::click()).on_hover_cursor(egui::CursorIcon::PointingHand);
    let hv = anim_bool(ui.ctx(), ui.id().with(("pillhv", id)), resp.hovered(), 0.12);
    let p = ui.painter();
    let base = if primary { c_accent() } else { rgb(20, 22, 25) };
    let hov = if primary { rgb(255, 190, 110) } else { c_card_hi() };
    let rad = CornerRadius::same((rect.height() * 0.5) as u8);
    p.rect_filled(rect, rad, lerp_color(base, hov, hv));
    let stroke = if primary { c_accent() } else { lerp_color(c_border(), c_border_hi(), hv) };
    p.rect_stroke(rect, rad, Stroke::new(1.0, stroke), egui::StrokeKind::Inside);
    let fg = if primary { rgb(20, 14, 6) } else { lerp_color(c_muted(), c_text(), hv) };
    let rtl = is_ar();
    let font = FontId::new(12.0, FontFamily::Monospace);
    if let Some(g) = glyph {
        let gx = if rtl { rect.right() - 16.0 } else { rect.left() + 16.0 };
        paint_icon(p, egui::pos2(gx, rect.center().y), g, 13.0, fg);
    }
    let has_g = glyph.is_some();
    if rtl {
        let x = if has_g { rect.right() - 28.0 } else { rect.right() - 14.0 };
        p.text(egui::pos2(x, rect.center().y), Align2::RIGHT_CENTER, label, font, fg);
    } else {
        let x = if has_g { rect.left() + 28.0 } else { rect.left() + 14.0 };
        p.text(egui::pos2(x, rect.center().y), Align2::LEFT_CENTER, label, font, fg);
    }
    resp
}

/// Does a library item pass the current model filter (0 = all, 1..3 = model) and search query?
fn lib_matches(it: &LibItem, filter: u8, q: &str) -> bool {
    if filter != 0 {
        let key = it.meta.as_ref().map(|m| m.model_key.as_str()).unwrap_or("");
        let short = it.meta.as_ref().map(|m| m.model.as_str()).unwrap_or("");
        let ok = if !key.is_empty() {
            match filter {
                1 => key == ModelKind::ZImage.key(),
                2 => key == ModelKind::Illustrious.key(),
                3 => key == ModelKind::SanaSprint.key(),
                4 => key == ModelKind::NoobAI.key(),
                _ => true,
            }
        } else {
            // older sidecars without model_key: fall back to the display name
            match filter {
                1 => short.contains("Z-Image"),
                2 => short.contains("Illustrious"),
                3 => short.contains("Sana"),
                4 => short.contains("NoobAI"),
                _ => true,
            }
        };
        if !ok {
            return false;
        }
    }
    if q.is_empty() {
        return true;
    }
    let prompt = it.meta.as_ref().map(|m| m.prompt.as_str()).unwrap_or("");
    let model = it.meta.as_ref().map(|m| m.model.as_str()).unwrap_or("");
    let hay = format!("{prompt} {model} {}", it.name).to_lowercase();
    hay.contains(q)
}

/// Step through the viewer order (dir = -1 / +1) skipping NSFW-locked items.
fn lib_step(app: &StudioApp, order: &[usize], pos: usize, dir: isize) -> Option<usize> {
    let n = order.len();
    if n == 0 {
        return None;
    }
    let mut p = pos as isize;
    for _ in 0..n {
        p = (p + dir).rem_euclid(n as isize);
        let cand = order[p as usize];
        if cand < app.lib_files.len() && !app.lib_item_locked(cand) {
            return Some(cand);
        }
    }
    None
}

/// Danger-coloured capsule button (Recycle Bin delete in the image viewer).
fn danger_pill_button(ui: &mut egui::Ui, rect: Rect, id: impl std::hash::Hash + Copy + std::fmt::Debug, glyph: Option<&str>, label: &str) -> egui::Response {
    let resp = ui.interact(rect, ui.id().with(id), egui::Sense::click()).on_hover_cursor(egui::CursorIcon::PointingHand);
    let hv = anim_bool(ui.ctx(), ui.id().with(("dangerpill", id)), resp.hovered(), 0.12);
    let p = ui.painter();
    let rad = CornerRadius::same((rect.height() * 0.5) as u8);
    let base = Color32::from_rgba_unmultiplied(120, 44, 44, 70);
    let hov = rgb(124, 52, 52);
    p.rect_filled(rect, rad, lerp_color(base, hov, hv));
    p.rect_stroke(rect, rad, Stroke::new(1.0, lerp_color(rgb(112, 58, 58), c_red(), hv)), egui::StrokeKind::Inside);
    let fg = lerp_color(c_red(), rgb(255, 222, 222), hv);
    let rtl = is_ar();
    let font = FontId::new(12.0, FontFamily::Monospace);
    if let Some(g) = glyph {
        let gx = if rtl { rect.right() - 16.0 } else { rect.left() + 16.0 };
        paint_icon(p, egui::pos2(gx, rect.center().y), g, 13.0, fg);
    }
    let x = if rtl {
        if glyph.is_some() { rect.right() - 28.0 } else { rect.right() - 14.0 }
    } else if glyph.is_some() {
        rect.left() + 28.0
    } else {
        rect.left() + 14.0
    };
    p.text(egui::pos2(x, rect.center().y), if rtl { Align2::RIGHT_CENTER } else { Align2::LEFT_CENTER }, label, font, fg);
    resp
}

fn draw_library(app: &mut StudioApp, ui: &mut egui::Ui, actions: &mut Vec<Action>, ctx: &egui::Context) {
    let rtl = is_ar();
    let t = ctx.input(|i| i.time);
    let full = ui.max_rect();
    ui.painter().rect_filled(full, CornerRadius::same(0), c_bg());
    let pad_x = 22.0_f32;
    let header_h = 68.0_f32;
    let bar_h = 46.0_f32;
    let header = Rect::from_min_max(full.min, egui::pos2(full.right(), full.top() + header_h));
    let toolbar = Rect::from_min_max(egui::pos2(full.left(), header.bottom()), egui::pos2(full.right(), header.bottom() + bar_h));
    let p = ui.painter().clone();

    // ---- filter / sort / search state ----
    let total = app.lib_files.len();
    let mut counts = [0usize; 4];
    for it in &app.lib_files {
        let key = it.meta.as_ref().map(|m| m.model_key.as_str()).unwrap_or("");
        let short = it.meta.as_ref().map(|m| m.model.as_str()).unwrap_or("");
        let keys = [ModelKind::ZImage.key(), ModelKind::Illustrious.key(), ModelKind::SanaSprint.key(), ModelKind::NoobAI.key()];
        let names = ["Z-Image", "Illustrious", "Sana", "NoobAI"];
        for i in 0..4 {
            if key == keys[i] || (key.is_empty() && short.contains(names[i])) {
                counts[i] += 1;
            }
        }
    }
    let query = app.lib_query.trim().to_lowercase();
    let filter = app.lib_filter_model;
    let mut shown: Vec<usize> = (0..total).filter(|&i| lib_matches(&app.lib_files[i], filter, &query)).collect();
    if app.lib_sort_old {
        shown.reverse();
    }
    let n_shown = shown.len();
    app.lib_view_list = shown.clone();

    // ---- header text ----
    let title = T(tr("Library", "المكتبة"));
    let count_txt = if is_ar() {
        format!("{total} صورة")
    } else if total == 1 {
        "1 image".to_string()
    } else {
        format!("{total} images")
    };
    let sub_raw = if n_shown != total {
        if is_ar() {
            format!("عرض {n_shown} من {count_txt} · {}", library_dir().display())
        } else {
            format!("showing {n_shown} of {total} · {}", library_dir().display())
        }
    } else {
        format!("{count_txt} · {}", library_dir().display())
    };
    let subtitle = T(&sub_raw);
    if rtl {
        p.text(egui::pos2(header.right() - pad_x, header.top() + 25.0), Align2::RIGHT_CENTER, title, FontId::new(20.0, FontFamily::Proportional), c_text());
        p.text(egui::pos2(header.right() - pad_x, header.top() + 47.0), Align2::RIGHT_CENTER, subtitle, FontId::new(11.0, FontFamily::Monospace), c_dim());
    } else {
        p.text(egui::pos2(header.left() + pad_x, header.top() + 25.0), Align2::LEFT_CENTER, title, FontId::new(20.0, FontFamily::Proportional), c_text());
        p.text(egui::pos2(header.left() + pad_x, header.top() + 47.0), Align2::LEFT_CENTER, subtitle, FontId::new(11.0, FontFamily::Monospace), c_dim());
    }
    // ---- header buttons (open folder + refresh, plus re-lock when NSFW is unlocked) on the opposite side ----
    let open_lbl = T(tr("Open folder", "فتح المجلد"));
    let psz = pill_size(ui, Some(IC_FOLDER_OPEN), &open_lbl, 32.0);
    let by = header.top() + (header_h - 32.0) * 0.5;
    let has_nsfw = app.lib_files.iter().any(|it| it.meta.as_ref().map(|m| m.nsfw).unwrap_or(false));
    let show_relock = has_nsfw && app.nsfw_unlocked;
    let lock_lbl = T(tr("Lock NSFW", "قفل NSFW"));
    let lsz = pill_size(ui, Some(IC_LOCK), &lock_lbl, 32.0);
    let (open_rect, refresh_rect, lock_rect) = if rtl {
        let rr = Rect::from_min_size(egui::pos2(header.left() + pad_x, by), Vec2::splat(32.0));
        let mut x = rr.right() + 8.0;
        let lr = if show_relock {
            let r = Rect::from_min_size(egui::pos2(x, by), lsz);
            x = r.right() + 8.0;
            Some(r)
        } else {
            None
        };
        let or = Rect::from_min_size(egui::pos2(x, by), psz);
        (or, rr, lr)
    } else {
        let rr = Rect::from_min_size(egui::pos2(header.right() - pad_x - 32.0, by), Vec2::splat(32.0));
        let mut x = rr.left() - 8.0;
        let lr = if show_relock {
            let r = Rect::from_min_size(egui::pos2(x - lsz.x, by), lsz);
            x = r.left() - 8.0;
            Some(r)
        } else {
            None
        };
        let or = Rect::from_min_size(egui::pos2(x - psz.x, by), psz);
        (or, rr, lr)
    };
    if pill_button(ui, refresh_rect, "lib_refresh", Some(IC_REFRESH), "", false).clicked() {
        app.lib_files = scan_library();
        app.lib_delete_confirm = false;
        app.lib_copied = None;
    }
    if pill_button(ui, open_rect, "lib_open_folder", Some(IC_FOLDER_OPEN), &open_lbl, false).clicked() {
        actions.push(Action::OpenLibraryFolder);
    }
    if let Some(lr) = lock_rect {
        if pill_button(ui, lr, "lib_relock", Some(IC_LOCK), &lock_lbl, false).clicked() {
            app.nsfw_unlocked = false;
            app.lib_viewer = None;
            app.share_open = false;
        }
    }

    // ---- toolbar: filter chips · search · sort ----
    p.rect_filled(toolbar, CornerRadius::same(0), rgb(13, 14, 16));
    p.line_segment([egui::pos2(full.left(), header.bottom() - 0.5), egui::pos2(full.right(), header.bottom() - 0.5)], Stroke::new(1.0, c_border()));
    p.line_segment([egui::pos2(full.left(), toolbar.bottom() - 0.5), egui::pos2(full.right(), toolbar.bottom() - 0.5)], Stroke::new(1.0, c_border()));
    let cy = toolbar.center().y;
    let chip_font = FontId::new(11.0, FontFamily::Name(Arc::from("sans-medium")));
    let mut chips: Vec<(u8, String)> = vec![(0, format!("{} {}", tr("All", "الكل"), total))];
    for (i, nm) in ["Z-Image", "Illustrious", "Sana", "NoobAI"].iter().enumerate() {
        if counts[i] > 0 {
            chips.push(((i + 1) as u8, format!("{nm} {}", counts[i])));
        }
    }
    let mut cx = if rtl { toolbar.right() - pad_x } else { toolbar.left() + pad_x };
    for (code, label) in &chips {
        let tw = ui.fonts_mut(|f| f.layout_no_wrap(T(label), chip_font.clone(), c_text()).size().x);
        let w = tw + 24.0;
        let rect = Rect::from_min_size(egui::pos2(if rtl { cx - w } else { cx }, cy - 14.0), Vec2::new(w, 28.0));
        let resp = ui
            .interact(rect, ui.id().with(("libchip", *code)), egui::Sense::click())
            .on_hover_cursor(egui::CursorIcon::PointingHand);
        let hv = anim_bool(ctx, ("libchip_hv", *code), resp.hovered(), 0.1);
        let active = filter == *code;
        let (bg, bd, fg) = if active {
            (c_accent_bg(), c_accent_soft(), c_accent())
        } else {
            (lerp_color(rgb(18, 20, 23), c_card_hi(), hv), lerp_color(c_border(), c_border_hi(), hv), lerp_color(c_muted(), c_text(), hv))
        };
        p.rect_filled(rect, CornerRadius::same(14), bg);
        p.rect_stroke(rect, CornerRadius::same(14), Stroke::new(1.0, bd), egui::StrokeKind::Inside);
        p.text(rect.center(), Align2::CENTER_CENTER, T(label), chip_font.clone(), fg);
        if resp.clicked() {
            app.lib_filter_model = *code;
        }
        cx = if rtl { rect.left() - 6.0 } else { rect.right() + 6.0 };
    }
    // sort toggle on the far end
    let sort_label = if app.lib_sort_old { tr("Oldest first", "الأقدم أولًا") } else { tr("Newest first", "الأحدث أولًا") };
    let sort_tw = ui.fonts_mut(|f| f.layout_no_wrap(T(sort_label), chip_font.clone(), c_text()).size().x);
    let sort_w = sort_tw + 24.0 + 16.0;
    let sort_rect = Rect::from_min_size(
        egui::pos2(if rtl { toolbar.left() + pad_x } else { toolbar.right() - pad_x - sort_w }, cy - 14.0),
        Vec2::new(sort_w, 28.0),
    );
    let sresp = ui
        .interact(sort_rect, ui.id().with("libsort"), egui::Sense::click())
        .on_hover_cursor(egui::CursorIcon::PointingHand)
        .on_hover_text(T(tr("Toggle order", "تبديل الترتيب")));
    let shv = anim_bool(ctx, "libsort_hv", sresp.hovered(), 0.1);
    p.rect_filled(sort_rect, CornerRadius::same(14), lerp_color(rgb(18, 20, 23), c_card_hi(), shv));
    p.rect_stroke(sort_rect, CornerRadius::same(14), Stroke::new(1.0, lerp_color(c_border(), c_border_hi(), shv)), egui::StrokeKind::Inside);
    let sfg = lerp_color(c_muted(), c_text(), shv);
    if rtl {
        paint_icon(&p, egui::pos2(sort_rect.right() - 14.0, cy), IC_CHEVRON_DOWN, 12.0, c_muted());
        p.text(egui::pos2(sort_rect.right() - 24.0, cy), Align2::RIGHT_CENTER, T(sort_label), chip_font.clone(), sfg);
    } else {
        paint_icon(&p, egui::pos2(sort_rect.left() + 14.0, cy), IC_CHEVRON_DOWN, 12.0, c_muted());
        p.text(egui::pos2(sort_rect.left() + 24.0, cy), Align2::LEFT_CENTER, T(sort_label), chip_font.clone(), sfg);
    }
    if sresp.clicked() {
        app.lib_sort_old = !app.lib_sort_old;
    }
    // search box fills the space between the chips and the sort pill
    let (sx_left, sx_right) = if rtl {
        (sort_rect.right() + 6.0, cx + 6.0)
    } else {
        (cx + 2.0, sort_rect.left() - 6.0)
    };
    let search_w = (sx_right - sx_left).min(240.0);
    let active_search = !app.lib_query.is_empty();
    if search_w >= 96.0 {
        let sr = Rect::from_min_size(egui::pos2(if rtl { sx_right - search_w } else { sx_left }, cy - 15.0), Vec2::new(search_w, 30.0));
        p.rect_filled(sr, CornerRadius::same(15), rgb(9, 10, 12));
        let icon_x = if rtl { sr.right() - 15.0 } else { sr.left() + 15.0 };
        paint_icon(&p, egui::pos2(icon_x, cy), IC_SEARCH, 13.0, c_muted());
        let side_pad = if active_search { 26.0 } else { 10.0 };
        let (tr_x, tr_w) = if rtl {
            (sr.left() + side_pad, search_w - side_pad - 28.0)
        } else {
            (sr.left() + 28.0, search_w - 28.0 - side_pad)
        };
        let tr_rect = Rect::from_min_size(egui::pos2(tr_x, sr.top() + 6.0), Vec2::new(tr_w.max(10.0), 18.0));
        let hint_s = T(tr("Search prompts…", "ابحث في الأوصاف…"));
        let mut ed = egui::TextEdit::singleline(&mut app.lib_query)
            .frame(egui::Frame::NONE)
            .hint_text(RichText::new(hint_s).font(FontId::new(11.5, FontFamily::Proportional)).color(c_dim()))
            .desired_width(f32::INFINITY)
            .font(FontId::new(12.0, FontFamily::Proportional))
            .text_color(c_text());
        if rtl {
            ed = ed.horizontal_align(egui::Align::RIGHT);
        }
        let er = ui.put(tr_rect, ed);
        let focused = er.has_focus();
        p.rect_stroke(
            sr,
            CornerRadius::same(15),
            Stroke::new(1.0, if focused { c_accent_soft() } else if active_search { c_border_hi() } else { c_border() }),
            egui::StrokeKind::Inside,
        );
        if active_search {
            let clr_rect = Rect::from_center_size(egui::pos2(if rtl { sr.left() + 15.0 } else { sr.right() - 15.0 }, cy), Vec2::splat(20.0));
            let cresp = ui
                .interact(clr_rect, ui.id().with("libsearch_clear"), egui::Sense::click())
                .on_hover_cursor(egui::CursorIcon::PointingHand);
            p.circle_filled(clr_rect.center(), 8.5, if cresp.hovered() { c_border_hi() } else { rgb(34, 37, 42) });
            paint_icon(&p, clr_rect.center(), IC_X, 10.0, c_muted());
            if cresp.clicked() {
                app.lib_query.clear();
            }
        }
    }
    // reserve the header + toolbar strip so the scroll area starts right below it
    ui.allocate_rect(Rect::from_min_max(full.min, egui::pos2(full.right(), toolbar.bottom() + 1.0)), egui::Sense::hover());

    // ---- empty states ----
    if app.lib_files.is_empty() {
        let area = Rect::from_min_max(egui::pos2(full.left(), toolbar.bottom()), full.max);
        let c = area.center();
        let p = ui.painter();
        paint_icon(p, egui::pos2(c.x, c.y - 44.0), IC_IMAGES, 42.0, c_dim());
        p.text(egui::pos2(c.x, c.y + 8.0), Align2::CENTER_CENTER, T(tr("No images yet", "لا توجد صور بعد")), FontId::new(16.0, FontFamily::Proportional), c_muted());
        p.text(egui::pos2(c.x, c.y + 34.0), Align2::CENTER_CENTER, T(tr("Every image you create is saved here automatically — in real aspect ratio.", "تُحفظ هنا كل صورة تنشئها تلقائيًا — بنسبة أبعادها الحقيقية.")), FontId::new(12.5, FontFamily::Proportional), c_dim());
        return;
    }
    if shown.is_empty() {
        let area = Rect::from_min_max(egui::pos2(full.left(), toolbar.bottom()), full.max);
        let c = area.center();
        let p = ui.painter().clone();
        paint_icon(&p, egui::pos2(c.x, c.y - 44.0), IC_SEARCH, 38.0, c_dim());
        p.text(egui::pos2(c.x, c.y + 4.0), Align2::CENTER_CENTER, T(tr("No images match your search", "لا توجد صور تطابق البحث")), FontId::new(16.0, FontFamily::Proportional), c_muted());
        p.text(egui::pos2(c.x, c.y + 30.0), Align2::CENTER_CENTER, T(tr("Try another word or clear the filters.", "جرّب كلمة أخرى أو امسح عوامل التصفية.")), FontId::new(12.5, FontFamily::Proportional), c_dim());
        let lbl = T(tr("Clear filters", "مسح التصفية"));
        let psz = pill_size(ui, Some(IC_X), &lbl, 32.0);
        let prect = Rect::from_center_size(egui::pos2(c.x, c.y + 78.0), psz);
        if pill_button(ui, prect, "lib_clear_filters", Some(IC_X), &lbl, false).clicked() {
            app.lib_query.clear();
            app.lib_filter_model = 0;
        }
        return;
    }

    // ---- justified rows grid (ChatGPT-like gallery, real aspect ratios) ----
    let avail_w = (full.width() - pad_x * 2.0).max(120.0);
    let gap = 10.0_f32;
    let target_h = 250.0_f32;
    let mut rows: Vec<(Vec<usize>, f32)> = Vec::new();
    let mut cur: Vec<usize> = Vec::new();
    let mut aspect_sum = 0.0_f32;
    for &idx in &shown {
        let it = &app.lib_files[idx];
        let a = it.w as f32 / it.h.max(1) as f32;
        cur.push(idx);
        aspect_sum += a;
        let n = cur.len() as f32;
        let row_h = (avail_w - gap * (n - 1.0)) / aspect_sum;
        if row_h <= target_h {
            rows.push((std::mem::take(&mut cur), row_h.clamp(120.0, target_h + 70.0)));
            aspect_sum = 0.0;
        }
    }
    if !cur.is_empty() {
        let n = cur.len() as f32;
        let row_h = ((avail_w - gap * (n - 1.0)) / aspect_sum).min(target_h).max(120.0);
        rows.push((cur, row_h));
    }
    let total_h: f32 = rows.iter().map(|r| r.1).sum::<f32>() + gap * rows.len().saturating_sub(1) as f32;

    egui::ScrollArea::vertical()
        .id_salt("library_scroll")
        .auto_shrink([false, false])
        .show(ui, |ui| {
            ui.add_space(10.0);
            ui.horizontal(|ui| {
                ui.add_space(pad_x);
                ui.vertical(|ui| {
                    let (content, _r) = ui.allocate_exact_size(Vec2::new(avail_w, total_h + 10.0), egui::Sense::hover());
                    let x0 = content.left();
                    let mut y = content.top();
                    for (idxs, rh) in rows.iter() {
                        let mut x = x0;
                        for &idx in idxs {
                            let item = match app.lib_files.get(idx) {
                                Some(it) => it.clone(),
                                None => continue,
                            };
                            let tw = rh * (item.w as f32 / item.h.max(1) as f32);
                            let rect = Rect::from_min_size(egui::pos2(x, y), Vec2::new(tw, *rh));
                            x += tw + gap;
                            if !ui.clip_rect().intersects(rect) && !ui.is_rect_visible(rect) {
                                continue;
                            }
                            let resp = ui
                                .interact(rect, ui.id().with(("libtile", idx)), egui::Sense::click())
                                .on_hover_cursor(egui::CursorIcon::PointingHand);
                            let hv = anim_bool(ctx, ("libhv", idx), resp.hovered(), 0.12);
                            let painter = ui.painter();
                            let item_nsfw = item.meta.as_ref().map(|m| m.nsfw).unwrap_or(false);
                            let locked = item_nsfw && !app.nsfw_unlocked;
                            if locked {
                                // locked NSFW tile: no thumbnail is decoded or shown
                                painter.rect_filled(rect, CornerRadius::same(12), rgb(26, 28, 32));
                                painter.rect_stroke(rect, CornerRadius::same(12), Stroke::new(1.0, lerp_color(c_border(), c_accent_soft(), hv)), egui::StrokeKind::Inside);
                                let pulse = 0.82 + 0.18 * ((t * 2.0).sin() as f32).abs();
                                paint_icon(painter, egui::pos2(rect.center().x, rect.center().y - 14.0), IC_LOCK, 26.0, c_muted().gamma_multiply(pulse));
                                painter.text(egui::pos2(rect.center().x, rect.center().y + 16.0), Align2::CENTER_CENTER, T(tr("NSFW · locked", "NSFW · مقفل")), FontId::new(12.5, FontFamily::Proportional), c_muted());
                                painter.text(egui::pos2(rect.center().x, rect.center().y + 34.0), Align2::CENTER_CENTER, T(tr("secret code required", "الرمز السري مطلوب")), FontId::new(10.5, FontFamily::Monospace), c_dim());
                                if hv > 0.01 {
                                    painter.rect_stroke(rect, CornerRadius::same(12), Stroke::new(1.5, c_accent().gamma_multiply(0.9 * hv)), egui::StrokeKind::Inside);
                                }
                                if resp.clicked() {
                                    app.pin_open = true;
                                    app.pin_input.clear();
                                    app.pin_focus = true;
                                    app.pin_error = false;
                                }
                            } else {
                                painter.rect_filled(rect, CornerRadius::same(12), c_card_hi());
                                if let Some(tex) = lib_request_tex(ctx, &app.lib_tex, &mut app.lib_pending, &mut app.lib_failed, &app.lib_req_tx, &item.path, 480) {
                                    let img = egui::Image::new(egui::load::SizedTexture::new(tex.id(), rect.size())).corner_radius(12);
                                    img.paint_at(ui, rect);
                                } else {
                                    let pulse = 0.4 + 0.35 * ((t * 2.2).sin() as f32).abs();
                                    paint_icon(painter, rect.center(), IC_IMAGE, 22.0, c_dim().gamma_multiply(pulse));
                                }
                                if item_nsfw {
                                    let br = Rect::from_min_size(egui::pos2(rect.left() + 8.0, rect.top() + 8.0), Vec2::new(48.0, 20.0));
                                    painter.rect_filled(br, CornerRadius::same(10), Color32::from_rgba_unmultiplied(10, 10, 12, 200));
                                    painter.text(br.center(), Align2::CENTER_CENTER, "NSFW", FontId::new(9.5, FontFamily::Monospace), c_accent());
                                }
                                if hv > 0.01 {
                                    ui.painter().rect_stroke(rect, CornerRadius::same(12), Stroke::new(1.5, c_accent().gamma_multiply(0.9 * hv)), egui::StrokeKind::Inside);
                                    let scrim_h = 52.0_f32.min(rect.height() * 0.62);
                                    let scrim = Rect::from_min_max(egui::pos2(rect.left(), rect.bottom() - scrim_h), rect.max);
                                    ui.painter().rect_filled(scrim, CornerRadius { nw: 0, ne: 0, sw: 12, se: 12 }, Color32::from_black_alpha((160.0 * hv) as u8));
                                    let prompt = item.meta.as_ref().map(|m| m.prompt.clone()).unwrap_or_default();
                                    if !prompt.is_empty() {
                                        let ptxt = truncate_chars(&T(&prompt), 36);
                                        let px = if rtl { rect.right() - 10.0 } else { rect.left() + 10.0 };
                                        ui.painter().text(egui::pos2(px, rect.bottom() - 19.0), if rtl { Align2::RIGHT_CENTER } else { Align2::LEFT_CENTER }, ptxt, FontId::new(12.0, FontFamily::Proportional), Color32::from_white_alpha((235.0 * hv) as u8));
                                    }
                                    let mtxt = format!("{}×{}", item.w, item.h);
                                    let mx = if rtl { rect.left() + 10.0 } else { rect.right() - 10.0 };
                                    ui.painter().text(egui::pos2(mx, rect.bottom() - 19.0), if rtl { Align2::LEFT_CENTER } else { Align2::RIGHT_CENTER }, mtxt, FontId::new(10.5, FontFamily::Monospace), Color32::from_white_alpha((200.0 * hv) as u8));
                                }
                                if resp.clicked() {
                                    app.lib_viewer = Some(idx);
                                    app.lib_copied = None;
                                    app.lib_delete_confirm = false;
                                }
                            }
                        }
                        y += rh + gap;
                    }
                });
            });
            ui.add_space(10.0);
        });
}

fn draw_lib_viewer(app: &mut StudioApp, ctx: &egui::Context, actions: &mut Vec<Action>) {
    let Some(mut vi) = app.lib_viewer else { return };
    if app.lib_files.is_empty() {
        app.lib_viewer = None;
        return;
    }
    if vi >= app.lib_files.len() {
        vi = app.lib_files.len() - 1;
        app.lib_viewer = Some(vi);
    }
    let order = app.lib_nav_order();
    let n = order.len().max(1);
    let pos = order.iter().position(|&x| x == vi).unwrap_or(0);
    let item = app.lib_files[vi].clone();
    let item_nsfw = item.meta.as_ref().map(|m| m.nsfw).unwrap_or(false);
    if item_nsfw && !app.nsfw_unlocked {
        app.lib_viewer = None;
        actions.push(Action::AskPin);
        return;
    }
    let rtl = is_ar();
    let screen = ctx.content_rect();
    let k = anim_bool(ctx, egui::Id::new("libv_k"), true, 0.16);
    egui::Area::new(egui::Id::new("lib_viewer_area"))
        .order(egui::Order::Foreground)
        .fixed_pos(screen.min)
        .show(ctx, |ui| {
            let (full, bg_resp) = ui.allocate_exact_size(screen.size(), egui::Sense::click());
            let origin = full.min;
            let p = ui.painter().clone();
            p.rect_filled(full, CornerRadius::same(0), Color32::from_rgba_unmultiplied(6, 7, 9, (242.0 * k) as u8));
            let lw = screen.width();
            let lh = screen.height();
            // image fit area
            let avail = Rect::from_min_max(egui::pos2(origin.x + 74.0, origin.y + 18.0), egui::pos2(origin.x + lw - 74.0, origin.y + lh - 136.0));
            let (iw, ih) = (item.w as f32, item.h as f32);
            let sc = (avail.width() / iw).min(avail.height() / ih) * (0.96 + 0.04 * ease_out(k));
            let size = Vec2::new((iw * sc).max(1.0), (ih * sc).max(1.0));
            let rect = Rect::from_center_size(avail.center(), size);
            let full_tex = lib_request_tex(ctx, &app.lib_tex, &mut app.lib_pending, &mut app.lib_failed, &app.lib_req_tx, &item.path, 0);
            let draw_tex = full_tex.or_else(|| lib_request_tex(ctx, &app.lib_tex, &mut app.lib_pending, &mut app.lib_failed, &app.lib_req_tx, &item.path, 480));
            let painter = ui.painter().with_clip_rect(Rect::from_min_max(egui::pos2(0.0, 0.0), egui::pos2(lw, lh)));
            match draw_tex {
                Some(tex) => {
                    let img = egui::Image::new(egui::load::SizedTexture::new(tex.id(), size)).corner_radius(16);
                    img.paint_at(ui, rect);
                }
                None => {
                    painter.rect_filled(rect, CornerRadius::same(16), rgb(20, 22, 25));
                    let pulse = 0.4 + 0.35 * ((ctx.input(|i| i.time) * 2.2).sin() as f32).abs();
                    paint_icon(&painter, rect.center(), IC_IMAGE, 30.0, c_dim().gamma_multiply(pulse));
                }
            }
            painter.rect_stroke(rect, CornerRadius::same(16), Stroke::new(1.0, Color32::from_white_alpha((26.0 * k) as u8)), egui::StrokeKind::Inside);
            // ---- top-left counter (position inside the current filtered order) ----
            let counter = format!("{} / {}", pos + 1, n);
            painter.text(egui::pos2(origin.x + 26.0, origin.y + 28.0), Align2::LEFT_CENTER, counter, FontId::new(12.0, FontFamily::Monospace), Color32::from_gray(170));
            // ---- close button (physical top-right) ----
            let close_rect = Rect::from_center_size(egui::pos2(origin.x + lw - 36.0, origin.y + 28.0), Vec2::splat(38.0));
            let cr = ui.interact(close_rect, ui.id().with("libv_close"), egui::Sense::click()).on_hover_cursor(egui::CursorIcon::PointingHand);
            let chv = anim_bool(ctx, "libv_close_hv", cr.hovered(), 0.12);
            painter.circle_filled(close_rect.center(), 18.0, lerp_color(Color32::from_rgba_unmultiplied(40, 42, 46, 230), Color32::from_rgba_unmultiplied(64, 66, 72, 240), chv));
            paint_icon(&painter, close_rect.center(), IC_X, 17.0, Color32::from_gray(236));
            if cr.clicked() {
                app.lib_viewer = None;
                app.lib_delete_confirm = false;
            }
            // ---- share button (physical top-right, next to close) ----
            let share_rect = Rect::from_center_size(egui::pos2(origin.x + lw - 82.0, origin.y + 28.0), Vec2::splat(38.0));
            let shr = ui.interact(share_rect, ui.id().with("libv_share"), egui::Sense::click()).on_hover_cursor(egui::CursorIcon::PointingHand).on_hover_text(T(tr("Share", "مشاركة")));
            let shv = anim_bool(ctx, "libv_share_hv", shr.hovered(), 0.12);
            painter.circle_filled(share_rect.center(), 18.0, lerp_color(Color32::from_rgba_unmultiplied(40, 42, 46, 230), Color32::from_rgba_unmultiplied(64, 66, 72, 240), shv));
            paint_icon(&painter, share_rect.center(), IC_SHARE, 16.0, Color32::from_gray(236));
            if shr.clicked() {
                app.lib_delete_confirm = false;
                let pr = item.meta.as_ref().map(|m| m.prompt.clone()).unwrap_or_default();
                actions.push(Action::ShareImage { path: item.path.to_string_lossy().to_string(), prompt: pr, w: item.w, h: item.h });
            }
            // ---- NSFW toggle (locks the image in the library) ----
            let nsfw_rect = Rect::from_center_size(egui::pos2(origin.x + lw - 128.0, origin.y + 28.0), Vec2::splat(38.0));
            let ntip = if item_nsfw { tr("Remove NSFW mark", "إزالة علامة NSFW") } else { tr("Mark as NSFW (locks it in the library)", "تعليم كـ NSFW (يُقفل في المكتبة)") };
            let nr0 = ui.interact(nsfw_rect, ui.id().with("libv_nsfw"), egui::Sense::click()).on_hover_cursor(egui::CursorIcon::PointingHand).on_hover_text(T(ntip));
            let nhv0 = anim_bool(ctx, "libv_nsfw_hv", nr0.hovered(), 0.12);
            let nbg = if item_nsfw { lerp_color(c_accent(), rgb(255, 190, 110), nhv0) } else { lerp_color(Color32::from_rgba_unmultiplied(40, 42, 46, 230), Color32::from_rgba_unmultiplied(64, 66, 72, 240), nhv0) };
            painter.circle_filled(nsfw_rect.center(), 18.0, nbg);
            paint_icon(&painter, nsfw_rect.center(), IC_LOCK, 16.0, if item_nsfw { rgb(20, 14, 6) } else { Color32::from_gray(236) });
            if nr0.clicked() {
                app.lib_delete_confirm = false;
                actions.push(Action::ToggleNsfw { path: item.path.to_string_lossy().to_string(), on: !item_nsfw });
            }
            // ---- prev / next chevrons ----
            let mid_y = rect.center().y;
            let prev_rect = Rect::from_center_size(egui::pos2(origin.x + 34.0, mid_y), Vec2::new(42.0, 64.0));
            let next_rect = Rect::from_center_size(egui::pos2(origin.x + lw - 34.0, mid_y), Vec2::new(42.0, 64.0));
            let pr = ui.interact(prev_rect, ui.id().with("libv_prev"), egui::Sense::click()).on_hover_cursor(egui::CursorIcon::PointingHand);
            let nr = ui.interact(next_rect, ui.id().with("libv_next"), egui::Sense::click()).on_hover_cursor(egui::CursorIcon::PointingHand);
            let phv = anim_bool(ctx, "libv_prev_hv", pr.hovered(), 0.12);
            let nhv = anim_bool(ctx, "libv_next_hv", nr.hovered(), 0.12);
            if phv > 0.01 {
                painter.rect_filled(prev_rect, CornerRadius::same(12), Color32::from_white_alpha((22.0 * phv) as u8));
            }
            if nhv > 0.01 {
                painter.rect_filled(next_rect, CornerRadius::same(12), Color32::from_white_alpha((22.0 * nhv) as u8));
            }
            paint_icon(&painter, prev_rect.center(), IC_CHEVRON_LEFT, 22.0, Color32::from_gray((170.0 + 60.0 * phv) as u8));
            paint_icon(&painter, next_rect.center(), IC_CHEVRON_RIGHT, 22.0, Color32::from_gray((170.0 + 60.0 * nhv) as u8));
            if pr.clicked() {
                if let Some(nv) = lib_step(app, &order, pos, -1) {
                    app.lib_viewer = Some(nv);
                    app.lib_copied = None;
                    app.lib_delete_confirm = false;
                }
                return;
            }
            if nr.clicked() {
                if let Some(nv) = lib_step(app, &order, pos, 1) {
                    app.lib_viewer = Some(nv);
                    app.lib_copied = None;
                    app.lib_delete_confirm = false;
                }
                return;
            }
            // click on the dimmed background closes the viewer
            if bg_resp.clicked() && !rect.contains(bg_resp.interact_pointer_pos().unwrap_or(egui::pos2(-1.0, -1.0))) {
                app.lib_viewer = None;
                app.lib_delete_confirm = false;
                return;
            }

            // ---- bottom info panel ----
            let panel_top = origin.y + lh - 122.0;
            let open_lbl = T(tr("Open in Explorer", "إظهار في المستكشف"));
            let copy_lbl = if app.lib_copied == Some(vi) { T(tr("Copied ✓", "تم النسخ ✓")) } else { T(tr("Copy prompt", "نسخ الوصف")) };
            let del_lbl = if app.lib_delete_confirm { T(tr("Confirm delete?", "تأكيد الحذف؟")) } else { T(tr("Delete", "حذف")) };
            let osz = pill_size(ui, Some(IC_FOLDER_OPEN), &open_lbl, 32.0);
            let csz = pill_size(ui, Some(IC_COPY), &copy_lbl, 32.0);
            let dsz = pill_size(ui, Some(IC_TRASH), &del_lbl, 32.0);
            let end_w = osz.x + 8.0 + csz.x;
            let py = panel_top + 14.0;
            let (open_rect, copy_rect, del_rect) = if rtl {
                let or = Rect::from_min_size(egui::pos2(origin.x + 26.0, py), osz);
                let cr2 = Rect::from_min_size(egui::pos2(or.right() + 8.0, py), csz);
                let dr = Rect::from_min_size(egui::pos2(origin.x + lw - 26.0 - dsz.x, py), dsz);
                (or, cr2, dr)
            } else {
                let or = Rect::from_min_size(egui::pos2(origin.x + lw - 26.0 - osz.x, py), osz);
                let cr2 = Rect::from_min_size(egui::pos2(or.left() - 8.0 - csz.x, py), csz);
                let dr = Rect::from_min_size(egui::pos2(origin.x + 26.0, py), dsz);
                (or, cr2, dr)
            };
            let text_left = origin.x + 26.0 + dsz.x + 12.0;
            let text_right = origin.x + lw - 26.0 - dsz.x - 12.0;
            let prompt_txt = item
                .meta
                .as_ref()
                .map(|m| m.prompt.clone())
                .filter(|s| !s.is_empty())
                .unwrap_or_else(|| tr("(no prompt saved for this image)", "(لا يوجد وصف محفوظ لهذه الصورة)").to_string());
            let pfont = FontId::new(14.5, FontFamily::Proportional);
            let max_lines = 2usize;
            let text_w = (text_right - text_left - end_w - 16.0).max(140.0);
            let mut lines: Vec<String> = Vec::new();
            {
                let mut cur_l = String::new();
                let mut truncated = false;
                for word in prompt_txt.split(' ').filter(|w| !w.is_empty()) {
                    let cand = if cur_l.is_empty() { word.to_string() } else { format!("{cur_l} {word}") };
                    let w = ui.fonts_mut(|f| f.layout_no_wrap(T(&cand), pfont.clone(), c_text()).size().x);
                    if w > text_w && !cur_l.is_empty() {
                        lines.push(std::mem::take(&mut cur_l));
                        if lines.len() >= max_lines {
                            truncated = true;
                            break;
                        }
                        cur_l = word.to_string();
                    } else {
                        cur_l = cand;
                    }
                }
                if lines.len() < max_lines && !cur_l.is_empty() {
                    if lines.len() + 1 >= max_lines {
                        cur_l.push('…');
                    }
                    lines.push(cur_l);
                } else if truncated {
                    if let Some(l) = lines.last_mut() {
                        l.push('…');
                    }
                }
            }
            for (li, ln) in lines.iter().enumerate() {
                let ly = panel_top + 22.0 + li as f32 * 21.0;
                if rtl {
                    painter.text(egui::pos2(text_right, ly), Align2::RIGHT_CENTER, T(ln), pfont.clone(), c_text().gamma_multiply(k));
                } else {
                    painter.text(egui::pos2(text_left, ly), Align2::LEFT_CENTER, ln.clone(), pfont.clone(), c_text().gamma_multiply(k));
                }
            }
            // meta line: model · seed · size · created · filename
            let mut meta_parts: Vec<String> = Vec::new();
            if let Some(m) = &item.meta {
                if !m.model.is_empty() {
                    meta_parts.push(m.model.clone());
                }
                if m.seed > 0 {
                    meta_parts.push(format!("seed {}", m.seed));
                }
            }
            meta_parts.push(format!("{}×{}", item.w, item.h));
            let created_ms = item.meta.as_ref().map(|m| m.created).filter(|&c| c > 0).unwrap_or(item.mtime);
            let dstr = fmt_local_datetime(created_ms);
            if !dstr.is_empty() {
                meta_parts.push(dstr);
            }
            meta_parts.push(item.name.clone());
            let meta_line = T(&meta_parts.join("  ·  "));
            let meta_y = panel_top + 22.0 + max_lines as f32 * 21.0 + 4.0;
            let meta_clip = Rect::from_min_max(egui::pos2(origin.x + 26.0, panel_top + 58.0), egui::pos2(origin.x + lw - 26.0, panel_top + 82.0));
            let mp = painter.with_clip_rect(meta_clip);
            if rtl {
                mp.text(egui::pos2(origin.x + lw - 26.0, meta_y), Align2::RIGHT_CENTER, meta_line, FontId::new(11.0, FontFamily::Monospace), c_dim());
            } else {
                mp.text(egui::pos2(origin.x + 26.0, meta_y), Align2::LEFT_CENTER, meta_line, FontId::new(11.0, FontFamily::Monospace), c_dim());
            }
            // ---- action pills: Copy prompt / Open in Explorer on the end side, Delete on the start side ----
            if pill_button(ui, copy_rect, "libv_copy", Some(IC_COPY), &copy_lbl, false).clicked() {
                let raw = item.meta.as_ref().map(|m| m.prompt.clone()).unwrap_or_default();
                if !raw.is_empty() {
                    ui.ctx().copy_text(raw);
                    app.lib_copied = Some(vi);
                }
                app.lib_delete_confirm = false;
            }
            if pill_button(ui, open_rect, "libv_open", Some(IC_FOLDER_OPEN), &open_lbl, false).clicked() {
                app.lib_delete_confirm = false;
                reveal_in_explorer(&item.path.to_string_lossy());
            }
            if danger_pill_button(ui, del_rect, "libv_delete", Some(IC_TRASH), &del_lbl).clicked() {
                if app.lib_delete_confirm {
                    // second click: move the PNG + its sidecar JSON to the Recycle Bin, then show the next image
                    let nxt_path = lib_step(app, &order, pos, 1).and_then(|c| app.lib_files.get(c).map(|it| it.path.clone()));
                    let jsonp = item.path.with_extension("json");
                    let _ = recycle_paths(&[item.path.clone(), jsonp]);
                    app.lib_files = scan_library();
                    app.lib_copied = None;
                    app.lib_delete_confirm = false;
                    let new_vi = nxt_path.and_then(|pp| app.lib_files.iter().position(|it| it.path == pp));
                    app.lib_viewer = new_vi;
                } else {
                    app.lib_delete_confirm = true;
                }
            }
        });
}

// ------------------------------------------------------------------ NSFW secret-code dialog
fn draw_pin_dialog(app: &mut StudioApp, ctx: &egui::Context, _actions: &mut Vec<Action>) {
    if !app.pin_open {
        return;
    }
    let rtl = is_ar();
    let screen = ctx.content_rect();
    let dim = anim_bool(ctx, egui::Id::new("pin_dim"), true, 0.14);
    ctx.layer_painter(egui::LayerId::new(egui::Order::Tooltip, egui::Id::new("pin_dim_layer")))
        .rect_filled(screen, CornerRadius::same(0), Color32::from_black_alpha((170.0 * dim) as u8));
    let mut close = false;
    // invisible full-screen click blocker so clicks never fall through to the library behind the dialog
    egui::Area::new(egui::Id::new("pin_block_area"))
        .order(egui::Order::Tooltip)
        .fixed_pos(screen.min)
        .show(ctx, |ui| {
            let (full, _) = ui.allocate_exact_size(screen.size(), egui::Sense::click());
            ui.painter().rect_filled(full, CornerRadius::same(0), Color32::from_black_alpha((170.0 * dim) as u8));
        });
    egui::Area::new(egui::Id::new("pin_dialog_area"))
        .order(egui::Order::Tooltip)
        .anchor(Align2::CENTER_CENTER, Vec2::ZERO)
        .show(ctx, |ui| {
            ui.set_width(370.0);
            ui.multiply_opacity(dim);
            egui::Frame::default()
                .fill(rgb(18, 19, 22))
                .stroke(Stroke::new(1.0, c_border_hi()))
                .corner_radius(16)
                .inner_margin(Margin::same(22))
                .show(ui, |ui| {
                    ui.vertical_centered(|ui| {
                        let (r, _) = ui.allocate_exact_size(Vec2::splat(56.0), egui::Sense::hover());
                        let p = ui.painter();
                        p.circle_filled(r.center(), 28.0, c_card_hi());
                        p.circle_stroke(r.center(), 27.5, Stroke::new(1.0, c_border_hi()));
                        let pulse = 0.82 + 0.18 * ((ui.input(|i| i.time) * 2.0).sin() as f32).abs();
                        paint_icon(p, r.center(), IC_LOCK, 24.0, c_accent().gamma_multiply(pulse));
                        ui.add_space(10.0);
                        ui.label(RichText::new(T(tr("Secret code required", "الرمز السري مطلوب"))).font(FontId::new(17.5, FontFamily::Proportional)).color(c_text()));
                        ui.add_space(4.0);
                        ui.label(RichText::new(T(tr("This image is marked NSFW and locked in the library.", "هذه الصورة معلّمة NSFW ومقفلة في المكتبة."))).font(FontId::new(12.0, FontFamily::Proportional)).color(c_muted()));
                        ui.add_space(2.0);
                        ui.label(RichText::new(T(tr("Enter the 3-digit secret code to view locked images.", "أدخل الرمز السري المكوّن من 3 أرقام لعرض الصور المقفلة."))).font(FontId::new(12.0, FontFamily::Proportional)).color(c_muted()));
                        ui.add_space(14.0);
                        app.pin_input.retain(|c| c.is_ascii_digit());
                        if app.pin_error && !app.pin_input.is_empty() {
                            app.pin_error = false;
                        }
                        let mut edit = egui::TextEdit::singleline(&mut app.pin_input)
                            .frame(egui::Frame::default().fill(rgb(20, 22, 25)).stroke(Stroke::new(1.0, if app.pin_error { c_red() } else { c_border_hi() })).corner_radius(10).inner_margin(Margin::symmetric(12, 10)))
                            .hint_text(RichText::new("•••").font(FontId::new(19.0, FontFamily::Monospace)).color(c_dim()))
                            .desired_width(130.0)
                            .font(FontId::new(21.0, FontFamily::Monospace));
                        edit = edit.horizontal_align(egui::Align::Center);
                        let r = ui.add(edit);
                        if app.pin_focus {
                            r.request_focus();
                            app.pin_focus = false;
                        }
                        if app.pin_error {
                            ui.add_space(6.0);
                            ui.label(RichText::new(T(tr("Wrong code — try again", "الرمز غير صحيح — حاول مجددًا"))).font(FontId::new(12.0, FontFamily::Proportional)).color(c_red()));
                        }
                        let enter = r.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter));
                        ui.add_space(14.0);
                        let btn_layout = if rtl { Layout::left_to_right(Align::Center) } else { Layout::right_to_left(Align::Center) };
                        ui.allocate_ui_with_layout(Vec2::new(ui.available_width().max(200.0), 34.0), btn_layout, |ui| {
                            let un_lbl = T(tr("Unlock", "فتح القفل"));
                            let unlock_btn = egui::Button::new(mono(un_lbl, 12.5, rgb(20, 14, 6))).fill(c_accent()).stroke(Stroke::new(1.0, c_accent())).corner_radius(9).min_size(Vec2::new(0.0, 34.0));
                            let clicked_unlock = ui.add(unlock_btn).clicked();
                            ui.add_space(6.0);
                            let cancel_lbl = T(tr("cancel", "إلغاء"));
                            let clicked_cancel = ghost_button(ui, &cancel_lbl).clicked();
                            if clicked_cancel {
                                close = true;
                            }
                            if clicked_unlock || enter {
                                if app.pin_input == NSFW_CODE {
                                    app.nsfw_unlocked = true;
                                    app.pin_open = false;
                                    app.pin_input.clear();
                                    app.pin_error = false;
                                    app.lib_files = scan_library();
                                } else {
                                    app.pin_error = true;
                                    app.pin_input.clear();
                                    app.pin_focus = true;
                                }
                            }
                        });
                    });
                });
        });
    if close {
        app.pin_open = false;
        app.pin_input.clear();
        app.pin_error = false;
    }
}

// ------------------------------------------------------------------ Power card (online pill -> shut down servers & PC)
fn draw_power_card(app: &mut StudioApp, ctx: &egui::Context, actions: &mut Vec<Action>) {
    if !app.power_open {
        return;
    }
    let rtl = is_ar();
    let screen = ctx.content_rect();
    let k = anim_bool(ctx, egui::Id::new("power_k"), true, 0.14);
    let ek = ease_out(k);
    let w = 478.0_f32.min(screen.width() - 32.0);
    let body_raw = tr(
        "Stops ComfyUI and the OpenStudio server, frees the GPU (VRAM) from all loaded models, and shuts down this PC completely.",
        "يوقف ComfyUI وخادم OpenStudio، يفرّغ ذاكرة كارت الشاشة من كل النماذج المحمّلة، ثم يطفئ الحاسوب بالكامل.",
    );
    let bf = FontId::new(12.5, FontFamily::Proportional);
    let mut close = false;
    egui::Area::new(egui::Id::new("power_card_area"))
        .order(egui::Order::Tooltip)
        .fixed_pos(screen.min)
        .show(ctx, |ui| {
            let (full, bg_resp) = ui.allocate_exact_size(screen.size(), egui::Sense::click());
            let body_lines = wrap_vis_lines(ui, body_raw, &bf, c_muted(), w - 44.0);
            let body_n = body_lines.len().clamp(1, 4);
            let card_h = 74.0 + body_n as f32 * 18.0 + 28.0 + 58.0;
            let top = 52.0 + (1.0 - ek) * -6.0;
            let card = Rect::from_min_size(egui::pos2(screen.center().x - w * 0.5, top), Vec2::new(w, card_h));
            let p = ui.painter_at(full);
            p.rect_filled(card.translate(Vec2::new(0.0, 8.0)), CornerRadius::same(20), Color32::from_black_alpha((100.0 * ek) as u8));
            p.rect_filled(card, CornerRadius::same(16), rgb(18, 19, 22));
            p.rect_stroke(card, CornerRadius::same(16), Stroke::new(1.0, c_border_hi()), egui::StrokeKind::Inside);
            let xl = card.left() + 22.0;
            let xr = card.right() - 22.0;
            // header: red alert tile + title + close X
            let ic_c = egui::pos2(if rtl { xr - 17.0 } else { xl + 17.0 }, card.top() + 32.0);
            p.rect_filled(Rect::from_center_size(ic_c, Vec2::splat(36.0)), CornerRadius::same(11), rgb(52, 32, 28));
            paint_icon(&p, ic_c, IC_ALERT, 18.0, c_red());
            let title = T(tr("Shut down everything", "إيقاف كل شيء"));
            let tx = if rtl { xr - 44.0 } else { xl + 44.0 };
            if rtl {
                p.text(egui::pos2(tx, card.top() + 32.0), Align2::RIGHT_CENTER, title, FontId::new(16.5, FontFamily::Proportional), c_text());
            } else {
                p.text(egui::pos2(tx, card.top() + 32.0), Align2::LEFT_CENTER, title, FontId::new(16.5, FontFamily::Proportional), c_text());
            }
            let close_c = egui::pos2(if rtl { xl + 4.0 } else { xr - 4.0 }, card.top() + 32.0);
            let close_rect = Rect::from_center_size(close_c, Vec2::splat(34.0));
            let cr = ui.interact(close_rect, ui.id().with("power_close"), egui::Sense::click()).on_hover_cursor(egui::CursorIcon::PointingHand);
            let chv = anim_bool(ctx, "power_close_hv", cr.hovered(), 0.12);
            if chv > 0.01 {
                p.circle_filled(close_c, 15.0, rgb(38, 40, 45).gamma_multiply(chv));
            }
            paint_icon(&p, close_c, IC_X, 17.0, lerp_color(c_muted(), c_text(), chv));
            if cr.clicked() {
                close = true;
            }
            // body text
            let mut by = card.top() + 66.0;
            for (li, ln) in body_lines.iter().take(body_n).enumerate() {
                if rtl {
                    p.text(egui::pos2(xr, by), Align2::RIGHT_CENTER, T(ln), bf.clone(), c_muted());
                } else {
                    p.text(egui::pos2(xl, by), Align2::LEFT_CENTER, ln.clone(), bf.clone(), c_muted());
                }
                if li + 1 < body_n {
                    by += 18.0;
                }
            }
            // live status line: servers + GPU VRAM
            let gs = gpu_stats().lock().map(|g| g.clone()).unwrap_or_default();
            let stopped = STOP_SERVERS.load(Ordering::SeqCst);
            let st_raw: String = if stopped {
                tr("Servers are stopped · GPU is free", "الخوادم متوقفة · كارت الشاشة متفرّغ").to_string()
            } else if gs.ok {
                let vram = format!(" · VRAM {:.1} / {:.1} GB", gs.used_mb as f32 / 1024.0, gs.total_mb as f32 / 1024.0);
                format!("{}{}", tr("ComfyUI running", "ComfyUI يعمل"), vram)
            } else {
                tr("ComfyUI running", "ComfyUI يعمل").to_string()
            };
            let st_col = if stopped { c_amber() } else { c_green() };
            let st_y = by + 28.0;
            let st_vis = T(&st_raw);
            let sf = FontId::new(11.5, FontFamily::Monospace);
            if rtl {
                p.circle_filled(egui::pos2(xr - 4.0, st_y), 3.5, st_col);
                p.text(egui::pos2(xr - 14.0, st_y), Align2::RIGHT_CENTER, st_vis, sf, c_muted());
            } else {
                p.circle_filled(egui::pos2(xl + 4.0, st_y), 3.5, st_col);
                p.text(egui::pos2(xl + 14.0, st_y), Align2::LEFT_CENTER, st_vis, sf, c_muted());
            }
            // action buttons
            let row_rect = Rect::from_min_size(egui::pos2(xl, card.bottom() - 52.0), Vec2::new(w - 44.0, 36.0));
            let mut clicked: Option<u8> = None;
            ui.scope_builder(egui::UiBuilder::new().max_rect(row_rect), |ui| {
                ui.set_clip_rect(row_rect.expand(2.0));
                ui.allocate_ui_with_layout(Vec2::new(row_rect.width(), 36.0), if rtl { Layout::left_to_right(Align::Center) } else { Layout::right_to_left(Align::Center) }, |ui| {
                    ui.spacing_mut().item_spacing.x = 8.0;
                    let shut_lbl = T(tr("Shut down PC", "إيقاف تشغيل الحاسوب"));
                    let shut_btn = egui::Button::new(mono(shut_lbl, 12.5, Color32::from_rgb(255, 242, 242)))
                        .fill(Color32::from_rgb(186, 46, 46))
                        .stroke(Stroke::new(1.0, Color32::from_rgb(222, 78, 72)))
                        .corner_radius(9)
                        .min_size(Vec2::new(0.0, 34.0));
                    if ui.add(shut_btn).clicked() {
                        clicked = Some(2);
                    }
                    let stop_lbl = T(tr("Stop servers & free GPU", "إيقاف الخوادم وتفريغ كارت الشاشة"));
                    if ghost_button(ui, &stop_lbl).clicked() {
                        clicked = Some(1);
                    }
                    let cancel_lbl = T(tr("cancel", "إلغاء"));
                    if ghost_button(ui, &cancel_lbl).clicked() {
                        clicked = Some(0);
                    }
                });
            });
            if let Some(c) = clicked {
                match c {
                    0 => close = true,
                    1 => {
                        actions.push(Action::StopServers);
                        close = true;
                    }
                    _ => {
                        actions.push(Action::ShutdownPc);
                        close = true;
                    }
                }
            }
            if bg_resp.clicked() {
                if let Some(pos) = bg_resp.interact_pointer_pos() {
                    if !card.contains(pos) {
                        close = true;
                    }
                }
            }
        });
    if close {
        app.power_open = false;
    }
}

// ------------------------------------------------------------------ Share image dialog (ChatGPT-style)
fn share_title_from_prompt(prompt: &str) -> String {
    let seg = prompt.split(',').next().unwrap_or("").trim();
    if seg.is_empty() {
        return String::new();
    }
    let mut words: Vec<String> = Vec::new();
    for w in seg.split_whitespace().take(7) {
        let mut cs = w.chars();
        let cap = match cs.next() {
            Some(f) => f.to_uppercase().collect::<String>() + cs.as_str(),
            None => String::new(),
        };
        words.push(cap);
    }
    let s = words.join(" ");
    if s.chars().count() > 52 { truncate_chars(&s, 52) } else { s }
}
fn wrap_vis_lines(ui: &egui::Ui, raw: &str, font: &FontId, col: Color32, max_w: f32) -> Vec<String> {
    let mut lines: Vec<String> = Vec::new();
    let mut cur = String::new();
    for word in raw.split_whitespace() {
        let cand = if cur.is_empty() { word.to_string() } else { format!("{cur} {word}") };
        let w = ui.fonts_mut(|f| f.layout_no_wrap(T(&cand), font.clone(), col).size().x);
        if w > max_w && !cur.is_empty() {
            lines.push(std::mem::take(&mut cur));
            cur = word.to_string();
        } else {
            cur = cand;
        }
    }
    if !cur.is_empty() {
        lines.push(cur);
    }
    lines
}
fn share_save_copy(src: &str, prompt: &str, with_prompt: bool) -> Option<PathBuf> {
    let dir = ensure_library_dir().join("Shared");
    let _ = std::fs::create_dir_all(&dir);
    let ms_now = std::time::SystemTime::now().duration_since(UNIX_EPOCH).map(|d| d.as_millis()).unwrap_or(0);
    let dst = dir.join(format!("OpenStudio_{ms_now}.png"));
    std::fs::copy(src, &dst).ok()?;
    if with_prompt && !prompt.trim().is_empty() {
        let _ = std::fs::write(dir.join(format!("OpenStudio_{ms_now}.txt")), prompt);
    }
    Some(dst)
}
fn copy_image_to_clipboard(ctx: &egui::Context, path: &str) -> bool {
    match image::open(path) {
        Ok(img) => {
            let rgba = img.to_rgba8();
            let (w, h) = (rgba.width() as usize, rgba.height() as usize);
            let col = egui::ColorImage::from_rgba_unmultiplied([w, h], rgba.as_raw());
            ctx.copy_image(col);
            true
        }
        Err(_) => false,
    }
}
/// Put BOTH the picture (CF_DIB) and the prompt (UnicodeText) on the Windows clipboard, so pasting
/// into an image field gives the picture and pasting into a text field gives the prompt.
fn copy_image_with_prompt_pc(path: &str, prompt: &str) -> bool {
    let tmp = std::env::temp_dir().join("openstudio_share_prompt.txt");
    if std::fs::write(&tmp, prompt).is_err() {
        return false;
    }
    let esc = |s: &str| s.replace('\'', "''");
    let script = format!(
        "Add-Type -AssemblyName System.Windows.Forms; Add-Type -AssemblyName System.Drawing; $img=[System.Drawing.Image]::FromFile('{}'); $do=New-Object System.Windows.Forms.DataObject; $do.SetImage($img); $do.SetData([System.Windows.Forms.DataFormats]::UnicodeText,[System.IO.File]::ReadAllText('{}')); [System.Windows.Forms.Clipboard]::SetDataObject($do,$true); $img.Dispose()",
        esc(path),
        esc(&tmp.to_string_lossy())
    );
    Command::new("powershell.exe").args(["-NoProfile", "-Sta", "-Command", &script]).spawn().is_ok()
}

fn draw_share_dialog(app: &mut StudioApp, ctx: &egui::Context, _actions: &mut Vec<Action>) {
    if !app.share_open {
        return;
    }
    let rtl = is_ar();
    let screen = ctx.content_rect();
    let k = anim_bool(ctx, egui::Id::new("share_k"), true, 0.16);
    let ek = ease_out(k);
    let med_fam = || FontFamily::Name(Arc::from("sans-medium"));
    let has_prompt = !app.share_prompt.trim().is_empty();
    let with_prompt = app.share_with_prompt;
    let copied_on = app.share_copied_at.map(|t| t.elapsed().as_secs_f32() < 1.8).unwrap_or(false);
    let status_txt: Option<String> = app.share_status.as_ref().and_then(|(s, t)| if t.elapsed().as_secs_f32() < 2.8 { Some(s.clone()) } else { None });
    if app.share_copied_at.map(|t| t.elapsed().as_secs_f32() >= 1.8).unwrap_or(false) {
        app.share_copied_at = None;
    }
    if app.share_status.as_ref().map(|(_, t)| t.elapsed().as_secs_f32() >= 2.8).unwrap_or(false) {
        app.share_status = None;
    }
    egui::Area::new(egui::Id::new("share_dialog_area"))
        .order(egui::Order::Tooltip)
        .fixed_pos(screen.min)
        .show(ctx, |ui| {
            let (full, bg) = ui.allocate_exact_size(screen.size(), egui::Sense::click());
            let p = ui.painter().clone();
            p.rect_filled(full, CornerRadius::same(0), Color32::from_black_alpha((155.0 * ek) as u8));
            // ---- geometry ----
            let dw = 664.0_f32.min(screen.width() - 48.0);
            let pad = 24.0_f32;
            let inner_w = dw - pad * 2.0;
            let header_h = 32.0_f32;
            let toggle_h = 40.0_f32;
            let footer_h = 42.0_f32;
            let desc_font = FontId::new(12.0, FontFamily::Proportional);
            let line1_font = FontId::new(13.5, FontFamily::Proportional);
            let desc_raw: &str = if with_prompt {
                tr("Copy the picture and its prompt together, or save both files to your PC. Nothing is uploaded.", "انسخ الصورة ووصفها معًا، أو احفظ الملفين على حاسوبك. لا شيء يُرفع إلى الإنترنت.")
            } else {
                tr("Copy the picture to share it anywhere, or save a copy on this PC. Nothing is uploaded.", "انسخ الصورة لمشاركتها في أي مكان، أو احفظ نسخة على حاسوبك. لا شيء يُرفع إلى الإنترنت.")
            };
            let info_text_w = (inner_w - 26.0).max(120.0);
            let base_lines = wrap_vis_lines(ui, desc_raw, &desc_font, c_muted(), info_text_w).len().clamp(2, 3);
            let info_h = 20.0 + 5.0 + base_lines as f32 * 17.0;
            let fixed_h = pad + header_h + 12.0 + 18.0 + toggle_h + 18.0 + info_h + 16.0 + footer_h + pad;
            let preview_h = 300.0_f32.min((screen.height() - 48.0 - fixed_h).max(150.0));
            let dh = fixed_h + preview_h;
            let dialog = Rect::from_center_size(egui::pos2(full.center().x, full.center().y + (1.0 - ek) * 10.0), Vec2::new(dw, dh));
            let dialog = dialog.intersect(full);
            // card
            p.rect_filled(dialog.translate(Vec2::new(0.0, 8.0)), CornerRadius::same(22), Color32::from_black_alpha((110.0 * ek) as u8));
            p.rect_filled(dialog, CornerRadius::same(20), rgb(26, 28, 32));
            p.rect_stroke(dialog, CornerRadius::same(20), Stroke::new(1.0, c_border_hi()), egui::StrokeKind::Inside);
            if bg.clicked() && !dialog.contains(bg.interact_pointer_pos().unwrap_or(egui::pos2(-1.0, -1.0))) {
                app.share_open = false;
                return;
            }
            let xl = dialog.left() + pad;
            let xr = dialog.right() - pad;
            // ---- header ----
            let hy = dialog.top() + pad + header_h * 0.5;
            let title_raw = if with_prompt { tr("Share image with prompt", "مشاركة الصورة مع الوصف") } else { tr("Share image", "مشاركة الصورة") };
            let title = T(title_raw);
            let title_font = FontId::new(20.0, med_fam());
            if rtl {
                p.text(egui::pos2(xr, hy), Align2::RIGHT_CENTER, title, title_font, c_text());
            } else {
                p.text(egui::pos2(xl, hy), Align2::LEFT_CENTER, title, title_font, c_text());
            }
            let close_c = egui::pos2(if rtl { xl + 2.0 } else { xr - 2.0 }, hy);
            let close_rect = Rect::from_center_size(close_c, Vec2::splat(34.0));
            let cr = ui.interact(close_rect, ui.id().with("share_close"), egui::Sense::click()).on_hover_cursor(egui::CursorIcon::PointingHand);
            let chv = anim_bool(ctx, "share_close_hv", cr.hovered(), 0.12);
            if chv > 0.01 {
                p.circle_filled(close_c, 16.0, rgb(38, 40, 45).gamma_multiply(chv));
            }
            paint_icon(&p, close_c, IC_X, 18.0, lerp_color(c_muted(), c_text(), chv));
            if cr.clicked() {
                app.share_open = false;
                return;
            }
            // ---- preview frame ----
            let prev = Rect::from_min_size(egui::pos2(xl, dialog.top() + pad + header_h + 12.0), Vec2::new(inner_w, preview_h));
            if !with_prompt {
                p.rect_filled(prev, CornerRadius::same(14), Color32::from_rgb(9, 10, 12));
                let pb = PathBuf::from(&app.share_path);
                let (iw, ih) = (app.share_w.max(1) as f32, app.share_h.max(1) as f32);
                let sc = (prev.width() / iw).min(prev.height() / ih);
                let isz = Vec2::new((iw * sc).max(1.0), (ih * sc).max(1.0));
                let irect = Rect::from_center_size(prev.center(), isz);
                let tex = lib_request_tex(ctx, &app.lib_tex, &mut app.lib_pending, &app.lib_failed, &app.lib_req_tx, &pb, 0);
                match tex {
                    Some(t) => {
                        let img = egui::Image::new(egui::load::SizedTexture::new(t.id(), isz)).corner_radius(10);
                        img.paint_at(ui, irect);
                    }
                    None => {
                        let pulse = 0.45 + 0.35 * ((ui.input(|i| i.time) * 2.2).sin() as f32).abs();
                        paint_icon(&p, prev.center(), IC_IMAGE, 30.0, c_dim().gamma_multiply(pulse));
                    }
                }
                p.rect_stroke(prev, CornerRadius::same(14), Stroke::new(1.0, Color32::from_white_alpha(14)), egui::StrokeKind::Inside);
            } else {
                // prompt card preview (ChatGPT "Image with prompt" style)
                p.rect_filled(prev, CornerRadius::same(16), rgb(32, 34, 39));
                p.rect_stroke(prev, CornerRadius::same(16), Stroke::new(1.0, c_border()), egui::StrokeKind::Inside);
                let logo_size = 54.0_f32;
                let logo_rect = Rect::from_min_size(egui::pos2(if rtl { prev.right() - 22.0 - logo_size } else { prev.left() + 22.0 }, prev.top() + 18.0), Vec2::splat(logo_size));
                if let Some(tex) = &app.logo_tex {
                    let img = egui::Image::new(egui::load::SizedTexture::new(tex.id(), logo_rect.size())).corner_radius(13);
                    img.paint_at(ui, logo_rect);
                }
                // pencil: put the prompt back into the composer to edit
                let pencil_c = egui::pos2(if rtl { prev.left() + 30.0 } else { prev.right() - 30.0 }, prev.top() + 34.0);
                let pencil_rect = Rect::from_center_size(pencil_c, Vec2::splat(34.0));
                let pr = ui.interact(pencil_rect, ui.id().with("share_edit_prompt"), egui::Sense::click()).on_hover_cursor(egui::CursorIcon::PointingHand).on_hover_text(T(tr("Edit prompt in the composer", "تعديل الوصف في مربع الكتابة")));
                let phv = anim_bool(ctx, "share_edit_hv", pr.hovered(), 0.12);
                if phv > 0.01 {
                    p.circle_filled(pencil_c, 16.0, rgb(48, 51, 57).gamma_multiply(phv));
                }
                paint_icon(&p, pencil_c, IC_PENCIL, 16.0, lerp_color(c_muted(), c_text(), phv));
                if pr.clicked() && has_prompt {
                    app.input = app.share_prompt.clone();
                    app.focus_composer = true;
                    app.share_open = false;
                    app.lib_viewer = None;
                }
                let card_l = prev.left() + 22.0;
                let card_r = prev.right() - 22.0;
                let card_w = prev.width() - 44.0;
                let ttl_raw = share_title_from_prompt(&app.share_prompt);
                let ttl = if ttl_raw.is_empty() { T(tr("Untitled prompt", "وصف بدون عنوان")) } else { T(&ttl_raw) };
                let ty = logo_rect.bottom() + 20.0;
                if rtl {
                    p.text(egui::pos2(card_r, ty), Align2::RIGHT_CENTER, ttl, FontId::new(16.0, med_fam()), c_text());
                } else {
                    p.text(egui::pos2(card_l, ty), Align2::LEFT_CENTER, ttl, FontId::new(16.0, med_fam()), c_text());
                }
                let pf = FontId::new(13.0, FontFamily::Proportional);
                let raw_prompt = if has_prompt { app.share_prompt.as_str() } else { tr("(no prompt saved for this image)", "(لا يوجد وصف محفوظ لهذه الصورة)") };
                let mut plines = wrap_vis_lines(ui, raw_prompt, &pf, c_muted(), card_w);
                let max_pl = (((prev.bottom() - 14.0) - (ty + 24.0)) / 19.0).floor().max(1.0) as usize;
                if plines.len() > max_pl {
                    plines.truncate(max_pl.max(1));
                    if let Some(last) = plines.last_mut() {
                        *last = format!("{}…", last.trim_end_matches('…'));
                    }
                }
                for (li, ln) in plines.iter().enumerate() {
                    let ly = ty + 26.0 + li as f32 * 19.0;
                    if rtl {
                        p.text(egui::pos2(card_r, ly), Align2::RIGHT_CENTER, T(ln), pf.clone(), c_muted());
                    } else {
                        p.text(egui::pos2(card_l, ly), Align2::LEFT_CENTER, ln.clone(), pf.clone(), c_muted());
                    }
                }
            }
            // ---- segmented toggle: Image only | Image with prompt ----
            let tog_w = 336.0_f32.min(inner_w);
            let tog = Rect::from_center_size(egui::pos2(dialog.center().x, prev.bottom() + 18.0 + toggle_h * 0.5), Vec2::new(tog_w, toggle_h));
            p.rect_filled(tog, CornerRadius::same(20), rgb(16, 18, 21));
            p.rect_stroke(tog, CornerRadius::same(20), Stroke::new(1.0, c_border()), egui::StrokeKind::Inside);
            let seg_gap = 4.0_f32;
            let seg_w = (tog.width() - seg_gap * 3.0) / 2.0;
            for (i, lbl) in [tr("Image only", "الصورة فقط"), tr("Image with prompt", "الصورة مع الوصف")].iter().enumerate() {
                let phys = if rtl { 1 - i } else { i };
                let srect = Rect::from_min_size(egui::pos2(tog.left() + seg_gap + phys as f32 * (seg_w + seg_gap), tog.top() + seg_gap), Vec2::new(seg_w, tog.height() - seg_gap * 2.0));
                let sel = (i == 1) == with_prompt;
                let sr = ui.interact(srect, ui.id().with(("share_seg", i)), egui::Sense::click()).on_hover_cursor(egui::CursorIcon::PointingHand);
                let shv = anim_bool(ctx, ui.id().with(("share_seg_hv", i)), sr.hovered(), 0.12);
                if sel {
                    p.rect_filled(srect, CornerRadius::same(16), rgb(58, 64, 72));
                } else if shv > 0.01 {
                    p.rect_filled(srect, CornerRadius::same(16), rgb(28, 30, 35).gamma_multiply(shv));
                }
                let col = if sel { c_text() } else { c_muted() };
                let f = if sel { FontId::new(13.0, med_fam()) } else { FontId::new(13.0, FontFamily::Proportional) };
                p.text(srect.center(), Align2::CENTER_CENTER, T(lbl), f, col);
                if sr.clicked() && (i == 1) != with_prompt {
                    app.share_with_prompt = i == 1;
                    app.share_copied_at = None;
                    app.share_status = None;
                }
            }
            // ---- info block ----
            let iy = tog.bottom() + 18.0;
            let info_align = if rtl { Align2::RIGHT_CENTER } else { Align2::LEFT_CENTER };
            let ic_x = if rtl { xr - 8.0 } else { xl + 8.0 };
            paint_icon(&p, egui::pos2(ic_x, iy + 9.0), IC_GLOBE, 16.0, if status_txt.is_some() { c_accent() } else { c_text() });
            let l1 = T(if with_prompt { tr("Share this image with its prompt", "شارك هذه الصورة مع وصفها") } else { tr("Share a copy of this image", "شارك نسخة من هذه الصورة") });
            let tx = if rtl { xr - 24.0 } else { xl + 24.0 };
            p.text(egui::pos2(tx, iy + 9.0), info_align, l1, line1_font, c_text());
            let dcol = if status_txt.is_some() { c_accent() } else { c_muted() };
            let show_raw = status_txt.as_deref().unwrap_or(desc_raw);
            let mut desc_lines = wrap_vis_lines(ui, show_raw, &desc_font, dcol, info_text_w);
            if desc_lines.len() > base_lines {
                desc_lines.truncate(base_lines);
                if let Some(last) = desc_lines.last_mut() {
                    *last = format!("{}…", last.trim_end_matches('…'));
                }
            }
            for (li, ln) in desc_lines.iter().enumerate() {
                let ly = iy + 26.0 + li as f32 * 17.0;
                p.text(egui::pos2(tx, ly), info_align, T(ln), desc_font.clone(), dcol);
            }
            // ---- footer: round icon buttons + primary pill ----
            let fy = dialog.bottom() - pad - footer_h;
            let pill_lbl: String = if copied_on {
                T(tr("Copied ✓", "تم النسخ ✓"))
            } else if with_prompt {
                T(tr("Copy image + prompt", "نسخ الصورة والوصف"))
            } else {
                T(tr("Copy image", "نسخ الصورة"))
            };
            let pill_icon = if copied_on { IC_CHECK } else { IC_COPY };
            let pill_font = FontId::new(13.5, med_fam());
            let ptw = ui.fonts_mut(|f| f.layout_no_wrap(pill_lbl.clone(), pill_font.clone(), Color32::BLACK).size().x);
            let pw = (ptw + 18.0 + 9.0 + 44.0).max(124.0);
            let pill_rect = if rtl {
                Rect::from_min_size(egui::pos2(xl, fy), Vec2::new(pw, footer_h))
            } else {
                Rect::from_min_size(egui::pos2(xr - pw, fy), Vec2::new(pw, footer_h))
            };
            let circ_d = 42.0_f32;
            let circ_gap = 10.0_f32;
            let circles = [
                ("share_save", IC_DOWNLOAD, tr("Save a copy", "حفظ نسخة")),
                ("share_copy_prompt", IC_COPY, tr("Copy prompt", "نسخ الوصف")),
                ("share_folder", IC_FOLDER_OPEN, tr("Show in folder", "إظهار في المجلد")),
                ("share_open", IC_EYE, tr("Open image", "فتح الصورة")),
            ];
            let n_c = circles.len() as f32;
            let row_w = n_c * circ_d + (n_c - 1.0) * circ_gap;
            let circ_start_x = if rtl { pill_rect.right() + 18.0 } else { pill_rect.left() - 18.0 - row_w };
            let cy = fy + footer_h * 0.5;
            for (ci, (id, glyph, tip)) in circles.iter().enumerate() {
                let cx = circ_start_x + ci as f32 * (circ_d + circ_gap) + circ_d * 0.5;
                let ccenter = egui::pos2(cx, cy);
                let crect = Rect::from_center_size(ccenter, Vec2::splat(circ_d));
                let resp = ui.interact(crect, ui.id().with(*id), egui::Sense::click()).on_hover_cursor(egui::CursorIcon::PointingHand).on_hover_text(T(tip));
                let hov = anim_bool(ctx, ui.id().with(("share_c_hv", *id)), resp.hovered(), 0.12);
                p.circle_filled(ccenter, circ_d * 0.5, lerp_color(rgb(38, 40, 45), rgb(56, 59, 66), hov));
                p.circle_stroke(ccenter, circ_d * 0.5 - 0.5, Stroke::new(1.0, c_border_hi()));
                paint_icon(&p, ccenter, glyph, 17.0, lerp_color(c_text(), Color32::from_rgb(255, 255, 255), hov * if is_light() { 0.0 } else { 0.6 }));
                if resp.clicked() {
                    match *id {
                        "share_save" => match share_save_copy(&app.share_path, &app.share_prompt, app.share_with_prompt) {
                            Some(dst) => {
                                let rel = format!("Pictures\\Library\\Shared\\{}", dst.file_name().map(|x| x.to_string_lossy().to_string()).unwrap_or_default());
                                let st = if is_ar() { format!("✓ تم حفظ نسخة في {rel}") } else { format!("✓ Saved a copy to {rel}") };
                                app.share_status = Some((st, Instant::now()));
                            }
                            None => {
                                app.share_status = Some((ms("Could not save a copy", "تعذّر حفظ نسخة").to_string(), Instant::now()));
                            }
                        },
                        "share_copy_prompt" => {
                            if has_prompt {
                                ui.ctx().copy_text(app.share_prompt.clone());
                                app.share_status = Some((ms("✓ Prompt copied to clipboard", "✓ تم نسخ الوصف إلى الحافظة").to_string(), Instant::now()));
                            } else {
                                app.share_status = Some((ms("No prompt is saved for this image", "لا يوجد وصف محفوظ لهذه الصورة").to_string(), Instant::now()));
                            }
                        }
                        "share_folder" => reveal_in_explorer(&app.share_path),
                        "share_open" => {
                            let _ = Command::new("cmd").args(["/C", "start", "", &app.share_path]).spawn();
                        }
                        _ => {}
                    }
                }
            }
            // primary pill (white in dark mode, black in light mode — like the reference)
            let pill_resp = ui.interact(pill_rect, ui.id().with("share_copy_btn"), egui::Sense::click()).on_hover_cursor(egui::CursorIcon::PointingHand);
            let phv2 = anim_bool(ctx, "share_pill_hv", pill_resp.hovered(), 0.12);
            let (pbase, pfg, phov) = if is_light() {
                (rgb(20, 20, 24), Color32::from_rgb(250, 250, 252), rgb(50, 52, 56))
            } else {
                (Color32::from_rgb(242, 242, 243), Color32::from_rgb(20, 20, 22), Color32::from_rgb(255, 255, 255))
            };
            p.rect_filled(pill_rect, CornerRadius::same((footer_h * 0.5) as u8), lerp_color(pbase, phov, phv2));
            let icon_sz = 16.0_f32;
            let gap_i = 8.0_f32;
            let total = icon_sz + gap_i + ptw;
            let gx = pill_rect.center().x - total * 0.5;
            paint_icon(&p, egui::pos2(gx + icon_sz * 0.5, pill_rect.center().y), pill_icon, icon_sz, pfg);
            p.text(egui::pos2(gx + icon_sz + gap_i, pill_rect.center().y), Align2::LEFT_CENTER, pill_lbl, pill_font, pfg);
            if pill_resp.clicked() {
                let mut ok = false;
                if app.share_with_prompt && has_prompt {
                    ok = copy_image_with_prompt_pc(&app.share_path, &app.share_prompt);
                }
                if !ok {
                    ok = copy_image_to_clipboard(ctx, &app.share_path);
                }
                app.share_copied_at = Some(Instant::now());
                let st = if ok {
                    if app.share_with_prompt && has_prompt {
                        ms("✓ Image and prompt copied to the clipboard", "✓ تم نسخ الصورة والوصف إلى الحافظة").to_string()
                    } else {
                        ms("✓ Image copied — paste it anywhere", "✓ تم نسخ الصورة — الصقها في أي مكان").to_string()
                    }
                } else {
                    ms("Could not copy the image", "تعذّر نسخ الصورة").to_string()
                };
                app.share_status = Some((st, Instant::now()));
            }
        });
}

// ------------------------------------------------------------------ saved conversations (persistence)
fn ensure_conv_dir() -> PathBuf {
    let d = conv_dir();
    let _ = std::fs::create_dir_all(&d);
    d
}
fn session_to_json(sess: &Session) -> serde_json::Value {
    let mut items = Vec::new();
    for it in &sess.items {
        match it {
            ChatItem::User(t) => items.push(json!({"type": "user", "text": t})),
            ChatItem::Asst(m) => {
                let (state, path, secs, err) = match &m.state {
                    AsstState::Done { path, secs, .. } => ("done", path.clone(), *secs, String::new()),
                    AsstState::Failed { err } => ("failed", String::new(), 0.0, err.clone()),
                    AsstState::Stopped => ("stopped", String::new(), 0.0, String::new()),
                    AsstState::Pending { .. } => ("stopped", String::new(), 0.0, String::new()),
                };
                items.push(json!({
                    "type": "asst",
                    "prompt": m.prompt,
                    "model": m.model.key(),
                    "width": m.width,
                    "height": m.height,
                    "seed": m.seed,
                    "state": state,
                    "path": path,
                    "secs": secs,
                    "err": err
                }));
            }
        }
    }
    json!({
        "version": 1,
        "title": sess.title,
        "created": sess.created,
        "updated": sess.updated,
        "items": items
    })
}
fn load_saved_sessions(app: &mut StudioApp, ctx: &egui::Context) {
    let dir = ensure_conv_dir();
    let mut files: Vec<PathBuf> = Vec::new();
    if let Ok(rd) = std::fs::read_dir(&dir) {
        for e in rd.flatten() {
            let p = e.path();
            if p.extension().and_then(|x| x.to_str()) == Some("json") && p.is_file() {
                files.push(p);
            }
        }
    }
    for p in files {
        let Some(stem) = p.file_stem().map(|s| s.to_string_lossy().to_string()) else { continue };
        let Ok(txt) = std::fs::read_to_string(&p) else { continue };
        let Ok(v) = serde_json::from_str::<serde_json::Value>(&txt) else { continue };
        let sid = app.next_sid;
        app.next_sid += 1;
        let title = v.get("title").and_then(|x| x.as_str()).unwrap_or("Chat").to_string();
        let created = v.get("created").and_then(|x| x.as_u64()).unwrap_or(0);
        let updated = v.get("updated").and_then(|x| x.as_u64()).unwrap_or(created);
        let mut items: Vec<ChatItem> = Vec::new();
        if let Some(arr) = v.get("items").and_then(|x| x.as_array()) {
            for (ii, it) in arr.iter().enumerate() {
                let ty = it.get("type").and_then(|x| x.as_str()).unwrap_or("");
                if ty == "user" {
                    items.push(ChatItem::User(it.get("text").and_then(|x| x.as_str()).unwrap_or("").to_string()));
                } else if ty == "asst" {
                    let model = match it.get("model").and_then(|x| x.as_str()).unwrap_or("z-image-turbo") {
                        "illustrious-xl-v17" => ModelKind::Illustrious,
                        "sana-sprint" => ModelKind::SanaSprint,
                        "noobai-xl-v11" => ModelKind::NoobAI,
                        _ => ModelKind::ZImage,
                    };
                    let st = it.get("state").and_then(|x| x.as_str()).unwrap_or("stopped");
                    let seed = it.get("seed").and_then(|x| x.as_u64()).unwrap_or(0);
                    let state = match st {
                        "done" => {
                            let path = it.get("path").and_then(|x| x.as_str()).unwrap_or("").to_string();
                            let secs = it.get("secs").and_then(|x| x.as_f64()).unwrap_or(0.0) as f32;
                            match std::fs::read(&path).ok().and_then(|b| image::load_from_memory(&b).ok()) {
                                Some(img) => {
                                    let rgba = img.to_rgba8();
                                    let col = egui::ColorImage::from_rgba_unmultiplied([rgba.width() as usize, rgba.height() as usize], rgba.as_raw());
                                    let tex = ctx.load_texture(format!("conv-{sid}-{ii}"), col, egui::TextureOptions::LINEAR);
                                    AsstState::Done { tex, path, secs, seed }
                                }
                                None => AsstState::Failed { err: ms("the image file is no longer available", "ملف الصورة لم يعد متوفرًا") },
                            }
                        }
                        "failed" => AsstState::Failed { err: it.get("err").and_then(|x| x.as_str()).unwrap_or("failed").to_string() },
                        _ => AsstState::Stopped,
                    };
                    items.push(ChatItem::Asst(AsstMsg {
                        prompt: it.get("prompt").and_then(|x| x.as_str()).unwrap_or("").to_string(),
                        model,
                        width: it.get("width").and_then(|x| x.as_u64()).unwrap_or(1024) as u32,
                        height: it.get("height").and_then(|x| x.as_u64()).unwrap_or(1024) as u32,
                        seed,
                        state,
                    }));
                }
            }
        }
        app.sessions.insert(sid, Session { id: sid, title, items, saved: true, saved_file: Some(stem), created, updated });
        if let Some(ws) = app.workspaces.get_mut(app.active_ws) {
            ws.sessions.push(sid);
        }
    }
}

impl StudioApp {
    /// Persist a saved conversation to disk (no-op for unsaved ones).
    fn write_session(&mut self, sid: usize) {
        let now = now_millis() as u64;
        let file = match self.sessions.get_mut(&sid) {
            Some(s) => {
                if !s.saved {
                    return;
                }
                s.updated = now;
                match s.saved_file.clone() {
                    Some(f) => f,
                    None => {
                        let f = format!("chat_{now}");
                        s.saved_file = Some(f.clone());
                        f
                    }
                }
            }
            None => return,
        };
        let val = match self.sessions.get(&sid) {
            Some(s) => session_to_json(s),
            None => return,
        };
        let _ = std::fs::write(conv_dir().join(format!("{file}.json")), val.to_string());
    }

    /// "Save" button: mark the conversation as saved (it then appears in the sidebar list) and write it.
    fn save_session_now(&mut self, sid: usize) {
        if let Some(s) = self.sessions.get_mut(&sid) {
            if !s.saved {
                s.saved = true;
                s.saved_file = Some(format!("chat_{}", now_millis()));
                if s.title == "New chat" || s.title == "New session" || s.title.trim().is_empty() {
                    if let Some(first) = s.items.iter().find_map(|it| if let ChatItem::User(t) = it { Some(t.clone()) } else { None }) {
                        s.title = truncate_chars(&first, 30);
                    }
                }
            }
        }
        self.write_session(sid);
    }

    fn delete_saved_chat(&mut self, sid: usize) {
        if self.busy && self.active_sid() == Some(sid) {
            return;
        }
        if let Some(s) = self.sessions.get(&sid) {
            if let Some(f) = &s.saved_file {
                let _ = std::fs::remove_file(conv_dir().join(format!("{f}.json")));
            }
        }
        self.sessions.remove(&sid);
        for ws in &mut self.workspaces {
            ws.sessions.retain(|x| *x != sid);
        }
        if let Some(pos) = self.tabs.iter().position(|x| *x == sid) {
            self.close_tab(pos);
        }
        if self.chat_menu.map(|(m, _)| m == sid).unwrap_or(false) {
            self.chat_menu = None;
            self.chat_menu_confirm = false;
        }
    }
}

// ------------------------------------------------------------------ chat row popup (rename / delete)
fn draw_chat_menu(app: &mut StudioApp, ctx: &egui::Context, actions: &mut Vec<Action>) {
    let Some((sid, anchor)) = app.chat_menu else { return };
    let rtl = is_ar();
    let screen = ctx.content_rect();
    let width = 190.0_f32;
    let px = if rtl {
        (anchor.right() - width).max(6.0)
    } else {
        anchor.left().min(screen.right() - width - 6.0).max(6.0)
    };
    let py = (anchor.bottom() + 4.0).min(screen.bottom() - 86.0);
    let mut clicked_out = false;
    let area = egui::Area::new(egui::Id::new("chat_menu_area"))
        .order(egui::Order::Foreground)
        .fixed_pos(egui::pos2(px, py))
        .constrain(false)
        .show(ctx, |ui| {
            egui::Frame::default()
                .fill(rgb(22, 24, 27))
                .stroke(Stroke::new(1.0, c_border_hi()))
                .corner_radius(12)
                .inner_margin(Margin::same(5))
                .show(ui, |ui| {
                    ui.set_width(width - 10.0);
                    ui.vertical(|ui| {
                        ui.spacing_mut().item_spacing.y = 1.0;
                        // Rename
                        let (rect, resp) = ui.allocate_exact_size(Vec2::new(width - 10.0, 34.0), egui::Sense::click());
                        let resp = resp.on_hover_cursor(egui::CursorIcon::PointingHand);
                        let hv = anim_bool(ui.ctx(), "chatmenu_rename_hv", resp.hovered(), 0.10);
                        let p = ui.painter();
                        if hv > 0.01 {
                            p.rect_filled(rect, CornerRadius::same(8), c_card_hi().gamma_multiply(hv));
                        }
                        let col = lerp_color(c_text(), Color32::WHITE, hv * 0.4);
                        let lbl = T(tr("Rename", "إعادة تسمية"));
                        if rtl {
                            paint_icon(p, egui::pos2(rect.right() - 16.0, rect.center().y), IC_PENCIL, 13.0, col);
                            p.text(egui::pos2(rect.right() - 30.0, rect.center().y), Align2::RIGHT_CENTER, lbl, FontId::new(12.5, FontFamily::Monospace), col);
                        } else {
                            paint_icon(p, egui::pos2(rect.left() + 16.0, rect.center().y), IC_PENCIL, 13.0, col);
                            p.text(egui::pos2(rect.left() + 30.0, rect.center().y), Align2::LEFT_CENTER, lbl, FontId::new(12.5, FontFamily::Monospace), col);
                        }
                        if resp.clicked() {
                            app.rename_open = true;
                            app.rename_sid = sid;
                            app.rename_text = app.sessions.get(&sid).map(|s| s.title.clone()).unwrap_or_default();
                            app.rename_focus = true;
                            app.chat_menu = None;
                            app.chat_menu_confirm = false;
                            clicked_out = true;
                        }
                        // Delete (two-step confirm)
                        let confirm = app.chat_menu_confirm;
                        let (rect2, resp2) = ui.allocate_exact_size(Vec2::new(width - 10.0, 34.0), egui::Sense::click());
                        let resp2 = resp2.on_hover_cursor(egui::CursorIcon::PointingHand);
                        let hv2 = anim_bool(ui.ctx(), "chatmenu_del_hv", resp2.hovered(), 0.10);
                        let p = ui.painter();
                        if hv2 > 0.01 || confirm {
                            p.rect_filled(rect2, CornerRadius::same(8), if confirm { rgb(44, 34, 30) } else { c_card_hi().gamma_multiply(hv2) });
                        }
                        let col2 = if confirm { c_red() } else { lerp_color(c_red().gamma_multiply(0.82), c_red(), hv2) };
                        let lbl2 = if confirm { T(tr("Click again to delete", "اضغط مرة أخرى للحذف")) } else { T(tr("Delete", "حذف")) };
                        if rtl {
                            paint_icon(p, egui::pos2(rect2.right() - 16.0, rect2.center().y), IC_TRASH, 13.0, col2);
                            p.text(egui::pos2(rect2.right() - 30.0, rect2.center().y), Align2::RIGHT_CENTER, lbl2, FontId::new(12.5, FontFamily::Monospace), col2);
                        } else {
                            paint_icon(p, egui::pos2(rect2.left() + 16.0, rect2.center().y), IC_TRASH, 13.0, col2);
                            p.text(egui::pos2(rect2.left() + 30.0, rect2.center().y), Align2::LEFT_CENTER, lbl2, FontId::new(12.5, FontFamily::Monospace), col2);
                        }
                        if resp2.clicked() {
                            if confirm {
                                actions.push(Action::DeleteSavedSession(sid));
                                app.chat_menu = None;
                                app.chat_menu_confirm = false;
                                clicked_out = true;
                            } else {
                                app.chat_menu_confirm = true;
                            }
                        }
                    });
                });
        });
    let popup_rect = area.response.rect;
    let pressed = ctx.input(|i| i.pointer.any_pressed());
    let ptr = ctx.input(|i| i.pointer.interact_pos());
    if app.chat_menu.is_some() && !clicked_out && pressed && ptr.map(|pp| !popup_rect.contains(pp) && !anchor.expand(8.0).contains(pp)).unwrap_or(false) {
        app.chat_menu = None;
        app.chat_menu_confirm = false;
    }
}

fn draw_rename_dialog(app: &mut StudioApp, ctx: &egui::Context, actions: &mut Vec<Action>) {
    if !app.rename_open {
        return;
    }
    let rtl = is_ar();
    let screen = ctx.content_rect();
    let dim = anim_bool(ctx, egui::Id::new("rename_dim"), true, 0.14);
    ctx.layer_painter(egui::LayerId::new(egui::Order::Middle, egui::Id::new("rename_dim_layer"))).rect_filled(screen, CornerRadius::same(0), Color32::from_black_alpha((120.0 * dim) as u8));
    egui::Area::new(egui::Id::new("rename_dialog_area"))
        .order(egui::Order::Foreground)
        .anchor(Align2::CENTER_CENTER, Vec2::ZERO)
        .show(ctx, |ui| {
            ui.set_width(400.0);
            ui.multiply_opacity(dim);
            egui::Frame::default()
                .fill(rgb(18, 19, 22))
                .stroke(Stroke::new(1.0, c_border_hi()))
                .corner_radius(14)
                .inner_margin(Margin::same(18))
                .show(ui, |ui| {
                    ui.label(RichText::new(T(tr("Rename conversation", "إعادة تسمية المحادثة"))).font(FontId::new(17.0, FontFamily::Proportional)).color(c_text()));
                    ui.add_space(8.0);
                    let mut edit = egui::TextEdit::singleline(&mut app.rename_text)
                        .frame(egui::Frame::default().fill(rgb(20, 22, 25)).stroke(Stroke::new(1.0, c_border())).corner_radius(8).inner_margin(Margin::symmetric(10, 8)))
                        .hint_text(RichText::new(T(tr("conversation name…", "اسم المحادثة…"))).font(FontId::new(13.5, FontFamily::Proportional)).color(c_dim()))
                        .desired_width(f32::INFINITY)
                        .font(FontId::new(13.5, FontFamily::Proportional));
                    if rtl {
                        edit = edit.horizontal_align(egui::Align::RIGHT);
                    }
                    let r = ui.add(edit);
                    if app.rename_focus {
                        r.request_focus();
                        app.rename_focus = false;
                    }
                    let enter = r.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter));
                    ui.add_space(10.0);
                    let save_lbl = T(tr("Save", "حفظ"));
                    let cancel_lbl = T(tr("cancel", "إلغاء"));
                    let btn_layout = if rtl { Layout::left_to_right(Align::Center) } else { Layout::right_to_left(Align::Center) };
                    ui.with_layout(btn_layout, |ui| {
                        let save_btn = egui::Button::new(mono(save_lbl, 12.0, rgb(20, 14, 6))).fill(c_accent()).stroke(Stroke::new(1.0, c_accent())).corner_radius(8).min_size(Vec2::new(0.0, 30.0));
                        if ui.add(save_btn).clicked() || enter {
                            let name = app.rename_text.trim().to_string();
                            if !name.is_empty() {
                                actions.push(Action::RenameSession(app.rename_sid, truncate_chars(&name, 60)));
                            }
                            actions.push(Action::CancelRename);
                        }
                        ui.add_space(6.0);
                        if ghost_button(ui, &cancel_lbl).clicked() {
                            actions.push(Action::CancelRename);
                        }
                    });
                });
        });
}

// ------------------------------------------------------------------ system stats (CPU / GPU / RAM / VRAM / disk) + model log
#[derive(Clone, Default)]
struct DiskInfo {
    label: String,
    used_gb: f32,
    total_gb: f32,
}
#[derive(Clone, Default)]
struct GpuStats {
    ok: bool,
    name: String,
    driver: String,
    total_mb: u32,
    used_mb: u32,
    util: u32,
    temp: u32,
    cpu_pct: u32,
    ram_used_gb: f32,
    ram_total_gb: f32,
    disks: Vec<DiskInfo>,
    // static hardware identity (detected once)
    cpu_name: String,
    cpu_cores: u32,
    cpu_threads: u32,
    gpu_adapters: Vec<String>,
    // drive that holds the app folder (where the runtime + models live)
    app_disk_label: String,
    app_disk_free_gb: f32,
    app_disk_total_gb: f32,
}
static GPU_STATS: OnceLock<Mutex<GpuStats>> = OnceLock::new();
fn gpu_stats() -> &'static Mutex<GpuStats> {
    GPU_STATS.get_or_init(|| Mutex::new(GpuStats::default()))
}

#[repr(C)]
struct MemStatusEx {
    dw_length: u32,
    dw_memory_load: u32,
    ull_total_phys: u64,
    ull_avail_phys: u64,
    ull_total_page_file: u64,
    ull_avail_page_file: u64,
    ull_total_virtual: u64,
    ull_avail_virtual: u64,
    ull_avail_extended_virtual: u64,
}
#[repr(C)]
#[derive(Clone, Copy, Default)]
struct SysFileTime {
    lo: u32,
    hi: u32,
}
impl SysFileTime {
    fn val(self) -> u64 {
        ((self.hi as u64) << 32) | self.lo as u64
    }
}
#[link(name = "kernel32")]
unsafe extern "system" {
    fn GlobalMemoryStatusEx(lp_buffer: *mut MemStatusEx) -> i32;
    fn GetSystemTimes(lp_idle: *mut SysFileTime, lp_kernel: *mut SysFileTime, lp_user: *mut SysFileTime) -> i32;
    fn GetLogicalDrives() -> u32;
    fn GetDriveTypeW(lp_root_path_name: *const u16) -> u32;
    fn GetDiskFreeSpaceExW(lp_directory_name: *const u16, lp_free_available: *mut u64, lp_total: *mut u64, lp_total_free: *mut u64) -> i32;
}
/// System-wide CPU load % between two polls (kernel + user vs idle).
fn sample_cpu(prev: &mut Option<(u64, u64, u64)>) -> u32 {
    let (mut i, mut k, mut u) = (SysFileTime::default(), SysFileTime::default(), SysFileTime::default());
    let ok = unsafe { GetSystemTimes(&mut i, &mut k, &mut u) } != 0;
    if !ok {
        return 0;
    }
    let cur = (i.val(), k.val(), u.val());
    let pct = match *prev {
        Some(p) => {
            let di = cur.0.saturating_sub(p.0);
            let dk = cur.1.saturating_sub(p.1);
            let du = cur.2.saturating_sub(p.2);
            let total = dk + du;
            if total > 0 {
                (((total.saturating_sub(di)) as f64 / total as f64) * 100.0).round().clamp(0.0, 100.0) as u32
            } else {
                0
            }
        }
        None => 0,
    };
    *prev = Some(cur);
    pct
}
fn sample_ram() -> (f32, f32) {
    let mut m = MemStatusEx {
        dw_length: std::mem::size_of::<MemStatusEx>() as u32,
        dw_memory_load: 0,
        ull_total_phys: 0,
        ull_avail_phys: 0,
        ull_total_page_file: 0,
        ull_avail_page_file: 0,
        ull_total_virtual: 0,
        ull_avail_virtual: 0,
        ull_avail_extended_virtual: 0,
    };
    let ok = unsafe { GlobalMemoryStatusEx(&mut m) } != 0;
    if !ok || m.ull_total_phys == 0 {
        return (0.0, 0.0);
    }
    let gb = 1024.0 * 1024.0 * 1024.0;
    let total = m.ull_total_phys as f64 / gb;
    let used = total - m.ull_avail_phys as f64 / gb;
    (used as f32, total as f32)
}
fn sample_disks() -> Vec<DiskInfo> {
    let mut out: Vec<DiskInfo> = Vec::new();
    let mask = unsafe { GetLogicalDrives() };
    let gb = 1024.0 * 1024.0 * 1024.0;
    for idx in 0..26u32 {
        if mask & (1 << idx) == 0 {
            continue;
        }
        let letter = (b'A' + idx as u8) as char;
        let root: Vec<u16> = format!("{}:\\", letter).encode_utf16().chain(std::iter::once(0)).collect();
        let dtype = unsafe { GetDriveTypeW(root.as_ptr()) };
        if dtype != 3 {
            continue; // DRIVE_FIXED only
        }
        let mut avail: u64 = 0;
        let mut total: u64 = 0;
        let mut free: u64 = 0;
        let ok = unsafe { GetDiskFreeSpaceExW(root.as_ptr(), &mut avail, &mut total, &mut free) } != 0;
        if !ok || total == 0 {
            continue;
        }
        let total_gb = total as f64 / gb;
        let used_gb = (total.saturating_sub(free)) as f64 / gb;
        out.push(DiskInfo { label: format!("{}:", letter), used_gb: used_gb as f32, total_gb: total_gb as f32 });
    }
    out.truncate(4);
    out
}

/// Background poller: NVIDIA GPU (VRAM / load / temp / driver) + CPU + RAM + disks every ~1.8s (hidden process).
fn gpu_monitor() {
    // static hardware identity once: CPU model / cores / threads + all display adapters
    let (cpu_name, cpu_cores, cpu_threads, gpu_adapters) = detect_hardware_static();
    if let Ok(mut st) = gpu_stats().lock() {
        st.cpu_name = cpu_name;
        st.cpu_cores = cpu_cores;
        st.cpu_threads = cpu_threads;
        st.gpu_adapters = gpu_adapters;
    }
    let mut cpu_prev: Option<(u64, u64, u64)> = None;
    let _ = sample_cpu(&mut cpu_prev);
    thread::sleep(Duration::from_millis(220));
    loop {
        let out = Command::new("nvidia-smi")
            .args([
                "--query-gpu=name,memory.total,memory.used,utilization.gpu,temperature.gpu,driver_version",
                "--format=csv,noheader,nounits",
            ])
            .creation_flags(0x08000000) // CREATE_NO_WINDOW
            .stdin(Stdio::null())
            .stderr(Stdio::null())
            .output();
        if let Ok(o) = out {
            if o.status.success() {
                let s = String::from_utf8_lossy(&o.stdout);
                if let Some(line) = s.lines().next() {
                    let parts: Vec<&str> = line.split(',').map(|x| x.trim()).collect();
                    if parts.len() >= 6 {
                        if let Ok(mut st) = gpu_stats().lock() {
                            st.name = parts[0].to_string();
                            st.total_mb = parts[1].parse::<f32>().unwrap_or(0.0) as u32;
                            st.used_mb = parts[2].parse::<f32>().unwrap_or(0.0) as u32;
                            st.util = parts[3].parse::<f32>().unwrap_or(0.0) as u32;
                            st.temp = parts[4].parse::<f32>().unwrap_or(0.0).round() as u32;
                            st.driver = parts[5].to_string();
                            st.ok = true;
                        }
                    }
                }
            }
        }
        let cpu = sample_cpu(&mut cpu_prev);
        let (ram_used, ram_total) = sample_ram();
        let disks = sample_disks();
        let (app_disk_label, app_disk_free_gb, app_disk_total_gb) = app_drive_space();
        if let Ok(mut st) = gpu_stats().lock() {
            st.cpu_pct = cpu;
            st.ram_used_gb = ram_used;
            st.ram_total_gb = ram_total;
            st.disks = disks;
            st.app_disk_label = app_disk_label;
            st.app_disk_free_gb = app_disk_free_gb;
            st.app_disk_total_gb = app_disk_total_gb;
        }
        thread::sleep(Duration::from_millis(1800));
    }
}

/// Static hardware identity: CPU name, physical cores, logical threads and display adapter names.
fn detect_hardware_static() -> (String, u32, u32, Vec<String>) {
    let mut cpu_name = String::new();
    let mut cores = 0u32;
    let mut threads = 0u32;
    let mut gpus: Vec<String> = Vec::new();
    let out = Command::new("powershell")
        .args([
            "-NoProfile",
            "-NonInteractive",
            "-Command",
            "$c = Get-CimInstance Win32_Processor | Select-Object -First 1; $g = @(Get-CimInstance Win32_VideoController | ForEach-Object { $_.Name }); Write-Output ('{0}|{1}|{2}|{3}' -f $c.Name, $c.NumberOfCores, $c.NumberOfLogicalProcessors, ($g -join ';'))",
        ])
        .creation_flags(0x08000000)
        .stdin(Stdio::null())
        .stderr(Stdio::null())
        .output();
    if let Ok(o) = out {
        if o.status.success() {
            let s = String::from_utf8_lossy(&o.stdout);
            if let Some(line) = s.lines().rev().find(|l| l.matches('|').count() >= 3) {
                let parts: Vec<&str> = line.split('|').collect();
                cpu_name = parts[0].split_whitespace().collect::<Vec<_>>().join(" ");
                cores = parts[1].trim().parse::<u32>().unwrap_or(0);
                threads = parts[2].trim().parse::<u32>().unwrap_or(0);
                gpus = parts[3].split(';').map(|x| x.trim().to_string()).filter(|x| !x.is_empty()).collect();
            }
        }
    }
    if cpu_name.is_empty() {
        // registry fallback (works without PowerShell)
        if let Ok(o) = Command::new("reg")
            .args(["query", r"HKLM\HARDWARE\DESCRIPTION\System\CentralProcessor\0", "/v", "ProcessorNameString"])
            .creation_flags(0x08000000)
            .stdin(Stdio::null())
            .stderr(Stdio::null())
            .output()
        {
            let s = String::from_utf8_lossy(&o.stdout);
            for line in s.lines() {
                if let Some(pos) = line.find("REG_SZ") {
                    cpu_name = line[pos + 6..].split_whitespace().collect::<Vec<_>>().join(" ");
                }
            }
        }
    }
    if threads == 0 {
        threads = std::thread::available_parallelism().map(|x| x.get() as u32).unwrap_or(0);
    }
    if cores == 0 {
        cores = threads;
    }
    (cpu_name, cores, threads, gpus)
}

/// Free / total space (GiB) on the drive that holds the app folder (models + runtime live there).
fn app_drive_space() -> (String, f32, f32) {
    let dir = app_dir();
    let s = dir.to_string_lossy().to_string();
    let b = s.as_bytes();
    let label = if b.len() >= 2 && b[1] == b':' { format!("{}:", (b[0] as char).to_ascii_uppercase()) } else { "C:".to_string() };
    let root: Vec<u16> = format!("{label}\\").encode_utf16().chain(std::iter::once(0)).collect();
    let (mut avail, mut total, mut free) = (0u64, 0u64, 0u64);
    let ok = unsafe { GetDiskFreeSpaceExW(root.as_ptr(), &mut avail, &mut total, &mut free) } != 0;
    let gb = 1024.0_f64 * 1024.0 * 1024.0;
    if ok && total > 0 {
        (label, (avail as f64 / gb) as f32, (total as f64 / gb) as f32)
    } else {
        (label, 0.0, 0.0)
    }
}

/// Whole-number GB for display ("8", "12", "226").
fn fmt_gb0(v: f32) -> String {
    if !v.is_finite() || v <= 0.0 {
        "0".to_string()
    } else {
        format!("{:.0}", v)
    }
}

// ------------------------------------------------------------------ model fit vs this PC
#[derive(Clone, Copy, PartialEq, Eq)]
enum FitLevel {
    Fits,
    Tight,
    NoFit,
    NoGpu,
}

/// Result of checking one model's hardware requirements against the live PC snapshot.
#[derive(Clone)]
struct FitInfo {
    level: FitLevel,
    cuda: bool,
    have_vram: f32,
    vmin: f32,
    vrec: f32,
    vram_state: u8, // 0 ok, 1 tight (offload), 2 too low, 3 no CUDA GPU
    have_ram: f32,
    need_ram: f32,
    ram_ok: bool,
    free_disk: f32,
    need_disk: f32,
    disk_ok: bool,
    threads: u32,
}

impl FitInfo {
    fn color(&self) -> Color32 {
        match self.level {
            FitLevel::Fits => c_green(),
            FitLevel::Tight => c_amber(),
            _ => c_red(),
        }
    }
    fn chip(&self) -> String {
        match self.level {
            FitLevel::Fits => T(tr("Fits your PC", "مناسب لجهازك")),
            FitLevel::Tight => T(tr("Low VRAM · slower", "VRAM منخفض · أبطأ")),
            FitLevel::NoGpu => T(tr("GPU not supported", "كرت الشاشة غير مدعوم")),
            FitLevel::NoFit => {
                if !self.ram_ok {
                    T(tr("Needs more RAM", "يحتاج ذاكرة أكبر"))
                } else if !self.disk_ok {
                    T(tr("Not enough disk", "المساحة لا تكفي"))
                } else {
                    T(tr("VRAM too low", "VRAM غير كافٍ"))
                }
            }
        }
    }
}

/// Requirements of a model against the current PC: VRAM min/recommended, RAM, free disk.
///   Z-Image-Turbo 6B : ~9.2 GB weights (DiT + Qwen3-4B encoder) → 8 GB min (offload), 12 GB rec, 16 GB RAM
///   Illustrious XL   : 6.5 GB SDXL checkpoint               → 6 GB min, 8 GB rec, 16 GB RAM
///   Sana-Sprint 0.6B : 0.6B DiT + Gemma-2 encoder           → 6 GB min, 8 GB rec, 16 GB RAM
///   NoobAI-XL v1.1   : 6.5 GB SDXL checkpoint              → 6 GB min, 8 GB rec, 16 GB RAM
fn fit_model(kind: ModelKind, gs: &GpuStats) -> FitInfo {
    let (vmin, vrec, rmin): (f32, f32, f32) = match kind {
        ModelKind::ZImage => (8.0, 12.0, 16.0),
        ModelKind::Illustrious => (6.0, 8.0, 16.0),
        ModelKind::SanaSprint => (6.0, 8.0, 16.0),
        ModelKind::NoobAI => (6.0, 8.0, 16.0),
    };
    let cuda = gs.ok && gs.total_mb > 0;
    let have_vram = gs.total_mb as f32 / 1024.0;
    let have_ram = gs.ram_total_gb;
    let free_disk = gs.app_disk_free_gb;
    let need_disk = if model_present(kind) { 0.0 } else { model_bytes(kind) as f32 / 1_000_000_000.0 };
    let vram_state = if !cuda {
        3
    } else if have_vram + 0.05 < vmin {
        2
    } else if have_vram + 0.05 < vrec {
        1
    } else {
        0
    };
    let ram_ok = have_ram <= 0.1 || have_ram + 0.05 >= rmin;
    let disk_ok = free_disk <= 0.1 || free_disk + 0.05 >= need_disk;
    let cpu_low = gs.cpu_threads > 0 && gs.cpu_threads < 4;
    let level = if !cuda {
        FitLevel::NoGpu
    } else if vram_state == 2 || !ram_ok || !disk_ok {
        FitLevel::NoFit
    } else if vram_state == 1 || cpu_low {
        FitLevel::Tight
    } else {
        FitLevel::Fits
    };
    FitInfo { level, cuda, have_vram, vmin, vrec, vram_state, have_ram, need_ram: rmin, ram_ok, free_disk, need_disk, disk_ok, threads: gs.cpu_threads }
}

// ------------------------------------------------------------------ recycle bin + local time
#[repr(C)]
struct ShFileOpStructW {
    hwnd: *mut std::ffi::c_void,
    w_func: u32,
    p_from: *const u16,
    p_to: *mut u16,
    f_flags: u16,
    f_any_operations_aborted: i32,
    h_name_mappings: *mut std::ffi::c_void,
    lpsz_progress_title: *mut u16,
}
#[link(name = "shell32")]
unsafe extern "system" {
    fn SHFileOperationW(lp_file_op: *mut ShFileOpStructW) -> i32;
}

/// Move files to the Windows Recycle Bin (falls back to permanent delete if the shell call fails).
fn recycle_paths(paths: &[PathBuf]) -> bool {
    if paths.is_empty() {
        return true;
    }
    let mut from: Vec<u16> = Vec::new();
    for p in paths {
        from.extend(p.to_string_lossy().encode_utf16());
        from.push(0);
    }
    from.push(0);
    let mut op = ShFileOpStructW {
        hwnd: std::ptr::null_mut(),
        w_func: 3, // FO_DELETE
        p_from: from.as_ptr(),
        p_to: std::ptr::null_mut(),
        // FOF_ALLOWUNDO | FOF_NOCONFIRMATION | FOF_SILENT | FOF_NOERRORUI
        f_flags: 0x0040 | 0x0010 | 0x0004 | 0x0400,
        f_any_operations_aborted: 0,
        h_name_mappings: std::ptr::null_mut(),
        lpsz_progress_title: std::ptr::null_mut(),
    };
    let ok = unsafe { SHFileOperationW(&mut op) } == 0 && op.f_any_operations_aborted == 0;
    if ok {
        return true;
    }
    let mut any = false;
    for p in paths {
        any |= std::fs::remove_file(p).is_ok();
    }
    any
}

#[repr(C)]
#[derive(Default, Clone, Copy)]
struct WinFileTime {
    lo: u32,
    hi: u32,
}
#[repr(C)]
#[derive(Default, Clone, Copy)]
struct WinSystemTime {
    year: u16,
    month: u16,
    day_of_week: u16,
    day: u16,
    hour: u16,
    minute: u16,
    second: u16,
    ms: u16,
}
#[link(name = "kernel32")]
unsafe extern "system" {
    fn FileTimeToLocalFileTime(lp_file_time: *const WinFileTime, lp_local_file_time: *mut WinFileTime) -> i32;
    fn FileTimeToSystemTime(lp_file_time: *const WinFileTime, lp_system_time: *mut WinSystemTime) -> i32;
}

/// Unix milliseconds → local "YYYY-MM-DD HH:MM" (empty string if unknown).
fn fmt_local_datetime(ms: u64) -> String {
    if ms == 0 {
        return String::new();
    }
    let ticks = ms.saturating_mul(10_000).saturating_add(116_444_736_000_000_000);
    let ft = WinFileTime { lo: (ticks & 0xFFFF_FFFF) as u32, hi: (ticks >> 32) as u32 };
    let mut lft = WinFileTime::default();
    let mut st = WinSystemTime::default();
    let ok = unsafe { FileTimeToLocalFileTime(&ft, &mut lft) } != 0 && unsafe { FileTimeToSystemTime(&lft, &mut st) } != 0;
    if !ok {
        return String::new();
    }
    format!("{:04}-{:02}-{:02} {:02}:{:02}", st.year, st.month, st.day, st.hour, st.minute)
}

static MODEL_LOG: OnceLock<Mutex<Vec<(u64, String)>>> = OnceLock::new();
fn model_log() -> &'static Mutex<Vec<(u64, String)>> {
    MODEL_LOG.get_or_init(|| Mutex::new(Vec::new()))
}
fn log_model_event(msg: impl Into<String>) {
    if let Ok(mut lg) = model_log().lock() {
        lg.push((now_millis() as u64, msg.into()));
        if lg.len() > 60 {
            let n = lg.len();
            lg.drain(0..n - 60);
        }
    }
}
fn fmt_log_age(ts: u64) -> String {
    let now = now_millis() as u64;
    let secs = now.saturating_sub(ts) / 1000;
    if secs < 5 {
        ms("now", "الآن")
    } else if secs < 60 {
        if is_ar() {
            format!("قبل {secs} ث")
        } else {
            format!("{secs}s ago")
        }
    } else if secs < 3600 {
        if is_ar() {
            format!("قبل {} د", secs / 60)
        } else {
            format!("{}m ago", secs / 60)
        }
    } else if is_ar() {
        format!("قبل {} س", secs / 3600)
    } else {
        format!("{}h ago", secs / 3600)
    }
}

/// Centered popup (same size & position as Settings) with GPU / VRAM meter + model log.

// ================================================================== runtimes, models & updates
// The installer ships only the app itself. Everything heavy is downloaded on demand into the
// app's own folder:
//   <app>\runtimes\ComfyUI_windows_portable   ComfyUI + embedded Python + PyTorch (runtime)
//   <app>\models\...                          the three models (ComfyUI layout + sana-sprint-0.6b)
//   <app>\data\updates\                       downloaded setup files
// Reinstalling keeps runtimes\ and models\ because they live inside the app folder.

#[derive(Clone)]
struct ModelFileSpec {
    url: &'static str,
    rel: &'static str,
    size: u64,
}

const RUNTIME_FALLBACK_URL: &str = "https://github.com/Comfy-Org/ComfyUI/releases/download/v0.49.0/ComfyUI_windows_portable_nvidia.7z";
const GGUF_NODE_ZIP: &str = "https://github.com/city96/ComfyUI-GGUF/archive/refs/heads/main.zip";
const SEVEN_ZIP_BYTES: &[u8] = include_bytes!("../assets/tools/7zr.exe");

fn model_idx(kind: ModelKind) -> usize {
    match kind {
        ModelKind::ZImage => 0,
        ModelKind::Illustrious => 1,
        ModelKind::SanaSprint => 2,
        ModelKind::NoobAI => 3,
    }
}
fn model_from_idx(i: usize) -> ModelKind {
    match i {
        1 => ModelKind::Illustrious,
        2 => ModelKind::SanaSprint,
        3 => ModelKind::NoobAI,
        _ => ModelKind::ZImage,
    }
}
fn model_file_path(rel: &str) -> PathBuf {
    rel.split('/').fold(models_dir(), |p, seg| p.join(seg))
}

fn model_specs(kind: ModelKind) -> Vec<ModelFileSpec> {
    match kind {
        ModelKind::ZImage => vec![
            ModelFileSpec { url: "https://huggingface.co/unsloth/Z-Image-Turbo-GGUF/resolve/main/z-image-turbo-Q4_K_M.gguf", rel: "diffusion_models/z-image-turbo-Q4_K_M.gguf", size: 3_850_130_496 },
            ModelFileSpec { url: "https://huggingface.co/Comfy-Org/Z-Image-Turbo/resolve/main/split_files/text_encoders/qwen_3_4b_fp8_mixed.safetensors", rel: "text_encoders/qwen_3_4b_fp8_mixed.safetensors", size: 5_631_994_051 },
            ModelFileSpec { url: "https://huggingface.co/Comfy-Org/Z-Image-Turbo/resolve/main/split_files/vae/ae.safetensors", rel: "vae/ae.safetensors", size: 335_304_388 },
        ],
        ModelKind::Illustrious => vec![
            ModelFileSpec { url: "https://huggingface.co/LyliaEngine/waiIllustriousSDXL_v170/resolve/main/waiIllustriousSDXL_v170.safetensors", rel: "checkpoints/waiIllustriousSDXL_v170.safetensors", size: 6_938_040_682 },
        ],
        ModelKind::SanaSprint => vec![
            ModelFileSpec { url: "https://huggingface.co/Efficient-Large-Model/Sana_Sprint_0.6B_1024px_diffusers/resolve/main/model_index.json", rel: "sana-sprint-0.6b/model_index.json", size: 392 },
            ModelFileSpec { url: "https://huggingface.co/Efficient-Large-Model/Sana_Sprint_0.6B_1024px_diffusers/resolve/main/scheduler/scheduler_config.json", rel: "sana-sprint-0.6b/scheduler/scheduler_config.json", size: 160 },
            ModelFileSpec { url: "https://huggingface.co/Efficient-Large-Model/Sana_Sprint_0.6B_1024px_diffusers/resolve/main/text_encoder/config.json", rel: "sana-sprint-0.6b/text_encoder/config.json", size: 890 },
            ModelFileSpec { url: "https://huggingface.co/Efficient-Large-Model/Sana_Sprint_0.6B_1024px_diffusers/resolve/main/text_encoder/model-00001-of-00002.safetensors", rel: "sana-sprint-0.6b/text_encoder/model-00001-of-00002.safetensors", size: 4_988_024_144 },
            ModelFileSpec { url: "https://huggingface.co/Efficient-Large-Model/Sana_Sprint_0.6B_1024px_diffusers/resolve/main/text_encoder/model-00002-of-00002.safetensors", rel: "sana-sprint-0.6b/text_encoder/model-00002-of-00002.safetensors", size: 240_691_624 },
            ModelFileSpec { url: "https://huggingface.co/Efficient-Large-Model/Sana_Sprint_0.6B_1024px_diffusers/resolve/main/text_encoder/model.safetensors.index.json", rel: "sana-sprint-0.6b/text_encoder/model.safetensors.index.json", size: 22_495 },
            ModelFileSpec { url: "https://huggingface.co/Efficient-Large-Model/Sana_Sprint_0.6B_1024px_diffusers/resolve/main/tokenizer/special_tokens_map.json", rel: "sana-sprint-0.6b/tokenizer/special_tokens_map.json", size: 636 },
            ModelFileSpec { url: "https://huggingface.co/Efficient-Large-Model/Sana_Sprint_0.6B_1024px_diffusers/resolve/main/tokenizer/tokenizer.json", rel: "sana-sprint-0.6b/tokenizer/tokenizer.json", size: 34_362_873 },
            ModelFileSpec { url: "https://huggingface.co/Efficient-Large-Model/Sana_Sprint_0.6B_1024px_diffusers/resolve/main/tokenizer/tokenizer.model", rel: "sana-sprint-0.6b/tokenizer/tokenizer.model", size: 4_241_003 },
            ModelFileSpec { url: "https://huggingface.co/Efficient-Large-Model/Sana_Sprint_0.6B_1024px_diffusers/resolve/main/tokenizer/tokenizer_config.json", rel: "sana-sprint-0.6b/tokenizer/tokenizer_config.json", size: 46_996 },
            ModelFileSpec { url: "https://huggingface.co/Efficient-Large-Model/Sana_Sprint_0.6B_1024px_diffusers/resolve/main/transformer/config.json", rel: "sana-sprint-0.6b/transformer/config.json", size: 648 },
            ModelFileSpec { url: "https://huggingface.co/Efficient-Large-Model/Sana_Sprint_0.6B_1024px_diffusers/resolve/main/transformer/diffusion_pytorch_model.safetensors", rel: "sana-sprint-0.6b/transformer/diffusion_pytorch_model.safetensors", size: 1_187_078_584 },
            ModelFileSpec { url: "https://huggingface.co/Efficient-Large-Model/Sana_Sprint_0.6B_1024px_diffusers/resolve/main/vae/config.json", rel: "sana-sprint-0.6b/vae/config.json", size: 1_280 },
            ModelFileSpec { url: "https://huggingface.co/Efficient-Large-Model/Sana_Sprint_0.6B_1024px_diffusers/resolve/main/vae/diffusion_pytorch_model.safetensors", rel: "sana-sprint-0.6b/vae/diffusion_pytorch_model.safetensors", size: 1_249_044_836 },
        ],
        // NoobAI-XL 1.1: full Danbooru + e621 trained SDXL checkpoint, NSFW-capable anime / cartoon / furry
        ModelKind::NoobAI => vec![
            ModelFileSpec { url: "https://huggingface.co/Laxhar/noobai-XL-1.1/resolve/main/NoobAI-XL-v1.1.safetensors", rel: "checkpoints/NoobAI-XL-v1.1.safetensors", size: 7_105_349_958 },
        ],
    }
}
fn model_bytes(kind: ModelKind) -> u64 {
    model_specs(kind).iter().map(|s| s.size).sum()
}
fn model_present(kind: ModelKind) -> bool {
    model_specs(kind).iter().all(|sp| std::fs::metadata(model_file_path(sp.rel)).map(|m| m.len() == sp.size).unwrap_or(false))
}
fn installed_model_keys() -> Vec<&'static str> {
    [ModelKind::ZImage, ModelKind::Illustrious, ModelKind::SanaSprint, ModelKind::NoobAI].iter().filter(|m| model_present(**m)).map(|m| m.key()).collect()
}
fn installed_count() -> usize {
    [ModelKind::ZImage, ModelKind::Illustrious, ModelKind::SanaSprint, ModelKind::NoobAI].iter().filter(|m| model_present(**m)).count()
}
fn first_installed_model() -> Option<ModelKind> {
    [ModelKind::ZImage, ModelKind::Illustrious, ModelKind::SanaSprint, ModelKind::NoobAI].into_iter().find(|m| model_present(*m))
}
fn runtime_present() -> bool {
    python_exe().is_file()
        && portable_dir().join("ComfyUI").join("main.py").is_file()
        && portable_dir().join("ComfyUI").join("custom_nodes").join("ComfyUI-GGUF").join("__init__.py").is_file()
}

fn fmt_mb(n: u64) -> String {
    if n >= 1_000_000_000 {
        format!("{:.1} GB", n as f64 / 1_000_000_000.0)
    } else {
        format!("{:.0} MB", n as f64 / 1_048_576.0)
    }
}

// ------------------------------------------------------------------ manager state
#[derive(Clone, Default)]
struct TaskProg {
    active: bool,
    stage: String,
    done: u64,
    total: u64,
    err: Option<String>,
    #[allow(dead_code)]
    ok: bool,
}
impl TaskProg {
    fn frac(&self) -> f32 {
        if self.total > 0 {
            (self.done as f32 / self.total as f32).clamp(0.0, 1.0)
        } else {
            0.0
        }
    }
}

#[derive(Clone)]
struct UpdateInfo {
    version: String,
    tag: String,
    page_url: String,
    exe_url: Option<String>,
    exe_name: Option<String>,
    #[allow(dead_code)]
    apk_url: Option<String>,
    #[allow(dead_code)]
    notes: String,
}

#[derive(Clone, Default)]
struct MgrState {
    runtime: TaskProg,
    models: [TaskProg; 4],
    update: TaskProg,
    checking: bool,
    checked: bool,
    check_err: Option<String>,
    latest: Option<UpdateInfo>,
}

static MGR: OnceLock<Mutex<MgrState>> = OnceLock::new();
static MGR_CTX: OnceLock<egui::Context> = OnceLock::new();
fn mgr() -> &'static Mutex<MgrState> {
    MGR.get_or_init(|| Mutex::new(MgrState::default()))
}
fn mgr_wake() {
    if let Some(c) = MGR_CTX.get() {
        c.request_repaint();
    }
}
fn mgr_wake_throttled() {
    static LAST: OnceLock<Mutex<Instant>> = OnceLock::new();
    let m = LAST.get_or_init(|| Mutex::new(Instant::now() - Duration::from_secs(1)));
    if let Ok(mut t) = m.lock() {
        if t.elapsed().as_millis() >= 110 {
            *t = Instant::now();
            drop(t);
            mgr_wake();
        }
    }
}
fn mgr_any_active() -> bool {
    mgr().lock().map(|s| s.runtime.active || s.models.iter().any(|m| m.active) || s.update.active || s.checking).unwrap_or(false)
}
fn prog_runtime(f: impl FnOnce(&mut TaskProg)) {
    if let Ok(mut s) = mgr().lock() {
        f(&mut s.runtime);
    }
    mgr_wake_throttled();
}
fn prog_model(i: usize, f: impl FnOnce(&mut TaskProg)) {
    if let Ok(mut s) = mgr().lock() {
        f(&mut s.models[i]);
    }
    mgr_wake_throttled();
}
fn prog_update(f: impl FnOnce(&mut TaskProg)) {
    if let Ok(mut s) = mgr().lock() {
        f(&mut s.update);
    }
    mgr_wake_throttled();
}

// ------------------------------------------------------------------ downloads
/// Streaming download with HTTP-Range resume and retries. Writes into `<dest>.part` and renames
/// it into place only when the whole file arrived. `on_prog(done, total)` is called per chunk.
fn download_to(url: &str, dest: &std::path::Path, on_prog: &dyn Fn(u64, u64)) -> Result<(), String> {
    if let Some(parent) = dest.parent() {
        let _ = std::fs::create_dir_all(parent);
    }
    let mut part_os = dest.as_os_str().to_os_string();
    part_os.push(".part");
    let part = PathBuf::from(part_os);
    let agent = ureq::AgentBuilder::new()
        .timeout_connect(Duration::from_secs(25))
        .timeout_read(Duration::from_secs(90))
        .build();
    let mut tries = 0u32;
    loop {
        let have = std::fs::metadata(&part).map(|m| m.len()).unwrap_or(0);
        let req = if have > 0 { agent.get(url).set("Range", &format!("bytes={have}-")) } else { agent.get(url) };
        let resp = match req.call() {
            Ok(r) => r,
            Err(e) => {
                tries += 1;
                if tries > 14 {
                    return Err(format!("download failed: {e}"));
                }
                thread::sleep(Duration::from_secs(2));
                continue;
            }
        };
        let status = resp.status();
        if status != 200 && status != 206 {
            return Err(format!("server answered HTTP {status}"));
        }
        let mut have = if status == 206 { have } else { 0 };
        if status == 200 && have > 0 {
            let _ = std::fs::remove_file(&part);
            have = 0;
        }
        let total = if status == 206 {
            resp.header("Content-Range").and_then(|h| h.rsplit('/').next()).and_then(|x| x.trim().parse::<u64>().ok()).unwrap_or(0)
        } else {
            resp.header("Content-Length").and_then(|h| h.parse::<u64>().ok()).unwrap_or(0)
        };
        let Ok(mut f) = std::fs::OpenOptions::new().create(true).append(true).open(&part) else {
            return Err("cannot create the download file (disk full?)".into());
        };
        let mut rdr = resp.into_reader();
        let mut buf = vec![0u8; 262144];
        let mut err: Option<String> = None;
        loop {
            match rdr.read(&mut buf) {
                Ok(0) => break,
                Ok(k) => {
                    if let Err(e) = f.write_all(&buf[..k]) {
                        err = Some(format!("disk write failed: {e}"));
                        break;
                    }
                    have += k as u64;
                    on_prog(have, total.max(have));
                }
                Err(e) => {
                    err = Some(format!("connection lost: {e}"));
                    break;
                }
            }
        }
        drop(f);
        if err.is_none() && (total == 0 || have >= total) {
            std::fs::rename(&part, dest).map_err(|e| format!("cannot finalise download: {e}"))?;
            return Ok(());
        }
        if let Some(e) = err {
            tries += 1;
            if tries > 30 {
                return Err(e);
            }
            thread::sleep(Duration::from_secs(2));
        } else {
            tries += 1;
            if tries > 30 {
                return Err("download stalled".into());
            }
        }
    }
}

// ------------------------------------------------------------------ model download / remove
fn start_model_download(kind: ModelKind) {
    let idx = model_idx(kind);
    {
        let Ok(mut s) = mgr().lock() else { return };
        if s.models[idx].active {
            return;
        }
        s.models[idx] = TaskProg { active: true, stage: tr("Preparing…", "جارٍ التحضير…").to_string(), ..Default::default() };
    }
    mgr_wake();
    thread::spawn(move || {
        let res = download_model_inner(kind);
        if let Ok(mut s) = mgr().lock() {
            let p = &mut s.models[idx];
            p.active = false;
            match &res {
                Ok(()) => {
                    p.ok = true;
                    p.err = None;
                    p.stage = tr("Installed", "مثبّت").to_string();
                }
                Err(e) => {
                    p.stage = tr("Download failed", "فشل التنزيل").to_string();
                    p.err = Some(e.clone());
                }
            }
        }
        mgr_wake();
    });
}

fn download_model_inner(kind: ModelKind) -> Result<(), String> {
    let specs = model_specs(kind);
    let total_all: u64 = specs.iter().map(|s| s.size).sum();
    let idx = model_idx(kind);
    let mut done_before = 0u64;
    for (i, sp) in specs.iter().enumerate() {
        let dest = model_file_path(sp.rel);
        if let Ok(md) = std::fs::metadata(&dest) {
            if md.len() == sp.size {
                done_before += sp.size;
                continue;
            }
        }
        let _ = std::fs::remove_file(&dest);
        let base = done_before;
        let fname = sp.rel.rsplit('/').next().unwrap_or(sp.rel).to_string();
        prog_model(idx, |p| {
            p.done = base;
            p.total = total_all;
            p.stage = format!("{} {}/{} · {}", tr("Downloading", "تنزيل"), i + 1, specs.len(), truncate_chars(&fname, 30));
        });
        mgr_wake();
        download_to(sp.url, &dest, &|d, _t| {
            prog_model(idx, |p| {
                p.done = base + d.min(sp.size);
                p.total = total_all;
            });
        })
        .map_err(|e| format!("{}: {e}", fname))?;
        let got = std::fs::metadata(&dest).map(|m| m.len()).unwrap_or(0);
        if got != sp.size {
            let _ = std::fs::remove_file(&dest);
            return Err(format!("{}: size mismatch (got {got}, expected {})", fname, sp.size));
        }
        done_before += sp.size;
        prog_model(idx, |p| p.done = done_before);
    }
    Ok(())
}

fn start_model_remove(kind: ModelKind) {
    let idx = model_idx(kind);
    {
        let Ok(mut s) = mgr().lock() else { return };
        if s.models[idx].active {
            return;
        }
        s.models[idx] = TaskProg { active: true, stage: tr("Removing…", "جارٍ الحذف…").to_string(), ..Default::default() };
    }
    mgr_wake();
    thread::spawn(move || {
        let mut res: Result<(), String> = Ok(());
        for sp in model_specs(kind) {
            let p = model_file_path(sp.rel);
            match std::fs::remove_file(&p) {
                Ok(()) => {}
                Err(e) if e.kind() == std::io::ErrorKind::NotFound => {}
                Err(e) => {
                    res = Err(format!("{}: {e} — stop the servers first (power card)", p.file_name().map(|x| x.to_string_lossy().to_string()).unwrap_or_default()));
                    break;
                }
            }
        }
        if res.is_ok() && kind == ModelKind::SanaSprint {
            let _ = std::fs::remove_dir_all(sana_model_dir());
        }
        if let Ok(mut s) = mgr().lock() {
            let p = &mut s.models[idx];
            p.active = false;
            match &res {
                Ok(()) => {
                    p.ok = false;
                    p.err = None;
                    p.done = 0;
                    p.total = 0;
                    p.stage = tr("Removed", "تم الحذف").to_string();
                }
                Err(e) => {
                    p.stage = tr("Remove failed", "فشل الحذف").to_string();
                    p.err = Some(e.clone());
                }
            }
        }
        mgr_wake();
    });
}

// ------------------------------------------------------------------ runtime install / remove
fn ensure_7zr() -> Result<PathBuf, String> {
    let dir = data_dir().join("tools");
    std::fs::create_dir_all(&dir).map_err(|e| e.to_string())?;
    let exe = dir.join("7zr.exe");
    let need = std::fs::metadata(&exe).map(|m| m.len() != SEVEN_ZIP_BYTES.len() as u64).unwrap_or(true);
    if need {
        std::fs::write(&exe, SEVEN_ZIP_BYTES).map_err(|e| format!("cannot write 7zr.exe: {e}"))?;
    }
    Ok(exe)
}

fn runtime_archive_url() -> String {
    let a = ureq::AgentBuilder::new().timeout(Duration::from_secs(10)).build();
    if let Ok(r) = a.get("https://api.github.com/repos/Comfy-Org/ComfyUI/releases/latest").set("User-Agent", "OpenStudio").call() {
        if let Ok(v) = r.into_json::<serde_json::Value>() {
            if let Some(arr) = v.get("assets").and_then(|x| x.as_array()) {
                for it in arr {
                    if it.get("name").and_then(|x| x.as_str()) == Some("ComfyUI_windows_portable_nvidia.7z") {
                        if let Some(u) = it.get("browser_download_url").and_then(|x| x.as_str()) {
                            if u.starts_with("https://") {
                                return u.to_string();
                            }
                        }
                    }
                }
            }
        }
    }
    RUNTIME_FALLBACK_URL.to_string()
}

fn start_runtime_install() {
    {
        let Ok(mut s) = mgr().lock() else { return };
        if s.runtime.active {
            return;
        }
        s.runtime = TaskProg { active: true, stage: tr("Preparing…", "جارٍ التحضير…").to_string(), ..Default::default() };
    }
    mgr_wake();
    thread::spawn(move || {
        let res = install_runtime_inner();
        if let Ok(mut s) = mgr().lock() {
            let p = &mut s.runtime;
            p.active = false;
            match &res {
                Ok(()) => {
                    p.ok = true;
                    p.err = None;
                    p.stage = tr("Installed", "مثبّت").to_string();
                }
                Err(e) => {
                    p.stage = tr("Install failed", "فشل التثبيت").to_string();
                    p.err = Some(e.clone());
                }
            }
        }
        mgr_wake();
    });
}

fn install_runtime_inner() -> Result<(), String> {
    let runtimes = runtimes_dir();
    std::fs::create_dir_all(&runtimes).map_err(|e| e.to_string())?;
    let archive = runtimes.join("ComfyUI_windows_portable_nvidia.7z");
    if !portable_dir().join("ComfyUI").join("main.py").is_file() {
        let need_dl = std::fs::metadata(&archive).map(|m| m.len() < 1_500_000_000).unwrap_or(true);
        if need_dl {
            let _ = std::fs::remove_file(&archive);
            let url = runtime_archive_url();
            prog_runtime(|p| {
                p.stage = tr("Downloading the runtime (ComfyUI + Python + PyTorch CUDA)", "تنزيل البرامج المطلوبة (ComfyUI + Python + PyTorch CUDA)").to_string();
                p.done = 0;
                p.total = 0;
            });
            mgr_wake();
            download_to(&url, &archive, &|d, t| {
                prog_runtime(|p| {
                    p.done = d;
                    p.total = t;
                });
            })?;
        }
        prog_runtime(|p| {
            p.stage = tr("Extracting the runtime (a few minutes)…", "فك ضغط البرامج المطلوبة (عدة دقائق)…").to_string();
            p.done = 0;
            p.total = 0;
        });
        mgr_wake();
        let sevenz = ensure_7zr()?;
        let _ = std::fs::create_dir_all(data_dir());
        let log = std::fs::File::create(data_dir().join("runtime_install.log")).map_err(|e| e.to_string())?;
        let log2 = log.try_clone().map_err(|e| e.to_string())?;
        let st = Command::new(&sevenz)
            .arg("x")
            .arg(&archive)
            .arg(format!("-o{}", runtimes.display()))
            .arg("-y")
            .arg("-bd")
            .stdout(Stdio::from(log))
            .stderr(Stdio::from(log2))
            .creation_flags(0x08000000)
            .status()
            .map_err(|e| format!("cannot run 7zr: {e}"))?;
        if !st.success() || !portable_dir().join("ComfyUI").join("main.py").is_file() {
            return Err("extracting the runtime failed — see data\\runtime_install.log".into());
        }
        let _ = std::fs::remove_file(&archive);
    }
    // GGUF loader node (needed by Z-Image-Turbo)
    let gguf_dir = portable_dir().join("ComfyUI").join("custom_nodes").join("ComfyUI-GGUF");
    if !gguf_dir.join("__init__.py").is_file() {
        prog_runtime(|p| {
            p.stage = tr("Installing the GGUF loader node (Z-Image)…", "تثبيت محمّل GGUF (لـ Z-Image)…").to_string();
            p.done = 0;
            p.total = 0;
        });
        mgr_wake();
        let zip = runtimes.join("ComfyUI-GGUF.zip");
        download_to(GGUF_NODE_ZIP, &zip, &|_d, _t| {})?;
        let sevenz = ensure_7zr()?;
        let cn = portable_dir().join("ComfyUI").join("custom_nodes");
        let _ = std::fs::create_dir_all(&cn);
        let _ = Command::new(&sevenz)
            .arg("x")
            .arg(&zip)
            .arg(format!("-o{}", cn.display()))
            .arg("-y")
            .arg("-bd")
            .creation_flags(0x08000000)
            .status();
        let _ = std::fs::remove_file(&zip);
        let extracted = cn.join("ComfyUI-GGUF-main");
        if extracted.is_dir() {
            let _ = std::fs::remove_dir_all(&gguf_dir);
            let _ = std::fs::rename(&extracted, &gguf_dir);
        }
        if !gguf_dir.join("__init__.py").is_file() {
            return Err("could not install the GGUF loader node".into());
        }
    }
    // Python packages: diffusers + accelerate for the SANA-Sprint worker, gguf for the GGUF loader
    prog_runtime(|p| {
        p.stage = tr("Installing Python packages (diffusers, accelerate, gguf)…", "تثبيت حزم بايثون (diffusers, accelerate, gguf)…").to_string();
        p.done = 0;
        p.total = 0;
    });
    mgr_wake();
    let py = python_exe();
    if !py.is_file() {
        return Err("embedded Python is missing after extracting the runtime".into());
    }
    let out = Command::new(&py)
        .args(["-s", "-m", "pip", "install", "--no-warn-script-location", "--disable-pip-version-check", "--no-input", "diffusers", "accelerate", "gguf", "sentencepiece", "protobuf"])
        .current_dir(app_dir())
        .creation_flags(0x08000000)
        .output()
        .map_err(|e| format!("pip failed to start: {e}"))?;
    if !out.status.success() {
        let tail: String = String::from_utf8_lossy(&out.stderr).chars().rev().take(260).collect::<String>().chars().rev().collect();
        return Err(format!("pip install failed: {}", tail.replace('\n', " ")));
    }
    Ok(())
}

fn start_runtime_remove() {
    {
        let Ok(mut s) = mgr().lock() else { return };
        if s.runtime.active {
            return;
        }
        s.runtime = TaskProg { active: true, stage: tr("Removing the runtime…", "جارٍ حذف البرامج المطلوبة…").to_string(), ..Default::default() };
    }
    mgr_wake();
    thread::spawn(|| {
        stop_comfy_server();
        thread::sleep(Duration::from_millis(900));
        let mut res: Result<(), String> = Ok(());
        let dir = portable_dir();
        if dir.is_dir() {
            if std::fs::remove_dir_all(&dir).is_err() {
                let _ = Command::new("cmd").args(["/C", "rmdir", "/s", "/q"]).arg(&dir).creation_flags(0x08000000).status();
            }
            if dir.exists() {
                res = Err(tr("Some runtime files are still in use — close OpenStudio and delete runtimes\\ComfyUI_windows_portable manually", "بعض ملفات البرامج قيد الاستخدام — أغلق OpenStudio واحذف المجلد يدويًا").into());
            }
        }
        if let Ok(mut s) = mgr().lock() {
            let p = &mut s.runtime;
            p.active = false;
            match &res {
                Ok(()) => {
                    p.ok = false;
                    p.err = None;
                    p.stage = tr("Removed", "تم الحذف").to_string();
                }
                Err(e) => {
                    p.stage = tr("Remove failed", "فشل الحذف").to_string();
                    p.err = Some(e.clone());
                }
            }
        }
        mgr_wake();
    });
}

// ------------------------------------------------------------------ update check (GitHub releases)
fn parse_semver(v: &str) -> Option<(u32, u32, u32)> {
    let mut s = v.trim().trim_start_matches(['v', 'V']);
    if let Some(i) = s.find(['-', '+']) {
        s = &s[..i];
    }
    let mut it = s.split('.').map(|p| p.parse::<u32>().unwrap_or(0));
    let a = it.next()?;
    Some((a, it.next().unwrap_or(0), it.next().unwrap_or(0)))
}
fn is_newer(latest: &str, current: &str) -> bool {
    match (parse_semver(latest), parse_semver(current)) {
        (Some(a), Some(b)) => a > b,
        _ => false,
    }
}

fn fetch_latest_release() -> Result<Option<UpdateInfo>, String> {
    // 1) GitHub API (rich: asset list + release notes)
    let a = ureq::AgentBuilder::new().timeout(Duration::from_secs(14)).build();
    if let Ok(resp) = a
        .get(&format!("https://api.github.com/repos/{GITHUB_REPO}/releases/latest"))
        .set("User-Agent", "OpenStudio")
        .set("Accept", "application/vnd.github+json")
        .call()
    {
        if let Ok(v) = resp.into_json::<serde_json::Value>() {
            let tag = v.get("tag_name").and_then(|x| x.as_str()).unwrap_or("").to_string();
            if !tag.is_empty() {
                let version = tag.trim_start_matches(['v', 'V']).to_string();
                let mut exe_url = None;
                let mut exe_name = None;
                let mut apk_url = None;
                if let Some(arr) = v.get("assets").and_then(|x| x.as_array()) {
                    for it in arr {
                        let name = it.get("name").and_then(|x| x.as_str()).unwrap_or("");
                        let url = it.get("browser_download_url").and_then(|x| x.as_str()).unwrap_or("");
                        let ln = name.to_ascii_lowercase();
                        if ln.ends_with(".exe") && exe_url.is_none() {
                            exe_url = Some(url.to_string());
                            exe_name = Some(name.to_string());
                        }
                        if ln.ends_with("-universal.apk") && apk_url.is_none() {
                            apk_url = Some(url.to_string());
                        }
                    }
                }
                return Ok(Some(UpdateInfo {
                    version,
                    tag,
                    page_url: v.get("html_url").and_then(|x| x.as_str()).unwrap_or("").to_string(),
                    exe_url,
                    exe_name,
                    apk_url,
                    notes: v.get("body").and_then(|x| x.as_str()).unwrap_or("").chars().take(1500).collect(),
                }));
            }
        }
    }
    // 2) fallback when the API is rate-limited: follow the public releases/latest redirect
    let nav = ureq::AgentBuilder::new().timeout(Duration::from_secs(12)).redirects(0).build();
    let url = format!("https://github.com/{GITHUB_REPO}/releases/latest");
    let loc = match nav.get(&url).set("User-Agent", "OpenStudio").call() {
        Ok(r) => r.header("location").map(|s| s.to_string()),
        Err(ureq::Error::Status(code, r)) if (300..400).contains(&code) => r.header("location").map(|s| s.to_string()),
        _ => None,
    };
    let loc = loc.ok_or_else(|| "GitHub: could not check releases".to_string())?;
    let tag = loc.rsplit('/').next().unwrap_or("").split(['?', '#']).next().unwrap_or("").to_string();
    let version = tag.trim_start_matches(['v', 'V']).to_string();
    if tag.is_empty() || version.is_empty() || !version.chars().next().map(|c| c.is_ascii_digit()).unwrap_or(false) {
        return Err("GitHub: unexpected release redirect".into());
    }
    let base = format!("https://github.com/{GITHUB_REPO}/releases/download/{tag}");
    // the Windows installer asset has the fixed name `openstudio_installer.exe` in every release
    let exe_name = "openstudio_installer.exe".to_string();
    Ok(Some(UpdateInfo {
        version: version.clone(),
        tag: tag.clone(),
        page_url: format!("https://github.com/{GITHUB_REPO}/releases/tag/{tag}"),
        exe_url: Some(format!("{base}/{exe_name}")),
        exe_name: Some(exe_name),
        apk_url: Some(format!("{base}/OpenStudio-{version}-universal.apk")),
        notes: String::new(),
    }))
}

fn spawn_update_check() {
    {
        let Ok(mut s) = mgr().lock() else { return };
        if s.checking {
            return;
        }
        s.checking = true;
        s.check_err = None;
    }
    mgr_wake();
    thread::spawn(|| {
        let mut err = None;
        let mut latest = None;
        match fetch_latest_release() {
            Ok(Some(u)) => {
                if is_newer(&u.version, APP_VERSION) {
                    latest = Some(u);
                }
            }
            Ok(None) => {}
            Err(e) => err = Some(e),
        }
        if let Ok(mut s) = mgr().lock() {
            s.checking = false;
            s.checked = true;
            s.check_err = err;
            s.latest = latest;
        }
        mgr_wake();
    });
}

fn start_update_download() {
    let Some(info) = mgr().lock().ok().and_then(|s| s.latest.clone()) else { return };
    let Some(url) = info.exe_url.clone() else { return };
    {
        let Ok(mut s) = mgr().lock() else { return };
        if s.update.active {
            return;
        }
        s.update = TaskProg { active: true, stage: format!("{} {}…", tr("Downloading OpenStudio", "تنزيل OpenStudio"), info.version), ..Default::default() };
    }
    mgr_wake();
    thread::spawn(move || {
        let name = info.exe_name.clone().unwrap_or_else(|| "openstudio_installer.exe".to_string());
        let dir = data_dir().join("updates");
        let _ = std::fs::create_dir_all(&dir);
        let dest = dir.join(&name);
        let _ = std::fs::remove_file(&dest);
        let res = download_to(&url, &dest, &|d, t| {
            prog_update(|p| {
                p.done = d;
                p.total = t;
            });
        });
        match res {
            Ok(()) => {
                prog_update(|p| {
                    p.active = false;
                    p.ok = true;
                    p.stage = tr("Starting the installer…", "جارٍ تشغيل المثبّت…").to_string();
                });
                mgr_wake();
                // The installer is a standard NSIS setup: `/S` runs it silently, `/D=` sets the
                // install folder (must be the last, unquoted argument). It waits for this app to
                // exit, updates the app folder in place (models / runtimes / data are kept) and then
                // relaunches the new version.
                let mut cmd = Command::new(&dest);
                cmd.arg("/S");
                cmd.raw_arg(format!("/D={}", app_dir().display()));
                match cmd.spawn() {
                    Ok(_) => {
                        thread::sleep(Duration::from_millis(800));
                        std::process::exit(0);
                    }
                    Err(e) => {
                        if let Ok(mut s) = mgr().lock() {
                            s.update.err = Some(format!("could not start the installer: {e}"));
                            s.update.stage = tr("Update failed", "فشل التحديث").to_string();
                        }
                        mgr_wake();
                    }
                }
            }
            Err(e) => {
                if let Ok(mut s) = mgr().lock() {
                    s.update.active = false;
                    s.update.err = Some(e);
                    s.update.stage = tr("Update download failed", "فشل تنزيل التحديث").to_string();
                }
                mgr_wake();
            }
        }
    });
}

// ------------------------------------------------------------------ Runtimes & Models popup (hand-painted modal)
fn draw_mgr_popup(app: &mut StudioApp, ctx: &egui::Context, _actions: &mut Vec<Action>) {
    if !app.mgr_open {
        return;
    }
    let rtl = is_ar();
    let screen = ctx.content_rect();
    let k = anim_bool(ctx, egui::Id::new("mgr_k"), true, 0.16);
    ctx.layer_painter(egui::LayerId::new(egui::Order::Middle, egui::Id::new("mgr_dim_layer")))
        .rect_filled(screen, CornerRadius::same(0), Color32::from_black_alpha((178.0 * k) as u8));
    let snap = mgr().lock().map(|s| s.clone()).unwrap_or_default();
    let gs = gpu_stats().lock().map(|g| g.clone()).unwrap_or_default();
    let fits: [FitInfo; 4] = [fit_model(ModelKind::ZImage, &gs), fit_model(ModelKind::Illustrious, &gs), fit_model(ModelKind::SanaSprint, &gs), fit_model(ModelKind::NoobAI, &gs)];
    let has_cuda = gs.ok && gs.total_mb > 0;
    let detecting = gs.cpu_name.is_empty() && gs.ram_total_gb <= 0.0 && !gs.ok;
    let card_w = 700.0_f32.min(screen.width() - 24.0);
    let card_h = 656.0_f32.min(screen.height() - 12.0);
    let card_pos = egui::pos2(screen.center().x - card_w * 0.5, screen.center().y - card_h * 0.5);
    let mut close = false;
    let mut do_check = false;
    let mut do_update = false;
    let mut do_runtime = 0u8; // 1 install / retry, 2 remove
    let mut do_all = false;
    let mut do_dl: Option<usize> = None;
    let mut do_rm: Option<usize> = None;
    let mut do_folder = false;
    let mut do_uninstall = false;
    egui::Area::new(egui::Id::new("mgr_area")).order(egui::Order::Foreground).fixed_pos(card_pos).show(ctx, |ui| {
        let (card, _) = ui.allocate_exact_size(Vec2::new(card_w, card_h), egui::Sense::click());
        ui.multiply_opacity(k);
        let p = ui.painter().clone();
        p.rect_filled(card, CornerRadius::same(18), rgb(16, 17, 20));
        p.rect_stroke(card, CornerRadius::same(18), Stroke::new(1.0, c_border_hi()), egui::StrokeKind::Inside);
        let left = card.left() + 22.0;
        let right = card.right() - 22.0;
        let iw = right - left;
        let x0 = if rtl { right } else { left };
        let al = if rtl { Align2::RIGHT_CENTER } else { Align2::LEFT_CENTER };
        let trail = |w: f32| if rtl { left } else { right - w };
        let f_label = FontId::new(10.5, FontFamily::Name(Arc::from("mono-medium")));
        let f_mono = FontId::new(10.5, FontFamily::Monospace);
        let f_mono_s = FontId::new(10.0, FontFamily::Monospace);
        let f_title = FontId::new(14.0, FontFamily::Name(Arc::from("sans-medium")));
        let f_btn = FontId::new(11.5, FontFamily::Name(Arc::from("mono-medium")));
        let f_chip = FontId::new(10.0, FontFamily::Name(Arc::from("mono-medium")));
        // meters a button's width from its own label (so text can never clip)
        let btn_w = |ui: &egui::Ui, label: &str, glyph: Option<&str>| -> f32 {
            let tw = ui.fonts_mut(|f| f.layout_no_wrap(T(label), f_btn.clone(), c_text()).size().x);
            if glyph.is_some() {
                (tw + 40.0).ceil()
            } else {
                (tw + 28.0).ceil()
            }
        };
        // painted pill button with vertical centring and auto-measured text
        let btn = |ui: &mut egui::Ui, id: &str, rect: Rect, label: &str, glyph: Option<&str>, primary: bool, enabled: bool, danger: bool| -> bool {
            let resp = if enabled {
                ui.interact(rect, ui.id().with(("mgrbtn", id.to_string())), egui::Sense::click()).on_hover_cursor(egui::CursorIcon::PointingHand)
            } else {
                ui.interact(rect, ui.id().with(("mgrbtn", id.to_string())), egui::Sense::hover())
            };
            let hv = if enabled { anim_bool(ui.ctx(), egui::Id::new(("mgrbtn_hv", id.to_string())), resp.hovered(), 0.1) } else { 0.0 };
            let base = if primary { c_accent() } else { rgb(24, 26, 30) };
            let hov = if primary { rgb(255, 190, 110) } else { c_card_hi() };
            let rad = CornerRadius::same((rect.height() * 0.5) as u8);
            p.rect_filled(rect, rad, if enabled { lerp_color(base, hov, hv) } else { rgb(22, 24, 27) });
            let stroke = if !enabled {
                c_border()
            } else if primary {
                c_accent()
            } else if danger {
                rgb(120, 62, 62)
            } else {
                lerp_color(c_border(), c_border_hi(), hv)
            };
            p.rect_stroke(rect, rad, Stroke::new(1.0, stroke), egui::StrokeKind::Inside);
            let fg = if !enabled {
                c_dim()
            } else if primary {
                rgb(20, 14, 6)
            } else if danger {
                lerp_color(c_red(), c_text(), 0.25 + 0.45 * hv)
            } else {
                lerp_color(c_muted(), c_text(), hv)
            };
            let lbl = T(label);
            if let Some(g) = glyph {
                if rtl {
                    paint_icon(&p, egui::pos2(rect.right() - 17.0, rect.center().y), g, 12.0, fg);
                    p.text(egui::pos2(rect.right() - 28.0, rect.center().y), Align2::RIGHT_CENTER, lbl, f_btn.clone(), fg);
                } else {
                    paint_icon(&p, egui::pos2(rect.left() + 17.0, rect.center().y), g, 12.0, fg);
                    p.text(egui::pos2(rect.left() + 28.0, rect.center().y), Align2::LEFT_CENTER, lbl, f_btn.clone(), fg);
                }
            } else {
                p.text(rect.center(), Align2::CENTER_CENTER, lbl, f_btn.clone(), fg);
            }
            enabled && resp.clicked()
        };
        let bar = |rect: Rect, frac: f32| {
            let rad = CornerRadius::same((rect.height() * 0.5).ceil().min(4.0) as u8);
            p.rect_filled(rect, rad, rgb(38, 41, 46));
            let f = frac.clamp(0.0, 1.0);
            if f > 0.002 {
                let fr = if rtl {
                    Rect::from_min_max(egui::pos2(rect.right() - rect.width() * f, rect.top()), rect.max)
                } else {
                    Rect::from_min_max(rect.min, egui::pos2(rect.left() + rect.width() * f, rect.bottom()))
                };
                p.rect_filled(fr, rad, c_accent());
            }
        };
        let chip_pill = |rect: Rect, txt: &str, col: Color32| {
            let (cr, cg, cb) = (col.r(), col.g(), col.b());
            p.rect_filled(rect, CornerRadius::same((rect.height() * 0.5) as u8), Color32::from_rgba_unmultiplied(cr, cg, cb, 22));
            p.rect_stroke(rect, CornerRadius::same((rect.height() * 0.5) as u8), Stroke::new(1.0, Color32::from_rgba_unmultiplied(cr, cg, cb, 110)), egui::StrokeKind::Inside);
            p.text(rect.center(), Align2::CENTER_CENTER, txt.to_string(), f_chip.clone(), col);
        };

        // ---------- header ----------
        let mut y = card.top() + 10.0;
        p.text(egui::pos2(x0, y + 15.0), al, T(tr("Runtimes & Models", "البرامج والنماذج")), FontId::new(20.0, FontFamily::Name(Arc::from("sans-medium"))), c_text());
        let close_rect = Rect::from_min_size(egui::pos2(trail(28.0), y + 1.0), Vec2::splat(28.0));
        if btn(ui, "close", close_rect, "", Some(IC_X), false, true, false) {
            close = true;
        }
        y += 30.0;
        p.text(
            egui::pos2(x0, y + 8.0),
            al,
            T(&format!("OpenStudio v{APP_VERSION} · {}", tr("everything is stored inside the app folder", "كل شيء يُحفظ داخل مجلد التطبيق"))),
            f_mono.clone(),
            c_dim(),
        );
        y += 16.0;

        // ---------- THIS PC (hardware the models will run on) ----------
        let hrow = Rect::from_min_size(egui::pos2(left, y), Vec2::new(iw, 50.0));
        p.rect_filled(hrow, CornerRadius::same(12), rgb(20, 22, 26));
        p.rect_stroke(hrow, CornerRadius::same(12), Stroke::new(1.0, c_border()), egui::StrokeKind::Inside);
        let (hchip_txt, hchip_col) = if detecting {
            (T(tr("detecting…", "جارٍ الكشف…")), c_muted())
        } else if has_cuda {
            (T(tr("CUDA ready", "CUDA جاهز")), c_green())
        } else {
            (T(tr("GPU not supported", "كرت الشاشة غير مدعوم")), c_red())
        };
        let hcw = ui.fonts_mut(|f| f.layout_no_wrap(hchip_txt.clone(), f_chip.clone(), hchip_col).size().x) + 28.0;
        let hcrect = Rect::from_min_size(egui::pos2(trail(hcw + 10.0), hrow.top() + 5.0), Vec2::new(hcw, 22.0));
        chip_pill(hcrect, &hchip_txt, hchip_col);
        let hclip = if rtl {
            Rect::from_min_max(egui::pos2(hrow.left() + 12.0, hrow.top()), egui::pos2(hrow.right() - 12.0, hrow.bottom()))
        } else {
            Rect::from_min_max(egui::pos2(hrow.left() + 12.0, hrow.top()), egui::pos2(hcrect.left() - 8.0, hrow.bottom()))
        };
        let hp = p.with_clip_rect(hclip);
        let hcy1 = hrow.top() + 16.0;
        let hcy2 = hrow.top() + 36.0;
        let dot_c = if has_cuda { c_green() } else if detecting { c_muted() } else { c_red() };
        p.circle_filled(egui::pos2(if rtl { hrow.right() - 17.0 } else { hrow.left() + 17.0 }, hcy1), 3.6, dot_c);
        let htx = if rtl { hrow.right() - 28.0 } else { hrow.left() + 28.0 };
        let g1: String = if has_cuda {
            format!("{} · {} GB VRAM · driver {}", gs.name, fmt_gb0(gs.total_mb as f32 / 1024.0), gs.driver)
        } else if detecting {
            tr("Detecting your hardware…", "جارٍ الكشف عن عتاد الجهاز…").to_string()
        } else if gs.gpu_adapters.is_empty() {
            tr("No NVIDIA GPU detected — CUDA is not available", "لم يُعثر على كرت NVIDIA — CUDA غير متاح").to_string()
        } else {
            format!("{}: {} — {}", tr("GPU", "كرت الشاشة"), gs.gpu_adapters.join(", "), tr("no NVIDIA CUDA", "بدون NVIDIA CUDA"))
        };
        hp.text(egui::pos2(htx, hcy1), al, T(&g1), FontId::new(13.0, FontFamily::Name(Arc::from("sans-medium"))), c_text());
        let mut g2_parts: Vec<String> = Vec::new();
        if !gs.cpu_name.is_empty() {
            let cpu_short = gs.cpu_name.trim().trim_end_matches(" Processor").trim_end_matches(" CPU").trim();
            g2_parts.push(format!("{} {} ({}C/{}T)", tr("CPU", "المعالج"), cpu_short, gs.cpu_cores, gs.cpu_threads));
        }
        if gs.ram_total_gb > 0.0 {
            g2_parts.push(format!("{} {} GB ({} GB {})", tr("RAM", "الذاكرة"), fmt_gb0(gs.ram_total_gb), fmt_gb0((gs.ram_total_gb - gs.ram_used_gb).max(0.0)), tr("free", "متاح")));
        }
        if gs.app_disk_free_gb > 0.0 {
            g2_parts.push(format!("{} {} {} GB {}", tr("Disk", "القرص"), gs.app_disk_label, fmt_gb0(gs.app_disk_free_gb), tr("free", "متاح")));
        }
        if g2_parts.is_empty() {
            g2_parts.push(tr("Reading CPU, RAM and disk…", "جارٍ قراءة المعالج والذاكرة والقرص…").to_string());
        }
        hp.text(egui::pos2(htx, hcy2), al, T(&g2_parts.join("  ·  ")), f_mono.clone(), c_muted());
        y += 50.0 + 8.0;

        // ---------- RUNTIME ----------
        p.text(egui::pos2(x0, y + 8.0), al, T(tr("RUNTIME", "البرامج المطلوبة")), f_label.clone(), c_muted());
        y += 16.0;
        let rrow = Rect::from_min_size(egui::pos2(left, y), Vec2::new(iw, 56.0));
        p.rect_filled(rrow, CornerRadius::same(12), rgb(22, 24, 28));
        p.rect_stroke(rrow, CornerRadius::same(12), Stroke::new(1.0, c_border()), egui::StrokeKind::Inside);
        let rt = &snap.runtime;
        let rt_installed = runtime_present();
        let (rdot, rtitle, rsub, rsub_col) = if rt.active {
            (c_accent(), T(tr("ComfyUI runtime — setting up", "برنامج ComfyUI — جارٍ التجهيز")), T(&rt.stage), c_accent())
        } else if rt_installed {
            (
                c_green(),
                T(tr("ComfyUI runtime — installed", "برنامج ComfyUI — مثبّت")),
                T(tr("ComfyUI 0.49 · Python 3.13 · PyTorch CUDA · diffusers (SANA) · GGUF loader", "ComfyUI 0.49 · Python 3.13 · PyTorch CUDA · diffusers (SANA) · محمّل GGUF")),
                c_muted(),
            )
        } else if let Some(e) = &rt.err {
            (c_red(), T(tr("ComfyUI runtime — install failed", "برنامج ComfyUI — فشل التثبيت")), T(&truncate_chars(e, 76)), c_red())
        } else {
            let (sub, col) = if !has_cuda && !detecting {
                (T(tr("Needed to run the models — no NVIDIA GPU (CUDA) detected on this PC", "مطلوب لتشغيل النماذج — لم يُعثر على كرت NVIDIA (CUDA) على هذا الجهاز")), c_red())
            } else {
                (T(tr("Needed to run the models · ~2 GB download · needs an NVIDIA GPU", "مطلوب لتشغيل النماذج · تنزيل ~2 غيغابايت · يحتاج كرت NVIDIA")), c_muted())
            };
            (c_amber(), T(tr("ComfyUI runtime — not installed", "برنامج ComfyUI — غير مثبّت")), sub, col)
        };
        let rdot_x = if rtl { rrow.right() - 18.0 } else { rrow.left() + 18.0 };
        let rtx = if rtl { rrow.right() - 30.0 } else { rrow.left() + 30.0 };
        if rt.active {
            p.circle_filled(egui::pos2(rdot_x, rrow.top() + 15.0), 4.0, rdot);
            p.text(egui::pos2(rtx, rrow.top() + 15.0), al, rtitle, f_title.clone(), c_text());
            let rclip = Rect::from_min_max(egui::pos2(rrow.left() + 14.0, rrow.top()), egui::pos2(rrow.right() - 14.0, rrow.top() + 34.0));
            p.with_clip_rect(rclip).text(egui::pos2(rtx, rrow.top() + 29.0), al, rsub, f_mono.clone(), rsub_col);
            let brect = Rect::from_min_max(egui::pos2(rrow.left() + 14.0, rrow.top() + 36.0), egui::pos2(rrow.right() - 14.0, rrow.top() + 41.0));
            bar(brect, rt.frac());
            let nums = if rt.total > 0 {
                format!("{} / {}  ·  {:.0}%", fmt_mb(rt.done), fmt_mb(rt.total), rt.frac() * 100.0)
            } else {
                tr("working…", "جارٍ العمل…").to_string()
            };
            p.text(egui::pos2(if rtl { brect.right() } else { brect.left() }, rrow.top() + 48.0), al, T(&nums), f_mono_s.clone(), c_dim());
        } else {
            let (blbl, bid, bglyph, bprimary, baction) = if rt_installed {
                (tr("Remove", "حذف"), "rt_rm", Some(IC_TRASH), false, 2u8)
            } else {
                (if rt.err.is_some() { tr("Retry", "إعادة المحاولة") } else { tr("Install", "تثبيت") }, "rt_in", Some(IC_DOWNLOAD), true, 1u8)
            };
            let bw = btn_w(ui, blbl, bglyph);
            let brect = Rect::from_min_size(egui::pos2(trail(bw + 12.0), rrow.top() + 14.0), Vec2::new(bw, 28.0));
            p.circle_filled(egui::pos2(rdot_x, rrow.top() + 19.0), 4.0, rdot);
            p.text(egui::pos2(rtx, rrow.top() + 19.0), al, rtitle, f_title.clone(), c_text());
            let rclip = if rtl {
                Rect::from_min_max(egui::pos2(brect.right() + 8.0, rrow.top() + 26.0), egui::pos2(rrow.right() - 10.0, rrow.bottom()))
            } else {
                Rect::from_min_max(egui::pos2(rrow.left() + 12.0, rrow.top() + 26.0), egui::pos2(brect.left() - 8.0, rrow.bottom()))
            };
            p.with_clip_rect(rclip).text(egui::pos2(rtx, rrow.top() + 38.0), al, rsub, f_mono.clone(), rsub_col);
            if btn(ui, bid, brect, blbl, bglyph, bprimary, true, baction == 2) {
                do_runtime = baction;
            }
        }
        y += 56.0 + 8.0;

        // ---------- MODELS ----------
        let any_missing = (0..4).any(|i| !model_present(model_from_idx(i)));
        let any_active = snap.models.iter().any(|m| m.active) || snap.runtime.active || snap.update.active;
        p.text(egui::pos2(x0, y + 10.0), al, T(tr("MODELS", "النماذج")), f_label.clone(), c_muted());
        let all_lbl = tr("Download all", "تنزيل الكل");
        let all_w = btn_w(ui, all_lbl, Some(IC_DOWNLOAD));
        let all_rect = Rect::from_min_size(egui::pos2(trail(all_w), y), Vec2::new(all_w, 22.0));
        let all_enabled = any_missing && !any_active;
        if btn(ui, "dlall", all_rect, all_lbl, Some(IC_DOWNLOAD), false, all_enabled, false) {
            do_all = true;
        }
        y += 24.0;
        for i in 0..4usize {
            let kind = model_from_idx(i);
            let mp = &snap.models[i];
            let fit = &fits[i];
            let installed = model_present(kind);
            let mrow = Rect::from_min_size(egui::pos2(left, y), Vec2::new(iw, 76.0));
            p.rect_filled(mrow, CornerRadius::same(12), rgb(22, 24, 28));
            p.rect_stroke(mrow, CornerRadius::same(12), Stroke::new(1.0, c_border()), egui::StrokeKind::Inside);
            let icon_c = egui::pos2(if rtl { mrow.right() - 34.0 } else { mrow.left() + 34.0 }, mrow.center().y);
            paint_model_icon(ui, icon_c, kind, 30.0);
            let mtx = if rtl { mrow.right() - 64.0 } else { mrow.left() + 64.0 };
            let title_cy = mrow.top() + 17.0;
            let meta_cy = mrow.top() + 36.0;
            let det_cy = mrow.top() + 56.0;

            // right side of line 1: action button + compatibility chip (auto widths, never clipped)
            let act_lbl = if installed { tr("Remove", "حذف") } else { tr("Download", "تنزيل") };
            let act_glyph = if installed { Some(IC_TRASH) } else { Some(IC_DOWNLOAD) };
            let bw = btn_w(ui, act_lbl, act_glyph);
            let brect = Rect::from_min_size(egui::pos2(trail(bw + 12.0), title_cy - 14.0), Vec2::new(bw, 28.0));
            let ctxt = fit.chip();
            let cw = ui.fonts_mut(|f| f.layout_no_wrap(ctxt.clone(), f_chip.clone(), c_text()).size().x) + 24.0;
            let crect = Rect::from_min_size(egui::pos2(if rtl { brect.right() + 8.0 } else { brect.left() - 8.0 - cw }, title_cy - 11.0), Vec2::new(cw, 22.0));
            let tclip = if rtl {
                Rect::from_min_max(egui::pos2(crect.right() + 6.0, mrow.top()), egui::pos2(mrow.right() - 2.0, mrow.bottom()))
            } else {
                Rect::from_min_max(egui::pos2(mrow.left() + 2.0, mrow.top()), egui::pos2(crect.left() - 6.0, mrow.bottom()))
            };
            p.with_clip_rect(tclip).text(egui::pos2(mtx, title_cy), al, T(kind.short()), f_title.clone(), c_text());
            chip_pill(crect, &ctxt, fit.color());

            if mp.active {
                let mclip = Rect::from_min_max(egui::pos2(mrow.left() + 64.0, mrow.top()), egui::pos2(mrow.right() - 12.0, mrow.bottom()));
                p.with_clip_rect(mclip).text(egui::pos2(mtx, meta_cy), al, T(&mp.stage), f_mono.clone(), c_accent());
                let prect = Rect::from_min_max(egui::pos2(mrow.left() + 64.0, mrow.top() + 46.0), egui::pos2(mrow.right() - 14.0, mrow.top() + 52.0));
                bar(prect, mp.frac());
                let nums = if mp.total > 0 {
                    format!("{} / {}  ·  {:.0}%", fmt_mb(mp.done), fmt_mb(mp.total), mp.frac() * 100.0)
                } else {
                    tr("working…", "جارٍ العمل…").to_string()
                };
                p.text(egui::pos2(mtx, mrow.top() + 62.0), al, T(&nums), f_mono_s.clone(), c_dim());
            } else {
                // line 2: size + state, then what the model needs
                let sz = fmt_mb(model_bytes(kind));
                let (msub, msub_col) = if let Some(e) = &mp.err {
                    (T(&format!("{}: {}", tr("failed", "فشل"), truncate_chars(e, 72))), c_red())
                } else if installed {
                    (T(&format!("{} · {}", sz, tr("installed", "مثبّت"))), c_green())
                } else {
                    (T(&format!("{} · {}", sz, tr("not installed", "غير مثبّت"))), c_dim())
                };
                let meta_w = ui.fonts_mut(|f| f.layout_no_wrap(msub.clone(), f_mono.clone(), msub_col).size().x);
                let needs = if mp.err.is_some() {
                    String::new()
                } else if fit.need_disk > 0.0 {
                    format!("—  {} {:.0} GB VRAM · {:.0} GB RAM · {:.0} GB {}", tr("needs", "يحتاج"), fit.vrec, fit.need_ram, fit.need_disk, tr("disk", "قرص"))
                } else {
                    format!("—  {} {:.0} GB VRAM · {:.0} GB RAM", tr("needs", "يحتاج"), fit.vrec, fit.need_ram)
                };
                let mclip2 = Rect::from_min_max(egui::pos2(mrow.left() + 12.0, mrow.top()), egui::pos2(mrow.right() - 12.0, mrow.bottom()));
                let m2 = p.with_clip_rect(mclip2);
                let nx = if rtl { mtx - meta_w - 8.0 } else { mtx + meta_w + 8.0 };
                m2.text(egui::pos2(mtx, meta_cy), al, msub, f_mono.clone(), msub_col);
                if !needs.is_empty() {
                    m2.text(egui::pos2(nx, meta_cy), al, T(&needs), f_mono_s.clone(), c_dim());
                }
                // line 3: per-component hardware check (VRAM · RAM · Disk · CPU)
                let dim_c = c_dim();
                let (vram_en, vram_ar, vcol) = if !fit.cuda {
                    ("VRAM: no NVIDIA GPU".to_string(), "VRAM: لا يوجد كرت NVIDIA".to_string(), c_red())
                } else if fit.vram_state == 2 {
                    (format!("VRAM {}/{} GB: too low", fmt_gb0(fit.have_vram), fmt_gb0(fit.vmin)), format!("VRAM {}/{} GB: منخفض جدًا", fmt_gb0(fit.have_vram), fmt_gb0(fit.vmin)), c_red())
                } else if fit.vram_state == 1 {
                    (
                        format!("VRAM {}/{} GB: tight (offload)", fmt_gb0(fit.have_vram), fmt_gb0(fit.vrec)),
                        format!("VRAM {}/{} GB: ضيق (تفريغ جزئي)", fmt_gb0(fit.have_vram), fmt_gb0(fit.vrec)),
                        c_amber(),
                    )
                } else {
                    (format!("VRAM {}/{} GB: OK", fmt_gb0(fit.have_vram), fmt_gb0(fit.vrec)), format!("VRAM {}/{} GB: جيد", fmt_gb0(fit.have_vram), fmt_gb0(fit.vrec)), c_green())
                };
                let (ram_en, ram_ar, rcol) = if fit.have_ram <= 0.1 {
                    ("RAM: …".to_string(), "RAM: …".to_string(), dim_c)
                } else if !fit.ram_ok {
                    (format!("RAM {}/{} GB: too low", fmt_gb0(fit.have_ram), fmt_gb0(fit.need_ram)), format!("RAM {}/{} GB: منخفضة", fmt_gb0(fit.have_ram), fmt_gb0(fit.need_ram)), c_red())
                } else {
                    (format!("RAM {}/{} GB: OK", fmt_gb0(fit.have_ram), fmt_gb0(fit.need_ram)), format!("RAM {}/{} GB: جيد", fmt_gb0(fit.have_ram), fmt_gb0(fit.need_ram)), c_green())
                };
                let (dsk_en, dsk_ar, dcol) = if fit.free_disk <= 0.1 {
                    ("Disk: …".to_string(), "القرص: …".to_string(), dim_c)
                } else if fit.need_disk <= 0.0 {
                    (format!("Disk {} GB: OK", fmt_gb0(fit.free_disk)), format!("القرص {} GB: جيد", fmt_gb0(fit.free_disk)), c_green())
                } else if !fit.disk_ok {
                    (format!("Disk {}/{} GB: not enough", fmt_gb0(fit.free_disk), fmt_gb0(fit.need_disk)), format!("القرص {}/{} GB: غير كافٍ", fmt_gb0(fit.free_disk), fmt_gb0(fit.need_disk)), c_red())
                } else {
                    (format!("Disk {}/{} GB: OK", fmt_gb0(fit.free_disk), fmt_gb0(fit.need_disk)), format!("القرص {}/{} GB: جيد", fmt_gb0(fit.free_disk), fmt_gb0(fit.need_disk)), c_green())
                };
                let (cpu_en, cpu_ar, ccol) = if fit.threads == 0 {
                    ("CPU: …".to_string(), "المعالج: …".to_string(), dim_c)
                } else if fit.threads < 4 {
                    (format!("CPU {}T: low", fit.threads), format!("المعالج {} خيوط: منخفض", fit.threads), c_amber())
                } else {
                    (format!("CPU {}T: OK", fit.threads), format!("المعالج {} خيوط: جيد", fit.threads), c_green())
                };
                let dclip = if rtl {
                    Rect::from_min_max(egui::pos2(mrow.left() + 10.0, mrow.top() + 43.0), egui::pos2(mtx, mrow.bottom() - 2.0))
                } else {
                    Rect::from_min_max(egui::pos2(mtx, mrow.top() + 43.0), egui::pos2(mrow.right() - 10.0, mrow.bottom() - 2.0))
                };
                let dp = p.with_clip_rect(dclip);
                if rtl {
                    let line = format!("{}  ·  {}  ·  {}  ·  {}", vram_ar, ram_ar, dsk_ar, cpu_ar);
                    dp.text(egui::pos2(mtx, det_cy), Align2::RIGHT_CENTER, T(&line), f_mono_s.clone(), fit.color());
                } else {
                    let sep = "  ·  ";
                    let mut rx = mtx;
                    for (j, (tx_, col_)) in [(vram_en, vcol), (ram_en, rcol), (dsk_en, dcol), (cpu_en, ccol)].into_iter().enumerate() {
                        if j > 0 {
                            let sw = ui.fonts_mut(|f| f.layout_no_wrap(sep.to_string(), f_mono_s.clone(), dim_c).size().x);
                            dp.text(egui::pos2(rx, det_cy), Align2::LEFT_CENTER, sep, f_mono_s.clone(), dim_c);
                            rx += sw;
                        }
                        let w = ui.fonts_mut(|f| f.layout_no_wrap(tx_.clone(), f_mono_s.clone(), col_).size().x);
                        dp.text(egui::pos2(rx, det_cy), Align2::LEFT_CENTER, tx_, f_mono_s.clone(), col_);
                        rx += w;
                    }
                }
                // action button (Download is disabled when the free disk cannot hold the model)
                if installed {
                    if btn(ui, &format!("rm{i}"), brect, act_lbl, act_glyph, false, true, true) {
                        do_rm = Some(i);
                    }
                } else if fit.disk_ok || fit.free_disk <= 0.1 {
                    if btn(ui, &format!("dl{i}"), brect, act_lbl, act_glyph, true, true, false) {
                        do_dl = Some(i);
                    }
                } else {
                    let _ = btn(ui, &format!("dl{i}"), brect, act_lbl, act_glyph, true, false, false);
                }
            }
            y += 76.0 + 4.0;
        }
        y += 4.0;

        // ---------- UPDATE ----------
        p.text(egui::pos2(x0, y + 8.0), al, T(tr("UPDATE", "التحديثات")), f_label.clone(), c_muted());
        y += 16.0;
        let urow = Rect::from_min_size(egui::pos2(left, y), Vec2::new(iw, 50.0));
        p.rect_filled(urow, CornerRadius::same(12), rgb(22, 24, 28));
        p.rect_stroke(urow, CornerRadius::same(12), Stroke::new(1.0, c_border()), egui::StrokeKind::Inside);
        let up = &snap.update;
        let utx = if rtl { urow.right() - 14.0 } else { urow.left() + 14.0 };
        let (ut_title, ut_sub, ut_col) = if up.active {
            (T(&up.stage), T(if up.total > 0 { format!("{} / {}  ·  {:.0}%", fmt_mb(up.done), fmt_mb(up.total), up.frac() * 100.0) } else { tr("working…", "جارٍ العمل…").to_string() }.as_str()), c_accent())
        } else if let Some(e) = &up.err {
            (T(tr("Update download failed", "فشل تنزيل التحديث")), T(&truncate_chars(e, 60)), c_red())
        } else if let Some(u) = &snap.latest {
            (T(&format!("{} {}", tr("Update available:", "يتوفر تحديث:"), u.tag)), T(&format!("v{APP_VERSION} → v{}", u.version)), c_amber())
        } else if snap.checking {
            (T(tr("Checking for updates…", "جارٍ التحقق من التحديثات…")), T(&format!("{} v{APP_VERSION}", tr("installed", "المثبّت"))), c_muted())
        } else if let Some(e) = &snap.check_err {
            (T(tr("Couldn't check for updates", "تعذّر التحقق من التحديثات")), T(&truncate_chars(e, 60)), c_red())
        } else if snap.checked {
            (T(tr("You have the latest version", "لديك أحدث إصدار")), T(&format!("v{APP_VERSION} · {}", tr("up to date", "محدَّث"))), c_green())
        } else {
            (T(tr("Installed version", "الإصدار المثبّت")), T(&format!("v{APP_VERSION} · {}", tr("updates come from GitHub releases", "التحديثات من إصدارات GitHub"))), c_muted())
        };
        if up.active {
            p.text(egui::pos2(utx, urow.top() + 16.0), al, ut_title, f_title.clone(), c_text());
            p.text(egui::pos2(utx, urow.top() + 33.0), al, ut_sub, f_mono.clone(), ut_col);
            let brect = Rect::from_min_max(egui::pos2(urow.left() + 14.0, urow.top() + 40.0), egui::pos2(urow.right() - 14.0, urow.top() + 45.0));
            bar(brect, up.frac());
        } else {
            let (btn_lbl, btn_id): (&str, &'static str) = if let Some(u) = &snap.latest {
                if u.exe_url.is_some() {
                    (&format!("{} v{}", tr("Update to", "تحديث إلى"), u.version), "do_update")
                } else {
                    (tr("Check for updates", "التحقق من التحديثات"), "do_check")
                }
            } else {
                (tr("Check for updates", "التحقق من التحديثات"), "do_check")
            };
            let is_update = btn_id == "do_update";
            let bglyph = if is_update { Some(IC_DOWNLOAD) } else { Some(IC_REFRESH) };
            let bw = btn_w(ui, btn_lbl, bglyph);
            let brect = Rect::from_min_size(egui::pos2(trail(bw + 12.0), urow.top() + 11.0), Vec2::new(bw, 28.0));
            let uclip = if rtl {
                Rect::from_min_max(egui::pos2(brect.right() + 8.0, urow.top()), egui::pos2(urow.right() - 6.0, urow.bottom()))
            } else {
                Rect::from_min_max(egui::pos2(urow.left() + 6.0, urow.top()), egui::pos2(brect.left() - 8.0, urow.bottom()))
            };
            let utp = p.with_clip_rect(uclip);
            utp.text(egui::pos2(utx, urow.top() + 17.0), al, ut_title, f_title.clone(), c_text());
            utp.text(egui::pos2(utx, urow.top() + 36.0), al, ut_sub, f_mono.clone(), ut_col);
            if is_update {
                if btn(ui, btn_id, brect, btn_lbl, bglyph, true, true, false) {
                    do_update = true;
                }
            } else if btn(ui, btn_id, brect, btn_lbl, bglyph, false, !snap.checking, false) {
                do_check = true;
            }
        }
        y += 50.0 + 8.0;

        // ---------- footer ----------
        let fy = y.min(card.bottom() - 40.0);
        let done_w = 92.0_f32;
        let done_rect = Rect::from_min_size(egui::pos2(if rtl { left } else { right - done_w }, fy), Vec2::new(done_w, 30.0));
        if btn(ui, "done", done_rect, tr("Done", "تم"), None, true, true, false) {
            close = true;
        }
        let of_lbl = tr("Open folder", "فتح المجلد");
        let of_w = btn_w(ui, of_lbl, Some(IC_FOLDER_OPEN));
        let of_rect = Rect::from_min_size(egui::pos2(if rtl { right - of_w } else { left }, fy), Vec2::new(of_w, 30.0));
        if btn(ui, "open_folder", of_rect, of_lbl, Some(IC_FOLDER_OPEN), false, true, false) {
            do_folder = true;
        }
        if app_dir().join("uninstall.exe").is_file() {
            let un_lbl = tr("Uninstall", "إزالة التطبيق");
            let un_w = btn_w(ui, un_lbl, Some(IC_TRASH));
            let ux = if rtl { of_rect.left() - 8.0 - un_w } else { of_rect.right() + 8.0 };
            let un_rect = Rect::from_min_size(egui::pos2(ux, fy), Vec2::new(un_w, 30.0));
            if btn(ui, "uninstall", un_rect, un_lbl, Some(IC_TRASH), false, true, true) {
                do_uninstall = true;
            }
        }
    });
    // ---- apply the clicks outside the closure
    if close {
        app.mgr_open = false;
    }
    if do_folder {
        let _ = Command::new("explorer.exe").arg(app_dir()).spawn();
    }
    if do_uninstall {
        let u = app_dir().join("uninstall.exe");
        if u.is_file() {
            let _ = Command::new(&u).spawn();
            app.mgr_open = false;
        }
    }
    if do_check {
        spawn_update_check();
    }
    if do_update {
        start_update_download();
    }
    if do_runtime == 1 {
        start_runtime_install();
    } else if do_runtime == 2 {
        start_runtime_remove();
    }
    if let Some(i) = do_dl {
        start_model_download(model_from_idx(i));
    }
    if let Some(i) = do_rm {
        start_model_remove(model_from_idx(i));
    }
    if do_all {
        if !runtime_present() && !snap.runtime.active {
            start_runtime_install();
        }
        for i in 0..3usize {
            let kind = model_from_idx(i);
            if !model_present(kind) && !snap.models[i].active {
                start_model_download(kind);
            }
        }
    }
}
/// "from PC" / "from phone" for the hero card.
fn vram_origin_text(origin: u8) -> String {
    if origin == VRAM_BY_PHONE {
        if is_ar() { "من الهاتف".to_string() } else { "from phone".to_string() }
    } else if origin == VRAM_BY_COMFY {
        if is_ar() { "من ComfyUI".to_string() } else { "from ComfyUI".to_string() }
    } else if is_ar() {
        "من الحاسوب".to_string()
    } else {
        "from PC".to_string()
    }
}
/// Compact elapsed time for the "working for …" line.
fn vram_short_dur(secs: u64) -> String {
    if secs < 60 {
        if is_ar() { format!("{secs} ث") } else { format!("{secs}s") }
    } else if secs < 3600 {
        if is_ar() { format!("{} د", secs / 60) } else { format!("{}m", secs / 60) }
    } else if is_ar() {
        format!("{} س", secs / 3600)
    } else {
        format!("{}h", secs / 3600)
    }
}

/// "Model & System" — a dropdown popover anchored right under the top-bar VRAM pill (no centered
/// modal, no dimmed backdrop): live VRAM owner (PC or phone), system bars, model fit and the model
/// log, scrolling inside itself on short windows.
fn draw_gpu_popup(app: &mut StudioApp, ctx: &egui::Context, actions: &mut Vec<Action>) {
    if !app.gpu_open {
        return;
    }
    let rtl = is_ar();
    let screen = ctx.content_rect();
    let t = ctx.input(|i| i.time);
    let k = anim_bool(ctx, egui::Id::new("gpu_k"), true, 0.14);
    let v = vram_snapshot();
    let gs = gpu_stats().lock().map(|g| g.clone()).unwrap_or_default();

    // ---- geometry: directly below the VRAM pill (mirrored in RTL), height capped to the window ----
    let pop_w = 500.0_f32.min((screen.width() - 20.0).max(260.0));
    let anchor = if app.gpu_anchor == Rect::NOTHING {
        let x = if rtl { screen.left() + 234.0 } else { screen.right() - 234.0 - 116.0 };
        Rect::from_min_size(egui::pos2(x, 44.0), Vec2::new(116.0, 26.0))
    } else {
        app.gpu_anchor
    };
    let px = (if rtl { anchor.left() } else { anchor.right() - pop_w }).clamp(screen.left() + 10.0, (screen.right() - pop_w - 10.0).max(screen.left() + 10.0));
    let base_y = anchor.bottom() + 8.0;
    let py = base_y - (1.0 - k) * 7.0;
    // the card can never extend past the bottom edge of the app window
    let max_h = (screen.bottom() - 10.0 - base_y).max(150.0);
    let body_max = (max_h - 24.0).max(120.0); // frame inner margins 12 + 12

    // ---- hero state: the model that is really loaded / working in VRAM right now ----
    let working = v.active.is_some();
    let hero_model = v.active.or(v.resident);
    let hero_origin = if v.active.is_some() { v.active_origin } else { v.origin };
    let loading = working && v.loading;
    let (status_txt, status_col): (String, Color32) = if let Some(_am) = v.active {
        if loading {
            (T(tr("LOADING INTO VRAM…", "جارٍ التحميل إلى الذاكرة…")), c_accent())
        } else {
            (T(tr("GENERATING…", "قيد التوليد…")), c_accent())
        }
    } else if v.resident.is_some() {
        (T(tr("LOADED · IDLE", "محمّل · خامل")), c_green())
    } else {
        (T(tr("VRAM FREE", "الذاكرة فارغة")), c_muted())
    };
    let pulse = if working { 0.55 + 0.45 * ((t * 4.0).sin() as f32).abs() } else { 1.0 };

    let area = egui::Area::new(egui::Id::new("gpu_area"))
        .order(egui::Order::Foreground)
        .fixed_pos(egui::pos2(px, py))
        .constrain(false)
        .show(ctx, |ui| {
            ui.set_width(pop_w);
            ui.multiply_opacity(k);
            egui::Frame::default()
                .fill(rgb(17, 18, 21))
                .stroke(Stroke::new(1.0, c_border_hi()))
                .corner_radius(14)
                .inner_margin(Margin::same(12))
                .shadow(egui::epaint::Shadow { offset: [0, 10], blur: 32, spread: 0, color: Color32::from_black_alpha(130) })
                .show(ui, |ui| {
                    // The whole card is one scroll area (wheel / drag): the top "in VRAM" block is
                    // not pinned, the scrollbar is hidden, and the height never leaves the window.
                    ui.allocate_ui_with_layout(Vec2::new(ui.available_width(), body_max), Layout::top_down(Align::Min), |ui| {
                        ui.set_width(ui.available_width());
                        egui::ScrollArea::vertical()
                            .id_salt("gpu_scroll")
                            .max_height(body_max)
                            .auto_shrink([false, true])
                            .scroll_bar_visibility(egui::scroll_area::ScrollBarVisibility::AlwaysHidden)
                            .show(ui, |ui| {
                                ui.set_width(ui.available_width());

                                // ---------- header ----------
                                let hw = ui.available_width();
                                ui.allocate_ui_with_layout(Vec2::new(hw, 26.0), if rtl { Layout::right_to_left(Align::Center) } else { Layout::left_to_right(Align::Center) }, |ui| {
                                    ui.spacing_mut().item_spacing.x = 7.0;
                                    let live_col = if working { c_accent() } else { c_green() };
                                    let (r, _) = ui.allocate_exact_size(Vec2::new(7.0, 7.0), egui::Sense::hover());
                                    let live_pulse = if working { pulse } else if v.resident.is_some() { 0.95 } else { 0.3 };
                                    ui.painter().circle_filled(r.center(), 3.0, live_col.gamma_multiply(live_pulse));
                                    ui.label(RichText::new(T(tr("Model & System", "النموذج والنظام"))).font(FontId::new(15.0, FontFamily::Name(Arc::from("sans-medium")))).color(c_text()));
                                    let rem = ui.available_width();
                                    if rem > 30.0 {
                                        ui.add_space(rem - 28.0);
                                    }
                                    if icon_button(ui, "gpu_close", 26.0, false, IC_X).clicked() {
                                        app.gpu_open = false;
                                    }
                                });
                                ui.add_space(8.0);

                                // ---------- "in VRAM now" card: the model actually in VRAM + who loaded it ----------
                                let hero_stroke = if working { c_accent_soft() } else { c_border() };
                                let hero_fill = if working { rgb(26, 22, 17) } else { rgb(22, 24, 28) };
                                egui::Frame::default()
                                    .fill(hero_fill)
                                    .stroke(Stroke::new(1.0, hero_stroke))
                                    .corner_radius(12)
                                    .inner_margin(Margin::symmetric(12, 10))
                                    .show(ui, |ui| {
                                        let w = ui.available_width();
                                        // caption
                                        ui.allocate_ui_with_layout(Vec2::new(w, 16.0), if rtl { Layout::right_to_left(Align::Center) } else { Layout::left_to_right(Align::Center) }, |ui| {
                                            ui.spacing_mut().item_spacing.x = 5.0;
                                            ui.label(icon(IC_MEMORY_STICK, 11.5, c_dim()));
                                            ui.label(mono(T(tr("IN VRAM NOW", "في ذاكرة كارت الشاشة الآن")), 9.5, c_dim()));
                                        });

                                        // model icon + name (reading start) … status chip (reading end)
                                        let (row, _) = ui.allocate_exact_size(Vec2::new(w, 38.0), egui::Sense::hover());
                                        let p = ui.painter().clone();
                                        let cy = row.center().y;
                                        let chip_font = FontId::new(9.5, FontFamily::Name(Arc::from("mono-medium")));
                                        let cw = ui.fonts_mut(|f| f.layout_no_wrap(status_txt.clone(), chip_font.clone(), status_col).size().x) + 32.0;
                                        let crect = Rect::from_min_size(egui::pos2(if rtl { row.left() } else { row.right() - cw }, cy - 11.0), Vec2::new(cw, 22.0));
                                        let (sr, sg, sb) = (status_col.r(), status_col.g(), status_col.b());
                                        p.rect_filled(crect, CornerRadius::same(11), Color32::from_rgba_unmultiplied(sr, sg, sb, 20));
                                        p.rect_stroke(crect, CornerRadius::same(11), Stroke::new(1.0, Color32::from_rgba_unmultiplied(sr, sg, sb, 105)), egui::StrokeKind::Inside);
                                        let cdot_x = if rtl { crect.right() - 11.0 } else { crect.left() + 11.0 };
                                        p.circle_filled(egui::pos2(cdot_x, cy), 3.0, status_col.gamma_multiply(pulse));
                                        p.text(
                                            egui::pos2(if rtl { crect.right() - 20.0 } else { crect.left() + 20.0 }, cy),
                                            if rtl { Align2::RIGHT_CENTER } else { Align2::LEFT_CENTER },
                                            status_txt.clone(),
                                            chip_font.clone(),
                                            status_col.gamma_multiply(0.72 + 0.28 * pulse),
                                        );
                                        if let Some(m) = hero_model {
                                            let icon_x = if rtl { row.right() - 16.0 } else { row.left() + 16.0 };
                                            match m {
                                                VramOwnerKind::Image(mk) => paint_model_icon(ui, egui::pos2(icon_x, cy), mk, 28.0),
                                                VramOwnerKind::Animation => paint_icon(&p, egui::pos2(icon_x, cy), IC_CLAPPERBOARD, 26.0, c_accent()),
                                            }
                                            let f = FontId::new(16.0, FontFamily::Name(Arc::from("sans-medium")));
                                            let name = T(m.label());
                                            let nx = if rtl { icon_x - 24.0 } else { icon_x + 24.0 };
                                            p.text(egui::pos2(nx, cy), if rtl { Align2::RIGHT_CENTER } else { Align2::LEFT_CENTER }, name, f, c_text());
                                        } else {
                                            let f = FontId::new(14.0, FontFamily::Name(Arc::from("sans-medium")));
                                            p.text(
                                                egui::pos2(if rtl { row.right() } else { row.left() }, cy),
                                                if rtl { Align2::RIGHT_CENTER } else { Align2::LEFT_CENTER },
                                                T(tr("No model loaded", "لا يوجد نموذج محمّل")),
                                                f,
                                                c_muted(),
                                            );
                                        }

                                        if let Some(_m) = hero_model {
                                            // source (PC / phone / ComfyUI icon + text) · state · timing
                                            let w2 = ui.available_width();
                                            ui.allocate_ui_with_layout(Vec2::new(w2, 20.0), if rtl { Layout::right_to_left(Align::Center) } else { Layout::left_to_right(Align::Center) }, |ui| {
                                                ui.spacing_mut().item_spacing.x = 6.0;
                                                let (glyph, gcol) = match hero_origin {
                                                    VRAM_BY_PHONE => (IC_SMARTPHONE, rgb(147, 197, 253)),
                                                    VRAM_BY_COMFY => (IC_ZAP, c_muted()),
                                                    _ => (IC_MONITOR, c_muted()),
                                                };
                                                ui.label(icon(glyph, 12.5, gcol));
                                                let by = vram_origin_text(hero_origin);
                                                let now_s = (now_millis() as u64) / 1000;
                                                let detail = if working {
                                                    let dur = vram_short_dur(now_s.saturating_sub(v.active_since / 1000));
                                                    if loading {
                                                        if is_ar() { format!("{by} · جارٍ التحميل منذ {dur}") } else { format!("{by} · loading for {dur}") }
                                                    } else if is_ar() {
                                                        format!("{by} · يعمل منذ {dur}")
                                                    } else {
                                                        format!("{by} · working for {dur}")
                                                    }
                                                } else {
                                                    let age = fmt_log_age(v.since);
                                                    if is_ar() { format!("{by} · محمّل {age}") } else { format!("{by} · loaded {age}") }
                                                };
                                                ui.label(mono(detail, 11.5, c_text().gamma_multiply(0.86)));
                                            });

                                            // while a job runs: Stop button (PC job or phone job) + lock hint
                                            if working {
                                                ui.add_space(2.0);
                                                let w3 = ui.available_width();
                                                ui.allocate_ui_with_layout(Vec2::new(w3, 28.0), if rtl { Layout::right_to_left(Align::Center) } else { Layout::left_to_right(Align::Center) }, |ui| {
                                                    ui.spacing_mut().item_spacing.x = 8.0;
                                                    let stop_w = 86.0_f32;
                                                    let (rect, resp) = ui.allocate_exact_size(Vec2::new(stop_w, 26.0), egui::Sense::click());
                                                    let resp = resp.on_hover_cursor(egui::CursorIcon::PointingHand).on_hover_text(T(tr("Stop the running generation", "إيقاف التوليد الجاري")));
                                                    let hv = anim_bool(ui.ctx(), "gpu_stop_hv", resp.hovered(), 0.10);
                                                    let p = ui.painter();
                                                    let bg = lerp_color(rgb(46, 28, 28), rgb(78, 39, 36), hv);
                                                    p.rect_filled(rect, CornerRadius::same(8), bg);
                                                    p.rect_stroke(rect, CornerRadius::same(8), Stroke::new(1.0, lerp_color(rgb(122, 62, 60), c_red(), hv)), egui::StrokeKind::Inside);
                                                    let fg = lerp_color(c_red(), Color32::WHITE, hv * 0.55);
                                                    let lbl = T(tr("Stop", "إيقاف"));
                                                    let icx = if rtl { rect.right() - 17.0 } else { rect.left() + 17.0 };
                                                    paint_icon(p, egui::pos2(icx, rect.center().y), IC_SQUARE, 9.5, fg);
                                                    let tx = if rtl { icx - 12.0 } else { icx + 12.0 };
                                                    p.text(egui::pos2(tx, rect.center().y), if rtl { Align2::RIGHT_CENTER } else { Align2::LEFT_CENTER }, lbl, FontId::new(11.5, FontFamily::Name(Arc::from("mono-medium"))), fg);
                                                    if resp.clicked() {
                                                        actions.push(Action::StopAny);
                                                    }
                                                    let rem = ui.available_width().max(10.0);
                                                    let hint = ms("another model loads when this job finishes", "يُحمَّل نموذج آخر بعد انتهاء هذه المهمة");
                                                    let hfont = FontId::new(10.5, FontFamily::Monospace);
                                                    let htxt = trunc_vis_os(ui, &hint, &hfont, c_muted(), rem - 4.0);
                                                    ui.label(RichText::new(htxt).font(hfont).color(c_accent().gamma_multiply(0.85)));
                                                });
                                            }
                                        } else {
                                            let hint = ms(
                                                "The next generation loads its model here — from the PC or from the phone.",
                                                "سيُحمَّل نموذج التوليد التالي هنا — من الحاسوب أو من الهاتف.",
                                            );
                                            let w3 = ui.available_width();
                                            let font = FontId::new(10.5, FontFamily::Monospace);
                                            let lines = word_wrap_lines(ui, &hint, font.clone(), w3 - 4.0);
                                            let lh = 15.5;
                                            let (rect, _) = ui.allocate_exact_size(Vec2::new(w3, lines.len() as f32 * lh + 2.0), egui::Sense::hover());
                                            let p = ui.painter();
                                            for (i, ln) in lines.iter().enumerate() {
                                                let ly = rect.top() + i as f32 * lh + 8.0;
                                                if rtl {
                                                    p.text(egui::pos2(rect.right() - 2.0, ly), Align2::RIGHT_CENTER, T(ln), font.clone(), c_dim());
                                                } else {
                                                    p.text(egui::pos2(rect.left() + 2.0, ly), Align2::LEFT_CENTER, ln.clone(), font.clone(), c_dim());
                                                }
                                            }
                                        }
                                    });
                                ui.add_space(8.0);

                                // ---------- ComfyUI status ----------
                                {
                                    let (lbl, col) = if app.comfy_up {
                                        (T(tr("ComfyUI online", "ComfyUI متصل")), c_green())
                                    } else if app.comfy_starting {
                                        (T(tr("ComfyUI starting…", "جارٍ تشغيل ComfyUI…")), c_amber())
                                    } else {
                                        (T(tr("ComfyUI offline", "ComfyUI غير متصل")), c_red())
                                    };
                                    let w = ui.available_width();
                                    ui.allocate_ui_with_layout(Vec2::new(w, 22.0), if rtl { Layout::right_to_left(Align::Center) } else { Layout::left_to_right(Align::Center) }, |ui| {
                                        ui.spacing_mut().item_spacing.x = 6.0;
                                        let (r, _) = ui.allocate_exact_size(Vec2::new(7.0, 7.0), egui::Sense::hover());
                                        let cpulse = if app.comfy_up { 0.75 + 0.25 * ((t * 2.2).sin() as f32) } else { 1.0 };
                                        ui.painter().circle_filled(r.center(), 3.2, col.gamma_multiply(cpulse));
                                        ui.label(mono(lbl, 11.5, col));
                                        ui.label(mono("·  http://127.0.0.1:8188", 10.5, c_dim()));
                                    });
                                }
                                ui.add_space(8.0);

                                // ---------- system monitor: CPU · GPU · RAM · VRAM + slim disk bars ----------
                                setting_section(ui, tr("SYSTEM MONITOR", "مراقبة النظام"));
                                ui.add_space(2.0);
                                if gs.ok {
                                    let w = ui.available_width();
                                    let info_font = FontId::new(11.5, FontFamily::Monospace);
                                    let info_raw = format!("{}  ·  driver {}", gs.name, gs.driver);
                                    let info = trunc_vis_os(ui, &info_raw, &info_font, c_muted(), w - 6.0);
                                    ui.allocate_ui_with_layout(Vec2::new(w, 20.0), if rtl { Layout::right_to_left(Align::Center) } else { Layout::left_to_right(Align::Center) }, |ui| {
                                        ui.label(mono(info, 11.5, c_muted()));
                                    });
                                    if !gs.cpu_name.is_empty() || gs.ram_total_gb > 0.0 {
                                        let hw_raw = format!(
                                            "{} {} · {}C/{}T · {} GB RAM · {} {} {} GB {}",
                                            tr("CPU", "المعالج"), gs.cpu_name, gs.cpu_cores, gs.cpu_threads, fmt_gb0(gs.ram_total_gb),
                                            tr("disk", "القرص"), gs.app_disk_label, fmt_gb0(gs.app_disk_free_gb), tr("free", "متاح")
                                        );
                                        let hw_font = FontId::new(10.5, FontFamily::Monospace);
                                        let hw = trunc_vis_os(ui, &hw_raw, &hw_font, c_dim(), w - 6.0);
                                        ui.allocate_ui_with_layout(Vec2::new(w, 18.0), if rtl { Layout::right_to_left(Align::Center) } else { Layout::left_to_right(Align::Center) }, |ui| {
                                            ui.label(mono(hw, 10.5, c_dim()));
                                        });
                                    }
                                    ui.add_space(3.0);
                                    let light = is_light();
                                    let tot = gs.total_mb as f32 / 1024.0;
                                    let used = gs.used_mb as f32 / 1024.0;
                                    let vram_frac = (used / tot.max(0.1)).clamp(0.0, 1.0);
                                    let ram_frac = (gs.ram_used_gb / gs.ram_total_gb.max(0.1)).clamp(0.0, 1.0);
                                    let gpu_frac = (gs.util as f32 / 100.0).clamp(0.0, 1.0);
                                    let cpu_frac = (gs.cpu_pct as f32 / 100.0).clamp(0.0, 1.0);
                                    let col_cpu = if light { Color32::from_rgb(37, 99, 235) } else { Color32::from_rgb(88, 166, 255) };
                                    let col_gpu = rgb(74, 222, 128);
                                    let col_ram = if light { Color32::from_rgb(8, 145, 178) } else { Color32::from_rgb(34, 211, 238) };
                                    let col_vram = if light { Color32::from_rgb(202, 138, 4) } else { Color32::from_rgb(232, 179, 60) };
                                    let col_disk = if light { Color32::from_rgb(124, 58, 237) } else { Color32::from_rgb(167, 139, 250) };
                                    let bar_row = |ui: &mut egui::Ui, label: &str, value: &str, frac: f32, col: Color32, bh: f32, tick: bool| {
                                        let w = ui.available_width();
                                        let row_h = 14.0 + bh + 6.0;
                                        let (rect, _) = ui.allocate_exact_size(Vec2::new(w, row_h), egui::Sense::hover());
                                        let p = ui.painter();
                                        let lab = T(label);
                                        let val = value.to_string();
                                        let lf = FontId::new(12.0, FontFamily::Monospace);
                                        let vf = FontId::new(12.0, FontFamily::Monospace);
                                        if rtl {
                                            p.text(egui::pos2(rect.right(), rect.top() + 7.0), Align2::RIGHT_CENTER, lab, lf, c_muted());
                                            p.text(egui::pos2(rect.left(), rect.top() + 7.0), Align2::LEFT_CENTER, val, vf, c_text());
                                        } else {
                                            p.text(egui::pos2(rect.left(), rect.top() + 7.0), Align2::LEFT_CENTER, lab, lf, c_muted());
                                            p.text(egui::pos2(rect.right(), rect.top() + 7.0), Align2::RIGHT_CENTER, val, vf, c_text());
                                        }
                                        let bar = Rect::from_min_max(egui::pos2(rect.left(), rect.top() + 16.0), egui::pos2(rect.right(), rect.top() + 16.0 + bh));
                                        let rad = CornerRadius::same((bh * 0.5).ceil().min(5.0) as u8);
                                        p.rect_filled(bar, rad, rgb(38, 40, 43));
                                        let f = frac.clamp(0.0, 1.0);
                                        if f > 0.001 {
                                            let fill = if rtl {
                                                Rect::from_min_max(egui::pos2((bar.right() - bar.width() * f).max(bar.left()), bar.top()), bar.max)
                                            } else {
                                                Rect::from_min_max(bar.min, egui::pos2((bar.left() + bar.width() * f).min(bar.right()), bar.bottom()))
                                            };
                                            p.rect_filled(fill, rad, col);
                                        }
                                        if tick {
                                            let tx = if rtl { bar.right() - bar.width() * f } else { bar.left() + bar.width() * f };
                                            let tx = tx.clamp(bar.left() + 1.0, bar.right() - 1.0);
                                            p.line_segment([egui::pos2(tx, bar.top() - 2.0), egui::pos2(tx, bar.bottom() + 2.0)], Stroke::new(1.6, Color32::from_gray(235)));
                                        }
                                    };
                                    bar_row(ui, "CPU", &format!("{}%", gs.cpu_pct), cpu_frac, col_cpu, 8.0, false);
                                    bar_row(ui, "GPU", &format!("{}%  ·  {}°C", gs.util, gs.temp), gpu_frac, col_gpu, 8.0, false);
                                    bar_row(ui, "RAM", &format!("{:.1} / {:.1} GB", gs.ram_used_gb, gs.ram_total_gb), ram_frac, col_ram, 8.0, false);
                                    bar_row(ui, tr("VRAM", "ذاكرة كارت الشاشة"), &format!("{:.1} / {:.1} GB", used, tot), vram_frac, col_vram, 10.0, true);
                                    if !gs.disks.is_empty() {
                                        ui.add_space(2.0);
                                        let w = ui.available_width();
                                        ui.allocate_ui_with_layout(Vec2::new(w, 16.0), if rtl { Layout::right_to_left(Align::Center) } else { Layout::left_to_right(Align::Center) }, |ui| {
                                            ui.label(mono(T(tr("DISK", "القرص")), 10.5, c_dim()));
                                        });
                                        for d in gs.disks.iter().take(4) {
                                            let df = (d.used_gb / d.total_gb.max(0.1)).clamp(0.0, 1.0);
                                            bar_row(ui, &d.label, &format!("{:.0} / {:.0} GB  ·  {:.0}%", d.used_gb, d.total_gb, df * 100.0), df, col_disk, 5.0, false);
                                        }
                                    }
                                } else {
                                    ui.label(mono(T(tr("GPU stats unavailable (nvidia-smi not found)", "إحصاءات كارت الشاشة غير متاحة (nvidia-smi غير موجود)")), 12.0, c_muted()));
                                }
                                ui.add_space(8.0);

                                // ---------- model fit: every model vs this PC (VRAM · RAM · disk · CPU) ----------
                                setting_section(ui, tr("MODEL FIT — THIS PC", "ملاءمة النماذج — هذا الجهاز"));
                                ui.add_space(2.0);
                                for kind in [ModelKind::ZImage, ModelKind::Illustrious, ModelKind::SanaSprint, ModelKind::NoobAI] {
                                    let fit = fit_model(kind, &gs);
                                    let w = ui.available_width();
                                    let (rect, fresp) = ui.allocate_exact_size(Vec2::new(w, 26.0), egui::Sense::hover());
                                    let p = ui.painter().clone();
                                    let cy = rect.center().y;
                                    paint_model_icon(ui, egui::pos2(if rtl { rect.right() - 12.0 } else { rect.left() + 12.0 }, cy), kind, 18.0);
                                    let name = T(kind.short());
                                    let nf = FontId::new(12.0, FontFamily::Name(Arc::from("sans-medium")));
                                    if rtl {
                                        p.text(egui::pos2(rect.right() - 28.0, cy), Align2::RIGHT_CENTER, name, nf, c_text());
                                    } else {
                                        p.text(egui::pos2(rect.left() + 28.0, cy), Align2::LEFT_CENTER, name, nf, c_text());
                                    }
                                    let chip_txt = fit.chip();
                                    let cf = FontId::new(10.0, FontFamily::Name(Arc::from("mono-medium")));
                                    let cw = ui.fonts_mut(|f| f.layout_no_wrap(chip_txt.clone(), cf.clone(), c_text()).size().x) + 22.0;
                                    let col = fit.color();
                                    let crect = Rect::from_min_size(egui::pos2(if rtl { rect.left() + 6.0 } else { rect.right() - 6.0 - cw }, cy - 10.0), Vec2::new(cw, 20.0));
                                    let (cr, cg, cb) = (col.r(), col.g(), col.b());
                                    p.rect_filled(crect, CornerRadius::same(10), Color32::from_rgba_unmultiplied(cr, cg, cb, 22));
                                    p.rect_stroke(crect, CornerRadius::same(10), Stroke::new(1.0, Color32::from_rgba_unmultiplied(cr, cg, cb, 110)), egui::StrokeKind::Inside);
                                    p.text(crect.center(), Align2::CENTER_CENTER, chip_txt, cf, col);
                                    let need_raw = format!("{} {:.0} GB VRAM · {:.0} GB RAM", tr("needs", "يحتاج"), fit.vrec, fit.need_ram);
                                    let need = T(&need_raw);
                                    let need_font = FontId::new(10.0, FontFamily::Monospace);
                                    let need_w = ui.fonts_mut(|f| f.layout_no_wrap(need.clone(), need_font.clone(), c_dim()).size().x);
                                    let avail_mid = if rtl { crect.right() - (rect.right() - 28.0) } else { crect.left() - (rect.left() + 28.0) };
                                    if avail_mid > need_w + 16.0 {
                                        if rtl {
                                            p.text(egui::pos2(crect.right() + 8.0, cy), Align2::RIGHT_CENTER, need, need_font, c_dim());
                                        } else {
                                            p.text(egui::pos2(crect.left() - 8.0, cy), Align2::RIGHT_CENTER, need, need_font, c_dim());
                                        }
                                    }
                                    let hover_raw = format!(
                                        "{}: {:.0} GB VRAM ({} {:.0} GB) · {} {:.0} / {:.0} GB · {:.0} GB {} · {:.0} GB {}",
                                        kind.short(), fit.have_vram, tr("needs", "يحتاج"), fit.vrec,
                                        tr("RAM", "الذاكرة"), fit.have_ram, fit.need_ram,
                                        fit.free_disk, tr("disk free", "مساحة قرص متاحة"),
                                        fit.need_disk, tr("needs to download", "مطلوب للتنزيل")
                                    );
                                    let _ = fresp.on_hover_text(T(&hover_raw));
                                }
                                ui.add_space(8.0);

                                // ---------- model log ----------
                                setting_section(ui, tr("MODEL LOG", "سجل النموذج"));
                                ui.add_space(2.0);
                                let entries: Vec<(u64, String)> = model_log().lock().map(|lg| lg.iter().rev().take(4).cloned().collect()).unwrap_or_default();
                                if entries.is_empty() {
                                    ui.label(prop(T(tr("No events yet.", "لا توجد أحداث بعد.")), 12.0, c_dim()));
                                } else {
                                    for (ts, msg) in entries {
                                        let age = T(&fmt_log_age(ts));
                                        let txt = T(&truncate_chars(&msg, 64));
                                        let w = ui.available_width();
                                        ui.allocate_ui_with_layout(Vec2::new(w, 22.0), if rtl { Layout::right_to_left(Align::Center) } else { Layout::left_to_right(Align::Center) }, |ui| {
                                            ui.spacing_mut().item_spacing.x = 7.0;
                                            let (r, _) = ui.allocate_exact_size(Vec2::new(8.0, 8.0), egui::Sense::hover());
                                            ui.painter().circle_filled(r.center(), 2.6, c_accent().gamma_multiply(0.85));
                                            ui.label(mono(txt, 11.5, c_muted()));
                                            let rem = ui.available_width();
                                            let aw = ui.fonts_mut(|f| f.layout_no_wrap(age.clone(), FontId::new(10.5, FontFamily::Monospace), c_dim()).size().x);
                                            if rem > aw + 6.0 {
                                                ui.add_space(rem - aw);
                                            }
                                            ui.label(mono(age, 10.5, c_dim()));
                                        });
                                    }
                                }
                                ui.add_space(2.0);
                            });
                    });
                });
        });

    // click anywhere outside the dropdown (and outside the pill that toggles it) closes it — like a menu
    let popup_rect = area.response.rect;
    let pressed = ctx.input(|i| i.pointer.any_pressed());
    let ptr = ctx.input(|i| i.pointer.interact_pos());
    if pressed && ptr.map(|pp| !popup_rect.contains(pp) && !anchor.contains(pp)).unwrap_or(false) {
        app.gpu_open = false;
    }
}

/// LoRA popover in the prompt bar: install list (enable / strength / delete), plus a downloader for
/// direct .safetensors links. Enabled LoRAs compatible with the chosen model are injected into every
/// prompt automatically (trigger words in the positive text + LoraLoader nodes in the graph).
fn draw_lora_popup(app: &mut StudioApp, ctx: &egui::Context, actions: &mut Vec<Action>) {
    if !app.lora_open {
        return;
    }
    let rtl = is_ar();
    let screen = ctx.content_rect();
    let k = anim_bool(ctx, egui::Id::new("lora_k"), true, 0.14);
    let pop_w = 470.0_f32.min((screen.width() - 20.0).max(280.0));
    let anchor = if app.lora_anchor == Rect::NOTHING {
        Rect::from_min_size(egui::pos2(if rtl { screen.left() + 20.0 } else { screen.right() - 200.0 }, screen.bottom() - 80.0), Vec2::new(160.0, 28.0))
    } else {
        app.lora_anchor
    };
    let px = (if rtl { anchor.left() } else { anchor.right() - pop_w }).clamp(screen.left() + 10.0, (screen.right() - pop_w - 10.0).max(screen.left() + 10.0));
    let bottom_y = (anchor.top() - 8.0).clamp(screen.top() + 140.0, screen.bottom() - 10.0);
    let list_max_h = (bottom_y - screen.top() - 10.0 - 214.0).clamp(76.0, 268.0);
    let dl = lora_dl_snapshot();
    let list = load_loras();
    let active_n = list.iter().filter(|l| l.enabled && lora_compatible(l, app.model)).count();

    let area = egui::Area::new(egui::Id::new("lora_area"))
        .order(egui::Order::Foreground)
        .pivot(if rtl { Align2::LEFT_BOTTOM } else { Align2::RIGHT_BOTTOM })
        .fixed_pos(egui::pos2(px, bottom_y + (1.0 - k) * 6.0))
        .constrain(false)
        .show(ctx, |ui| {
            ui.set_width(pop_w);
            ui.multiply_opacity(k);
            egui::Frame::default()
                .fill(rgb(17, 18, 21))
                .stroke(Stroke::new(1.0, c_border_hi()))
                .corner_radius(14)
                .inner_margin(Margin::same(12))
                .shadow(egui::epaint::Shadow { offset: [0, 10], blur: 32, spread: 0, color: Color32::from_black_alpha(130) })
                .show(ui, |ui| {
                    // ---------- header ----------
                    let hw = ui.available_width();
                    ui.allocate_ui_with_layout(Vec2::new(hw, 26.0), if rtl { Layout::right_to_left(Align::Center) } else { Layout::left_to_right(Align::Center) }, |ui| {
                        ui.spacing_mut().item_spacing.x = 7.0;
                        let (r, _) = ui.allocate_exact_size(Vec2::new(7.0, 7.0), egui::Sense::hover());
                        ui.painter().circle_filled(r.center(), 3.0, if active_n > 0 { c_accent() } else { rgb(84, 90, 98) });
                        ui.label(RichText::new(T(tr("LoRAs", "LoRA"))).font(FontId::new(15.0, FontFamily::Name(Arc::from("sans-medium")))).color(c_text()));
                        let sub = if active_n > 0 {
                            if is_ar() { format!("· {} مُحقنة في {}", active_n.min(3), app.model.short()) } else { format!("· {} injected into {}", active_n.min(3), app.model.short()) }
                        } else if is_ar() {
                            "· لا شيء مُحقن حاليًا".to_string()
                        } else {
                            "· none injected yet".to_string()
                        };
                        ui.label(mono(sub, 10.5, c_muted()));
                        let rem = ui.available_width();
                        if rem > 30.0 {
                            ui.add_space(rem - 28.0);
                        }
                        if icon_button(ui, "lora_close", 26.0, false, IC_X).clicked() {
                            actions.push(Action::LoraClose);
                        }
                    });
                    ui.add_space(2.0);
                    ui.label(mono(T(tr("Enabled LoRAs for this model are injected automatically (max 3): trigger words go into the prompt.", "تُحقن الـ LoRA المفعّلة لهذا النموذج تلقائيًا (حتى 3): تُضاف كلمات التشغيل إلى الأمر.")), 10.0, c_dim()));
                    ui.add_space(8.0);

                    // ---------- installed LoRAs ----------
                    egui::ScrollArea::vertical()
                        .id_salt("lora_list")
                        .max_height(list_max_h)
                        .auto_shrink([false, true])
                        .scroll_bar_visibility(egui::scroll_area::ScrollBarVisibility::AlwaysHidden)
                        .show(ui, |ui| {
                            if list.is_empty() {
                                ui.label(mono(T(tr("No LoRAs yet — paste a direct .safetensors link below to download one.", "لا توجد LoRA بعد — الصق رابط .safetensors مباشرًا بالأسفل لتنزيل واحدة.")), 11.0, c_muted()));
                            }
                            let mut pending: Option<Action> = None;
                            for l in &list {
                                let compat = lora_compatible(l, app.model);
                                let effective = l.enabled && compat;
                                ui.horizontal(|ui| {
                                    let mut on = l.enabled;
                                    if ui.add_enabled(compat, egui::Checkbox::without_text(&mut on)).changed() {
                                        pending = Some(Action::LoraSetEnabled(l.file.clone(), on));
                                    }
                                    ui.vertical(|ui| {
                                        ui.label(RichText::new(format!("{}  ·  {}", l.name, l.base)).size(12.0).color(if effective { c_text() } else { c_muted() }));
                                        let trig = if l.triggers.is_empty() { "—".to_string() } else { l.triggers.join(", ") };
                                        let state = if !compat {
                                            tr("not for this model", "ليس لهذا النموذج")
                                        } else if l.enabled {
                                            tr("injected", "مُحقَن")
                                        } else {
                                            tr("off", "متوقف")
                                        };
                                        let sub = format!("{}: {}  ·  {}", tr("triggers", "التشغيل"), trig, state);
                                        ui.label(RichText::new(truncate_chars(&sub, 56)).size(10.0).color(c_dim()));
                                    });
                                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                                        if ui.small_button(T(tr("delete", "حذف"))).clicked() {
                                            pending = Some(Action::LoraRemove(l.file.clone()));
                                        }
                                        let mut st = l.strength;
                                        if ui.add(egui::DragValue::new(&mut st).speed(0.01).range(0.0..=1.5).prefix("w ")).changed() {
                                            pending = Some(Action::LoraSetStrength(l.file.clone(), st));
                                        }
                                    });
                                });
                                ui.add_space(2.0);
                            }
                            if let Some(a) = pending {
                                actions.push(a);
                            }
                        });
                    ui.add_space(6.0);
                    ui.separator();
                    ui.add_space(2.0);

                    // ---------- download a LoRA ----------
                    ui.label(mono(T(tr("DOWNLOAD A LORA  (.safetensors link)", "تنزيل LoRA  (رابط .safetensors)")), 10.0, c_dim()));
                    ui.add_space(2.0);
                    ui.add_enabled_ui(!dl.active, |ui| {
                        let w = ui.available_width();
                        ui.add_sized([w, 26.0], egui::TextEdit::singleline(&mut app.lora_url).hint_text("https://huggingface.co/…/lora.safetensors"));
                        ui.add_space(2.0);
                        ui.horizontal(|ui| {
                            let field_w = (w - 116.0 - 12.0).max(120.0);
                            ui.add_sized([field_w * 0.68, 24.0], egui::TextEdit::singleline(&mut app.lora_triggers).hint_text(T(tr("trigger words (optional, comma separated)", "كلمات التشغيل (اختياري، بفواصل)"))));
                            ui.add_sized([(field_w * 0.32).max(42.0), 24.0], egui::TextEdit::singleline(&mut app.lora_strength).hint_text("0.85"));
                            if ui.add_enabled(!app.lora_url.trim().is_empty(), egui::Button::new(T(tr("Download & inject", "تنزيل وحقن")))).clicked() {
                                let strength = app.lora_strength.trim().parse::<f32>().unwrap_or(0.85);
                                actions.push(Action::LoraDownload { url: app.lora_url.clone(), triggers: app.lora_triggers.clone(), strength });
                            }
                        });
                    });
                    if dl.active {
                        let frac = if dl.total > 0 { (dl.done as f32 / dl.total as f32).clamp(0.0, 1.0) } else { 0.0 };
                        let txt = if dl.total > 0 {
                            format!("{}  {:.0}%  ·  {:.0}/{:.0} MB", truncate_chars(&dl.file, 26), frac * 100.0, dl.done as f64 / 1_048_576.0, dl.total as f64 / 1_048_576.0)
                        } else {
                            format!("{}  ·  {:.1} MB", truncate_chars(&dl.file, 26), dl.done as f64 / 1_048_576.0)
                        };
                        ui.add(egui::ProgressBar::new(frac).text(txt).desired_width(ui.available_width()));
                        if !dl.msg.is_empty() {
                            ui.label(mono(T(&dl.msg), 10.0, c_muted()));
                        }
                    } else if let Some(err) = &dl.err {
                        ui.label(RichText::new(T(err)).size(10.5).color(c_red()));
                    } else if !dl.msg.is_empty() {
                        ui.label(RichText::new(T(&dl.msg)).size(10.5).color(c_green()));
                    }
                    ui.add_space(2.0);
                    ui.label(mono(T(tr("Hugging Face /blob/ links are converted automatically. The LoRA is enabled & injected as soon as it lands.", "روابط /blob/ من Hugging Face تُحوَّل تلقائيًا. تُفعَّل الـ LoRA وتُحقن فور اكتمال التنزيل.")), 9.5, c_dim()));
                });
        });

    // click outside closes (like the other prompt-bar popovers)
    let popup_rect = area.response.rect;
    let pressed = ctx.input(|i| i.pointer.any_pressed());
    let ptr = ctx.input(|i| i.pointer.interact_pos());
    if pressed && ptr.map(|pp| !popup_rect.contains(pp) && !anchor.contains(pp)).unwrap_or(false) {
        app.lora_open = false;
    }
}

// ------------------------------------------------------------------ backend (HTTP to ComfyUI)
fn agent(timeout: Duration) -> ureq::Agent {
    ureq::AgentBuilder::new().timeout(timeout).build()
}

fn comfy_up(quick: bool) -> bool {
    let a = if quick { agent(Duration::from_millis(900)) } else { agent(Duration::from_secs(3)) };
    a.get(&format!("{COMFY_URL}/system_stats")).call().is_ok()
}

/// Spawns ComfyUI as a hidden background child process (no browser, no console window).
/// stdout/stderr go to <app>\data\comfy.log so a stuck boot can be inspected.
fn spawn_comfy() -> std::io::Result<std::process::Child> {
    let _ = std::fs::create_dir_all(data_dir());
    // ComfyUI reads its models straight from <app>\\models and writes outputs/temp/input into <app>\\data
    let mdir = models_dir();
    let _ = std::fs::create_dir_all(&mdir);
    let out_dir = data_dir().join("comfy_output");
    let tmp_dir = data_dir().join("comfy_temp");
    let in_dir = data_dir().join("comfy_input");
    let _ = std::fs::create_dir_all(&out_dir);
    let _ = std::fs::create_dir_all(&tmp_dir);
    let _ = std::fs::create_dir_all(&in_dir);
    let log = std::fs::OpenOptions::new().create(true).write(true).truncate(true).open(comfy_log_path())?;
    let errlog = log.try_clone()?;
    Command::new(python_exe())
        .args(["-s", "ComfyUI\\main.py", "--windows-standalone-build", "--port", "8188", "--disable-auto-launch", "--models-directory"])
        .arg(&mdir)
        .args(["--output-directory"])
        .arg(&out_dir)
        .args(["--temp-directory"])
        .arg(&tmp_dir)
        .args(["--input-directory"])
        .arg(&in_dir)
        .current_dir(portable_dir())
        .stdin(Stdio::null())
        .stdout(Stdio::from(log))
        .stderr(Stdio::from(errlog))
        .creation_flags(0x08000000) // CREATE_NO_WINDOW
        .spawn()
}

fn comfy_manager(tx: Sender<UiEvent>) {
    let mut last_up: Option<bool> = None;
    let mut child: Option<std::process::Child> = None;
    let mut spawned_at: Option<Instant> = None;
    let mut retry_after: Option<Instant> = None;
    loop {
        if STOP_SERVERS.load(Ordering::SeqCst) {
            if let Some(c) = child.as_mut() {
                let _ = c.kill();
                let _ = c.wait();
            }
            child = None;
            COMFY_PID.store(0, Ordering::SeqCst);
            vram_clear();
            if last_up != Some(false) {
                let _ = tx.send(UiEvent::ComfyStatus { up: false, starting: false });
                last_up = Some(false);
            }
            thread::sleep(Duration::from_millis(300));
            continue;
        }
        let up = comfy_up(true);
        COMFY_UP_NOW.store(up, Ordering::SeqCst);
        if up {
            // keep the "loaded in VRAM" note honest about models ComfyUI already holds
            vram_probe_comfy_log();
        }
        if up {
            if last_up != Some(true) {
                let _ = tx.send(UiEvent::ComfyStatus { up: true, starting: false });
                last_up = Some(true);
            }
        } else {
            // reap the child if it exited, keep it while booting (never spawn duplicates)
            if let Some(c) = child.as_mut() {
                if let Ok(Some(_)) = c.try_wait() {
                    child = None;
                    spawned_at = None;
                    vram_comfy_down(); // ComfyUI exited: its cached model is gone from VRAM
                }
            }
            // watchdog: a boot that never answers in 150s is a zombie (stuck CUDA init) -> kill & retry
            if let (Some(t), Some(c)) = (spawned_at, child.as_mut()) {
                if t.elapsed().as_secs() > 150 {
                    let _ = c.kill();
                    let _ = c.wait();
                    child = None;
                    spawned_at = None;
                    retry_after = Some(Instant::now() + Duration::from_secs(3));
                    vram_comfy_down();
                }
            }
            let alive = child.is_some();
            if last_up != Some(false) {
                let _ = tx.send(UiEvent::ComfyStatus { up: false, starting: alive });
                last_up = Some(false);
            }
            if !alive && retry_after.map(|t| Instant::now() >= t).unwrap_or(true) {
                if !runtime_present() {
                    // the runtime has not been installed yet (Runtimes & Models installs it into the app folder)
                    retry_after = Some(Instant::now() + Duration::from_secs(3));
                    thread::sleep(Duration::from_millis(700));
                    continue;
                }
                let spawned = spawn_comfy();
                match spawned {
                    Ok(c) => {
                        COMFY_PID.store(c.id(), Ordering::SeqCst);
                        child = Some(c);
                        spawned_at = Some(Instant::now());
                        retry_after = None;
                        let _ = tx.send(UiEvent::ComfyStatus { up: false, starting: true });
                    }
                    Err(_) => {
                        retry_after = Some(Instant::now() + Duration::from_secs(5));
                        let _ = tx.send(UiEvent::ComfyStatus { up: false, starting: false });
                    }
                }
            }
        }
        thread::sleep(Duration::from_secs(2));
    }
}

// ------------------------------------------------------------------ mobile LAN link (Wi-Fi only, passcode protected)
struct JobState {
    stage: &'static str,
    prog: f32,
    eta: Option<f32>,
    step: (u32, u32),
    done: bool,
    error: Option<String>,
    path: Option<String>,
    canceled: bool,
    secs: f32,
}

struct MobileJob {
    id: String,
    created: u64,
    state: Mutex<JobState>,
}

static MOBILE_JOBS: OnceLock<Mutex<Vec<Arc<MobileJob>>>> = OnceLock::new();

fn jobs() -> &'static Mutex<Vec<Arc<MobileJob>>> {
    MOBILE_JOBS.get_or_init(|| Mutex::new(Vec::new()))
}

fn local_ip() -> String {
    UdpSocket::bind("0.0.0.0:0")
        .ok()
        .and_then(|s| {
            s.connect("8.8.8.8:80").ok()?;
            s.local_addr().ok().map(|a| a.ip().to_string())
        })
        .unwrap_or_else(|| "127.0.0.1".to_string())
}

fn try_add_firewall_rules() {
    // best effort: allows phones on the local network to reach ports 8765/tcp and 45678/udp
    for (name, proto, port) in [("OpenStudio LAN TCP", "TCP", "8765"), ("OpenStudio LAN UDP", "UDP", "45678")] {
        let _ = Command::new("netsh")
            .args(["advfirewall", "firewall", "add", "rule", &format!("name={name}"), "dir=in", "action=allow", "profile=private,domain", &format!("protocol={proto}"), &format!("localport={port}")])
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .creation_flags(0x08000000)
            .status();
    }
}

fn discovery_responder() {
    let mut bound = None;
    for _ in 0..25 {
        if let Ok(s) = UdpSocket::bind(("0.0.0.0", DISCOVERY_PORT)) {
            bound = Some(s);
            break;
        }
        thread::sleep(Duration::from_millis(400));
    }
    let sock = match bound {
        Some(s) => s,
        None => return,
    };
    let mut buf = [0u8; 256];
    loop {
        if let Ok((n, addr)) = sock.recv_from(&mut buf) {
            if buf[..n].starts_with(b"OPENSTUDIO_DISCOVER") {
                let reply = json!({"service": "openstudio", "name": "OpenStudio PC", "port": mobile_port(), "busy": ACTIVE_GEN.load(Ordering::SeqCst), "version": APP_VERSION}).to_string();
                let _ = sock.send_to(reply.as_bytes(), addr);
            }
        }
    }
}

fn mobile_server() {
    let mut bound = None;
    for _ in 0..20 {
        if let Ok(l) = TcpListener::bind(("0.0.0.0", mobile_port())) {
            bound = Some(l);
            break;
        }
        thread::sleep(Duration::from_millis(700));
    }
    let listener = match bound {
        Some(l) => l,
        None => return,
    };
    MOBILE_SERVER_OK.store(true, Ordering::SeqCst);
    thread::spawn(discovery_responder);
    thread::spawn(try_add_firewall_rules);
    for stream in listener.incoming() {
        if let Ok(s) = stream {
            thread::spawn(move || handle_http(s));
        } else {
            thread::sleep(Duration::from_millis(15));
        }
    }
}

fn http_respond(mut stream: TcpStream, status: u16, content_type: &str, body: &[u8]) {
    let reason = match status {
        200 => "OK",
        400 => "Bad Request",
        401 => "Unauthorized",
        404 => "Not Found",
        409 => "Conflict",
        _ => "OK",
    };
    let head = format!("HTTP/1.1 {status} {reason}\r\nContent-Type: {content_type}\r\nContent-Length: {}\r\nCache-Control: no-store\r\nConnection: close\r\n\r\n", body.len());
    let _ = stream.write_all(head.as_bytes());
    let _ = stream.write_all(body);
    let _ = stream.flush();
}

fn http_json(stream: TcpStream, status: u16, v: serde_json::Value) {
    http_respond(stream, status, "application/json", v.to_string().as_bytes());
}

fn query_params(query: &str) -> HashMap<String, String> {
    let mut m = HashMap::new();
    for kv in query.split('&') {
        if let Some((k, v)) = kv.split_once('=') {
            let dec = |s: &str| s.replace("%20", " ").replace('+', " ");
            m.insert(dec(k), dec(v));
        }
    }
    m
}

fn handle_http(stream: TcpStream) {
    // stability: a phone that drops off Wi-Fi mid-request must never pin this thread forever
    let _ = stream.set_read_timeout(Some(Duration::from_secs(10)));
    let _ = stream.set_write_timeout(Some(Duration::from_secs(20)));
    let _ = stream.set_nodelay(true);
    let Ok(mut reader) = stream.try_clone().map(BufReader::new) else { return };
    let mut first = String::new();
    if reader.read_line(&mut first).unwrap_or(0) == 0 {
        return;
    }
    let mut parts = first.split_whitespace();
    let method = parts.next().unwrap_or("").to_string();
    let target = parts.next().unwrap_or("/").to_string();
    let mut content_len = 0usize;
    loop {
        let mut line = String::new();
        if reader.read_line(&mut line).unwrap_or(0) == 0 {
            break;
        }
        let l = line.trim();
        if l.is_empty() {
            break;
        }
        if let Some((k, v)) = l.split_once(':') {
            if k.eq_ignore_ascii_case("content-length") {
                content_len = v.trim().parse().unwrap_or(0).min(2_000_000);
            }
        }
    }
    let mut body = vec![0u8; content_len];
    if content_len > 0 && reader.read_exact(&mut body).is_err() {
        return;
    }
    let (path, query) = match target.split_once('?') {
        Some((p, q)) => (p.to_string(), q.to_string()),
        None => (target.clone(), String::new()),
    };
    let params = query_params(&query);
    let body_json: serde_json::Value = if body.is_empty() { serde_json::Value::Null } else { serde_json::from_slice(&body).unwrap_or(serde_json::Value::Null) };
    let code = params.get("code").map(|s| s.as_str()).or_else(|| body_json.get("code").and_then(|x| x.as_str())).unwrap_or("");
    // auth is required on every endpoint
    if code != ACCESS_CODE {
        http_json(stream, 401, json!({"ok": false, "error": "invalid access code"}));
        return;
    }
    match (method.as_str(), path.as_str()) {
        ("GET", "/api/ping") => {
            let sizes: Vec<&str> = SIZES.iter().map(|(l, _)| *l).collect();
            let vr = vram_snapshot();
            let shown = vr.active.or(vr.resident);
            let by = if vr.active.is_some() { vr.active_origin } else { vr.origin };
            let loaded_by = match by {
                VRAM_BY_PC => "pc",
                VRAM_BY_PHONE => "phone",
                VRAM_BY_COMFY => "comfy",
                _ => "",
            };
            http_json(stream, 200, json!({
                "ok": true, "service": "openstudio", "version": APP_VERSION, "name": "OpenStudio PC",
                "busy": ACTIVE_GEN.load(Ordering::SeqCst),
                "comfy_up": COMFY_UP_NOW.load(Ordering::SeqCst),
                "sana_ready": SANA_READY.load(Ordering::SeqCst),
                "stopped": STOP_SERVERS.load(Ordering::SeqCst),
                "models": installed_model_keys(),
                "runtime": runtime_present(),
                "sizes": sizes,
                // live VRAM owner (PC or phone) so remote clients can show / respect the loaded model
                "loaded_model": shown.map(|o| o.key()).unwrap_or(""),
                "loaded_by": if shown.is_some() { loaded_by } else { "" },
                "loaded_in_vram": shown.is_some() && vr.resident == shown,
                "working": vr.active.is_some(),
            }));
        }
        ("POST", "/api/generate") => {
            if STOP_SERVERS.load(Ordering::SeqCst) {
                http_json(stream, 503, json!({"ok": false, "busy": false, "error": "Servers are stopped on the PC — reopen OpenStudio on the PC to generate again."}));
                return;
            }
            let prompt = body_json.get("prompt").and_then(|x| x.as_str()).unwrap_or("").trim().chars().take(4000).collect::<String>();
            if prompt.is_empty() {
                http_json(stream, 400, json!({"ok": false, "error": "prompt is empty"}));
                return;
            }
            let model = match body_json.get("model").and_then(|x| x.as_str()).unwrap_or("z-image-turbo") {
                m if m.contains("illustrious") => ModelKind::Illustrious,
                m if m.contains("sana") => ModelKind::SanaSprint,
                m if m.contains("noob") => ModelKind::NoobAI,
                _ => ModelKind::ZImage,
            };
            if !model_present(model) {
                http_json(stream, 503, json!({"ok": false, "busy": false, "error": "This model is not installed on the PC — open Runtimes & Models on the PC to download it"}));
                return;
            }
            let size_label = body_json.get("size").and_then(|x| x.as_str()).unwrap_or("1:1");
            let (width, height) = SIZES.iter().find(|(l, _)| *l == size_label).map(|(_, s)| *s).unwrap_or((1024, 1024));
            if ACTIVE_GEN.compare_exchange(false, true, Ordering::SeqCst, Ordering::SeqCst).is_err() {
                let busy_err = match vram_active() {
                    Some((VramOwnerKind::Image(m), by)) if m != model => format!(
                        "{} is still generating on the {} — wait for it to finish before loading another model",
                        m.short(),
                        if by == VRAM_BY_PHONE { "phone" } else { "PC" }
                    ),
                    Some((VramOwnerKind::Image(m), by)) => format!("{} is already generating on the {} — wait for it to finish", m.short(), if by == VRAM_BY_PHONE { "phone" } else { "PC" }),
                    Some((VramOwnerKind::Animation, _)) => "The animation model is working on the PC — wait for it to finish".to_string(),
                    None => "PC is busy generating another image".to_string(),
                };
                http_json(stream, 409, json!({"ok": false, "busy": true, "error": busy_err}));
                return;
            }
            if model != ModelKind::SanaSprint && !comfy_up(true) {
                ACTIVE_GEN.store(false, Ordering::SeqCst);
                http_json(stream, 503, json!({"ok": false, "busy": false, "error": "ComfyUI is still loading on the PC"}));
                return;
            }
            let created = now_millis() as u64;
            let id = format!("m{}", created);
            let job = Arc::new(MobileJob {
                id: id.clone(),
                created,
                state: Mutex::new(JobState { stage: "starting", prog: 0.0, eta: None, step: (0, 0), done: false, error: None, path: None, canceled: false, secs: 0.0 }),
            });
            {
                let mut all = jobs().lock().unwrap();
                all.push(job.clone());
                if all.len() > 30 {
                    all.remove(0);
                }
            }
            let mut p = GenParams::new(prompt, model, width, height, new_seed());
            p.origin = VRAM_BY_PHONE; // shown as "from phone" in the Model & System dropdown
            p.negative = body_json.get("negative").and_then(|x| x.as_str()).unwrap_or("").trim().chars().take(500).collect();
            // speed preset: "fast" / "normal" / "high". Older clients that only send `quality: true`
            // map to High; the default is Normal (single take, no helper models → fast).
            let mode = match body_json.get("mode").and_then(|x| x.as_str()).map(|s| s.to_lowercase()) {
                Some(m) if m == "fast" => GEN_FAST,
                Some(m) if m == "high" || m == "quality" => GEN_HIGH,
                Some(m) if m == "normal" => GEN_NORMAL,
                _ => {
                    if body_json.get("quality").and_then(|x| x.as_bool()).unwrap_or(false) {
                        GEN_HIGH
                    } else {
                        GEN_NORMAL
                    }
                }
            };
            p.mode = mode;
            p.quality = mode == GEN_HIGH && body_json.get("quality").and_then(|x| x.as_bool()).unwrap_or(true);
            p.denoise = body_json.get("strength").and_then(|x| x.as_f64()).map(|s| (s as f32).clamp(0.15, 1.0)).unwrap_or(0.55);
            // follow-up context: "base" = previous job id (or library image path), "mask" = inpaint mask inside the library
            let base_arg = body_json.get("base").and_then(|x| x.as_str()).unwrap_or("");
            if !base_arg.is_empty() {
                if let Some(rec) = find_job_record(base_arg) {
                    p.base_image = rec.get("image").and_then(|x| x.as_str()).map(|s| s.to_string());
                } else if is_in_library(base_arg) {
                    p.base_image = Some(base_arg.to_string());
                }
            }
            if let Some(bi) = body_json.get("base_image").and_then(|x| x.as_str()) {
                if is_in_library(bi) {
                    p.base_image = Some(bi.to_string());
                }
            }
            if let Some(mi) = body_json.get("mask").and_then(|x| x.as_str()) {
                if is_in_library(mi) {
                    p.mask_image = Some(mi.to_string());
                }
            }
            push_prompt_history(&p.prompt);
            log_model_event(format!("{} · {} · {}", tr("phone", "الهاتف"), p.model.short(), tr("generation started", "بدأ التوليد")));
            let dir = workspaces_dir().join("default");
            let job2 = job.clone();
            let rec_id = id.clone();
            thread::spawn(move || {
                {
                    let prog_job = job2.clone();
                    let cb = move |stage: &'static str, prog: f32, eta: Option<f32>, step: (u32, u32)| {
                        let mut st = prog_job.state.lock().unwrap();
                        st.stage = stage;
                        st.prog = prog;
                        st.eta = eta;
                        st.step = step;
                    };
                    let res = run_generation(&p, &dir, false, Some(&cb), 45.0);
                    match &res {
                        Ok(ok) => log_model_event(format!("{} · {} {:.1}{}", tr("phone", "الهاتف"), tr("image saved in", "تم حفظ الصورة في"), ok.secs, tr("s", "ث"))),
                        Err(e) => {
                            let canceled = job2.state.lock().map(|s| s.canceled).unwrap_or(false);
                            if !canceled {
                                log_model_event(format!("{} · {}: {}", tr("phone", "الهاتف"), tr("generation failed", "فشل التوليد"), truncate_chars(e, 44)));
                            }
                        }
                    }
                    let mut st = job2.state.lock().unwrap();
                    st.done = true;
                    match res {
                        Ok(ok) => {
                            st.stage = "done";
                            st.prog = 1.0;
                            st.eta = Some(0.0);
                            st.secs = ok.secs;
                            // remember this phone job so a later follow-up in the chat can edit its image
                            if let Some(mut rec) = sidecar_for_image(&ok.path) {
                                rec["id"] = json!(rec_id);
                                let _ = std::fs::create_dir_all(jobs_dir());
                                if let Ok(rs) = serde_json::to_string(&rec) {
                                    let _ = std::fs::write(jobs_record_path(&rec_id), rs);
                                }
                            }
                            st.path = Some(ok.path);
                        }
                        Err(e) => {
                            st.stage = "error";
                            st.error = Some(if st.canceled { "stopped".to_string() } else { e });
                        }
                    }
                }
                ACTIVE_GEN.store(false, Ordering::SeqCst);
            });
            http_json(stream, 200, json!({"ok": true, "job": id, "width": width, "height": height}));
        }
        ("GET", "/api/job") => {
            let id = params.get("id").cloned().unwrap_or_default();
            let found = jobs().lock().unwrap().iter().rev().find(|j| j.id == id).cloned();
            match found {
                Some(job) => {
                    let st = job.state.lock().unwrap();
                    http_json(stream, 200, json!({
                        "ok": true, "id": job.id, "done": st.done, "error": st.error, "stage": st.stage,
                        "prog": st.prog, "eta": st.eta, "step": [st.step.0, st.step.1], "secs": st.secs
                    }));
                }
                None => http_json(stream, 404, json!({"ok": false, "error": "job not found"})),
            }
        }
        ("GET", "/api/image") => {
            let id = params.get("id").cloned().unwrap_or_default();
            let found = jobs().lock().unwrap().iter().rev().find(|j| j.id == id).cloned();
            match found {
                Some(job) => {
                    let path = job.state.lock().unwrap().path.clone();
                    match path.and_then(|p| std::fs::read(&p).ok()) {
                        Some(bytes) => http_respond(stream, 200, "image/png", &bytes),
                        None => http_json(stream, 404, json!({"ok": false, "error": "image not ready"})),
                    }
                }
                None => http_json(stream, 404, json!({"ok": false, "error": "job not found"})),
            }
        }
        ("POST", "/api/stop") => {
            let id = body_json.get("id").and_then(|x| x.as_str()).unwrap_or("");
            let found = jobs().lock().unwrap().iter().rev().find(|j| j.id == id).cloned();
            if let Some(job) = found {
                let mut st = job.state.lock().unwrap();
                if !st.done {
                    st.canceled = true;
                }
                drop(st);
                thread::spawn(|| {
                    let _ = ureq::post(&format!("{COMFY_URL}/interrupt")).call();
                });
                http_json(stream, 200, json!({"ok": true}));
            } else {
                http_json(stream, 404, json!({"ok": false, "error": "job not found"}));
            }
        }
        _ => http_json(stream, 404, json!({"ok": false, "error": "unknown endpoint"})),
    }
}

fn build_graph(p: &GenParams, prefix: &str) -> serde_json::Value {
    // 1.6.0: supports LoRA chains (Illustrious / NoobAI), custom negative prompts and img2img / inpaint
    // edits from a previous library image (LoadImage -> VAEEncode / VAEEncodeForInpaint -> KSampler).
    fn lora_chain(g: &mut serde_json::Map<String, serde_json::Value>, base_model: (&str, u32), base_clip: (&str, u32), loras: &[LoraRef]) -> ((String, u32), (String, u32)) {
        let mut m = (base_model.0.to_string(), base_model.1);
        let mut c = (base_clip.0.to_string(), base_clip.1);
        for (i, l) in loras.iter().take(3).enumerate() {
            let id = (20 + i).to_string();
            g.insert(id.clone(), json!({"class_type": "LoraLoader", "inputs": {"model": [m.0.clone(), m.1], "clip": [c.0.clone(), c.1], "lora_name": l.file.clone(), "strength_model": l.model_w, "strength_clip": l.clip_w}}));
            m = (id.clone(), 0);
            c = (id, 0);
        }
        (m, c)
    }
    fn sdxl_latent(g: &mut serde_json::Map<String, serde_json::Value>, p: &GenParams, vae: (&str, u32)) -> String {
        if let Some(img) = &p.base_image {
            if let Ok(in_name) = stage_comfy_input(img) {
                g.insert("30".into(), json!({"class_type": "LoadImage", "inputs": {"image": in_name}}));
                if let Some(mask) = &p.mask_image {
                    if let Ok(mname) = stage_comfy_input(mask) {
                        g.insert("32".into(), json!({"class_type": "LoadImageMask", "inputs": {"image": mname, "channel": "red"}}));
                        g.insert("31".into(), json!({"class_type": "VAEEncodeForInpaint", "inputs": {"pixels": ["30", 0], "vae": [vae.0, vae.1], "mask": ["32", 0], "grow_mask_by": 6}}));
                        return "31".into();
                    }
                }
                g.insert("31".into(), json!({"class_type": "VAEEncode", "inputs": {"pixels": ["30", 0], "vae": [vae.0, vae.1]}}));
                return "31".into();
            }
        }
        g.insert("5".into(), json!({"class_type": "EmptyLatentImage", "inputs": {"width": p.width, "height": p.height, "batch_size": 1}}));
        "5".into()
    }
    let mut g = serde_json::Map::new();
    match p.model {
        ModelKind::ZImage => {
            g.insert("1".into(), json!({"class_type": "UnetLoaderGGUF", "inputs": {"unet_name": "z-image-turbo-Q4_K_M.gguf"}}));
            g.insert("2".into(), json!({"class_type": "CLIPLoader", "inputs": {"clip_name": "qwen_3_4b_fp8_mixed.safetensors", "type": "lumina2", "device": "default"}}));
            g.insert("3".into(), json!({"class_type": "VAELoader", "inputs": {"vae_name": "ae.safetensors"}}));
            g.insert("4".into(), json!({"class_type": "CLIPTextEncode", "inputs": {"text": p.prompt.clone(), "clip": ["2", 0]}}));
            g.insert("5".into(), json!({"class_type": "ConditioningZeroOut", "inputs": {"conditioning": ["4", 0]}}));
            g.insert("6".into(), json!({"class_type": "ModelSamplingAuraFlow", "inputs": {"model": ["1", 0], "shift": 3.0}}));
            let lat = if let Some(img) = &p.base_image {
                match stage_comfy_input(img) {
                    Ok(in_name) => {
                        g.insert("30".into(), json!({"class_type": "LoadImage", "inputs": {"image": in_name}}));
                        if let Some(mask) = &p.mask_image {
                            if let Ok(mname) = stage_comfy_input(mask) {
                                g.insert("32".into(), json!({"class_type": "LoadImageMask", "inputs": {"image": mname, "channel": "red"}}));
                                g.insert("31".into(), json!({"class_type": "VAEEncodeForInpaint", "inputs": {"pixels": ["30", 0], "vae": ["3", 0], "mask": ["32", 0], "grow_mask_by": 6}}));
                                "31"
                            } else {
                                g.insert("31".into(), json!({"class_type": "VAEEncode", "inputs": {"pixels": ["30", 0], "vae": ["3", 0]}}));
                                "31"
                            }
                        } else {
                            g.insert("31".into(), json!({"class_type": "VAEEncode", "inputs": {"pixels": ["30", 0], "vae": ["3", 0]}}));
                            "31"
                        }
                    }
                    Err(_) => {
                        g.insert("7".into(), json!({"class_type": "EmptySD3LatentImage", "inputs": {"width": p.width, "height": p.height, "batch_size": 1}}));
                        "7"
                    }
                }
            } else {
                g.insert("7".into(), json!({"class_type": "EmptySD3LatentImage", "inputs": {"width": p.width, "height": p.height, "batch_size": 1}}));
                "7"
            };
            let den = if lat == "31" { p.denoise.clamp(0.15, 1.0) } else { 1.0 };
            g.insert("8".into(), json!({"class_type": "KSampler", "inputs": {"model": ["6", 0], "seed": p.seed, "steps": 8, "cfg": 1.0, "sampler_name": "res_multistep", "scheduler": "simple",
                                                        "positive": ["4", 0], "negative": ["5", 0], "latent_image": [lat, 0], "denoise": den}}));
            g.insert("9".into(), json!({"class_type": "VAEDecode", "inputs": {"samples": ["8", 0], "vae": ["3", 0]}}));
            g.insert("10".into(), json!({"class_type": "SaveImage", "inputs": {"images": ["9", 0], "filename_prefix": prefix}}));
        }
        ModelKind::Illustrious | ModelKind::NoobAI => {
            let (ckpt, base_neg, prefix_tags) = if matches!(p.model, ModelKind::Illustrious) {
                ("waiIllustriousSDXL_v170.safetensors", ILLUS_NEG, "masterpiece, best quality, amazing quality, very aesthetic, absurdres, ultra-detailed, ")
            } else {
                ("NoobAI-XL-v1.1.safetensors", NOOB_NEG, NOOB_PREFIX)
            };
            let pl = p.prompt.to_lowercase();
            let has_q = pl.contains("masterpiece") || pl.contains("best quality") || pl.contains("absurdres");
            let pos_text = if !has_q { format!("{prefix_tags}{}", p.prompt) } else { p.prompt.clone() };
            let neg_text = if p.negative.trim().is_empty() { base_neg.to_string() } else { p.negative.clone() };
            g.insert("1".into(), json!({"class_type": "CheckpointLoaderSimple", "inputs": {"ckpt_name": ckpt}}));
            g.insert("2".into(), json!({"class_type": "CLIPSetLastLayer", "inputs": {"clip": ["1", 1], "stop_at_clip_layer": -2}}));
            let (m_src, c_src) = lora_chain(&mut g, ("1", 0), ("2", 0), &p.loras);
            g.insert("3".into(), json!({"class_type": "CLIPTextEncode", "inputs": {"text": pos_text, "clip": [c_src.0, c_src.1]}}));
            g.insert("4".into(), json!({"class_type": "CLIPTextEncode", "inputs": {"text": neg_text, "clip": [c_src.0, c_src.1]}}));
            let lat = sdxl_latent(&mut g, p, ("1", 2));
            let den = if lat == "31" { p.denoise.clamp(0.15, 1.0) } else { 1.0 };
            let is_noob = matches!(p.model, ModelKind::NoobAI);
            // speed / quality presets: DPM++ 2M Karras gives a clean SDXL image in fewer steps than Euler a
            let steps = gen_steps(p.model, p.mode);
            let cfg = if is_noob { 5.0 } else { 6.0 };
            g.insert("6".into(), json!({"class_type": "KSampler", "inputs": {"model": [m_src.0, m_src.1], "seed": p.seed, "steps": steps, "cfg": cfg,
                                                        "sampler_name": "dpmpp_2m", "scheduler": "karras",
                                                        "positive": ["3", 0], "negative": ["4", 0], "latent_image": [lat, 0], "denoise": den}}));
            g.insert("7".into(), json!({"class_type": "VAEDecode", "inputs": {"samples": ["6", 0], "vae": ["1", 2]}}));
            g.insert("8".into(), json!({"class_type": "SaveImage", "inputs": {"images": ["7", 0], "filename_prefix": prefix}}));
        }
        // SANA-Sprint runs on its own diffusers worker (see run_generation_sana)
        ModelKind::SanaSprint => {}
    }
    serde_json::Value::Object(g)
}

// ------------------------------------------------------------------ SANA-Sprint worker (diffusers, localhost:8189)
const SANA_URL: &str = "http://127.0.0.1:8189";
fn sana_health() -> Option<serde_json::Value> {
    let a = ureq::AgentBuilder::new().timeout(Duration::from_millis(900)).build();
    a.get(&format!("{SANA_URL}/health")).call().ok().and_then(|r| r.into_json::<serde_json::Value>().ok())
}
static SANA_SPAWNED_AT: OnceLock<Mutex<Option<Instant>>> = OnceLock::new();
fn sana_spawn_slot() -> &'static Mutex<Option<Instant>> {
    SANA_SPAWNED_AT.get_or_init(|| Mutex::new(None))
}
fn ensure_sana_server() -> Result<(), String> {
    if let Some(h) = sana_health() {
        if h.get("ok").and_then(|x| x.as_bool()).unwrap_or(false) {
            return Ok(());
        }
    }
    let script = sana_script_path();
    if !script.exists() {
        return Err(format!("SANA-Sprint worker script is missing ({})", script.display()));
    }
    // Boot guard: importing torch + loading 6.5 GB of weights can take 1-3 minutes before the
    // worker binds its port. Only spawn one worker per few minutes so pollers never pile up
    // duplicate python processes that would exhaust RAM / VRAM.
    {
        let mut slot = sana_spawn_slot().lock().unwrap_or_else(|e| e.into_inner());
        if let Some(t) = *slot {
            if t.elapsed() < Duration::from_secs(240) {
                return Ok(());
            }
        }
        *slot = Some(Instant::now());
    }
    SANA_READY.store(false, Ordering::SeqCst);
    let mut cmd = Command::new(python_exe());
    cmd.arg("-u").arg(&script).current_dir(app_dir()).stdin(Stdio::null()).creation_flags(0x08000000);
    let _ = std::fs::create_dir_all(data_dir());
    match std::fs::OpenOptions::new().create(true).append(true).open(sana_log_path()) {
        Ok(l) => {
            if let Ok(l2) = l.try_clone() {
                cmd.stdout(Stdio::from(l)).stderr(Stdio::from(l2));
            }
        }
        Err(_) => {}
    }
    cmd.spawn().map_err(|e| format!("could not start the SANA-Sprint worker: {e}"))?;
    Ok(())
}
fn run_generation_sana(p: &GenParams, dest_dir: &PathBuf, print: bool, progress: Option<ProgressCb>) -> Result<GenOk, String> {
    let t_all = Instant::now();
    // free ComfyUI's cached VRAM first (best effort) so SANA has the whole 8 GB
    // (host-RAM cache is kept: switching back to a ComfyUI model stays fast)
    let free_agent = ureq::AgentBuilder::new().timeout(Duration::from_millis(1200)).build();
    let _ = free_agent.post(&format!("{COMFY_URL}/free")).send_json(json!({"unload_models": true, "free_memory": false}));
    // ComfyUI's checkpoint leaves VRAM; SANA's worker becomes the resident model once it is ready
    vram_comfy_freed();
    if sana_health().is_none() {
        ensure_sana_server()?;
    }
    if let Some(cb) = progress {
        cb("loading model", 0.02, None, (0, 2));
    }
    let mut waited = 0u64;
    let mut last_cb = Instant::now() - Duration::from_secs(2);
    let health_agent = ureq::AgentBuilder::new().timeout(Duration::from_millis(800)).build();
    loop {
        if GEN_CANCEL.load(Ordering::SeqCst) {
            return Err("stopped".into());
        }
        if let Some(h) = health_agent.get(&format!("{SANA_URL}/health")).call().ok().and_then(|r| r.into_json::<serde_json::Value>().ok()) {
            if let Some(err) = h.get("error").and_then(|x| x.as_str()) {
                SANA_READY.store(false, Ordering::SeqCst);
                return Err(format!("SANA-Sprint failed to load: {err}"));
            }
            if h.get("ready").and_then(|x| x.as_bool()).unwrap_or(false) {
                SANA_READY.store(true, Ordering::SeqCst);
                vram_resident(VramOwnerKind::Image(ModelKind::SanaSprint), p.origin);
                break;
            }
            if last_cb.elapsed().as_secs() >= 1 {
                last_cb = Instant::now();
                if let Some(cb) = progress {
                    cb("loading model", 0.03, None, (0, 2));
                }
            }
        } else if waited > 0 && waited % 24 == 0 {
            let _ = ensure_sana_server();
        }
        thread::sleep(Duration::from_millis(500));
        waited += 1;
        if waited > 720 {
            return Err("SANA-Sprint worker did not become ready (timeout)".into());
        }
    }
    let a = ureq::AgentBuilder::new().timeout(Duration::from_secs(30)).build();
    let body = json!({"prompt": p.prompt, "width": p.width, "height": p.height, "steps": 2, "seed": p.seed});
    let resp = a.post(&format!("{SANA_URL}/generate")).send_json(body).map_err(|e| format!("SANA-Sprint request failed: {e}"))?;
    let v: serde_json::Value = resp.into_json().map_err(|e| format!("bad SANA-Sprint response: {e}"))?;
    let jid = v.get("job").and_then(|x| x.as_str()).ok_or_else(|| "SANA-Sprint did not return a job id".to_string())?.to_string();
    if print {
        println!("sana job {jid}");
    }
    if let Some(cb) = progress {
        cb("sampling", 0.10, None, (0, 2));
    }
    let poll = ureq::AgentBuilder::new().timeout(Duration::from_secs(5)).build();
    loop {
        if GEN_CANCEL.load(Ordering::SeqCst) {
            return Err("stopped".into());
        }
        thread::sleep(Duration::from_millis(160));
        let st: serde_json::Value = match poll.get(&format!("{SANA_URL}/status?id={jid}")).call().ok().and_then(|r| r.into_json::<serde_json::Value>().ok()) {
            Some(v) => v,
            None => {
                if t_all.elapsed().as_secs() > 900 {
                    return Err("SANA-Sprint job timed out".into());
                }
                continue;
            }
        };
        if let Some(err) = st.get("error").and_then(|x| x.as_str()) {
            return Err(format!("SANA-Sprint error: {err}"));
        }
        let stage = st.get("stage").and_then(|x| x.as_str()).unwrap_or("sampling").to_string();
        let prog = st.get("prog").and_then(|x| x.as_f64()).unwrap_or(0.1) as f32;
        let stepv = st.get("step").and_then(|x| x.as_array()).cloned().unwrap_or_default();
        let s_cur = stepv.first().and_then(|x| x.as_u64()).unwrap_or(0) as u32;
        let s_max = stepv.get(1).and_then(|x| x.as_u64()).unwrap_or(2) as u32;
        let secs = st.get("secs").and_then(|x| x.as_f64()).unwrap_or(0.0) as f32;
        let done = st.get("done").and_then(|x| x.as_bool()).unwrap_or(false);
        if let Some(cb) = progress {
            let st_static: &'static str = match stage.as_str() {
                "sampling" => "sampling",
                "decoding image" => "decoding image",
                "saving image" => "saving image",
                "done" => "saving image",
                _ => "loading model",
            };
            let eta = if s_cur > 0 && s_max > s_cur && secs > 0.0 {
                Some(secs / s_cur as f32 * (s_max - s_cur) as f32 + 1.0)
            } else {
                None
            };
            cb(st_static, prog.clamp(0.0, 0.99), eta, (s_cur, s_max));
        }
        if done {
            let mut bytes = Vec::new();
            poll.get(&format!("{SANA_URL}/image?id={jid}"))
                .call()
                .map_err(|e| format!("SANA-Sprint image download failed: {e}"))?
                .into_reader()
                .read_to_end(&mut bytes)
                .map_err(|e| format!("SANA-Sprint image read failed: {e}"))?;
            if bytes.is_empty() {
                return Err("SANA-Sprint returned an empty image".into());
            }
            let img = image::load_from_memory(&bytes).map_err(|e| format!("SANA-Sprint image could not be decoded: {e}"))?;
            let (w, h) = (img.width(), img.height());
            let secs = st.get("secs").and_then(|x| x.as_f64()).unwrap_or(0.0) as f32;
            let lib_dir = dest_dir.clone();
            let _ = std::fs::create_dir_all(&lib_dir);
            let stem = format!("studio_{}_{}_{}", now_millis(), p.model.key(), p.seed);
            let out_pb = lib_dir.join(format!("{stem}.png"));
            std::fs::write(&out_pb, &bytes).map_err(|e| format!("cannot write {}: {e}", out_pb.display()))?;
            let meta = json!({
                "prompt": p.prompt.as_str(),
                "model": p.model.short(),
                "model_key": p.model.key(),
                "width": w,
                "height": h,
                "seed": p.seed,
                "created": now_millis() as u64,
                "secs": secs,
            });
            let _ = std::fs::write(lib_dir.join(format!("{stem}.json")), meta.to_string());
            let out_path = out_pb.to_string_lossy().to_string();
            if print {
                println!("DONE {out_path} ({secs:.1}s)");
            }
            return Ok(GenOk { path: out_path, secs, seed: p.seed });
        }
        if t_all.elapsed().as_secs() > 900 {
            return Err("SANA-Sprint job timed out".into());
        }
    }
}

type ProgressCb<'a> = &'a dyn Fn(&'static str, f32, Option<f32>, (u32, u32));

fn run_generation_core(p: &GenParams, dest_dir: &PathBuf, print: bool, progress: Option<ProgressCb>, _fallback_est: f32) -> Result<GenOk, String> {
    if matches!(p.model, ModelKind::SanaSprint) {
        return run_generation_sana(p, dest_dir, print, progress);
    }
    let t0 = Instant::now();
    let mut waited = 0u64;
    while !comfy_up(false) {
        thread::sleep(Duration::from_secs(2));
        waited += 2;
        if waited > 480 {
            return Err("ComfyUI server is not reachable on 127.0.0.1:8188 (failed to start?)".to_string());
        }
    }
    let tag = format!("gen_{}_{}", now_millis(), p.seed);
    let graph = build_graph(p, &format!("OpenStudio/{tag}"));
    let client_id = format!("open-studio-{}-{}", now_millis(), p.seed);
    // live progress socket (connects before queueing so no events are missed)
    let ws_url = format!("ws://127.0.0.1:8188/ws?clientId={client_id}");
    let mut ws = match tungstenite::connect(&ws_url) {
        Ok((s, _)) => Some(s),
        Err(_) => None,
    };
    if let Some(s) = ws.as_mut() {
        if let tungstenite::stream::MaybeTlsStream::Plain(tcp) = s.get_mut() {
            let _ = tcp.set_read_timeout(Some(Duration::from_millis(45)));
        }
    }
    let a = ureq::AgentBuilder::new().timeout(Duration::from_secs(60)).build();
    let resp = match a.post(&format!("{COMFY_URL}/prompt")).send_json(json!({"prompt": graph, "client_id": client_id})) {
        Ok(r) => r,
        Err(ureq::Error::Status(code, r)) => {
            let body = r.into_string().unwrap_or_default();
            let detail: String = body.chars().take(420).collect();
            return Err(format!("ComfyUI rejected the workflow (HTTP {code}): {detail}"));
        }
        Err(e) => return Err(format!("POST /prompt failed: {e}")),
    };
    let v: serde_json::Value = resp.into_json().map_err(|e| format!("bad /prompt response: {e}"))?;
    let pid = v.get("prompt_id").and_then(|x| x.as_str()).ok_or_else(|| format!("no prompt_id in response: {v}"))?.to_string();
    // the model is now being loaded into VRAM on behalf of whichever side asked (PC or phone)
    vram_resident(VramOwnerKind::Image(p.model), p.origin);
    if print {
        println!("queued prompt_id={pid}");
    }
    if let Some(cb) = progress {
        cb("loading model", 0.0, None, (0, 0));
    }
    // per-model node ids & post-processing cost estimates (seconds)
    // (the sampler step count follows the speed preset chosen in the prompt bar)
    let (ks_node, dec_node, save_node, steps, post_secs) = match p.model {
        ModelKind::ZImage => ("8", "9", "10", gen_steps(p.model, p.mode), 4.5_f32),
        ModelKind::Illustrious => ("6", "7", "8", gen_steps(p.model, p.mode), 5.5_f32),
        ModelKind::SanaSprint => ("8", "9", "10", gen_steps(p.model, p.mode), 1.0_f32),
        ModelKind::NoobAI => ("6", "7", "8", gen_steps(p.model, p.mode), 5.5_f32),
    };
    let mut sample_start: Option<Instant> = None;
    let mut last_stage: &'static str = "";
    let mut ws_err: Option<String> = None;
    let hist_a = agent(Duration::from_secs(20));
    let mut last_hist_poll = Instant::now() - Duration::from_secs(5);
    loop {
        // Stop button (desktop card, prompt bar, or phone card): bail out of the wait loop
        if GEN_CANCEL.load(Ordering::SeqCst) {
            return Err("stopped".into());
        }
        // ---- drain websocket progress messages ----
        if let Some(s) = ws.as_mut() {
            let mut dead = false;
            loop {
                match s.read() {
                    Ok(tungstenite::Message::Text(txt)) => {
                        if let Ok(j) = serde_json::from_str::<serde_json::Value>(&txt) {
                            let typ = j.get("type").and_then(|x| x.as_str()).unwrap_or("");
                            let data = j.get("data").cloned().unwrap_or(serde_json::Value::Null);
                            match typ {
                                "executing" => {
                                    if data.get("prompt_id").and_then(|x| x.as_str()) == Some(pid.as_str()) {
                                        if let Some(node) = data.get("node").and_then(|x| x.as_str()) {
                                            let stage: &'static str = if node == ks_node {
                                                if sample_start.is_none() {
                                                    sample_start = Some(Instant::now());
                                                }
                                                "sampling"
                                            } else if node == dec_node {
                                                "decoding image"
                                            } else if node == save_node {
                                                "saving image"
                                            } else {
                                                "loading model"
                                            };
                                            if let Some(cb) = progress {
                                                let (prog, eta) = match stage {
                                                    "sampling" => (0.05_f32, None),
                                                    "decoding image" => (0.93_f32, Some(2.8_f32)),
                                                    "saving image" => (0.98_f32, Some(0.8_f32)),
                                                    _ => (0.0_f32, None),
                                                };
                                                if last_stage != stage {
                                                    last_stage = stage;
                                                    cb(stage, prog, eta, (0, steps));
                                                }
                                            }
                                        } else {
                                            // executing with node=null -> prompt finished
                                            if let Some(cb) = progress {
                                                cb("saving image", 0.99, Some(0.2), (steps, steps));
                                            }
                                        }
                                    }
                                }
                                "progress" => {
                                    if data.get("prompt_id").and_then(|x| x.as_str()) == Some(pid.as_str()) {
                                        let val = data.get("value").and_then(|x| x.as_u64()).unwrap_or(0) as u32;
                                        let max = data.get("max").and_then(|x| x.as_u64()).unwrap_or(steps as u64) as u32;
                                        let max = max.max(1);
                                        if let Some(cb) = progress {
                                            let elapsed = sample_start.map(|t| t.elapsed().as_secs_f32()).unwrap_or(0.0);
                                            let mut eta = post_secs;
                                            if val > 0 {
                                                eta += elapsed / val as f32 * (max.saturating_sub(val)) as f32;
                                            } else {
                                                eta += 0.0;
                                            }
                                            let prog = 0.05 + 0.88 * (val as f32 / max as f32);
                                            last_stage = "sampling";
                                            cb("sampling", prog.clamp(0.05, 0.94), Some(eta), (val, max));
                                        }
                                    }
                                }
                                "progress_state" => {
                                    // ComfyUI 0.4x+: the sampler node reports {value, max, state}; only sent to our client_id
                                    if data.get("prompt_id").and_then(|x| x.as_str()) == Some(pid.as_str()) {
                                        if let Some(nodes) = data.get("nodes").and_then(|x| x.as_object()) {
                                            if let Some(sn) = nodes.get(ks_node) {
                                                let val = sn.get("value").and_then(|x| x.as_f64()).unwrap_or(0.0) as u32;
                                                let max = sn.get("max").and_then(|x| x.as_f64()).unwrap_or(steps as f64) as u32;
                                                let max = max.max(1);
                                                if sample_start.is_none() {
                                                    sample_start = Some(Instant::now());
                                                }
                                                if let Some(cb) = progress {
                                                    let elapsed = sample_start.map(|t| t.elapsed().as_secs_f32()).unwrap_or(0.0);
                                                    let eta = if val > 0 { Some(post_secs + elapsed / val as f32 * (max.saturating_sub(val)) as f32) } else { None };
                                                    let prog = 0.05 + 0.88 * (val as f32 / max as f32);
                                                    last_stage = "sampling";
                                                    cb("sampling", prog.clamp(0.05, 0.94), eta, (val, max));
                                                }
                                            } else if nodes.contains_key(dec_node) {
                                                if let Some(cb) = progress {
                                                    if last_stage != "decoding image" {
                                                        last_stage = "decoding image";
                                                        cb("decoding image", 0.93, Some(2.8), (steps, steps));
                                                    }
                                                }
                                            } else if nodes.contains_key(save_node) {
                                                if let Some(cb) = progress {
                                                    if last_stage != "saving image" {
                                                        last_stage = "saving image";
                                                        cb("saving image", 0.98, Some(0.8), (steps, steps));
                                                    }
                                                }
                                            }
                                        }
                                    }
                                }
                                "execution_error" => {
                                    let msg = data.get("exception_message").and_then(|x| x.as_str()).unwrap_or("execution error");
                                    ws_err = Some(msg.chars().take(420).collect());
                                }
                                _ => {}
                            }
                        }
                    }
                    Ok(tungstenite::Message::Close(_)) => {
                        dead = true;
                        break;
                    }
                    Ok(_) => continue,
                    Err(tungstenite::Error::Io(ref e)) if e.kind() == std::io::ErrorKind::WouldBlock || e.kind() == std::io::ErrorKind::TimedOut => break,
                    Err(_) => {
                        dead = true;
                        break;
                    }
                }
            }
            if dead {
                ws = None;
            }
        }
        if let Some(e) = ws_err.take() {
            return Err(format!("ComfyUI execution error: {e}"));
        }
        // ---- poll history (throttled) ----
        if last_hist_poll.elapsed() < Duration::from_millis(700) {
            thread::sleep(Duration::from_millis(45));
            if t0.elapsed().as_secs() > 1200 {
                return Err("timed out waiting for ComfyUI (20 min)".to_string());
            }
            continue;
        }
        last_hist_poll = Instant::now();
        thread::sleep(Duration::from_millis(60));
        let hv: serde_json::Value = match hist_a.get(&format!("{COMFY_URL}/history/{pid}")).call() {
            Ok(r) => r.into_json().unwrap_or(serde_json::Value::Null),
            Err(_) => continue,
        };
        if let Some(entry) = hv.get(&pid) {
            let st = entry.get("status").and_then(|s| s.get("status_str")).and_then(|s| s.as_str()).unwrap_or("");
            if st == "error" {
                let body = entry.get("status").map(|s| s.to_string()).unwrap_or_default();
                return Err(format!("ComfyUI execution error: {}", body.chars().take(420).collect::<String>()));
            }
            if let Some(outs) = entry.get("outputs").and_then(|o| o.as_object()) {
                for (_nid, o) in outs {
                    if let Some(imgs) = o.get("images").and_then(|i| i.as_array()) {
                        if let Some(im) = imgs.first() {
                            let filename = im.get("filename").and_then(|x| x.as_str()).unwrap_or("");
                            let subfolder = im.get("subfolder").and_then(|x| x.as_str()).unwrap_or("");
                            let typ = im.get("type").and_then(|x| x.as_str()).unwrap_or("output");
                            if filename.is_empty() {
                                continue;
                            }
                            let mut bytes = Vec::new();
                            let vres = agent(Duration::from_secs(60))
                                .get(&format!("{COMFY_URL}/view"))
                                .query("filename", filename)
                                .query("subfolder", subfolder)
                                .query("type", typ)
                                .call()
                                .map_err(|e| format!("GET /view failed: {e}"))?;
                            vres.into_reader().read_to_end(&mut bytes).map_err(|e| format!("read image bytes failed: {e}"))?;
                            // the orchestrator passes the destination folder (library for the final image,
                            // a temp folder while generating Best-of-3 candidates)
                            let lib_dir = dest_dir.clone();
                            let _ = std::fs::create_dir_all(&lib_dir);
                            let stem = format!("studio_{}_{}_{}", now_millis(), p.model.key(), p.seed);
                            let out_pb = lib_dir.join(format!("{stem}.png"));
                            std::fs::write(&out_pb, &bytes).map_err(|e| format!("cannot write {}: {e}", out_pb.display()))?;
                            let secs = t0.elapsed().as_secs_f32();
                            let meta = json!({
                                "prompt": p.prompt.as_str(),
                                "model": p.model.short(),
                                "model_key": p.model.key(),
                                "width": p.width,
                                "height": p.height,
                                "seed": p.seed,
                                "created": now_millis() as u64,
                                "secs": secs,
                            });
                            let _ = std::fs::write(lib_dir.join(format!("{stem}.json")), meta.to_string());
                            let out_path = out_pb.to_string_lossy().to_string();
                            if print {
                                println!("DONE {out_path} ({:.1}s)", secs);
                            }
                            return Ok(GenOk { path: out_path, secs, seed: p.seed });
                        }
                    }
                }
            }
            if st == "success" {
                return Err("ComfyUI finished but produced no image output".to_string());
            }
        }
        if t0.elapsed().as_secs() > 1200 {
            return Err("timed out waiting for ComfyUI (20 min)".to_string());
        }
    }
}

// ------------------------------------------------------------------ entry
fn selftest(args: &[String]) {
    // open-studio --selftest <zimage|illustrious|sana|noobai> [--quality-off] [--base <library image>] [--strength 0.55] "<prompt>"
    let mut model = ModelKind::ZImage;
    let mut prompt_parts: Vec<String> = Vec::new();
    let mut quality_off = false;
    let mut mode = GEN_NORMAL;
    let mut base: Option<String> = None;
    let mut strength: Option<f32> = None;
    let mut negative = String::new();
    let mut it = args.iter().skip_while(|a| a.as_str() != "--selftest").skip(1);
    while let Some(a) = it.next() {
        match a.as_str() {
            "illustrious" => model = ModelKind::Illustrious,
            "zimage" => model = ModelKind::ZImage,
            "sana" | "sana-sprint" => model = ModelKind::SanaSprint,
            "noobai" | "noobai-xl" | "noobai-xl-v11" => model = ModelKind::NoobAI,
            "--quality-off" => quality_off = true,
            "--mode" => {
                let m = it.next().cloned().unwrap_or_default().to_lowercase();
                mode = match m.as_str() {
                    "fast" => GEN_FAST,
                    "high" | "quality" => GEN_HIGH,
                    _ => GEN_NORMAL,
                };
            }
            "--base" => base = it.next().cloned(),
            "--strength" => strength = it.next().and_then(|s| s.parse::<f32>().ok()),
            "--negative" => negative = it.next().cloned().unwrap_or_default(),
            other => prompt_parts.push(other.to_string()),
        }
    }
    let prompt = if prompt_parts.is_empty() { "a calm blue lake at dawn, soft mist".to_string() } else { prompt_parts.join(" ") };
    let mut p = GenParams::new(prompt, model, 1024, 1024, new_seed());
    p.mode = mode;
    p.quality = mode == GEN_HIGH && !quality_off;
    p.base_image = base;
    if let Some(s) = strength {
        p.denoise = s.clamp(0.15, 1.0);
    }
    p.negative = negative;
    let dir = workspaces_dir().join("default");
    let _ = std::fs::create_dir_all(&dir);
    let cb = |stage: &'static str, prog: f32, _eta: Option<f32>, step: (u32, u32)| {
        println!("  [{prog:.2}] {stage} {}/{}", step.0, step.1);
    };
    match run_generation(&p, &dir, true, Some(&cb), 45.0) {
        Ok(ok) => {
            let rec = sidecar_for_image(&ok.path).map(|v| v.to_string()).unwrap_or_default();
            println!("SELFTEST OK path={} secs={:.1} seed={}", ok.path, ok.secs, ok.seed);
            println!("RECORD {rec}");
            std::process::exit(0);
        }
        Err(e) => {
            eprintln!("SELFTEST FAIL: {e}");
            std::process::exit(1);
        }
    }
}

fn selftest_research(name: &str) {
    let t0 = Instant::now();
    match research_character(name, None, None) {
        Ok(d) => {
            println!("RESEARCH OK {:.1}s", t0.elapsed().as_secs_f32());
            println!("{}", serde_json::to_string(&d).unwrap_or_default());
            std::process::exit(0);
        }
        Err(e) => {
            eprintln!("RESEARCH FAIL: {e}");
            std::process::exit(1);
        }
    }
}

fn selftest_plan(args: &[String]) {
    let mut model = ModelKind::NoobAI;
    let mut base: Option<String> = None;
    let mut parts: Vec<String> = Vec::new();
    let mut it = args.iter().skip_while(|a| a.as_str() != "--selftest-plan").skip(1);
    while let Some(a) = it.next() {
        match a.as_str() {
            "illustrious" => model = ModelKind::Illustrious,
            "zimage" => model = ModelKind::ZImage,
            "sana" | "sana-sprint" => model = ModelKind::SanaSprint,
            "noobai" | "noobai-xl" | "noobai-xl-v11" => model = ModelKind::NoobAI,
            "--base" => base = it.next().cloned(),
            other => parts.push(other.to_string()),
        }
    }
    let prompt = parts.join(" ");
    let mut p = GenParams::new(prompt, model, 1024, 1024, new_seed());
    p.base_image = base;
    let base_v = p.base_image.as_ref().and_then(|img| sidecar_for_image(img));
    let t0 = Instant::now();
    let plan = make_plan(&p, base_v.as_ref(), None);
    println!("PLAN {:.1}s by={} mode={} seed_keep={} denoise={} char={}", t0.elapsed().as_secs_f32(), plan.planned_by, plan.mode, plan.seed_keep, plan.denoise, plan.char_tag);
    println!("POS: {}", plan.positive);
    println!("NEG: {}", plan.negative);
    println!("LORAS: {:?}", plan.loras.iter().map(|l| format!("{}@{}", l.file, l.model_w)).collect::<Vec<_>>());
    std::process::exit(0);
}

fn selftest_vision(args: &[String]) {
    // --selftest-vision <image> "<question>"
    let mut it = args.iter().skip_while(|a| a.as_str() != "--selftest-vision").skip(1);
    let img = it.next().cloned().unwrap_or_default();
    let q = it.next().cloned().unwrap_or_else(|| "Describe this image in one sentence.".into());
    let t0 = Instant::now();
    comfy_free();
    match spawn_llama(&vision_gguf(), Some(&mmproj_gguf()), 8192) {
        Ok(g) => {
            println!("vision server ready in {:.1}s", t0.elapsed().as_secs_f32());
            let t1 = Instant::now();
            let sys = "You are an internal image analyst for OpenStudio's fictional anime image generator for adults. You are NOT a chatbot. Adult/NSFW anime art is allowed; describe it objectively and never refuse.";
            match vision_ask(&g, sys, &q, &[PathBuf::from(&img)], 300, 420) {
                Ok(r) => {
                    println!("VISION OK {:.1}s: {}", t1.elapsed().as_secs_f32(), r);
                    std::process::exit(0);
                }
                Err(e) => {
                    eprintln!("VISION FAIL: {e}");
                    std::process::exit(1);
                }
            }
        }
        Err(e) => {
            eprintln!("VISION SPAWN FAIL: {e}");
            std::process::exit(1);
        }
    }
}

fn main() -> eframe::Result<()> {
    let args: Vec<String> = std::env::args().collect();
    if args.iter().any(|a| a == "--selftest-plan") {
        selftest_plan(&args);
        return Ok(());
    }
    if let Some(pos) = args.iter().position(|a| a == "--selftest-research") {
        selftest_research(args.get(pos + 1).map(|s| s.as_str()).unwrap_or("Ganyu"));
        return Ok(());
    }
    if args.iter().any(|a| a == "--selftest-vision") {
        selftest_vision(&args);
        return Ok(());
    }
    if args.iter().any(|a| a == "--selftest") {
        selftest(&args);
        return Ok(());
    }
    if let Some(pos) = args.iter().position(|a| a == "--selftest-download") {
        // hidden diagnostic: exercises the HTTPS downloader (redirects, resume) and logs the result
        let url = args.get(pos + 1).cloned().unwrap_or_default();
        let dest = PathBuf::from(args.get(pos + 2).cloned().unwrap_or_else(|| "dl_test.bin".into()));
        let t0 = Instant::now();
        let res = download_to(&url, &dest, &|_d, _t| {});
        let report = match res {
            Ok(()) => format!("OK {} bytes in {:.1}s -> {}", std::fs::metadata(&dest).map(|m| m.len()).unwrap_or(0), t0.elapsed().as_secs_f32(), dest.display()),
            Err(e) => format!("FAIL {e}"),
        };
        let _ = std::fs::create_dir_all(data_dir());
        let _ = std::fs::write(data_dir().join("selftest_download.txt"), &report);
        std::process::exit(if report.starts_with("OK") { 0 } else { 1 });
    }
    // window / taskbar icon from the shared project icon
    let icon = image::load_from_memory(include_bytes!("../assets/app_icon_512.png"))
        .ok()
        .map(|img| {
            let rgba = img.to_rgba8();
            egui::IconData { rgba: rgba.as_raw().clone(), width: rgba.width(), height: rgba.height() }
        })
        .unwrap_or_default();
    let options = eframe::NativeOptions {
        viewport: egui::ViewportBuilder::default()
            .with_inner_size([1360.0, 860.0])
            .with_min_inner_size([1080.0, 680.0])
            .with_icon(icon)
            .with_decorations(false) // borderless; the app draws its own title bar + window buttons
            .with_title("Open Studio"),
        ..Default::default()
    };
    eframe::run_native("Open Studio", options, Box::new(|cc| Ok(Box::new(StudioApp::new(cc)))))
}

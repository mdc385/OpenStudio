//! OpenStudio Mobile (beta) — 100% Rust Android app (egui / eframe + wgpu).
//! ChatGPT-inspired mobile UI with:
//!  - opens straight into the app (no lock screen)
//!  - dark + light themes
//!  - English + Arabic (RTL) with IBM Plex Sans Arabic (HarfBuzz shaping via egui 0.38)
//!  - settings: theme, language, animations, PC connection (manual IP, rediscover, forget), traffic stats
//!  - LAN-only auto-discovery of the OpenStudio PC app + live progress/ETA + busy handling

use eframe::egui;
use egui::{Align2, Color32, CornerRadius, CursorIcon, FontFamily, FontId, Frame, Margin, Pos2, Rect, RichText, Sense, Stroke, Vec2};
use serde_json::json;
use std::collections::HashMap;
use std::io::Read;
use std::net::UdpSocket;
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{self, Receiver, Sender};
use std::sync::{Arc, Mutex, OnceLock};
use std::thread;
use std::time::{Duration, Instant};

// Android native bridge (default device keyboard via hidden EditText, IME height, notifications)
#[cfg(target_os = "android")]
#[path = "abridge_android.rs"]
mod abridge;

#[cfg(not(target_os = "android"))]
mod abridge {
    #[derive(Clone)]
    pub struct ImeEv {
        pub gen: i32,
        pub kind: i32,
        pub text: Option<String>,
        pub sel_start: usize,
        pub sel_end: usize,
    }
    pub fn set_text(_s: &str) {}
    pub fn get_text() -> String { String::new() }
    pub fn show_keyboard() {}
    pub fn hide_keyboard() {}
    pub fn start_keep_alive() {}
    pub fn stop_keep_alive() {}
    pub fn ensure_immersive() {}
    pub fn save_to_pictures(_path: &str, _name: &str) -> bool { false }
    pub fn share_image(_path: &str) {}
    pub fn ime_height_dp() -> f32 { 0.0 }
    pub fn notify_done(_title: &str, _body: &str) {}
    pub fn is_focused() -> bool { true }
    pub fn set_waker(_ctx: eframe::egui::Context) {}
    pub fn open_url(_url: &str) {}
    pub fn voice_events() -> Vec<(i32, String)> { Vec::new() }
    pub fn start_voice(_lang: &str) {}
    pub fn stop_voice() {}
    pub fn take_action() -> String { String::new() }
    pub fn install_apk(_path: &str) {}
    pub fn take_install_event() -> Option<(i32, String)> { None }
    pub fn update_widget_status(_status: &str, _online: bool, _model: &str) {}
    pub fn refresh_widgets() {}
    pub fn minimize_app() {}
    pub fn take_ime_events() -> Vec<ImeEv> { Vec::new() }
    pub fn ime_set_text(_text: &str, _sel_start: i32, _sel_end: i32, _gen: i32) {}
    pub fn ime_set_selection(_sel_start: i32, _sel_end: i32, _gen: i32) {}
    pub fn clipboard_get() -> String { String::new() }
    pub fn clipboard_set(_s: &str) {}
}

// shared prompt-suggestion engine (same file is included by the desktop app)
include!("prompt_algo.rs");
include!("col_mobile.rs");

// ------------------------------------------------------------------ constants
const PASSCODE: &str = "385i22722939";
const DEFAULT_PORT: u16 = 8765;
const DISCOVERY_PORT: u16 = 45678;
const APP_VERSION: &str = "1.9.6";
const GITHUB_REPO: &str = "mdc385/OpenStudio";
const DEVELOPER: &str = "Xoventic";

// lucide icons (ISC)
const ICON_FAMILY: &str = "icons";
const IC_MENU: &str = "\u{e115}";
const IC_SQUARE_PEN: &str = "\u{e172}";
const IC_PLUS: &str = "\u{e13d}";
const IC_ARROW_UP: &str = "\u{e04a}";
const IC_AUDIO_LINES: &str = "\u{e55a}";
const IC_X: &str = "\u{e1b2}";
const IC_LOCK: &str = "\u{e10b}";
const IC_MESSAGE_SQUARE: &str = "\u{e117}";
const IC_WIFI_OFF: &str = "\u{e1af}";
const IC_LOADER: &str = "\u{e10a}";
const IC_CHECK: &str = "\u{e06c}";
const IC_CHEVRON_DOWN: &str = "\u{e06d}";
const IC_SQUARE: &str = "\u{e167}";
const IC_REFRESH: &str = "\u{e145}";
const IC_ALERT: &str = "\u{e193}";
const IC_SPARKLES: &str = "\u{e412}";
const IC_ZAP: &str = "\u{e1b4}";
const IC_FLAME: &str = "\u{e0d2}";
const IC_DELETE: &str = "\u{e0ae}";
const IC_SETTINGS: &str = "\u{e154}";
const IC_MOON: &str = "\u{e11e}";
const IC_SUN: &str = "\u{e178}";
const IC_GLOBE: &str = "\u{e0e8}";
const IC_TRASH: &str = "\u{e18e}";
const IC_REFRESH_CCW: &str = "\u{e144}";
const IC_INFO: &str = "\u{e0f9}";
const IC_CPU: &str = "\u{e0a9}";
const IC_IMAGES: &str = "\u{e5c4}";
const IC_IMAGE: &str = "\u{e0f6}";
const IC_DOWNLOAD: &str = "\u{e0b2}";
const IC_SHARE: &str = "\u{e156}";
const IC_ELLIPSIS_V: &str = "\u{e0b7}";
const IC_PENCIL: &str = "\u{e1f9}";
const IC_MIC: &str = "\u{e118}";

static ANIMS: AtomicBool = AtomicBool::new(true);
/// true while the sidebar or the settings sheet is on screen (the only places that show the ping)
static SHOW_NET_DETAIL: AtomicBool = AtomicBool::new(false);
static ARABIC: AtomicBool = AtomicBool::new(false);
static LIGHT: AtomicBool = AtomicBool::new(false);
static DATA_DIR: OnceLock<PathBuf> = OnceLock::new();

#[derive(Clone, Copy, PartialEq)]
enum SheetKind {
    None,
    Picker,
    Settings,
    About,
}

#[derive(Clone)]
struct AppSettings {
    light: bool,
    arabic: bool,
    animations: bool,
}

impl Default for AppSettings {
    fn default() -> Self {
        Self { light: false, arabic: false, animations: true }
    }
}

fn alog(msg: &str) {
    #[cfg(target_os = "android")]
    unsafe {
        extern "C" {
            fn __android_log_write(prio: i32, tag: *const std::os::raw::c_char, text: *const std::os::raw::c_char) -> i32;
        }
        if let (Ok(tag), Ok(text)) = (std::ffi::CString::new("OpenStudio"), std::ffi::CString::new(msg)) {
            __android_log_write(4, tag.as_ptr(), text.as_ptr());
        }
    }
    #[cfg(not(target_os = "android"))]
    {
        let _ = msg;
    }
}

fn is_ar() -> bool {
    ARABIC.load(Ordering::Relaxed)
}
fn tr(en: &'static str, ar: &'static str) -> &'static str {
    if is_ar() {
        ar
    } else {
        en
    }
}
fn msg(en: &'static str, ar: &'static str) -> String {
    if is_ar() {
        ar.to_string()
    } else {
        en.to_string()
    }
}

/// Reorder mixed-direction text into visual order so egui (which lays runs left-to-right and
/// shapes each Arabic run with HarfBuzz) displays Arabic + English + numbers correctly.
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
    // Memoize the bidi pass + token reordering: the same labels and messages are re-visualised
    // on every painted frame in Arabic, and this was one of the largest per-frame CPU costs.
    static CACHE: OnceLock<Mutex<HashMap<String, String>>> = OnceLock::new();
    let cache = CACHE.get_or_init(|| Mutex::new(HashMap::with_capacity(512)));
    if let Ok(map) = cache.lock() {
        if let Some(hit) = map.get(text) {
            return hit.clone();
        }
    }
    let res = vis_compute(text);
    if let Ok(mut map) = cache.lock() {
        if map.len() >= 4096 {
            map.clear();
        }
        map.insert(text.to_string(), res.clone());
    }
    res
}
fn vis_compute(text: &str) -> String {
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
fn trunc_vis(ui: &egui::Ui, raw: &str, font: &FontId, col: Color32, max_w: f32) -> String {
    let full = T(raw);
    if ui.fonts_mut(|f| f.layout_no_wrap(full.clone(), font.clone(), col).size().x) <= max_w {
        return full;
    }
    let chars: Vec<char> = raw.chars().collect();
    let (mut lo, mut hi) = (1usize, chars.len().saturating_sub(1));
    let mut best = "\u{2026}".to_string();
    while lo <= hi {
        let mid = (lo + hi) / 2;
        let cut: String = chars[..mid].iter().collect();
        let cand = format!("{}\u{2026}", cut.trim_end());
        let v = T(&cand);
        if ui.fonts_mut(|f| f.layout_no_wrap(v.clone(), font.clone(), col).size().x) <= max_w {
            best = v;
            lo = mid + 1;
        } else {
            if mid == 0 {
                break;
            }
            hi = mid - 1;
        }
    }
    best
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

// Cached FontFamily handles: `FontFamily::Name(Arc::from(..))` allocated a fresh string on
// every call, and these helpers run dozens of times per frame.
fn fam_icons() -> FontFamily {
    static F: OnceLock<FontFamily> = OnceLock::new();
    F.get_or_init(|| FontFamily::Name(Arc::from(ICON_FAMILY))).clone()
}
fn fam_ar() -> FontFamily {
    static F: OnceLock<FontFamily> = OnceLock::new();
    F.get_or_init(|| FontFamily::Name(Arc::from("ar"))).clone()
}
fn fam_ar_medium() -> FontFamily {
    static F: OnceLock<FontFamily> = OnceLock::new();
    F.get_or_init(|| FontFamily::Name(Arc::from("ar-medium"))).clone()
}
fn fam_sans_medium() -> FontFamily {
    static F: OnceLock<FontFamily> = OnceLock::new();
    F.get_or_init(|| FontFamily::Name(Arc::from("sans-medium"))).clone()
}
fn ifont(size: f32) -> FontId {
    FontId::new(size, fam_icons())
}
fn reg(size: f32) -> FontId {
    if is_ar() {
        FontId::new(size, fam_ar())
    } else {
        FontId::new(size, FontFamily::Proportional)
    }
}
fn medium(size: f32) -> FontId {
    if is_ar() {
        FontId::new(size, fam_ar_medium())
    } else {
        FontId::new(size, fam_sans_medium())
    }
}
fn lerp_color(a: Color32, b: Color32, k: f32) -> Color32 {
    let k = k.clamp(0.0, 1.0);
    let l = |x: u8, y: u8| (x as f32 + (y as f32 - x as f32) * k) as u8;
    Color32::from_rgb(l(a.r(), b.r()), l(a.g(), b.g()), l(a.b(), b.b()))
}
fn paint_icon(p: &egui::Painter, center: Pos2, glyph: &str, size: f32, col: Color32) {
    p.text(center, Align2::CENTER_CENTER, glyph, ifont(size), col);
}

// ---- model brand icons (vector SVGs rasterized to 64px PNGs in assets/models_icons) ----
const MODEL_ICON_Z: &[u8] = include_bytes!("../assets/models_icons/z-image-turbo-icon.png");
const MODEL_ICON_ILL: &[u8] = include_bytes!("../assets/models_icons/illustrious-xl-icon.png");
const MODEL_ICON_SANA: &[u8] = include_bytes!("../assets/models_icons/sana-sprint-icon.png");
const MODEL_ICON_NOOB: &[u8] = include_bytes!("../assets/models_icons/noobai-xl-icon.png");
fn model_icon_tex(ctx: &egui::Context, model: usize) -> egui::TextureHandle {
    let idx = match model {
        0 => 0,
        1 => 1,
        2 => 2,
        _ => 3,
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
fn paint_model_icon(ui: &egui::Ui, center: Pos2, model: usize, size: f32) {
    let tex = model_icon_tex(ui.ctx(), model);
    let rect = Rect::from_center_size(center, Vec2::splat(size));
    let img = egui::Image::new(egui::load::SizedTexture::new(tex.id(), rect.size())).corner_radius((size * 0.24).round() as u8);
    img.paint_at(ui, rect);
}
fn ease_out(t: f32) -> f32 {
    let t = t.clamp(0.0, 1.0);
    1.0 - (1.0 - t).powi(3)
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
fn fmt_bytes(n: u64) -> String {
    if n >= 1_048_576 {
        format!("{:.2} MB", n as f64 / 1_048_576.0)
    } else if n >= 1024 {
        format!("{:.1} KB", n as f64 / 1024.0)
    } else {
        format!("{n} B")
    }
}

// ------------------------------------------------------------------ palette (dark / light)
#[derive(Clone, Copy)]
struct Pal {
    bg: Color32,
    surf: Color32,
    surf2: Color32,
    surf3: Color32,
    bubble: Color32,
    text: Color32,
    muted: Color32,
    dim: Color32,
    border: Color32,
    border_hi: Color32,
    accent: Color32,
    accent_soft: Color32,
    accent_bg: Color32,
    green: Color32,
    amber: Color32,
    red: Color32,
    err_bg: Color32,
    err_border: Color32,
    comp_bg: Color32,
    comp_border: Color32,
    send_bg: Color32,
    send_icon: Color32,
    on_accent: Color32,
    sidebar: Color32,
    sidebar_active: Color32,
}

fn pal() -> Pal {
    if LIGHT.load(Ordering::Relaxed) {
        // ChatGPT-like light theme
        Pal {
            bg: Color32::from_rgb(255, 255, 255),
            surf: Color32::from_rgb(244, 244, 246),
            surf2: Color32::from_rgb(235, 235, 238),
            surf3: Color32::from_rgb(222, 222, 227),
            bubble: Color32::from_rgb(233, 233, 236),
            text: Color32::from_rgb(13, 13, 15),
            muted: Color32::from_rgb(104, 104, 114),
            dim: Color32::from_rgb(148, 148, 158),
            border: Color32::from_rgb(228, 228, 233),
            border_hi: Color32::from_rgb(205, 205, 212),
            accent: Color32::from_rgb(217, 119, 6),
            accent_soft: Color32::from_rgb(240, 200, 150),
            accent_bg: Color32::from_rgb(253, 243, 227),
            green: Color32::from_rgb(22, 163, 74),
            amber: Color32::from_rgb(217, 119, 6),
            red: Color32::from_rgb(220, 38, 38),
            err_bg: Color32::from_rgb(254, 242, 242),
            err_border: Color32::from_rgb(252, 202, 202),
            comp_bg: Color32::from_rgb(244, 244, 246),
            comp_border: Color32::from_rgb(228, 228, 233),
            send_bg: Color32::from_rgb(13, 13, 15),
            send_icon: Color32::from_rgb(255, 255, 255),
            on_accent: Color32::WHITE,
            sidebar: Color32::from_rgb(249, 249, 250),
            sidebar_active: Color32::from_rgb(234, 234, 238),
        }
    } else {
        Pal {
            bg: Color32::from_rgb(0, 0, 0),
            surf: Color32::from_rgb(20, 20, 22),
            surf2: Color32::from_rgb(34, 34, 37),
            surf3: Color32::from_rgb(48, 48, 52),
            bubble: Color32::from_rgb(44, 44, 46),
            text: Color32::from_rgb(236, 236, 238),
            muted: Color32::from_rgb(158, 158, 162),
            dim: Color32::from_rgb(104, 104, 110),
            border: Color32::from_rgb(40, 40, 44),
            border_hi: Color32::from_rgb(58, 58, 63),
            accent: Color32::from_rgb(255, 169, 77),
            accent_soft: Color32::from_rgb(122, 82, 40),
            accent_bg: Color32::from_rgb(40, 34, 26),
            green: Color32::from_rgb(74, 222, 128),
            amber: Color32::from_rgb(251, 191, 36),
            red: Color32::from_rgb(248, 113, 113),
            err_bg: Color32::from_rgb(26, 20, 20),
            err_border: Color32::from_rgb(84, 42, 42),
            comp_bg: Color32::from_rgb(33, 33, 36),
            comp_border: Color32::from_rgb(48, 48, 52),
            send_bg: Color32::from_rgb(232, 232, 235),
            send_icon: Color32::from_rgb(14, 14, 16),
            on_accent: Color32::from_rgb(20, 14, 6),
            sidebar: Color32::from_rgb(18, 18, 20),
            sidebar_active: Color32::from_rgb(34, 34, 38),
        }
    }
}

fn data_dir() -> PathBuf {
    let d = DATA_DIR.get().cloned().unwrap_or_else(|| std::env::temp_dir().join("openstudio-mobile"));
    let _ = std::fs::create_dir_all(&d);
    d
}
// ------------------------------------------------------------------ prompt history + smart suggestions
fn prompt_history_path_m() -> PathBuf {
    data_dir().join("prompts_history.jsonl")
}
fn lib_now_ms() -> u64 {
    std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_millis() as u64).unwrap_or(0)
}
fn load_prompt_history_m() -> Vec<PromptSample> {
    let mut out: Vec<PromptSample> = Vec::new();
    if let Ok(txt) = std::fs::read_to_string(prompt_history_path_m()) {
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
fn push_prompt_history_m(prompt: &str) {
    use std::io::Write as _;
    let text = prompt.trim();
    if text.is_empty() {
        return;
    }
    let line = json!({"ts": lib_now_ms(), "prompt": text}).to_string();
    if let Ok(mut f) = std::fs::OpenOptions::new().create(true).append(true).open(prompt_history_path_m()) {
        let _ = writeln!(f, "{line}");
    }
}
/// Merge the history file with the prompts saved beside the local library images.
fn sync_prompt_history_m() {
    let mut map: std::collections::HashMap<(String, u64), ()> = std::collections::HashMap::new();
    for s in load_prompt_history_m() {
        map.insert((s.text, s.ts), ());
    }
    let lib = data_dir().join("library");
    if let Ok(rd) = std::fs::read_dir(&lib) {
        for e in rd.flatten() {
            let p = e.path();
            if p.extension().and_then(|x| x.to_str()) != Some("json") {
                continue;
            }
            if let Ok(txt) = std::fs::read_to_string(&p) {
                if let Ok(v) = serde_json::from_str::<serde_json::Value>(&txt) {
                    if let Some(pr) = v.get("prompt").and_then(|x| x.as_str()) {
                        let text = pr.trim();
                        if !text.is_empty() {
                            map.insert((text.to_string(), v.get("created").and_then(|x| x.as_u64()).unwrap_or(0)), ());
                        }
                    }
                }
            }
        }
    }
    let mut all: Vec<(u64, String)> = map.into_keys().map(|(tm, ts)| (ts, tm)).collect();
    all.sort_by(|a, b| a.0.cmp(&b.0).then(a.1.cmp(&b.1)));
    if all.len() > 600 {
        let start = all.len() - 600;
        all.drain(0..start);
    }
    let mut out = String::new();
    for (ts, tm) in all {
        out.push_str(&json!({"ts": ts, "prompt": tm}).to_string());
        out.push('\n');
    }
    let _ = std::fs::write(prompt_history_path_m(), out);
}
fn default_suggestions_m() -> Vec<String> {
    vec![
        msg("Ink wash mountain lake", "بحيرة جبلية بأسلوب الحبر"),
        msg("Anime portrait, cherry blossoms", "بورتريه أنمي وزهور الكرز"),
        msg("Cinematic lighthouse at dusk", "منارة سينمائية عند الغروب"),
    ]
}
fn compute_suggestions_m() -> Vec<String> {
    let hist = load_prompt_history_m();
    match generate_prompt_suggestions(&hist, is_ar()) {
        Some(v) if v.len() >= 3 => v.into_iter().take(3).collect(),
        _ => default_suggestions_m(),
    }
}

fn chats_path_m() -> PathBuf {
    data_dir().join("chats.json")
}

/// Persist the conversations (text + metadata; generated images are referenced by their path in the
/// local library and loaded lazily when the chat is shown again).
fn save_chats_m(chats: &[Chat], active: usize) {
    let mut arr: Vec<serde_json::Value> = Vec::new();
    let start = chats.len().saturating_sub(60);
    for ch in &chats[start..] {
        let mut items: Vec<serde_json::Value> = Vec::new();
        let istart = ch.items.len().saturating_sub(80);
        for it in &ch.items[istart..] {
            match it {
                Item::User(t) => items.push(json!({"k": "u", "t": t})),
                Item::Asst(m) => {
                    let mut o = json!({"k": "a", "p": m.prompt, "m": m.model, "s": m.size_idx});
                    if let Some(j) = &m.job_id {
                        o["jid"] = json!(j);
                    }
                    match &m.state {
                        AsstState::Done { w, h, secs, path, nsfw, .. } => {
                            o["st"] = json!("done");
                            o["w"] = json!(w);
                            o["h"] = json!(h);
                            o["secs"] = json!(secs);
                            o["nsfw"] = json!(nsfw);
                            if let Some(p) = path {
                                o["path"] = json!(p.to_string_lossy());
                            }
                        }
                        AsstState::Failed { err, busy } => {
                            o["st"] = json!("failed");
                            o["err"] = json!(err);
                            o["busy"] = json!(busy);
                        }
                        AsstState::Pending { .. } => {
                            // still generating: becomes an "interrupted" card if the app closes now
                            o["st"] = json!("pending");
                        }
                    }
                    items.push(o);
                }
            }
        }
        arr.push(json!({"title": ch.title, "items": items}));
    }
    let active_rel = active.saturating_sub(start);
    let root = json!({"v": 1, "active": active_rel, "chats": arr});
    let path = chats_path_m();
    let tmp = path.with_extension("json.tmp");
    if std::fs::write(&tmp, root.to_string()).is_ok() {
        let _ = std::fs::rename(&tmp, &path);
    }
}

fn load_chats_m() -> (Vec<Chat>, usize) {
    let mut chats: Vec<Chat> = Vec::new();
    let mut active = 0usize;
    if let Ok(txt) = std::fs::read_to_string(chats_path_m()) {
        if let Ok(v) = serde_json::from_str::<serde_json::Value>(&txt) {
            if let Some(arr) = v.get("chats").and_then(|x| x.as_array()) {
                for c in arr {
                    let title = c.get("title").and_then(|x| x.as_str()).unwrap_or("New chat").to_string();
                    let mut items: Vec<Item> = Vec::new();
                    if let Some(its) = c.get("items").and_then(|x| x.as_array()) {
                        for it in its {
                            match it.get("k").and_then(|x| x.as_str()).unwrap_or("") {
                                "u" => {
                                    let tx = it.get("t").and_then(|x| x.as_str()).unwrap_or("").to_string();
                                    if !tx.is_empty() {
                                        items.push(Item::User(tx));
                                    }
                                }
                                "a" => {
                                    let prompt = it.get("p").and_then(|x| x.as_str()).unwrap_or("").to_string();
                                    let mi = it.get("m").and_then(|x| x.as_u64()).unwrap_or(0) as usize;
                                    let model = if mi < MODELS.len() { mi } else { 0 };
                                    let si = it.get("s").and_then(|x| x.as_u64()).unwrap_or(0) as usize;
                                    let size_idx = if si < SIZES.len() { si } else { 0 };
                                    let st = it.get("st").and_then(|x| x.as_str()).unwrap_or("failed");
                                    let state = match st {
                                        "done" => {
                                            let w = it.get("w").and_then(|x| x.as_u64()).unwrap_or(1024).clamp(1, 8192) as u32;
                                            let h = it.get("h").and_then(|x| x.as_u64()).unwrap_or(1024).clamp(1, 8192) as u32;
                                            let secs = it.get("secs").and_then(|x| x.as_f64()).unwrap_or(0.0) as f32;
                                            let nsfw = it.get("nsfw").and_then(|x| x.as_bool()).unwrap_or(false);
                                            let path = it.get("path").and_then(|x| x.as_str()).filter(|p| !p.is_empty()).map(PathBuf::from);
                                            AsstState::Done { tex: None, w, h, secs, path, nsfw }
                                        }
                                        "pending" => AsstState::Failed {
                                            err: msg("Generation was interrupted when the app closed — tap Try again.", "انقطع التوليد عند إغلاق التطبيق — اضغط إعادة المحاولة."),
                                            busy: false,
                                        },
                                        _ => {
                                            let err = it.get("err").and_then(|x| x.as_str()).unwrap_or("").to_string();
                                            let busy = it.get("busy").and_then(|x| x.as_bool()).unwrap_or(false);
                                            AsstState::Failed { err, busy }
                                        }
                                    };
                                    let job_id = it.get("jid").and_then(|x| x.as_str()).filter(|s| !s.is_empty()).map(|s| s.to_string());
                                    items.push(Item::Asst(AsstMsg { prompt, model, size_idx, state, job_id }));
                                }
                                _ => {}
                            }
                        }
                    }
                    chats.push(Chat { title, items });
                }
            }
            active = v.get("active").and_then(|x| x.as_u64()).unwrap_or(0) as usize;
        }
    }
    if chats.is_empty() {
        chats.push(Chat { title: "New chat".into(), items: Vec::new() });
    }
    let active = active.min(chats.len().saturating_sub(1));
    (chats, active)
}

/// Lazy texture for images restored from chats.json: decoded on a worker thread, cached by
/// path + mtime. While it is loading this returns None and keeps the UI repainting.
fn chat_tex_get(ctx: &egui::Context, path: &std::path::Path) -> Option<egui::TextureHandle> {
    #[derive(Clone)]
    struct E {
        mtime: u64,
        tex: Option<egui::TextureHandle>,
        started: Option<Instant>,
        failed: bool,
    }
    static CACHE: OnceLock<Mutex<HashMap<PathBuf, E>>> = OnceLock::new();
    let cache = CACHE.get_or_init(|| Mutex::new(HashMap::new()));
    let mtime = file_mtime_ms(path);
    let mut spawn = false;
    {
        let Ok(mut map) = cache.lock() else { return None };
        let e = map.entry(path.to_path_buf()).or_insert(E { mtime, tex: None, started: None, failed: false });
        if e.mtime != mtime {
            e.mtime = mtime;
            e.tex = None;
            e.started = None;
            e.failed = false;
        }
        if let Some(tx) = &e.tex {
            return Some(tx.clone());
        }
        if e.failed {
            return None;
        }
        if e.started.map(|s| s.elapsed() > Duration::from_secs(15)).unwrap_or(true) {
            e.started = Some(Instant::now());
            spawn = true;
        }
    }
    if spawn {
        let path2 = path.to_path_buf();
        let ctx2 = ctx.clone();
        thread::spawn(move || {
            let tex = image::open(&path2).ok().map(|im| {
                let rgba = im.to_rgba8();
                let (w, h) = (rgba.width() as usize, rgba.height() as usize);
                let col = egui::ColorImage::from_rgba_unmultiplied([w, h], rgba.as_raw());
                ctx2.load_texture(format!("chatimg-{}", path2.display()), col, egui::TextureOptions::LINEAR)
            });
            let failed = tex.is_none();
            if let Ok(mut map) = cache.lock() {
                if let Some(e) = map.get_mut(&path2) {
                    if e.mtime == mtime {
                        if let Some(tx) = tex {
                            e.tex = Some(tx);
                        }
                        e.failed = failed;
                    }
                }
            }
            ctx2.request_repaint();
        });
    }
    ctx.request_repaint_after(Duration::from_millis(80));
    None
}

fn load_settings_file() -> AppSettings {
    let mut s = AppSettings::default();
    if let Ok(txt) = std::fs::read_to_string(data_dir().join("settings.cfg")) {
        for line in txt.lines() {
            if let Some((k, v)) = line.split_once('=') {
                let on = v.trim() == "1" || v.trim() == "true";
                match k.trim() {
                    "light" => s.light = on,
                    "arabic" => s.arabic = on,
                    "animations" => s.animations = on,
                    _ => {}
                }
            }
        }
    }
    s
}
fn save_settings_file(s: &AppSettings) {
    let txt = format!("light={}\narabic={}\nanimations={}\n", if s.light { 1 } else { 0 }, if s.arabic { 1 } else { 0 }, if s.animations { 1 } else { 0 });
    let _ = std::fs::write(data_dir().join("settings.cfg"), txt);
}
fn load_saved() -> Option<(String, u16)> {
    let txt = std::fs::read_to_string(data_dir().join("pc.txt")).ok()?;
    let s = txt.trim().to_string();
    if s.is_empty() {
        return None;
    }
    Some(parse_addr(&s))
}
fn save_saved(ip: &str, port: u16) {
    let _ = std::fs::write(data_dir().join("pc.txt"), if port == DEFAULT_PORT { ip.to_string() } else { format!("{ip}:{port}") });
}
fn parse_addr(s: &str) -> (String, u16) {
    let s = s.trim().trim_start_matches("http://").trim_end_matches('/');
    match s.rsplit_once(':') {
        Some((h, p)) if p.chars().all(|c| c.is_ascii_digit()) && !p.is_empty() => (h.to_string(), p.parse().unwrap_or(DEFAULT_PORT)),
        _ => (s.to_string(), DEFAULT_PORT),
    }
}

fn setup_fonts(ctx: &egui::Context) {
    let mut fonts = egui::FontDefinitions::default();
    fonts.font_data.insert("lucide".to_owned(), Arc::new(egui::FontData::from_static(include_bytes!("../assets/icons/lucide.ttf"))));
    fonts.font_data.insert("inter".to_owned(), Arc::new(egui::FontData::from_static(include_bytes!("../assets/fonts/inter400.ttf"))));
    fonts.font_data.insert("inter-medium".to_owned(), Arc::new(egui::FontData::from_static(include_bytes!("../assets/fonts/inter500.ttf"))));
    // IBM Plex Sans Arabic — modern, clean Arabic UI typeface
    fonts.font_data.insert("plex-ar".to_owned(), Arc::new(egui::FontData::from_static(include_bytes!("../assets/fonts/plex-ar-400.ttf"))));
    fonts.font_data.insert("plex-ar-medium".to_owned(), Arc::new(egui::FontData::from_static(include_bytes!("../assets/fonts/plex-ar-500.ttf"))));
    fonts.font_data.insert("plex-ar-semibold".to_owned(), Arc::new(egui::FontData::from_static(include_bytes!("../assets/fonts/plex-ar-600.ttf"))));
    fonts.families.insert(FontFamily::Name(Arc::from(ICON_FAMILY)), vec!["lucide".to_owned()]);
    fonts.families.insert(FontFamily::Name(Arc::from("sans-medium")), vec!["inter-medium".to_owned(), "inter".to_owned(), "plex-ar-medium".to_owned()]);
    fonts.families.insert(FontFamily::Name(Arc::from("ar")), vec!["plex-ar".to_owned(), "inter".to_owned()]);
    fonts.families.insert(FontFamily::Name(Arc::from("ar-medium")), vec!["plex-ar-medium".to_owned(), "plex-ar-semibold".to_owned(), "inter-medium".to_owned()]);
    let prop = fonts.families.entry(FontFamily::Proportional).or_default();
    prop.insert(0, "inter".to_owned());
    prop.insert(1, "plex-ar".to_owned());
    ctx.set_fonts(fonts);
}

fn setup_style(ctx: &egui::Context) {
    let c = pal();
    let light = LIGHT.load(Ordering::Relaxed);
    let mut style = egui::Style::default();
    ctx.set_theme(if light { egui::Theme::Light } else { egui::Theme::Dark });
    style.text_styles = [
        (egui::TextStyle::Body, FontId::new(16.0, FontFamily::Proportional)),
        (egui::TextStyle::Button, FontId::new(15.0, FontFamily::Proportional)),
        (egui::TextStyle::Small, FontId::new(12.5, FontFamily::Proportional)),
        (egui::TextStyle::Heading, FontId::new(26.0, FontFamily::Proportional)),
        (egui::TextStyle::Monospace, FontId::new(12.5, FontFamily::Monospace)),
    ]
    .into();
    style.spacing.item_spacing = Vec2::new(8.0, 8.0);
    style.spacing.button_padding = Vec2::new(10.0, 6.0);
    let mut v = if light { egui::Visuals::light() } else { egui::Visuals::dark() };
    v.panel_fill = c.bg;
    v.window_fill = c.surf;
    v.extreme_bg_color = c.surf2;
    v.faint_bg_color = c.surf;
    v.override_text_color = Some(c.text);
    v.selection.bg_fill = if light { Color32::from_rgb(250, 220, 170) } else { Color32::from_rgb(80, 58, 32) };
    v.selection.stroke = Stroke::new(1.0, c.accent);
    v.widgets.inactive.bg_fill = c.surf2;
    v.widgets.inactive.weak_bg_fill = c.surf2;
    v.widgets.inactive.bg_stroke = Stroke::new(1.0, c.border_hi);
    v.widgets.hovered.bg_fill = c.surf3;
    v.widgets.hovered.weak_bg_fill = c.surf3;
    v.widgets.active.bg_fill = c.accent_soft;
    v.widgets.active.weak_bg_fill = c.accent_soft;
    let mut sc = egui::style::ScrollStyle::floating();
    sc.bar_width = 4.0;
    sc.floating_width = 3.0;
    sc.foreground_color = !light;
    sc.dormant_handle_opacity = 0.0;
    sc.active_handle_opacity = 0.55;
    style.spacing.scroll = sc;
    style.visuals = v;
    ctx.all_styles_mut(move |s| {
        *s = style.clone();
    });
}

// ------------------------------------------------------------------ models & data
const MODELS: [(&str, &str, &str, &str, &str, &str); 4] = [
    ("z-image-turbo", "Z-Image-Turbo 6B", "Fast · 8 steps · ink, painterly, manga", "سريع · 8 خطوات · حبر ولوحات وخيال", IC_ZAP, "سريع · 8 خطوات · حبر ومانغا"),
    ("illustrious-xl-v17", "Illustrious XL v17", "Anime · 28 steps · danbooru tags, detail", "أنمي · 28 خطوة · وسوم دانبورو وتفاصيل دقيقة", IC_SPARKLES, "أنمي · 28 خطوة · تفاصيل"),
    ("sana-sprint", "Sana-Sprint 0.6B", "Ultra fast · 2 steps · 1024px", "فائق السرعة · خطوتان · 1024px", IC_ZAP, "فائق السرعة · خطوتان"),
    ("noobai-xl-v11", "NoobAI-XL v1.1", "Anime · NSFW+ · 30 steps · Danbooru + e621", "أنمي · NSFW+ · 30 خطوة · وسوم Danbooru وe621", IC_FLAME, "أنمي · NSFW+ · 30 خطوة"),
];
const SIZES: [(&str, u32, u32); 3] = [("1:1", 1024, 1024), ("16:9", 1344, 768), ("9:16", 768, 1344)];

enum AsstState {
    Pending { started: Instant, stage: String, prog: f32, eta: Option<f32>, step: (u32, u32), live: bool },
    Done { tex: Option<egui::TextureHandle>, w: u32, h: u32, secs: f32, path: Option<PathBuf>, nsfw: bool },
    Failed { err: String, busy: bool },
}

struct AsstMsg {
    prompt: String,
    model: usize,
    size_idx: usize,
    state: AsstState,
    /// PC job id of this image (follow-ups send it back as "base" so the PC edits this image)
    job_id: Option<String>,
}

enum Item {
    User(String),
    Asst(AsstMsg),
}

struct Chat {
    title: String,
    items: Vec<Item>,
}

struct Toast {
    text: String,
    born: Instant,
}

#[derive(Clone)]
struct UpdInfo {
    version: String,
    apk_url: Option<String>,
    page_url: String,
}

#[derive(Clone)]
struct UpdDownload {
    version: String,
    active: bool,
    done: u64,
    total: u64,
    path: Option<String>,
    err: Option<String>,
}

enum Ev {
    Status { ip: Option<String>, online: bool, busy: bool, comfy_up: bool, latency_ms: Option<u32>, models: Vec<String> },
    Traffic { tx: u64, rx: u64 },
    JobAccepted { chat: usize, item: usize, job_id: String },
    JobProgress { chat: usize, item: usize, stage: String, prog: f32, eta: Option<f32>, step: (u32, u32) },
    JobDone { chat: usize, item: usize, rgba: Vec<u8>, w: usize, h: usize, secs: f32, path: Option<PathBuf> },
    JobFailed { chat: usize, item: usize, err: String, busy: bool },
    LibSaved { path: PathBuf, item: LibItem },
    Library(Vec<LibItem>),
    ColItems { slug: String, items: Vec<ColItemM> },
    Update(Result<Option<UpdInfo>, String>),
    UpdateProgress { version: String, done: u64, total: u64 },
    UpdateDownloaded { version: String, path: String },
    UpdateDownloadFailed { version: String, err: String },
    Suggestions(Vec<String>),
}

#[derive(Clone)]
struct Conn {
    ip: String,
    port: u16,
    online: bool,
    busy: bool,
    comfy_up: bool,
    latency_ms: Option<u32>,
    tx_bytes: u64,
    rx_bytes: u64,
    last_ok: Option<Instant>,
}

impl Default for Conn {
    fn default() -> Self {
        Self { ip: String::new(), port: DEFAULT_PORT, online: false, busy: false, comfy_up: true, latency_ms: None, tx_bytes: 0, rx_bytes: 0, last_ok: None }
    }
}

// ------------------------------------------------------------------ network (LAN only)
#[derive(Default)]
struct NetCmd {
    connect: Option<String>,
    forget: bool,
    rediscover: bool,
}
static NET_CMD: OnceLock<Mutex<NetCmd>> = OnceLock::new();
fn net_cmd() -> &'static Mutex<NetCmd> {
    NET_CMD.get_or_init(|| Mutex::new(NetCmd::default()))
}

fn ping(agent: &ureq::Agent, ip: &str, port: u16) -> Result<(bool, bool, u32, Vec<String>), ()> {
    let url = format!("http://{ip}:{port}/api/ping?code={PASSCODE}");
    let t0 = Instant::now();
    match agent.get(&url).call() {
        Ok(r) => match r.into_json::<serde_json::Value>() {
            Ok(v) => {
                // the PC reports which of its models are actually downloaded (Runtimes & Models)
                let models: Vec<String> = v
                    .get("models")
                    .and_then(|x| x.as_array())
                    .map(|a| a.iter().filter_map(|x| x.as_str().map(|s| s.to_string())).collect())
                    .unwrap_or_default();
                Ok((
                    v.get("busy").and_then(|x| x.as_bool()).unwrap_or(false),
                    v.get("comfy_up").and_then(|x| x.as_bool()).unwrap_or(true),
                    t0.elapsed().as_millis() as u32,
                    models,
                ))
            }
            Err(_) => Err(()),
        },
        Err(_) => Err(()),
    }
}

fn discover_ip(timeout: Duration) -> Option<(String, u16)> {
    let sock = UdpSocket::bind("0.0.0.0:0").ok()?;
    let _ = sock.set_broadcast(true);
    let _ = sock.set_read_timeout(Some(Duration::from_millis(140)));
    let msg = b"OPENSTUDIO_DISCOVER";
    // global broadcast + emulator loopback + subnet-directed broadcast of the saved PC:
    // many Wi-Fi routers drop 255.255.255.255 but deliver x.y.z.255 inside the LAN, and
    // UDP unicast to the last known PC still works on networks with broadcast filtering.
    let mut targets: Vec<String> = vec!["255.255.255.255".into(), "10.0.2.2".into(), "127.0.0.1".into()];
    let saved = load_saved();
    if let Some((saved_ip, _)) = &saved {
        let parts: Vec<&str> = saved_ip.split('.').collect();
        if parts.len() == 4 {
            targets.push(format!("{}.{}.{}.255", parts[0], parts[1], parts[2]));
        }
    }
    let deadline = Instant::now() + timeout;
    let mut buf = [0u8; 512];
    let mut last_send = Instant::now() - Duration::from_secs(2);
    while Instant::now() < deadline {
        if last_send.elapsed() >= Duration::from_millis(280) {
            last_send = Instant::now();
            for t in &targets {
                let _ = sock.send_to(msg, format!("{t}:{DISCOVERY_PORT}"));
            }
            if let Some((saved_ip, _)) = &saved {
                if !saved_ip.is_empty() {
                    let _ = sock.send_to(msg, format!("{saved_ip}:{DISCOVERY_PORT}"));
                }
            }
        }
        match sock.recv_from(&mut buf) {
            Ok((n, addr)) => {
                if let Ok(v) = serde_json::from_slice::<serde_json::Value>(&buf[..n]) {
                    if v.get("service").and_then(|x| x.as_str()) == Some("openstudio") {
                        let port = v.get("port").and_then(|x| x.as_u64()).unwrap_or(DEFAULT_PORT as u64) as u16;
                        return Some((addr.ip().to_string(), port));
                    }
                }
            }
            Err(_) => {}
        }
    }
    None
}

/// Sleep up to `total_ms`, returning within ~50 ms when the UI queued a command (connect /
/// forget / rediscover) so buttons act at once instead of after a full poll second.
fn net_sleep(total_ms: u64) {
    let mut left = total_ms;
    while left > 0 {
        let step = left.min(50);
        thread::sleep(Duration::from_millis(step));
        left -= step;
        let pending = net_cmd().lock().map(|c| c.connect.is_some() || c.forget || c.rediscover).unwrap_or(false);
        if pending {
            break;
        }
    }
}

fn net_manager(tx: Sender<Ev>, ctx: egui::Context) {
    // supervisor: a panic in the network loop restarts it instead of leaving the app offline forever
    loop {
        let t = tx.clone();
        let c = ctx.clone();
        let res = std::panic::catch_unwind(std::panic::AssertUnwindSafe(move || net_manager_inner(t, c)));
        if res.is_err() {
            alog("net_manager panicked — restarting");
            panic_sleep();
            continue;
        }
        break;
    }
}
fn panic_sleep() {
    thread::sleep(Duration::from_millis(800));
}
fn net_manager_inner(tx: Sender<Ev>, ctx: egui::Context) {
    let agent = ureq::AgentBuilder::new().timeout(Duration::from_millis(900)).build();
    let (mut ip, mut port): (Option<String>, u16) = match load_saved() {
        Some((h, p)) => (Some(h), p),
        None => (None, DEFAULT_PORT),
    };
    let mut fails = 0u32;
    let mut last: Option<(bool, bool, bool)> = None;
    // remembers the last PC that answered: a Wi-Fi hiccup or DHCP renewal then recovers instantly
    let mut last_ep: Option<(String, u16)> = ip.clone().map(|h| (h, port));
    loop {
        // commands from the settings sheet (manual IP / forget / rediscover)
        {
            if let Ok(mut cmd) = net_cmd().lock() {
                if cmd.forget {
                    cmd.forget = false;
                    let _ = std::fs::remove_file(data_dir().join("pc.txt"));
                    ip = None;
                    fails = 0;
                    last = None;
                    last_ep = None;
                }
                if cmd.rediscover {
                    cmd.rediscover = false;
                    ip = None;
                    fails = 0;
                    last = None;
                }
                if let Some(addr) = cmd.connect.take() {
                    let (h, p) = parse_addr(&addr);
                    if !h.is_empty() {
                        save_saved(&h, p);
                        ip = Some(h.clone());
                        port = p;
                        fails = 0;
                        last = None;
                        last_ep = Some((h, p));
                    }
                }
            }
        }
        let mut found = false;
        if let Some(cur) = ip.clone() {
            if let Ok((busy, comfy, lat, pmodels)) = ping(&agent, &cur, port) {
                fails = 0;
                found = true;
                last_ep = Some((cur.clone(), port));
                // the address that answered is the source of truth for next launch
                if load_saved().map(|(h, p)| h != cur || p != port).unwrap_or(true) {
                    save_saved(&cur, port);
                }
                let sig = (true, busy, comfy);
                if last != Some(sig) {
                    last = Some(sig);
                    let _ = tx.send(Ev::Status { ip: Some(cur.clone()), online: true, busy, comfy_up: comfy, latency_ms: Some(lat), models: pmodels });
                    // event-driven UI: wake the renderer so the state change shows immediately
                    ctx.request_repaint();
                } else {
                    // keep latency fresh without spamming full status events; only wake the
                    // renderer when a screen that actually shows the ping value is visible
                    let _ = tx.send(Ev::Status { ip: None, online: true, busy, comfy_up: comfy, latency_ms: Some(lat), models: pmodels });
                    if SHOW_NET_DETAIL.load(Ordering::Relaxed) {
                        ctx.request_repaint();
                    }
                }
            } else {
                fails += 1;
                // tolerate a few missed pings (router hiccup / Android doze) before reporting offline
                if fails >= 3 {
                    ip = None;
                    fails = 0;
                    let _ = tx.send(Ev::Status { ip: Some(cur.clone()), online: false, busy: false, comfy_up: true, latency_ms: None, models: Vec::new() });
                    ctx.request_repaint();
                }
                net_sleep(150);
            }
        }
        if !found && ip.is_none() {
            // 1) previous endpoint first: a transient drop should never lose the PC
            if let Some((tip, tport)) = last_ep.clone() {
                if let Ok((busy, comfy, lat, pm_tip)) = ping(&agent, &tip, tport) {
                    ip = Some(tip.clone());
                    port = tport;
                    fails = 0;
                    found = true;
                    last = Some((true, busy, comfy));
                    save_saved(&tip, tport);
                    let _ = tx.send(Ev::Status { ip: Some(tip), online: true, busy, comfy_up: comfy, latency_ms: Some(lat), models: pm_tip });
                    ctx.request_repaint();
                }
            }
            // 2) then UDP discovery (broadcast + subnet broadcast + unicast to the saved IP), two rounds
            let mut rounds = 0;
            while !found && ip.is_none() && rounds < 2 {
                rounds += 1;
                if let Some((rip, rp)) = discover_ip(Duration::from_millis(if rounds == 1 { 760 } else { 520 })) {
                    if let Ok((busy, comfy, lat, pm_disc)) = ping(&agent, &rip, rp) {
                        save_saved(&rip, rp);
                        last_ep = Some((rip.clone(), rp));
                        ip = Some(rip.clone());
                        port = rp;
                        fails = 0;
                        found = true;
                        last = Some((true, busy, comfy));
                        let _ = tx.send(Ev::Status { ip: Some(rip), online: true, busy, comfy_up: comfy, latency_ms: Some(lat), models: pm_disc });
                        ctx.request_repaint();
                    }
                }
            }
            if ip.is_none() && last != Some((false, false, true)) {
                last = Some((false, false, true));
                let _ = tx.send(Ev::Status { ip: None, online: false, busy: false, comfy_up: true, latency_ms: None, models: Vec::new() });
                ctx.request_repaint();
            }
        }
        net_sleep(if ip.is_some() { 1000 } else { 100 });
    }
}

fn spawn_generate(tx: Sender<Ev>, ctx: egui::Context, chat: usize, item: usize, ip: String, port: u16, prompt: String, model_key: String, size_label: String, base_id: Option<String>) {
    thread::spawn(move || {
        let tx2 = tx.clone();
        let ctx2 = ctx.clone();
        // a panic anywhere in the job thread must never leave the UI stuck on "Creating image…"
        let outcome = std::panic::catch_unwind(std::panic::AssertUnwindSafe(move || {
        let base = format!("http://{ip}:{port}");
        let agent = ureq::AgentBuilder::new().timeout(Duration::from_secs(25)).build();
        let _ = tx.send(Ev::Traffic { tx: prompt.len() as u64 + 220, rx: 0 });
        let mut req = json!({"code": PASSCODE, "prompt": prompt, "model": model_key, "size": size_label});
        if let Some(b) = &base_id {
            req["base"] = json!(b);
        }
        let resp = agent.post(&format!("{base}/api/generate")).send_json(req);
        let job_id = match resp {
            Ok(r) => {
                let _ = tx.send(Ev::Traffic { tx: 0, rx: 180 });
                r.into_json::<serde_json::Value>().ok().and_then(|v| v.get("job").and_then(|x| x.as_str()).map(|s| s.to_string())).unwrap_or_default()
            }
            Err(ureq::Error::Status(409, _)) => {
                let _ = tx.send(Ev::JobFailed { chat, item, err: msg("The PC is busy generating another image right now.", "الحاسوب مشغول بإنشاء صورة أخرى الآن."), busy: true });
                ctx.request_repaint();
                return;
            }
            Err(ureq::Error::Status(401, _)) => {
                let _ = tx.send(Ev::JobFailed { chat, item, err: msg("The PC rejected the connection.", "رفض الحاسوب الاتصال."), busy: false });
                ctx.request_repaint();
                return;
            }
            Err(ureq::Error::Status(503, resp)) => {
                let detail = resp.into_json::<serde_json::Value>().ok().and_then(|v| v.get("error").and_then(|x| x.as_str()).map(|s| s.to_string()));
                let text: String = match detail.as_deref() {
                    Some(d) if d.contains("stopped") => msg("The PC servers are stopped. Reopen OpenStudio on the PC to generate again.", "خوادم الحاسوب متوقفة. أعد فتح OpenStudio على الحاسوب لتوليد الصور مجددًا.").to_string(),
                    Some(d) if d.to_ascii_lowercase().contains("sana") => format!("SANA-Sprint: {d}"),
                    _ => msg("The PC is still loading its models. Try again in a moment.", "ما زال الحاسوب يحمّل النماذج. حاول مرة أخرى بعد قليل.").to_string(),
                };
                let _ = tx.send(Ev::JobFailed { chat, item, err: text, busy: false });
                ctx.request_repaint();
                return;
            }
            Err(ureq::Error::Status(400, _)) => {
                let _ = tx.send(Ev::JobFailed { chat, item, err: msg("The prompt was rejected by the PC.", "رفض الحاسوب النص."), busy: false });
                ctx.request_repaint();
                return;
            }
            Err(_) => {
                let _ = tx.send(Ev::JobFailed { chat, item, err: msg("Could not reach the PC. Make sure OpenStudio is open on the PC and both devices are on the same Wi-Fi.", "تعذّر الوصول إلى الحاسوب. تأكد أن OpenStudio مفتوح على الحاسوب وأن الجهازين على نفس شبكة الواي فاي."), busy: false });
                ctx.request_repaint();
                return;
            }
        };
        if job_id.is_empty() {
            let _ = tx.send(Ev::JobFailed { chat, item, err: msg("The PC did not return a job id.", "لم يُرجع الحاسوب معرّف المهمة."), busy: false });
            ctx.request_repaint();
            return;
        }
        let _ = tx.send(Ev::JobAccepted { chat, item, job_id: job_id.clone() });
        ctx.request_repaint();
        // foreground keep-alive service: stops Android from freezing the app while the image generates
        struct JobKeepAlive;
        impl Drop for JobKeepAlive {
            fn drop(&mut self) {
                abridge::stop_keep_alive();
            }
        }
        abridge::start_keep_alive();
        let _ka = JobKeepAlive;
        let poll = ureq::AgentBuilder::new().timeout(Duration::from_secs(4)).build();
        let dl = ureq::AgentBuilder::new().timeout(Duration::from_secs(25)).build();
        let started = Instant::now();
        let mut fails = 0u32;
        // adaptive poll: snappy at the start (120 ms), easing off on long jobs (max 320 ms)
        let mut poll_ms = 120u64;
        loop {
            thread::sleep(Duration::from_millis(poll_ms));
            poll_ms = (poll_ms + 40).min(320);
            if started.elapsed().as_secs() > 1200 {
                let _ = tx.send(Ev::JobFailed { chat, item, err: msg("The PC took too long to answer (20 minutes). Job cancelled.", "استغرق الحاسوب وقتًا طويلًا (20 دقيقة). تم إلغاء المهمة."), busy: false });
                ctx.request_repaint();
                return;
            }
            let r = match poll.get(&format!("{base}/api/job?id={job_id}&code={PASSCODE}")).call() {
                Ok(r) => r,
                Err(ureq::Error::Status(404, _)) => {
                    let _ = tx.send(Ev::JobFailed { chat, item, err: msg("The PC restarted or lost this job. Please try again.", "أُعيد تشغيل الحاسوب أو فُقدت المهمة. حاول مرة أخرى."), busy: false });
                    notify_if_background("Image generation failed", "تعذّر إنشاء الصورة");
                    ctx.request_repaint();
                    return;
                }
                Err(_) => {
                    fails += 1;
                    // ~30 s of patience so short Wi-Fi blips never cancel a running job
                    if fails > 45 {
                        let _ = tx.send(Ev::JobFailed { chat, item, err: msg("Lost the connection to the PC. Make sure OpenStudio is still open on the same Wi-Fi.", "انقطع الاتصال بالحاسوب. تأكد أن OpenStudio ما زال مفتوحًا على نفس شبكة الواي فاي."), busy: false });
                        notify_if_background("Lost the connection to the PC", "انقطع الاتصال بالحاسوب");
                        ctx.request_repaint();
                        return;
                    }
                    continue;
                }
            };
            let Ok(j) = r.into_json::<serde_json::Value>() else {
                fails += 1;
                if fails > 30 {
                    let _ = tx.send(Ev::JobFailed { chat, item, err: msg("Lost the connection to the PC.", "انقطع الاتصال بالحاسوب."), busy: false });
                    ctx.request_repaint();
                    return;
                }
                continue;
            };
            fails = 0;
            let _ = tx.send(Ev::Traffic { tx: 140, rx: 160 });
            if j.get("done").and_then(|x| x.as_bool()).unwrap_or(false) {
                if let Some(err) = j.get("error").and_then(|x| x.as_str()) {
                    let _ = tx.send(Ev::JobFailed { chat, item, err: err.to_string(), busy: false });
                    ctx.request_repaint();
                    return;
                }
                let secs = j.get("secs").and_then(|x| x.as_f64()).unwrap_or(0.0) as f32;
                let mut bytes = Vec::new();
                let mut got = false;
                for attempt in 0..5u32 {
                    if attempt > 0 {
                        thread::sleep(Duration::from_millis(450));
                    }
                    if let Ok(resp) = dl.get(&format!("{base}/api/image?id={job_id}&code={PASSCODE}")).call() {
                        bytes.clear();
                        if resp.into_reader().read_to_end(&mut bytes).is_ok() && !bytes.is_empty() {
                            got = true;
                            break;
                        }
                    }
                }
                if got {
                    // decode PNG off the UI thread so the interface never freezes
                    match image::load_from_memory(&bytes) {
                        Ok(img) => {
                            let rgba = img.to_rgba8();
                            let (w, h) = (rgba.width() as usize, rgba.height() as usize);
                            let raw = rgba.into_raw();
                            // durable local save happens here in the worker thread, so a generation that
                            // finishes while the app is in the background is never lost
                            let model_name = model_display(&model_key).to_string();
                            let saved = save_library_png(&prompt, &model_name, &size_label, secs, &bytes, &raw, w, h);
                            let saved_path = saved.as_ref().map(|(p, _)| p.clone());
                            if let Some((sp, sitem)) = saved {
                                let _ = tx.send(Ev::LibSaved { path: sp, item: sitem });
                            }
                            let _ = tx.send(Ev::JobDone { chat, item, rgba: raw, w, h, secs, path: saved_path });
                            notify_if_background("Your image is ready ✨ Tap to view", "صورتك جاهزة ✨ اضغط للعرض");
                        }
                        Err(_) => {
                            let _ = tx.send(Ev::JobFailed { chat, item, err: msg("The downloaded image could not be decoded.", "تعذّر فك ترميز الصورة التي تم تنزيلها."), busy: false });
                            notify_if_background("Image generation failed", "تعذّر إنشاء الصورة");
                        }
                    }
                    ctx.request_repaint();
                    return;
                }
                let _ = tx.send(Ev::JobFailed { chat, item, err: msg("The image finished on the PC but could not be downloaded.", "اكتملت الصورة على الحاسوب لكن تعذّر تنزيلها."), busy: false });
                notify_if_background("Image generation failed", "تعذّر إنشاء الصورة");
                ctx.request_repaint();
                return;
            }
            let stage = j.get("stage").and_then(|x| x.as_str()).unwrap_or("starting").to_string();
            let prog = j.get("prog").and_then(|x| x.as_f64()).unwrap_or(0.0) as f32;
            let eta = j.get("eta").and_then(|x| x.as_f64()).map(|x| x as f32);
            let step = (
                j.pointer("/step/0").and_then(|x| x.as_u64()).unwrap_or(0) as u32,
                j.pointer("/step/1").and_then(|x| x.as_u64()).unwrap_or(0) as u32,
            );
            let _ = tx.send(Ev::JobProgress { chat, item, stage, prog, eta, step });
            ctx.request_repaint();
        }
        }));
        if outcome.is_err() {
            alog("spawn_generate panicked — reporting JobFailed");
            let _ = tx2.send(Ev::JobFailed { chat, item, err: msg("Unexpected error while generating — please try again.", "خطأ غير متوقع أثناء التوليد — حاول مرة أخرى."), busy: false });
            ctx2.request_repaint();
        }
    });
}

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

/// Check the latest GitHub release of OpenStudio. Uses the GitHub API first and falls back to the
/// public releases page redirect when the API is rate-limited, so the in-app updater always knows
/// whether a newer version exists (and where to download the APK from).
fn spawn_update_check(tx: Sender<Ev>, ctx: egui::Context) {
    thread::spawn(move || {
        let mut res: Result<Option<UpdInfo>, String> = Ok(None);
        let mut version: Option<String> = None;
        let mut apk_url: Option<String> = None;
        let mut page_url = String::new();
        let api_agent = ureq::AgentBuilder::new().timeout(Duration::from_secs(10)).build();
        if let Ok(r) = api_agent
            .get(&format!("https://api.github.com/repos/{GITHUB_REPO}/releases/latest"))
            .set("User-Agent", "OpenStudio-Android")
            .set("Accept", "application/vnd.github+json")
            .call()
        {
            if let Ok(v) = r.into_json::<serde_json::Value>() {
                let tag = v.get("tag_name").and_then(|x| x.as_str()).unwrap_or("").to_string();
                if !tag.is_empty() {
                    version = Some(tag.trim_start_matches(['v', 'V']).to_string());
                    page_url = v.get("html_url").and_then(|x| x.as_str()).unwrap_or("").to_string();
                    if let Some(arr) = v.get("assets").and_then(|x| x.as_array()) {
                        for it in arr {
                            let name = it.get("name").and_then(|x| x.as_str()).unwrap_or("").to_ascii_lowercase();
                            if name.ends_with(".apk") {
                                apk_url = it.get("browser_download_url").and_then(|x| x.as_str()).map(|s| s.to_string());
                                break;
                            }
                        }
                    }
                }
            }
        }
        // fallback: https://github.com/<repo>/releases/latest redirects to /releases/tag/vX.Y.Z
        if version.is_none() {
            let nav = ureq::AgentBuilder::new().timeout(Duration::from_secs(12)).redirects(0).build();
            let url = format!("https://github.com/{GITHUB_REPO}/releases/latest");
            let loc: Option<String> = match nav.get(&url).set("User-Agent", "OpenStudio-Android").call() {
                Ok(r) => r.header("location").map(|s| s.to_string()),
                Err(ureq::Error::Status(code, r)) if (300..400).contains(&code) => r.header("location").map(|s| s.to_string()),
                _ => None,
            };
            if let Some(l) = loc {
                if let Some(tag) = l.rsplit('/').next() {
                    let tag = tag.split(['?', '#']).next().unwrap_or(tag).to_string();
                    let ver = tag.trim_start_matches(['v', 'V']).to_string();
                    if !ver.is_empty() && ver.chars().next().map(|c| c.is_ascii_digit()).unwrap_or(false) {
                        version = Some(ver.clone());
                        page_url = format!("https://github.com/{GITHUB_REPO}/releases/tag/{tag}");
                        apk_url = Some(format!("https://github.com/{GITHUB_REPO}/releases/download/{tag}/OpenStudio-{ver}-universal.apk"));
                    }
                }
            }
        }
        match version {
            Some(version) => {
                if is_newer(&version, APP_VERSION) {
                    res = Ok(Some(UpdInfo { version, apk_url, page_url }));
                }
            }
            None => res = Err("could not reach GitHub releases".to_string()),
        }
        let _ = tx.send(Ev::Update(res));
        ctx.request_repaint();
    });
}

/// Download the release APK into <app files>/updates and report progress through Ev events.
fn spawn_update_download(tx: Sender<Ev>, ctx: egui::Context, url: String, version: String) {
    thread::spawn(move || {
        use std::io::Write as _;
        let res: Result<String, String> = (|| {
            let dir = data_dir().join("updates");
            std::fs::create_dir_all(&dir).map_err(|e| format!("updates folder: {e}"))?;
            let dest = dir.join(format!("OpenStudio-{version}.apk"));
            let part = dir.join(format!("OpenStudio-{version}.apk.part"));
            let agent = ureq::AgentBuilder::new().timeout_connect(Duration::from_secs(20)).timeout_read(Duration::from_secs(120)).build();
            let resp = agent.get(&url).set("User-Agent", "OpenStudio-Android").call().map_err(|e| format!("download failed: {e}"))?;
            let total = resp.header("Content-Length").and_then(|h| h.parse::<u64>().ok()).unwrap_or(0);
            let mut rd = resp.into_reader();
            let mut f = std::fs::File::create(&part).map_err(|e| format!("cannot write update: {e}"))?;
            let mut buf = [0u8; 32768];
            let mut done = 0u64;
            let mut last = Instant::now() - Duration::from_secs(1);
            loop {
                let n = rd.read(&mut buf).map_err(|e| format!("download interrupted: {e}"))?;
                if n == 0 {
                    break;
                }
                f.write_all(&buf[..n]).map_err(|e| format!("disk write failed: {e}"))?;
                done += n as u64;
                if last.elapsed().as_millis() > 80 {
                    last = Instant::now();
                    let _ = tx.send(Ev::UpdateProgress { version: version.clone(), done, total });
                    ctx.request_repaint();
                }
            }
            drop(f);
            if done < 100_000 {
                return Err("the download was empty".into());
            }
            std::fs::rename(&part, &dest).map_err(|e| format!("finalise update: {e}"))?;
            Ok(dest.to_string_lossy().to_string())
        })();
        match res {
            Ok(path) => {
                let _ = tx.send(Ev::UpdateDownloaded { version, path });
            }
            Err(err) => {
                let _ = tx.send(Ev::UpdateDownloadFailed { version, err });
            }
        }
        ctx.request_repaint();
    });
}

fn spawn_stop(ctx: egui::Context, ip: String, port: u16, job_id: String) {
    thread::spawn(move || {
        let _ = ureq::AgentBuilder::new().timeout(Duration::from_secs(4)).build().post(&format!("http://{ip}:{port}/api/stop")).send_json(json!({"code": PASSCODE, "id": job_id}));
        ctx.request_repaint();
    });
}

// ------------------------------------------------------------------ app state
pub struct MobileApp {
    locked: bool,
    code: String,
    shake_until: Option<Instant>,
    clear_at: Option<Instant>,

    tx: Sender<Ev>,
    rx: Receiver<Ev>,
    conn: Conn,

    chats: Vec<Chat>,
    active: usize,
    sidebar_open: bool,
    sheet: SheetKind,
    viewer: Option<(usize, usize)>,
    viewer_t0: f64,
    library_open: bool,
    picker_mode: u8, // 0 = model options, 1 = aspect-ratio options
    lib_items: Vec<LibItem>,
    lib_tex: HashMap<(PathBuf, bool), egui::TextureHandle>,
    lib_tex_used: HashMap<(PathBuf, bool), u64>,
    lib_touch: u64,
    lib_ready: bool,
    lib_pending: HashMap<(PathBuf, bool), Instant>,
    lib_failed: std::collections::HashSet<(PathBuf, bool)>,
    lib_req_tx: Sender<LibReq>,
    lib_res_rx: Receiver<LibRes>,
    lib_viewer: Option<usize>,
    lib_viewer_t0: f64,
    lib_copied: Option<usize>,
    lib_delete_confirm: Option<usize>,
    // Colisiumos: imported NSFW character collections stored on the phone
    col_open: bool,
    col_char: usize,
    col_count: u32,
    col_items: Vec<ColItemM>,
    col_ready: bool,
    col_job: Arc<Mutex<ColJobM>>,
    col_cancel: Arc<AtomicBool>,
    col_viewer: Option<usize>,
    col_viewer_t0: f64,
    col_del_confirm: bool,
    nsfw_unlocked: bool,
    pin_open: bool,
    pin_code: String,
    pin_err: bool,
    suggestions: Vec<String>,
    toasts: Vec<Toast>,

    input: String,
    focus_composer: bool,
    model: usize,
    size_idx: usize,
    pending: Option<(usize, usize, String)>,
    logo_tex: Option<egui::TextureHandle>,
    avail: Vec<usize>,        // indexes into MODELS that the PC actually has installed
    models_known: bool,       // true once the PC reported its model list
    upd_checking: bool,
    upd_manual: bool,
    upd_checked: bool,
    upd_latest: Option<UpdInfo>,
    upd_err: Option<String>,
    upd_dl: Option<UpdDownload>,
    upd_install_note: Option<String>,
    sidebar_was_open: bool,
    sheet_drag: f32,
    sheet_drag_start: Option<(f32, f32)>,
    sheet_drag_id: SheetKind,
    kb_zero_since: Option<Instant>,
    kb_hide_at: Option<(Instant, u8)>,
    voice: u8, // 0 idle, 1 listening / starting, 2 finishing
    voice_partial: String,
    voice_t0: Instant,
    widget_sig: (bool, bool, bool, usize, usize, bool),
    chat_menu: Option<usize>, // index of the chat whose 3-dot menu is open
    chat_menu_confirm: bool,  // delete pressed once -> "tap again to delete"
    chat_menu_pos: Pos2,      // where the 3-dot menu is anchored (bottom of the dot button)
    rename_open: bool,
    rename_open_at: Instant,
    rename_idx: usize,
    rename_text: String,
    kb_target_rename: bool,

    settings: AppSettings,
    ip_input: String,
    ip_focus: bool,
    last_sheet: SheetKind,
    sheet_fresh: bool,
    // in-app keyboard (Android has no usable soft-keyboard text input in a native activity)
    kb_open: bool,
    kb_layout: u8, // 0 latin, 1 arabic, 2 symbols/digits
    kb_shift: bool,
    kb_target_ip: bool,
    ime_dp: f32,
    ime_gen: i32,
    ime_sel_start: usize, // UTF-16 selection offsets (from / pushed to the native EditText)
    ime_sel_end: usize,
    ime_sel_anchor: usize, // UTF-16 anchor while drag-selecting in Rust
    field_press: Option<(Instant, Pos2, usize)>, // press time, position, anchor (UTF-16)
    field_long_at: Option<Instant>,
    field_last_tap: Option<(Instant, Pos2)>,
    field_dragging: bool,
    field_moved_drag: bool, // true once the finger moved after a normal drag-select press
    field_menu: bool,
    field_menu_rect: Option<Rect>,
    kb_anim_until: Option<Instant>,
    last_immersive: Instant,
    egui_ctx: egui::Context,

    pressed: HashMap<String, Instant>,
}

impl MobileApp {
    pub fn new(cc: &eframe::CreationContext<'_>) -> Self {
        let ctx = cc.egui_ctx.clone();
        // log Rust panics to logcat instead of dying silently (release builds unwind, they do not abort)
        std::panic::set_hook(Box::new(|info| {
            alog(&format!("RUST PANIC: {info}"));
        }));
        let settings = load_settings_file();
        LIGHT.store(settings.light, Ordering::Relaxed);
        ARABIC.store(settings.arabic, Ordering::Relaxed);
        ANIMS.store(settings.animations, Ordering::Relaxed);
        setup_fonts(&ctx);
        setup_style(&ctx);
        abridge::set_waker(ctx.clone());
        let (tx, rx) = mpsc::channel::<Ev>();
        {
            let tx = tx.clone();
            let ctx2 = ctx.clone();
            thread::spawn(move || net_manager(tx, ctx2));
        }
        {
            let tx = tx.clone();
            let ctx2 = ctx.clone();
            thread::spawn(move || {
                thread::sleep(Duration::from_secs(3));
                spawn_update_check(tx, ctx2);
            });
        }
        let logo_tex = image::load_from_memory(include_bytes!("../assets/logo_160.png"))
            .ok()
            .map(|img| {
                let rgba = img.to_rgba8();
                let col = egui::ColorImage::from_rgba_unmultiplied([rgba.width() as usize, rgba.height() as usize], rgba.as_raw());
                ctx.load_texture("logo", col, egui::TextureOptions::LINEAR)
            });
        let ip_input = load_saved().map(|(h, _)| h).unwrap_or_default();
        let start_layout = if settings.arabic { 1 } else { 0 };
        let (lreq_tx, lreq_rx) = mpsc::channel::<LibReq>();
        let (lres_tx, lres_rx) = mpsc::channel::<LibRes>();
        // two decode workers: visible thumbnails fill in parallel without ever blocking the UI
        let lreq_rx = Arc::new(Mutex::new(lreq_rx));
        for _ in 0..2 {
            let rx = lreq_rx.clone();
            let ltx = lres_tx.clone();
            let lctx = ctx.clone();
            thread::spawn(move || lib_loader(rx, ltx, lctx));
        }
        // the library scan runs on a worker thread too, so the first frame paints immediately
        let scan_tx = tx.clone();
        let scan_ctx = ctx.clone();
        thread::spawn(move || {
            let items = scan_library();
            let _ = scan_tx.send(Ev::Library(items));
            scan_ctx.request_repaint();
        });
        // restore saved conversations (text + metadata; images are loaded lazily from the library)
        let (chats, active_chat) = load_chats_m();
        // make sure home-screen widgets exist and reflect the current library
        abridge::refresh_widgets();
        // history sync + smart suggestions read the prompt history and every library sidecar: keep
        // them off the UI thread so the first frame paints immediately
        {
            let tx = tx.clone();
            let ctx2 = ctx.clone();
            thread::spawn(move || {
                sync_prompt_history_m();
                let v = compute_suggestions_m();
                let _ = tx.send(Ev::Suggestions(v));
                ctx2.request_repaint();
            });
        }
        Self {
            locked: false,
            code: String::new(),
            shake_until: None,
            clear_at: None,
            tx,
            rx,
            conn: load_saved().map(|(h, p)| Conn { ip: h, port: p, ..Conn::default() }).unwrap_or_default(),
            chats,
            active: active_chat,
            sidebar_open: false,
            sheet: SheetKind::None,
            viewer: None,
            viewer_t0: -10.0,
            library_open: false,
            picker_mode: 0,
            lib_items: Vec::new(),
            lib_tex: HashMap::new(),
            lib_tex_used: HashMap::new(),
            lib_touch: 0,
            lib_ready: false,
            lib_pending: HashMap::new(),
            lib_failed: std::collections::HashSet::new(),
            lib_req_tx: lreq_tx,
            lib_res_rx: lres_rx,
            lib_viewer: None,
            lib_viewer_t0: -10.0,
            lib_copied: None,
            lib_delete_confirm: None,
            col_open: false,
            col_char: 0,
            col_count: 8,
            col_items: Vec::new(),
            col_ready: false,
            col_job: Arc::new(Mutex::new(ColJobM::default())),
            col_cancel: Arc::new(AtomicBool::new(false)),
            col_viewer: None,
            col_viewer_t0: -10.0,
            col_del_confirm: false,
            nsfw_unlocked: false,
            pin_open: false,
            pin_code: String::new(),
            pin_err: false,
            suggestions: Vec::new(),
            toasts: Vec::new(),
            input: String::new(),
            focus_composer: false,
            model: 0,
            size_idx: 0,
            pending: None,
            logo_tex,
            avail: Vec::new(),
            models_known: false,
            upd_checking: false,
            upd_manual: false,
            upd_checked: false,
            upd_latest: None,
            upd_err: None,
            upd_dl: None,
            upd_install_note: None,
            sidebar_was_open: false,
            sheet_drag: 0.0,
            sheet_drag_start: None,
            sheet_drag_id: SheetKind::None,
            kb_zero_since: None,
            kb_hide_at: None,
            voice: 0,
            voice_partial: String::new(),
            voice_t0: Instant::now(),
            widget_sig: (false, false, false, usize::MAX, usize::MAX, false),
            chat_menu: None,
            chat_menu_confirm: false,
            chat_menu_pos: Pos2::ZERO,
            rename_open: false,
            rename_open_at: Instant::now(),
            rename_idx: 0,
            rename_text: String::new(),
            kb_target_rename: false,
            settings,
            ip_input,
            ip_focus: false,
            last_sheet: SheetKind::None,
            sheet_fresh: false,
            kb_open: false,
            kb_layout: start_layout,
            kb_shift: false,
            kb_target_ip: false,
            ime_dp: 0.0,
            ime_gen: 0,
            ime_sel_start: 0,
            ime_sel_end: 0,
            ime_sel_anchor: 0,
            field_press: None,
            field_long_at: None,
            field_last_tap: None,
            field_dragging: false,
            field_moved_drag: false,
            field_menu: false,
            field_menu_rect: None,
            kb_anim_until: None,
            last_immersive: Instant::now() - Duration::from_secs(2),
            egui_ctx: ctx.clone(),
            pressed: HashMap::new(),
        }
    }

    fn poll_library(&mut self, ctx: &egui::Context) {
        while let Ok(res) = self.lib_res_rx.try_recv() {
            let key = (res.path.clone(), res.full);
            self.lib_pending.remove(&key);
            match res.img {
                Some((rgba, w, h)) => {
                    let col = egui::ColorImage::from_rgba_unmultiplied([w, h], &rgba);
                    let tex = ctx.load_texture(format!("lib-{}-{w}x{h}-{}", res.full, key.0.display()), col, egui::TextureOptions::LINEAR);
                    self.lib_tex.insert(key.clone(), tex);
                    self.lib_touch = self.lib_touch.wrapping_add(1);
                    self.lib_tex_used.insert(key.clone(), self.lib_touch);
                    // bound GPU memory on very large libraries: evict the least recently shown
                    if self.lib_tex.len() > 120 {
                        let mut ages: Vec<((PathBuf, bool), u64)> = self.lib_tex_used.iter().map(|(k, v)| (k.clone(), *v)).collect();
                        ages.sort_by_key(|(_, a)| *a);
                        let drop_n = self.lib_tex.len().saturating_sub(90);
                        for (k, _) in ages.into_iter().take(drop_n) {
                            if k != key {
                                self.lib_tex.remove(&k);
                                self.lib_tex_used.remove(&k);
                            }
                        }
                    }
                }
                None => {
                    self.lib_failed.insert(key);
                }
            }
        }
    }

    // ------------------------------------------------------------------ voice -> text (dictation)
    /// Toggle voice dictation: the first tap starts the device speech recognizer, the next stops it.
    fn start_voice(&mut self) {
        if self.voice != 0 {
            self.stop_voice_state();
            self.toast(msg("Voice input stopped", "تم إيقاف الإدخال الصوتي"));
            return;
        }
        if self.locked {
            return;
        }
        #[cfg(not(target_os = "android"))]
        {
            self.toast(msg("Voice dictation uses the device microphone on Android", "الإملاء الصوتي يستخدم ميكروفون الجهاز على أندرويد"));
        }
        #[cfg(target_os = "android")]
        {
            if self.pending.is_some() {
                self.toast(msg("Wait for the current image to finish", "انتظر انتهاء الصورة الحالية"));
                return;
            }
            self.voice_partial.clear();
            self.voice = 1;
            self.voice_t0 = Instant::now();
            let lang = if is_ar() { "ar-SA" } else { "en-US" };
            abridge::start_voice(lang);
        }
    }

    fn stop_voice_state(&mut self) {
        if self.voice != 0 || !self.voice_partial.is_empty() {
            self.voice = 0;
            self.voice_partial.clear();
            #[cfg(target_os = "android")]
            abridge::stop_voice();
        }
    }

    /// Append dictated text to the composer (the hidden EditText is synced by sync_ime).
    fn push_voice_text(&mut self, text: &str) {
        let t = text.trim();
        if t.is_empty() {
            return;
        }
        let cur = self.input.trim_end().to_string();
        let merged = if cur.is_empty() { t.to_string() } else { format!("{cur} {t}") };
        self.input = merged.chars().take(3000).collect();
        #[cfg(target_os = "android")]
        if self.kb_open && !self.kb_target_ip && !self.kb_target_rename {
            let cur = self.input.clone();
            let n = utf16_len(&cur);
            self.ime_push_text(&cur, n, n);
        }
        self.voice_partial.clear();
        // nudge a frame or two so the composer height / IME mirror catch up immediately
        self.kb_anim_until = Some(Instant::now() + Duration::from_millis(40));
    }

    /// Drain events pushed by Bridge.java's SpeechRecognizer listener (via the native callback).
    fn handle_voice_events(&mut self) {
        loop {
            let evs = abridge::voice_events();
            if evs.is_empty() {
                break;
            }
            for (kind, text) in evs {
                match kind {
                    0 => {
                        if self.voice == 0 {
                            self.voice = 1;
                        }
                        self.voice_t0 = Instant::now();
                        if !text.is_empty() {
                            self.voice_partial = text;
                        }
                    }
                    1 => {
                        self.voice = 1;
                        self.voice_t0 = Instant::now();
                        self.voice_partial = text;
                    }
                    2 => {
                        self.voice = 0;
                        self.voice_partial.clear();
                        self.push_voice_text(&text);
                    }
                    3 => {
                        if self.voice != 0 {
                            self.voice = 2;
                        }
                    }
                    4 => {
                        self.voice = 0;
                        self.voice_partial.clear();
                        let tip = match text.as_str() {
                            "stopped" => None,
                            "permission" => Some(msg("Allow microphone access, then tap the mic again to dictate", "اسمح بالوصول إلى الميكروفون ثم اضغط على الميكروفون مرة أخرى للإملاء")),
                            "unavailable" => Some(msg("Speech recognition isn't available on this device — use your keyboard's mic button instead", "التعرّف على الكلام غير متوفر على هذا الجهاز — استخدم زر الميكروفون في لوحة المفاتيح بدلًا منه")),
                            "nomatch" => Some(msg("Didn't catch that — tap the mic and try again", "لم ألتقط الكلام — اضغط على الميكروفون وحاول مرة أخرى")),
                            "network" => Some(msg("Speech recognition needs an internet connection", "التعرّف على الكلام يحتاج اتصالًا بالإنترنت")),
                            "busy" => Some(msg("Speech recognition is busy — try again in a moment", "التعرّف على الكلام مشغول — حاول بعد قليل")),
                            "language" => Some(msg("This language isn't supported by speech recognition on this device", "هذه اللغة غير مدعومة في التعرّف على الكلام على هذا الجهاز")),
                            "audio" => Some(msg("Microphone error — try again", "خطأ في الميكروفون — حاول مرة أخرى")),
                            _ => Some(msg("Voice input stopped", "تم إيقاف الإدخال الصوتي")),
                        };
                        if let Some(t) = tip {
                            self.toast(t);
                        }
                    }
                    _ => {}
                }
            }
        }
    }

    // ------------------------------------------------------------------ home-screen widget actions
    /// Apply an action delivered by the home-screen widgets (new chat / voice / library).
    fn handle_widget_action(&mut self, ctx: &egui::Context) {
        let act = abridge::take_action();
        if act.is_empty() {
            return;
        }
        let _ = ctx;
        match act.as_str() {
            "new" => {
                self.new_chat();
                self.sheet = SheetKind::None;
                self.sidebar_open = false;
                #[cfg(target_os = "android")]
                self.open_ime(false);
            }
            "voice" => {
                self.library_open = false;
                self.lib_viewer = None;
                self.col_open = false;
                self.col_viewer = None;
                self.sidebar_open = false;
                self.sheet = SheetKind::None;
                self.close_ime();
                if self.voice == 0 {
                    self.start_voice();
                }
            }
            "library" => {
                self.library_open = true;
                self.col_open = false;
                self.col_viewer = None;
                self.lib_viewer = None;
                self.lib_delete_confirm = None;
                self.lib_copied = None;
                self.sidebar_open = false;
                self.sheet = SheetKind::None;
                self.close_ime();
                self.refresh_library_async();
            }
            "back" => self.handle_back(ctx),
            _ => {
                self.sidebar_open = false;
                self.sheet = SheetKind::None;
            }
        }
    }

    /// Android hardware/gesture Back: close the top-most surface first; only send the app to the
    /// background when nothing is open (instead of finishing the activity).
    fn handle_back(&mut self, _ctx: &egui::Context) {
        if self.locked {
            return;
        }
        if self.rename_open {
            self.finish_rename(false);
        } else if self.chat_menu.is_some() {
            self.chat_menu = None;
            self.chat_menu_confirm = false;
        } else if self.voice != 0 {
            self.stop_voice_state();
        } else if self.viewer.is_some() {
            self.viewer = None;
        } else if self.lib_viewer.is_some() {
            self.lib_viewer = None;
            self.lib_delete_confirm = None;
        } else if self.col_viewer.is_some() {
            self.col_viewer = None;
            self.col_del_confirm = false;
        } else if self.col_open {
            self.col_open = false;
            self.col_del_confirm = false;
        } else if self.library_open {
            self.library_open = false;
            self.lib_delete_confirm = None;
        } else if self.sheet == SheetKind::About {
            self.sheet = SheetKind::Settings;
        } else if self.sheet != SheetKind::None {
            self.sheet = SheetKind::None;
            self.close_ime();
        } else if self.sidebar_open {
            self.sidebar_open = false;
            self.chat_menu = None;
            self.chat_menu_confirm = false;
        } else if self.field_menu {
            self.field_menu = false;
            self.field_menu_rect = None;
        } else if self.kb_open || self.kb_target_ip || self.kb_target_rename {
            self.close_ime();
        } else {
            abridge::minimize_app();
        }
    }

    /// Open the Settings sheet. If the last update check failed or has not run yet, retry it
    /// silently so the Update button can show "No update" / the new version without a restart.
    fn open_settings(&mut self, ctx: &egui::Context) {
        self.sheet = SheetKind::Settings;
        self.chat_menu = None;
        self.chat_menu_confirm = false;
        self.close_ime();
        if !self.upd_checking {
            self.upd_checking = true;
            self.upd_manual = false;
            spawn_update_check(self.tx.clone(), ctx.clone());
        }
    }

    /// Keep the home-screen Quick widget in sync with the connection + current model.
    fn push_widget_status(&mut self) {
        let sig = (
            self.conn.online,
            self.conn.comfy_up,
            self.conn.busy,
            self.model,
            if self.models_known { self.avail.len() + 1 } else { 0 },
            is_ar(),
        );
        if sig == self.widget_sig {
            return;
        }
        self.widget_sig = sig;
        let model = if self.models_known && self.avail.is_empty() {
            tr("No models on PC", "لا نماذج على الحاسوب").to_string()
        } else {
            MODELS[self.model].1.to_string()
        };
        let status = if !self.conn.online {
            tr("Searching for PC", "جارٍ البحث عن الحاسوب").to_string()
        } else if !self.conn.comfy_up {
            tr("PC online · loading", "الحاسوب متصل · يُحمّل").to_string()
        } else if self.conn.busy {
            tr("PC online · busy", "الحاسوب متصل · مشغول").to_string()
        } else {
            tr("PC connected", "الحاسوب متصل").to_string()
        };
        abridge::update_widget_status(&status, self.conn.online, &model);
    }

    /// Recompute the smart prompt suggestions on a worker thread (reads the prompt history and the
    /// library sidecars, so it must never block typing / sending / switching chats).
    fn refresh_suggestions_async(&self) {
        let tx = self.tx.clone();
        let ctx = self.egui_ctx.clone();
        thread::spawn(move || {
            let v = compute_suggestions_m();
            let _ = tx.send(Ev::Suggestions(v));
            ctx.request_repaint();
        });
    }

    /// Re-scan the on-device library on a worker thread (never on the UI thread).
    fn refresh_library_async(&self) {
        let tx = self.tx.clone();
        let ctx = self.egui_ctx.clone();
        thread::spawn(move || {
            let items = scan_library();
            let _ = tx.send(Ev::Library(items));
            ctx.request_repaint();
        });
    }

    /// Mark/unmark an image as NSFW everywhere (sidecar JSON + library list + chat cards)
    /// without re-scanning the library or discarding decoded thumbnails.
    fn set_image_nsfw(&mut self, path: &std::path::Path, on: bool) {
        set_lib_nsfw_m(path, on);
        for it in self.lib_items.iter_mut() {
            if it.path == path {
                it.nsfw = on;
            }
        }
        for ch in self.chats.iter_mut() {
            for it in ch.items.iter_mut() {
                if let Item::Asst(m) = it {
                    if let AsstState::Done { path: Some(p), nsfw, .. } = &mut m.state {
                        if p == path {
                            *nsfw = on;
                        }
                    }
                }
            }
        }
        self.save_chats();
    }

    fn save_settings(&self) {
        save_settings_file(&self.settings);
    }

    /// Keep only the models the PC reported as installed (from /api/ping "models").
    fn set_avail_models(&mut self, keys: &[String]) {
        let mut avail: Vec<usize> = Vec::new();
        for (i, m) in MODELS.iter().enumerate() {
            if keys.iter().any(|k| k == m.0) {
                avail.push(i);
            }
        }
        self.models_known = true;
        if avail != self.avail {
            self.avail = avail;
            if !self.avail.contains(&self.model) {
                if let Some(&first) = self.avail.first() {
                    self.model = first;
                }
            }
        }
    }

    fn set_theme(&mut self, ctx: &egui::Context, light: bool) {
        self.settings.light = light;
        LIGHT.store(light, Ordering::Relaxed);
        setup_style(ctx);
        self.save_settings();
    }
    fn set_language(&mut self, arabic: bool) {
        self.settings.arabic = arabic;
        ARABIC.store(arabic, Ordering::Relaxed);
        if !self.kb_open && !self.kb_target_ip {
            self.kb_layout = if arabic { 1 } else { 0 };
        }
        self.refresh_suggestions_async();
        self.save_settings();
    }
    fn set_animations(&mut self, on: bool) {
        self.settings.animations = on;
        ANIMS.store(on, Ordering::Relaxed);
        self.save_settings();
    }

    fn close_ime(&mut self) {
        if self.kb_open || self.kb_target_ip || self.kb_target_rename {
            self.kb_open = false;
            self.kb_target_ip = false;
            self.kb_target_rename = false;
            self.ime_dp = 0.0;
            self.field_menu = false;
            self.field_menu_rect = None;
            self.field_press = None;
            self.field_long_at = None;
            self.field_dragging = false;
            self.kb_zero_since = None;
            self.kb_hide_at = Some((Instant::now(), 0));
            abridge::hide_keyboard();
        }
    }

    /// Open the device keyboard for the "Rename chat" dialog field (caret at the end).
    fn open_ime_rename(&mut self) {
        self.open_ime_rename_at(None);
    }

    /// Push the field text (and its selection, UTF-16 units) to the native EditText with a new
    /// generation — the single place where Rust changes what the keyboard edits.
    fn ime_push_text(&mut self, text: &str, sel_start: usize, sel_end: usize) {
        self.ime_gen = self.ime_gen.wrapping_add(1);
        self.ime_sel_start = sel_start;
        self.ime_sel_end = sel_end;
        #[cfg(target_os = "android")]
        abridge::ime_set_text(text, sel_start as i32, sel_end as i32, self.ime_gen);
        #[cfg(not(target_os = "android"))]
        let _ = text;
    }

    /// Move the native selection / caret only (keeps IME composing + suggestions intact).
    fn ime_push_selection(&mut self, anchor: usize, focus: usize) {
        self.ime_gen = self.ime_gen.wrapping_add(1);
        self.ime_sel_start = anchor;
        self.ime_sel_end = focus;
        self.ime_sel_anchor = anchor;
        #[cfg(target_os = "android")]
        abridge::ime_set_selection(anchor as i32, focus as i32, self.ime_gen);
    }

    /// Drain the IME events pushed by the native EditText (typing, deleting, composing, paste,
    /// cut, selection) and handle the keyboard state. The EditText is the single source of truth
    /// while typing: events older than the last Rust-pushed generation are dropped, so deleting or
    /// typing can never be overwritten by a stale echo and programmatic edits (send / clear / chips
    /// / voice / cut / paste) always win.
    fn sync_ime(&mut self, ctx: &egui::Context) {
        let _ = ctx;
        #[cfg(target_os = "android")]
        {
            if self.locked && (self.kb_open || self.kb_target_ip || self.kb_target_rename) {
                self.close_ime();
            }
            if self.sheet != SheetKind::Settings && self.kb_target_ip {
                self.close_ime();
            }
            if !self.rename_open && self.kb_target_rename {
                self.close_ime();
            }
            let evs = abridge::take_ime_events();
            if !(self.kb_open || self.kb_target_ip || self.kb_target_rename) {
                if evs.is_empty() || self.locked {
                    // keyboard closed: no JNI round-trips at all on the 60 fps frames of a running job
                    self.ime_dp = 0.0;
                    // the IME occasionally ignores the first hide request: retry a few times
                    if let Some((t0, tries)) = self.kb_hide_at {
                        if t0.elapsed().as_millis() > 160 {
                            if tries < 5 && abridge::ime_height_dp() > 1.0 {
                                abridge::hide_keyboard();
                                self.kb_hide_at = Some((Instant::now(), tries + 1));
                            } else {
                                self.kb_hide_at = None;
                            }
                        }
                    }
                    return;
                }
                // the native field is still attached and the user is editing: adopt the edits into
                // the composer (or rename dialog) instead of dropping them
                self.kb_open = true;
                self.kb_target_rename = self.rename_open;
                self.kb_target_ip = false;
                self.kb_anim_until = Some(Instant::now() + Duration::from_millis(250));
                self.kb_zero_since = None;
            }
            if self.last_immersive.elapsed().as_millis() > 650 {
                self.last_immersive = Instant::now();
                abridge::ensure_immersive();
            }
            self.ime_dp = abridge::ime_height_dp();
            // an IME can close itself (its down-arrow or the system Back): mirror that into Rust once
            // the open animation finished so the next Back press minimizes instead of doing nothing
            let now_k = Instant::now();
            let open_anim_done = self.kb_anim_until.map(|t| now_k >= t).unwrap_or(true);
            if self.kb_open && open_anim_done && self.ime_dp <= 1.0 {
                let since = *self.kb_zero_since.get_or_insert(now_k);
                if since.elapsed().as_millis() > 420 {
                    self.kb_open = false;
                    self.kb_target_ip = false;
                    self.kb_target_rename = false;
                    self.field_menu = false;
                    self.field_menu_rect = None;
                    self.field_press = None;
                    self.field_long_at = None;
                    self.field_dragging = false;
                    self.kb_zero_since = None;
                    self.kb_hide_at = None;
                    return;
                }
            } else {
                self.kb_zero_since = None;
            }
            for ev in evs {
                if ev.gen < self.ime_gen {
                    continue; // stale event from before the last Rust-side edit
                }
                self.ime_sel_start = ev.sel_start;
                self.ime_sel_end = ev.sel_end;
                let Some(text) = ev.text else { continue };
                if self.kb_target_ip {
                    let clean: String = text.chars().filter(|ch| ch.is_ascii_digit() || *ch == '.' || *ch == ':').take(42).collect();
                    if clean != text {
                        self.ip_input = clean.clone();
                        let n = utf16_len(&clean);
                        self.ime_push_text(&clean, n, n);
                    } else {
                        self.ip_input = clean;
                    }
                } else if self.kb_target_rename {
                    let lim: String = text.chars().filter(|ch| *ch != '\n' && *ch != '\r').take(48).collect();
                    if lim != text {
                        self.rename_text = lim.clone();
                        let n = utf16_len(&lim);
                        self.ime_push_text(&lim, n, n);
                    } else {
                        self.rename_text = lim;
                        self.field_menu = self.field_menu && self.ime_sel_start != self.ime_sel_end;
                    }
                } else if !self.locked {
                    if text.contains('\n') || text.contains('\r') {
                        let cleaned: String = text.chars().filter(|ch| *ch != '\n' && *ch != '\r').take(3000).collect();
                        self.input = if cleaned.is_empty() { self.input.trim_end().to_string() } else { cleaned };
                        self.field_menu = false;
                        if self.input.trim().is_empty() {
                            self.input.clear();
                            self.ime_push_text("", 0, 0);
                        } else {
                            self.submit(ctx);
                        }
                    } else {
                        let lim: String = text.chars().take(3000).collect();
                        self.input = lim;
                        self.field_menu = self.field_menu && self.ime_sel_start != self.ime_sel_end;
                    }
                }
            }
        }
    }

    fn toast(&mut self, text: impl Into<String>) {
        let text = text.into();
        if text.trim().is_empty() {
            return;
        }
        // the same message already on screen: refresh it instead of stacking duplicates
        if let Some(last) = self.toasts.iter_mut().find(|t| t.text == text && t.born.elapsed().as_secs_f32() < 2.1) {
            last.born = Instant::now();
            return;
        }
        self.toasts.push(Toast { text, born: Instant::now() });
        if self.toasts.len() > 2 {
            let extra = self.toasts.len() - 2;
            self.toasts.drain(0..extra);
        }
    }

    fn press_key(&mut self, ch: char) {
        if self.code.len() >= 12 {
            return;
        }
        self.code.push(ch);
        if self.code.len() == 12 {
            if self.code == PASSCODE {
                self.locked = false;
                self.code.clear();
                self.focus_composer = true;
                self.toast(msg("Unlocked · OpenStudio", "تم الفتح · OpenStudio"));
            } else {
                self.shake_until = Some(Instant::now() + Duration::from_millis(450));
                self.clear_at = Some(Instant::now() + Duration::from_millis(450));
                self.toast(msg("Wrong passcode — try again", "رمز خاطئ — حاول مرة أخرى"));
            }
        }
    }

    fn backspace(&mut self) {
        self.code.pop();
    }

    fn save_chats(&self) {
        save_chats_m(&self.chats, self.active);
    }

    /// New chat without piling up empty "New chat" entries: reuse an existing empty chat when there is
    /// one, otherwise create a new one.
    fn new_chat(&mut self) {
        let cur_empty = !self.library_open
            && !self.col_open
            && self.viewer.is_none()
            && self.lib_viewer.is_none()
            && self.chats.get(self.active).map(|c| c.items.is_empty()).unwrap_or(false);
        if !cur_empty {
            if let Some(pos) = self.chats.iter().rposition(|c| c.items.is_empty()) {
                self.active = pos;
            } else {
                self.chats.push(Chat { title: "New chat".into(), items: Vec::new() });
                self.active = self.chats.len() - 1;
            }
        }
        self.library_open = false;
        self.lib_viewer = None;
        self.lib_delete_confirm = None;
        self.col_open = false;
        self.col_viewer = None;
        self.col_del_confirm = false;
        self.sidebar_open = false;
        self.sheet = SheetKind::None;
        self.viewer = None;
        self.focus_composer = false;
        self.chat_menu = None;
        self.chat_menu_confirm = false;
        self.refresh_suggestions_async();
        self.close_ime();
        self.save_chats();
    }

    /// Delete a conversation (stops its job first if it is the one currently generating).
    fn delete_chat(&mut self, idx: usize, ctx: &egui::Context) {
        if idx >= self.chats.len() {
            return;
        }
        if let Some((pc, _, _)) = self.pending {
            if pc == idx {
                self.stop(ctx);
            }
        }
        self.chats.remove(idx);
        if let Some((pc, _, _)) = self.pending.as_mut() {
            if *pc > idx {
                *pc -= 1;
            }
        }
        if self.chats.is_empty() {
            self.chats.push(Chat { title: "New chat".into(), items: Vec::new() });
            self.active = 0;
        } else if self.active > idx {
            self.active -= 1;
        } else if self.active >= self.chats.len() {
            self.active = self.chats.len() - 1;
        }
        if self.rename_open && self.rename_idx == idx {
            self.rename_open = false;
            self.close_ime();
        }
        self.viewer = None;
        self.save_chats();
        self.toast(msg("Chat deleted", "تم حذف المحادثة"));
    }

    /// Apply or cancel the "Rename chat" dialog.
    fn finish_rename(&mut self, commit: bool) {
        if !self.rename_open {
            return;
        }
        let idx = self.rename_idx;
        if commit {
            let name: String = self.rename_text.trim().chars().take(48).collect();
            let new_title = if name.is_empty() { "New chat".to_string() } else { name };
            if let Some(ch) = self.chats.get_mut(idx) {
                ch.title = new_title;
            }
            self.save_chats();
        }
        self.rename_open = false;
        self.rename_text.clear();
        self.close_ime();
    }

    fn lock(&mut self) {
        self.locked = true;
        self.stop_voice_state();
        self.chat_menu = None;
        self.chat_menu_confirm = false;
        self.rename_open = false;
        self.library_open = false;
        self.lib_viewer = None;
        self.lib_delete_confirm = None;
        self.code.clear();
        self.sidebar_open = false;
        self.sheet = SheetKind::None;
        self.viewer = None;
        self.close_ime();
    }

    fn connect_ip(&mut self, ctx: &egui::Context) {
        let addr = self.ip_input.trim().to_string();
        if addr.is_empty() {
            self.toast(msg("Enter the PC's IP address first", "أدخل عنوان IP الخاص بالحاسوب أولًا"));
        } else if addr.chars().all(|ch| ch.is_ascii_digit() || ch == '.' || ch == ':') {
            if let Ok(mut cmd) = net_cmd().lock() {
                cmd.connect = Some(addr.clone());
            }
            self.close_ime();
            self.toast(if is_ar() { format!("جارٍ الاتصال بـ {addr}…") } else { format!("Connecting to {addr}…") });
        } else {
            self.toast(msg("Invalid IP address", "عنوان IP غير صالح"));
        }
        let _ = ctx;
    }

    fn kb_press(&mut self, key: &str, ctx: &egui::Context) {
        let ip = self.kb_target_ip;
        match key {
            "back" => {
                if ip {
                    self.ip_input.pop();
                } else {
                    self.input.pop();
                }
            }
            "space" => {
                if !ip && self.input.len() < 3000 {
                    self.input.push(' ');
                }
            }
            "enter" => {
                if ip {
                    self.connect_ip(ctx);
                } else {
                    self.submit(ctx);
                }
            }
            "shift" => self.kb_shift = !self.kb_shift,
            "sym" => {
                self.kb_layout = if self.kb_layout == 2 { if is_ar() { 1 } else { 0 } } else { 2 };
                self.kb_shift = false;
            }
            "lang" => {
                self.kb_layout = match self.kb_layout {
                    0 => 1,
                    1 => 0,
                    2 => {
                        if is_ar() {
                            0
                        } else {
                            1
                        }
                    }
                    _ => 0,
                };
                self.kb_shift = false;
            }
            other => {
                if let Some(mut ch) = other.chars().next() {
                    if self.kb_layout == 0 {
                        if self.kb_shift {
                            ch = ch.to_ascii_uppercase();
                            self.kb_shift = false;
                        } else {
                            ch = ch.to_ascii_lowercase();
                        }
                    }
                    if ip {
                        if (ch.is_ascii_digit() || ch == '.' || ch == ':') && self.ip_input.len() < 42 {
                            self.ip_input.push(ch);
                        }
                    } else if self.input.len() < 3000 {
                        self.input.push(ch);
                    }
                }
            }
        }
        // keep the caret blinking
        ctx.request_repaint();
    }

    fn poll_events(&mut self, ctx: &egui::Context) {
        #[cfg(target_os = "android")]
        while let Some((code, msg)) = abridge::take_install_event() {
            self.upd_install_note = Some(match code {
                0 => "permission".to_string(),
                1 => "installer".to_string(),
                _ => format!("error: {msg}"),
            });
            ctx.request_repaint();
        }
        while let Ok(ev) = self.rx.try_recv() {
            match ev {
                Ev::Status { ip, online, busy, comfy_up, latency_ms, models } => {
                    if let Some(ip) = ip {
                        self.conn.ip = ip;
                    }
                    self.conn.online = online;
                    self.conn.busy = busy;
                    self.conn.comfy_up = comfy_up;
                    self.conn.latency_ms = latency_ms;
                    if online {
                        self.conn.last_ok = Some(Instant::now());
                        self.set_avail_models(&models);
                    }
                }
                Ev::Traffic { tx, rx } => {
                    self.conn.tx_bytes = self.conn.tx_bytes.saturating_add(tx);
                    self.conn.rx_bytes = self.conn.rx_bytes.saturating_add(rx);
                }
                Ev::JobAccepted { chat, item, job_id } => {
                    // only track the job if it still belongs to the current pending item (the user may
                    // have stopped it or deleted its chat before the PC answered)
                    if self.pending.as_ref().map(|(c, i, _)| *c == chat && *i == item).unwrap_or(false) {
                        if let Some(Item::Asst(m)) = self.chats.get_mut(chat).and_then(|c| c.items.get_mut(item)) {
                            m.job_id = Some(job_id.clone());
                        }
                        self.save_chats();
                        self.pending = Some((chat, item, job_id));
                    }
                }
                Ev::JobProgress { chat, item, stage, prog, eta, step } => {
                    // ignore late progress from a stopped / deleted job
                    if self.pending.as_ref().map(|(c, i, _)| *c == chat && *i == item).unwrap_or(false) {
                        if let Some(it) = self.chats.get_mut(chat).and_then(|c| c.items.get_mut(item)) {
                            if let Item::Asst(m) = it {
                                if let AsstState::Pending { stage: st, prog: pr, eta: et, step: sp, live, .. } = &mut m.state {
                                    *st = stage;
                                    *pr = prog;
                                    *et = eta;
                                    *sp = step;
                                    *live = true;
                                }
                            }
                        }
                    }
                }
                Ev::JobDone { chat, item, rgba, w, h, secs, path } => {
                    // ignore a result for a job the user already stopped, deleted or replaced
                    if !self.pending.as_ref().map(|(c, i, _)| *c == chat && *i == item).unwrap_or(false) {
                        continue;
                    }
                    self.pending = None;
                    let n = rgba.len() as u64;
                    self.conn.rx_bytes = self.conn.rx_bytes.saturating_add(n);
                    let col = egui::ColorImage::from_rgba_unmultiplied([w, h], &rgba);
                    let tex = ctx.load_texture(format!("img-{chat}-{item}-{n}-{secs:.1}"), col, egui::TextureOptions::LINEAR);
                    if let Some(it) = self.chats.get_mut(chat).and_then(|c| c.items.get_mut(item)) {
                        if let Item::Asst(m) = it {
                            m.state = AsstState::Done { tex: Some(tex), w: w as u32, h: h as u32, secs, path, nsfw: false };
                            self.save_chats();
                            let t = if is_ar() { format!("الصورة جاهزة · {:.1} ث على الحاسوب", secs) } else { format!("Image ready · {:.1}s on PC", secs) };
                            self.toast(t);
                        }
                    }
                }
                Ev::LibSaved { path, item } => {
                    if self.library_open && !self.lib_items.iter().any(|it| it.path == path) {
                        self.lib_items.insert(0, item);
                    }
                    // the Recent home-screen widget shows the newest library image
                    abridge::refresh_widgets();
                }
                Ev::Library(items) => {
                    // keep textures of pictures that still exist; drop everything else
                    self.lib_tex.retain(|(p, _), _| items.iter().any(|it| &it.path == p));
                    let kept: std::collections::HashSet<(PathBuf, bool)> = self.lib_tex.keys().cloned().collect();
                    self.lib_tex_used.retain(|k, _| kept.contains(k));
                    self.lib_items = items;
                    self.lib_ready = true;
                }
                Ev::ColItems { slug, items } => {
                    let cur_slug = COL_CHARS[self.col_char.min(COL_CHARS.len() - 1)].0;
                    if cur_slug == slug {
                        self.col_items = items;
                        self.col_ready = true;
                        if let Some(v) = self.col_viewer {
                            if v >= self.col_items.len() {
                                self.col_viewer = None;
                            }
                        }
                    }
                    ctx.request_repaint();
                }
                Ev::Update(res) => {
                    self.upd_checking = false;
                    self.upd_checked = true;
                    let _manual = self.upd_manual;
                    self.upd_manual = false;
                    match res {
                        Ok(Some(u)) => {
                            self.upd_err = None;
                            if self.upd_dl.as_ref().map(|d| d.version != u.version).unwrap_or(false) {
                                self.upd_dl = None;
                                self.upd_install_note = None;
                            }
                            self.upd_latest = Some(u);
                        }
                        Ok(None) => {
                            self.upd_err = None;
                            self.upd_latest = None;
                            self.upd_dl = None;
                            self.upd_install_note = None;
                        }
                        Err(e) => {
                            self.upd_err = Some(e);
                            self.upd_latest = None;
                        }
                    }
                }
                Ev::UpdateProgress { version, done, total } => {
                    let dl = self.upd_dl.get_or_insert_with(|| UpdDownload { version: version.clone(), active: true, done: 0, total: 0, path: None, err: None });
                    if dl.version == version {
                        dl.done = done;
                        if total > 0 {
                            dl.total = total;
                        }
                        dl.active = dl.path.is_none();
                        dl.err = None;
                    }
                }
                Ev::UpdateDownloaded { version, path } => {
                    self.upd_dl = Some(UpdDownload { version: version.clone(), active: false, done: 1, total: 1, path: Some(path.clone()), err: None });
                    self.upd_install_note = Some("installing".into());
                    abridge::install_apk(&path);
                }
                Ev::UpdateDownloadFailed { version, err } => {
                    self.upd_dl = Some(UpdDownload { version, active: false, done: 0, total: 0, path: None, err: Some(err) });
                    self.upd_install_note = None;
                }
                Ev::Suggestions(v) => {
                    self.suggestions = v;
                }
                Ev::JobFailed { chat, item, err, busy } => {
                    // ignore a late failure from a stopped / deleted job (its item is already final)
                    if !self.pending.as_ref().map(|(c, i, _)| *c == chat && *i == item).unwrap_or(false) {
                        continue;
                    }
                    self.pending = None;
                    if let Some(it) = self.chats.get_mut(chat).and_then(|c| c.items.get_mut(item)) {
                        if let Item::Asst(m) = it {
                            m.state = AsstState::Failed { err, busy };
                        }
                    }
                    self.save_chats();
                }
            }
        }
    }

    fn submit(&mut self, ctx: &egui::Context) {
        let prompt = self.input.trim().to_string();
        if prompt.is_empty() || self.locked || self.pending.is_some() {
            return;
        }
        if !self.conn.online {
            self.toast(msg("PC not connected yet — searching on your Wi-Fi…", "الحاسوب غير متصل بعد — جارٍ البحث على شبكة الواي فاي…"));
            return;
        }
        if self.models_known && self.avail.is_empty() {
            self.toast(msg("No models on the PC yet — open OpenStudio on the PC → Runtimes & Models to download one.", "لا توجد نماذج على الحاسوب بعد — افتح OpenStudio على الحاسوب ← البرامج والنماذج لتنزيل نموذج."));
            return;
        }
        if self.models_known && !self.avail.contains(&self.model) {
            if let Some(&first) = self.avail.first() {
                self.model = first;
            }
        }
        if self.voice != 0 {
            self.stop_voice_state();
        }
        self.input.clear();
        self.field_menu = false;
        self.ime_sel_start = 0;
        self.ime_sel_end = 0;
        #[cfg(target_os = "android")]
        if self.kb_open && !self.kb_target_ip && !self.kb_target_rename {
            self.ime_push_text("", 0, 0);
        }
        push_prompt_history_m(&prompt);
        self.refresh_suggestions_async();
        let chat = self.active;
        let model = self.model;
        let size_idx = self.size_idx;
        // follow-up context: the latest finished image of this chat becomes the edit base for the PC
        let base_id: Option<String> = self.chats.get(chat).and_then(|c| {
            c.items.iter().rev().find_map(|it| match it {
                Item::Asst(m) => match &m.state {
                    AsstState::Done { .. } => m.job_id.clone(),
                    _ => None,
                },
                _ => None,
            })
        });
        if let Some(c) = self.chats.get_mut(chat) {
            if c.title == "New chat" {
                c.title = truncate_chars(&prompt, 30);
            }
            c.items.push(Item::User(prompt.clone()));
            let item = c.items.len();
            c.items.push(Item::Asst(AsstMsg {
                prompt: prompt.clone(),
                model,
                size_idx,
                state: AsstState::Pending { started: Instant::now(), stage: "starting".into(), prog: 0.0, eta: None, step: (0, 0), live: false },
                job_id: None,
            }));
            self.pending = Some((chat, item, String::new()));
            spawn_generate(self.tx.clone(), ctx.clone(), chat, item, self.conn.ip.clone(), self.conn.port, prompt, MODELS[model].0.to_string(), SIZES[size_idx].0.to_string(), base_id);
            self.save_chats();
        }
    }

    fn retry(&mut self, ctx: &egui::Context, chat: usize, item: usize) {
        if self.pending.is_some() || !self.conn.online {
            self.toast(if !self.conn.online { msg("PC not connected yet", "الحاسوب غير متصل بعد") } else { msg("Still generating another image…", "لا يزال هناك توليد جارٍ…") });
            return;
        }
        let info = match self.chats.get(chat).and_then(|c| c.items.get(item)) {
            Some(Item::Asst(m)) => Some((m.prompt.clone(), m.model, m.size_idx)),
            _ => None,
        };
        if let Some((prompt, model, size_idx)) = info {
            if let Some(Item::Asst(m)) = self.chats.get_mut(chat).and_then(|c| c.items.get_mut(item)) {
                m.state = AsstState::Pending { started: Instant::now(), stage: "starting".into(), prog: 0.0, eta: None, step: (0, 0), live: false };
            }
            self.pending = Some((chat, item, String::new()));
            let base_id: Option<String> = self.chats.get(chat).and_then(|c| {
                c.items.iter().take(item).rev().find_map(|it| match it {
                    Item::Asst(m) => match &m.state {
                        AsstState::Done { .. } => m.job_id.clone(),
                        _ => None,
                    },
                    _ => None,
                })
            });
            spawn_generate(self.tx.clone(), ctx.clone(), chat, item, self.conn.ip.clone(), self.conn.port, prompt, MODELS[model].0.to_string(), SIZES[size_idx].0.to_string(), base_id);
            self.save_chats();
        }
    }

    fn stop(&mut self, ctx: &egui::Context) {
        if let Some((chat, item, job_id)) = self.pending.take() {
            if !job_id.is_empty() {
                spawn_stop(ctx.clone(), self.conn.ip.clone(), self.conn.port, job_id);
            }
            if let Some(Item::Asst(m)) = self.chats.get_mut(chat).and_then(|c| c.items.get_mut(item)) {
                m.state = AsstState::Failed { err: msg("Generation stopped.", "تم إيقاف التوليد."), busy: false };
            }
            self.toast(msg("Stopped", "تم الإيقاف"));
            self.save_chats();
        }
    }
}

// ------------------------------------------------------------------ text wrapping + bubbles + composer field (mobile)
/// Wrap logical text to lines that fit `max_w` (measured with the visual T() form).
fn wrap_logical(ui: &egui::Ui, text: &str, font: FontId, max_w: f32) -> Vec<String> {
    // Measuring every word through the font engine is expensive, and bubbles / the composer were
    // re-wrapped on every single frame. Memoize by (text, width, font size, language).
    #[derive(Hash, PartialEq, Eq)]
    struct WrapKey {
        text: String,
        w: u32,
        f: u32,
        ar: bool,
    }
    static CACHE: OnceLock<Mutex<HashMap<WrapKey, Vec<String>>>> = OnceLock::new();
    let key = WrapKey {
        text: text.to_string(),
        w: (max_w.max(40.0) * 2.0).round() as u32,
        f: (font.size * 10.0).round() as u32,
        ar: is_ar(),
    };
    let cache = CACHE.get_or_init(|| Mutex::new(HashMap::with_capacity(64)));
    if let Ok(map) = cache.lock() {
        if let Some(hit) = map.get(&key) {
            return hit.clone();
        }
    }
    let out = wrap_logical_compute(ui, text, font, max_w);
    if let Ok(mut map) = cache.lock() {
        if map.len() >= 768 {
            map.clear();
        }
        map.insert(key, out.clone());
    }
    out
}
/// Width of one word in the visual form, remembered across keystrokes (the prompt prefix repeats on
/// every character typed, so only the newly typed word is ever measured).
fn word_w_cached(ui: &egui::Ui, font: &FontId, word: &str) -> f32 {
    #[derive(Hash, PartialEq, Eq)]
    struct K {
        s: String,
        f: u32,
        ar: bool,
    }
    static CACHE: OnceLock<Mutex<HashMap<K, f32>>> = OnceLock::new();
    let key = K { s: word.to_string(), f: (font.size * 10.0).round() as u32, ar: is_ar() };
    let cache = CACHE.get_or_init(|| Mutex::new(HashMap::with_capacity(512)));
    if let Ok(map) = cache.lock() {
        if let Some(&w) = map.get(&key) {
            return w;
        }
    }
    let w = ui.fonts_mut(|f| f.layout_no_wrap(T(word), font.clone(), Color32::WHITE).size().x);
    if let Ok(mut map) = cache.lock() {
        if map.len() >= 8192 {
            map.clear();
        }
        map.insert(key, w);
    }
    w
}
fn wrap_logical_compute(ui: &egui::Ui, text: &str, font: FontId, max_w: f32) -> Vec<String> {
    // Fast greedy wrap: per-word widths come from a persistent cache and the running line width is
    // accumulated additively — the old version laid out "all words so far + next word" for every word
    // (O(n^2) galley shaping per keystroke). Lines that come close to the limit are verified once with
    // an exact layout, so kerning / bidi can never overflow a line.
    let max_w = max_w.max(40.0);
    let mut out: Vec<String> = Vec::new();
    let w_space = word_w_cached(ui, &font, " ");
    let w_en = word_w_cached(ui, &font, "\u{2002}");
    let ar = is_ar();
    for para in text.split('\n') {
        let words: Vec<&str> = para.split(' ').filter(|w| !w.is_empty()).collect();
        if words.is_empty() {
            out.push(String::new());
            continue;
        }
        let mut cur = String::new();
        let mut cur_w = 0.0_f32;
        let mut last_ar = false;
        let mut queue: std::collections::VecDeque<&str> = words.into_iter().collect();
        while let Some(word) = queue.pop_front() {
            let ww = word_w_cached(ui, &font, word);
            if cur.is_empty() {
                if ww <= max_w {
                    cur.push_str(word);
                    cur_w = ww;
                    last_ar = word.chars().last().map(is_ar_letter).unwrap_or(false);
                } else {
                    // single word wider than a whole line: break it by characters
                    let mut chunk = String::new();
                    let mut chunk_w = 0.0_f32;
                    for ch in word.chars() {
                        let mut buf = [0u8; 4];
                        let cs: &str = ch.encode_utf8(&mut buf);
                        let cw = word_w_cached(ui, &font, cs);
                        if chunk_w + cw > max_w && !chunk.is_empty() {
                            out.push(std::mem::take(&mut chunk));
                            chunk_w = 0.0;
                        }
                        chunk.push(ch);
                        chunk_w += cw;
                    }
                    if !chunk.is_empty() {
                        cur = chunk;
                        cur_w = chunk_w;
                        last_ar = false;
                    }
                }
                continue;
            }
            let first_ar = word.chars().next().map(is_ar_letter).unwrap_or(false);
            let sep = if ar && last_ar && first_ar { w_en } else { w_space };
            let cand_w = cur_w + sep + ww;
            let mut fits = cand_w <= max_w;
            let mut exact: Option<f32> = None;
            if fits && cand_w > max_w * 0.86 {
                let cand = format!("{cur} {word}");
                let w = ui.fonts_mut(|f| f.layout_no_wrap(T(&cand), font.clone(), Color32::WHITE).size().x);
                exact = Some(w);
                fits = w <= max_w;
            }
            if fits {
                cur.push(' ');
                cur.push_str(word);
                cur_w = exact.unwrap_or(cand_w);
                last_ar = word.chars().last().map(is_ar_letter).unwrap_or(false);
            } else {
                out.push(std::mem::take(&mut cur));
                cur_w = 0.0;
                last_ar = false;
                queue.push_front(word);
            }
        }
        if !cur.is_empty() {
            out.push(cur);
        }
    }
    if out.is_empty() {
        out.push(String::new());
    }
    out
}

/// Truncate a chip / label to fit `max_w` with an ellipsis; cached per (text, width, font, language)
/// so the home screen suggestions cost nothing on the frames while typing.
fn fit_chip_label(ui: &egui::Ui, raw: &str, font: &FontId, col: Color32, max_w: f32) -> (String, f32) {
    #[derive(Hash, PartialEq, Eq)]
    struct K {
        raw: String,
        w: u32,
        f: u32,
        ar: bool,
    }
    static CACHE: OnceLock<Mutex<HashMap<K, (String, f32)>>> = OnceLock::new();
    let key = K { raw: raw.to_string(), w: (max_w.max(60.0) * 2.0).round() as u32, f: (font.size * 10.0).round() as u32, ar: is_ar() };
    let cache = CACHE.get_or_init(|| Mutex::new(HashMap::with_capacity(32)));
    if let Ok(map) = cache.lock() {
        if let Some(hit) = map.get(&key) {
            return hit.clone();
        }
    }
    let mut shown = T(raw);
    let mut tw = ui.fonts_mut(|f| f.layout_no_wrap(shown.clone(), font.clone(), col).size().x);
    if tw > max_w {
        let chars: Vec<char> = raw.chars().collect();
        let (mut lo, mut hi) = (5usize, chars.len().saturating_sub(1));
        while lo <= hi {
            let mid = (lo + hi) / 2;
            let cut: String = chars[..mid].iter().collect();
            let cand = format!("{}\u{2026}", cut.trim_end());
            let v = T(&cand);
            let w = ui.fonts_mut(|f| f.layout_no_wrap(v.clone(), font.clone(), col).size().x);
            if w <= max_w {
                shown = v;
                tw = w;
                lo = mid + 1;
            } else {
                if mid == 0 {
                    break;
                }
                hi = mid - 1;
            }
        }
    }
    let res = (shown, tw);
    if let Ok(mut map) = cache.lock() {
        if map.len() >= 128 {
            map.clear();
        }
        map.insert(key, res.clone());
    }
    res
}

/// Wrapped + measured + visualised lines of a user bubble, cached (bubbles are immutable and were
/// re-measured on every frame).
fn layout_user_bubble(ui: &egui::Ui, text: &str, font: &FontId, col: Color32, max_w: f32, rtl: bool) -> (Vec<(String, f32)>, f32) {
    #[derive(Hash, PartialEq, Eq)]
    struct K {
        text: String,
        w: u32,
        f: u32,
        ar: bool,
        rtl: bool,
    }
    static CACHE: OnceLock<Mutex<HashMap<K, (Vec<(String, f32)>, f32)>>> = OnceLock::new();
    let key = K { text: text.to_string(), w: (max_w.max(40.0) * 2.0).round() as u32, f: (font.size * 10.0).round() as u32, ar: is_ar(), rtl };
    let cache = CACHE.get_or_init(|| Mutex::new(HashMap::with_capacity(64)));
    if let Ok(map) = cache.lock() {
        if let Some(hit) = map.get(&key) {
            return hit.clone();
        }
    }
    let lines = wrap_logical(ui, text, font.clone(), max_w);
    let mut laid: Vec<(String, f32)> = Vec::with_capacity(lines.len());
    let mut tw = 0.0_f32;
    for ln in &lines {
        let v = T(ln);
        let w = ui.fonts_mut(|f| f.layout_no_wrap(v.clone(), font.clone(), col).size().x);
        tw = tw.max(w);
        laid.push((v, w));
    }
    let res = (laid, tw);
    if let Ok(mut map) = cache.lock() {
        if map.len() >= 384 {
            map.clear();
        }
        map.insert(key, res.clone());
    }
    res
}

/// User message bubble painted manually: wraps properly (never leaves the screen),
/// aligned to the reading-end side (right in LTR, left in RTL mirror).
fn draw_user_bubble(ui: &mut egui::Ui, text: &str, col_w: f32, rtl: bool, c: Pal) {
    let font = reg(15.5);
    let max_text_w = (col_w * 0.74).max(120.0);
    let (laid, tw) = layout_user_bubble(ui, text, &font, c.text, max_text_w, rtl);
    let bw = (tw + 30.0).min(col_w * 0.84).max(56.0);
    let line_h = 21.5_f32;
    let bh = laid.len() as f32 * line_h + 19.0;
    let (area, _) = ui.allocate_exact_size(Vec2::new(col_w, bh + 10.0), Sense::hover());
    let p = ui.painter();
    let bx = if rtl { area.left() } else { area.right() - bw };
    let brect = Rect::from_min_size(Pos2::new(bx, area.top()), Vec2::new(bw, bh));
    p.rect_filled(brect, CornerRadius::same(18), c.bubble);
    let clip = brect.shrink2(Vec2::new(10.0, 0.0));
    let tp = p.with_clip_rect(clip);
    for (i, (v, _w)) in laid.iter().enumerate() {
        let ly = brect.top() + 9.5 + i as f32 * line_h + line_h * 0.5;
        if rtl {
            tp.text(Pos2::new(brect.right() - 15.0, ly), Align2::RIGHT_CENTER, v.clone(), font.clone(), c.text);
        } else {
            tp.text(Pos2::new(brect.left() + 15.0, ly), Align2::LEFT_CENTER, v.clone(), font.clone(), c.text);
        }
    }
}

/// Height of the composer box (grows with wrapped input lines, max 3 lines).
fn composer_box_height(ui: &egui::Ui, app: &MobileApp, total_w: f32, rtl_mode: bool) -> f32 {
    let text_w = (total_w - 36.0).max(80.0);
    let lines = field_layout(ui, &app.input, &reg(16.5), text_w, rtl_mode).lines.len().clamp(1, 3);
    12.0 + lines as f32 * 22.0 + 8.0 + 38.0 + 8.0
}

// ------------------------------------------------------------------ rich input field (layout, caret, selection, gestures)
#[derive(Clone, Copy, PartialEq, Eq)]
enum FieldTarget {
    Composer,
    Rename,
}

fn utf16_len(s: &str) -> usize {
    s.chars().map(|c| c.len_utf16()).sum()
}
fn utf16_to_char_idx(s: &str, u: usize) -> usize {
    if u == 0 {
        return 0;
    }
    let mut acc = 0usize;
    for (ci, ch) in s.chars().enumerate() {
        acc += ch.len_utf16();
        if acc > u {
            return ci;
        }
    }
    s.chars().count()
}
fn char_to_utf16_idx(s: &str, ci: usize) -> usize {
    s.chars().take(ci).map(|c| c.len_utf16()).sum()
}
fn field_text_w(ui: &egui::Ui, font: &FontId, s: &str) -> f32 {
    if s.is_empty() {
        return 0.0;
    }
    ui.fonts_mut(|f| f.layout_no_wrap(s.to_string(), font.clone(), Color32::WHITE).size().x)
}

struct FTok {
    ls: usize, // logical char start (index into the whole field text)
    le: usize, // logical char end (exclusive)
    s: String,
    rtl: bool, // RTL (Arabic) token
    x0: f32,   // relative x inside the visual line
    x1: f32,
}
struct FLine {
    toks: Vec<FTok>,
    width: f32,
    cstart: usize,
    cend: usize,
}
struct FField {
    lines: Vec<FLine>,
    nchars: usize,
}

/// Split one logical line [cs, ce) into visual-order tokens (same rules as `vis_tokens` / `vis_compute`,
/// but remembering each token's logical char range).
fn field_line_tokens(chars: &[char], cs: usize, ce: usize, base_rtl: bool) -> Vec<(usize, usize, String, bool)> {
    let mut words: Vec<(usize, usize)> = Vec::new();
    let mut i = cs;
    while i < ce {
        while i < ce && chars[i].is_whitespace() {
            i += 1;
        }
        let st = i;
        while i < ce && !chars[i].is_whitespace() {
            i += 1;
        }
        if i > st {
            words.push((st, i));
        }
    }
    let edge = |c: char| matches!(c, '.' | ':' | '!' | ',' | ';' | '?' | '%' | '+' | '=' | '-' | '/' | '"' | '\'' | '\u{2026}');
    let mut toks: Vec<(usize, usize, String, bool)> = Vec::new();
    let mut any_ar = false;
    for (st, en) in words {
        let w: String = chars[st..en].iter().collect();
        let is_ar = base_rtl && w.chars().any(is_ar_letter);
        if !is_ar {
            toks.push((st, en, w, false));
            continue;
        }
        any_ar = true;
        let chs: Vec<char> = w.chars().collect();
        let mut a = 0usize;
        let mut b = chs.len();
        while a < b && edge(chs[a]) {
            a += 1;
        }
        while b > a && edge(chs[b - 1]) {
            b -= 1;
        }
        if a == b {
            toks.push((st, en, w, false));
            continue;
        }
        for k in 0..a {
            toks.push((st + k, st + k + 1, chs[k].to_string(), false));
        }
        if b > a {
            toks.push((st + a, st + b, chs[a..b].iter().collect(), true));
        }
        for k in (b..chs.len()).rev() {
            toks.push((st + k, st + k + 1, chs[k].to_string(), false));
        }
    }
    if base_rtl && any_ar {
        toks.reverse();
    }
    toks
}

fn field_layout_compute(ui: &egui::Ui, text: &str, font: &FontId, max_w: f32, rtl: bool) -> FField {
    let chars: Vec<char> = text.chars().collect();
    let n = chars.len();
    let max_w = max_w.max(40.0);
    let mut words: Vec<(usize, usize)> = Vec::new();
    let mut i = 0usize;
    while i < n {
        while i < n && chars[i].is_whitespace() {
            i += 1;
        }
        let st = i;
        while i < n && !chars[i].is_whitespace() {
            i += 1;
        }
        if i > st {
            words.push((st, i));
        }
    }
    if words.is_empty() {
        return FField { lines: vec![FLine { toks: Vec::new(), width: 0.0, cstart: 0, cend: 0 }], nchars: n };
    }
    let sp_w = field_text_w(ui, font, " ");
    let en_w = field_text_w(ui, font, "\u{2002}");
    // greedy wrap (logical words)
    let mut ranges: Vec<(usize, usize)> = Vec::new();
    let mut cur: Vec<(usize, usize)> = Vec::new();
    let mut cur_w = 0.0_f32;
    let mut flush = |cur: &mut Vec<(usize, usize)>, ranges: &mut Vec<(usize, usize)>| {
        if let (Some(f), Some(l)) = (cur.first(), cur.last()) {
            ranges.push((f.0, l.1));
        }
        cur.clear();
    };
    for (ws, we) in words {
        let w: String = chars[ws..we].iter().collect();
        let ww = field_text_w(ui, font, &w);
        if cur.is_empty() {
            if ww <= max_w {
                cur.push((ws, we));
                cur_w = ww;
            } else {
                // hard-split a word wider than the whole line
                let mut chunk_len = 0usize;
                let mut cst = ws;
                let mut cw = 0.0_f32;
                for (k, ch) in chars[ws..we].iter().enumerate() {
                    let chw = field_text_w(ui, font, &ch.to_string());
                    if cw + chw > max_w && chunk_len > 0 {
                        ranges.push((cst, ws + k));
                        chunk_len = 0;
                        cw = 0.0;
                        cst = ws + k;
                    }
                    chunk_len += 1;
                    cw += chw;
                }
                if chunk_len > 0 {
                    cur.push((cst, we));
                    cur_w = cw;
                }
            }
        } else if cur_w + sp_w + ww <= max_w {
            cur.push((ws, we));
            cur_w += sp_w + ww;
        } else {
            flush(&mut cur, &mut ranges);
            if ww <= max_w {
                cur.push((ws, we));
                cur_w = ww;
            } else {
                let mut chunk_len = 0usize;
                let mut cst = ws;
                let mut cw = 0.0_f32;
                for (k, ch) in chars[ws..we].iter().enumerate() {
                    let chw = field_text_w(ui, font, &ch.to_string());
                    if cw + chw > max_w && chunk_len > 0 {
                        ranges.push((cst, ws + k));
                        chunk_len = 0;
                        cw = 0.0;
                        cst = ws + k;
                    }
                    chunk_len += 1;
                    cw += chw;
                }
                if chunk_len > 0 {
                    cur.push((cst, we));
                    cur_w = cw;
                }
            }
        }
    }
    flush(&mut cur, &mut ranges);
    if ranges.is_empty() {
        ranges.push((0, 0));
    }
    // visual tokens per line (relative x from the visual start of the line)
    let mut lines: Vec<FLine> = Vec::new();
    for (cs, ce) in ranges {
        let raw = field_line_tokens(&chars, cs, ce, rtl);
        let mut toks: Vec<FTok> = Vec::new();
        let mut x = 0.0_f32;
        let mut prev_punct = false;
        let mut prev_tok: Option<String> = None;
        for (j, (ls, le, s, trtl)) in raw.into_iter().enumerate() {
            let punct = vis_is_punct_tok(&s);
            if j > 0 && !punct && !prev_punct {
                let first_ar = s.chars().next().map(is_ar_letter).unwrap_or(false);
                let prev_ar = prev_tok.as_ref().and_then(|p| p.chars().last()).map(is_ar_letter).unwrap_or(false);
                x += if first_ar && prev_ar { en_w } else { sp_w };
            }
            let w = field_text_w(ui, font, &s);
            prev_tok = Some(s.clone());
            toks.push(FTok { ls, le, s, rtl: trtl, x0: x, x1: x + w });
            x += w;
            prev_punct = punct;
        }
        lines.push(FLine { toks, width: x, cstart: cs, cend: ce });
    }
    FField { lines, nchars: n }
}

fn field_layout(ui: &egui::Ui, text: &str, font: &FontId, max_w: f32, rtl: bool) -> Arc<FField> {
    #[derive(Hash, PartialEq, Eq)]
    struct K {
        t: String,
        w: u32,
        f: u32,
        r: bool,
    }
    static CACHE: OnceLock<Mutex<HashMap<K, Arc<FField>>>> = OnceLock::new();
    let key = K { t: text.to_string(), w: (max_w.max(40.0) * 2.0).round() as u32, f: (font.size * 10.0).round() as u32, r: rtl };
    let cache = CACHE.get_or_init(|| Mutex::new(HashMap::with_capacity(48)));
    if let Ok(m) = cache.lock() {
        if let Some(hit) = m.get(&key) {
            return hit.clone();
        }
    }
    let out = Arc::new(field_layout_compute(ui, text, font, max_w, rtl));
    if let Ok(mut m) = cache.lock() {
        if m.len() >= 120 {
            m.clear();
        }
        m.insert(key, out.clone());
    }
    out
}

impl FField {
    fn line_of(&self, c: usize) -> usize {
        let n = self.lines.len();
        if n == 0 {
            return 0;
        }
        for (i, l) in self.lines.iter().enumerate() {
            if c <= l.cend || i + 1 == n {
                return i;
            }
        }
        0
    }
    /// x (relative to the visual start of its line) of the boundary before logical char `k` within `tok`.
    fn tok_caret_x(&self, ui: &egui::Ui, font: &FontId, chars: &[char], tok: &FTok, k: usize) -> f32 {
        let len = tok.le.saturating_sub(tok.ls);
        if k == 0 {
            return if tok.rtl { tok.x1 } else { tok.x0 };
        }
        if k >= len {
            return if tok.rtl { tok.x0 } else { tok.x1 };
        }
        let prefix: String = chars[tok.ls..tok.ls + k].iter().collect();
        let pw = field_text_w(ui, font, &prefix);
        if tok.rtl {
            (tok.x1 - pw).clamp(tok.x0, tok.x1)
        } else {
            (tok.x0 + pw).clamp(tok.x0, tok.x1)
        }
    }
    /// (line index, x relative to the visual line start) of the caret at logical char boundary `c`.
    fn caret_pos(&self, ui: &egui::Ui, font: &FontId, chars: &[char], c: usize) -> (usize, f32) {
        let c = c.min(self.nchars);
        let li = self.line_of(c);
        let Some(line) = self.lines.get(li) else { return (0, 0.0) };
        for t in &line.toks {
            if c > t.ls && c < t.le {
                return (li, self.tok_caret_x(ui, font, chars, t, c - t.ls));
            }
            if c == t.le {
                return (li, if t.rtl { t.x0 } else { t.x1 });
            }
        }
        for t in &line.toks {
            if c == t.ls {
                return (li, if t.rtl { t.x1 } else { t.x0 });
            }
        }
        if let Some(t) = line.toks.first() {
            if c <= line.cstart {
                return (li, if t.rtl { t.x1 } else { t.x0 });
            }
        }
        if let Some(t) = line.toks.last() {
            return (li, if t.rtl { t.x0 } else { t.x1 });
        }
        (li, 0.0)
    }
    /// Logical char index nearest to `rel_x` on line `li`.
    fn hit_char(&self, ui: &egui::Ui, font: &FontId, chars: &[char], li: usize, rel_x: f32) -> usize {
        let Some(line) = self.lines.get(li.min(self.lines.len().saturating_sub(1))) else { return 0 };
        if line.toks.is_empty() {
            return line.cstart.min(self.nchars);
        }
        let mut best_c = line.cstart;
        let mut best_d = f32::MAX;
        for t in &line.toks {
            let len = t.le.saturating_sub(t.ls);
            for k in 0..=len {
                let kx = self.tok_caret_x(ui, font, chars, t, k);
                let d = (rel_x - kx).abs();
                if d < best_d {
                    best_d = d;
                    best_c = t.ls + k;
                }
            }
        }
        best_c.min(self.nchars)
    }
    /// Visual highlight segments (line, rel x0, rel x1) for the logical char range [a, b).
    fn sel_rects(&self, ui: &egui::Ui, font: &FontId, chars: &[char], a: usize, b: usize) -> Vec<(usize, f32, f32)> {
        let (a, b) = if a <= b { (a, b) } else { (b, a) };
        let mut out: Vec<(usize, f32, f32)> = Vec::new();
        for (li, line) in self.lines.iter().enumerate() {
            let mut segs: Vec<(f32, f32)> = Vec::new();
            let mut prev_x1: Option<f32> = None;
            for t in &line.toks {
                let len = t.le.saturating_sub(t.ls);
                if len == 0 {
                    continue;
                }
                let cs = t.ls.max(a);
                let ce = t.le.min(b);
                if ce > cs {
                    // if this selected token follows another selected token, fill the gap (space) between them
                    if let Some(px) = prev_x1 {
                        let left = px.min(t.x0);
                        let right = px.max(t.x0);
                        if right > left {
                            segs.push((left, right));
                        }
                    }
                    for k in 0..len {
                        let cg = t.ls + k;
                        if cg < cs || cg >= ce {
                            continue;
                        }
                        let xa = self.tok_caret_x(ui, font, chars, t, k);
                        let xb = self.tok_caret_x(ui, font, chars, t, k + 1);
                        segs.push((xa.min(xb), xa.max(xb)));
                    }
                }
                prev_x1 = if ce > cs { Some(if t.rtl { t.x0 } else { t.x1 }) } else { None };
            }
            if segs.is_empty() {
                continue;
            }
            segs.sort_by(|p, q| p.0.partial_cmp(&q.0).unwrap_or(std::cmp::Ordering::Equal));
            let mut merged: Vec<(f32, f32)> = Vec::new();
            for (s, e) in segs {
                if let Some(last) = merged.last_mut() {
                    if s <= last.1 + 1.2 {
                        if e > last.1 {
                            last.1 = e;
                        }
                        continue;
                    }
                }
                merged.push((s, e));
            }
            for (s, e) in merged {
                out.push((li, s, e));
            }
        }
        out
    }
}

/// Logical char range of the word (non-space run) at/next to char index `c`.
fn word_range(text: &str, c: usize) -> (usize, usize) {
    let chars: Vec<char> = text.chars().collect();
    let n = chars.len();
    if n == 0 {
        return (0, 0);
    }
    let mut i = c.min(n);
    if i >= n || chars[i].is_whitespace() {
        while i > 0 && chars[i - 1].is_whitespace() {
            i -= 1;
        }
        if i == 0 {
            while i < n && chars[i].is_whitespace() {
                i += 1;
            }
            if i >= n {
                return (0, 0);
            }
        } else {
            i -= 1;
        }
    }
    let mut a = i;
    while a > 0 && !chars[a - 1].is_whitespace() {
        a -= 1;
    }
    let mut b = i;
    while b < n && !chars[b].is_whitespace() {
        b += 1;
    }
    (a, b)
}

/// First visible wrapped line of the composer so the caret line is always shown.
fn field_start_line(layout: &FField, caret_char: usize, show_lines: usize) -> usize {
    let total = layout.lines.len().max(1);
    let cl = layout.line_of(caret_char.min(layout.nchars));
    let mut start = if cl + 1 > show_lines { cl + 1 - show_lines } else { 0 };
    let max_start = total.saturating_sub(show_lines);
    if start > max_start {
        start = max_start;
    }
    start
}

/// Paints the active input field: wrapped tokens, selection highlight, caret and hint.
/// `sel` is the native selection in UTF-16 units (None = draw the caret at the end, no selection).
fn paint_field(
    ui: &egui::Ui,
    rect: Rect,
    text: &str,
    layout: &FField,
    chars: &[char],
    sel: Option<(usize, usize)>,
    active: bool,
    caret_solid: bool,
    rtl: bool,
    c: Pal,
    t: f64,
    font: FontId,
    hint: &str,
    show_lines: usize,
    single_line: bool,
) {
    let p = ui.painter().with_clip_rect(rect);
    let line_h = 22.0_f32;
    let n_u16 = utf16_len(text);
    let (s_u, e_u) = sel.unwrap_or((n_u16, n_u16));
    let (mut sc, mut ec) = (utf16_to_char_idx(text, s_u.min(e_u)), utf16_to_char_idx(text, s_u.max(e_u)));
    let n = layout.nchars;
    if sc > n {
        sc = n;
    }
    if ec > n {
        ec = n;
    }
    let caret_char = if sel.is_some() { utf16_to_char_idx(text, e_u).min(n) } else { n };
    let blink = caret_solid || ((t * 1.4) as i64) % 2 == 0;
    if text.is_empty() {
        let h = T(hint);
        let hw = ui.fonts_mut(|f| f.layout_no_wrap(h.clone(), font.clone(), c.muted).size().x);
        let hx = if rtl { rect.right() - hw } else { rect.left() };
        p.text(Pos2::new(hx, rect.top() + 11.0), if rtl { Align2::LEFT_CENTER } else { Align2::LEFT_CENTER }, h, font.clone(), c.muted);
        if active && blink {
            let cx = if rtl { (rect.right() - 2.0).max(rect.left()) } else { rect.left() + 0.5 };
            p.rect_filled(Rect::from_min_size(Pos2::new(cx, rect.top() + 1.5), Vec2::new(2.0, 19.0)), CornerRadius::same(1), c.accent);
        }
        return;
    }
    let total = layout.lines.len().max(1);
    let start_line = if single_line { 0 } else { field_start_line(layout, caret_char, show_lines) };
    // keep the caret visible in single-line fields by shifting the text when needed
    let mut shift = 0.0_f32;
    if single_line {
        if let Some(l0) = layout.lines.first() {
            let (cl, cx) = layout.caret_pos(ui, &font, chars, caret_char);
            if cl == 0 && l0.width > rect.width() - 6.0 {
                let base = if rtl { rect.right() - l0.width } else { rect.left() };
                let cxp = base + cx;
                if cxp > rect.right() - 4.0 {
                    shift = (rect.right() - 4.0) - cxp;
                } else if cxp < rect.left() + 4.0 {
                    shift = (rect.left() + 4.0) - cxp;
                }
            }
        }
    }
    let line_x = |width: f32| -> f32 { (if rtl { rect.right() - width } else { rect.left() }) + shift };
    // selection highlight
    if ec > sc {
        let sel_col = c.accent.gamma_multiply(0.26);
        for (li, sx0, sx1) in layout.sel_rects(ui, &font, chars, sc, ec) {
            if li < start_line || li >= start_line + show_lines || li >= total {
                continue;
            }
            let lx = line_x(layout.lines[li].width);
            let ly = rect.top() + (li - start_line) as f32 * line_h;
            p.rect_filled(
                Rect::from_min_max(Pos2::new(lx + sx0 - 1.0, ly + 1.5), Pos2::new(lx + sx1 + 1.0, ly + 20.5)),
                CornerRadius::same(4),
                sel_col,
            );
        }
    }
    // tokens
    let first = start_line.min(total.saturating_sub(1));
    for li in first..(start_line + show_lines).min(total) {
        let line = &layout.lines[li];
        let lx = line_x(line.width);
        let ly = rect.top() + (li - start_line) as f32 * line_h;
        for tk in &line.toks {
            let g = ui.fonts_mut(|f| f.layout_no_wrap(tk.s.clone(), font.clone(), c.text));
            p.galley(Pos2::new(lx + tk.x0, ly + 1.0), g, c.text);
        }
    }
    // caret
    if active && blink {
        let (cl, cx) = layout.caret_pos(ui, &font, chars, caret_char);
        if cl >= start_line && cl < start_line + show_lines && cl < total {
            let lx = line_x(layout.lines[cl].width);
            let ly = rect.top() + (cl - start_line) as f32 * line_h;
            let x = (lx + cx).clamp(rect.left() + 0.5, rect.right() - 2.5);
            p.rect_filled(Rect::from_min_size(Pos2::new(x - 1.0, ly + 1.5), Vec2::new(2.0, 19.0)), CornerRadius::same(1), c.accent);
        }
    }
}

impl MobileApp {
    fn ft_text(&self, tgt: FieldTarget) -> &str {
        match tgt {
            FieldTarget::Composer => &self.input,
            FieldTarget::Rename => &self.rename_text,
        }
    }

    /// Open the device keyboard for the composer (or the IP field) with the caret at `caret_u16`
    /// (UTF-16 units) — or at the end when None.
    fn open_ime_at(&mut self, target_ip: bool, caret_u16: Option<usize>) {
        if self.locked {
            return;
        }
        self.kb_open = true;
        self.kb_target_ip = target_ip;
        self.kb_target_rename = false;
        self.field_menu = false;
        self.field_press = None;
        self.field_dragging = false;
        let cur = if target_ip { self.ip_input.clone() } else { self.input.clone() };
        let n = utf16_len(&cur);
        let c = caret_u16.unwrap_or(n).min(n);
        self.kb_zero_since = None;
        self.kb_hide_at = None;
        self.ime_push_text(&cur, c, c);
        abridge::show_keyboard();
        self.kb_anim_until = Some(Instant::now() + Duration::from_millis(700));
        if !target_ip {
            self.ip_focus = false;
        }
    }
    fn open_ime(&mut self, target_ip: bool) {
        self.open_ime_at(target_ip, None);
    }

    fn open_ime_rename_at(&mut self, caret_u16: Option<usize>) {
        if self.locked || !self.rename_open {
            return;
        }
        self.kb_open = true;
        self.kb_target_ip = false;
        self.kb_target_rename = true;
        self.rename_open_at = Instant::now();
        self.field_menu = false;
        self.field_press = None;
        self.field_dragging = false;
        let cur = self.rename_text.clone();
        let n = utf16_len(&cur);
        let c = caret_u16.unwrap_or(n).min(n);
        self.kb_zero_since = None;
        self.kb_hide_at = None;
        self.ime_push_text(&cur, c, c);
        abridge::show_keyboard();
        self.kb_anim_until = Some(Instant::now() + Duration::from_millis(700));
    }

    /// Replace the field text programmatically and push it (with the caret) to the native EditText.
    fn field_apply(&mut self, tgt: FieldTarget, raw: String, caret_char: usize) {
        let clean: String = match tgt {
            FieldTarget::Composer => raw.chars().filter(|ch| *ch != '\n' && *ch != '\r').take(3000).collect(),
            FieldTarget::Rename => raw.chars().filter(|ch| *ch != '\n' && *ch != '\r').take(48).collect(),
        };
        let cc = caret_char.min(clean.chars().count());
        let u = char_to_utf16_idx(&clean, cc);
        match tgt {
            FieldTarget::Composer => self.input = clean.clone(),
            FieldTarget::Rename => self.rename_text = clean.clone(),
        }
        self.field_menu = false;
        self.ime_push_text(&clean, u, u);
    }
}

/// Pointer handling for a focused text field: tap places the caret, drag selects, long-press /
/// double-tap selects a word and opens the selection menu. Works for the composer and rename field.
#[allow(clippy::too_many_arguments)]
fn handle_field_gestures(
    app: &mut MobileApp,
    ui: &egui::Ui,
    rect: Rect,
    layout: &FField,
    text: &str,
    chars: &[char],
    rtl: bool,
    font: &FontId,
    start_line: usize,
    tgt: FieldTarget,
) {
    let ctx = ui.ctx().clone();
    let resp = ui.interact(rect.expand2(Vec2::new(0.0, 6.0)), ui.id().with(("field_gestures", tgt as u8)), Sense::click_and_drag());
    let line_h = 22.0_f32;
    // A tap on ANY overlay (sheet, sidebar, viewer, rename dialog, chat menu, library, pin pad,
    // selection menu) must never reach the text field underneath it: raw pointer handlers have to
    // be disabled while a higher layer is on screen.
    let overlay_open = app.sheet != SheetKind::None
        || app.sidebar_open
        || app.viewer.is_some()
        || app.lib_viewer.is_some()
        || app.col_viewer.is_some()
        || app.col_open
        || app.pin_open
        || app.chat_menu.is_some()
        || app.library_open
        || match tgt {
            FieldTarget::Composer => app.rename_open || app.voice != 0,
            FieldTarget::Rename => !app.rename_open,
        };
    if overlay_open {
        app.field_press = None;
        app.field_dragging = false;
        app.field_moved_drag = false;
        app.field_long_at = None;
        return;
    }
    let active_target = app.kb_open
        && match tgt {
            FieldTarget::Composer => !app.kb_target_ip && !app.kb_target_rename,
            FieldTarget::Rename => app.kb_target_rename,
        };
    let n = layout.nchars;
    let now = Instant::now();
    let (pressed_now, down, released_now, ppos) = ui.input(|i| {
        (
            i.pointer.any_pressed(),
            i.pointer.primary_down(),
            i.pointer.any_released(),
            i.pointer.interact_pos().or(i.pointer.latest_pos()),
        )
    });
    // only a press that actually landed on this field (not on a button / menu drawn above it)
    // starts a field gesture
    let pressed_on_field = pressed_now && resp.is_pointer_button_down_on();
    let pos_to_char = |pos: Pos2| -> usize {
        if layout.lines.is_empty() {
            return 0;
        }
        let rel_y = (pos.y - rect.top()).max(0.0);
        let li_vis = (rel_y / line_h).floor() as usize;
        let li = (start_line + li_vis).min(layout.lines.len().saturating_sub(1));
        let lx = if rtl { rect.right() - layout.lines[li].width } else { rect.left() };
        let rel_x = pos.x - lx;
        // when the pointer is far outside the line box, clamp to the nearest line end
        let rel_x = if rel_x < -6.0 {
            if rtl { layout.lines[li].width + 6.0 } else { -6.0 }
        } else if rel_x > layout.lines[li].width + 6.0 {
            if rtl { -6.0 } else { layout.lines[li].width + 6.0 }
        } else {
            rel_x
        };
        layout.hit_char(ui, font, chars, li, rel_x).min(n)
    };
    if pressed_on_field {
        if let Some(p) = ppos {
            if rect.contains(p) || rect.expand2(Vec2::new(0.0, 6.0)).contains(p) {
                let c = pos_to_char(p);
                let u = char_to_utf16_idx(text, c);
                // if the soft keyboard was dismissed with the system Back button, a tap re-opens it
                let kb_live = app.ime_dp > 1.0 || app.kb_anim_until.map(|t| now < t).unwrap_or(false);
                let was_active = active_target && kb_live;
                let dbl = was_active
                    && app
                        .field_last_tap
                        .map(|(t0, p0)| now.duration_since(t0) < Duration::from_millis(330) && (p0 - p).length() < 46.0)
                        .unwrap_or(false);
                app.field_press = Some((now, p, u));
                app.field_dragging = false;
                app.field_moved_drag = false;
                app.field_menu = false;
                if !was_active {
                    match tgt {
                        FieldTarget::Composer => app.open_ime_at(false, Some(u)),
                        FieldTarget::Rename => app.open_ime_rename_at(Some(u)),
                    }
                    app.field_last_tap = Some((now, p));
                } else if dbl {
                    let (a, b) = word_range(text, c);
                    if b > a {
                        let ua = char_to_utf16_idx(text, a);
                        let ub = char_to_utf16_idx(text, b);
                        app.ime_push_selection(ua, ub);
                        app.ime_sel_anchor = ua;
                        app.field_press = Some((now, p, ua));
                        app.field_long_at = Some(now);
                        app.field_menu = true;
                    }
                    app.field_last_tap = None;
                    app.field_dragging = false;
                } else {
                    app.ime_push_selection(u, u);
                    app.field_last_tap = Some((now, p));
                    app.ime_sel_anchor = u;
                }
            }
        }
    } else if down {
        if let Some((t0, p0, anchor_u16)) = app.field_press {
            let p = ppos.unwrap_or(p0);
            let moved = (p - p0).length();
            let held = now.duration_since(t0);
            if !app.field_dragging && moved > 16.0 && held < Duration::from_millis(420) {
                // drag-select right away (desktop-like) — anchor at the press position
                app.field_dragging = true;
                app.field_moved_drag = true;
                app.field_menu = false;
                app.ime_sel_anchor = anchor_u16;
                app.field_long_at = None;
            } else if app.field_dragging && !app.field_moved_drag && moved > 10.0 {
                // long-press selection is being extended by dragging
                app.field_moved_drag = true;
            }
            if app.field_dragging {
                // only push a new selection when the finger actually moved — holding still after
                // long-press must keep the selected word intact
                if app.field_moved_drag {
                    let c = pos_to_char(p);
                    let u = char_to_utf16_idx(text, c);
                    let a = app.ime_sel_anchor;
                    if (a, u) != (app.ime_sel_start, app.ime_sel_end) {
                        app.ime_push_selection(a, u);
                    }
                }
                ctx.request_repaint_after(Duration::from_millis(40));
            } else {
                let long_fired = app.field_long_at == Some(t0);
                if held > Duration::from_millis(420) && moved < 16.0 && !long_fired {
                    // long press: select the word under the finger (or just open the menu on empty
                    // text so Paste is reachable) and arm drag-extend from the anchor
                    let c = pos_to_char(p0);
                    let (a, b) = word_range(text, c);
                    if b > a {
                        let ua = char_to_utf16_idx(text, a);
                        let ub = char_to_utf16_idx(text, b);
                        app.ime_push_selection(ua, ub);
                        app.ime_sel_anchor = ua;
                        app.field_menu = true;
                        app.field_last_tap = None;
                    } else {
                        app.field_menu = true;
                    }
                    app.field_dragging = true;
                    app.field_long_at = Some(t0);
                } else if !long_fired {
                    // repaint when the long-press timer matures
                    let remain = Duration::from_millis(420).saturating_sub(held);
                    ctx.request_repaint_after(remain.max(Duration::from_millis(16)));
                }
            }
        }
    } else if released_now {
        if let Some((t0, _p0, _a)) = app.field_press.take() {
            let was_drag = app.field_dragging;
            app.field_dragging = false;
            app.field_long_at = None;
            let has_sel = app.ime_sel_start != app.ime_sel_end;
            if was_drag {
                app.field_menu = has_sel || app.field_menu;
            } else if !has_sel {
                app.field_menu = false;
            }
            let _ = t0;
        }
    }
    // a press anywhere else closes the selection menu (handled inside the menu itself too)
    if pressed_now && app.field_menu {
        if let Some(p) = ppos {
            if !rect.contains(p) {
                // keep open only if the press is on the menu bar (checked in draw_field_menu via stored rect)
                if let Some(mr) = app.field_menu_rect {
                    if !mr.contains(p) {
                        app.field_menu = false;
                    }
                }
            }
        }
    }
}

/// Floating Copy / Cut / Paste / Select all / Clear bar for the selected text.
fn draw_field_menu(app: &mut MobileApp, ui: &mut egui::Ui, anchor: Rect, rtl: bool, c: Pal, _t: f64) {
    if !app.field_menu {
        app.field_menu_rect = None;
        return;
    }
    let tgt = if app.kb_target_rename { FieldTarget::Rename } else { FieldTarget::Composer };
    if !app.kb_open || app.locked {
        app.field_menu = false;
        app.field_menu_rect = None;
        return;
    }
    let text = app.ft_text(tgt).to_string();
    let chars: Vec<char> = text.chars().collect();
    let n = chars.len();
    let (s_u, e_u) = (app.ime_sel_start.min(app.ime_sel_end), app.ime_sel_start.max(app.ime_sel_end));
    let mut sc = utf16_to_char_idx(&text, s_u).min(n);
    let mut ec = utf16_to_char_idx(&text, e_u).min(n);
    if sc > ec {
        std::mem::swap(&mut sc, &mut ec);
    }
    let has_sel = ec > sc;
    let font = medium(13.5);
    let mut items: Vec<(&'static str, &'static str, u8)> = Vec::new();
    if has_sel {
        items.push(("Cut", "قص", 1));
        items.push(("Copy", "نسخ", 2));
    }
    items.push(("Paste", "لصق", 3));
    if n > 0 {
        items.push(("Select all", "تحديد الكل", 4));
        items.push(("Clear", "مسح", 5));
    }
    if items.is_empty() {
        app.field_menu = false;
        app.field_menu_rect = None;
        return;
    }
    let labs: Vec<String> = items.iter().map(|(en, ar, _)| T(tr(en, ar))).collect();
    let mut widths: Vec<f32> = Vec::new();
    let mut total_w = 12.0_f32;
    for l in &labs {
        let tw = ui.fonts_mut(|f| f.layout_no_wrap(l.clone(), font.clone(), c.text).size().x);
        let w = tw + 26.0;
        widths.push(w);
        total_w += w + 6.0;
    }
    total_w -= 6.0;
    let screen = ui.ctx().content_rect();
    let h = 38.0_f32;
    let mut x0 = (anchor.center().x - total_w * 0.5).clamp(screen.left() + 8.0, (screen.right() - total_w - 8.0).max(screen.left() + 8.0));
    let mut y0 = anchor.top() - h - 10.0;
    if y0 < screen.top() + 70.0 {
        y0 = anchor.bottom() + 10.0;
    }
    let bar = Rect::from_min_size(Pos2::new(x0, y0), Vec2::new(total_w, h));
    app.field_menu_rect = Some(bar);
    let p = ui.painter().clone();
    p.rect_filled(bar.translate(Vec2::new(0.0, 2.0)), CornerRadius::same(19), Color32::from_black_alpha(70));
    p.rect_filled(bar, CornerRadius::same(19), c.surf2);
    p.rect_stroke(bar, CornerRadius::same(19), Stroke::new(1.0, c.border_hi), egui::StrokeKind::Inside);
    let mut action: u8 = 0;
    for (i, (lab_w, item)) in widths.iter().zip(items.iter()).enumerate() {
        let lw = *lab_w;
        let (cy0, cx0) = if rtl { (y0 + 5.0, x0 + 6.0) } else { (y0 + 5.0, x0 + 6.0) };
        let lx = cx0 + widths.iter().take(i).map(|w| w + 6.0).sum::<f32>();
        let pill = Rect::from_min_size(Pos2::new(lx, cy0), Vec2::new(lw, h - 10.0));
        let r = tap(ui, pill, ("fieldmenu", item.2, i));
        let hv = r.hovered() || r.is_pointer_button_down_on();
        let danger = item.2 == 5 || item.2 == 1;
        let bg = if hv { if danger { c.err_bg } else { c.accent_bg } } else { Color32::TRANSPARENT };
        if hv {
            p.rect_filled(pill, CornerRadius::same(14), bg);
        }
        let col = if item.2 == 5 { if hv { c.red } else { c.muted } } else if hv || (item.2 == 2 || item.2 == 3) { c.accent } else { c.text };
        p.text(pill.center(), Align2::CENTER_CENTER, labs[i].clone(), font.clone(), col);
        if r.clicked() {
            action = item.2;
        }
    }
    // dismiss when pressing outside the bar / anchor
    if ui.input(|i| i.pointer.any_pressed()) {
        if let Some(pos) = ui.input(|i| i.pointer.interact_pos().or(i.pointer.latest_pos())) {
            if !bar.contains(pos) && !anchor.contains(pos) {
                app.field_menu = false;
                app.field_menu_rect = None;
            }
        }
    }
    if action == 0 {
        return;
    }
    let seg: String = if ec > sc { chars[sc..ec].iter().collect() } else { String::new() };
    match action {
        1 => {
            // Cut
            if !seg.is_empty() {
                abridge::clipboard_set(&seg);
                let new_text: String = chars[..sc].iter().chain(chars[ec..].iter()).collect();
                app.field_apply(tgt, new_text, sc);
                app.toast(msg("Cut", "تم القص"));
            }
        }
        2 => {
            // Copy
            if !seg.is_empty() {
                abridge::clipboard_set(&seg);
                app.toast(msg("Copied", "تم النسخ"));
            }
            app.field_menu = false;
        }
        3 => {
            // Paste (replace the selection / insert at the caret)
            let raw = abridge::clipboard_get();
            let clip: String = raw.chars().map(|ch| if ch == '\n' || ch == '\r' { ' ' } else { ch }).collect();
            if !clip.is_empty() || ec > sc {
                let new_text: String = chars[..sc].iter().chain(clip.chars().collect::<Vec<char>>().iter()).chain(chars[ec..].iter()).collect();
                let caret = sc + clip.chars().count();
                app.field_apply(tgt, new_text, caret);
                app.toast(msg("Pasted", "تم اللصق"));
            }
        }
        4 => {
            // Select all
            let all = utf16_len(&text);
            app.ime_push_selection(0, all);
        }
        5 => {
            // Clear
            app.field_apply(tgt, String::new(), 0);
        }
        _ => {}
    }
}


fn model_display(key: &str) -> &'static str {
    for m in MODELS.iter() {
        if m.0 == key {
            return m.1;
        }
    }
    "OpenStudio"
}

/// Post a system notification only when the app is in the background / not focused.
fn notify_if_background(en: &'static str, ar: &'static str) {
    if !abridge::is_focused() {
        abridge::notify_done("OpenStudio", &msg(en, ar));
    }
}


// ------------------------------------------------------------------ shared painting helpers
fn press_fx(app: &MobileApp, key: &str) -> f32 {
    app.pressed.get(key).map(|t| (1.0 - t.elapsed().as_secs_f32() / 0.16).clamp(0.0, 1.0)).unwrap_or(0.0)
}

fn tap(ui: &mut egui::Ui, rect: Rect, id: impl std::hash::Hash + std::fmt::Debug) -> egui::Response {
    let r = ui.interact(rect, ui.id().with(id), Sense::click());
    r.on_hover_cursor(CursorIcon::PointingHand)
}

fn icon_btn(ui: &mut egui::Ui, rect: Rect, glyph: &str, size: f32, col: Color32, hover_tint: bool, c: Pal) -> egui::Response {
    let r = tap(ui, rect, ("ib", glyph, rect.min.x as i32, rect.min.y as i32));
    let p = ui.painter();
    if hover_tint && (r.hovered() || r.is_pointer_button_down_on()) {
        p.circle_filled(rect.center(), rect.width() * 0.5, if r.is_pointer_button_down_on() { c.surf3 } else { c.surf2 });
    }
    paint_icon(p, rect.center(), glyph, size, col);
    r
}

fn toggle_switch(ui: &mut egui::Ui, on: bool, c: Pal, id: &'static str) -> egui::Response {
    let (rect, resp) = ui.allocate_exact_size(Vec2::new(46.0, 26.0), Sense::click());
    let resp = resp.on_hover_cursor(CursorIcon::PointingHand);
    let k = anim_bool(ui.ctx(), id, on, 0.16);
    let p = ui.painter();
    let bg = if on { c.accent } else { c.surf3 };
    p.rect_filled(rect, CornerRadius::same(13), bg);
    let cx = rect.left() + 13.0 + (rect.width() - 26.0) * k;
    p.circle_filled(Pos2::new(cx, rect.center().y), 9.0, if LIGHT.load(Ordering::Relaxed) { Color32::WHITE } else { Color32::from_rgb(18, 18, 20) });
    resp
}

fn draw_lock(app: &mut MobileApp, ui: &mut egui::Ui, screen: Rect, _opacity: f32) {
    let c = pal();
    let light = LIGHT.load(Ordering::Relaxed);
    let w = screen.width();
    let h = screen.height();
    let cx = screen.center().x;
    let now = Instant::now();
    let shake = if let Some(t) = app.shake_until {
        let rem = t.saturating_duration_since(now).as_secs_f32();
        if rem > 0.0 {
            (rem * 46.0).sin() * 13.0 * (rem / 0.45)
        } else {
            0.0
        }
    } else {
        0.0
    };
    let p = ui.painter().clone();
    p.rect_filled(screen, CornerRadius::same(0), c.bg);
    let t = ui.ctx().input(|i| i.time);
    if !light {
        let glow = 0.055 + 0.025 * ((t * 1.3).sin() as f32);
        p.circle_filled(Pos2::new(cx + shake, screen.top() + h * 0.19), w * 0.30, c.accent.gamma_multiply(glow));
    }

    let logo_size = (w * 0.17).clamp(58.0, 82.0);
    let logo_c = Pos2::new(cx + shake, screen.top() + h * 0.19);
    if let Some(tex) = &app.logo_tex {
        let img = egui::Image::new(egui::load::SizedTexture::new(tex.id(), Vec2::splat(logo_size))).corner_radius(22);
        img.paint_at(ui, Rect::from_center_size(logo_c, Vec2::splat(logo_size)));
        if light {
            // soft shadow ring so the dark logo tile sits nicely on white
            p.rect_stroke(Rect::from_center_size(logo_c, Vec2::splat(logo_size)), CornerRadius::same(22), Stroke::new(1.0, c.border), egui::StrokeKind::Outside);
        }
    }
    p.text(Pos2::new(cx + shake, logo_c.y + logo_size * 0.5 + 28.0), Align2::CENTER_CENTER, "OpenStudio", medium(26.0), c.text);
    p.text(Pos2::new(cx + shake, logo_c.y + logo_size * 0.5 + 54.0), Align2::CENTER_CENTER, T(tr("Enter your passcode", "أدخل رمز الدخول")), reg(15.0), c.muted);

    let n = 12usize;
    let gap = (w * 0.045).clamp(13.0, 19.0);
    let total = gap * (n as f32 - 1.0);
    let dy = screen.top() + h * 0.38;
    for i in 0..n {
        let x = cx - total * 0.5 + i as f32 * gap + shake;
        let filled = i < app.code.len();
        if filled {
            let pop = if i + 1 == app.code.len() { 1.25 } else { 1.0 };
            p.circle_filled(Pos2::new(x, dy), 5.2 * pop, c.accent);
        } else {
            p.circle_stroke(Pos2::new(x, dy), 5.2, Stroke::new(1.4, c.border_hi));
        }
    }
    p.text(Pos2::new(cx, dy + 30.0), Align2::CENTER_CENTER, T(tr("12-character passcode · digits 0–9 and the letter i", "رمز من 12 خانة · أرقام 0–9 وحرف i")), reg(12.0), c.dim);

    let key_d = (w * 0.19).clamp(56.0, 76.0);
    let kgap = (w * 0.05).clamp(14.0, 22.0);
    let grid_w = key_d * 3.0 + kgap * 2.0;
    let grid_h = key_d * 4.0 + kgap * 3.0;
    let avail_top = dy + 56.0;
    let avail_bot = screen.bottom() - 46.0;
    let gy = (avail_top + (avail_bot - avail_top - grid_h) * 0.5).max(avail_top);
    let gx = cx - grid_w * 0.5;
    let keys: [(&str, &str); 12] = [
        ("1", "1"), ("2", "2"), ("3", "3"),
        ("4", "4"), ("5", "5"), ("6", "6"),
        ("7", "7"), ("8", "8"), ("9", "9"),
        ("i", "i"), ("0", "0"), ("⌫", "bs"),
    ];
    for (idx, (label, ch)) in keys.iter().enumerate() {
        let col = idx % 3;
        let row = idx / 3;
        let cc = Pos2::new(gx + col as f32 * (key_d + kgap) + key_d * 0.5 + shake, gy + row as f32 * (key_d + kgap) + key_d * 0.5);
        let rect = Rect::from_center_size(cc, Vec2::splat(key_d));
        let key_id = format!("key-{ch}");
        let resp = tap(ui, rect, key_id.clone());
        let pf = press_fx(app, &key_id);
        let down = resp.is_pointer_button_down_on();
        let bg = if down || pf > 0.2 { c.surf3 } else if resp.hovered() { c.surf2 } else { c.surf };
        let r = key_d * 0.5 * (1.0 - 0.06 * pf);
        p.circle_filled(cc, r, bg);
        if *ch == "bs" {
            paint_icon(&p, cc, IC_DELETE, key_d * 0.38, c.text);
        } else {
            p.text(cc, Align2::CENTER_CENTER, *label, reg(key_d * 0.40), c.text);
        }
        if resp.clicked() {
            app.pressed.insert(key_id, Instant::now());
            if *ch == "bs" {
                app.backspace();
            } else if let Some(c0) = label.chars().next() {
                app.press_key(c0);
            }
        }
    }
    p.text(Pos2::new(cx, screen.bottom() - 36.0), Align2::CENTER_CENTER, T(tr("Wi-Fi only · your PC's models · nothing stored in the cloud", "عبر الواي فاي فقط · نماذج حاسوبك · لا شيء يُحفظ في السحابة")), reg(11.5), c.dim);
}

// ------------------------------------------------------------------ chat message rendering
enum AsstAction {
    OpenViewer,
    Retry,
    AskPin,
    ToggleNsfw(bool),
}

fn draw_asst_body(ui: &mut egui::Ui, m: &AsstMsg, chat_idx: usize, item_idx: usize, _logo_tex: &Option<egui::TextureHandle>, col_w: f32, nsfw_unlocked: bool) -> Option<AsstAction> {
    let c = pal();
    let rtl = is_ar();
    let t = ui.ctx().input(|i| i.time);
    let mut action: Option<AsstAction> = None;
    // header
    if rtl {
        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
            ui.spacing_mut().item_spacing.x = 6.0;
            let mtex = model_icon_tex(ui.ctx(), m.model);
            let img = egui::Image::new(egui::load::SizedTexture::new(mtex.id(), Vec2::splat(18.0))).corner_radius(5);
            ui.add(img);
            ui.label(RichText::new("OpenStudio").font(medium(13.0)).color(c.muted));
            ui.label(RichText::new(T(&format!("· {}", MODELS[m.model].1))).font(reg(12.0)).color(c.dim));
        });
    } else {
        ui.horizontal(|ui| {
            ui.spacing_mut().item_spacing.x = 6.0;
            let mtex = model_icon_tex(ui.ctx(), m.model);
            let img = egui::Image::new(egui::load::SizedTexture::new(mtex.id(), Vec2::splat(18.0))).corner_radius(5);
            ui.add(img);
            ui.label(RichText::new("OpenStudio").font(medium(13.0)).color(c.muted));
            ui.label(RichText::new(T(&format!("· {}", MODELS[m.model].1))).font(reg(12.0)).color(c.dim));
        });
    }
    ui.add_space(4.0);
    match &m.state {
        AsstState::Pending { started, stage, prog, eta, step, live } => {
            let secs = started.elapsed().as_secs_f32();
            let _ = (&eta, &step);
            let card_h = 236.0_f32;
            let (rect, _) = ui.allocate_exact_size(Vec2::new(col_w, card_h), Sense::hover());
            let cp = ui.painter_at(rect);
            let rad = CornerRadius::same(22);
            cp.rect_filled(rect, rad, c.surf);
            cp.rect_stroke(rect, rad, Stroke::new(1.0, c.border), egui::StrokeKind::Inside);
            // ---- living dot matrix: orbiting plasma lobes, expanding ripple, shimmer sweep and per-dot twinkle ----
            let tt = t as f32;
            let sp = 11.5_f32;
            let mx = 16.0_f32;
            let top_pad = 52.0_f32;
            let bot_pad = 66.0_f32;
            let cols = (((rect.width() - mx * 2.0) / sp).floor() as i32).max(1);
            let rows = (((rect.height() - top_pad - bot_pad) / sp).floor() as i32).max(1);
            let used_w = (cols as f32 - 1.0) * sp;
            let used_h = (rows as f32 - 1.0) * sp;
            let gx0 = rect.center().x - used_w * 0.5;
            let gy0 = rect.top() + top_pad + ((rect.height() - top_pad - bot_pad) - used_h) * 0.5;
            let midx = gx0 + used_w * 0.5;
            let midy = gy0 + used_h * 0.5;
            let ang = tt * 0.82 + 0.35 * (tt * 0.37).sin();
            let sep = 0.72 + 0.28 * (tt * 0.53).sin();
            let orb_rx = used_w * 0.215;
            let orb_ry = used_h * 0.235;
            let c1x = midx + orb_rx * sep * ang.cos();
            let c1y = midy + orb_ry * sep * ang.sin();
            let a2 = ang + 0.65 + 0.25 * (tt * 0.41).cos();
            let c2x = midx - orb_rx * sep * a2.cos();
            let c2y = midy - orb_ry * sep * a2.sin();
            let c3x = midx + used_w * 0.36 * (tt * 0.95 + 0.6).sin();
            let c3y = midy + used_h * 0.32 * (tt * 1.3 + 1.7).cos();
            let s1 = 29.0_f32 * (0.92 + 0.16 * (tt * 1.15).sin());
            let s2 = 25.0_f32 * (0.92 + 0.16 * (tt * 1.25 + 1.3).sin());
            let s3 = 13.0_f32 * (0.9 + 0.2 * (tt * 1.7 + 0.4).sin());
            let sig1 = 2.0 * s1 * s1;
            let sig2 = 2.0 * s2 * s2;
            let sig3 = 2.0 * s3 * s3;
            let max_r = used_w.max(used_h) * 0.60;
            let ph = (tt * 0.44) % 1.0;
            let ring_r = ph * max_r;
            let ring_w = max_r * 0.15 * (0.55 + 0.45 * (1.0 - ph));
            let ring_amp = (1.0 - ph) * 0.30;
            let sw = ((tt * 0.21) % 1.55) - 0.28;
            let bright = if *live { 1.0_f32 } else { 0.55_f32 };
            let light = LIGHT.load(Ordering::Relaxed);
            let base_dot = if light { Color32::from_rgb(203, 205, 211) } else { Color32::from_rgb(64, 66, 74) };
            let accent = c.accent;
            let hot = if light { Color32::from_rgb(176, 84, 4) } else { Color32::from_rgb(255, 236, 202) };
            let glow_a = if light { 0.10_f32 } else { 0.14_f32 };
            let r0 = 1.15_f32;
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
                    let pos = Pos2::new(px, py);
                    if e > 0.06 {
                        if e > 0.38 {
                            let ga = ((e - 0.38) / 0.62).clamp(0.0, 1.0) * glow_a;
                            cp.circle_filled(pos, r0 + 1.85 * e.powf(0.8) + 3.0, Color32::from_rgba_unmultiplied(accent.r(), accent.g(), accent.b(), (ga * 255.0) as u8));
                        }
                        let warm = lerp_color(base_dot, accent, (e * 1.75).clamp(0.0, 1.0));
                        let col = if e > 0.62 { lerp_color(warm, hot, ((e - 0.62) / 0.5).clamp(0.0, 1.0)) } else { warm };
                        cp.circle_filled(pos, r0 + 1.8 * e.powf(0.78), col);
                    } else {
                        let b = 0.80 + 0.20 * (tt * 1.7 + hsh * 6.2831).sin();
                        cp.circle_filled(pos, r0, base_dot.gamma_multiply(b));
                    }
                }
            }
            // title (top, reading-start side)
            let title = T(tr("Creating image…", "جارٍ إنشاء الصورة…"));
            let tfont = medium(15.5);
            let ty = rect.top() + 24.0;
            if rtl {
                cp.text(Pos2::new(rect.right() - 18.0, ty), Align2::RIGHT_CENTER, title, tfont, c.text);
            } else {
                cp.text(Pos2::new(rect.left() + 18.0, ty), Align2::LEFT_CENTER, title, tfont, c.text);
            }
            // bottom reading-start: elapsed / step
            let detail: String = if *live && stage == "sampling" && step.1 > 0 {
                if is_ar() { T(&format!("خطوة {}/{} · {:.0} ث", step.0, step.1, secs)) } else { format!("step {}/{} · {:.0}s", step.0, step.1, secs) }
            } else if is_ar() {
                format!("{:.0} ث", secs)
            } else {
                format!("{:.0}s", secs)
            };
            let dy = rect.bottom() - 32.0;
            if rtl {
                cp.text(Pos2::new(rect.right() - 18.0, dy), Align2::RIGHT_CENTER, detail, reg(11.5), c.dim);
            } else {
                cp.text(Pos2::new(rect.left() + 18.0, dy), Align2::LEFT_CENTER, detail, reg(11.5), c.dim);
            }
            // opposite bottom side: percent capsule
            let disp = if *live && *prog > 0.0 {
                prog.clamp(0.0, 1.0)
            } else {
                let est = if stage == "loading model" { 75.0_f32 } else { 45.0_f32 };
                (secs / est).clamp(0.02, 0.95)
            };
            let pct_txt = format!("{:.0}%", disp * 100.0);
            let pfont = medium(13.0);
            let pw = ui.fonts_mut(|f| f.layout_no_wrap(pct_txt.clone(), pfont.clone(), c.accent).size().x) + 28.0;
            let cw = pw.max(56.0);
            let cap = if rtl {
                Rect::from_min_size(Pos2::new(rect.left() + 18.0, rect.bottom() - 32.0 - 16.0), Vec2::new(cw, 32.0))
            } else {
                Rect::from_min_size(Pos2::new(rect.right() - 18.0 - cw, rect.bottom() - 32.0 - 16.0), Vec2::new(cw, 32.0))
            };
            cp.rect_filled(cap, CornerRadius::same(16), c.surf2);
            cp.rect_stroke(cap, CornerRadius::same(16), Stroke::new(1.0, c.border), egui::StrokeKind::Inside);
            cp.text(cap.center(), Align2::CENTER_CENTER, pct_txt, pfont, c.accent);
        }
        AsstState::Done { tex, w: iw, h: ih, secs, path, nsfw } => {
            // restored-from-disk images have no texture yet: decoded lazily from the library file
            let live_tex: Option<egui::TextureHandle> = tex.clone().or_else(|| path.as_ref().and_then(|p| chat_tex_get(ui.ctx(), p)));
            let aspect = *ih as f32 / (*iw).max(1) as f32;
            let mut dw = col_w.min(560.0);
            let mut dh = dw * aspect;
            if dh > 430.0 {
                dh = 430.0;
                dw = dh / aspect.max(0.01);
            }
            let size = Vec2::new(dw, dh);
            let item_nsfw = *nsfw;
            let locked = item_nsfw && !nsfw_unlocked;
            let draw_block = |ui: &mut egui::Ui, action: &mut Option<AsstAction>| {
                let (rect, _) = ui.allocate_exact_size(size, Sense::hover());
                let pop = anim_bool(ui.ctx(), ("imgpop", chat_idx, item_idx), true, 0.30);
                let sc = 0.94 + 0.06 * ease_out(pop);
                let draw_rect = Rect::from_center_size(rect.center(), size * sc);
                if locked {
                    let p = ui.painter().clone();
                    let pulse = 0.82 + 0.18 * ((ui.input(|i| i.time) * 2.0).sin() as f32).abs();
                    p.rect_filled(draw_rect, CornerRadius::same(18), c.surf);
                    p.rect_stroke(draw_rect, CornerRadius::same(18), Stroke::new(1.0, c.border), egui::StrokeKind::Inside);
                    paint_icon(&p, Pos2::new(draw_rect.center().x, draw_rect.center().y - 16.0), IC_LOCK, 30.0, c.muted.gamma_multiply(pulse));
                    p.text(Pos2::new(draw_rect.center().x, draw_rect.center().y + 24.0), Align2::CENTER_CENTER, T(tr("NSFW · locked", "NSFW · مقفل")), medium(14.5), c.text);
                    p.text(Pos2::new(draw_rect.center().x, draw_rect.center().y + 46.0), Align2::CENTER_CENTER, T(tr("tap to enter the secret code", "اضغط لإدخال الرمز السري")), reg(11.5), c.dim);
                    let r = tap(ui, draw_rect, ("nsfwcard", chat_idx, item_idx));
                    if r.clicked() {
                        *action = Some(AsstAction::AskPin);
                    }
                } else {
                    if let Some(tx) = &live_tex {
                        let img = egui::Image::new(egui::load::SizedTexture::new(tx.id(), draw_rect.size())).corner_radius(18);
                        img.paint_at(ui, draw_rect);
                    } else {
                        // image still decoding (or missing): soft placeholder while it loads
                        let pl = ui.painter().clone();
                        pl.rect_filled(draw_rect, CornerRadius::same(18), c.surf);
                        let pulse = 0.45 + 0.35 * ((ui.input(|i| i.time) * 2.2).sin() as f32).abs();
                        paint_icon(&pl, draw_rect.center(), IC_IMAGE, 30.0, c.dim.gamma_multiply(pulse));
                    }
                    ui.painter().rect_stroke(draw_rect, CornerRadius::same(18), Stroke::new(1.0, c.border), egui::StrokeKind::Inside);
                    let img_r = tap(ui, draw_rect, ("imgtap", chat_idx, item_idx));
                    let chip = Rect::from_min_size(Pos2::new(draw_rect.right() - 72.0, draw_rect.top() + 8.0), Vec2::new(64.0, 26.0));
                    let cr = tap(ui, chip, ("nsfwchip", chat_idx, item_idx));
                    let p = ui.painter();
                    p.rect_filled(chip, CornerRadius::same(13), Color32::from_rgba_unmultiplied(10, 10, 12, 205));
                    let chip_fg = if item_nsfw { c.accent } else { Color32::from_rgb(228, 228, 232) };
                    p.rect_stroke(chip, CornerRadius::same(13), Stroke::new(1.0, if item_nsfw { c.accent } else { Color32::from_rgba_unmultiplied(255, 255, 255, 46) }), egui::StrokeKind::Inside);
                    paint_icon(p, Pos2::new(chip.left() + 15.0, chip.center().y), IC_LOCK, 11.0, chip_fg);
                    let lbl = if item_nsfw { T("NSFW ✓") } else { "NSFW".to_string() };
                    p.text(Pos2::new(chip.left() + 25.0, chip.center().y), Align2::LEFT_CENTER, lbl, medium(10.0), chip_fg);
                    if cr.clicked() {
                        *action = Some(AsstAction::ToggleNsfw(!item_nsfw));
                    } else if img_r.clicked() {
                        *action = Some(AsstAction::OpenViewer);
                    }
                }
            };
            if rtl {
                ui.with_layout(egui::Layout::right_to_left(egui::Align::TOP), |ui| {
                    draw_block(ui, &mut action);
                });
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    ui.label(RichText::new(T(&caption_done(*iw, *ih, *secs))).font(reg(11.5)).color(c.dim));
                });
            } else {
                draw_block(ui, &mut action);
                ui.add_space(6.0);
                ui.label(RichText::new(T(&caption_done(*iw, *ih, *secs))).font(reg(11.5)).color(c.dim));
            }
        }
        AsstState::Failed { err, busy } => {
            Frame::default()
                .fill(c.err_bg)
                .stroke(Stroke::new(1.0, c.err_border))
                .corner_radius(18)
                .inner_margin(Margin::same(14))
                .show(ui, |ui| {
                    ui.set_width(col_w - 28.0);
                    let heading = if *busy { msg("PC is busy right now", "الحاسوب مشغول الآن") } else { msg("Couldn't create this image", "تعذّر إنشاء هذه الصورة") };
                    let body = if *busy { msg("The PC is busy generating another image right now.", "الحاسوب مشغول بإنشاء صورة أخرى الآن.") } else { T(err) };
                    if rtl {
                        ui.with_layout(egui::Layout::top_down(egui::Align::Max), |ui| {
                            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                                ui.label(RichText::new(IC_ALERT).font(ifont(15.0)).color(if *busy { c.amber } else { c.red }));
                                ui.label(RichText::new(T(&heading)).font(medium(15.0)).color(c.text));
                            });
                            ui.add_space(2.0);
                            ui.label(RichText::new(body.clone()).font(reg(13.5)).color(c.muted));
                            ui.add_space(8.0);
                            let bw = 118.0;
                            let (rect, resp) = ui.allocate_exact_size(Vec2::new(bw, 34.0), Sense::click());
                            let hovered = resp.hovered();
                            ui.painter().rect_filled(rect, CornerRadius::same(17), if hovered { c.surf3 } else { c.surf2 });
                            paint_icon(ui.painter(), Pos2::new(rect.right() - 20.0, rect.center().y), IC_REFRESH, 13.0, c.text);
                            ui.painter().text(Pos2::new(rect.right() - 32.0, rect.center().y), Align2::RIGHT_CENTER, T(tr("Try again", "إعادة المحاولة")), reg(13.0), c.text);
                            if resp.on_hover_cursor(CursorIcon::PointingHand).clicked() {
                                action = Some(AsstAction::Retry);
                            }
                        });
                    } else {
                        ui.horizontal(|ui| {
                            ui.label(RichText::new(IC_ALERT).font(ifont(15.0)).color(if *busy { c.amber } else { c.red }));
                            ui.label(RichText::new(heading).font(medium(15.0)).color(c.text));
                        });
                        ui.add_space(2.0);
                        ui.label(RichText::new(body).font(reg(13.5)).color(c.muted));
                        ui.add_space(8.0);
                        let bw = 118.0;
                        let (rect, resp) = ui.allocate_exact_size(Vec2::new(bw, 34.0), Sense::click());
                        let hovered = resp.hovered();
                        ui.painter().rect_filled(rect, CornerRadius::same(17), if hovered { c.surf3 } else { c.surf2 });
                        paint_icon(ui.painter(), Pos2::new(rect.left() + 20.0, rect.center().y), IC_REFRESH, 13.0, c.text);
                        ui.painter().text(Pos2::new(rect.left() + 32.0, rect.center().y), Align2::LEFT_CENTER, "Try again", reg(13.0), c.text);
                        if resp.on_hover_cursor(CursorIcon::PointingHand).clicked() {
                            action = Some(AsstAction::Retry);
                        }
                    }
                });
        }
    }
    action
}

fn caption_done(w: u32, h: u32, secs: f32) -> String {
    if is_ar() {
        format!("{w}×{h} · {secs:.1} ث على الحاسوب · اضغط للعرض")
    } else {
        format!("{w}×{h} · {secs:.1}s on PC · tap to view")
    }
}

// ------------------------------------------------------------------ in-app keyboard + custom text field
const KB_H: f32 = 229.0;
const IC_RETURN: &str = "\u{e0a1}";

fn kb_rows(layout: u8) -> Vec<Vec<(&'static str, f32)>> {
    match layout {
        1 => vec![
            vec![("ج", 1.0), ("ح", 1.0), ("خ", 1.0), ("ه", 1.0), ("ع", 1.0), ("غ", 1.0), ("ف", 1.0), ("ق", 1.0), ("ث", 1.0), ("ص", 1.0), ("ض", 1.0)],
            vec![("ط", 1.0), ("ك", 1.0), ("م", 1.0), ("ن", 1.0), ("ت", 1.0), ("ا", 1.0), ("ل", 1.0), ("ب", 1.0), ("ي", 1.0), ("س", 1.0), ("ش", 1.0)],
            vec![("back", 1.4), ("ذ", 1.0), ("ئ", 1.0), ("ء", 1.0), ("ؤ", 1.0), ("ر", 1.0), ("ى", 1.0), ("ة", 1.0), ("و", 1.0), ("ز", 1.0), ("ظ", 1.0)],
            vec![("enter", 1.5), (".", 1.0), ("space", 4.0), ("lang", 1.25), ("sym", 1.4)],
        ],
        2 => vec![
            vec![("1", 1.0), ("2", 1.0), ("3", 1.0), ("4", 1.0), ("5", 1.0), ("6", 1.0), ("7", 1.0), ("8", 1.0), ("9", 1.0), ("0", 1.0)],
            vec![("-", 1.0), ("_", 1.0), (":", 1.0), (";", 1.0), ("(", 1.0), (")", 1.0), ("/", 1.0), ("@", 1.0), ("&", 1.0), ("\"", 1.0)],
            vec![(".", 1.0), (",", 1.0), ("?", 1.0), ("!", 1.0), ("'", 1.0), ("#", 1.0), ("+", 1.0), ("=", 1.0), ("back", 1.4)],
            vec![("sym", 1.4), ("lang", 1.25), ("space", 4.0), ("enter", 1.5)],
        ],
        _ => vec![
            vec![("q", 1.0), ("w", 1.0), ("e", 1.0), ("r", 1.0), ("t", 1.0), ("y", 1.0), ("u", 1.0), ("i", 1.0), ("o", 1.0), ("p", 1.0)],
            vec![("a", 1.0), ("s", 1.0), ("d", 1.0), ("f", 1.0), ("g", 1.0), ("h", 1.0), ("j", 1.0), ("k", 1.0), ("l", 1.0)],
            vec![("shift", 1.4), ("z", 1.0), ("x", 1.0), ("c", 1.0), ("v", 1.0), ("b", 1.0), ("n", 1.0), ("m", 1.0), ("back", 1.4)],
            vec![("sym", 1.4), ("lang", 1.25), ("space", 4.0), (".", 1.0), ("enter", 1.5)],
        ],
    }
}

fn kb_key_visual(key: &str, layout: u8, shift: bool) -> (u8, String) {
    match key {
        "shift" => (1, String::new()),
        "back" => (2, String::new()),
        "enter" => (3, String::new()),
        "space" => (4, String::new()),
        "sym" => (0, if layout == 2 { "ABC".to_string() } else { "123".to_string() }),
        "lang" => (0, if layout == 0 { "ع".to_string() } else if layout == 1 { "EN".to_string() } else if is_ar() { "EN".to_string() } else { "ع".to_string() }),
        other => {
            let mut s = other.to_string();
            if layout == 0 && shift {
                s = s.to_ascii_uppercase();
            }
            (0, s)
        }
    }
}

fn draw_keyboard(app: &mut MobileApp, ctx: &egui::Context, screen: Rect, safe_bottom: f32) {
    if !app.kb_open || app.locked {
        return;
    }
    let c = pal();
    let light = LIGHT.load(Ordering::Relaxed);
    let w = screen.width();
    let h = screen.height();
    let top = screen.bottom() - safe_bottom - KB_H;
    egui::Area::new(egui::Id::new("kb_area")).order(egui::Order::Foreground).fixed_pos(Pos2::ZERO).show(ctx, |ui| {
        let (full, _) = ui.allocate_exact_size(screen.size(), Sense::hover());
        let origin = full.min;
        let p = ui.painter().clone();
        let bg = if light { Color32::from_rgb(208, 209, 215) } else { Color32::from_rgb(22, 22, 25) };
        let rect = Rect::from_min_max(Pos2::new(origin.x, origin.y + top), Pos2::new(origin.x + w, origin.y + h));
        p.rect_filled(rect, CornerRadius::same(0), bg);
        p.line_segment([rect.left_top(), rect.right_top()], Stroke::new(1.0, if light { Color32::from_rgb(188, 189, 197) } else { Color32::from_rgb(40, 40, 44) }));
        // top strip: drag/hide the keyboard
        let strip = Rect::from_min_size(rect.left_top(), Vec2::new(w, 32.0));
        let sr = tap(ui, strip, "kb_hide");
        paint_icon(&p, Pos2::new(rect.center().x, strip.center().y - 2.0), IC_CHEVRON_DOWN, 16.0, if light { Color32::from_rgb(70, 70, 78) } else { c.muted });
        if sr.clicked() {
            app.kb_open = false;
            app.kb_target_ip = false;
            return;
        }
        let key_text = if light { Color32::from_rgb(13, 13, 15) } else { Color32::from_rgb(236, 236, 238) };
        let rows = kb_rows(app.kb_layout);
        let pad = 4.0_f32;
        let gap = 5.0_f32;
        let row_h = 42.0_f32;
        let row_gap = 7.0_f32;
        let mut y = rect.top() + 32.0;
        for (ri, row) in rows.iter().enumerate() {
            let units: f32 = row.iter().map(|(_, u)| *u).sum();
            let avail = w - pad * 2.0 - gap * (row.len() as f32 - 1.0);
            let unit_w = avail / units;
            let mut x = origin.x + pad;
            for (ki, (key, ku)) in row.iter().enumerate() {
                let kw = unit_w * *ku;
                let krect = Rect::from_min_size(Pos2::new(x, y), Vec2::new(kw, row_h));
                let resp = tap(ui, krect, ("kbkey", app.kb_layout, ri, ki));
                let down = resp.is_pointer_button_down_on();
                let (kind, label) = kb_key_visual(key, app.kb_layout, app.kb_shift);
                let is_special = *ku > 1.05;
                let bgk = if down {
                    if light { Color32::from_rgb(170, 172, 182) } else { Color32::from_rgb(86, 86, 94) }
                } else if is_special {
                    if light { Color32::from_rgb(184, 185, 194) } else { Color32::from_rgb(40, 40, 44) }
                } else if light { Color32::WHITE } else { Color32::from_rgb(58, 58, 63) };
                p.rect_filled(krect, CornerRadius::same(8), bgk);
                if light {
                    // subtle bottom edge to mimic key depth
                    p.line_segment([Pos2::new(krect.left() + 6.0, krect.bottom() - 0.5), Pos2::new(krect.right() - 6.0, krect.bottom() - 0.5)], Stroke::new(1.0, Color32::from_rgb(180, 181, 190)));
                }
                let kc = krect.center();
                match kind {
                    1 => paint_icon(&p, kc, IC_CHEVRON_DOWN, 17.0, c.text), // unused placeholder
                    2 => paint_icon(&p, kc, IC_DELETE, 20.0, key_text),
                    3 => paint_icon(&p, kc, IC_RETURN, 21.0, key_text),
                    4 => {}
                    _ => {
                        let fs = if app.kb_layout == 1 { 22.0 } else if label.len() > 2 { 14.0 } else { 19.0 };
                        let font = if app.kb_layout == 1 { reg(fs) } else { reg(fs) };
                        p.text(kc, Align2::CENTER_CENTER, label, font, key_text);
                    }
                }
                if *key == "shift" {
                    let col = if app.kb_shift { c.accent } else { key_text };
                    paint_icon(&p, kc, IC_ARROW_UP, 19.0, col);
                }
                if resp.clicked() {
                    app.kb_press(key, ctx);
                    return;
                }
                x += kw + gap;
            }
            y += row_h + row_gap;
        }
    });
}

/// Draw a text field manually (Arabic shaping/RTL aware) — used on Android instead of egui TextEdit
/// so the system IME never pops up over the UI.
fn draw_custom_field(ui: &egui::Ui, rect: Rect, text: &str, hint: &str, rtl: bool, active: bool, c: Pal, t: f64, font_size: f32) {
    let p = ui.painter().with_clip_rect(rect);
    let font = reg(font_size);
    if text.is_empty() {
        let h = T(hint);
        let gal = ui.fonts_mut(|f| f.layout_no_wrap(h, font.clone(), c.muted));
        let x = if rtl { rect.right() - gal.size().x } else { rect.left() };
        p.galley(Pos2::new(x, rect.top() + 2.0), gal, c.muted);
        if active && ((t * 1.3) as i64) % 2 == 0 {
            let cx = if rtl { (x - 3.0).max(rect.left()) } else { rect.left() + 1.0 };
            p.rect_filled(Rect::from_min_size(Pos2::new(cx, rect.top() + 4.0), Vec2::new(2.0, font_size + 2.0)), CornerRadius::same(1), c.accent);
        }
        return;
    }
    // keep the tail of very long text visible
    let count = text.chars().count();
    let tail: &str = if count > 160 {
        let idx = text.char_indices().nth(count - 160).map(|(i, _)| i).unwrap_or(0);
        &text[idx..]
    } else {
        text
    };
    let disp = vis(tail, rtl);
    let mut gal = ui.fonts_mut(|f| f.layout_no_wrap(disp.clone(), font.clone(), c.text));
    if gal.size().x > rect.width() {
        // crop leading characters until it fits
        let chars: Vec<char> = disp.chars().collect();
        let mut start = 1usize;
        loop {
            let idx = start.min(chars.len().saturating_sub(1));
            let s: String = chars[idx..].iter().collect();
            let g2 = ui.fonts_mut(|f| f.layout_no_wrap(s, font.clone(), c.text));
            if g2.size().x <= rect.width() || start + 1 >= chars.len() {
                gal = g2;
                break;
            }
            start += 1;
        }
    }
    let x = if rtl { rect.right() - gal.size().x } else { rect.left() };
    let pos = Pos2::new(x, rect.top() + 2.0);
    let gw = gal.size().x;
    p.galley(pos, gal, c.text);
    if active && ((t * 1.3) as i64) % 2 == 0 {
        let cx = if rtl { (x - 3.0).max(rect.left()) } else { (x + gw + 3.0).min(rect.right() - 1.5) };
        p.rect_filled(Rect::from_min_size(Pos2::new(cx, rect.top() + 4.0), Vec2::new(2.0, font_size + 2.0)), CornerRadius::same(1), c.accent);
    }
}

// ------------------------------------------------------------------ main chat screen
fn draw_main(app: &mut MobileApp, ui: &mut egui::Ui, screen: Rect, safe_top: f32, safe_bottom: f32, ime: f32) {
    let c = pal();
    let rtl = is_ar();
    let light = LIGHT.load(Ordering::Relaxed);
    let t = ui.ctx().input(|i| i.time);
    let w = screen.width();
    let top = screen.top() + safe_top;
    let topbar_h = 54.0;
    let p = ui.painter().clone();
    p.rect_filled(screen, CornerRadius::same(0), c.bg);

    // ---- top bar (mirrored in RTL) ----
    let menu_rect = Rect::from_center_size(Pos2::new(if rtl { screen.right() - 30.0 } else { screen.left() + 30.0 }, top + topbar_h * 0.5), Vec2::splat(42.0));
    if icon_btn(ui, menu_rect, IC_MENU, 21.0, c.text, true, c).clicked() {
        app.sidebar_open = true;
        app.close_ime();
    }
    let top_title = if app.col_open {
        T(tr("Colisiumos", "كوليسيوموس"))
    } else if app.library_open {
        T(tr("Library", "المكتبة"))
    } else {
        let tt = app.chats.get(app.active).map(|c| c.title.clone()).unwrap_or_default();
        if tt.is_empty() || tt == "New chat" {
            "OpenStudio".to_string()
        } else {
            T(&truncate_chars(&tt, 26))
        }
    };
    p.text(Pos2::new(screen.center().x, top + topbar_h * 0.5), Align2::CENTER_CENTER, top_title, medium(18.0), c.text);
    let new_rect = Rect::from_center_size(Pos2::new(if rtl { screen.left() + 30.0 } else { screen.right() - 30.0 }, top + topbar_h * 0.5), Vec2::splat(42.0));
    if icon_btn(ui, new_rect, IC_SQUARE_PEN, 20.0, c.text, true, c).clicked() {
        app.new_chat();
    }

    if app.col_open {
        draw_col(app, ui, screen, top + topbar_h + 2.0, safe_bottom, t);
        return;
    }
    if app.library_open {
        draw_library(app, ui, screen, top + topbar_h + 2.0, safe_bottom, t);
        return;
    }

    // ---- connection card (only when something needs attention; tap → settings) ----
    let mut chat_top = top + topbar_h + 4.0;
    let status: Option<(String, String, Color32, &'static str)> = if !app.conn.online {
        Some((
            msg("Searching for your PC on Wi-Fi…", "جارٍ البحث عن حاسوبك على الواي فاي…"),
            msg("Keep OpenStudio open on the PC · tap to check the connection", "أبقِ OpenStudio مفتوحًا على الحاسوب · اضغط لمراجعة الاتصال"),
            c.amber,
            "wifi",
        ))
    } else if !app.conn.comfy_up {
        Some((
            msg("PC found · loading models…", "تم العثور على الحاسوب · تحميل النماذج…"),
            format!("{}:{} · ComfyUI is starting on the PC", app.conn.ip, app.conn.port),
            c.amber,
            "load",
        ))
    } else if app.conn.busy && app.pending.is_none() {
        Some((
            msg("PC is busy with another job", "الحاسوب مشغول بمهمة أخرى"),
            msg("Tap to open the connection panel", "اضغط لفتح لوحة الاتصال"),
            c.amber,
            "load",
        ))
    } else {
        None
    };
    if let Some((title, sub, col, kind)) = status {
        let tf = medium(13.5);
        let sf = reg(11.0);
        let tw = ui.fonts_mut(|f| f.layout_no_wrap(T(&title), tf.clone(), c.text).size().x);
        let sw = ui.fonts_mut(|f| f.layout_no_wrap(T(&sub), sf.clone(), c.muted).size().x);
        let tw_max = tw.max(sw).min(w - 120.0);
        let cw = tw_max + 92.0;
        let card = Rect::from_center_size(Pos2::new(screen.center().x, chat_top + 24.0), Vec2::new(cw, 50.0));
        let presp = tap(ui, card, "connpill");
        p.rect_filled(card, CornerRadius::same(20), c.surf);
        p.rect_stroke(card, CornerRadius::same(20), Stroke::new(1.0, if presp.hovered() { c.border_hi } else { c.border }), egui::StrokeKind::Inside);
        let pulse = 0.55 + 0.45 * ((t * 2.8).sin() as f32).abs();
        let ic = Pos2::new(if rtl { card.right() - 32.0 } else { card.left() + 32.0 }, card.center().y);
        p.circle_filled(ic, 17.0, col.gamma_multiply(0.14));
        if kind == "wifi" {
            paint_wifi(&p, Pos2::new(ic.x, ic.y - 1.0), 9.0, col.gamma_multiply(pulse));
        } else {
            paint_icon(&p, ic, IC_LOADER, 15.0, col.gamma_multiply(pulse));
        }
        let tx = if rtl { ic.x - 26.0 } else { ic.x + 26.0 };
        let tal = if rtl { Align2::RIGHT_CENTER } else { Align2::LEFT_CENTER };
        let clip = if rtl {
            Rect::from_min_max(Pos2::new(card.left() + 28.0, card.top() + 2.0), Pos2::new(tx, card.bottom() - 2.0))
        } else {
            Rect::from_min_max(Pos2::new(tx, card.top() + 2.0), Pos2::new(card.right() - 28.0, card.bottom() - 2.0))
        };
        let cp = p.with_clip_rect(clip);
        cp.text(Pos2::new(tx, card.top() + 17.0), tal, T(&title), tf, c.text);
        cp.text(Pos2::new(tx, card.top() + 35.0), tal, T(&sub), sf, c.muted);
        let chx = if rtl { card.left() + 20.0 } else { card.right() - 20.0 };
        let dir = if rtl { -1.0_f32 } else { 1.0_f32 };
        p.line_segment([Pos2::new(chx - 2.5 * dir, card.center().y - 5.0), Pos2::new(chx + 2.5 * dir, card.center().y)], Stroke::new(1.6, c.muted));
        p.line_segment([Pos2::new(chx + 2.5 * dir, card.center().y), Pos2::new(chx - 2.5 * dir, card.center().y + 5.0)], Stroke::new(1.6, c.muted));
        if presp.clicked() {
            app.open_settings(ui.ctx());
        }
        chat_top += 56.0;
    }

    // ---- layout (composer floats right above the system keyboard using its real height) ----
    let margin_x = 14.0_f32;
    let col_w = w - margin_x * 2.0;
    let kb_down = ime > 1.0;
    let box_h = composer_box_height(ui, app, w - 20.0, rtl);
    let comp_bottom = screen.bottom() - if kb_down { ime + 6.0 } else { safe_bottom };
    let comp_top = comp_bottom - box_h;
    // tapping anywhere outside the composer dismisses the keyboard (and the selection menu with it)
    if app.kb_open && !app.kb_target_ip && !app.kb_target_rename && !app.rename_open {
        let pressed_out = ui.input(|i| {
            i.pointer.any_pressed()
                && i.pointer
                    .interact_pos()
                    .or(i.pointer.latest_pos())
                    .map(|p| p.y < comp_top - 8.0 || p.y > comp_bottom + 2.0)
                    .unwrap_or(false)
        });
        if pressed_out
            && !app.field_menu
            && app.sheet == SheetKind::None
            && !app.sidebar_open
            && app.viewer.is_none()
            && app.lib_viewer.is_none()
            && app.col_viewer.is_none()
            && !app.pin_open
            && app.chat_menu.is_none()
        {
            app.close_ime();
        }
    }
    let chat_rect = Rect::from_min_max(Pos2::new(screen.left(), chat_top), Pos2::new(screen.right(), comp_top - 2.0));
    let keyboard_open = kb_down || app.kb_open;

    // ---- chat / empty state ----
    let chat_idx = app.active;
    let empty = app.chats.get(chat_idx).map(|c| c.items.is_empty()).unwrap_or(true);
    if empty {
        // Classic empty state: title, subtitle and the three prompt suggestion pills.
        // They stay visible even while the keyboard is open (compact layout) so the
        // suggestions can be tapped at any time.
        let kb = keyboard_open || chat_rect.height() < 330.0;
        let head_size: f32 = if kb { 20.0 } else { 24.0 };
        let sub_size: f32 = if kb { 12.5 } else { 14.5 };
        let chip_h: f32 = if kb { 32.0 } else { 36.0 };
        let chip_step: f32 = if kb { 38.0 } else { 44.0 };
        let gap_sub: f32 = if kb { 16.0 } else { 24.0 };
        let gap_head: f32 = 6.0;
        let block_h = head_size + gap_head + sub_size + gap_sub + 2.0 * chip_step + chip_h;
        let top = (chat_rect.center().y - block_h * 0.5).max(chat_rect.top() + 4.0);
        let head_y = top + head_size * 0.5;
        let sub_y = top + head_size + gap_head + sub_size * 0.5;
        let chip_y0 = top + head_size + gap_head + sub_size + gap_sub + chip_h * 0.5;
        p.text(Pos2::new(screen.center().x, head_y), Align2::CENTER_CENTER, T(tr("What do you want to create?", "ما الذي تريد إنشاءه؟")), medium(head_size), c.text);
        p.text(Pos2::new(screen.center().x, sub_y), Align2::CENTER_CENTER, T(tr("Describe anything — your PC paints it locally", "اكتب أي فكرة — وحاسوبك يرسمها محليًا")), reg(sub_size), c.muted);
        let chips: Vec<String> = if app.suggestions.len() >= 3 { app.suggestions.clone() } else { default_suggestions_m() };
        for (i, ch) in chips.iter().take(3).enumerate() {
            let font = reg(if kb { 12.5 } else { 13.5 });
            let chip_pad = if kb { 30.0 } else { 36.0 };
            let max_tw = (col_w - chip_pad).max(60.0);
            let (shown_txt, tw) = fit_chip_label(ui, ch, &font, c.text, max_tw);
            let chip_w = (tw + chip_pad).min(col_w);
            let rect = Rect::from_center_size(Pos2::new(screen.center().x, chip_y0 + i as f32 * chip_step), Vec2::new(chip_w, chip_h));
            let resp = tap(ui, rect, ("sugg", i));
            let hv = resp.hovered() || resp.is_pointer_button_down_on();
            p.rect_filled(rect, CornerRadius::same((chip_h * 0.5) as u8), if hv { c.surf3 } else { c.surf });
            p.rect_stroke(rect, CornerRadius::same((chip_h * 0.5) as u8), Stroke::new(1.0, c.border), egui::StrokeKind::Inside);
            let tp = p.with_clip_rect(rect.shrink2(Vec2::new(6.0, 0.0)));
            tp.text(rect.center(), Align2::CENTER_CENTER, shown_txt, font, c.text);
            if resp.clicked() {
                app.input = ch.clone();
                #[cfg(target_os = "android")]
                app.open_ime(false);
            }
        }
    } else {
        let mut open_viewer: Option<(usize, usize)> = None;
        let mut retry_req: Option<(usize, usize)> = None;
        let mut ask_pin = false;
        let mut nsfw_toggle: Option<(usize, usize, bool)> = None;
        ui.scope_builder(egui::UiBuilder::new().max_rect(chat_rect), |ui| {
            egui::ScrollArea::vertical()
                .id_salt(("chatscroll", chat_idx))
                .auto_shrink([false, false])
                .stick_to_bottom(true)
                .show(ui, |ui| {
                    ui.add_space(10.0);
                    let items_len = app.chats.get(chat_idx).map(|c| c.items.len()).unwrap_or(0);
                    for i in 0..items_len {
                        let appear = anim_bool(ui.ctx(), ("ap", chat_idx, i), true, 0.26);
                        let fade = appear < 0.999;
                        let alpha = 0.05 + 0.95 * ease_out(appear);
                        let slide = if fade { (1.0 - ease_out(appear)) * 16.0 } else { 0.0 };
                        ui.scope(|ui| {
                            if fade {
                                ui.multiply_opacity(alpha);
                            }
                            ui.horizontal(|ui| {
                                ui.add_space(margin_x);
                                ui.vertical(|ui| {
                                    ui.add_space(slide);
                                    ui.set_width(col_w);
                                    let Some(chat) = app.chats.get(chat_idx) else { return };
                                    match &chat.items[i] {
                                        Item::User(text) => {
                                            draw_user_bubble(ui, text, col_w, rtl, c);
                                        }
                                        Item::Asst(m) => {
                                            let unlocked = app.nsfw_unlocked;
                                            if rtl {
                                                ui.with_layout(egui::Layout::top_down(egui::Align::Max), |ui| {
                                                    if let Some(a) = draw_asst_body(ui, m, chat_idx, i, &app.logo_tex, col_w, unlocked) {
                                                        match a {
                                                            AsstAction::OpenViewer => open_viewer = Some((chat_idx, i)),
                                                            AsstAction::Retry => retry_req = Some((chat_idx, i)),
                                                            AsstAction::AskPin => ask_pin = true,
                                                            AsstAction::ToggleNsfw(on) => nsfw_toggle = Some((chat_idx, i, on)),
                                                        }
                                                    }
                                                });
                                            } else if let Some(a) = draw_asst_body(ui, m, chat_idx, i, &app.logo_tex, col_w, unlocked) {
                                                match a {
                                                    AsstAction::OpenViewer => open_viewer = Some((chat_idx, i)),
                                                    AsstAction::Retry => retry_req = Some((chat_idx, i)),
                                                    AsstAction::AskPin => ask_pin = true,
                                                    AsstAction::ToggleNsfw(on) => nsfw_toggle = Some((chat_idx, i, on)),
                                                }
                                            }
                                            ui.add_space(16.0);
                                        }
                                    }
                                });
                            });
                        });
                    }
                    ui.add_space(6.0);
                });
        });
        if let Some(v) = open_viewer {
            app.viewer = Some(v);
            app.viewer_t0 = ui.input(|i| i.time);
        }
        if let Some((ch, it)) = retry_req {
            app.retry(ui.ctx(), ch, it);
        }
        if ask_pin {
            app.pin_open = true;
            app.pin_code.clear();
            app.pin_err = false;
            app.close_ime();
        }
        if let Some((ch, it, on)) = nsfw_toggle {
            let p_opt = match app.chats.get(ch).and_then(|c| c.items.get(it)) {
                Some(Item::Asst(m)) => match &m.state {
                    AsstState::Done { path: Some(p), .. } => Some(p.clone()),
                    _ => None,
                },
                _ => None,
            };
            if let Some(p) = p_opt {
                app.set_image_nsfw(&p, on);
                if on {
                    app.viewer = None;
                    app.lib_viewer = None;
                } else {
                }
            }
        }
    }

    // ---- voice dictation indicator (floats just above the composer) ----
    if app.voice != 0 && !app.locked {
        let vf = reg(12.5);
        let (vtxt, vcol) = if app.voice == 2 {
            (T(tr("Recognizing…", "جارٍ التعرّف على الكلام…")), c.accent)
        } else if app.voice_partial.is_empty() {
            (T(tr("Listening… speak now", "جارٍ الاستماع… تحدّث الآن")), c.accent)
        } else {
            (T(&app.voice_partial), c.text)
        };
        let tw = ui.fonts_mut(|f| f.layout_no_wrap(vtxt.clone(), vf.clone(), vcol).size().x);
        let pw = (tw + 58.0).min((col_w - 20.0).max(140.0));
        let pill_rect = Rect::from_center_size(
            Pos2::new(screen.center().x, (comp_top - 21.0).max(chat_top + 16.0)),
            Vec2::new(pw, 30.0),
        );
        p.rect_filled(pill_rect, CornerRadius::same(15), c.surf2);
        p.rect_stroke(pill_rect, CornerRadius::same(15), Stroke::new(1.0, c.accent_soft), egui::StrokeKind::Inside);
        let breathe = if app.voice == 1 { 0.6 + 0.4 * ((t * 5.5).sin() as f32).abs() } else { 1.0 };
        let dot_c = Pos2::new(if rtl { pill_rect.right() - 17.0 } else { pill_rect.left() + 17.0 }, pill_rect.center().y);
        p.circle_filled(dot_c, 4.2, c.accent.gamma_multiply(breathe));
        let clip = Rect::from_min_max(
            Pos2::new(pill_rect.left() + 28.0, pill_rect.top()),
            Pos2::new(pill_rect.right() - 28.0, pill_rect.bottom()),
        );
        p.with_clip_rect(clip).text(
            Pos2::new(if rtl { pill_rect.right() - 28.0 } else { pill_rect.left() + 28.0 }, pill_rect.center().y),
            if rtl { Align2::RIGHT_CENTER } else { Align2::LEFT_CENTER },
            vtxt,
            vf,
            vcol,
        );
    }

    // ---- composer ----
    let box_rect = Rect::from_min_max(Pos2::new(screen.left() + 10.0, comp_top), Pos2::new(screen.right() - 10.0, comp_bottom));
    let field_active = app.kb_open && !app.kb_target_ip && !app.kb_target_rename;
    p.rect_filled(box_rect, CornerRadius::same(26), c.comp_bg);
    p.rect_stroke(box_rect, CornerRadius::same(26), Stroke::new(1.0, if field_active { c.accent_soft } else { c.comp_border }), egui::StrokeKind::Inside);

    let inner_w = (box_rect.width() - 36.0).max(80.0);
    let text_font = reg(16.5);
    let input_field = field_layout(ui, &app.input, &text_font, inner_w, rtl);
    let show_lines = input_field.lines.len().clamp(1, 3);
    let text_h = show_lines as f32 * 22.0;
    let text_rect = Rect::from_min_max(Pos2::new(box_rect.left() + 18.0, box_rect.top() + 12.0), Pos2::new(box_rect.right() - 18.0, box_rect.top() + 12.0 + text_h));

    #[cfg(target_os = "android")]
    {
        // rich device-keyboard field: the hidden native EditText is the source of truth, Rust paints
        // tokens + selection + caret and handles tap / drag-select / long-press / double-tap + menu.
        if app.focus_composer {
            app.focus_composer = false;
            app.open_ime(false);
        }
        let in_chars: Vec<char> = app.input.chars().collect();
        let caret_u16 = if field_active { app.ime_sel_end } else { utf16_len(&app.input) };
        let caret_char = utf16_to_char_idx(&app.input, caret_u16);
        let start_line = field_start_line(&input_field, caret_char, show_lines);
        let in_snapshot = app.input.clone();
        handle_field_gestures(app, ui, text_rect, &input_field, &in_snapshot, &in_chars, rtl, &text_font, start_line, FieldTarget::Composer);
        let sel_now = if field_active { Some((app.ime_sel_start, app.ime_sel_end)) } else { None };
        paint_field(ui, text_rect, &app.input, &input_field, &in_chars, sel_now, field_active, app.field_dragging, rtl, c, t, text_font.clone(), tr("Describe the image…", "اوصف الصورة…"), show_lines, false);
        draw_field_menu(app, ui, box_rect, rtl, c, t);
    }
    #[cfg(not(target_os = "android"))]
    {
        let hint = T(tr("Describe the image…", "اوصف الصورة…"));
        let mut edit = egui::TextEdit::multiline(&mut app.input)
            .frame(egui::Frame::NONE)
            .hint_text(RichText::new(hint).font(text_font.clone()).color(c.muted))
            .desired_rows(show_lines)
            .desired_width(f32::INFINITY)
            .font(text_font.clone())
            .text_color(c.text);
        if rtl {
            edit = edit.horizontal_align(egui::Align::RIGHT);
        }
        let edit_resp = ui.put(text_rect, edit);
        if app.focus_composer {
            edit_resp.request_focus();
            app.focus_composer = false;
        }
        let enter = edit_resp.has_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter) && !i.modifiers.shift);
        if enter {
            app.input = app.input.trim_end_matches('\n').trim_end_matches('\r').to_string();
            app.submit(ui.ctx());
        }
    }

    let row_cy = box_rect.bottom() - 8.0 - 19.0;
    // plus button (reading-start side)
    let plus_c = Pos2::new(if rtl { box_rect.right() - 28.0 } else { box_rect.left() + 28.0 }, row_cy);
    let plus_rect = Rect::from_center_size(plus_c, Vec2::splat(34.0));
    // leading button: Clear (X) while the prompt has text, + otherwise
    let can_clear = !app.input.is_empty();
    let lead = icon_btn(
        ui,
        plus_rect,
        if can_clear { IC_X } else { IC_PLUS },
        if can_clear { 17.0 } else { 19.0 },
        if can_clear { c.text } else { c.muted.gamma_multiply(0.6) },
        true,
        c,
    );
    if can_clear && lead.clicked() {
        app.input.clear();
        app.field_menu = false;
        app.ime_sel_start = 0;
        app.ime_sel_end = 0;
        #[cfg(target_os = "android")]
        if app.kb_open && !app.kb_target_ip && !app.kb_target_rename {
            app.ime_push_text("", 0, 0);
        }
    }
    // chips: model + size
    let font = reg(13.5);
    let model_label = if app.models_known && app.avail.is_empty() {
        T(tr("No models on PC", "لا نماذج على الحاسوب"))
    } else {
        MODELS[app.model].1.to_string()
    };
    let size_label = SIZES[app.size_idx].0.to_string();
    let w_model = ui.fonts_mut(|f| f.layout_no_wrap(model_label.clone(), font.clone(), c.text).size().x) + 52.0;
    let w_size = ui.fonts_mut(|f| f.layout_no_wrap(size_label.clone(), font.clone(), c.text).size().x) + 44.0;
    let chip_bg = if light { c.surf2 } else { Color32::from_rgb(46, 46, 50) };
    let chip_bg_hi = if light { c.surf3 } else { Color32::from_rgb(64, 64, 69) };
    let chips: [(&str, &str, f32); 2] = [(&model_label, MODELS[app.model].4, w_model), (&size_label, IC_SQUARE, w_size)];
    let gap_x = 56.0;
    let avail_chips = (box_rect.width() - 2.0 * gap_x - 14.0).max(120.0);
    let shrink = if w_model + w_size + 8.0 > avail_chips { (avail_chips - 8.0) / (w_model + w_size) } else { 1.0_f32 };
    let mut chip_rects: Vec<Rect> = Vec::new();
    if rtl {
        let mut x_right = box_rect.right() - gap_x;
        for (_, _, cw0) in chips.iter() {
            let cw = (cw0 * shrink).max(70.0);
            chip_rects.push(Rect::from_min_size(Pos2::new(x_right - cw, row_cy - 16.0), Vec2::new(cw, 32.0)));
            x_right -= cw + 8.0;
        }
    } else {
        let mut x_left = box_rect.left() + gap_x;
        for (_, _, cw0) in chips.iter() {
            let cw = (cw0 * shrink).max(70.0);
            chip_rects.push(Rect::from_min_size(Pos2::new(x_left, row_cy - 16.0), Vec2::new(cw, 32.0)));
            x_left += cw + 8.0;
        }
    }
    for (ci, (label, glyph, _)) in chips.iter().enumerate() {
        let chip = chip_rects[ci];
        let resp = tap(ui, chip, ("chip", ci));
        let hv = resp.hovered() || resp.is_pointer_button_down_on();
        p.rect_filled(chip, CornerRadius::same(16), if hv { chip_bg_hi } else { chip_bg });
        let icon_x = chip.left() + if ci == 0 { 17.0 } else { 15.0 };
        if ci == 0 {
            paint_model_icon(ui, Pos2::new(icon_x, chip.center().y), app.model, 18.0);
        } else {
            paint_icon(&p, Pos2::new(icon_x, chip.center().y), glyph, 11.5, c.muted);
        }
        let text_x = chip.left() + if ci == 0 { 30.0 } else { 25.0 };
        let clip = Rect::from_min_max(Pos2::new(text_x - 2.0, chip.top()), Pos2::new(chip.right() - 24.0, chip.bottom()));
        p.with_clip_rect(clip).text(Pos2::new(text_x, chip.center().y), Align2::LEFT_CENTER, T(label), font.clone(), c.text);
        paint_icon(&p, Pos2::new(chip.right() - 13.0, chip.center().y), IC_CHEVRON_DOWN, 12.0, c.muted);
        if resp.clicked() {
            app.close_ime();
            app.picker_mode = ci as u8; // 0 = model options, 1 = aspect-ratio options
            app.sheet = SheetKind::Picker;
        }
    }

    // send / stop / microphone button (opposite side)
    let has_text = !app.input.trim().is_empty();
    let busy = app.pending.is_some();
    let listening = app.voice != 0;
    let send_c = Pos2::new(if rtl { box_rect.left() + 30.0 } else { box_rect.right() - 30.0 }, row_cy);
    let send_rect = Rect::from_center_size(send_c, Vec2::splat(40.0));
    let send_resp = tap(ui, send_rect, "sendbtn");
    let can_send = has_text && !busy;
    if busy {
        p.circle_filled(send_c, 19.0, c.send_bg);
        p.rect_filled(Rect::from_center_size(send_c, Vec2::splat(11.0)), CornerRadius::same(2), c.send_icon);
        if send_resp.clicked() {
            app.stop(ui.ctx());
        }
    } else if listening {
        // dictating: pulsing accent mic — tap to stop
        let pulse = 0.72 + 0.28 * ((t * 5.5).sin() as f32).abs();
        p.circle_filled(send_c, 19.0 + 3.5 * pulse, c.accent.gamma_multiply(0.22));
        p.circle_filled(send_c, 19.0, c.accent);
        if app.voice == 2 {
            paint_icon(&p, send_c, IC_LOADER, 18.0, c.on_accent);
        } else {
            paint_icon(&p, send_c, IC_MIC, 18.0, c.on_accent);
        }
        if send_resp.clicked() {
            app.start_voice(); // toggles → stops
        }
    } else if can_send {
        let hv = send_resp.hovered() || send_resp.is_pointer_button_down_on();
        let bg = if hv {
            if light { c.surf3 } else { Color32::WHITE }
        } else {
            c.send_bg
        };
        p.circle_filled(send_c, 19.0, bg);
        paint_icon(&p, send_c + Vec2::new(0.0, 0.5), IC_ARROW_UP, 19.0, c.send_icon);
        if send_resp.clicked() {
            app.submit(ui.ctx());
        }
    } else {
        // empty composer: the mic button starts voice → text dictation
        let hv = send_resp.hovered() || send_resp.is_pointer_button_down_on();
        p.circle_filled(send_c, 19.0, if hv { c.surf3 } else { c.surf2 });
        paint_icon(&p, send_c, IC_MIC, 18.0, if hv { c.text } else { c.muted });
        if send_resp.clicked() {
            app.start_voice();
        }
    }
}

// ------------------------------------------------------------------ sidebar drawer (slides from left, or right in RTL)
fn draw_sidebar(app: &mut MobileApp, ctx: &egui::Context, screen: Rect, safe_top: f32, safe_bottom: f32) {
    let k = anim_bool(ctx, "sidebar_k", app.sidebar_open, 0.24);
    let fresh = app.sidebar_open && !app.sidebar_was_open;
    app.sidebar_was_open = app.sidebar_open;
    if k <= 0.004 {
        return;
    }
    let c = pal();
    let rtl = is_ar();
    let w = screen.width();
    let h = screen.height();
    let panel_w = (w * 0.82).min(330.0);
    let ek = ease_out(k);
    let ox = if rtl { (1.0 - ek) * panel_w } else { -(1.0 - ek) * panel_w };
    let screen_full = screen;
    egui::Area::new(egui::Id::new("sidebar_area")).order(egui::Order::Foreground).fixed_pos(Pos2::ZERO).show(ctx, |ui| {
        let (full, _) = ui.allocate_exact_size(screen_full.size(), Sense::click());
        let origin = full.min;
        let p = ui.painter().clone();
        p.rect_filled(full, CornerRadius::same(0), Color32::from_black_alpha((150.0 * ek) as u8));
        // backdrop tap closes the drawer — but never on the same click that just opened it (the
        // panel starts fully off-screen, so the opening click would otherwise look "outside")
        if !fresh && k > 0.45 && ui.input(|i| i.pointer.any_click()) {
            if let Some(pos) = ui.input(|i| i.pointer.interact_pos()) {
                let outside = if rtl { pos.x < origin.x + w - panel_w + ox } else { pos.x > origin.x + panel_w + ox };
                if outside && pos.y > origin.y && pos.y < origin.y + h {
                    app.sidebar_open = false;
                    app.chat_menu = None;
                    app.chat_menu_confirm = false;
                }
            }
        }
        let left = if rtl { origin.x + w - panel_w + ox } else { origin.x + ox };
        let panel = Rect::from_min_max(Pos2::new(left, origin.y), Pos2::new(left + panel_w, origin.y + h));
        p.rect_filled(panel, CornerRadius::same(0), c.sidebar);
        let edge_x = if rtl { panel.left() } else { panel.right() };
        p.line_segment([Pos2::new(edge_x, panel.top()), Pos2::new(edge_x, panel.bottom())], Stroke::new(1.0, c.border));
        let pad = 16.0;
        let lx = panel.left() + pad;
        let rx = panel.right() - pad;
        let inner_w = panel_w - pad * 2.0;
        // header
        if rtl {
            p.text(Pos2::new(rx - 2.0, origin.y + safe_top + 24.0), Align2::RIGHT_CENTER, "OpenStudio", medium(21.0), c.text);
        } else {
            p.text(Pos2::new(lx + 2.0, origin.y + safe_top + 24.0), Align2::LEFT_CENTER, "OpenStudio", medium(21.0), c.text);
        }
        let close_x = if rtl { panel.left() + 28.0 } else { panel.right() - 28.0 };
        let close_rect = Rect::from_center_size(Pos2::new(close_x, origin.y + safe_top + 24.0), Vec2::splat(38.0));
        if icon_btn(ui, close_rect, IC_X, 18.0, c.muted, true, c).clicked() {
            app.sidebar_open = false;
            app.chat_menu = None;
            app.chat_menu_confirm = false;
        }
        // new chat button
        let nc_rect = Rect::from_min_size(Pos2::new(lx, origin.y + safe_top + 52.0), Vec2::new(inner_w, 46.0));
        let nc_resp = tap(ui, nc_rect, "sb_new");
        let hv = nc_resp.hovered() || nc_resp.is_pointer_button_down_on();
        p.rect_filled(nc_rect, CornerRadius::same(23), if hv { c.surf3 } else { c.surf });
        p.rect_stroke(nc_rect, CornerRadius::same(23), Stroke::new(1.0, c.border_hi), egui::StrokeKind::Inside);
        if rtl {
            paint_icon(&p, Pos2::new(nc_rect.right() - 22.0, nc_rect.center().y), IC_SQUARE_PEN, 17.0, c.text);
            p.text(Pos2::new(nc_rect.right() - 38.0, nc_rect.center().y), Align2::RIGHT_CENTER, T(tr("New chat", "محادثة جديدة")), medium(15.0), c.text);
        } else {
            paint_icon(&p, Pos2::new(nc_rect.left() + 22.0, nc_rect.center().y), IC_SQUARE_PEN, 17.0, c.text);
            p.text(Pos2::new(nc_rect.left() + 38.0, nc_rect.center().y), Align2::LEFT_CENTER, T(tr("New chat", "محادثة جديدة")), medium(15.0), c.text);
        }
        if nc_resp.clicked() {
            app.new_chat();
        }
        // library row (all images saved locally on the device)
        let lib_rect = Rect::from_min_size(Pos2::new(lx, origin.y + safe_top + 104.0), Vec2::new(inner_w, 44.0));
        let lresp = tap(ui, lib_rect, "sb_lib");
        let lactive = app.library_open;
        if lactive {
            p.rect_filled(lib_rect, CornerRadius::same(12), c.sidebar_active);
        } else if lresp.hovered() {
            p.rect_filled(lib_rect, CornerRadius::same(12), c.surf);
        }
        let lcol = if lactive { c.text } else { c.muted };
        let lico = if lactive { c.accent } else { lcol };
        if rtl {
            paint_icon(&p, Pos2::new(lib_rect.right() - 18.0, lib_rect.center().y), IC_IMAGES, 16.0, lico);
            p.text(Pos2::new(lib_rect.right() - 36.0, lib_rect.center().y), Align2::RIGHT_CENTER, T(tr("Library", "المكتبة")), medium(15.0), lcol);
        } else {
            paint_icon(&p, Pos2::new(lib_rect.left() + 18.0, lib_rect.center().y), IC_IMAGES, 16.0, lico);
            p.text(Pos2::new(lib_rect.left() + 36.0, lib_rect.center().y), Align2::LEFT_CENTER, T(tr("Library", "المكتبة")), medium(15.0), lcol);
        }
        if lresp.clicked() {
            app.chat_menu = None;
            app.chat_menu_confirm = false;
            app.library_open = true;
            app.sidebar_open = false;
            app.viewer = None;
            app.lib_viewer = None;
            app.lib_delete_confirm = None;
            app.close_ime();
            app.refresh_library_async();
        }
        // Colisiumos row (imported NSFW character collections)
        let col_rect = Rect::from_min_size(Pos2::new(lx, origin.y + safe_top + 152.0), Vec2::new(inner_w, 44.0));
        let cresp = tap(ui, col_rect, "sb_col");
        let cactive = app.col_open;
        if cactive {
            p.rect_filled(col_rect, CornerRadius::same(12), c.sidebar_active);
        } else if cresp.hovered() {
            p.rect_filled(col_rect, CornerRadius::same(12), c.surf);
        }
        let ccol = if cactive { c.text } else { c.muted };
        let cico = if cactive { c.accent } else { ccol };
        let col_running = app.col_job.lock().map(|j| j.running).unwrap_or(false);
        if rtl {
            paint_icon(&p, Pos2::new(col_rect.right() - 18.0, col_rect.center().y), IC_SPARKLES, 16.0, cico);
            p.text(Pos2::new(col_rect.right() - 36.0, col_rect.center().y), Align2::RIGHT_CENTER, T(tr("Colisiumos", "كوليسيوموس")), medium(15.0), ccol);
            if col_running {
                p.circle_filled(Pos2::new(col_rect.left() + 14.0, col_rect.center().y), 3.5, c.amber);
            }
        } else {
            paint_icon(&p, Pos2::new(col_rect.left() + 18.0, col_rect.center().y), IC_SPARKLES, 16.0, cico);
            p.text(Pos2::new(col_rect.left() + 36.0, col_rect.center().y), Align2::LEFT_CENTER, T(tr("Colisiumos", "كوليسيوموس")), medium(15.0), ccol);
            if col_running {
                p.circle_filled(Pos2::new(col_rect.right() - 14.0, col_rect.center().y), 3.5, c.amber);
            }
        }
        if cresp.clicked() {
            app.open_colisiumos(ctx);
        }
        // chat list
        let list_top = origin.y + safe_top + 218.0;
        if rtl {
            p.text(Pos2::new(rx - 2.0, list_top), Align2::RIGHT_CENTER, T(tr("Chats", "المحادثات")), reg(12.5), c.dim);
        } else {
            p.text(Pos2::new(lx + 2.0, list_top), Align2::LEFT_CENTER, T(tr("Chats", "المحادثات")), reg(12.5), c.dim);
        }
        let mut select: Option<usize> = None;
        let mut row_y = list_top + 14.0;
        let footer_h = 216.0;
        let max_y = origin.y + h - safe_bottom - footer_h - 8.0;
        let mut menu_row: Option<(usize, Rect)> = None;
        let mut opened_menu = false;
        for idx in (0..app.chats.len()).rev() {
            if row_y + 46.0 > max_y {
                break;
            }
            let row = Rect::from_min_size(Pos2::new(lx, row_y), Vec2::new(inner_w, 44.0));
            // 3-dot button sits at the end of the row (opposite the title); tapping the rest opens the chat
            let dot_rect = Rect::from_center_size(
                Pos2::new(if rtl { row.left() + 16.0 } else { row.right() - 16.0 }, row.center().y),
                Vec2::splat(32.0),
            );
            let row_rect = if rtl {
                Rect::from_min_max(Pos2::new(dot_rect.right(), row.min.y), row.max)
            } else {
                Rect::from_min_max(row.min, Pos2::new(dot_rect.left(), row.max.y))
            };
            let resp = tap(ui, row_rect, ("sbchat", idx));
            let dresp = tap(ui, dot_rect, ("sbchat_dot", idx));
            let active = idx == app.active && !app.library_open && !app.col_open;
            let menu_open = app.chat_menu == Some(idx);
            if active {
                p.rect_filled(row, CornerRadius::same(12), c.sidebar_active);
            } else if resp.hovered() || menu_open {
                p.rect_filled(row, CornerRadius::same(12), c.surf);
            }
            let title = T(&truncate_chars(&app.chats[idx].title, 22));
            if rtl {
                paint_icon(&p, Pos2::new(row.right() - 17.0, row.center().y), IC_MESSAGE_SQUARE, 15.0, if active { c.text } else { c.muted });
                p.text(Pos2::new(row.right() - 33.0, row.center().y), Align2::RIGHT_CENTER, title, reg(15.0), if active { c.text } else { c.muted });
            } else {
                paint_icon(&p, Pos2::new(row.left() + 17.0, row.center().y), IC_MESSAGE_SQUARE, 15.0, if active { c.text } else { c.muted });
                p.text(Pos2::new(row.left() + 33.0, row.center().y), Align2::LEFT_CENTER, title, reg(15.0), if active { c.text } else { c.muted });
            }
            let dcol = if menu_open { c.accent } else if dresp.hovered() || dresp.is_pointer_button_down_on() { c.text } else { c.dim };
            paint_icon(&p, dot_rect.center(), IC_ELLIPSIS_V, 17.0, dcol);
            if resp.clicked() {
                select = Some(idx);
            }
            if dresp.clicked() {
                if menu_open {
                    app.chat_menu = None;
                    app.chat_menu_confirm = false;
                } else {
                    app.chat_menu = Some(idx);
                    app.chat_menu_confirm = false;
                    app.chat_menu_pos = Pos2::new(dot_rect.center().x, row.bottom() + 2.0);
                    menu_row = Some((idx, row));
                    opened_menu = true;
                }
            } else if menu_open {
                menu_row = Some((idx, row));
            }
            row_y += 48.0;
        }
        // ---- 3-dot chat menu: Rename / Delete ----
        if let Some((mi, mrow)) = menu_row {
            let mw = 196.0_f32;
            let mh = 108.0_f32;
            let mx = if rtl {
                (app.chat_menu_pos.x - mw + 16.0).clamp(panel.left() + 8.0, panel.right() - mw - 8.0)
            } else {
                (app.chat_menu_pos.x - 16.0).clamp(panel.left() + 8.0, panel.right() - mw - 8.0)
            };
            let mut my = app.chat_menu_pos.y;
            if my + mh > origin.y + h - safe_bottom - 8.0 {
                my = (mrow.top() - mh - 2.0).max(origin.y + safe_top + 4.0);
            }
            let mrect = Rect::from_min_size(Pos2::new(mx, my), Vec2::new(mw, mh));
            p.rect_filled(mrect.translate(Vec2::new(0.0, 3.0)), CornerRadius::same(16), Color32::from_black_alpha(70));
            p.rect_filled(mrect, CornerRadius::same(16), c.surf2);
            p.rect_stroke(mrect, CornerRadius::same(16), Stroke::new(1.0, c.border_hi), egui::StrokeKind::Inside);
            let r1 = Rect::from_min_size(Pos2::new(mrect.left() + 6.0, mrect.top() + 6.0), Vec2::new(mw - 12.0, 44.0));
            let r2 = Rect::from_min_size(Pos2::new(mrect.left() + 6.0, mrect.top() + 56.0), Vec2::new(mw - 12.0, 44.0));
            let ir1 = tap(ui, r1, "chatmenu_rename");
            let ir2 = tap(ui, r2, "chatmenu_delete");
            let hv1 = ir1.hovered() || ir1.is_pointer_button_down_on();
            let hv2 = ir2.hovered() || ir2.is_pointer_button_down_on();
            p.rect_filled(r1, CornerRadius::same(11), if hv1 { c.surf3 } else { c.surf2 });
            p.rect_filled(r2, CornerRadius::same(11), if hv2 { c.surf3 } else { c.surf2 });
            let f1 = reg(14.5);
            let lbl_rename = T(tr("Rename", "إعادة تسمية"));
            let lbl_del = if app.chat_menu_confirm {
                T(tr("Tap again to delete", "اضغط مرة أخرى للحذف"))
            } else {
                T(tr("Delete", "حذف"))
            };
            let del_col = c.red;
            if rtl {
                paint_icon(&p, Pos2::new(r1.right() - 22.0, r1.center().y), IC_PENCIL, 15.0, c.muted);
                p.text(Pos2::new(r1.right() - 38.0, r1.center().y), Align2::RIGHT_CENTER, lbl_rename, f1.clone(), c.text);
                paint_icon(&p, Pos2::new(r2.right() - 22.0, r2.center().y), IC_TRASH, 15.0, del_col);
                p.text(Pos2::new(r2.right() - 38.0, r2.center().y), Align2::RIGHT_CENTER, lbl_del, f1.clone(), del_col);
            } else {
                paint_icon(&p, Pos2::new(r1.left() + 22.0, r1.center().y), IC_PENCIL, 15.0, c.muted);
                p.text(Pos2::new(r1.left() + 38.0, r1.center().y), Align2::LEFT_CENTER, lbl_rename, f1.clone(), c.text);
                paint_icon(&p, Pos2::new(r2.left() + 22.0, r2.center().y), IC_TRASH, 15.0, del_col);
                p.text(Pos2::new(r2.left() + 38.0, r2.center().y), Align2::LEFT_CENTER, lbl_del, f1.clone(), del_col);
            }
            if ir1.clicked() {
                // rename: open the dialog with the native keyboard on the name field
                app.rename_open = true;
                app.rename_idx = mi;
                let cur = app.chats.get(mi).map(|c| c.title.clone()).unwrap_or_default();
                app.rename_text = if cur == "New chat" || cur == "محادثة جديدة" { String::new() } else { cur };
                app.chat_menu = None;
                app.chat_menu_confirm = false;
                app.open_ime_rename();
            } else if ir2.clicked() {
                if app.chat_menu_confirm {
                    app.chat_menu = None;
                    app.chat_menu_confirm = false;
                    app.delete_chat(mi, ui.ctx());
                } else {
                    app.chat_menu_confirm = true;
                }
            } else if !opened_menu {
                let clicked = ui.input(|i| i.pointer.any_click());
                let pos = ui.input(|i| i.pointer.interact_pos());
                if clicked && pos.map(|q| !mrect.contains(q)).unwrap_or(true) {
                    app.chat_menu = None;
                    app.chat_menu_confirm = false;
                }
            }
        }
        if let Some(i) = select {
            app.active = i;
            app.sidebar_open = false;
            app.viewer = None;
            app.library_open = false;
            app.lib_viewer = None;
            app.lib_delete_confirm = None;
            app.col_open = false;
            app.col_viewer = None;
            app.col_del_confirm = false;
            app.sheet = SheetKind::None;
            app.chat_menu = None;
            app.chat_menu_confirm = false;
            app.close_ime();
        }
        // footer: connection card
        let fy = origin.y + h - safe_bottom - 196.0;
        let card = Rect::from_min_size(Pos2::new(lx, fy), Vec2::new(inner_w, 68.0));
        p.rect_filled(card, CornerRadius::same(16), c.surf);
        p.rect_stroke(card, CornerRadius::same(16), Stroke::new(1.0, c.border), egui::StrokeKind::Inside);
        let (dot_col, l1, l2): (Color32, String, String) = if app.conn.online {
            let lat = app.conn.latency_ms.map(|m| format!(" · {m} ms")).unwrap_or_default();
            if app.conn.busy {
                (c.amber, msg("PC online · busy", "الحاسوب متصل · مشغول"), format!("{}:{}{lat} · {}", app.conn.ip, app.conn.port, tr("working on a job", "يعمل على مهمة")))
            } else if !app.conn.comfy_up {
                (c.amber, msg("PC online · ComfyUI loading", "الحاسوب متصل · ComfyUI يُحمَّل"), format!("{}:{}{lat}", app.conn.ip, app.conn.port))
            } else {
                (c.green, msg("PC connected · ready", "الحاسوب متصل · جاهز"), format!("{}:{}{lat} · {}", app.conn.ip, app.conn.port, tr("Wi-Fi LAN", "شبكة محلية")))
            }
        } else {
            (c.dim, msg("Searching for your PC…", "جارٍ البحث عن حاسوبك…"), msg("same Wi-Fi · auto-discovery", "نفس شبكة الواي فاي · اكتشاف تلقائي"))
        };
        let pulse = 0.75 + 0.25 * ((ui.input(|i| i.time) * 2.4).sin() as f32);
        if rtl {
            p.circle_filled(Pos2::new(card.right() - 20.0, card.top() + 23.0), 4.5, dot_col.gamma_multiply(pulse));
            p.text(Pos2::new(card.right() - 32.0, card.top() + 23.0), Align2::RIGHT_CENTER, T(&l1), medium(13.5), c.text);
            p.text(Pos2::new(card.right() - 18.0, card.top() + 46.0), Align2::RIGHT_CENTER, T(&l2), reg(11.5), c.muted);
        } else {
            p.circle_filled(Pos2::new(card.left() + 20.0, card.top() + 23.0), 4.5, dot_col.gamma_multiply(pulse));
            p.text(Pos2::new(card.left() + 32.0, card.top() + 23.0), Align2::LEFT_CENTER, l1, medium(13.5), c.text);
            p.text(Pos2::new(card.left() + 18.0, card.top() + 46.0), Align2::LEFT_CENTER, l2, reg(11.5), c.muted);
        }
        // settings row
        let set_rect = Rect::from_min_size(Pos2::new(lx, card.bottom() + 6.0), Vec2::new(inner_w, 42.0));
        let sr = tap(ui, set_rect, "sb_settings");
        if sr.hovered() {
            p.rect_filled(set_rect, CornerRadius::same(12), c.surf);
        }
        if rtl {
            paint_icon(&p, Pos2::new(set_rect.right() - 20.0, set_rect.center().y), IC_SETTINGS, 16.0, c.muted);
            p.text(Pos2::new(set_rect.right() - 38.0, set_rect.center().y), Align2::RIGHT_CENTER, T(tr("Settings", "الإعدادات")), reg(15.0), c.text);
        } else {
            paint_icon(&p, Pos2::new(set_rect.left() + 20.0, set_rect.center().y), IC_SETTINGS, 16.0, c.muted);
            p.text(Pos2::new(set_rect.left() + 38.0, set_rect.center().y), Align2::LEFT_CENTER, "Settings", reg(15.0), c.text);
        }
        if sr.clicked() {
            app.sidebar_open = false;
            app.open_settings(ctx);
        }
        let ver = T(&format!("OpenStudio {APP_VERSION} · {}", tr("Rust only", "Rust فقط")));
        if rtl {
            p.text(Pos2::new(rx - 2.0, origin.y + h - safe_bottom - 12.0), Align2::RIGHT_CENTER, ver, reg(11.0), c.dim);
        } else {
            p.text(Pos2::new(lx + 2.0, origin.y + h - safe_bottom - 12.0), Align2::LEFT_CENTER, ver, reg(11.0), c.dim);
        }
    });
}

// ------------------------------------------------------------------ bottom sheets (model/size picker + settings)
fn draw_picker_sheet(app: &mut MobileApp, ctx: &egui::Context, screen: Rect, safe_bottom: f32, ek: f32) {
    let c = pal();
    let rtl = is_ar();
    let w = screen.width();
    let h = screen.height();
    let mode = app.picker_mode;
    let sheet_h = picker_sheet_h(app);
    let oy = (1.0 - ek) * sheet_h;
    egui::Area::new(egui::Id::new("sheet_picker")).order(egui::Order::Foreground).fixed_pos(Pos2::ZERO).show(ctx, |ui| {
        let (full, _) = ui.allocate_exact_size(screen.size(), Sense::click());
        let origin = full.min;
        let p = ui.painter().clone();
        p.rect_filled(full, CornerRadius::same(0), Color32::from_black_alpha((140.0 * ek) as u8));
        let sheet = Rect::from_min_max(Pos2::new(origin.x, origin.y + h - sheet_h + oy), Pos2::new(origin.x + w, origin.y + h + oy));
        p.rect_filled(sheet, CornerRadius::same(26), c.surf);
        p.rect_stroke(sheet, CornerRadius::same(26), Stroke::new(1.0, c.border), egui::StrokeKind::Inside);
        p.rect_filled(Rect::from_center_size(Pos2::new(sheet.center().x, sheet.top() + 10.0), Vec2::new(38.0, 4.0)), CornerRadius::same(2), c.border_hi);
        let x0 = sheet.left() + 18.0;
        let xr = sheet.right() - 18.0;
        let iw = w - 36.0;
        let _ = safe_bottom;
        if mode == 0 {
            // ---- model options only ----
            p.text(Pos2::new(if rtl { xr } else { x0 }, sheet.top() + 38.0), if rtl { Align2::RIGHT_CENTER } else { Align2::LEFT_CENTER }, T(tr("Model · downloaded on your PC", "النموذج · المنزَّل على حاسوبك")), reg(12.5), c.dim);
            let list: Vec<usize> = if app.models_known { app.avail.clone() } else { (0..MODELS.len()).collect() };
            if list.is_empty() {
                p.text(Pos2::new(sheet.center().x, sheet.top() + 96.0), Align2::CENTER_CENTER, T(tr("No models installed on the PC", "لا توجد نماذج مثبّتة على الحاسوب")), medium(15.0), c.text);
                let hint = wrap_logical(ui, tr("Open OpenStudio on the PC → Runtimes & Models to download a model. It will appear here automatically.", "افتح OpenStudio على الحاسوب ← البرامج والنماذج لتنزيل نموذج. سيظهر هنا تلقائيًا."), reg(12.5), iw - 30.0);
                for (li, ln) in hint.iter().enumerate() {
                    p.text(Pos2::new(sheet.center().x, sheet.top() + 124.0 + li as f32 * 20.0), Align2::CENTER_CENTER, T(ln), reg(12.5), c.muted);
                }
            }
            for (row_i, &i) in list.iter().enumerate() {
                let (_, title, blurb, blurb_ar, _glyph, _) = MODELS[i];
                let row = Rect::from_min_size(Pos2::new(x0, sheet.top() + 54.0 + row_i as f32 * 72.0), Vec2::new(iw, 64.0));
                let resp = tap(ui, row, ("sheet_model", row_i));
                let sel = app.model == i;
                let hv = resp.hovered();
                p.rect_filled(row, CornerRadius::same(16), if sel { c.accent_bg } else if hv { c.surf2 } else { c.surf2.gamma_multiply(0.6) });
                p.rect_stroke(row, CornerRadius::same(16), Stroke::new(1.0, if sel { c.accent_soft } else { c.border }), egui::StrokeKind::Inside);
                let blurb_txt = trunc_vis(ui, if is_ar() { blurb_ar } else { blurb }, &reg(12.5), c.muted, (iw - 100.0).max(80.0));
                if rtl {
                    paint_model_icon(ui, Pos2::new(row.right() - 28.0, row.center().y), i, 24.0);
                    p.text(Pos2::new(row.right() - 52.0, row.top() + 22.0), Align2::RIGHT_CENTER, title, medium(15.0), c.text);
                    p.text(Pos2::new(row.right() - 52.0, row.top() + 43.0), Align2::RIGHT_CENTER, blurb_txt, reg(12.5), c.muted);
                    if sel {
                        paint_icon(&p, Pos2::new(row.left() + 24.0, row.center().y), IC_CHECK, 17.0, c.accent);
                    }
                } else {
                    paint_model_icon(ui, Pos2::new(row.left() + 28.0, row.center().y), i, 24.0);
                    p.text(Pos2::new(row.left() + 52.0, row.top() + 22.0), Align2::LEFT_CENTER, title, medium(15.0), c.text);
                    p.text(Pos2::new(row.left() + 52.0, row.top() + 43.0), Align2::LEFT_CENTER, blurb_txt, reg(12.5), c.muted);
                    if sel {
                        paint_icon(&p, Pos2::new(row.right() - 24.0, row.center().y), IC_CHECK, 17.0, c.accent);
                    }
                }
                if resp.clicked() {
                    app.model = i;
                }
            }
            p.text(Pos2::new(sheet.center().x, sheet.top() + sheet_h - 22.0), Align2::CENTER_CENTER, T(tr("Models run on your PC over Wi-Fi.", "النماذج تعمل على حاسوبك عبر الواي فاي.")), reg(12.0), c.dim);
        } else {
            // ---- aspect ratio options only ----
            p.text(Pos2::new(if rtl { xr } else { x0 }, sheet.top() + 38.0), if rtl { Align2::RIGHT_CENTER } else { Align2::LEFT_CENTER }, T(tr("Aspect ratio", "نسبة الأبعاد")), reg(12.5), c.dim);
            let sy = sheet.top() + 56.0;
            let pill_w = (iw - 16.0) / 3.0;
            for (i, (label, pw, ph)) in SIZES.iter().enumerate() {
                let idx_x = if rtl { 2 - i } else { i };
                let rect = Rect::from_min_size(Pos2::new(x0 + idx_x as f32 * (pill_w + 8.0), sy), Vec2::new(pill_w, 78.0));
                let resp = tap(ui, rect, ("sheet_size", i));
                let sel = app.size_idx == i;
                let hv = resp.hovered();
                p.rect_filled(rect, CornerRadius::same(16), if sel { c.accent_bg } else if hv { c.surf2 } else { c.surf2.gamma_multiply(0.6) });
                p.rect_stroke(rect, CornerRadius::same(16), Stroke::new(1.0, if sel { c.accent_soft } else { c.border }), egui::StrokeKind::Inside);
                p.text(Pos2::new(rect.center().x, rect.center().y - 11.0), Align2::CENTER_CENTER, *label, medium(16.5), if sel { c.accent } else { c.text });
                p.text(Pos2::new(rect.center().x, rect.center().y + 13.0), Align2::CENTER_CENTER, format!("{pw}×{ph}"), reg(11.0), c.muted);
                if resp.clicked() {
                    app.size_idx = i;
                }
            }
            p.text(Pos2::new(sheet.center().x, sheet.top() + sheet_h - 24.0), Align2::CENTER_CENTER, T(tr("Image size generated on your PC.", "مقاس الصورة الذي سيُنشأ على حاسوبك.")), reg(12.0), c.dim);
        }
    });
}

fn seg_button(ui: &mut egui::Ui, rect: Rect, label: &str, glyph: Option<&str>, selected: bool, id: impl std::hash::Hash + std::fmt::Debug, c: Pal) -> bool {
    let resp = tap(ui, rect, id);
    let hv = resp.hovered();
    let p = ui.painter();
    p.rect_filled(rect, CornerRadius::same(12), if selected { c.accent_bg } else if hv { c.surf2 } else { c.surf });
    p.rect_stroke(rect, CornerRadius::same(12), Stroke::new(1.0, if selected { c.accent_soft } else { c.border }), egui::StrokeKind::Inside);
    let font = reg(14.0);
    let txt = T(label);
    let tw = ui.fonts_mut(|f| f.layout_no_wrap(txt.clone(), font.clone(), c.text).size().x);
    let gw = if glyph.is_some() { 20.0 } else { 0.0 };
    let total = tw + gw;
    let start_x = rect.center().x - total * 0.5;
    if let Some(g) = glyph {
        paint_icon(p, Pos2::new(start_x + 7.0, rect.center().y), g, 14.0, if selected { c.accent } else { c.muted });
    }
    p.text(Pos2::new(start_x + gw, rect.center().y), Align2::LEFT_CENTER, txt, font, if selected { c.accent } else { c.text });
    resp.clicked()
}

/// Tiny hand-drawn Wi-Fi glyph (three arcs + dot) so the connection cards never depend on extra icons.
fn paint_wifi(p: &egui::Painter, center: Pos2, r: f32, col: Color32) {
    for (rad, half) in [(r, 0.82_f32), (r * 0.66, 0.80), (r * 0.34, 0.74)] {
        let mut pts: Vec<Pos2> = Vec::new();
        for i in 0..=10 {
            let a = -std::f32::consts::FRAC_PI_2 - half + 2.0 * half * i as f32 / 10.0;
            pts.push(Pos2::new(center.x + rad * a.cos(), center.y + r * 0.30 + rad * a.sin()));
        }
        p.add(egui::Shape::line(pts, Stroke::new(1.9, col)));
    }
    p.circle_filled(Pos2::new(center.x, center.y + r * 0.64), 1.8, col);
}

fn fmt_mb_short(bytes: u64) -> String {
    if bytes >= 1_000_000 {
        format!("{:.1} MB", bytes as f64 / 1_048_576.0)
    } else {
        format!("{:.0} KB", bytes as f64 / 1024.0)
    }
}

fn draw_settings_sheet(app: &mut MobileApp, ctx: &egui::Context, screen: Rect, safe_bottom: f32, ek: f32, ime: f32) {
    let c = pal();
    let rtl = is_ar();
    let light = LIGHT.load(Ordering::Relaxed);
    let w = screen.width();
    let sheet = sheet_geom(app, SheetKind::Settings, screen, ek, ime);
    if sheet.height() < 120.0 {
        return;
    }
    let t = ctx.input(|i| i.time);
    egui::Area::new(egui::Id::new("sheet_settings")).order(egui::Order::Foreground).fixed_pos(Pos2::ZERO).show(ctx, |ui| {
        let (full, _) = ui.allocate_exact_size(screen.size(), Sense::click());
        let p = ui.painter().clone();
        p.rect_filled(full, CornerRadius::same(0), Color32::from_black_alpha((150.0 * ek) as u8));
        p.rect_filled(sheet, CornerRadius::same(30), c.surf);
        p.rect_stroke(sheet, CornerRadius::same(30), Stroke::new(1.0, c.border_hi), egui::StrokeKind::Inside);
        // grab handle + centred title (no close button: drag the handle down or tap outside)
        p.rect_filled(Rect::from_center_size(Pos2::new(sheet.center().x, sheet.top() + 11.0), Vec2::new(42.0, 4.0)), CornerRadius::same(2), c.border_hi);
        p.text(Pos2::new(sheet.center().x, sheet.top() + 36.0), Align2::CENTER_CENTER, T(tr("Settings", "الإعدادات")), medium(19.0), c.text);
        let content = Rect::from_min_max(
            Pos2::new(sheet.left(), sheet.top() + 56.0),
            Pos2::new(sheet.right(), (sheet.bottom() - safe_bottom.min(14.0) - 2.0).max(sheet.top() + 100.0)),
        );
        let iw = (w - 38.0).max(220.0);
        ui.scope_builder(egui::UiBuilder::new().max_rect(content), |ui| {
            ui.set_clip_rect(content);
            egui::ScrollArea::vertical().id_salt("settings_scroll").auto_shrink([false, false]).show(ui, |ui| {
                ui.spacing_mut().item_spacing.y = 12.0;
                ui.horizontal(|ui| {
                    ui.add_space(14.0);
                    ui.vertical(|ui| {
                        ui.set_width(iw);
                        ui.add_space(2.0);
                        let alloc = |ui: &mut egui::Ui, hgt: f32| -> Rect {
                            let (r, _) = ui.allocate_exact_size(Vec2::new(iw, hgt), Sense::hover());
                            r
                        };

                        // ============================== CONNECTION ==============================
                        let card = alloc(ui, 190.0);
                        p.rect_filled(card, CornerRadius::same(20), c.surf2);
                        p.rect_stroke(card, CornerRadius::same(20), Stroke::new(1.0, c.border), egui::StrokeKind::Inside);
                        p.text(
                            Pos2::new(if rtl { card.right() - 16.0 } else { card.left() + 16.0 }, card.top() + 18.0),
                            if rtl { Align2::RIGHT_CENTER } else { Align2::LEFT_CENTER },
                            T(tr("PC CONNECTION", "الاتصال بالحاسوب")),
                            reg(11.0),
                            c.dim,
                        );
                        let online = app.conn.online;
                        let pulse = 0.55 + 0.45 * ((t * 3.0).sin() as f32).abs();
                        let icon_c = Pos2::new(if rtl { card.right() - 38.0 } else { card.left() + 38.0 }, card.top() + 54.0);
                        let tile = Rect::from_center_size(icon_c, Vec2::new(44.0, 44.0));
                        p.rect_filled(tile, CornerRadius::same(14), if online { c.accent_bg } else { c.surf3 });
                        paint_wifi(&p, Pos2::new(icon_c.x, icon_c.y + 1.0), 13.0, if online { c.accent } else { c.muted.gamma_multiply(pulse) });
                        let tx = if rtl { icon_c.x - 32.0 } else { icon_c.x + 32.0 };
                        let tal = if rtl { Align2::RIGHT_CENTER } else { Align2::LEFT_CENTER };
                        let (title, subtitle, pill_txt, pill_col): (String, String, String, Color32) = if !online {
                            (
                                T(tr("Searching for your PC…", "جارٍ البحث عن حاسوبك…")),
                                T(tr("Open OpenStudio on the PC and join the same Wi-Fi", "افتح OpenStudio على الحاسوب واتصل بنفس شبكة الواي فاي")),
                                T(tr("Searching", "جارٍ البحث")),
                                c.amber,
                            )
                        } else if !app.conn.comfy_up {
                            (
                                T(tr("PC found · loading models", "تم العثور على الحاسوب · تحميل النماذج")),
                                format!("{}:{}", app.conn.ip, app.conn.port),
                                T(tr("Loading", "جارٍ التحميل")),
                                c.amber,
                            )
                        } else if app.conn.busy {
                            (
                                T(tr("PC connected · busy generating", "الحاسوب متصل · مشغول بالتوليد")),
                                format!("{}:{}", app.conn.ip, app.conn.port),
                                T(tr("Busy", "مشغول")),
                                c.amber,
                            )
                        } else {
                            let lat = app.conn.latency_ms.map(|m| format!(" · {m} ms")).unwrap_or_default();
                            (
                                T(tr("Connected to your PC", "متصل بحاسوبك")),
                                format!("{}:{}{}", app.conn.ip, app.conn.port, lat),
                                T(tr("Online", "متصل")),
                                c.green,
                            )
                        };
                        p.text(Pos2::new(tx, card.top() + 47.0), tal, title, medium(15.0), c.text);
                        let sub_clip = if rtl {
                            Rect::from_min_max(Pos2::new(card.left() + 78.0, card.top() + 26.0), Pos2::new(tx, card.top() + 78.0))
                        } else {
                            Rect::from_min_max(Pos2::new(tx, card.top() + 26.0), Pos2::new(card.right() - 78.0, card.top() + 78.0))
                        };
                        p.with_clip_rect(sub_clip).text(Pos2::new(tx, card.top() + 68.0), tal, subtitle, reg(11.5), c.muted);
                        // status pill at the opposite top corner
                        let pill_w = 86.0;
                        let pill = Rect::from_min_size(
                            Pos2::new(if rtl { card.left() + 12.0 } else { card.right() - 12.0 - pill_w }, card.top() + 26.0),
                            Vec2::new(pill_w, 22.0),
                        );
                        p.rect_filled(pill, CornerRadius::same(11), c.surf3.gamma_multiply(0.75));
                        p.circle_filled(Pos2::new(pill.left() + 13.0, pill.center().y), 3.4, pill_col.gamma_multiply(if online { 1.0 } else { pulse }));
                        p.text(Pos2::new(pill.left() + 22.0, pill.center().y), Align2::LEFT_CENTER, pill_txt, reg(10.5), pill_col);
                        // action buttons
                        let bw = (iw - 24.0 - 8.0) / 2.0;
                        let b1 = Rect::from_min_size(Pos2::new(card.left() + 12.0, card.top() + 92.0), Vec2::new(bw, 38.0));
                        let b2 = Rect::from_min_size(Pos2::new(b1.right() + 8.0, card.top() + 92.0), Vec2::new(bw, 38.0));
                        for (i, (br, glyph, label, id)) in [
                            (b1, IC_REFRESH_CCW, T(tr("Find again", "ابحث مجددًا")), "set_find_pc"),
                            (b2, IC_TRASH, T(tr("Forget PC", "انسَ الحاسوب")), "set_forget_pc"),
                        ]
                        .into_iter()
                        .enumerate()
                        {
                            let r = tap(ui, br, id);
                            p.rect_filled(br, CornerRadius::same(12), if r.hovered() { c.surf3 } else { c.bg.gamma_multiply(0.55) });
                            p.rect_stroke(br, CornerRadius::same(12), Stroke::new(1.0, c.border), egui::StrokeKind::Inside);
                            let f = medium(12.5);
                            let tw = ui.fonts_mut(|fnt| fnt.layout_no_wrap(label.clone(), f.clone(), c.text).size().x);
                            let total = tw + 22.0;
                            let sx = br.center().x - total * 0.5;
                            paint_icon(&p, Pos2::new(sx + 7.0, br.center().y), glyph, 13.5, if i == 0 { c.accent } else { c.muted });
                            p.text(Pos2::new(sx + 20.0, br.center().y), Align2::LEFT_CENTER, label, f, c.text);
                            if r.clicked() {
                                if i == 0 {
                                    if let Ok(mut cmd) = net_cmd().lock() {
                                        cmd.rediscover = true;
                                    }
                                } else {
                                    if let Ok(mut cmd) = net_cmd().lock() {
                                        cmd.forget = true;
                                    }
                                    app.conn = Conn::default();
                                    app.ip_input.clear();
                                    if app.kb_open && app.kb_target_ip {
                                        app.ime_sel_start = 0;
                                        app.ime_sel_end = 0;
                                        app.ime_push_text("", 0, 0);
                                    }
                                }
                            }
                        }
                        // manual IP row
                        let iy = card.top() + 138.0;
                        let connect_w = 86.0;
                        let field = Rect::from_min_size(Pos2::new(card.left() + 12.0, iy), Vec2::new(iw - 24.0 - connect_w - 8.0, 42.0));
                        p.rect_filled(field, CornerRadius::same(13), c.bg);
                        p.rect_stroke(field, CornerRadius::same(13), Stroke::new(1.0, if app.kb_open && app.kb_target_ip { c.accent_soft } else { c.border_hi }), egui::StrokeKind::Inside);
                        let ip_active = app.kb_open && app.kb_target_ip;
                        {
                            let ft = tap(ui, field, "set_ip_field");
                            if ft.clicked() && !ip_active {
                                app.open_ime(true);
                            }
                        }
                        draw_custom_field(
                            ui,
                            Rect::from_min_size(Pos2::new(field.left() + 12.0, field.top() + 10.0), Vec2::new(field.width() - 24.0, 22.0)),
                            &app.ip_input,
                            tr("PC IP address · e.g. 192.168.1.20", "عنوان IP للحاسوب · مثال 192.168.1.20"),
                            rtl,
                            ip_active,
                            c,
                            t,
                            13.5,
                        );
                        let cbtn = Rect::from_min_size(Pos2::new(field.right() + 8.0, iy), Vec2::new(connect_w, 42.0));
                        let cr = tap(ui, cbtn, "set_ip_connect");
                        p.rect_filled(cbtn, CornerRadius::same(13), if cr.hovered() { c.accent } else { c.accent_bg });
                        p.rect_stroke(cbtn, CornerRadius::same(13), Stroke::new(1.0, c.accent_soft), egui::StrokeKind::Inside);
                        p.text(cbtn.center(), Align2::CENTER_CENTER, T(tr("Connect", "اتصل")), medium(13.0), if cr.hovered() { c.on_accent } else { c.accent });
                        if cr.clicked() {
                            app.connect_ip(ctx);
                            app.close_ime();
                        }

                        // ============================== APPEARANCE ==============================
                        let card = alloc(ui, 206.0);
                        p.rect_filled(card, CornerRadius::same(20), c.surf2);
                        p.rect_stroke(card, CornerRadius::same(20), Stroke::new(1.0, c.border), egui::StrokeKind::Inside);
                        p.text(
                            Pos2::new(if rtl { card.right() - 16.0 } else { card.left() + 16.0 }, card.top() + 18.0),
                            if rtl { Align2::RIGHT_CENTER } else { Align2::LEFT_CENTER },
                            T(tr("APPEARANCE & LANGUAGE", "المظهر واللغة")),
                            reg(11.0),
                            c.dim,
                        );
                        let pad = 12.0;
                        let half = (iw - 2.0 * pad - 8.0) / 2.0;
                        // theme row
                        let ty = card.top() + 32.0;
                        for (i, (label_en, label_ar, glyph)) in [("Dark", "داكن", IC_MOON), ("Light", "فاتح", IC_SUN)].iter().enumerate() {
                            let br = Rect::from_min_size(Pos2::new(card.left() + pad + i as f32 * (half + 8.0), ty), Vec2::new(half, 44.0));
                            let sel = if i == 0 { !light } else { light };
                            let r = tap(ui, br, ("set_theme_seg", i));
                            p.rect_filled(br, CornerRadius::same(14), if sel { c.accent_bg } else if r.hovered() { c.surf3 } else { c.bg.gamma_multiply(0.55) });
                            p.rect_stroke(br, CornerRadius::same(14), Stroke::new(1.0, if sel { c.accent_soft } else { c.border }), egui::StrokeKind::Inside);
                            let lab = T(tr(label_en, label_ar));
                            let f = medium(14.0);
                            let tw = ui.fonts_mut(|fnt| fnt.layout_no_wrap(lab.clone(), f.clone(), c.text).size().x);
                            let total = tw + 24.0;
                            let sx = br.center().x - total * 0.5;
                            paint_icon(&p, Pos2::new(sx + 8.0, br.center().y), glyph, 14.5, if sel { c.accent } else { c.muted });
                            p.text(Pos2::new(sx + 24.0, br.center().y), Align2::LEFT_CENTER, lab, f, if sel { c.accent } else { c.text });
                            if r.clicked() && !sel {
                                app.set_theme(ctx, i == 1);
                            }
                        }
                        // language row (English stays left, العربية right in both directions)
                        let ly = ty + 52.0;
                        for (i, (label, sel)) in [("English", !is_ar()), ("العربية", is_ar())].iter().enumerate() {
                            let br = Rect::from_min_size(Pos2::new(card.left() + pad + i as f32 * (half + 8.0), ly), Vec2::new(half, 44.0));
                            let r = tap(ui, br, ("set_lang_seg", i));
                            p.rect_filled(br, CornerRadius::same(14), if *sel { c.accent_bg } else if r.hovered() { c.surf3 } else { c.bg.gamma_multiply(0.55) });
                            p.rect_stroke(br, CornerRadius::same(14), Stroke::new(1.0, if *sel { c.accent_soft } else { c.border }), egui::StrokeKind::Inside);
                            let lab = T(label);
                            let f = medium(14.0);
                            let tw = ui.fonts_mut(|fnt| fnt.layout_no_wrap(lab.clone(), f.clone(), c.text).size().x);
                            let total = tw + 24.0;
                            let sx = br.center().x - total * 0.5;
                            paint_icon(&p, Pos2::new(sx + 8.0, br.center().y), IC_GLOBE, 14.5, if *sel { c.accent } else { c.muted });
                            p.text(Pos2::new(sx + 24.0, br.center().y), Align2::LEFT_CENTER, lab, f, if *sel { c.accent } else { c.text });
                            if r.clicked() && !*sel {
                                app.set_language(i == 1);
                            }
                        }
                        // animations row
                        let ay = ly + 52.0;
                        let arow = Rect::from_min_size(Pos2::new(card.left() + pad, ay), Vec2::new(iw - 2.0 * pad, 46.0));
                        p.rect_filled(arow, CornerRadius::same(14), c.bg.gamma_multiply(0.55));
                        let ax = if rtl { arow.right() - 14.0 } else { arow.left() + 14.0 };
                        let aal = if rtl { Align2::RIGHT_CENTER } else { Align2::LEFT_CENTER };
                        p.text(Pos2::new(ax, arow.center().y - 8.0), aal, T(tr("Animations", "الحركات والانتقالات")), medium(13.5), c.text);
                        p.text(Pos2::new(ax, arow.center().y + 10.0), aal, T(tr("smooth transitions and motion", "انتقالات وحركة ناعمة")), reg(11.0), c.dim);
                        let tg_rect = Rect::from_center_size(
                            Pos2::new(if rtl { arow.left() + 13.0 + 23.0 } else { arow.right() - 13.0 - 23.0 }, arow.center().y),
                            Vec2::new(46.0, 26.0),
                        );
                        let ar = tap(ui, tg_rect, "set_anim_toggle");
                        let on = app.settings.animations;
                        p.rect_filled(tg_rect, CornerRadius::same(13), if on { c.accent } else { c.surf3 });
                        let knob_x = if on { tg_rect.right() - 13.0 } else { tg_rect.left() + 13.0 };
                        p.circle_filled(Pos2::new(knob_x, tg_rect.center().y), 9.0, if light { Color32::WHITE } else { Color32::from_rgb(20, 20, 22) });
                        if ar.clicked() {
                            let v = !app.settings.animations;
                            app.set_animations(v);
                        }

                        // ============================== SOFTWARE UPDATE ==============================
                        let upd_state: u8 = if app.upd_latest.is_some() {
                            1
                        } else if app.upd_checking && !app.upd_checked {
                            0
                        } else if app.upd_err.is_some() {
                            2
                        } else {
                            3
                        };
                        let dl = app.upd_dl.clone();
                        let dl_active = dl.as_ref().map(|d| d.active).unwrap_or(false);
                        let dl_path = dl.as_ref().and_then(|d| d.path.clone()).filter(|p| std::path::Path::new(p).is_file());
                        let dl_err = dl.as_ref().and_then(|d| d.err.clone());
                        let note = app.upd_install_note.clone().unwrap_or_default();
                        let note_txt = if note == "permission" {
                            Some(T(tr("Allow \"install unknown apps\" for OpenStudio, come back and tap Install.", "اسمح بتثبيت التطبيقات غير المعروفة لـ OpenStudio، ثم ارجع واضغط تثبيت.")))
                        } else if note == "installer" || note == "installing" {
                            Some(T(tr("Follow the system installer to finish updating.", "اتبع مثبّت النظام لإكمال التحديث.")))
                        } else if let Some(rest) = note.strip_prefix("error: ") {
                            Some(format!("{}: {}", tr("Installer error", "خطأ المثبّت"), rest))
                        } else {
                            None
                        };
                        let card_h = match upd_state {
                            0 => 66.0,
                            2 => 96.0,
                            3 => 92.0,
                            _ => {
                                let mut h0 = 156.0;
                                if dl_active {
                                    h0 = 172.0;
                                } else if dl_err.is_some() {
                                    h0 = 186.0;
                                } else if note_txt.is_some() {
                                    h0 = 188.0;
                                }
                                h0
                            }
                        };
                        let card = alloc(ui, card_h);
                        let accent_card = upd_state == 1;
                        p.rect_filled(card, CornerRadius::same(20), if accent_card { c.accent_bg } else { c.surf2 });
                        p.rect_stroke(card, CornerRadius::same(20), Stroke::new(1.0, if accent_card { c.accent_soft } else { c.border }), egui::StrokeKind::Inside);
                        p.text(
                            Pos2::new(if rtl { card.right() - 16.0 } else { card.left() + 16.0 }, card.top() + 18.0),
                            if rtl { Align2::RIGHT_CENTER } else { Align2::LEFT_CENTER },
                            T(tr("SOFTWARE UPDATE", "تحديث البرنامج")),
                            reg(11.0),
                            if accent_card { c.accent } else { c.dim },
                        );
                        match upd_state {
                            0 => {
                                let pc = Pos2::new(if rtl { card.right() - 34.0 } else { card.left() + 34.0 }, card.top() + 40.0);
                                let pulse = 0.55 + 0.45 * ((t * 4.0).sin() as f32).abs();
                                paint_icon(&p, pc, IC_LOADER, 17.0, c.accent.gamma_multiply(pulse));
                                p.text(
                                    Pos2::new(if rtl { pc.x - 18.0 } else { pc.x + 18.0 }, pc.y),
                                    if rtl { Align2::RIGHT_CENTER } else { Align2::LEFT_CENTER },
                                    T(tr("Checking for updates…", "جارٍ التحقق من التحديثات…")),
                                    medium(14.0),
                                    c.text,
                                );
                            }
                            2 => {
                                let ec = Pos2::new(if rtl { card.right() - 34.0 } else { card.left() + 34.0 }, card.top() + 42.0);
                                paint_icon(&p, ec, IC_ALERT, 17.0, c.amber);
                                p.text(
                                    Pos2::new(if rtl { ec.x - 18.0 } else { ec.x + 18.0 }, card.top() + 35.0),
                                    if rtl { Align2::RIGHT_CENTER } else { Align2::LEFT_CENTER },
                                    T(tr("Couldn't check for updates", "تعذّر التحقق من التحديثات")),
                                    medium(14.0),
                                    c.text,
                                );
                                let err_s = T(tr("Check your internet connection.", "تحقق من اتصال الإنترنت."));
                                p.text(
                                    Pos2::new(if rtl { ec.x - 18.0 } else { ec.x + 18.0 }, card.top() + 55.0),
                                    if rtl { Align2::RIGHT_CENTER } else { Align2::LEFT_CENTER },
                                    err_s,
                                    reg(11.5),
                                    c.muted,
                                );
                                let rw = 74.0;
                                let rb = Rect::from_min_size(Pos2::new(if rtl { card.left() + 14.0 } else { card.right() - 14.0 - rw }, card.top() + 54.0), Vec2::new(rw, 30.0));
                                let rr = tap(ui, rb, "set_upd_retry");
                                p.rect_filled(rb, CornerRadius::same(15), if rr.hovered() { c.surf3 } else { c.surf });
                                p.rect_stroke(rb, CornerRadius::same(15), Stroke::new(1.0, c.border_hi), egui::StrokeKind::Inside);
                                p.text(rb.center(), Align2::CENTER_CENTER, T(tr("Retry", "إعادة")), medium(12.0), c.text);
                                if rr.clicked() && !app.upd_checking {
                                    app.upd_checking = true;
                                    app.upd_manual = false;
                                    spawn_update_check(app.tx.clone(), ctx.clone());
                                }
                            }
                            3 => {
                                let ic = Pos2::new(if rtl { card.right() - 36.0 } else { card.left() + 36.0 }, card.top() + 50.0);
                                let irc = Rect::from_center_size(ic, Vec2::splat(36.0));
                                p.circle_filled(ic, 18.0, c.green.gamma_multiply(0.16));
                                paint_icon(&p, ic, IC_CHECK, 17.0, c.green);
                                let tx = if rtl { ic.x - 28.0 } else { ic.x + 28.0 };
                                let tal = if rtl { Align2::RIGHT_CENTER } else { Align2::LEFT_CENTER };
                                p.text(Pos2::new(tx, card.top() + 42.0), tal, T(tr("You're up to date", "لديك أحدث إصدار")), medium(14.5), c.text);
                                p.text(
                                    Pos2::new(tx, card.top() + 62.0),
                                    tal,
                                    format!("{} v{} · {}", tr("OpenStudio", "OpenStudio"), APP_VERSION, tr("latest version", "أحدث إصدار")),
                                    reg(11.5),
                                    c.muted,
                                );
                                let _ = irc;
                            }
                            _ => {
                                let u = app.upd_latest.clone().unwrap();
                                let ic = Pos2::new(if rtl { card.right() - 36.0 } else { card.left() + 36.0 }, card.top() + 48.0);
                                let irc = Rect::from_center_size(ic, Vec2::splat(38.0));
                                p.rect_filled(irc, CornerRadius::same(13), c.accent.gamma_multiply(0.18));
                                paint_icon(&p, ic, IC_DOWNLOAD, 17.0, c.accent);
                                let tx = if rtl { ic.x - 28.0 } else { ic.x + 28.0 };
                                let tal = if rtl { Align2::RIGHT_CENTER } else { Align2::LEFT_CENTER };
                                p.text(Pos2::new(tx, card.top() + 38.0), tal, T(tr("Update available", "يتوفر تحديث")), medium(14.5), c.text);
                                p.text(
                                    Pos2::new(tx, card.top() + 57.0),
                                    tal,
                                    format!("v{} -> v{} · {} v{}", APP_VERSION, u.version, tr("OpenStudio", "OpenStudio"), u.version),
                                    reg(11.5),
                                    c.muted,
                                );
                                // version chip at the end side
                                let chip_w = 62.0;
                                let chip = Rect::from_min_size(Pos2::new(if rtl { card.left() + 14.0 } else { card.right() - 14.0 - chip_w }, card.top() + 26.0), Vec2::new(chip_w, 24.0));
                                p.rect_filled(chip, CornerRadius::same(12), c.accent);
                                p.text(chip.center(), Align2::CENTER_CENTER, format!("v{}", u.version), medium(11.5), c.on_accent);
                                // action button
                                let btn_r = Rect::from_min_size(Pos2::new(card.left() + 14.0, card.top() + 86.0), Vec2::new(iw - 28.0, 44.0));
                                let btn_label = if dl_active {
                                    T(tr("Downloading update…", "جارٍ تنزيل التحديث…"))
                                } else if dl_path.is_some() {
                                    T(tr("Install update", "تثبيت التحديث"))
                                } else if dl_err.is_some() {
                                    T(tr("Try download again", "إعادة التنزيل"))
                                } else {
                                    T(tr("Download & install", "تنزيل وتثبيت"))
                                };
                                let br = tap(ui, btn_r, "set_upd_action");
                                let enabled = !dl_active;
                                let bg = if !enabled { c.surf3 } else if br.hovered() { c.accent.gamma_multiply(0.88) } else { c.accent };
                                p.rect_filled(btn_r, CornerRadius::same(22), bg);
                                let fg = if enabled { c.on_accent } else { c.muted };
                                let f = medium(14.0);
                                let tw = ui.fonts_mut(|fnt| fnt.layout_no_wrap(btn_label.clone(), f.clone(), fg).size().x);
                                let total = tw + 22.0;
                                let sx = btn_r.center().x - total * 0.5;
                                paint_icon(&p, Pos2::new(sx + 7.0, btn_r.center().y), if dl_active { IC_LOADER } else { IC_DOWNLOAD }, 15.0, fg);
                                p.text(Pos2::new(sx + 22.0, btn_r.center().y), Align2::LEFT_CENTER, btn_label, f, fg);
                                if dl_active {
                                    let frac = dl.as_ref().map(|d| if d.total > 0 { (d.done as f32 / d.total as f32).clamp(0.0, 1.0) } else { 0.0 }).unwrap_or(0.0);
                                    let bar = Rect::from_min_size(Pos2::new(card.left() + 16.0, card.top() + 138.0), Vec2::new(iw - 32.0, 6.0));
                                    p.rect_filled(bar, CornerRadius::same(3), c.surf3);
                                    let fill = Rect::from_min_size(bar.min, Vec2::new((bar.width() * frac).max(6.0), bar.height()));
                                    p.rect_filled(fill, CornerRadius::same(3), c.accent);
                                    let info = if let Some(d) = dl.as_ref() {
                                        if d.total > 0 {
                                            format!("{} / {} · {:.0}%", fmt_mb_short(d.done), fmt_mb_short(d.total), frac * 100.0)
                                        } else {
                                            fmt_mb_short(d.done)
                                        }
                                    } else {
                                        String::new()
                                    };
                                    p.text(Pos2::new(card.center().x, card.top() + 156.0), Align2::CENTER_CENTER, info, reg(11.0), c.muted);
                                } else if let Some(e) = &dl_err {
                                    let msg = format!("{}: {}", tr("Download failed", "فشل التنزيل"), truncate_chars(e, 64));
                                    p.text(Pos2::new(card.center().x, card.top() + 150.0), Align2::CENTER_CENTER, T(&msg), reg(11.0), c.red);
                                } else if let Some(n) = &note_txt {
                                    let lines = wrap_logical(ui, n, reg(11.0), iw - 40.0);
                                    for (li, ln) in lines.iter().take(2).enumerate() {
                                        p.text(Pos2::new(card.center().x, card.top() + 148.0 + li as f32 * 16.0), Align2::CENTER_CENTER, T(ln), reg(11.0), if note.starts_with("error") { c.red } else { c.amber });
                                    }
                                }
                                if br.clicked() && !dl_active {
                                    if let Some(pth) = &dl_path {
                                        app.upd_install_note = Some("installing".into());
                                        abridge::install_apk(pth);
                                    } else if let Some(url) = u.apk_url.clone().or_else(|| if u.page_url.ends_with(".apk") { Some(u.page_url.clone()) } else { None }) {
                                        app.upd_dl = Some(UpdDownload { version: u.version.clone(), active: true, done: 0, total: 0, path: None, err: None });
                                        app.upd_install_note = None;
                                        spawn_update_download(app.tx.clone(), ctx.clone(), url, u.version.clone());
                                    } else {
                                        app.upd_dl = Some(UpdDownload { version: u.version.clone(), active: false, done: 0, total: 0, path: None, err: Some("no APK asset in the release".into()) });
                                    }
                                }
                            }
                        }

                        // ============================== ABOUT ROW ==============================
                        let card = alloc(ui, 74.0);
                        let r = tap(ui, card, "set_about_row");
                        p.rect_filled(card, CornerRadius::same(20), if r.hovered() { c.surf3 } else { c.surf2 });
                        p.rect_stroke(card, CornerRadius::same(20), Stroke::new(1.0, c.border), egui::StrokeKind::Inside);
                        let logo_c = Pos2::new(if rtl { card.right() - 38.0 } else { card.left() + 38.0 }, card.center().y);
                        if let Some(tex) = &app.logo_tex {
                            let img = egui::Image::new(egui::load::SizedTexture::new(tex.id(), Vec2::splat(40.0))).corner_radius(12);
                            img.paint_at(ui, Rect::from_center_size(logo_c, Vec2::splat(40.0)));
                        } else {
                            p.rect_filled(Rect::from_center_size(logo_c, Vec2::splat(40.0)), CornerRadius::same(12), c.accent_bg);
                            paint_icon(&p, logo_c, IC_SPARKLES, 18.0, c.accent);
                        }
                        let tx = if rtl { logo_c.x - 30.0 } else { logo_c.x + 30.0 };
                        let tal = if rtl { Align2::RIGHT_CENTER } else { Align2::LEFT_CENTER };
                        p.text(Pos2::new(tx, card.center().y - 10.0), tal, T(tr("About OpenStudio", "حول OpenStudio")), medium(15.0), c.text);
                        p.text(
                            Pos2::new(tx, card.center().y + 11.0),
                            tal,
                            T(&format!("{} {} · {}, {}", tr("Version", "الإصدار"), APP_VERSION, tr("by", "بواسطة"), "themdc (mdc385 · Xoventic)")),
                            reg(11.5),
                            c.muted,
                        );
                        let chx = if rtl { card.left() + 24.0 } else { card.right() - 24.0 };
                        let dir = if rtl { -1.0_f32 } else { 1.0_f32 };
                        p.line_segment([Pos2::new(chx - 3.0 * dir, card.center().y - 5.0), Pos2::new(chx + 2.0 * dir, card.center().y)], Stroke::new(1.6, c.muted));
                        p.line_segment([Pos2::new(chx + 2.0 * dir, card.center().y), Pos2::new(chx - 3.0 * dir, card.center().y + 5.0)], Stroke::new(1.6, c.muted));
                        if r.clicked() {
                            app.sheet = SheetKind::About;
                            app.sheet_drag = 0.0;
                            app.sheet_drag_start = None;
                        }
                        ui.add_space(safe_bottom.min(14.0) + 10.0);
                        let _ = light;
                    });
                });
            });
        });
    });
}

fn wrap_words(ui: &egui::Ui, text: &str, font: FontId, max_w: f32) -> Vec<String> {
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

fn draw_about_sheet(app: &mut MobileApp, ctx: &egui::Context, screen: Rect, safe_bottom: f32, ek: f32, ime: f32) {
    let _ = ime;
    let c = pal();
    let rtl = is_ar();
    let w = screen.width();
    let sheet = sheet_geom(app, SheetKind::About, screen, ek, ime);
    if sheet.height() < 120.0 {
        return;
    }
    let cx = sheet.center().x;
    egui::Area::new(egui::Id::new("sheet_about")).order(egui::Order::Foreground).fixed_pos(Pos2::ZERO).show(ctx, |ui| {
        let (full, _) = ui.allocate_exact_size(screen.size(), Sense::click());
        let p = ui.painter().clone();
        p.rect_filled(full, CornerRadius::same(0), Color32::from_black_alpha((150.0 * ek) as u8));
        p.rect_filled(sheet, CornerRadius::same(30), c.surf);
        p.rect_stroke(sheet, CornerRadius::same(30), Stroke::new(1.0, c.border_hi), egui::StrokeKind::Inside);
        // grab handle + title (no close button: drag the handle down or tap outside)
        p.rect_filled(Rect::from_center_size(Pos2::new(cx, sheet.top() + 11.0), Vec2::new(42.0, 4.0)), CornerRadius::same(2), c.border_hi);
        p.text(Pos2::new(cx, sheet.top() + 36.0), Align2::CENTER_CENTER, T(tr("About", "حول")), medium(19.0), c.text);

        // logo + name + version
        let logo_c = Pos2::new(cx, sheet.top() + 104.0);
        let lr = Rect::from_center_size(logo_c, Vec2::splat(84.0));
        if let Some(tex) = &app.logo_tex {
            let img = egui::Image::new(egui::load::SizedTexture::new(tex.id(), Vec2::splat(84.0))).corner_radius(22);
            img.paint_at(ui, lr);
        } else {
            p.rect_filled(lr, CornerRadius::same(22), c.accent_bg);
            paint_icon(&p, logo_c, IC_SPARKLES, 32.0, c.accent);
        }
        p.text(Pos2::new(cx, sheet.top() + 168.0), Align2::CENTER_CENTER, "OpenStudio", medium(26.0), c.text);
        let ver = T(&format!("{} {} · {}", tr("Version", "الإصدار"), APP_VERSION, tr("Android", "أندرويد")));
        p.text(Pos2::new(cx, sheet.top() + 192.0), Align2::CENTER_CENTER, ver, reg(12.5), c.muted);

        // what the app is
        let iw = (w - 44.0).max(200.0);
        let x0 = sheet.left() + 22.0;
        let desc = T(tr(
            "OpenStudio is a local AI image studio for Windows with an Android remote. Your own PC generates the pictures with ComfyUI while your phone writes the prompts, picks the model and keeps the results — nothing is sent to the cloud.",
            "OpenStudio هو استوديو صور محلي بالذكاء الاصطناعي للحاسوب مع تطبيق أندرويد للتحكم عن بُعد. حاسوبك يولّد الصور عبر ComfyUI بينما يكتب هاتفك الأوصاف ويختار النموذج ويحفظ النتائج — دون إرسال أي شيء إلى السحابة.",
        ));
        let dfont = reg(13.0);
        let lines = wrap_logical(ui, &desc, dfont.clone(), iw - 34.0);
        let desc_h = 30.0 + lines.len() as f32 * 19.5;
        let dcard = Rect::from_min_size(Pos2::new(x0, sheet.top() + 214.0), Vec2::new(iw, desc_h));
        p.rect_filled(dcard, CornerRadius::same(18), c.surf2);
        p.rect_stroke(dcard, CornerRadius::same(18), Stroke::new(1.0, c.border), egui::StrokeKind::Inside);
        for (i, ln) in lines.iter().enumerate() {
            let ly = dcard.top() + 18.0 + i as f32 * 19.5;
            if rtl {
                p.text(Pos2::new(dcard.right() - 17.0, ly), Align2::RIGHT_CENTER, T(ln), dfont.clone(), c.muted);
            } else {
                p.text(Pos2::new(dcard.left() + 17.0, ly), Align2::LEFT_CENTER, T(ln), dfont.clone(), c.muted);
            }
        }

        // creator
        let ccard = Rect::from_min_size(Pos2::new(x0, dcard.bottom() + 14.0), Vec2::new(iw, 96.0));
        p.rect_filled(ccard, CornerRadius::same(18), c.accent_bg);
        p.rect_stroke(ccard, CornerRadius::same(18), Stroke::new(1.0, c.accent_soft), egui::StrokeKind::Inside);
        p.text(Pos2::new(cx, ccard.top() + 22.0), Align2::CENTER_CENTER, T(tr("CREATED BY", "من إنشاء")), reg(10.5), c.dim);
        p.text(Pos2::new(cx, ccard.top() + 47.0), Align2::CENTER_CENTER, "themdc (mdc385 · Xoventic)", medium(19.0), c.accent);
        p.text(
            Pos2::new(cx, ccard.top() + 72.0),
            Align2::CENTER_CENTER,
            T(tr("Designer & developer of OpenStudio", "مصمّم ومطوّر OpenStudio")),
            reg(12.0),
            c.muted,
        );

        // copyright
        p.text(
            Pos2::new(cx, sheet.bottom() - safe_bottom.min(18.0) - 18.0),
            Align2::CENTER_CENTER,
            "© 2026 themdc (mdc385 · Xoventic) · OpenStudio",
            reg(11.0),
            c.dim,
        );
    });
}

fn picker_sheet_h(app: &MobileApp) -> f32 {
    if app.picker_mode == 0 {
        let n = if app.models_known { app.avail.len() } else { MODELS.len() }.max(1) as f32;
        54.0 + n * 72.0 + 66.0
    } else {
        212.0
    }
}

fn sheet_full_h(kind: SheetKind, screen: Rect) -> f32 {
    let h = screen.height();
    match kind {
        SheetKind::Settings | SheetKind::About => (h * 0.86).clamp(430.0, (h - 24.0).max(380.0)),
        _ => 0.0,
    }
}

/// Sheet rectangle for the current animation / drag state. Settings & About slide up to ~86% of
/// the screen and can be pulled further down by the handle at the top.
fn sheet_geom(app: &MobileApp, kind: SheetKind, screen: Rect, ek: f32, ime: f32) -> Rect {
    let full_h = match kind {
        SheetKind::Picker => picker_sheet_h(app),
        SheetKind::Settings | SheetKind::About => sheet_full_h(kind, screen),
        SheetKind::None => 0.0,
    };
    let mut off = (1.0 - ek) * full_h;
    if matches!(kind, SheetKind::Settings | SheetKind::About) {
        off += app.sheet_drag.max(0.0);
    }
    let mut top = screen.bottom() - full_h + off;
    if ime > 12.0 && kind == SheetKind::Settings {
        top = (top - ime.min(full_h * 0.42)).max(screen.top() + 8.0);
    }
    Rect::from_min_max(Pos2::new(screen.left(), top), Pos2::new(screen.right(), top + full_h))
}

fn sheet_top_for(app: &MobileApp, kind: SheetKind, screen: Rect, ek: f32, ime: f32) -> f32 {
    sheet_geom(app, kind, screen, ek, ime).top()
}

fn draw_sheet(app: &mut MobileApp, ctx: &egui::Context, screen: Rect, safe_bottom: f32, ime: f32) {
    if app.sheet != SheetKind::Settings && app.kb_target_ip {
        app.close_ime();
    }
    let s = app.sheet;
    let fresh = s != app.last_sheet;
    app.last_sheet = s;
    if app.sheet_drag_id != s {
        app.sheet_drag = 0.0;
        app.sheet_drag_start = None;
        app.sheet_drag_id = s;
    }
    let k = anim_bool(ctx, "sheet_k", s != SheetKind::None, 0.24);
    if k <= 0.004 {
        return;
    }
    let ek = ease_out(k);
    // backdrop tap to close (above the sheet) — never on the same click that opened the sheet
    let top = sheet_top_for(app, s, screen, ek, ime);
    let mut outside = false;
    ctx.input(|i| {
        if i.pointer.any_click() {
            if let Some(pos) = i.pointer.interact_pos() {
                if pos.y < top {
                    outside = true;
                }
            }
        }
    });
    if !fresh && outside && app.sheet_drag_start.is_none() {
        app.sheet = SheetKind::None;
        app.sheet_drag = 0.0;
        app.sheet_drag_start = None;
        if app.kb_open || app.kb_target_ip {
            app.close_ime();
        }
    }
    // Grab the small handle line at the top of Settings / About: drag it up/down to move the sheet,
    // release past the threshold to close it (no close button needed).
    if !fresh && matches!(s, SheetKind::Settings | SheetKind::About) {
        let full_h = sheet_full_h(s, screen);
        let base_top = sheet_geom(app, s, screen, ek, ime).top() - app.sheet_drag.max(0.0);
        let grip = Rect::from_min_size(Pos2::new(screen.left(), base_top), Vec2::new(screen.width(), 52.0));
        let (pressed, down, ppos) = ctx.input(|i| (i.pointer.any_pressed(), i.pointer.primary_down(), i.pointer.interact_pos().or(i.pointer.latest_pos())));
        if pressed {
            if let Some(p) = ppos {
                if grip.contains(p) {
                    app.sheet_drag_start = Some((p.y, app.sheet_drag));
                }
            }
        }
        if let Some((y0, off0)) = app.sheet_drag_start {
            if down {
                if let Some(p) = ppos {
                    app.sheet_drag = (off0 + (p.y - y0)).clamp(0.0, full_h * 0.6);
                }
                ctx.request_repaint();
            } else {
                app.sheet_drag_start = None;
                let dragged = app.sheet_drag;
                if dragged > (full_h * 0.30).min(170.0) {
                    app.sheet = SheetKind::None;
                    if app.kb_open || app.kb_target_ip {
                        app.close_ime();
                    }
                }
                app.sheet_drag = 0.0;
            }
        }
    }
    if app.sheet == SheetKind::None && k < 0.3 {
        return;
    }
    match app.sheet {
        SheetKind::Picker => draw_picker_sheet(app, ctx, screen, safe_bottom, ek),
        SheetKind::Settings => draw_settings_sheet(app, ctx, screen, safe_bottom, ek, ime),
        SheetKind::About => draw_about_sheet(app, ctx, screen, safe_bottom, ek, ime),
        SheetKind::None => {}
    }
}

fn draw_viewer(app: &mut MobileApp, ctx: &egui::Context, screen: Rect) {
    let Some((chat, item)) = app.viewer else { return };
    if app.locked {
        return;
    }
    let c = pal();
    let Some(Item::Asst(m)) = app.chats.get(chat).and_then(|c| c.items.get(item)) else {
        app.viewer = None;
        return;
    };
    let AsstState::Done { tex, w: iw, h: ih, path, nsfw, .. } = &m.state else {
        app.viewer = None;
        return;
    };
    let tex = tex.clone().or_else(|| path.as_ref().and_then(|p| chat_tex_get(ctx, p)));
    let path = path.clone();
    if *nsfw && !app.nsfw_unlocked {
        app.viewer = None;
        app.pin_open = true;
        app.pin_code.clear();
        app.pin_err = false;
        return;
    }
    let (iw, ih) = (*iw as f32, *ih as f32);
    let k = anim_bool(ctx, "viewer_k", true, 0.20);
    let allow_outside = ctx.input(|i| i.time) - app.viewer_t0 > 0.3;
    egui::Area::new(egui::Id::new("viewer_area")).order(egui::Order::Tooltip).fixed_pos(Pos2::ZERO).show(ctx, |ui| {
        let (full, _) = ui.allocate_exact_size(screen.size(), Sense::click());
        let origin = full.min;
        let sw = screen.width();
        let sh = screen.height();
        let p = ui.painter().clone();
        p.rect_filled(full, CornerRadius::same(0), Color32::from_black_alpha((245.0 * k.clamp(0.0, 1.0)) as u8));
        let avail = Rect::from_min_max(Pos2::new(origin.x + 10.0, origin.y + 70.0), Pos2::new(origin.x + sw - 10.0, origin.y + sh - 80.0));
        let sc = (avail.width() / iw).min(avail.height() / ih) * (0.94 + 0.06 * ease_out(k));
        let size = Vec2::new(iw * sc, ih * sc);
        let rect = Rect::from_center_size(avail.center(), size);
        if let Some(tx) = &tex {
            let img = egui::Image::new(egui::load::SizedTexture::new(tx.id(), size)).corner_radius(14);
            img.paint_at(ui, rect);
        } else {
            p.rect_filled(rect, CornerRadius::same(14), c.surf);
            paint_icon(&p, rect.center(), IC_IMAGE, 30.0, c.dim);
        }
        p.rect_stroke(rect, CornerRadius::same(14), Stroke::new(1.0, Color32::from_rgb(56, 56, 60)), egui::StrokeKind::Inside);
        let btn_bg = Color32::from_rgba_unmultiplied(40, 40, 44, 230);
        let btn_fg = Color32::from_rgb(236, 236, 238);
        let close_rect = Rect::from_center_size(Pos2::new(origin.x + sw - 34.0, origin.y + 34.0), Vec2::splat(44.0));
        let cr = tap(ui, close_rect, "viewer_close");
        p.circle_filled(close_rect.center(), 21.0, btn_bg);
        paint_icon(&p, close_rect.center(), IC_X, 19.0, btn_fg);
        // icon-only Download (save to phone Pictures) + Share buttons, next to the close button
        let dl_rect = Rect::from_center_size(Pos2::new(close_rect.left() - 26.0, origin.y + 34.0), Vec2::splat(44.0));
        let sh_rect = Rect::from_center_size(Pos2::new(dl_rect.left() - 26.0, origin.y + 34.0), Vec2::splat(44.0));
        let dlr = tap(ui, dl_rect, "viewer_download");
        p.circle_filled(dl_rect.center(), 21.0, btn_bg);
        paint_icon(&p, dl_rect.center(), IC_DOWNLOAD, 18.0, if path.is_some() { btn_fg } else { c.dim });
        if dlr.clicked() {
            if let Some(pp) = &path {
                let fname = pp.file_name().map(|x| x.to_string_lossy().to_string()).unwrap_or_else(|| format!("OpenStudio_{}.png", lib_now_millis()));
                if abridge::save_to_pictures(&pp.to_string_lossy(), &fname) {
                    app.toast(msg("Saved to Pictures/Library", "تم الحفظ في الصور/OpenStudio"));
                } else {
                    app.toast(msg("Could not save the image", "تعذّر حفظ الصورة"));
                }
            } else {
                app.toast(msg("Still saving the image…", "جارٍ حفظ الصورة…"));
            }
        }
        let shr = tap(ui, sh_rect, "viewer_share");
        p.circle_filled(sh_rect.center(), 21.0, btn_bg);
        paint_icon(&p, sh_rect.center(), IC_SHARE, 18.0, if path.is_some() { btn_fg } else { c.dim });
        if shr.clicked() {
            if let Some(pp) = &path {
                abridge::share_image(&pp.to_string_lossy());
            }
        }
        p.text(Pos2::new(origin.x + sw * 0.5, origin.y + sh - 38.0), Align2::CENTER_CENTER, T(tr("Tap anywhere to close · saved on your PC", "اضغط في أي مكان للإغلاق · محفوظة على حاسوبك")), reg(12.5), Color32::from_rgb(158, 158, 162));
        let clicked = ui.input(|i| i.pointer.any_click());
        let on_btn = ui.input(|i| i.pointer.interact_pos().map(|pos| close_rect.contains(pos) || dl_rect.contains(pos) || sh_rect.contains(pos)).unwrap_or(false));
        if cr.clicked() || (clicked && !on_btn && allow_outside) {
            app.viewer = None;
        }
        let _ = c;
    });
}

fn draw_pin_overlay(app: &mut MobileApp, ctx: &egui::Context, screen: Rect) {
    if !app.pin_open {
        return;
    }
    let c = pal();
    let k = anim_bool(ctx, "pin_k", true, 0.16);
    let ek = ease_out(k);
    let sw = screen.width();
    let cw = (sw - 44.0).min(344.0);
    let row_h = 50.0_f32;
    let gap = 9.0_f32;
    let card_h = 452.0_f32;
    let card = Rect::from_center_size(Pos2::new(screen.center().x, screen.center().y + (1.0 - ek) * 14.0), Vec2::new(cw, card_h));
    egui::Area::new(egui::Id::new("pin_area")).order(egui::Order::Tooltip).fixed_pos(Pos2::ZERO).show(ctx, |ui| {
        let (full, _bg) = ui.allocate_exact_size(screen.size(), Sense::click());
        let p = ui.painter().clone();
        p.rect_filled(full, CornerRadius::same(0), Color32::from_black_alpha((205.0 * ek) as u8));
        p.rect_filled(card, CornerRadius::same(26), c.surf);
        p.rect_stroke(card, CornerRadius::same(26), Stroke::new(1.0, c.border), egui::StrokeKind::Inside);
        let close_rect = Rect::from_center_size(Pos2::new(card.right() - 28.0, card.top() + 32.0), Vec2::splat(38.0));
        let cr = tap(ui, close_rect, "pin_close");
        p.circle_filled(close_rect.center(), 17.0, c.surf2);
        paint_icon(&p, close_rect.center(), IC_X, 15.0, c.text);
        if cr.clicked() {
            app.pin_open = false;
            app.pin_code.clear();
            app.pin_err = false;
            return;
        }
        let ic = Pos2::new(card.center().x, card.top() + 44.0);
        p.rect_filled(Rect::from_center_size(ic, Vec2::splat(52.0)), CornerRadius::same(17), c.accent_bg);
        paint_icon(&p, ic, IC_LOCK, 24.0, c.accent);
        let ty = card.top() + 94.0;
        p.text(Pos2::new(card.center().x, ty), Align2::CENTER_CENTER, T(tr("Secret code required", "الرمز السري مطلوب")), medium(18.0), c.text);
        let sub_lines = wrap_logical(ui, tr("Enter the 3-digit secret code to view NSFW-locked images.", "أدخل الرمز السري المكوّن من 3 أرقام لعرض الصور المقفلة (NSFW)."), reg(12.0), cw - 48.0);
        for (li, ln) in sub_lines.iter().take(2).enumerate() {
            p.text(Pos2::new(card.center().x, ty + 24.0 + li as f32 * 16.0), Align2::CENTER_CENTER, T(ln), reg(12.0), c.muted);
        }
        let dots_y = ty + 76.0;
        let dot_col = if app.pin_err { c.red } else { c.accent };
        for i in 0..3 {
            let cx = card.center().x + (i as f32 - 1.0) * 30.0;
            let dc = Pos2::new(cx, dots_y);
            if i < app.pin_code.len() {
                p.circle_filled(dc, 7.0, dot_col);
            } else {
                p.circle_stroke(dc, 6.5, Stroke::new(1.5, c.border_hi));
            }
        }
        if app.pin_err {
            p.text(Pos2::new(card.center().x, dots_y + 22.0), Align2::CENTER_CENTER, T(tr("Wrong code — try again", "الرمز غير صحيح — حاول مجددًا")), reg(11.5), c.red);
        }
        let keys: [(&str, u8); 12] = [("1", 1), ("2", 1), ("3", 1), ("4", 1), ("5", 1), ("6", 1), ("7", 1), ("8", 1), ("9", 1), ("<>", 2), ("0", 1), ("ok", 3)];
        let kw = (cw - 48.0 - 2.0 * gap) / 3.0;
        let ky0 = dots_y + 38.0;
        let x0 = card.left() + 24.0;
        for (idx, (label, kind)) in keys.iter().enumerate() {
            let col = idx % 3;
            let row = idx / 3;
            let rect = Rect::from_min_size(Pos2::new(x0 + col as f32 * (kw + gap), ky0 + row as f32 * (row_h + gap)), Vec2::new(kw, row_h));
            let resp = tap(ui, rect, ("pinkey", idx));
            let hv = resp.is_pointer_button_down_on() || resp.hovered();
            let bg = if *kind == 3 { c.accent } else if hv { c.surf3 } else { c.surf2 };
            p.rect_filled(rect, CornerRadius::same(15), bg);
            p.rect_stroke(rect, CornerRadius::same(15), Stroke::new(1.0, if *kind == 3 { c.accent } else { c.border }), egui::StrokeKind::Inside);
            match *kind {
                2 => paint_icon(&p, rect.center(), IC_X, 18.0, c.text),
                3 => {
                    p.text(rect.center(), Align2::CENTER_CENTER, T(tr("Unlock", "فتح")), medium(15.0), c.on_accent);
                }
                _ => {
                    p.text(rect.center(), Align2::CENTER_CENTER, *label, medium(20.0), c.text);
                }
            }
            if resp.clicked() {
                match *kind {
                    1 => {
                        if app.pin_code.len() < 3 {
                            app.pin_err = false;
                            app.pin_code.push_str(label);
                        }
                        if app.pin_code.len() == 3 {
                            if app.pin_code == NSFW_CODE {
                                app.nsfw_unlocked = true;
                                app.pin_open = false;
                                app.pin_code.clear();
                                app.pin_err = false;
                                app.toast(msg("NSFW images unlocked for this session", "تم فتح الصور المقفلة لهذه الجلسة"));
                            } else {
                                app.pin_err = true;
                                app.pin_code.clear();
                            }
                        }
                    }
                    2 => {
                        app.pin_code.pop();
                        app.pin_err = false;
                    }
                    3 => {
                        if app.pin_code == NSFW_CODE {
                            app.nsfw_unlocked = true;
                            app.pin_open = false;
                            app.pin_code.clear();
                            app.pin_err = false;
                            app.toast(msg("NSFW images unlocked for this session", "تم فتح الصور المقفلة لهذه الجلسة"));
                        } else {
                            app.pin_err = true;
                            app.pin_code.clear();
                        }
                    }
                    _ => {}
                }
            }
        }
    });
}

/// "Rename chat" dialog (uses the device keyboard through the hidden EditText bridge).
fn draw_rename_dialog(app: &mut MobileApp, ctx: &egui::Context, screen: Rect, ime: f32) {
    if !app.rename_open || app.locked {
        return;
    }
    let c = pal();
    let rtl = is_ar();
    let k = anim_bool(ctx, "rename_k", true, 0.16);
    ctx.layer_painter(egui::LayerId::new(egui::Order::Tooltip, egui::Id::new("rename_dim_layer")))
        .rect_filled(screen, CornerRadius::same(0), Color32::from_black_alpha((170.0 * k) as u8));
    let w = screen.width();
    let h = screen.height();
    let cw = (w - 40.0).min(360.0);
    let ch = 190.0_f32;
    let kb = if ime > 12.0 { ime } else { 0.0 };
    egui::Area::new(egui::Id::new("rename_area")).order(egui::Order::Tooltip).fixed_pos(Pos2::ZERO).show(ctx, |ui| {
        let (full, _) = ui.allocate_exact_size(screen.size(), Sense::click());
        let origin = full.min;
        let p = ui.painter().clone();
        let card = Rect::from_center_size(
            Pos2::new(origin.x + w * 0.5, origin.y + (h - kb * 0.55 - 30.0) * 0.5),
            Vec2::new(cw, ch),
        );
        p.rect_filled(card.translate(Vec2::new(0.0, 4.0)), CornerRadius::same(24), Color32::from_black_alpha(60));
        p.rect_filled(card, CornerRadius::same(24), c.surf);
        p.rect_stroke(card, CornerRadius::same(24), Stroke::new(1.0, c.border), egui::StrokeKind::Inside);
        // title
        p.text(
            Pos2::new(if rtl { card.right() - 20.0 } else { card.left() + 20.0 }, card.top() + 30.0),
            if rtl { Align2::RIGHT_CENTER } else { Align2::LEFT_CENTER },
            T(tr("Rename chat", "إعادة تسمية المحادثة")),
            medium(17.0),
            c.text,
        );
        // name field (tap -> device keyboard)
        let field = Rect::from_min_size(Pos2::new(card.left() + 18.0, card.top() + 52.0), Vec2::new(cw - 36.0, 46.0));
        let field_active = app.kb_open && app.kb_target_rename;
        p.rect_filled(field, CornerRadius::same(14), c.surf2);
        p.rect_stroke(field, CornerRadius::same(14), Stroke::new(1.0, if field_active { c.accent_soft } else { c.border_hi }), egui::StrokeKind::Inside);
        let fr = field.shrink2(Vec2::new(14.0, 8.0));
        let tt = ui.input(|i| i.time);
        #[cfg(target_os = "android")]
        {
            let ren_font = reg(16.0);
            let ren_snap = app.rename_text.clone();
            let ren_chars: Vec<char> = ren_snap.chars().collect();
            let fld = field_layout(ui, &ren_snap, &ren_font, fr.width(), rtl);
            let sel_now = if field_active { Some((app.ime_sel_start, app.ime_sel_end)) } else { None };
            handle_field_gestures(app, ui, fr, &fld, &ren_snap, &ren_chars, rtl, &ren_font, 0, FieldTarget::Rename);
            paint_field(ui, fr, &app.rename_text, &fld, &ren_chars, sel_now, field_active, app.field_dragging, rtl, c, tt, ren_font.clone(), tr("Chat name…", "اسم المحادثة…"), 1, true);
            draw_field_menu(app, ui, field, rtl, c, tt);
        }
        #[cfg(not(target_os = "android"))]
        {
            let hint = T(tr("Chat name…", "اسم المحادثة…"));
            let mut ed = egui::TextEdit::singleline(&mut app.rename_text)
                .frame(egui::Frame::NONE)
                .hint_text(RichText::new(hint).font(reg(16.0)).color(c.muted))
                .desired_width(f32::INFINITY)
                .font(reg(16.0))
                .text_color(c.text);
            if rtl {
                ed = ed.horizontal_align(egui::Align::RIGHT);
            }
            let er = ui.put(fr, ed);
            if !app.kb_open {
                app.open_ime_rename();
            }
            let _ = er;
        }
        // buttons
        let bh = 42.0_f32;
        let by = card.bottom() - 18.0 - bh;
        let bw = (cw - 36.0 - 10.0) * 0.5;
        let cancel_rect = Rect::from_min_size(Pos2::new(if rtl { card.left() + 18.0 } else { card.right() - 18.0 - bw }, by), Vec2::new(bw, bh));
        let save_rect = Rect::from_min_size(Pos2::new(if rtl { card.left() + 18.0 + bw + 10.0 } else { card.right() - 18.0 - bw - 10.0 - bw }, by), Vec2::new(bw, bh));
        let sr = tap(ui, save_rect, "rename_save");
        p.rect_filled(save_rect, CornerRadius::same(21), if sr.is_pointer_button_down_on() { c.accent_soft } else { c.accent });
        p.text(save_rect.center(), Align2::CENTER_CENTER, T(tr("Save", "حفظ")), medium(14.5), c.on_accent);
        let cr = tap(ui, cancel_rect, "rename_cancel");
        p.rect_filled(cancel_rect, CornerRadius::same(21), c.surf2);
        p.rect_stroke(cancel_rect, CornerRadius::same(21), Stroke::new(1.0, c.border_hi), egui::StrokeKind::Inside);
        p.text(cancel_rect.center(), Align2::CENTER_CENTER, T(tr("Cancel", "إلغاء")), medium(14.5), c.text);
        if sr.clicked() {
            app.finish_rename(true);
        } else if cr.clicked() {
            app.finish_rename(false);
        } else {
            let clicked = ui.input(|i| i.pointer.any_click());
            let pos = ui.input(|i| i.pointer.interact_pos());
            // ignore the very click that opened the dialog (it lands outside the card)
            if clicked && app.rename_open_at.elapsed() > Duration::from_millis(180) && pos.map(|q| !card.contains(q)).unwrap_or(false) {
                app.finish_rename(false);
            }
        }
    });
}

/// Compact, organized notifications: one or two small pills tucked under the status bar (never over
/// the composer / keyboard), newest first, auto-dismiss in ~2 s, same message refreshes instead of stacking.
fn draw_toasts(app: &mut MobileApp, ctx: &egui::Context, screen: Rect, safe_top: f32) {
    if app.toasts.is_empty() {
        return;
    }
    let c = pal();
    let now = Instant::now();
    let mut keep: Vec<bool> = vec![true; app.toasts.len()];
    let live: Vec<usize> = (0..app.toasts.len()).filter(|&i| now.saturating_duration_since(app.toasts[i].born).as_secs_f32() <= 2.1).collect();
    for i in 0..app.toasts.len() {
        if !live.contains(&i) {
            keep[i] = false;
        }
    }
    // newest first, max 2 visible
    let shown: Vec<usize> = live.iter().rev().take(2).cloned().collect();
    let base_y = screen.top() + safe_top.max(14.0) + 22.0;
    let font = medium(12.8);
    for (rank, &idx) in shown.iter().enumerate() {
        let toast = &app.toasts[idx];
        let age = now.saturating_duration_since(toast.born).as_secs_f32();
        let kin = (age / 0.18).clamp(0.0, 1.0);
        let kout = ((2.1 - age) / 0.30).clamp(0.0, 1.0);
        let a = ease_out(kin) * kout;
        let max_w = (screen.width() - 84.0).max(120.0);
        let mut txt = T(&toast.text);
        if ctx.fonts_mut(|f| f.layout_no_wrap(txt.clone(), font.clone(), c.text).size().x) > max_w {
            let mut n = txt.chars().count();
            while n > 4 {
                n -= 1;
                let cut: String = txt.chars().take(n).collect();
                let cand = format!("{}…", cut.trim_end());
                if ctx.fonts_mut(|f| f.layout_no_wrap(cand.clone(), font.clone(), c.text).size().x) <= max_w {
                    txt = cand;
                    break;
                }
            }
        }
        let tw = ctx.fonts_mut(|f| f.layout_no_wrap(txt.clone(), font.clone(), c.text).size().x);
        let y = base_y + rank as f32 * 44.0 - (1.0 - ease_out(kin)) * 10.0;
        let rect = Rect::from_center_size(Pos2::new(screen.center().x, y), Vec2::new(tw + 52.0, 36.0));
        let layer = ctx.layer_painter(egui::LayerId::new(egui::Order::Tooltip, egui::Id::new(("toast", idx))));
        let bg = if LIGHT.load(Ordering::Relaxed) {
            Color32::from_rgba_unmultiplied(30, 30, 34, (240.0 * a) as u8)
        } else {
            Color32::from_rgba_unmultiplied(46, 46, 50, (242.0 * a) as u8)
        };
        layer.rect_filled(rect.translate(Vec2::new(0.0, 3.0)), CornerRadius::same(18), Color32::from_black_alpha((46.0 * a) as u8));
        layer.rect_filled(rect, CornerRadius::same(18), bg);
        layer.rect_stroke(
            rect,
            CornerRadius::same(18),
            Stroke::new(1.0, Color32::from_rgba_unmultiplied(255, 255, 255, (30.0 * a) as u8)),
            egui::StrokeKind::Inside,
        );
        let rtl_t = is_ar();
        let dot_x = if rtl_t { rect.right() - 17.0 } else { rect.left() + 17.0 };
        layer.circle_filled(Pos2::new(dot_x, rect.center().y), 3.0, c.accent.gamma_multiply(a));
        let tx = if rtl_t { rect.right() - 28.0 } else { rect.left() + 28.0 };
        layer.text(
            Pos2::new(tx, rect.center().y),
            if rtl_t { Align2::RIGHT_CENTER } else { Align2::LEFT_CENTER },
            txt,
            font.clone(),
            Color32::from_rgba_unmultiplied(246, 246, 248, (255.0 * a) as u8),
        );
    }
    let mut j = 0;
    app.toasts.retain(|_| {
        let r = keep[j];
        j += 1;
        r
    });
}

// ------------------------------------------------------------------ local library (saved on device)
fn lib_now_millis() -> u128 {
    std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_millis()).unwrap_or(0)
}
fn lib_dir_m() -> PathBuf {
    let d = data_dir().join("library");
    let _ = std::fs::create_dir_all(&d);
    d
}
#[derive(Clone)]
struct LibItem {
    path: PathBuf,
    name: String,
    w: u32,
    h: u32,
    mtime: u64,
    prompt: String,
    model: String,
    nsfw: bool,
}
const NSFW_CODE: &str = "385";
fn path_is_nsfw_m(path: &std::path::Path) -> bool {
    std::fs::read_to_string(path.with_extension("json"))
        .ok()
        .and_then(|t| serde_json::from_str::<serde_json::Value>(&t).ok())
        .and_then(|v| v.get("nsfw").and_then(|x| x.as_bool()))
        .unwrap_or(false)
}
fn set_lib_nsfw_m(path: &std::path::Path, on: bool) {
    let jp = path.with_extension("json");
    let mut v = std::fs::read_to_string(&jp)
        .ok()
        .and_then(|t| serde_json::from_str::<serde_json::Value>(&t).ok())
        .unwrap_or_else(|| json!({}));
    if let Some(o) = v.as_object_mut() {
        o.insert("nsfw".to_string(), json!(on));
    }
    let _ = std::fs::write(&jp, v.to_string());
}
fn scan_library() -> Vec<LibItem> {
    let dir = lib_dir_m();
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
                .and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok())
                .map(|d| d.as_millis() as u64)
                .unwrap_or(0);
            let name = p.file_name().map(|s| s.to_string_lossy().to_string()).unwrap_or_default();
            let mut prompt = String::new();
            let mut model = String::new();
            let mut nsfw = false;
            if let Ok(txt) = std::fs::read_to_string(p.with_extension("json")) {
                if let Ok(v) = serde_json::from_str::<serde_json::Value>(&txt) {
                    prompt = v.get("prompt").and_then(|x| x.as_str()).unwrap_or("").to_string();
                    model = v.get("model").and_then(|x| x.as_str()).unwrap_or("").to_string();
                    nsfw = v.get("nsfw").and_then(|x| x.as_bool()).unwrap_or(false);
                }
            }
            items.push(LibItem { path: p, name, w: w.max(1), h: h.max(1), mtime, prompt, model, nsfw });
        }
    }
    items.sort_by(|a, b| b.mtime.cmp(&a.mtime).then(b.name.cmp(&a.name)));
    items
}
/// Store a finished generation inside the app's private library folder: the PNG bytes that were
/// downloaded are written as-is (no slow re-encode), a JSON sidecar is added, and a small raw-RGBA
/// thumbnail is cached so the Library grid shows it instantly on every later visit.
fn save_library_png(prompt: &str, model: &str, size: &str, secs: f32, png: &[u8], rgba: &[u8], w: usize, h: usize) -> Option<(PathBuf, LibItem)> {
    let dir = lib_dir_m();
    let created = lib_now_millis();
    let stem = format!("os_{created}");
    let path = dir.join(format!("{stem}.png"));
    std::fs::write(&path, png).ok()?;
    let meta = json!({"prompt": prompt, "model": model, "size": size, "secs": secs, "created": created as u64, "width": w, "height": h, "nsfw": false});
    let _ = std::fs::write(dir.join(format!("{stem}.json")), meta.to_string());
    let mtime = file_mtime_ms(&path);
    if let Some(src) = image::RgbaImage::from_raw(w as u32, h as u32, rgba.to_vec()) {
        let sc = (THUMB_SIDE as f32) / (w.max(h).max(1) as f32);
        let (nw, nh) = if sc < 1.0 {
            (((w as f32 * sc).round() as u32).max(1), ((h as f32 * sc).round() as u32).max(1))
        } else {
            (w as u32, h as u32)
        };
        let thumb = if nw != w as u32 || nh != h as u32 {
            image::imageops::resize(&src, nw, nh, image::imageops::FilterType::Triangle)
        } else {
            src
        };
        thumb_cache_write(&path, mtime, thumb.as_raw(), nw as usize, nh as usize);
    }
    let item = LibItem {
        path: path.clone(),
        name: format!("{stem}.png"),
        w: w as u32,
        h: h as u32,
        mtime,
        prompt: prompt.to_string(),
        model: model.to_string(),
        nsfw: false,
    };
    Some((path, item))
}
struct LibReq {
    path: PathBuf,
    full: bool,
}
struct LibRes {
    path: PathBuf,
    full: bool,
    img: Option<(Vec<u8>, usize, usize)>,
}
const THUMB_SIDE: u32 = 384;
fn thumbs_dir_m() -> PathBuf {
    let d = data_dir().join("thumbs");
    let _ = std::fs::create_dir_all(&d);
    d
}
fn thumb_cache_file(png: &std::path::Path) -> PathBuf {
    let stem = png.file_stem().map(|s| s.to_string_lossy().to_string()).unwrap_or_default();
    thumbs_dir_m().join(format!("{stem}.rgba"))
}
fn file_mtime_ms(p: &std::path::Path) -> u64 {
    std::fs::metadata(p)
        .ok()
        .and_then(|m| m.modified().ok())
        .and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok())
        .map(|d| d.as_millis() as u64)
        .unwrap_or(0)
}
/// Raw RGBA thumbnail cache ("OST1" + w + h + mtime + pixels): the second time a picture is shown
/// in the Library it is a plain file read — no PNG decode, no resize, no zlib at all.
fn thumb_cache_read(png: &std::path::Path, mtime: u64) -> Option<(Vec<u8>, usize, usize)> {
    if mtime == 0 {
        return None;
    }
    let bytes = std::fs::read(thumb_cache_file(png)).ok()?;
    if bytes.len() < 20 || &bytes[0..4] != b"OST1" {
        return None;
    }
    let w = u32::from_le_bytes([bytes[4], bytes[5], bytes[6], bytes[7]]) as usize;
    let h = u32::from_le_bytes([bytes[8], bytes[9], bytes[10], bytes[11]]) as usize;
    let mut mt = [0u8; 8];
    mt.copy_from_slice(&bytes[12..20]);
    if u64::from_le_bytes(mt) != mtime || w == 0 || h == 0 || w > 1024 || h > 1024 {
        return None;
    }
    if bytes.len() != 20 + w * h * 4 {
        return None;
    }
    Some((bytes[20..].to_vec(), w, h))
}
fn thumb_cache_write(png: &std::path::Path, mtime: u64, rgba: &[u8], w: usize, h: usize) {
    if mtime == 0 {
        return;
    }
    let mut buf = Vec::with_capacity(20 + rgba.len());
    buf.extend_from_slice(b"OST1");
    buf.extend_from_slice(&(w as u32).to_le_bytes());
    buf.extend_from_slice(&(h as u32).to_le_bytes());
    buf.extend_from_slice(&mtime.to_le_bytes());
    buf.extend_from_slice(rgba);
    let _ = std::fs::write(thumb_cache_file(png), buf);
}
fn decode_lib_image(path: &std::path::Path, full: bool) -> Option<(Vec<u8>, usize, usize)> {
    if !full {
        let mtime = file_mtime_ms(path);
        if let Some(hit) = thumb_cache_read(path, mtime) {
            return Some(hit);
        }
        let im = image::open(path).ok()?;
        let im = if im.width() > THUMB_SIDE || im.height() > THUMB_SIDE {
            im.resize(THUMB_SIDE, THUMB_SIDE, image::imageops::FilterType::Triangle)
        } else {
            im
        };
        let rgba = im.to_rgba8();
        let (w, h) = (rgba.width() as usize, rgba.height() as usize);
        let raw = rgba.into_raw();
        thumb_cache_write(path, mtime, &raw, w, h);
        return Some((raw, w, h));
    }
    let im = image::open(path).ok()?;
    let rgba = im.to_rgba8();
    Some((rgba.as_raw().clone(), rgba.width() as usize, rgba.height() as usize))
}
fn lib_loader(rx: Arc<Mutex<Receiver<LibReq>>>, tx: Sender<LibRes>, ctx: egui::Context) {
    loop {
        // hold the lock only while waiting for / taking the next job; decoding runs unlocked so
        // several thumbnails decode in parallel on their own cores
        let req = match rx.lock() {
            Ok(g) => g.recv(),
            Err(e) => e.into_inner().recv(),
        };
        let Ok(req) = req else { break };
        // a corrupt image or an unexpected panic must never take the decode worker down
        let img = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| decode_lib_image(&req.path, req.full))).unwrap_or(None);
        let _ = tx.send(LibRes { path: req.path, full: req.full, img });
        // wake the UI so the thumbnail appears on the very next frame
        ctx.request_repaint();
    }
}
fn lib_req_tex(app: &mut MobileApp, ctx: &egui::Context, path: &PathBuf, full: bool) -> Option<egui::TextureHandle> {
    let key = (path.clone(), full);
    app.lib_touch = app.lib_touch.wrapping_add(1);
    let tick = app.lib_touch;
    if let Some(t) = app.lib_tex.get(&key) {
        app.lib_tex_used.insert(key, tick);
        return Some(t.clone());
    }
    if app.lib_failed.contains(&key) {
        return None;
    }
    let send = match app.lib_pending.get(&key) {
        None => true,
        Some(t0) => t0.elapsed() > Duration::from_secs(12),
    };
    if send {
        app.lib_pending.insert(key, Instant::now());
        let _ = app.lib_req_tx.send(LibReq { path: path.clone(), full });
    }
    ctx.request_repaint_after(Duration::from_millis(90));
    None
}

fn draw_library(app: &mut MobileApp, ui: &mut egui::Ui, screen: Rect, top: f32, safe_bottom: f32, t: f64) {
    let c = pal();
    let rtl = is_ar();
    let w = screen.width();
    let pad = 12.0_f32;
    let p = ui.painter().clone();
    let bottom = screen.bottom() - safe_bottom;
    let header_h = 30.0_f32;
    let count = app.lib_items.len();
    let sub = if is_ar() {
        format!("{count} صورة محفوظة على الجهاز")
    } else if count == 1 {
        "1 image saved on this device".to_string()
    } else {
        format!("{count} images saved on this device")
    };
    let sub_vis = T(&sub);
    if rtl {
        p.text(Pos2::new(screen.right() - pad - 4.0, top + 14.0), Align2::RIGHT_CENTER, sub_vis, reg(12.5), c.dim);
    } else {
        p.text(Pos2::new(screen.left() + pad + 4.0, top + 14.0), Align2::LEFT_CENTER, sub_vis, reg(12.5), c.dim);
    }
    if app.nsfw_unlocked && app.lib_items.iter().any(|it| it.nsfw) {
        let lbl = T(tr("Lock NSFW", "قفل NSFW"));
        let tw = ui.fonts_mut(|f| f.layout_no_wrap(lbl.clone(), medium(11.5), c.text).size().x);
        let pw = tw + 44.0;
        let cr = if rtl {
            Rect::from_min_size(Pos2::new(screen.left() + pad + 4.0, top + 1.0), Vec2::new(pw, 26.0))
        } else {
            Rect::from_min_size(Pos2::new(screen.right() - pad - 4.0 - pw, top + 1.0), Vec2::new(pw, 26.0))
        };
        let resp = tap(ui, cr, "lib_relock");
        p.rect_filled(cr, CornerRadius::same(13), c.surf);
        p.rect_stroke(cr, CornerRadius::same(13), Stroke::new(1.0, c.border), egui::StrokeKind::Inside);
        paint_icon(&p, Pos2::new(cr.left() + 16.0, cr.center().y), IC_LOCK, 12.0, c.accent);
        p.text(Pos2::new(cr.left() + 28.0, cr.center().y), Align2::LEFT_CENTER, lbl, medium(11.5), c.text);
        if resp.clicked() {
            app.nsfw_unlocked = false;
            app.lib_viewer = None;
            app.viewer = None;
            app.toast(msg("NSFW images locked again", "تم قفل صور NSFW مجددًا"));
        }
    }
    let grid_top = top + header_h;
    if app.lib_items.is_empty() {
        // still scanning on the worker thread: don't flash "No images yet"
        if !app.lib_ready {
            return;
        }
        let cc = Pos2::new(screen.center().x, (grid_top + bottom) * 0.5 - 20.0);
        let icon_c = cc - Vec2::new(0.0, 58.0);
        p.rect_filled(Rect::from_center_size(icon_c, Vec2::splat(88.0)), CornerRadius::same(26), c.surf);
        paint_icon(&p, icon_c, IC_IMAGES, 36.0, c.dim);
        p.text(cc + Vec2::new(0.0, 2.0), Align2::CENTER_CENTER, T(tr("No images yet", "لا توجد صور بعد")), medium(17.0), c.text);
        let hint_lines = wrap_logical(ui, tr("Every image you create is saved here automatically — in real aspect ratio.", "تُحفظ هنا كل صورة تنشئها تلقائيًا — بنسبة أبعادها الحقيقية."), reg(12.5), w - 56.0);
        for (li, ln) in hint_lines.iter().enumerate() {
            p.text(cc + Vec2::new(0.0, 30.0 + li as f32 * 18.0), Align2::CENTER_CENTER, T(ln), reg(12.5), c.muted);
        }
        return;
    }
    // justified rows: real aspect ratios, ChatGPT-like gallery
    let avail_w = (w - pad * 2.0).max(80.0);
    let gap = 6.0_f32;
    let target_h = (w * 0.36).clamp(110.0, 175.0);
    let mut rows: Vec<(Vec<usize>, f32)> = Vec::new();
    let mut cur: Vec<usize> = Vec::new();
    let mut aspect_sum = 0.0_f32;
    for (i, it) in app.lib_items.iter().enumerate() {
        let a = it.w as f32 / it.h as f32;
        cur.push(i);
        aspect_sum += a;
        let n = cur.len() as f32;
        let row_h = (avail_w - gap * (n - 1.0)) / aspect_sum;
        if row_h <= target_h {
            rows.push((std::mem::take(&mut cur), row_h.clamp(84.0, target_h + 50.0)));
            aspect_sum = 0.0;
        }
    }
    if !cur.is_empty() {
        let n = cur.len() as f32;
        let row_h = ((avail_w - gap * (n - 1.0)) / aspect_sum).min(target_h).max(84.0);
        rows.push((cur, row_h));
    }
    let total_h: f32 = rows.iter().map(|r| r.1).sum::<f32>() + gap * rows.len().saturating_sub(1) as f32 + 14.0;
    let area = Rect::from_min_max(Pos2::new(screen.left(), grid_top), Pos2::new(screen.right(), bottom));
    ui.scope_builder(egui::UiBuilder::new().max_rect(area), |ui| {
        egui::ScrollArea::vertical().id_salt("library_scroll").auto_shrink([false, false]).show(ui, |ui| {
            ui.add_space(4.0);
            ui.horizontal(|ui| {
                ui.add_space(pad);
                ui.vertical(|ui| {
                    let (content, _r) = ui.allocate_exact_size(Vec2::new(avail_w, total_h), Sense::hover());
                    let x0 = content.left();
                    let mut y = content.top();
                    for (idxs, rh) in rows.iter() {
                        let mut x = x0;
                        for &idx in idxs {
                            let item = match app.lib_items.get(idx) {
                                Some(it) => it.clone(),
                                None => continue,
                            };
                            let tw = rh * (item.w as f32 / item.h as f32);
                            let rect = Rect::from_min_size(Pos2::new(x, y), Vec2::new(tw, *rh));
                            x += tw + gap;
                            if !ui.clip_rect().intersects(rect) {
                                continue;
                            }
                            let resp = tap(ui, rect, ("libtile", idx));
                            let hv = anim_bool(ui.ctx(), ("libhv", idx), resp.hovered() || resp.is_pointer_button_down_on(), 0.12);
                            let locked = item.nsfw && !app.nsfw_unlocked;
                            if locked {
                                let painter = ui.painter().clone();
                                painter.rect_filled(rect, CornerRadius::same(16), c.surf2);
                                painter.rect_stroke(rect, CornerRadius::same(16), Stroke::new(1.0, if hv > 0.01 { c.accent.gamma_multiply(hv.max(0.5)) } else { c.border }), egui::StrokeKind::Inside);
                                let pulse = 0.80 + 0.20 * ((t * 2.0).sin() as f32).abs();
                                paint_icon(&painter, Pos2::new(rect.center().x, rect.center().y - 12.0), IC_LOCK, 24.0, c.muted.gamma_multiply(pulse));
                                painter.text(Pos2::new(rect.center().x, rect.center().y + 12.0), Align2::CENTER_CENTER, T(tr("NSFW · locked", "NSFW · مقفل")), medium(11.5), c.muted);
                                painter.text(Pos2::new(rect.center().x, rect.center().y + 28.0), Align2::CENTER_CENTER, T(tr("tap for code", "اضغط لإدخال الرمز")), reg(10.0), c.dim);
                                if resp.clicked() {
                                    app.pin_open = true;
                                    app.pin_code.clear();
                                    app.pin_err = false;
                                    app.close_ime();
                                }
                            } else {
                                let painter = ui.painter();
                                painter.rect_filled(rect, CornerRadius::same(16), c.surf2);
                                if let Some(tex) = lib_req_tex(app, ui.ctx(), &item.path, false) {
                                    let img = egui::Image::new(egui::load::SizedTexture::new(tex.id(), rect.size())).corner_radius(16);
                                    img.paint_at(ui, rect);
                                } else {
                                    let pulse = 0.4 + 0.35 * ((t * 2.2).sin() as f32).abs();
                                    paint_icon(painter, rect.center(), IC_IMAGE, 22.0, c.dim.gamma_multiply(pulse));
                                }
                                if item.nsfw {
                                    let br = Rect::from_min_size(Pos2::new(rect.left() + 6.0, rect.top() + 6.0), Vec2::new(42.0, 18.0));
                                    painter.rect_filled(br, CornerRadius::same(9), Color32::from_rgba_unmultiplied(10, 10, 12, 200));
                                    painter.text(br.center(), Align2::CENTER_CENTER, "NSFW", medium(8.5), c.accent);
                                }
                                if hv > 0.01 {
                                    ui.painter().rect_stroke(rect, CornerRadius::same(16), Stroke::new(1.5, c.accent.gamma_multiply(hv)), egui::StrokeKind::Inside);
                                }
                                if resp.clicked() {
                                    app.lib_viewer = Some(idx);
                                    app.lib_viewer_t0 = ui.input(|i| i.time);
                                    app.lib_copied = None;
                                    app.lib_delete_confirm = None;
                                }
                            }
                        }
                        y += rh + gap;
                    }
                });
            });
        });
    });
}

fn draw_lib_viewer(app: &mut MobileApp, ctx: &egui::Context, screen: Rect) {
    let Some(vi0) = app.lib_viewer else { return };
    if app.locked {
        return;
    }
    if app.lib_items.is_empty() {
        app.lib_viewer = None;
        return;
    }
    let vi = vi0.min(app.lib_items.len() - 1);
    let item = app.lib_items[vi].clone();
    if item.nsfw && !app.nsfw_unlocked {
        app.lib_viewer = None;
        app.pin_open = true;
        app.pin_code.clear();
        app.pin_err = false;
        app.close_ime();
        return;
    }
    let c = pal();
    let rtl = is_ar();
    let k = anim_bool(ctx, "libv_k", true, 0.20);
    let allow_outside = ctx.input(|i| i.time) - app.lib_viewer_t0 > 0.3;
    egui::Area::new(egui::Id::new("lib_viewer_area")).order(egui::Order::Tooltip).fixed_pos(Pos2::ZERO).show(ctx, |ui| {
        let (full, _bg) = ui.allocate_exact_size(screen.size(), Sense::click());
        let origin = full.min;
        let w = screen.width();
        let h = screen.height();
        let p = ui.painter().clone();
        p.rect_filled(full, CornerRadius::same(0), Color32::from_rgba_unmultiplied(8, 8, 10, (246.0 * k.clamp(0.0, 1.0)) as u8));
        // close button (top right)
        let close_rect = Rect::from_center_size(Pos2::new(origin.x + w - 32.0, origin.y + 44.0), Vec2::splat(44.0));
        let cr = tap(ui, close_rect, "libv_close");
        p.circle_filled(close_rect.center(), 21.0, c.surf2);
        paint_icon(&p, close_rect.center(), IC_X, 19.0, c.text);
        if cr.clicked() {
            app.lib_viewer = None;
            app.lib_delete_confirm = None;
            return;
        }
        // icon-only Download (save to phone Pictures) + Share buttons, left of the close button
        let dl_rect = Rect::from_center_size(Pos2::new(close_rect.left() - 26.0, origin.y + 44.0), Vec2::splat(44.0));
        let sh_rect = Rect::from_center_size(Pos2::new(dl_rect.left() - 26.0, origin.y + 44.0), Vec2::splat(44.0));
        let dlr = tap(ui, dl_rect, "libv_download");
        p.circle_filled(dl_rect.center(), 21.0, c.surf2);
        paint_icon(&p, dl_rect.center(), IC_DOWNLOAD, 18.0, c.text);
        if dlr.clicked() {
            let fname = item.path.file_name().map(|x| x.to_string_lossy().to_string()).unwrap_or_else(|| format!("OpenStudio_{}.png", lib_now_ms()));
            if abridge::save_to_pictures(&item.path.to_string_lossy(), &fname) {
                app.toast(msg("Saved to Pictures/Library", "تم الحفظ في الصور/OpenStudio"));
            } else {
                app.toast(msg("Could not save the image", "تعذّر حفظ الصورة"));
            }
        }
        let shr = tap(ui, sh_rect, "libv_share");
        p.circle_filled(sh_rect.center(), 21.0, c.surf2);
        paint_icon(&p, sh_rect.center(), IC_SHARE, 18.0, c.text);
        if shr.clicked() {
            abridge::share_image(&item.path.to_string_lossy());
        }
        // NSFW toggle (locks the image in the library)
        let lock_rect = Rect::from_center_size(Pos2::new(sh_rect.left() - 26.0, origin.y + 44.0), Vec2::splat(44.0));
        let lr = tap(ui, lock_rect, "libv_nsfw");
        p.circle_filled(lock_rect.center(), 21.0, if item.nsfw { c.accent } else { c.surf2 });
        paint_icon(&p, lock_rect.center(), IC_LOCK, 17.0, if item.nsfw { c.on_accent } else { c.text });
        if lr.clicked() {
            app.set_image_nsfw(&item.path, !item.nsfw);
            if !item.nsfw {
                app.lib_viewer = None;
                app.lib_delete_confirm = None;
                return;
            } else {
            }
        }
        let counter = format!("{} / {}", vi + 1, app.lib_items.len());
        p.text(Pos2::new(origin.x + 20.0, origin.y + 44.0), Align2::LEFT_CENTER, counter, reg(13.0), Color32::from_rgb(190, 190, 194));
        // image area
        let top_h = 78.0_f32;
        let bottom_h = 200.0_f32;
        let avail = Rect::from_min_max(Pos2::new(origin.x + 12.0, origin.y + top_h), Pos2::new(origin.x + w - 12.0, origin.y + h - bottom_h));
        let (iw, ih) = (item.w as f32, item.h as f32);
        let sc = (avail.width() / iw).min(avail.height() / ih) * (0.94 + 0.06 * ease_out(k));
        let size = Vec2::new((iw * sc).max(1.0), (ih * sc).max(1.0));
        let rect = Rect::from_center_size(avail.center(), size);
        let tex = lib_req_tex(app, ctx, &item.path, true)
            .or_else(|| lib_req_tex(app, ctx, &item.path, false));
        match tex {
            Some(tex) => {
                let img = egui::Image::new(egui::load::SizedTexture::new(tex.id(), size)).corner_radius(18);
                img.paint_at(ui, rect);
            }
            None => {
                p.rect_filled(rect, CornerRadius::same(18), c.surf);
                let pulse = 0.4 + 0.35 * ((ctx.input(|i| i.time) * 2.2).sin() as f32).abs();
                paint_icon(&p, rect.center(), IC_IMAGE, 30.0, c.dim.gamma_multiply(pulse));
            }
        }
        p.rect_stroke(rect, CornerRadius::same(18), Stroke::new(1.0, c.border_hi), egui::StrokeKind::Inside);
        // prompt text (2 lines max, logical wrap + per-line visual order)
        let prompt_txt = if item.prompt.is_empty() {
            tr("(no prompt saved for this image)", "(لا يوجد وصف محفوظ لهذه الصورة)").to_string()
        } else {
            item.prompt.clone()
        };
        let pfont = reg(15.0);
        let max_lines = 2usize;
        let text_w = w - 36.0;
        let mut lines: Vec<String> = Vec::new();
        {
            let mut cur_l = String::new();
            let mut truncated = false;
            for word in prompt_txt.split(' ').filter(|x| !x.is_empty()) {
                let cand = if cur_l.is_empty() { word.to_string() } else { format!("{cur_l} {word}") };
                let ww = ui.fonts_mut(|f| f.layout_no_wrap(T(&cand), pfont.clone(), c.text).size().x);
                if ww > text_w && !cur_l.is_empty() {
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
        let panel_top = origin.y + h - bottom_h + 4.0;
        for (li, ln) in lines.iter().enumerate() {
            let ly = panel_top + 12.0 + li as f32 * 23.0;
            if rtl {
                p.text(Pos2::new(origin.x + w - 18.0, ly), Align2::RIGHT_CENTER, T(ln), pfont.clone(), Color32::from_rgb(236, 236, 238));
            } else {
                p.text(Pos2::new(origin.x + 18.0, ly), Align2::LEFT_CENTER, ln.clone(), pfont.clone(), Color32::from_rgb(236, 236, 238));
            }
        }
        let mut meta_parts: Vec<String> = Vec::new();
        if !item.model.is_empty() {
            meta_parts.push(item.model.clone());
        }
        meta_parts.push(format!("{}×{}", item.w, item.h));
        let meta_y = panel_top + 12.0 + max_lines as f32 * 23.0 + 4.0;
        let meta_vis = T(&meta_parts.join("  ·  "));
        if rtl {
            p.text(Pos2::new(origin.x + w - 18.0, meta_y), Align2::RIGHT_CENTER, meta_vis, reg(12.0), Color32::from_rgb(158, 158, 162));
        } else {
            p.text(Pos2::new(origin.x + 18.0, meta_y), Align2::LEFT_CENTER, meta_vis, reg(12.0), Color32::from_rgb(158, 158, 162));
        }
        // action buttons: Use prompt (accent) + Delete (tap twice)
        let by = panel_top + 88.0;
        let bh = 46.0_f32;
        let gap = 10.0_f32;
        let bw = ((w - 36.0 - gap) * 0.5).min(190.0);
        let (use_rect, del_rect) = if rtl {
            let ur = Rect::from_min_size(Pos2::new(origin.x + 18.0, by), Vec2::new(bw, bh));
            let dr = Rect::from_min_size(Pos2::new(ur.right() + gap, by), Vec2::new(bw, bh));
            (ur, dr)
        } else {
            let ur = Rect::from_min_size(Pos2::new(origin.x + w - 18.0 - bw, by), Vec2::new(bw, bh));
            let dr = Rect::from_min_size(Pos2::new(ur.left() - gap - bw, by), Vec2::new(bw, bh));
            (ur, dr)
        };
        let ur_resp = tap(ui, use_rect, "libv_use");
        p.rect_filled(use_rect, CornerRadius::same(23), if ur_resp.is_pointer_button_down_on() { c.accent_soft } else { c.accent });
        p.text(use_rect.center(), Align2::CENTER_CENTER, T(tr("Use prompt", "استخدام الوصف")), medium(14.5), c.on_accent);
        if ur_resp.clicked() {
            if !item.prompt.is_empty() {
                app.input = item.prompt.clone();
                app.library_open = false;
                app.lib_viewer = None;
                app.lib_delete_confirm = None;
                app.focus_composer = true;
                app.close_ime();
            } else {
                app.toast(msg("This image has no saved prompt", "لا يوجد وصف محفوظ لهذه الصورة"));
            }
        }
        let del_confirm = app.lib_delete_confirm == Some(vi);
        let dr_resp = tap(ui, del_rect, "libv_del");
        p.rect_filled(del_rect, CornerRadius::same(23), if del_confirm { c.err_bg } else { c.surf });
        p.rect_stroke(del_rect, CornerRadius::same(23), Stroke::new(1.0, if del_confirm { c.red } else { c.border_hi }), egui::StrokeKind::Inside);
        let del_lbl = if del_confirm { T(tr("Tap again to delete", "اضغط مرة أخرى للحذف")) } else { T(tr("Delete", "حذف")) };
        p.text(del_rect.center(), Align2::CENTER_CENTER, del_lbl, medium(14.0), if del_confirm { c.red } else { c.text });
        if dr_resp.clicked() {
            if del_confirm {
                let _ = std::fs::remove_file(&item.path);
                let _ = std::fs::remove_file(item.path.with_extension("json"));
                let _ = std::fs::remove_file(thumb_cache_file(&item.path));
                app.lib_tex.remove(&(item.path.clone(), false));
                app.lib_tex.remove(&(item.path.clone(), true));
                app.lib_tex_used.remove(&(item.path.clone(), false));
                app.lib_tex_used.remove(&(item.path.clone(), true));
                if vi < app.lib_items.len() {
                    app.lib_items.remove(vi);
                }
                app.lib_viewer = None;
                app.lib_delete_confirm = None;
                app.toast(msg("Image deleted", "تم حذف الصورة"));
            } else {
                app.lib_delete_confirm = Some(vi);
            }
        }
        // tap the dimmed area (outside image & controls) to close
        let clicked = ui.input(|i| i.pointer.any_click());
        let inside = ui.input(|i| {
            i.pointer
                .interact_pos()
                .map(|pos| rect.contains(pos) || close_rect.contains(pos) || dl_rect.contains(pos) || sh_rect.contains(pos) || lock_rect.contains(pos) || use_rect.contains(pos) || del_rect.contains(pos))
                .unwrap_or(false)
        });
        if clicked && !inside && allow_outside {
            app.lib_viewer = None;
            app.lib_delete_confirm = None;
        }
    });
}

// ------------------------------------------------------------------ eframe App
impl eframe::App for MobileApp {
    fn ui(&mut self, root_ui: &mut egui::Ui, _frame: &mut eframe::Frame) {
        let ctx = root_ui.ctx().clone();
        let ctx = &ctx;
        self.poll_events(ctx);
        self.poll_library(ctx);
        self.handle_widget_action(ctx);
        // Android hardware/gesture Back arrives through winit as a BrowserBack key event: close the
        // top-most dialog / sheet / viewer first and only minimize when nothing is open.
        if ctx.input(|i| i.events.iter().any(|e| matches!(e, egui::Event::Key { key: egui::Key::BrowserBack, pressed: true, .. }))) {
            self.handle_back(ctx);
        }
        self.handle_voice_events();
        self.sync_ime(ctx);
        let now = Instant::now();
        if let Some(t) = self.clear_at {
            if now >= t {
                self.code.clear();
                self.clear_at = None;
            }
        }
        if let Some(t) = self.shake_until {
            if now >= t {
                self.shake_until = None;
            }
        }

        let screen = root_ui.max_rect();
        let safe_top = 36.0_f32.min(screen.height() * 0.05).max(24.0);
        let safe_bottom = 28.0_f32.min(screen.height() * 0.045).max(18.0);
        let c = pal();
        let kb_lift = self.ime_dp;

        root_ui.painter().rect_filled(screen, CornerRadius::same(0), c.bg);
        draw_main(self, root_ui, screen, safe_top, safe_bottom, kb_lift);
        draw_sidebar(self, ctx, screen, safe_top, safe_bottom);
        draw_viewer(self, ctx, screen);
        draw_lib_viewer(self, ctx, screen);
        draw_col_viewer(self, ctx, screen);
        draw_sheet(self, ctx, screen, safe_bottom, kb_lift);
        draw_pin_overlay(self, ctx, screen);
        draw_rename_dialog(self, ctx, screen, kb_lift);
        draw_toasts(self, ctx, screen, safe_top);

        // ---- frame pacing: paint only while something is actually moving ----
        // egui animations (sidebar / sheets / overlays / appearing items) schedule their own frames
        // while in progress, and every background thread (IME text, network status, job progress,
        // decoded thumbnails, keyboard slide) wakes us with request_repaint() the moment it has news.
        // The old code repainted at 30 fps whenever any sheet / sidebar / keyboard was open and at
        // 5 fps forever when idle; now an idle screen costs zero frames and live work runs at 60 fps.
        let pending = self.pending.is_some();
        SHOW_NET_DETAIL.store(self.sidebar_open || self.sheet == SheetKind::Settings, Ordering::Relaxed);
        let now = Instant::now();
        if let Some(t) = self.kb_anim_until {
            if now < t {
                ctx.request_repaint_after(Duration::from_millis(16));
            } else {
                self.kb_anim_until = None;
            }
        }
        if self.shake_until.is_some() {
            ctx.request_repaint_after(Duration::from_millis(16));
        }
        if self.voice == 1 && self.voice_t0.elapsed().as_secs_f32() > 22.0 {
            // safety net: a hung recognition service must never leave the mic button stuck on "listening"
            #[cfg(target_os = "android")]
            abridge::stop_voice();
            self.voice = 0;
            self.voice_partial.clear();
            self.toast(msg("Voice input timed out", "انتهت مهلة الإدخال الصوتي"));
        }
        if self.voice != 0 {
            ctx.request_repaint_after(Duration::from_millis(80));
        }
        if pending {
            ctx.request_repaint_after(Duration::from_millis(16));
        } else if !self.toasts.is_empty() {
            ctx.request_repaint_after(Duration::from_millis(33));
        } else if self.library_open {
            // slow placeholder / locked-tile pulses only while something is actually pulsing;
            // a loaded library with no NSFW items is completely static and costs zero frames
            let pulsing = !self.lib_pending.is_empty() || (!self.nsfw_unlocked && self.lib_items.iter().any(|it| it.nsfw));
            if pulsing {
                ctx.request_repaint_after(Duration::from_millis(100));
            }
        } else if self.kb_open && !self.locked {
            // caret blink
            ctx.request_repaint_after(Duration::from_millis(260));
        }
        let pulse_pill = !self.locked && (!self.conn.online || !self.conn.comfy_up || (self.conn.busy && !pending));
        let locked_card = !self.nsfw_unlocked
            && !self.library_open
            && self
                .chats
                .get(self.active)
                .map(|c| c.items.iter().any(|it| matches!(it, Item::Asst(m) if matches!(&m.state, AsstState::Done { nsfw: true, .. }))))
                .unwrap_or(false);
        if pulse_pill || locked_card || self.sidebar_open || self.sheet == SheetKind::Settings {
            // slow status-dot breathing (12 fps is plenty for a ~2.6 s sine)
            ctx.request_repaint_after(Duration::from_millis(80));
        }
        self.push_widget_status();
    }
}

// ------------------------------------------------------------------ entry points
fn mobile_wgpu_options() -> eframe::egui_wgpu::WgpuConfiguration {
    // Request exactly what the adapter can provide so weak GLES devices (emulators, older phones) work.
    let mut cfg = eframe::egui_wgpu::WgpuConfiguration::default();
    if let eframe::egui_wgpu::WgpuSetup::CreateNew(setup) = &mut cfg.wgpu_setup {
        setup.device_descriptor = Arc::new(|adapter: &eframe::wgpu::Adapter| {
            let lim = adapter.limits();
            eframe::wgpu::DeviceDescriptor {
                label: Some("OpenStudio mobile"),
                required_features: eframe::wgpu::Features::empty(),
                required_limits: eframe::wgpu::Limits { max_texture_dimension_2d: lim.max_texture_dimension_2d.min(8192), ..lim },
                ..Default::default()
            }
        });
    }
    cfg
}

#[cfg(target_os = "android")]
#[no_mangle]
pub extern "Rust" fn android_main(app: android_activity::AndroidApp) {
    let dir = app.internal_data_path().unwrap_or_else(|| PathBuf::from("/data/local/tmp"));
    let _ = DATA_DIR.set(dir);
    abridge::init(&app);
    let options = eframe::NativeOptions {
        viewport: egui::ViewportBuilder::default().with_title("OpenStudio"),
        android_app: Some(app),
        wgpu_options: mobile_wgpu_options(),
        ..Default::default()
    };
    let _ = eframe::run_native("OpenStudio", options, Box::new(|cc| Ok(Box::new(MobileApp::new(cc)))));
}

#[cfg(not(target_os = "android"))]
pub fn run_desktop() -> eframe::Result<()> {
    let options = eframe::NativeOptions {
        viewport: egui::ViewportBuilder::default().with_inner_size([402.0, 874.0]).with_min_inner_size([360.0, 640.0]).with_title("OpenStudio Mobile — preview"),
        wgpu_options: mobile_wgpu_options(),
        ..Default::default()
    };
    eframe::run_native("OpenStudio Mobile", options, Box::new(|cc| Ok(Box::new(MobileApp::new(cc)))))
}

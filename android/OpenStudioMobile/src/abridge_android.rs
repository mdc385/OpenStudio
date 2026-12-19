// Android JNI bridge (Rust side) — talks to android/java/com/openstudio/mobile/Bridge.java.
use jni::objects::{GlobalRef, JClass, JObject, JString, JValue};
use jni::{JavaVM, NativeMethod};
use std::collections::VecDeque;
use std::sync::{Mutex, OnceLock};

struct Bridge {
    vm: JavaVM,
    cls: GlobalRef,
}

static BRIDGE: OnceLock<Bridge> = OnceLock::new();
static WAKE_CTX: OnceLock<eframe::egui::Context> = OnceLock::new();

/// Remember the egui context so Java (Bridge.nativeWake) can wake the UI loop immediately.
pub fn set_waker(ctx: eframe::egui::Context) {
    let _ = WAKE_CTX.set(ctx);
}

/// Called from Bridge.java on every typed character and on keyboard show/hide. Without this the
/// UI only noticed new text on its next poll (which cost up to 200 ms per keystroke).
#[no_mangle]
#[allow(non_snake_case)]
pub extern "system" fn Java_com_openstudio_mobile_Bridge_nativeWake(_env: jni::JNIEnv, _class: JClass) {
    if let Some(ctx) = WAKE_CTX.get() {
        ctx.request_repaint();
    }
}

fn bridge() -> Option<&'static Bridge> {
    BRIDGE.get()
}

// ------------------------------------------------------------------ voice -> text events
static VOICE_Q: OnceLock<Mutex<Vec<(i32, String)>>> = OnceLock::new();
fn voice_q() -> &'static Mutex<Vec<(i32, String)>> {
    VOICE_Q.get_or_init(|| Mutex::new(Vec::new()))
}

/// Called from Bridge.java's SpeechRecognizer listener (main thread): queues a dictation event
/// (0 listening, 1 partial text, 2 final text, 3 processing, 4 error/stopped) and wakes the UI.
#[no_mangle]
#[allow(non_snake_case)]
pub extern "system" fn Java_com_openstudio_mobile_Bridge_nativeVoice(mut env: jni::JNIEnv, _class: JClass, kind: i32, text: JString) {
    let s: String = env.get_string(&text).map(|s| s.into()).unwrap_or_default();
    if let Ok(mut q) = voice_q().lock() {
        if q.len() < 64 {
            q.push((kind, s));
        }
    }
    if let Some(ctx) = WAKE_CTX.get() {
        ctx.request_repaint();
    }
}

// ------------------------------------------------------------------ IME text / selection events
/// Event pushed by the hidden EditText: `gen` is the Java-side generation at the time of the edit
/// (events older than Rust's latest pushed generation are dropped by the caller), `kind` 0 = text
/// changed (`text` = full new field text), 1 = selection changed (`sel_start`/`sel_end`, UTF-16).
#[derive(Clone)]
pub struct ImeEv {
    pub gen: i32,
    pub kind: i32,
    pub text: Option<String>,
    pub sel_start: usize,
    pub sel_end: usize,
}

static IME_Q: OnceLock<Mutex<VecDeque<ImeEv>>> = OnceLock::new();
fn ime_q() -> &'static Mutex<VecDeque<ImeEv>> {
    IME_Q.get_or_init(|| Mutex::new(VecDeque::new()))
}

/// Called from Bridge.java's EditText (main thread) on every user text / selection change.
#[no_mangle]
#[allow(non_snake_case)]
pub extern "system" fn Java_com_openstudio_mobile_Bridge_nativeImeEvent(mut env: jni::JNIEnv, _class: JClass, gen: i32, kind: i32, text: JString, sel_start: i32, sel_end: i32) {
    let s: String = env.get_string(&text).map(|x| x.into()).unwrap_or_default();
    if let Ok(mut q) = ime_q().lock() {
        if q.len() < 512 {
            q.push_back(ImeEv {
                gen,
                kind,
                text: if kind == 0 { Some(s) } else { None },
                sel_start: sel_start.max(0) as usize,
                sel_end: sel_end.max(0) as usize,
            });
        }
    }
    if let Some(ctx) = WAKE_CTX.get() {
        ctx.request_repaint();
    }
}

/// Drain the queued IME events (no JNI involved).
pub fn take_ime_events() -> Vec<ImeEv> {
    let mut out = Vec::new();
    if let Ok(mut q) = ime_q().lock() {
        while let Some(e) = q.pop_front() {
            out.push(e);
        }
    }
    out
}

/// Rust -> Java: replace the hidden EditText text and selection (new generation).
pub fn ime_set_text(text: &str, sel_start: i32, sel_end: i32, gen: i32) {
    let Some(b) = bridge() else { return };
    if let Ok(mut env) = b.vm.attach_current_thread_permanently() {
        if let Ok(js) = env.new_string(text) {
            let _ = env.call_static_method(
                &b.cls,
                "setTextFromRust",
                "(Ljava/lang/String;III)V",
                &[JValue::Object(&js), JValue::Int(sel_start), JValue::Int(sel_end), JValue::Int(gen)],
            );
        }
    }
}

/// Rust -> Java: move the hidden EditText selection / caret only (new generation).
pub fn ime_set_selection(sel_start: i32, sel_end: i32, gen: i32) {
    let Some(b) = bridge() else { return };
    if let Ok(mut env) = b.vm.attach_current_thread_permanently() {
        let _ = env.call_static_method(
            &b.cls,
            "setSelectionFromRust",
            "(III)V",
            &[JValue::Int(sel_start), JValue::Int(sel_end), JValue::Int(gen)],
        );
    }
}

/// Read the device clipboard as plain text.
pub fn clipboard_get() -> String {
    let Some(b) = bridge() else { return String::new() };
    let Ok(mut env) = b.vm.attach_current_thread_permanently() else { return String::new() };
    let res = env.call_static_method(&b.cls, "getClipboardText", "()Ljava/lang/String;", &[]).and_then(|v| v.l());
    match res {
        Ok(obj) if !obj.is_null() => {
            let js = JString::from(obj);
            env.get_string(&js).map(|s| s.into()).unwrap_or_default()
        }
        _ => String::new(),
    }
}

/// Write plain text to the device clipboard.
pub fn clipboard_set(s: &str) {
    let Some(b) = bridge() else { return };
    if let Ok(mut env) = b.vm.attach_current_thread_permanently() {
        if let Ok(js) = env.new_string(s) {
            let _ = env.call_static_method(&b.cls, "setClipboardText", "(Ljava/lang/String;)V", &[JValue::Object(&js)]);
        }
    }
}

/// Drain the queued dictation events (no JNI involved).
pub fn voice_events() -> Vec<(i32, String)> {
    let mut out = Vec::new();
    if let Ok(mut q) = voice_q().lock() {
        std::mem::swap(&mut out, &mut *q);
    }
    out
}

pub fn start_voice(lang: &str) {
    let Some(b) = bridge() else { return };
    if let Ok(mut env) = b.vm.attach_current_thread_permanently() {
        if let Ok(jl) = env.new_string(lang) {
            let _ = env.call_static_method(&b.cls, "startVoice", "(Ljava/lang/String;)V", &[JValue::Object(&jl)]);
        }
    }
}

pub fn stop_voice() {
    call_void0("stopVoice");
}

/// Action requested by a home-screen widget ("new" / "voice" / "library" / "open").
pub fn take_action() -> String {
    let Some(b) = bridge() else { return String::new() };
    let Ok(mut env) = b.vm.attach_current_thread_permanently() else { return String::new() };
    let res = env.call_static_method(&b.cls, "takePendingAction", "()Ljava/lang/String;", &[]).and_then(|v| v.l());
    match res {
        Ok(obj) if !obj.is_null() => {
            let js = JString::from(obj);
            env.get_string(&js).map(|s| s.into()).unwrap_or_default()
        }
        _ => String::new(),
    }
}

/// Update the status line shown by the Quick home-screen widget (only called when it changed).
pub fn update_widget_status(status: &str, online: bool, model: &str) {
    let Some(b) = bridge() else { return };
    if let Ok(mut env) = b.vm.attach_current_thread_permanently() {
        if let (Ok(js), Ok(jm)) = (env.new_string(status), env.new_string(model)) {
            let _ = env.call_static_method(
                &b.cls,
                "updateWidgetStatus",
                "(Ljava/lang/String;ZLjava/lang/String;)V",
                &[JValue::Object(&js), JValue::Bool(if online { 1 } else { 0 }), JValue::Object(&jm)],
            );
        }
    }
}

pub fn refresh_widgets() {
    call_void0("refreshWidgets");
}

/// Back pressed with nothing open: keep the app alive in the background.
pub fn minimize_app() {
    call_void0("minimizeApp");
}

/// Called once from android_main (before eframe starts).
pub fn init(app: &android_activity::AndroidApp) {
    let vm_ptr = app.vm_as_ptr() as *mut jni::sys::JavaVM;
    let act_ptr = app.activity_as_ptr() as jni::sys::jobject;
    if vm_ptr.is_null() || act_ptr.is_null() {
        return;
    }
    unsafe {
        let vm = match JavaVM::from_raw(vm_ptr) {
            Ok(v) => v,
            Err(_) => return,
        };
        let mut env = match vm.attach_current_thread_permanently() {
            Ok(e) => e,
            Err(_) => return,
        };
        // unowned global reference owned by android-activity (do not delete)
        let activity = JObject::from_raw(act_ptr);
        let cls = (|| -> Result<GlobalRef, jni::errors::Error> {
            let loader = env.call_method(&activity, "getClassLoader", "()Ljava/lang/ClassLoader;", &[])?.l()?;
            let name = env.new_string("com.openstudio.mobile.Bridge")?;
            let loaded = env
                .call_method(&loader, "loadClass", "(Ljava/lang/String;)Ljava/lang/Class;", &[JValue::Object(&name)])?
                .l()?;
            env.new_global_ref(loaded)
        })();
        let cls = match cls {
            Ok(c) => c,
            Err(_) => return,
        };
        // Register nativeWake with RegisterNatives: the native library is loaded by NativeActivity
        // under the boot class loader, so ART's name-based lookup from this app class would not
        // find the exported symbol.
        let methods = [
            NativeMethod {
                name: jni::strings::JNIString::from("nativeWake"),
                sig: jni::strings::JNIString::from("()V"),
                fn_ptr: Java_com_openstudio_mobile_Bridge_nativeWake as *mut std::ffi::c_void,
            },
            NativeMethod {
                name: jni::strings::JNIString::from("nativeVoice"),
                sig: jni::strings::JNIString::from("(ILjava/lang/String;)V"),
                fn_ptr: Java_com_openstudio_mobile_Bridge_nativeVoice as *mut std::ffi::c_void,
            },
            NativeMethod {
                name: jni::strings::JNIString::from("nativeImeEvent"),
                sig: jni::strings::JNIString::from("(IILjava/lang/String;II)V"),
                fn_ptr: Java_com_openstudio_mobile_Bridge_nativeImeEvent as *mut std::ffi::c_void,
            },
        ];
        let _ = env.register_native_methods(&cls, &methods);
        let _ = env.call_static_method(&cls, "init", "(Landroid/app/Activity;)V", &[JValue::Object(&activity)]);
        let _ = BRIDGE.set(Bridge { vm, cls });
    }
}

pub fn set_text(s: &str) {
    let Some(b) = bridge() else { return };
    if let Ok(mut env) = b.vm.attach_current_thread_permanently() {
        if let Ok(js) = env.new_string(s) {
            let _ = env.call_static_method(&b.cls, "setText", "(Ljava/lang/String;)V", &[JValue::Object(&js)]);
        }
    }
}

pub fn get_text() -> String {
    let Some(b) = bridge() else { return String::new() };
    let Ok(mut env) = b.vm.attach_current_thread_permanently() else { return String::new() };
    let res = env.call_static_method(&b.cls, "getText", "()Ljava/lang/String;", &[]).and_then(|v| v.l());
    match res {
        Ok(obj) => {
            let js = JString::from(obj);
            env.get_string(&js).map(|s| s.into()).unwrap_or_default()
        }
        Err(_) => String::new(),
    }
}

fn call_void0(name: &str) {
    let Some(b) = bridge() else { return };
    if let Ok(mut env) = b.vm.attach_current_thread_permanently() {
        let _ = env.call_static_method(&b.cls, name, "()V", &[]);
    }
}

pub fn show_keyboard() {
    call_void0("showKeyboard");
}

pub fn start_keep_alive() {
    call_void0("startKeepAlive");
}

pub fn stop_keep_alive() {
    call_void0("stopKeepAlive");
}

pub fn ensure_immersive() {
    call_void0("ensureImmersive");
}

/// Copy an image file into the phone's Pictures/OpenStudio album.
pub fn save_to_pictures(path: &str, display_name: &str) -> bool {
    let Some(b) = bridge() else { return false };
    let Ok(mut env) = b.vm.attach_current_thread_permanently() else { return false };
    if let (Ok(jp), Ok(jn)) = (env.new_string(path), env.new_string(display_name)) {
        env.call_static_method(
            &b.cls,
            "saveToPictures",
            "(Ljava/lang/String;Ljava/lang/String;)Z",
            &[JValue::Object(&jp), JValue::Object(&jn)],
        )
        .map(|v| v.z().unwrap_or(false))
        .unwrap_or(false)
    } else {
        false
    }
}

/// Open the Android share sheet for an image file.
pub fn share_image(path: &str) {
    let Some(b) = bridge() else { return };
    if let Ok(mut env) = b.vm.attach_current_thread_permanently() {
        if let Ok(jp) = env.new_string(path) {
            let _ = env.call_static_method(&b.cls, "shareImage", "(Ljava/lang/String;)V", &[JValue::Object(&jp)]);
        }
    }
}

pub fn hide_keyboard() {
    call_void0("hideKeyboard");
}

/// Open an https link in the device browser (GitHub release download for updates).
pub fn open_url(url: &str) {
    let Some(b) = bridge() else { return };
    if let Ok(mut env) = b.vm.attach_current_thread_permanently() {
        if let Ok(ju) = env.new_string(url) {
            let _ = env.call_static_method(&b.cls, "openUrl", "(Ljava/lang/String;)V", &[JValue::Object(&ju)]);
        }
    }
}

/// Ask the Java layer to open the system package installer for a downloaded update APK.
pub fn install_apk(path: &str) {
    let Some(b) = bridge() else { return };
    if let Ok(mut env) = b.vm.attach_current_thread_permanently() {
        if let Ok(jp) = env.new_string(path) {
            let _ = env.call_static_method(&b.cls, "installApk", "(Ljava/lang/String;)V", &[JValue::Object(&jp)]);
        }
    }
}

/// Poll the result of install_apk: code 0 = needs "install unknown apps" permission, 1 = installer opened, 2 = error.
pub fn take_install_event() -> Option<(i32, String)> {
    let b = bridge()?;
    let mut env = b.vm.attach_current_thread_permanently().ok()?;
    let res = env.call_static_method(&b.cls, "takeInstallEvent", "()Ljava/lang/String;", &[]).ok()?.l().ok()?;
    if res.is_null() {
        return None;
    }
    let js = JString::from(res);
    let s: String = env.get_string(&js).map(|x| x.into()).unwrap_or_default();
    if s.is_empty() {
        return None;
    }
    let (code, msg) = s.split_once('\u{1}').unwrap_or((s.as_str(), ""));
    Some((code.parse::<i32>().unwrap_or(2), msg.to_string()))
}

pub fn ime_height_dp() -> f32 {
    let Some(b) = bridge() else { return 0.0 };
    let Ok(mut env) = b.vm.attach_current_thread_permanently() else { return 0.0 };
    env.call_static_method(&b.cls, "getImeHeightDp", "()F", &[])
        .map(|v| v.f().unwrap_or(0.0))
        .unwrap_or(0.0)
}

pub fn is_focused() -> bool {
    let Some(b) = bridge() else { return true };
    let Ok(mut env) = b.vm.attach_current_thread_permanently() else { return true };
    env.call_static_method(&b.cls, "isActivityFocused", "()Z", &[])
        .map(|v| v.z().unwrap_or(true))
        .unwrap_or(true)
}

pub fn notify_done(title: &str, body: &str) {
    let Some(b) = bridge() else { return };
    if let Ok(mut env) = b.vm.attach_current_thread_permanently() {
        if let (Ok(jt), Ok(jb)) = (env.new_string(title), env.new_string(body)) {
            let _ = env.call_static_method(
                &b.cls,
                "notifyDone",
                "(Ljava/lang/String;Ljava/lang/String;)V",
                &[JValue::Object(&jt), JValue::Object(&jb)],
            );
        }
    }
}

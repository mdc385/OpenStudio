// Android JNI bridge (Rust side) — talks to android/java/com/openstudio/mobile/Bridge.java.
use jni::objects::{GlobalRef, JClass, JObject, JString, JValue};
use jni::{JavaVM, NativeMethod};
use std::sync::OnceLock;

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
        let methods = [NativeMethod {
            name: jni::strings::JNIString::from("nativeWake"),
            sig: jni::strings::JNIString::from("()V"),
            fn_ptr: Java_com_openstudio_mobile_Bridge_nativeWake as *mut std::ffi::c_void,
        }];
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

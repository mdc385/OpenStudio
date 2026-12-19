package com.openstudio.mobile;

import android.Manifest;
import android.app.Activity;
import android.app.Application;
import android.app.Notification;
import android.app.NotificationChannel;
import android.app.NotificationManager;
import android.app.PendingIntent;
import android.content.ContentValues;
import android.content.Context;
import android.content.Intent;
import android.content.SharedPreferences;
import android.content.pm.PackageManager;
import android.graphics.Color;
import android.media.MediaScannerConnection;
import android.net.Uri;
import android.os.Build;
import android.os.Bundle;
import android.os.Environment;
import android.os.Handler;
import android.os.Looper;
import android.provider.MediaStore;
import java.io.File;
import android.speech.RecognitionListener;
import android.speech.RecognizerIntent;
import android.speech.SpeechRecognizer;
import android.text.InputType;
import android.view.View;
import android.view.ViewGroup;
import android.view.ViewTreeObserver;
import android.view.Window;
import android.view.WindowInsets;
import android.view.WindowInsetsController;
import android.view.inputmethod.EditorInfo;
import android.view.inputmethod.InputMethodManager;
import android.widget.EditText;
import java.util.ArrayList;

/** Tiny JNI bridge used by the Rust code:
 *  - hidden EditText that receives input from the device's default keyboard (IME)
 *  - true full-screen (hides status + navigation bars, swipe reveals them transiently)
 *  - keyboard height (ime inset) in dp so the Rust UI can move the composer above it
 *  - save to Pictures/OpenStudio + system share sheet
 *  - system notification when an image finishes while the app is in the background
 */
public final class Bridge {
    private static Activity act;
    private static EditText edit;
    private static boolean keyboardWanted = false;
    private static boolean settingFromRust = false;
    private static final Handler H = new Handler(Looper.getMainLooper());

    /** Implemented in Rust (abridge_android.rs): wakes the egui event loop so typed text and the
     *  keyboard slide show up on the very next frame instead of waiting for a poll timer. */
    public static native void nativeWake();

    private static void wake() {
        try { nativeWake(); } catch (Throwable t) {}
    }

    /** Implemented in Rust: voice dictation events (see nativeVoice / startVoice below). */
    public static native void nativeVoice(int kind, String text);

    public static void init(final Activity a) {
        act = a;
        H.post(new Runnable() {
            public void run() {
                try {
                    applyImmersive();
                    installHooks(a);
                    if (edit != null) return;
                    // Invisible EditText that owns the IME connection. It is a real editable field
                    // (selection, composing, clipboard all handled by Android) but is painted by Rust.
                    edit = new EditText(a) {
                        @Override
                        protected void onSelectionChanged(int selStart, int selEnd) {
                            super.onSelectionChanged(selStart, selEnd);
                            if (!settingFromRust) pushSelectionEvent(selStart, selEnd);
                        }
                    };
                    edit.setBackgroundColor(Color.TRANSPARENT);
                    edit.setTextColor(Color.TRANSPARENT);
                    edit.setHighlightColor(Color.TRANSPARENT);
                    edit.setAlpha(0.02f);
                    edit.setCursorVisible(false);
                    edit.setSoundEffectsEnabled(false);
                    edit.setFocusable(false);
                    edit.setFocusableInTouchMode(false);
                    edit.setInputType(InputType.TYPE_CLASS_TEXT
                            | InputType.TYPE_TEXT_FLAG_MULTI_LINE
                            | InputType.TYPE_TEXT_FLAG_CAP_SENTENCES);
                    edit.setImeOptions(EditorInfo.IME_FLAG_NO_EXTRACT_UI | EditorInfo.IME_ACTION_NONE);
                    edit.setPadding(0, 0, 0, 0);
                    // every user edit (typing, deleting, composing, paste, cut) is pushed to Rust with
                    // the current generation; programmatic changes from Rust are tagged and ignored here
                    edit.addTextChangedListener(new android.text.TextWatcher() {
                        public void beforeTextChanged(CharSequence s, int start, int count, int after) {}
                        public void onTextChanged(CharSequence s, int start, int before, int count) {}
                        public void afterTextChanged(android.text.Editable s) {
                            if (!settingFromRust) pushTextEvent();
                        }
                    });
                    ViewGroup content = (ViewGroup) a.findViewById(android.R.id.content);
                    if (content != null) {
                        content.addView(edit, new ViewGroup.LayoutParams(2, 2));
                    }
                    if (Build.VERSION.SDK_INT >= 33) {
                        try {
                            a.requestPermissions(new String[]{"android.permission.POST_NOTIFICATIONS"}, 9001);
                        } catch (Throwable t) {}
                    }
                } catch (Throwable t) {}
            }
        });
    }

    private static boolean hooksInstalled = false;

    /** Re-hide the system bars whenever the activity regains focus or resumes (after the share
     *  sheet, notification tap, permission dialog, notification shade, another app, etc.). */
    private static void installHooks(final Activity a) {
        if (hooksInstalled) return;
        hooksInstalled = true;
        try {
            View decor = a.getWindow().getDecorView();
            decor.getViewTreeObserver().addOnWindowFocusChangeListener(new ViewTreeObserver.OnWindowFocusChangeListener() {
                public void onWindowFocusChanged(boolean hasFocus) {
                    if (hasFocus) {
                        applyImmersive();
                        nudgeImmersive();
                        H.postDelayed(new Runnable() { public void run() { applyImmersive(); } }, 2800);
                    }
                }
            });
        } catch (Throwable t) {}
        try {
            a.getApplication().registerActivityLifecycleCallbacks(new Application.ActivityLifecycleCallbacks() {
                public void onActivityCreated(Activity activity, Bundle savedInstanceState) {}
                public void onActivityStarted(Activity activity) {}
                public void onActivityResumed(Activity activity) {
                    if (activity == a) {
                        applyImmersive();
                        nudgeImmersive();
                    }
                }
                public void onActivityPaused(Activity activity) {}
                public void onActivityStopped(Activity activity) {}
                public void onActivitySaveInstanceState(Activity activity, Bundle outState) {}
                public void onActivityDestroyed(Activity activity) {}
            });
        } catch (Throwable t) {}
    }

    /** True full-screen: hide status bar + navigation bar (immersive sticky, swipe shows them briefly). */
    private static void applyImmersive() {
        try {
            if (act == null) return;
            Window w = act.getWindow();
            if (w == null) return;
            View dv = w.getDecorView();
            // legacy immersive flags (belt & braces on every API level)
            dv.setSystemUiVisibility(
                    View.SYSTEM_UI_FLAG_LAYOUT_STABLE
                    | View.SYSTEM_UI_FLAG_LAYOUT_HIDE_NAVIGATION
                    | View.SYSTEM_UI_FLAG_LAYOUT_FULLSCREEN
                    | View.SYSTEM_UI_FLAG_HIDE_NAVIGATION
                    | View.SYSTEM_UI_FLAG_FULLSCREEN
                    | View.SYSTEM_UI_FLAG_IMMERSIVE_STICKY);
            if (Build.VERSION.SDK_INT >= 30) {
                w.setDecorFitsSystemWindows(false);
                WindowInsetsController c = w.getInsetsController();
                if (c != null) {
                    c.setSystemBarsBehavior(WindowInsetsController.BEHAVIOR_SHOW_TRANSIENT_BARS_BY_SWIPE);
                    c.hide(WindowInsets.Type.statusBars() | WindowInsets.Type.navigationBars());
                }
            }
        } catch (Throwable t) {}
    }

    public static void ensureImmersive() {
        H.post(new Runnable() {
            public void run() {
                applyImmersive();
            }
        });
    }

    // ------------------------------------------------------------------ text input sync
    // The hidden EditText is the source of truth while the keyboard is open. Every user edit or
    // selection change is pushed to Rust through nativeImeEvent() with the current generation
    // (`rustGen`), which is bumped ONLY when Rust pushes text / selection itself. Rust drops events
    // with an older generation, so deleting or typing can never be overwritten by a stale echo and
    // a delayed keystroke can never clobber a fresh programmatic change (send / clear / chips).
    /** kind 0 = text changed (text provided), kind 1 = selection changed. */
    public static native void nativeImeEvent(int gen, int kind, String text, int selStart, int selEnd);
    private static final Object GEN_LOCK = new Object();
    private static volatile int rustGen = 0;
    /** number of Rust pushes queued on the UI thread; user edits arriving while > 0 are ignored */
    private static volatile int pendingOps = 0;

    private static void pushTextEvent() {
        try {
            if (edit == null) return;
            int g;
            synchronized (GEN_LOCK) {
                if (pendingOps > 0) return;
                g = rustGen;
            }
            String t = edit.getText() == null ? "" : edit.getText().toString();
            int a = edit.getSelectionStart();
            int b = edit.getSelectionEnd();
            if (a < 0) a = t.length();
            if (b < 0) b = t.length();
            nativeImeEvent(g, 0, t, a, b);
        } catch (Throwable t) {}
    }

    private static void pushSelectionEvent(int selStart, int selEnd) {
        try {
            int g;
            synchronized (GEN_LOCK) {
                if (pendingOps > 0) return;
                g = rustGen;
            }
            nativeImeEvent(g, 1, "", selStart, selEnd);
        } catch (Throwable t) {}
    }

    /** Rust -> Java: replace the EditText content (and its selection) with a new generation. */
    public static void setTextFromRust(final String s, final int selStart, final int selEnd, final int gen) {
        synchronized (GEN_LOCK) {
            if (gen < rustGen) return;
            rustGen = gen;
            pendingOps++;
        }
        H.post(new Runnable() {
            public void run() {
                try {
                    if (edit == null) return;
                    try {
                        settingFromRust = true;
                        String cur = edit.getText() == null ? "" : edit.getText().toString();
                        if (!cur.equals(s)) edit.setText(s);
                        int n = edit.length();
                        int a = Math.max(0, Math.min(selStart, n));
                        int b = Math.max(0, Math.min(selEnd, n));
                        if (edit.getSelectionStart() != a || edit.getSelectionEnd() != b) edit.setSelection(a, b);
                    } catch (Throwable t) {
                    } finally {
                        settingFromRust = false;
                    }
                } finally {
                    synchronized (GEN_LOCK) { pendingOps = Math.max(0, pendingOps - 1); }
                }
            }
        });
    }

    /** Rust -> Java: move the native selection / caret only (no setText, keeps IME composing alive). */
    public static void setSelectionFromRust(final int selStart, final int selEnd, final int gen) {
        synchronized (GEN_LOCK) {
            if (gen < rustGen) return;
            rustGen = gen;
            pendingOps++;
        }
        H.post(new Runnable() {
            public void run() {
                try {
                    if (edit == null) return;
                    try {
                        settingFromRust = true;
                        int n = edit.length();
                        int a = Math.max(0, Math.min(selStart, n));
                        int b = Math.max(0, Math.min(selEnd, n));
                        if (edit.getSelectionStart() != a || edit.getSelectionEnd() != b) edit.setSelection(a, b);
                    } catch (Throwable t) {
                    } finally {
                        settingFromRust = false;
                    }
                } finally {
                    synchronized (GEN_LOCK) { pendingOps = Math.max(0, pendingOps - 1); }
                }
            }
        });
    }

    /** Kept for compatibility: replace the hidden field content (selection at the end). */
    public static void setText(final String s) {
        setTextFromRust(s == null ? "" : s, s == null ? 0 : s.length(), s == null ? 0 : s.length(), ++rustGen);
    }

    public static String getText() {
        try {
            return edit == null || edit.getText() == null ? "" : edit.getText().toString();
        } catch (Throwable t) {
            return "";
        }
    }

    /** Read the device clipboard (plain text). Runs on the UI thread with a short timeout. */
    public static String getClipboardText() {
        final String[] out = new String[]{""};
        final java.util.concurrent.CountDownLatch latch = new java.util.concurrent.CountDownLatch(1);
        H.post(new Runnable() {
            public void run() {
                try {
                    if (act != null) {
                        android.content.ClipboardManager cm = (android.content.ClipboardManager) act.getSystemService(Context.CLIPBOARD_SERVICE);
                        if (cm != null && cm.hasPrimaryClip()) {
                            android.content.ClipData clip = cm.getPrimaryClip();
                            if (clip != null && clip.getItemCount() > 0) {
                                CharSequence cs = clip.getItemAt(0).coerceToText(act);
                                if (cs != null) out[0] = cs.toString();
                            }
                        }
                    }
                } catch (Throwable t) {
                } finally {
                    latch.countDown();
                }
            }
        });
        try {
            latch.await(900, java.util.concurrent.TimeUnit.MILLISECONDS);
        } catch (Throwable t) {}
        return out[0] == null ? "" : out[0];
    }

    /** Write plain text to the device clipboard. */
    public static void setClipboardText(final String s) {
        H.post(new Runnable() {
            public void run() {
                try {
                    if (act == null || s == null) return;
                    android.content.ClipboardManager cm = (android.content.ClipboardManager) act.getSystemService(Context.CLIPBOARD_SERVICE);
                    if (cm != null) cm.setPrimaryClip(android.content.ClipData.newPlainText("OpenStudio", s));
                } catch (Throwable t) {}
            }
        });
    }

    public static void showKeyboard() {
        H.post(new Runnable() {
            public void run() {
                try {
                    if (edit == null || act == null) return;
                    boolean wasWanted = keyboardWanted;
                    keyboardWanted = true;
                    edit.setFocusable(true);
                    edit.setFocusableInTouchMode(true);
                    edit.setVisibility(View.VISIBLE);
                    if (!edit.hasFocus()) edit.requestFocus();
                    InputMethodManager imm = (InputMethodManager) act.getSystemService(Context.INPUT_METHOD_SERVICE);
                    if (imm != null) {
                        // restartInput re-lays out the whole IME, so only do it when the keyboard
                        // was not already open (tapping an already-active field stays instant)
                        if (!wasWanted) imm.restartInput(edit);
                        imm.showSoftInput(edit, InputMethodManager.SHOW_IMPLICIT);
                        // some IMEs ignore the first showSoftInput right after the focus change
                        H.postDelayed(new Runnable() {
                            public void run() {
                                try {
                                    if (keyboardWanted && edit != null && !edit.hasFocus()) edit.requestFocus();
                                } catch (Throwable t) {}
                            }
                        }, 120);
                    }
                    // the IME slides in over ~250 ms: wake the renderer during the slide so the
                    // composer glides up with it instead of jumping when the timer next fires
                    long[] ds = new long[]{0, 16, 60, 140, 260, 420, 600};
                    for (final long d : ds) {
                        H.postDelayed(new Runnable() { public void run() { wake(); } }, d);
                    }
                } catch (Throwable t) {}
            }
        });
    }

    public static void hideKeyboard() {
        H.post(new Runnable() {
            public void run() {
                try {
                    if (edit == null || act == null) return;
                    boolean was = keyboardWanted;
                    keyboardWanted = false;
                    imeShownSeen = false;
                    if (was) {
                        InputMethodManager imm = (InputMethodManager) act.getSystemService(Context.INPUT_METHOD_SERVICE);
                        if (imm != null) {
                            imm.hideSoftInputFromWindow(edit.getWindowToken(), 0);
                            try {
                                View dv = act.getWindow().getDecorView();
                                imm.hideSoftInputFromWindow(dv.getWindowToken(), 0);
                            } catch (Throwable t2) {}
                        }
                        try { edit.clearFocus(); } catch (Throwable t2) {}
                        edit.setFocusable(false);
                        edit.setFocusableInTouchMode(false);
                        applyImmersive();
                    }
                    wake();
                } catch (Throwable t) {}
            }
        });
    }

    private static volatile boolean imeShownSeen = false;

    private static void nudgeImmersive() {
        long[] delays = new long[]{90, 260, 560, 1100, 1800};
        for (int i = 0; i < delays.length; i++) {
            final long dd = delays[i];
            H.postDelayed(new Runnable() { public void run() { applyImmersive(); } }, dd);
        }
    }

    /** Height of the on-screen keyboard in dp (0 when closed). */
    public static float getImeHeightDp() {
        try {
            if (act == null) return 0f;
            WindowInsets wi = act.getWindow().getDecorView().getRootWindowInsets();
            if (wi == null) return 0f;
            int px;
            if (Build.VERSION.SDK_INT >= 30) {
                px = wi.getInsets(WindowInsets.Type.ime()).bottom;
            } else {
                px = wi.getSystemWindowInsetBottom();
            }
            if (px > 0) {
                if (!imeShownSeen) {
                    imeShownSeen = true;
                    nudgeImmersive();
                }
            } else if (imeShownSeen) {
                imeShownSeen = false;
                nudgeImmersive();
            }
            if (px <= 0) return 0f;
            float d = act.getResources().getDisplayMetrics().density;
            return d > 0f ? px / d : 0f;
        } catch (Throwable t) {
            return 0f;
        }
    }

    /** Foreground keep-alive service while a generation job is running. */
    public static void startKeepAlive() {
        H.post(new Runnable() {
            public void run() {
                try {
                    if (act == null) return;
                    Intent i = new Intent(act, KeepAliveService.class);
                    if (Build.VERSION.SDK_INT >= 26) {
                        act.startForegroundService(i);
                    } else {
                        act.startService(i);
                    }
                } catch (Throwable t) {}
            }
        });
    }

    public static void stopKeepAlive() {
        H.post(new Runnable() {
            public void run() {
                try {
                    if (act == null) return;
                    act.stopService(new Intent(act, KeepAliveService.class));
                } catch (Throwable t) {}
            }
        });
    }

    // ------------------------------------------------------------------ save to Pictures + share
    private static Uri insertImageToPictures(String srcPath, String displayName) {
        try {
            if (act == null) return null;
            String name = displayName == null || displayName.isEmpty() ? ("OpenStudio_" + System.currentTimeMillis() + ".png") : displayName;
            if (!name.toLowerCase().endsWith(".png")) name = name + ".png";
            if (Build.VERSION.SDK_INT >= 29) {
                ContentValues v = new ContentValues();
                v.put(MediaStore.Images.Media.DISPLAY_NAME, name);
                v.put(MediaStore.Images.Media.MIME_TYPE, "image/png");
                v.put(MediaStore.Images.Media.RELATIVE_PATH, Environment.DIRECTORY_PICTURES + "/Library");
                v.put(MediaStore.Images.Media.IS_PENDING, 1);
                Uri uri = act.getContentResolver().insert(MediaStore.Images.Media.EXTERNAL_CONTENT_URI, v);
                if (uri == null) return null;
                java.io.InputStream in = new java.io.FileInputStream(srcPath);
                java.io.OutputStream out = act.getContentResolver().openOutputStream(uri);
                if (out == null) { in.close(); return null; }
                byte[] buf = new byte[65536];
                int r;
                while ((r = in.read(buf)) > 0) out.write(buf, 0, r);
                out.flush();
                out.close();
                in.close();
                ContentValues done = new ContentValues();
                done.put(MediaStore.Images.Media.IS_PENDING, 0);
                act.getContentResolver().update(uri, done, null, null);
                return uri;
            } else {
                java.io.File dir = new java.io.File(Environment.getExternalStoragePublicDirectory(Environment.DIRECTORY_PICTURES), "Library");
                if (!dir.exists()) dir.mkdirs();
                java.io.File dst = new java.io.File(dir, name);
                java.io.FileInputStream in = new java.io.FileInputStream(srcPath);
                java.io.FileOutputStream out = new java.io.FileOutputStream(dst);
                byte[] buf = new byte[65536];
                int r;
                while ((r = in.read(buf)) > 0) out.write(buf, 0, r);
                out.flush();
                out.close();
                in.close();
                MediaScannerConnection.scanFile(act, new String[]{dst.getAbsolutePath()}, new String[]{"image/png"}, null);
                return Uri.fromFile(dst);
            }
        } catch (Throwable t) {
            return null;
        }
    }

    /** Copy an image file into the phone's Pictures/OpenStudio album. */
    public static boolean saveToPictures(final String srcPath, final String displayName) {
        try {
            if (insertImageToPictures(srcPath, displayName) != null) return true;
            // name collision or transient MediaStore error: retry with a unique suffix
            String base = displayName == null ? "OpenStudio" : displayName;
            int dot = base.lastIndexOf('.');
            if (dot > 0) base = base.substring(0, dot);
            return insertImageToPictures(srcPath, base + "_" + (System.currentTimeMillis() % 1000000L) + ".png") != null;
        } catch (Throwable t) {
            return false;
        }
    }

    /** Open the Android share sheet for an image file. */
    public static void shareImage(final String srcPath) {
        H.post(new Runnable() {
            public void run() {
                try {
                    if (act == null) return;
                    Uri uri = insertImageToPictures(srcPath, "OpenStudio_" + System.currentTimeMillis() + ".png");
                    if (uri == null) return;
                    Intent send = new Intent(Intent.ACTION_SEND);
                    send.setType("image/png");
                    send.putExtra(Intent.EXTRA_STREAM, uri);
                    send.addFlags(Intent.FLAG_GRANT_READ_URI_PERMISSION);
                    Intent chooser = Intent.createChooser(send, "Share image");
                    chooser.addFlags(Intent.FLAG_GRANT_READ_URI_PERMISSION);
                    applyImmersive();
                    nudgeImmersive();
                    act.startActivity(chooser);
                } catch (Throwable t) {}
            }
        });
    }

    public static boolean isActivityFocused() {
        try {
            return act != null && act.hasWindowFocus();
        } catch (Throwable t) {
            return true;
        }
    }

    /** Open a web link (e.g. the GitHub release APK download) in the device browser. */
    public static void openUrl(final String url) {
        if (url == null || url.isEmpty()) return;
        H.post(new Runnable() {
            public void run() {
                try {
                    if (act == null) return;
                    Intent i = new Intent(Intent.ACTION_VIEW, Uri.parse(url));
                    i.addFlags(Intent.FLAG_ACTIVITY_NEW_TASK);
                    act.startActivity(i);
                } catch (Throwable t) {}
            }
        });
    }

    // ------------------------------------------------------------------ in-app APK update installer
    private static final Object INSTALL_LOCK = new Object();
    private static final ArrayList<String> installEvents = new ArrayList<String>();

    private static void pushInstallEvent(int code, String msg) {
        synchronized (INSTALL_LOCK) {
            installEvents.add(code + String.valueOf((char) 1) + (msg == null ? "" : msg));
        }
        wake();
    }

    /** Rust polls this after installApk(): "<code>\u0001<msg>" (code 0 = needs install permission, 1 = installer opened, 2 = error). */
    public static String takeInstallEvent() {
        synchronized (INSTALL_LOCK) {
            if (installEvents.isEmpty()) return "";
            return installEvents.remove(0);
        }
    }

    /** Open the system package installer for an APK downloaded into the app's private files/updates folder. */
    public static void installApk(final String path) {
        H.post(new Runnable() {
            public void run() {
                try {
                    if (act == null || path == null || path.isEmpty()) { pushInstallEvent(2, "no file"); return; }
                    File f = new File(path);
                    if (!f.isFile()) { pushInstallEvent(2, "file missing"); return; }
                    if (Build.VERSION.SDK_INT >= 26 && !act.getPackageManager().canRequestPackageInstalls()) {
                        try {
                            Intent s = new Intent(android.provider.Settings.ACTION_MANAGE_UNKNOWN_APP_SOURCES, Uri.parse("package:" + act.getPackageName()));
                            s.addFlags(Intent.FLAG_ACTIVITY_NEW_TASK);
                            act.startActivity(s);
                        } catch (Throwable t) {}
                        pushInstallEvent(0, "permission");
                        return;
                    }
                    String name = f.getName();
                    Uri uri = Uri.parse("content://" + ApkProvider.AUTHORITY + "/" + Uri.encode(name));
                    Intent i = new Intent(Intent.ACTION_VIEW);
                    i.setDataAndType(uri, "application/vnd.android.package-archive");
                    i.addFlags(Intent.FLAG_GRANT_READ_URI_PERMISSION | Intent.FLAG_ACTIVITY_NEW_TASK);
                    act.startActivity(i);
                    pushInstallEvent(1, "");
                } catch (Throwable t) {
                    pushInstallEvent(2, String.valueOf(t.getMessage()));
                }
            }
        });
    }

    // ------------------------------------------------------------------ home-screen widget actions
    private static volatile String pendingAction = null;

    /** Called by WidgetActionActivity: the Rust UI picks this up on its next frame. */
    public static void setPendingAction(String action) {
        if (action == null) action = "";
        pendingAction = action;
        wake();
    }

    /** Hardware/gesture Back: Rust closes the top-most surface, or minimizes the app. */
    public static void onBackPressed() {
        setPendingAction("back");
    }

    /** Called from Rust when Back was pressed with nothing open: keep the app alive in the background. */
    public static void minimizeApp() {
        H.post(new Runnable() {
            public void run() {
                try { if (act != null) act.moveTaskToBack(true); } catch (Throwable t) {}
            }
        });
    }

    /** Rust polls this once per frame (cheap static read). */
    public static String takePendingAction() {
        String a = pendingAction;
        pendingAction = null;
        return a == null ? "" : a;
    }

    // ------------------------------------------------------------------ voice -> text (SpeechRecognizer)
    // nativeVoice kinds: 0 = listening, 1 = partial text, 2 = final text, 3 = processing, 4 = error/stopped
    private static SpeechRecognizer sr = null;
    private static boolean voiceActive = false;

    private static void voiceEvent(int kind, String text) {
        try { nativeVoice(kind, text == null ? "" : text); } catch (Throwable t) {}
    }

    private static void cleanupVoice() {
        voiceActive = false;
        try { if (sr != null) { sr.cancel(); sr.destroy(); } } catch (Throwable t) {}
        sr = null;
    }

    /** Start dictating: partial + final results are pushed to Rust through nativeVoice(). */
    public static void startVoice(final String lang) {
        H.post(new Runnable() {
            public void run() {
                try {
                    if (act == null) { voiceEvent(4, "unavailable"); return; }
                    cleanupVoice();
                    if (Build.VERSION.SDK_INT >= 23 && act.checkSelfPermission(Manifest.permission.RECORD_AUDIO) != PackageManager.PERMISSION_GRANTED) {
                        try { act.requestPermissions(new String[]{Manifest.permission.RECORD_AUDIO}, 9002); } catch (Throwable t) {}
                        voiceEvent(4, "permission");
                        return;
                    }
                    if (!SpeechRecognizer.isRecognitionAvailable(act)) { voiceEvent(4, "unavailable"); return; }
                    sr = SpeechRecognizer.createSpeechRecognizer(act);
                    if (sr == null) { voiceEvent(4, "unavailable"); return; }
                    sr.setRecognitionListener(new VoiceListener());
                    String l = (lang == null || lang.isEmpty()) ? "en-US" : lang;
                    Intent i = new Intent(RecognizerIntent.ACTION_RECOGNIZE_SPEECH);
                    i.putExtra(RecognizerIntent.EXTRA_LANGUAGE_MODEL, RecognizerIntent.LANGUAGE_MODEL_FREE_FORM);
                    i.putExtra(RecognizerIntent.EXTRA_LANGUAGE, l);
                    i.putExtra(RecognizerIntent.EXTRA_LANGUAGE_PREFERENCE, l);
                    i.putExtra(RecognizerIntent.EXTRA_PARTIAL_RESULTS, true);
                    i.putExtra(RecognizerIntent.EXTRA_MAX_RESULTS, 1);
                    i.putExtra(RecognizerIntent.EXTRA_CALLING_PACKAGE, act.getPackageName());
                    voiceActive = true;
                    voiceEvent(0, "");
                    sr.startListening(i);
                } catch (Throwable t) {
                    cleanupVoice();
                    voiceEvent(4, "unavailable");
                }
            }
        });
    }

    /** Stop / cancel dictation (the mic button toggles it). */
    public static void stopVoice() {
        H.post(new Runnable() {
            public void run() {
                try {
                    boolean was = voiceActive;
                    cleanupVoice();
                    if (was) voiceEvent(4, "stopped");
                } catch (Throwable t) {}
            }
        });
    }

    private static final class VoiceListener implements RecognitionListener {
        public void onReadyForSpeech(Bundle params) { voiceEvent(0, ""); }
        public void onBeginningOfSpeech() {}
        public void onRmsChanged(float rmsdB) {}
        public void onBufferReceived(byte[] buffer) {}
        public void onEndOfSpeech() { if (voiceActive) voiceEvent(3, ""); }
        public void onError(int error) {
            if (!voiceActive) return;
            cleanupVoice();
            String code;
            switch (error) {
                case SpeechRecognizer.ERROR_NO_MATCH:
                case SpeechRecognizer.ERROR_SPEECH_TIMEOUT:
                    code = "nomatch";
                    break;
                case SpeechRecognizer.ERROR_INSUFFICIENT_PERMISSIONS:
                    code = "permission";
                    break;
                case SpeechRecognizer.ERROR_NETWORK:
                case SpeechRecognizer.ERROR_NETWORK_TIMEOUT:
                case SpeechRecognizer.ERROR_SERVER:
                case 11: // ERROR_SERVER_DISCONNECTED
                    code = "network";
                    break;
                case SpeechRecognizer.ERROR_RECOGNIZER_BUSY:
                    code = "busy";
                    break;
                case 12: // ERROR_LANGUAGE_NOT_SUPPORTED
                case 13: // ERROR_LANGUAGE_UNAVAILABLE
                    code = "language";
                    break;
                case SpeechRecognizer.ERROR_AUDIO:
                    code = "audio";
                    break;
                case SpeechRecognizer.ERROR_CLIENT:
                    code = "stopped";
                    break;
                default:
                    code = "error";
                    break;
            }
            voiceEvent(4, code);
        }
        public void onResults(Bundle results) {
            if (!voiceActive) return;
            String text = firstResult(results);
            cleanupVoice();
            if (text != null && !text.isEmpty()) voiceEvent(2, text);
            else voiceEvent(4, "nomatch");
        }
        public void onPartialResults(Bundle partialResults) {
            if (!voiceActive) return;
            String text = firstResult(partialResults);
            if (text != null && !text.isEmpty()) voiceEvent(1, text);
        }
        public void onEvent(int eventType, Bundle params) {}
        private String firstResult(Bundle b) {
            try {
                if (b == null) return "";
                ArrayList<String> list = b.getStringArrayList(SpeechRecognizer.RESULTS_RECOGNITION);
                if (list == null || list.isEmpty()) return "";
                return list.get(0);
            } catch (Throwable t) {
                return "";
            }
        }
    }

    // ------------------------------------------------------------------ home-screen widgets
    /** Rust calls this whenever the connection / model shown on the Quick widget changes. */
    public static void updateWidgetStatus(final String status, final boolean online, final String model) {
        try {
            if (act == null) return;
            SharedPreferences sp = act.getSharedPreferences(Widgets.PREFS, Context.MODE_PRIVATE);
            String s = status == null ? "" : status;
            String m = model == null ? "" : model;
            if (sp.getString("status", "").equals(s) && sp.getBoolean("online", false) == online && sp.getString("model", "").equals(m)) return;
            sp.edit().putString("status", s).putBoolean("online", online).putString("model", m).apply();
            Widgets.updateAll(act.getApplicationContext());
        } catch (Throwable t) {}
    }

    /** Refresh the widgets (called when a new image is saved to the library). */
    public static void refreshWidgets() {
        try {
            if (act == null) return;
            Widgets.updateAll(act.getApplicationContext());
        } catch (Throwable t) {}
    }

    public static void notifyDone(final String title, final String body) {
        H.post(new Runnable() {
            public void run() {
                try {
                    if (act == null) return;
                    NotificationManager nm = (NotificationManager) act.getSystemService(Context.NOTIFICATION_SERVICE);
                    if (nm == null) return;
                    if (Build.VERSION.SDK_INT >= 26) {
                        NotificationChannel ch = new NotificationChannel("openstudio", "OpenStudio", NotificationManager.IMPORTANCE_HIGH);
                        ch.setDescription("Image generation");
                        nm.createNotificationChannel(ch);
                    }
                    Intent intent = new Intent(act, act.getClass());
                    intent.setFlags(Intent.FLAG_ACTIVITY_SINGLE_TOP | Intent.FLAG_ACTIVITY_CLEAR_TOP);
                    int fl = PendingIntent.FLAG_UPDATE_CURRENT;
                    if (Build.VERSION.SDK_INT >= 23) fl |= PendingIntent.FLAG_IMMUTABLE;
                    PendingIntent pi = PendingIntent.getActivity(act, 0, intent, fl);
                    Notification.Builder b;
                    if (Build.VERSION.SDK_INT >= 26) {
                        b = new Notification.Builder(act, "openstudio");
                    } else {
                        b = new Notification.Builder(act);
                    }
                    b.setSmallIcon(act.getApplicationInfo().icon);
                    b.setContentTitle(title);
                    b.setContentText(body);
                    b.setAutoCancel(true);
                    b.setContentIntent(pi);
                    nm.notify(1001, b.build());
                } catch (Throwable t) {}
            }
        });
    }
}

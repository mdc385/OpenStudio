package com.openstudio.mobile;

import android.app.Activity;
import android.app.Application;
import android.app.Notification;
import android.app.NotificationChannel;
import android.app.NotificationManager;
import android.app.PendingIntent;
import android.content.ContentValues;
import android.content.Context;
import android.content.Intent;
import android.graphics.Color;
import android.media.MediaScannerConnection;
import android.net.Uri;
import android.os.Build;
import android.os.Bundle;
import android.os.Environment;
import android.os.Handler;
import android.os.Looper;
import android.provider.MediaStore;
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

    public static void init(final Activity a) {
        act = a;
        H.post(new Runnable() {
            public void run() {
                try {
                    applyImmersive();
                    installHooks(a);
                    if (edit != null) return;
                    edit = new EditText(a);
                    edit.setBackgroundColor(Color.TRANSPARENT);
                    edit.setTextColor(Color.TRANSPARENT);
                    edit.setHighlightColor(Color.TRANSPARENT);
                    edit.setAlpha(0.02f);
                    edit.setFocusable(false);
                    edit.setFocusableInTouchMode(false);
                    edit.setInputType(InputType.TYPE_CLASS_TEXT
                            | InputType.TYPE_TEXT_FLAG_MULTI_LINE
                            | InputType.TYPE_TEXT_FLAG_CAP_SENTENCES);
                    edit.setImeOptions(EditorInfo.IME_FLAG_NO_EXTRACT_UI | EditorInfo.IME_ACTION_NONE);
                    edit.setPadding(0, 0, 0, 0);
                    // every keystroke / composing-text update wakes the renderer immediately;
                    // changes pushed from Rust (setText) are ignored to avoid a wake loop
                    edit.addTextChangedListener(new android.text.TextWatcher() {
                        public void beforeTextChanged(CharSequence s, int start, int count, int after) {}
                        public void onTextChanged(CharSequence s, int start, int before, int count) {}
                        public void afterTextChanged(android.text.Editable s) {
                            if (!settingFromRust) wake();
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

    public static void setText(final String s) {
        if (s == null) return;
        H.post(new Runnable() {
            public void run() {
                try {
                    if (edit == null) return;
                    String cur = edit.getText().toString();
                    if (!cur.equals(s)) {
                        settingFromRust = true;
                        try {
                            edit.setText(s);
                            try { edit.setSelection(s.length()); } catch (Throwable t) {}
                        } finally {
                            settingFromRust = false;
                        }
                    }
                } catch (Throwable t) {}
            }
        });
    }

    public static String getText() {
        try {
            return edit == null ? "" : edit.getText().toString();
        } catch (Throwable t) {
            return "";
        }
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
                        // restartInput resets + re-lays out the whole IME, so only do it when the
                        // keyboard was not already open (tapping the composer again stays instant)
                        if (!wasWanted) imm.restartInput(edit);
                        imm.showSoftInput(edit, InputMethodManager.SHOW_IMPLICIT);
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
                        if (imm != null) imm.hideSoftInputFromWindow(edit.getWindowToken(), 0);
                        edit.clearFocus();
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
            if (act == null || !keyboardWanted) return 0f;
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

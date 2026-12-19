package com.openstudio.mobile;

import android.app.NativeActivity;

/** Main activity: a NativeActivity subclass that routes the system Back button / gesture to the
 *  Rust UI (close dialogs, sheets, viewers first) instead of finishing the app immediately. */
public class MainActivity extends NativeActivity {
    @Override
    public void onBackPressed() {
        try {
            Bridge.onBackPressed();
        } catch (Throwable t) {
            try { super.onBackPressed(); } catch (Throwable t2) {}
        }
    }
}

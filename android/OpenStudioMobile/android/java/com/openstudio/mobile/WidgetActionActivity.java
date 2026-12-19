package com.openstudio.mobile;

import android.app.Activity;
import android.content.Intent;
import android.os.Bundle;

/** Invisible trampoline launched by the home-screen widgets. It stores the requested action for the
 *  Rust UI (new chat / voice dictation / library) and then brings the main app task to the front. */
public class WidgetActionActivity extends Activity {
    @Override
    protected void onCreate(Bundle savedInstanceState) {
        super.onCreate(savedInstanceState);
        try {
            Intent in = getIntent();
            String action = in != null ? in.getStringExtra("os_action") : null;
            if (action == null || action.isEmpty()) action = "open";
            Bridge.setPendingAction(action);
            Intent launch = new Intent();
            launch.setClassName(this, "com.openstudio.mobile.MainActivity");
            launch.addFlags(Intent.FLAG_ACTIVITY_NEW_TASK | Intent.FLAG_ACTIVITY_SINGLE_TOP | Intent.FLAG_ACTIVITY_CLEAR_TOP);
            startActivity(launch);
        } catch (Throwable t) {}
        finish();
        try { overridePendingTransition(0, 0); } catch (Throwable t) {}
    }
}

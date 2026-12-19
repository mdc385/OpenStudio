package com.openstudio.mobile;

import android.app.PendingIntent;
import android.appwidget.AppWidgetManager;
import android.content.ComponentName;
import android.content.Context;
import android.content.Intent;
import android.content.SharedPreferences;
import android.graphics.Bitmap;
import android.graphics.BitmapFactory;
import android.graphics.BitmapShader;
import android.graphics.Canvas;
import android.graphics.Paint;
import android.graphics.RectF;
import android.graphics.Shader;
import android.widget.RemoteViews;

import java.io.File;

/** Builds and pushes the home-screen widgets (Quick actions + Recent image).
 *  Every entry point is wrapped so a widget problem can never crash the app. */
final class Widgets {
    static final String PREFS = "os_widget";
    private static final int REQ_OPEN = 101;
    private static final int REQ_NEW = 102;
    private static final int REQ_VOICE = 103;
    private static final int REQ_LIBRARY = 104;
    private static final int REQ_RECENT = 105;

    private Widgets() {}

    static void updateAll(final Context ctx) {
        if (ctx == null) return;
        try { updateQuick(ctx); } catch (Throwable t) {}
        try { updateRecent(ctx); } catch (Throwable t) {}
    }

    private static PendingIntent actionIntent(Context ctx, String action, int req) {
        Intent i = new Intent(ctx, WidgetActionActivity.class);
        i.putExtra("os_action", action);
        i.addFlags(Intent.FLAG_ACTIVITY_NEW_TASK | Intent.FLAG_ACTIVITY_NO_ANIMATION);
        int flags = PendingIntent.FLAG_UPDATE_CURRENT | PendingIntent.FLAG_IMMUTABLE;
        return PendingIntent.getActivity(ctx, req, i, flags);
    }

    static void updateQuick(Context ctx) {
        SharedPreferences sp = ctx.getSharedPreferences(PREFS, Context.MODE_PRIVATE);
        String status = sp.getString("status", "");
        boolean online = sp.getBoolean("online", false);
        String model = sp.getString("model", "");
        RemoteViews rv = new RemoteViews(ctx.getPackageName(), R.layout.widget_quick);
        if (status == null || status.isEmpty()) {
            rv.setTextViewText(R.id.q_status, ctx.getString(R.string.widget_status_idle));
            rv.setTextColor(R.id.q_status, 0xFF9AA1AB);
        } else {
            rv.setTextViewText(R.id.q_status, (online ? "\u25CF " : "\u25CB ") + status);
            rv.setTextColor(R.id.q_status, online ? 0xFF4ADE80 : 0xFFFFA94D);
        }
        if (model != null && !model.isEmpty()) {
            rv.setTextViewText(R.id.q_model, model);
        }
        rv.setOnClickPendingIntent(R.id.q_root, actionIntent(ctx, "open", REQ_OPEN));
        rv.setOnClickPendingIntent(R.id.q_create, actionIntent(ctx, "new", REQ_NEW));
        rv.setOnClickPendingIntent(R.id.q_voice, actionIntent(ctx, "voice", REQ_VOICE));
        rv.setOnClickPendingIntent(R.id.q_library, actionIntent(ctx, "library", REQ_LIBRARY));
        AppWidgetManager m = AppWidgetManager.getInstance(ctx);
        m.updateAppWidget(new ComponentName(ctx, QuickWidgetProvider.class), rv);
    }

    static void updateRecent(Context ctx) {
        SharedPreferences sp = ctx.getSharedPreferences(PREFS, Context.MODE_PRIVATE);
        String model = sp.getString("model", "");
        RemoteViews rv = new RemoteViews(ctx.getPackageName(), R.layout.widget_recent);
        Bitmap bmp = latestImage(ctx);
        if (bmp != null) {
            rv.setImageViewBitmap(R.id.r_image, bmp);
        } else {
            rv.setImageViewResource(R.id.r_image, R.mipmap.ic_launcher);
        }
        String label;
        if (bmp == null) label = ctx.getString(R.string.widget_recent_empty);
        else if (model == null || model.isEmpty()) label = ctx.getString(R.string.widget_recent_title);
        else label = model;
        rv.setTextViewText(R.id.r_label, label);
        rv.setOnClickPendingIntent(R.id.r_root, actionIntent(ctx, "library", REQ_RECENT));
        AppWidgetManager m = AppWidgetManager.getInstance(ctx);
        m.updateAppWidget(new ComponentName(ctx, RecentWidgetProvider.class), rv);
    }

    /** Newest PNG in the app's private library, decoded small, cover-cropped to the widget shape,
     *  rounded and kept well under the RemoteViews binder limit (336x224 ARGB = ~300 KB). */
    private static Bitmap latestImage(Context ctx) {
        try {
            File dir = new File(ctx.getFilesDir(), "library");
            File[] files = dir.listFiles();
            if (files == null) return null;
            File best = null;
            long bestT = -1;
            for (int i = 0; i < files.length; i++) {
                File f = files[i];
                if (f == null || !f.isFile()) continue;
                String n = f.getName().toLowerCase();
                if (!n.endsWith(".png") || n.startsWith("thumb_")) continue;
                long t = f.lastModified();
                if (t > bestT) {
                    bestT = t;
                    best = f;
                }
            }
            if (best == null) return null;
            BitmapFactory.Options o = new BitmapFactory.Options();
            o.inJustDecodeBounds = true;
            BitmapFactory.decodeFile(best.getAbsolutePath(), o);
            if (o.outWidth <= 0 || o.outHeight <= 0) return null;
            int sample = 1;
            while ((o.outWidth / sample) > 720 || (o.outHeight / sample) > 720) sample *= 2;
            BitmapFactory.Options o2 = new BitmapFactory.Options();
            o2.inSampleSize = sample;
            Bitmap src = BitmapFactory.decodeFile(best.getAbsolutePath(), o2);
            if (src == null) return null;
            final int outW = 336, outH = 224;
            float sc = Math.max((float) outW / src.getWidth(), (float) outH / src.getHeight());
            int cw = Math.min(src.getWidth(), Math.max(1, (int) (outW / sc)));
            int ch = Math.min(src.getHeight(), Math.max(1, (int) (outH / sc)));
            int cx = Math.max(0, (src.getWidth() - cw) / 2);
            int cy = Math.max(0, (src.getHeight() - ch) / 2);
            Bitmap cropped = Bitmap.createBitmap(src, cx, cy, cw, ch);
            Bitmap scaled = Bitmap.createScaledBitmap(cropped, outW, outH, true);
            return roundCorners(scaled, 26f);
        } catch (Throwable t) {
            return null;
        }
    }

    private static Bitmap roundCorners(Bitmap src, float radius) {
        try {
            int w = src.getWidth(), h = src.getHeight();
            Bitmap out = Bitmap.createBitmap(w, h, Bitmap.Config.ARGB_8888);
            Canvas c = new Canvas(out);
            Paint p = new Paint(Paint.ANTI_ALIAS_FLAG);
            p.setShader(new BitmapShader(src, Shader.TileMode.CLAMP, Shader.TileMode.CLAMP));
            c.drawRoundRect(new RectF(0, 0, w, h), radius, radius, p);
            return out;
        } catch (Throwable t) {
            return src;
        }
    }
}

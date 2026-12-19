package com.openstudio.mobile;

import android.appwidget.AppWidgetManager;
import android.appwidget.AppWidgetProvider;
import android.content.Context;

/** "OpenStudio Recent" 3x2 home-screen widget: your latest generated image (tap → Library). */
public class RecentWidgetProvider extends AppWidgetProvider {
    @Override
    public void onUpdate(Context context, AppWidgetManager appWidgetManager, int[] appWidgetIds) {
        try {
            Widgets.updateRecent(context.getApplicationContext());
        } catch (Throwable t) {}
    }

    @Override
    public void onEnabled(Context context) {
        try {
            Widgets.updateRecent(context.getApplicationContext());
        } catch (Throwable t) {}
    }
}

package com.openstudio.mobile;

import android.appwidget.AppWidgetManager;
import android.appwidget.AppWidgetProvider;
import android.content.Context;

/** "OpenStudio Quick" 4x2 home-screen widget: status + Create / Voice / Library shortcuts. */
public class QuickWidgetProvider extends AppWidgetProvider {
    @Override
    public void onUpdate(Context context, AppWidgetManager appWidgetManager, int[] appWidgetIds) {
        try {
            Widgets.updateQuick(context.getApplicationContext());
        } catch (Throwable t) {}
    }

    @Override
    public void onEnabled(Context context) {
        try {
            Widgets.updateQuick(context.getApplicationContext());
        } catch (Throwable t) {}
    }
}

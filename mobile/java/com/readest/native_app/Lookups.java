package com.readest.native_app;

import android.app.Activity;
import android.app.PendingIntent;
import android.content.ActivityNotFoundException;
import android.content.BroadcastReceiver;
import android.content.ComponentName;
import android.content.Context;
import android.content.Intent;
import android.content.SharedPreferences;
import android.content.pm.PackageManager;
import android.content.pm.ResolveInfo;
import android.net.Uri;
import android.os.Build;
import java.util.ArrayList;
import java.util.HashSet;
import java.util.List;
import java.util.Set;

/**
 * Words that are looked up in another app: which there are, and which the reader wants (Readest's LookupDispatch.kt). Browsers
 * take any words, too, and on some phones all of them: they are left out.
 */
final class Lookups {
    private static SharedPreferences kept(Context c) {
        return c.getSharedPreferences("lookups", Context.MODE_PRIVATE);
    }

    private static ComponentName of(ResolveInfo app) {
        return new ComponentName(app.activityInfo.packageName, app.activityInfo.name);
    }

    private static List<ResolveInfo> apps(Context c, boolean browsers) {
        PackageManager all = c.getPackageManager();
        Set<String> web = new HashSet<>();
        for (ResolveInfo b : all.queryIntentActivities(new Intent(Intent.ACTION_VIEW, Uri.parse("https://www.example.com")).addCategory(Intent.CATEGORY_BROWSABLE), 0)) web.add(b.activityInfo.packageName);
        List<ResolveInfo> out = new ArrayList<>();
        for (ResolveInfo a : all.queryIntentActivities(new Intent(Intent.ACTION_PROCESS_TEXT).setType("text/plain"), 0)) if (web.contains(a.activityInfo.packageName) == browsers) out.add(a);
        return out;
    }

    /** Each on a line: its component, its name, and whether it is the one. */
    static String all(Context c) {
        String chosen = kept(c).getString("app", "");
        StringBuilder out = new StringBuilder();
        for (ResolveInfo a : apps(c, false)) {
            String id = of(a).flattenToString();
            out.append(id).append('\t').append(a.loadLabel(c.getPackageManager()).toString().replaceAll("[\t\n]", " ")).append('\t').append(id.equals(chosen) ? 1 : 0).append('\n');
        }
        return out.toString();
    }

    static void choose(Context c, String id) {
        kept(c).edit().putString("app", id).apply();
    }

    static void send(Activity it, String word) {
        Intent define = new Intent(Intent.ACTION_PROCESS_TEXT).setType("text/plain").putExtra(Intent.EXTRA_PROCESS_TEXT, word).putExtra(Intent.EXTRA_PROCESS_TEXT_READONLY, true);
        List<ResolveInfo> apps = apps(it, false), browsers = apps(it, true);
        String chosen = kept(it).getString("app", "");
        if (apps.isEmpty()) throw new ActivityNotFoundException("no dictionary");
        for (ResolveInfo a : apps) {
            if (of(a).flattenToString().equals(chosen)) {
                it.startActivity(define.setComponent(of(a)));
                return;
            }
        }
        // It is gone.
        if (!chosen.isEmpty()) choose(it, "");
        if (browsers.isEmpty()) {
            it.startActivity(define);
        } else if (apps.size() == 1) {
            it.startActivity(define.setComponent(of(apps.get(0))));
        } else {
            int flags = PendingIntent.FLAG_UPDATE_CURRENT | (Build.VERSION.SDK_INT >= 31 ? PendingIntent.FLAG_MUTABLE : 0);
            PendingIntent tells = PendingIntent.getBroadcast(it, 0, new Intent(it, Chosen.class), flags);
            ComponentName[] out = new ComponentName[browsers.size()];
            for (int i = 0; i < out.length; i++) out[i] = of(browsers.get(i));
            it.startActivity(Intent.createChooser(define, null, tells.getIntentSender()).putExtra(Intent.EXTRA_EXCLUDE_COMPONENTS, out));
        }
    }

    /** The app that was picked from several is the one from then on. */
    public static final class Chosen extends BroadcastReceiver {
        @SuppressWarnings("deprecation")
        @Override public void onReceive(Context c, Intent intent) {
            ComponentName app = intent.getParcelableExtra(Intent.EXTRA_CHOSEN_COMPONENT);
            if (app != null) choose(c, app.flattenToString());
        }
    }
}

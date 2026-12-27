package com.readest.native_app;

import android.app.Activity;
import android.content.ContentProviderClient;
import android.content.ContentValues;
import android.content.pm.PackageManager;
import android.database.Cursor;
import android.net.Uri;
import org.json.JSONArray;
import org.json.JSONException;
import org.json.JSONObject;
import java.util.Iterator;

/** AnkiDroid's content provider. What is asked of it is made in core/src/anki.rs; this only moves rows. */
final class Anki {
    static final String PACKAGE = "com.ichi2.anki", PERMISSION = "com.ichi2.anki.permission.READ_WRITE_DATABASE", AT = PACKAGE + ".flashcards";
    static final int ASKED = 7;
    /** The reader answered since it was asked for. */
    static volatile boolean answered;

    static String tell(Activity it, String json) throws JSONException {
        JSONObject out = new JSONObject();
        try {
            JSONObject q = new JSONObject(json);
            Uri uri = Uri.parse("content://" + AT + "/" + q.optString("path"));
            switch (q.getString("do")) {
                case "status": {
                    boolean there = true;
                    try { it.getPackageManager().getPackageInfo(PACKAGE, 0); } catch (PackageManager.NameNotFoundException e) { there = false; }
                    out.put("installed", there).put("granted", it.checkSelfPermission(PERMISSION) == PackageManager.PERMISSION_GRANTED).put("asked", answered);
                    break;
                }
                case "permission":
                    answered = false;
                    it.runOnUiThread(() -> it.requestPermissions(new String[] {PERMISSION}, ASKED));
                    break;
                case "query": {
                    JSONArray columns = q.getJSONArray("columns");
                    String[] names = new String[columns.length()];
                    for (int i = 0; i < names.length; i++) names[i] = columns.getString(i);
                    // A client throws where the provider died; the resolver would give no list, as for a search that nothing fits.
                    try (ContentProviderClient client = it.getContentResolver().acquireUnstableContentProviderClient(AT)) {
                        if (client == null) throw new java.io.IOException("AnkiDroid is not available");
                        try (Cursor c = client.query(uri, names, q.isNull("where") ? null : q.getString("where"), null, null)) {
                            if (c == null) break;
                            JSONArray rows = new JSONArray();
                            while (c.moveToNext()) {
                                JSONArray row = new JSONArray();
                                for (String name : names) {
                                    String text = c.getString(c.getColumnIndexOrThrow(name));
                                    row.put(text == null ? "" : text);
                                }
                                rows.put(row);
                            }
                            out.put("rows", rows);
                        }
                    }
                    break;
                }
                case "insert": {
                    Uri made = it.getContentResolver().insert(uri, values(q.getJSONObject("values")));
                    // A field's address ends with its place among them, which is a number, too.
                    if (made != null) out.put("id", Long.parseLong(made.getLastPathSegment()));
                    break;
                }
                case "update": out.put("count", it.getContentResolver().update(uri, values(q.getJSONObject("values")), null, null)); break;
                case "bulk": {
                    JSONArray rows = q.getJSONArray("rows");
                    ContentValues[] all = new ContentValues[rows.length()];
                    for (int i = 0; i < all.length; i++) all[i] = values(rows.getJSONObject(i));
                    out.put("count", it.getContentResolver().bulkInsert(uri, all));
                    break;
                }
            }
        } catch (SecurityException e) {
            out.put("error", "permission");
        } catch (IllegalStateException e) {
            // It was never opened, so that it has no collection yet.
            out.put("error", "not_ready");
        } catch (IllegalArgumentException e) {
            out.put("error", "unsupported");
        } catch (Exception e) {
            android.util.Log.w("readest", "AnkiDroid: " + e);
            out.put("error", String.valueOf(e.getMessage()));
        }
        return out.toString();
    }

    private static ContentValues values(JSONObject from) throws JSONException {
        ContentValues out = new ContentValues();
        for (Iterator<String> keys = from.keys(); keys.hasNext(); ) {
            String key = keys.next();
            Object value = from.get(key);
            if (value instanceof Number) out.put(key, ((Number) value).longValue()); else out.put(key, String.valueOf(value));
        }
        return out;
    }
}

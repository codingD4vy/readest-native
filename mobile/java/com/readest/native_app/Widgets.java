package com.readest.native_app;

import android.app.Activity;
import android.app.AlertDialog;
import android.app.PendingIntent;
import android.appwidget.AppWidgetManager;
import android.appwidget.AppWidgetProvider;
import android.content.ComponentName;
import android.content.Context;
import android.content.Intent;
import android.graphics.Bitmap;
import android.graphics.BitmapFactory;
import android.graphics.BitmapShader;
import android.graphics.Canvas;
import android.graphics.Matrix;
import android.graphics.Paint;
import android.graphics.RectF;
import android.graphics.Shader;
import android.graphics.Typeface;
import android.net.Uri;
import android.os.Build;
import android.os.Bundle;
import android.util.TypedValue;
import android.view.ContextThemeWrapper;
import android.view.Gravity;
import android.view.View;
import android.widget.ArrayAdapter;
import android.widget.Button;
import android.widget.CheckBox;
import android.widget.LinearLayout;
import android.widget.RemoteViews;
import android.widget.ScrollView;
import android.widget.Spinner;
import android.widget.TextView;
import java.io.File;
import java.nio.charset.StandardCharsets;
import java.nio.file.Files;
import java.util.ArrayList;
import java.util.List;
import org.json.JSONArray;
import org.json.JSONException;
import org.json.JSONObject;

/**
 * The widgets for the home screen: a shelf, and the book that is read now, after Readest's BookshelfWidgetProviders.kt and
 * ReadingWidgetProviders.kt. What there is to show the app tells ({@link #tell}, from the core's `widgets`) and it is kept in a
 * file, as they are drawn while the app isn't there; how each shows it the reader chose in {@link Setup}.
 */
public final class Widgets {
    private static final int WIDTH = 240, HEIGHT = 360, MOST = 5;

    private static File file(Context c) { return new File(c.getFilesDir(), "widgets.json"); }

    private static JSONObject told(Context c) {
        try { return new JSONObject(new String(Files.readAllBytes(file(c).toPath()), StandardCharsets.UTF_8)); } catch (Exception e) { return new JSONObject(); }
    }

    static void tell(Context c, String told) throws java.io.IOException {
        byte[] now = told.getBytes(StandardCharsets.UTF_8);
        if (file(c).exists() && java.util.Arrays.equals(now, Files.readAllBytes(file(c).toPath()))) return;
        Files.write(file(c).toPath(), now);
        draw(c);
    }

    /** All there are, anew: also as the voice begins or rests. */
    static void draw(Context c) {
        AppWidgetManager all = AppWidgetManager.getInstance(c);
        if (all == null) return;
        for (Class<?> kind : new Class<?>[] {Shelf.class, Reading.class}) {
            int[] ids = all.getAppWidgetIds(new ComponentName(c, kind));
            if (ids.length > 0) c.sendBroadcast(new Intent(AppWidgetManager.ACTION_APPWIDGET_UPDATE).setComponent(new ComponentName(c, kind)).putExtra(AppWidgetManager.EXTRA_APPWIDGET_IDS, ids));
        }
    }

    private static JSONObject chosen(Context c, int id) {
        try { return new JSONObject(c.getSharedPreferences("widgets", 0).getString("" + id, "{}")); } catch (JSONException e) { return new JSONObject(); }
    }

    /** Draws what it was asked for; the app is told what it is by its manifest. */
    private abstract static class Kind extends AppWidgetProvider {
        abstract RemoteViews views(Context c, int id, JSONObject told, JSONObject how) throws JSONException;

        @Override public void onUpdate(Context c, AppWidgetManager all, int[] ids) {
            JSONObject told = told(c);
            for (int id : ids) {
                // One that is refused, as its pictures are too large for this device, must not end the app.
                try { all.updateAppWidget(id, views(c, id, told, chosen(c, id))); } catch (Exception e) { android.util.Log.w("readest", "widget: " + e); }
            }
        }

        @Override public void onDeleted(Context c, int[] ids) {
            android.content.SharedPreferences.Editor kept = c.getSharedPreferences("widgets", 0).edit();
            for (int id : ids) kept.remove("" + id);
            kept.apply();
        }
    }

    public static class Shelf extends Kind {
        @Override RemoteViews views(Context c, int id, JSONObject told, JSONObject how) throws JSONException {
            RemoteViews v = new RemoteViews(c.getPackageName(), R.layout.widget_bookshelf);
            JSONArray shelves = told.optJSONArray("shelves");
            JSONObject shelf = null, recent = null;
            for (int i = 0; shelves != null && i < shelves.length(); i++) {
                JSONObject s = shelves.getJSONObject(i);
                if (s.getString("id").equals(how.optString("shelf", "recent"))) shelf = s;
                if (s.getString("id").equals("recent")) recent = s;
            }
            if (shelf == null) shelf = recent;
            boolean titles = how.optBoolean("titles"), heads = how.optBoolean("header") && shelf != null;
            v.setViewVisibility(R.id.heading, heads ? View.VISIBLE : View.GONE);
            if (heads) head(c, v, R.id.heading, shelf.getString("name"), how);
            JSONArray items = shelf == null ? new JSONArray() : shelf.getJSONArray("items");
            v.removeAllViews(R.id.grid);
            v.setViewVisibility(R.id.empty, items.length() == 0 ? View.VISIBLE : View.GONE);
            v.setViewVisibility(R.id.grid, items.length() == 0 ? View.GONE : View.VISIBLE);
            PendingIntent app = PendingIntent.getActivity(c, id, c.getPackageManager().getLaunchIntentForPackage(c.getPackageName()), PendingIntent.FLAG_IMMUTABLE);
            v.setOnClickPendingIntent(R.id.empty, app);
            if (shelf != null) v.setTextViewText(R.id.empty, told.optString("empty"));
            int rows = Math.min(MOST, Math.max(1, how.optInt("rows", 1))), columns = Math.min(MOST, Math.max(1, how.optInt("columns", 3)));
            // All pictures of a widget together may be six times the screen.
            int by = rows * columns > 9 ? 2 : 1;
            boolean voice = false;
            for (int r = 0; r < rows && items.length() > 0; r++) {
                RemoteViews row = new RemoteViews(c.getPackageName(), R.layout.widget_row);
                for (int k = 0; k < columns; k++) {
                    RemoteViews cell = new RemoteViews(c.getPackageName(), R.layout.widget_cell);
                    int at = r * columns + k;
                    if (at < items.length()) {
                        JSONObject item = items.getJSONObject(at);
                        JSONArray books = item.getJSONArray("books");
                        boolean group = item.has("name");
                        JSONObject first = books.getJSONObject(0);
                        for (int i = 0; i < books.length(); i++) voice |= VoiceService.reads(books.getJSONObject(i).optString("cover"));
                        cell.setImageViewBitmap(R.id.cover, group ? many(books, WIDTH / by, HEIGHT / by) : one(first, WIDTH / by, HEIGHT / by, true));
                        cell.setViewVisibility(R.id.title, titles ? View.VISIBLE : View.GONE);
                        cell.setTextViewText(R.id.title, group ? item.getString("name") : first.getString("title"));
                        cell.setOnClickPendingIntent(R.id.cell, group ? app : book(c, first.getString("hash"), id * MOST * MOST + at));
                    } else {
                        cell.setViewVisibility(R.id.cell, View.INVISIBLE);
                    }
                    row.addView(R.id.row, cell);
                }
                v.addView(R.id.grid, row);
            }
            voice(c, v, voice && how.optBoolean("voice", true));
            return v;
        }
    }

    public static class Reading extends Kind {
        @Override RemoteViews views(Context c, int id, JSONObject told, JSONObject how) throws JSONException {
            RemoteViews v = new RemoteViews(c.getPackageName(), R.layout.widget_reading);
            JSONObject book = told.optJSONObject("now");
            boolean eink = told.optBoolean("eink"), heads = how.optBoolean("header", true);
            int size = how.optInt("text", 16);
            v.setViewVisibility(R.id.reading_header, heads ? View.VISIBLE : View.GONE);
            if (heads) head(c, v, R.id.reading_header, told.optString("reading", c.getString(R.string.reading_widget_label)), how);
            v.setViewVisibility(R.id.reading_book_row, book == null ? View.GONE : View.VISIBLE);
            v.setViewVisibility(R.id.reading_empty, book == null ? View.VISIBLE : View.GONE);
            v.setTextViewText(R.id.reading_empty, told.optString("nothing"));
            if (book != null) {
                v.setImageViewBitmap(R.id.reading_cover, one(book, WIDTH, HEIGHT, false));
                v.setTextViewText(R.id.reading_title, book.getString("title"));
                v.setTextViewText(R.id.reading_author, book.getString("author"));
                v.setTextViewTextSize(R.id.reading_title, TypedValue.COMPLEX_UNIT_SP, size);
                v.setTextViewTextSize(R.id.reading_author, TypedValue.COMPLEX_UNIT_SP, size - 3);
                v.setViewPadding(R.id.reading_author, 0, 0, 0, dp(c, Math.round(size * 0.75f)));
                v.setViewVisibility(R.id.reading_progress_bar, eink ? View.GONE : View.VISIBLE);
                v.setViewVisibility(R.id.reading_progress_bar_eink, eink ? View.VISIBLE : View.GONE);
                v.setProgressBar(eink ? R.id.reading_progress_bar_eink : R.id.reading_progress_bar, 100, book.getInt("percent"), false);
                List<String> says = new ArrayList<>();
                if (how.optBoolean("percent", true)) says.add(book.getString("read"));
                String left = (how.optBoolean("time") ? book.getString("time") : "") + "\n" + (how.optBoolean("left") ? book.getString("left") : "");
                says.add(left.trim().replace("\n", " · "));
                if (how.optBoolean("page", true)) says.add(book.getString("page"));
                says.removeIf(String::isEmpty);
                int[] text = {R.id.reading_stat_0, R.id.reading_stat_1, R.id.reading_stat_2}, pad = {0, R.id.reading_stat_1_pad, R.id.reading_stat_2_pad}, gap = {0, R.id.reading_stat_1_gap, R.id.reading_stat_2_gap};
                for (int i = 0; i < 3; i++) {
                    boolean on = i < says.size(), last = i == says.size() - 1;
                    v.setViewVisibility(text[i], on ? View.VISIBLE : View.GONE);
                    v.setTextViewTextSize(text[i], TypedValue.COMPLEX_UNIT_SP, size - 4);
                    if (on) v.setTextViewText(text[i], says.get(i));
                    if (i == 0) continue;
                    // They stand together at the left, but the last is at the right.
                    v.setViewVisibility(pad[i], on && !last ? View.VISIBLE : View.GONE);
                    v.setViewVisibility(gap[i], on && last ? View.VISIBLE : View.GONE);
                }
                v.setOnClickPendingIntent(R.id.reading_book_row, book(c, book.getString("hash"), 1_000_000 + id));
            }
            voice(c, v, book != null && VoiceService.reads(book.optString("cover")) && how.optBoolean("voice", true));
            if (eink) {
                Context themed = new ContextThemeWrapper(c, R.style.BookshelfWidgetTheme);
                for (int view : new int[] {R.id.reading_header, R.id.reading_empty, R.id.reading_title, R.id.reading_author, R.id.reading_stat_0, R.id.reading_stat_1, R.id.reading_stat_2}) {
                    if (Build.VERSION.SDK_INT >= 31) v.setColorStateList(view, "setTextColor", R.color.widget_eink_ink); else v.setTextColor(view, themed.getColor(R.color.widget_eink_ink));
                }
            }
            return v;
        }
    }

    private static int dp(Context c, int v) { return Math.round(v * c.getResources().getDisplayMetrics().density); }

    private static void head(Context c, RemoteViews v, int view, String text, JSONObject how) {
        int size = how.optInt("size", 14);
        v.setTextViewText(view, text);
        v.setTextViewTextSize(view, TypedValue.COMPLEX_UNIT_SP, size);
        v.setViewPadding(view, 0, 0, 0, dp(c, size / 4));
    }

    private static PendingIntent book(Context c, String hash, int code) {
        return PendingIntent.getActivity(c, code, new Intent(Intent.ACTION_VIEW, Uri.parse("readest://book/" + hash)).setPackage(c.getPackageName()), PendingIntent.FLAG_UPDATE_CURRENT | PendingIntent.FLAG_IMMUTABLE);
    }

    /** What the voice that reads the book is told with. */
    private static void voice(Context c, RemoteViews v, boolean on) {
        v.setViewVisibility(R.id.tts_bar, on ? View.VISIBLE : View.GONE);
        if (!on) return;
        v.setImageViewResource(R.id.btn_play_pause, VoiceService.plays() ? R.drawable.ic_widget_pause : R.drawable.ic_widget_play);
        v.setOnClickPendingIntent(R.id.btn_prev, VoiceService.press(c, "previous"));
        v.setOnClickPendingIntent(R.id.btn_play_pause, VoiceService.press(c, VoiceService.plays() ? "pause" : "play"));
        v.setOnClickPendingIntent(R.id.btn_next, VoiceService.press(c, "next"));
    }

    /** A picture in this size, cut to it, with round corners; nothing where there is none. */
    private static void put(Canvas on, String path, RectF to, float round) {
        BitmapFactory.Options how = new BitmapFactory.Options();
        how.inJustDecodeBounds = true;
        BitmapFactory.decodeFile(path, how);
        how.inJustDecodeBounds = false;
        for (how.inSampleSize = 1; Math.max(how.outWidth, how.outHeight) / how.inSampleSize > 2 * to.height(); ) how.inSampleSize *= 2;
        Bitmap all = path.isEmpty() ? null : BitmapFactory.decodeFile(path, how);
        Paint paint = new Paint(Paint.ANTI_ALIAS_FLAG | Paint.FILTER_BITMAP_FLAG);
        if (all == null) {
            paint.setColor(0x33808080);
        } else {
            float by = Math.max(to.width() / all.getWidth(), to.height() / all.getHeight());
            Matrix there = new Matrix();
            there.setScale(by, by);
            there.postTranslate(to.centerX() - all.getWidth() * by / 2, to.centerY() - all.getHeight() * by / 2);
            BitmapShader shader = new BitmapShader(all, Shader.TileMode.CLAMP, Shader.TileMode.CLAMP);
            shader.setLocalMatrix(there);
            paint.setShader(shader);
        }
        on.drawRoundRect(to, round, round, paint);
    }

    /** A book's cover, and how far it is read, if it is. */
    private static Bitmap one(JSONObject book, int width, int height, boolean progress) throws JSONException {
        Bitmap out = Bitmap.createBitmap(width, height, Bitmap.Config.ARGB_8888);
        Canvas on = new Canvas(out);
        put(on, book.optString("cover"), new RectF(0, 0, width, height), width * 0.075f);
        if (!progress || !book.optBoolean("reads")) return out;
        int percent = book.getInt("percent");
        float w = width, pad = w * 0.05f, high = w * 0.035f, top = height - pad - high, right = pad + (w - 2 * pad) * percent / 100;
        Paint p = new Paint(Paint.ANTI_ALIAS_FLAG);
        p.setColor(0x66000000);
        on.drawRoundRect(new RectF(pad, top, w - pad, top + high), high / 2, high / 2, p);
        p.setColor(0xFF6A4BFF);
        if (right > pad + high / 2) on.drawRoundRect(new RectF(pad, top, right, top + high), high / 2, high / 2, p);
        Paint letters = new Paint(Paint.ANTI_ALIAS_FLAG);
        letters.setColor(0xFFFFFFFF);
        letters.setTextSize(w * 0.085f);
        letters.setTypeface(Typeface.DEFAULT_BOLD);
        Paint.FontMetrics m = letters.getFontMetrics();
        float left = w - pad - letters.measureText(percent + "%") - w * 0.06f, tall = m.descent - m.ascent + w * 0.04f;
        p.setColor(0xB3000000);
        on.drawRoundRect(new RectF(left, pad, w - pad, pad + tall), tall / 2, tall / 2, p);
        on.drawText(percent + "%", left + w * 0.03f, pad + w * 0.02f - m.ascent, letters);
        return out;
    }

    /** A group's first four. */
    private static Bitmap many(JSONArray books, int width, int height) throws JSONException {
        Bitmap out = Bitmap.createBitmap(width, height, Bitmap.Config.ARGB_8888);
        Canvas on = new Canvas(out);
        float s = width / 240f, pad = 8 * s, gap = 6 * s, w = (width - 2 * pad - gap) / 2, h = (height - 2 * pad - gap) / 2;
        if (books.length() == 1) return one(books.getJSONObject(0), width, height, false);
        Paint behind = new Paint(Paint.ANTI_ALIAS_FLAG);
        behind.setColor(0x33808080);
        on.drawRoundRect(new RectF(0, 0, width, height), 18 * s, 18 * s, behind);
        for (int i = 0; i < Math.min(4, books.length()); i++) {
            float x = pad + i % 2 * (w + gap), y = pad + i / 2 * (h + gap);
            put(on, books.getJSONObject(i).optString("cover"), new RectF(x, y, x + w, y + h), 8 * s);
        }
        return out;
    }

    /** What is asked when a widget is put on the screen, or is to be changed. */
    public static class Setup extends Activity {
        private LinearLayout list;
        private JSONObject labels, now;

        @Override protected void onCreate(Bundle state) {
            super.onCreate(state);
            setResult(RESULT_CANCELED);
            int id = getIntent().getIntExtra(AppWidgetManager.EXTRA_APPWIDGET_ID, 0);
            AppWidgetManager all = AppWidgetManager.getInstance(this);
            if (id == 0 || all == null || all.getAppWidgetInfo(id) == null) { finish(); return; }
            boolean shelf = all.getAppWidgetInfo(id).provider.getClassName().equals(Shelf.class.getName());
            JSONObject told = told(this);
            labels = told.optJSONObject("labels") == null ? new JSONObject() : told.optJSONObject("labels");
            now = chosen(this, id);
            Context c = new ContextThemeWrapper(this, Build.VERSION.SDK_INT < 29 ? android.R.style.Theme_DeviceDefault_Light : android.R.style.Theme_DeviceDefault_DayNight);
            list = new LinearLayout(c);
            list.setOrientation(LinearLayout.VERTICAL);
            list.setPadding(dp(c, 24), dp(c, 8), dp(c, 24), 0);
            if (shelf) shelves(c, told.optJSONArray("shelves"));
            check(c, "header", "Show Header", !shelf);
            number(c, "size", "Header Size", 14, 10, 24);
            if (shelf) {
                number(c, "rows", "Rows", 1, 1, MOST);
                number(c, "columns", "Columns", 3, 1, MOST);
                check(c, "titles", "Book Title", false);
            } else {
                number(c, "text", "Font Size", 16, 10, 24);
                check(c, "percent", "Reading Progress", true);
                check(c, "time", "Remaining Time", false);
                check(c, "left", "Remaining Pages", false);
                check(c, "page", "Page Number", true);
            }
            check(c, "voice", "Text to Speech", true);
            ScrollView scrolls = new ScrollView(c);
            scrolls.addView(list);
            new AlertDialog.Builder(c).setTitle(label(shelf ? "Bookshelf" : "Currently Reading")).setView(scrolls)
                .setNegativeButton(label("Cancel"), (d, w) -> finish()).setOnCancelListener(d -> finish())
                .setPositiveButton(label("Save"), (d, w) -> {
                    getSharedPreferences("widgets", 0).edit().putString("" + id, now.toString()).apply();
                    draw(this);
                    setResult(RESULT_OK, new Intent().putExtra(AppWidgetManager.EXTRA_APPWIDGET_ID, id));
                    finish();
                }).show();
        }

        private String label(String name) { return labels.optString(name, name); }

        private void set(String key, Object to) { try { now.put(key, to); } catch (JSONException e) { throw new IllegalArgumentException(e); } }

        private void check(Context c, String key, String name, boolean usual) {
            CheckBox box = new CheckBox(c);
            box.setText(label(name));
            box.setChecked(now.optBoolean(key, usual));
            box.setOnCheckedChangeListener((b, on) -> set(key, on));
            list.addView(box);
        }

        private void number(Context c, String key, String name, int usual, int least, int most) {
            LinearLayout row = new LinearLayout(c);
            row.setGravity(Gravity.CENTER_VERTICAL);
            TextView text = new TextView(c), shows = new TextView(c);
            text.setText(label(name));
            shows.setText("" + now.optInt(key, usual));
            shows.setMinWidth(dp(c, 32));
            shows.setGravity(Gravity.CENTER);
            row.addView(text, new LinearLayout.LayoutParams(0, LinearLayout.LayoutParams.WRAP_CONTENT, 1));
            for (int by : new int[] {-1, 1}) {
                Button b = new Button(c, null, android.R.attr.borderlessButtonStyle);
                b.setText(by < 0 ? "−" : "+");
                b.setContentDescription(label(name) + (by < 0 ? " −" : " +"));
                b.setOnClickListener(v -> {
                    set(key, Math.min(most, Math.max(least, now.optInt(key, usual) + by)));
                    shows.setText("" + now.optInt(key));
                });
                if (by > 0) row.addView(shows);
                row.addView(b, new LinearLayout.LayoutParams(dp(c, 48), LinearLayout.LayoutParams.WRAP_CONTENT));
            }
            list.addView(row);
        }

        private void shelves(Context c, JSONArray all) {
            if (all == null) return;
            List<String> ids = new ArrayList<>(), names = new ArrayList<>();
            for (int i = 0; i < all.length(); i++) {
                ids.add(all.optJSONObject(i).optString("id"));
                names.add(all.optJSONObject(i).optString("name"));
            }
            Spinner choice = new Spinner(c);
            choice.setAdapter(new ArrayAdapter<>(c, android.R.layout.simple_spinner_dropdown_item, names));
            choice.setSelection(Math.max(0, ids.indexOf(now.optString("shelf", "recent"))));
            choice.setOnItemSelectedListener(new android.widget.AdapterView.OnItemSelectedListener() {
                @Override public void onItemSelected(android.widget.AdapterView<?> of, View v, int at, long id) { set("shelf", ids.get(at)); }
                @Override public void onNothingSelected(android.widget.AdapterView<?> of) { }
            });
            list.addView(choice);
        }
    }
}

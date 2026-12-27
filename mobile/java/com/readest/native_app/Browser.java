package com.readest.native_app;

import android.app.Activity;
import android.app.Dialog;
import android.content.ActivityNotFoundException;
import android.content.ClipData;
import android.content.ClipboardManager;
import android.content.Context;
import android.content.Intent;
import android.graphics.Bitmap;
import android.graphics.Color;
import android.graphics.Typeface;
import android.graphics.drawable.ColorDrawable;
import android.graphics.drawable.GradientDrawable;
import android.net.Uri;
import android.os.Handler;
import android.os.Looper;
import android.os.Message;
import android.text.TextUtils;
import android.view.Gravity;
import android.view.KeyEvent;
import android.view.View;
import android.view.Window;
import android.view.WindowInsetsController;
import android.webkit.CookieManager;
import android.webkit.URLUtil;
import android.webkit.WebChromeClient;
import android.webkit.WebResourceRequest;
import android.webkit.WebSettings;
import android.webkit.WebView;
import android.webkit.WebViewClient;
import android.widget.FrameLayout;
import android.widget.LinearLayout;
import android.widget.PopupMenu;
import android.widget.TextView;
import java.io.File;
import java.io.FileOutputStream;
import java.io.IOException;
import java.io.InputStream;
import java.io.OutputStream;
import java.net.HttpURLConnection;
import java.net.URL;
import java.util.ArrayDeque;
import org.json.JSONException;
import org.json.JSONObject;

/**
 * Web pages over all of the screen, in the phone's own web view, and pages that are only read (Readest's
 * WebBrowserController.kt and ClipUrlController.kt). It takes and says the same as the program that does this on computers
 * (browser/src/main.rs).
 */
final class Browser {
    /** Some sites turn others away. */
    private static final String AGENT = "Mozilla/5.0 (Linux; Android 14; Pixel 8) AppleWebKit/537.36 (KHTML, like Gecko) Chrome/124.0.0.0 Mobile Safari/537.36";
    private static final Handler MAIN = new Handler(Looper.getMainLooper());
    private static Browser now;

    static void take(Activity it, String line) {
        MAIN.post(() -> {
            try {
                JSONObject what = new JSONObject(line);
                if (what.has("browse")) {
                    if (now != null) now.leave(new JSONObject().put("closed", true));
                    now = new Browser(it, what.getJSONObject("browse"));
                } else if (what.has("status") && now != null) {
                    JSONObject status = what.getJSONObject("status");
                    now.says(status.getString("state"), status.optString("filename"), status.isNull("bookHash") ? null : status.optString("bookHash"));
                } else if (what.has("render")) {
                    WAITING.add(what.getJSONObject("render"));
                    render(it);
                }
            } catch (JSONException e) {
                tell("closed", true);
            }
        });
    }

    private static void tell(String what, Object value) {
        try {
            ReadestActivity.tell("browser", new JSONObject().put(what, value).toString());
        } catch (JSONException e) {
            // There is nothing in it that couldn't be said.
        }
    }

    private static boolean isWeb(Uri uri) {
        String scheme = uri.getScheme() == null ? "" : uri.getScheme().toLowerCase();
        return scheme.equals("http") || scheme.equals("https") || scheme.equals("about") || scheme.equals("blob") || scheme.equals("data");
    }

    private static void prepare(WebView web) {
        WebSettings s = web.getSettings();
        s.setJavaScriptEnabled(true);
        s.setDomStorageEnabled(true);
        s.setUserAgentString(AGENT);
        s.setMixedContentMode(WebSettings.MIXED_CONTENT_COMPATIBILITY_MODE);
        s.setUseWideViewPort(true);
        s.setLoadWithOverviewMode(true);
        s.setAllowFileAccess(false);
        s.setAllowContentAccess(false);
        CookieManager.getInstance().setAcceptCookie(true);
        // Many ways to sign in go over another site.
        CookieManager.getInstance().setAcceptThirdPartyCookies(web, true);
    }

    // The window

    private final Activity it;
    private final JSONObject wish, labels;
    private final int back, front;
    private final boolean eink, picks;
    private final Dialog dialog;
    private final WebView web;
    private final TextView title, host, goesBack, reload, menu, said, open;
    private final LinearLayout row;
    private final View line;
    private String book;
    private boolean loading, left;
    private final Runnable hides;

    private Browser(Activity it, JSONObject wish) throws JSONException {
        this.it = it;
        this.wish = wish;
        JSONObject options = wish.getJSONObject("options");
        labels = options.getJSONObject("labels");
        back = Color.parseColor(options.getString("background"));
        front = Color.parseColor(options.getString("foreground"));
        eink = options.optBoolean("isEink");
        picks = wish.optBoolean("picks");
        dialog = new Dialog(it, android.R.style.Theme_Black_NoTitleBar);
        dialog.setCancelable(false);
        Window window = dialog.getWindow();
        window.setBackgroundDrawable(new ColorDrawable(back));
        window.setStatusBarColor(back);
        window.setNavigationBarColor(back);
        boolean light = 0.299 * Color.red(back) + 0.587 * Color.green(back) + 0.114 * Color.blue(back) > 153;
        if (android.os.Build.VERSION.SDK_INT >= 30) {
            int bars = WindowInsetsController.APPEARANCE_LIGHT_STATUS_BARS | WindowInsetsController.APPEARANCE_LIGHT_NAVIGATION_BARS;
            window.getDecorView().getWindowInsetsController().setSystemBarsAppearance(light ? bars : 0, bars);
        } else if (light) {
            window.getDecorView().setSystemUiVisibility(View.SYSTEM_UI_FLAG_LIGHT_STATUS_BAR);
        }
        // Back goes through the pages first.
        dialog.setOnKeyListener((d, key, event) -> {
            if (key != KeyEvent.KEYCODE_BACK) return false;
            if (event.getAction() == KeyEvent.ACTION_UP) goBack();
            return true;
        });

        LinearLayout bar = new LinearLayout(it);
        bar.setGravity(Gravity.CENTER_VERTICAL);
        bar.addView(button("✕", "close", () -> leave("closed", true)));
        goesBack = button("‹", "back", this::goBack);
        goesBack.setVisibility(View.INVISIBLE);
        bar.addView(goesBack);
        LinearLayout titles = new LinearLayout(it);
        titles.setOrientation(LinearLayout.VERTICAL);
        title = text(15, true);
        host = text(12, false);
        if (!eink) host.setAlpha(0.7f);
        titles.addView(title);
        titles.addView(host);
        bar.addView(titles, new LinearLayout.LayoutParams(0, LinearLayout.LayoutParams.WRAP_CONTENT, 1));
        reload = button("↻", "reload", () -> {
            if (loading) stop(); else reloads();
        });
        bar.addView(reload);
        menu = button("⋮", "menu", this::menu);
        bar.addView(menu);

        FrameLayout progress = new FrameLayout(it);
        line = new View(it);
        line.setBackgroundColor(front);
        progress.addView(line, new FrameLayout.LayoutParams(0, FrameLayout.LayoutParams.MATCH_PARENT));

        row = new LinearLayout(it);
        row.setGravity(Gravity.CENTER_VERTICAL);
        row.setPadding(dp(16), 0, dp(12), 0);
        row.setVisibility(View.GONE);
        GradientDrawable under = new GradientDrawable();
        under.setColor(eink ? back : Color.argb(20, Color.red(front), Color.green(front), Color.blue(front)));
        if (eink) under.setStroke(dp(1), front);
        row.setBackground(under);
        said = text(13, false);
        said.setGravity(Gravity.START);
        row.addView(said, new LinearLayout.LayoutParams(0, LinearLayout.LayoutParams.WRAP_CONTENT, 1));
        open = text(13, true);
        open.setText(label("open"));
        open.setTextColor(back);
        open.setPadding(dp(14), dp(6), dp(14), dp(6));
        GradientDrawable pill = new GradientDrawable();
        pill.setColor(front);
        pill.setCornerRadius(dp(16));
        open.setBackground(pill);
        open.setOnClickListener(v -> leave("open", book));
        row.addView(open);
        hides = () -> row.setVisibility(View.GONE);

        web = new WebView(it);
        LinearLayout all = new LinearLayout(it);
        all.setOrientation(LinearLayout.VERTICAL);
        all.setBackgroundColor(back);
        all.setFitsSystemWindows(true);
        all.addView(bar, new LinearLayout.LayoutParams(LinearLayout.LayoutParams.MATCH_PARENT, dp(52)));
        all.addView(progress, new LinearLayout.LayoutParams(LinearLayout.LayoutParams.MATCH_PARENT, dp(2)));
        all.addView(row, new LinearLayout.LayoutParams(LinearLayout.LayoutParams.MATCH_PARENT, dp(44)));
        all.addView(web, new LinearLayout.LayoutParams(LinearLayout.LayoutParams.MATCH_PARENT, 0, 1));
        listen();
        dialog.setContentView(all);
        dialog.show();
        web.loadUrl(wish.getString("url"));
    }

    private int dp(int of) {
        return Math.round(of * it.getResources().getDisplayMetrics().density);
    }

    private String label(String key) {
        return labels.optString(key, key);
    }

    private TextView text(int size, boolean bold) {
        TextView text = new TextView(it);
        text.setTextColor(front);
        text.setTextSize(size);
        if (bold) text.setTypeface(Typeface.DEFAULT_BOLD);
        text.setMaxLines(1);
        text.setEllipsize(TextUtils.TruncateAt.END);
        text.setGravity(Gravity.CENTER);
        return text;
    }

    private TextView button(String sign, String name, Runnable does) {
        TextView button = text(22, false);
        button.setText(sign);
        button.setContentDescription(label(name));
        button.setLayoutParams(new LinearLayout.LayoutParams(dp(48), dp(48)));
        button.setOnClickListener(v -> does.run());
        return button;
    }

    private void goBack() {
        if (web.canGoBack()) web.goBack(); else leave("closed", true);
    }

    private void stop() {
        web.stopLoading();
    }

    private void reloads() {
        web.reload();
    }

    private void menu() {
        PopupMenu menu = new PopupMenu(it, this.menu);
        if (!picks) menu.getMenu().add(0, 1, 0, label("clipPage"));
        menu.getMenu().add(0, 2, 0, label("forward")).setEnabled(web.canGoForward());
        menu.getMenu().add(0, 3, 0, label("openInBrowser"));
        menu.getMenu().add(0, 4, 0, label("copyLink"));
        menu.getMenu().add(0, 5, 0, label("signOut"));
        menu.setOnMenuItemClickListener(item -> {
            String url = web.getUrl();
            switch (item.getItemId()) {
                case 1: capture(); break;
                case 2: web.goForward(); break;
                case 3: if (url != null) outside(Uri.parse(url)); break;
                case 4: if (url != null) ((ClipboardManager) it.getSystemService(Context.CLIPBOARD_SERVICE)).setPrimaryClip(ClipData.newPlainText("url", url)); break;
                default: signOut(url);
            }
            return true;
        });
        menu.show();
    }

    private void outside(Uri uri) {
        try {
            it.startActivity(new Intent(Intent.ACTION_VIEW, uri).addCategory(Intent.CATEGORY_BROWSABLE));
        } catch (ActivityNotFoundException | SecurityException e) {
            // Then nothing here can open it.
        }
    }

    private void capture() {
        web.evaluateJavascript(wish.optString("capture"), page -> {
            try {
                JSONObject got = new JSONObject(page);
                if (!got.getString("html").isEmpty()) {
                    leave("page", got);
                    return;
                }
            } catch (JSONException e) {
                // It is no page that can be kept.
            }
            says("failed", label("clipPage"), null);
        });
    }

    /** Only what this site keeps. */
    private void signOut(String url) {
        if (url == null) return;
        CookieManager all = CookieManager.getInstance();
        String cookies = all.getCookie(url), host = Uri.parse(url).getHost();
        for (String cookie : (cookies == null ? "" : cookies).split(";")) {
            String name = cookie.split("=", 2)[0].trim();
            if (name.isEmpty()) continue;
            all.setCookie(url, name + "=; Max-Age=0; Path=/");
            all.setCookie(url, name + "=; Max-Age=0; Path=/; Domain=" + host);
        }
        all.flush();
        web.reload();
    }

    private void says(String state, String file, String hash) {
        MAIN.removeCallbacks(hides);
        said.setText(label(state) + (file.isEmpty() ? "" : " · " + file));
        book = state.equals("added") ? hash : null;
        open.setVisibility(book == null ? View.GONE : View.VISIBLE);
        row.setVisibility(View.VISIBLE);
        if (!state.equals("downloading") && !state.equals("importing")) MAIN.postDelayed(hides, 8000);
    }

    private void leave(String what, Object value) {
        try {
            leave(new JSONObject().put(what, value));
        } catch (JSONException e) {
            // As above.
        }
    }

    private void leave(JSONObject with) {
        if (left) return;
        left = true;
        MAIN.removeCallbacks(hides);
        CookieManager.getInstance().flush();
        web.stopLoading();
        dialog.dismiss();
        web.destroy();
        if (now == this) now = null;
        ReadestActivity.tell("browser", with.toString());
    }

    private void at(String url) {
        Uri uri = url == null ? Uri.EMPTY : Uri.parse(url);
        String name = uri.getHost() == null ? "" : uri.getHost();
        host.setText(name.isEmpty() || "https".equals(uri.getScheme()) ? name : label("notSecure") + " · " + name);
        if (title.getText().length() == 0) title.setText(name);
        goesBack.setVisibility(web.canGoBack() ? View.VISIBLE : View.INVISIBLE);
    }

    private void loads(boolean on) {
        loading = on;
        reload.setText(on ? "✕" : "↻");
        reload.setContentDescription(label(on ? "stop" : "reload"));
    }

    private void progress(int percent) {
        line.getLayoutParams().width = percent >= 100 ? 0 : ((View) line.getParent()).getWidth() * percent / 100;
        line.requestLayout();
    }

    private void listen() {
        prepare(web);
        WebSettings s = web.getSettings();
        s.setSupportMultipleWindows(true);
        s.setBuiltInZoomControls(true);
        s.setDisplayZoomControls(false);
        web.setBackgroundColor(back);
        web.setWebViewClient(new WebViewClient() {
            @Override public boolean shouldOverrideUrlLoading(WebView view, WebResourceRequest asked) {
                Uri uri = asked.getUrl();
                if ("readest-browser.invalid".equals(uri.getHost())) {
                    if (picks && asked.isForMainFrame() && "/image".equals(uri.getPath())) MAIN.post(() -> leave("image", uri.getEncodedQuery()));
                    return true;
                }
                if (isWeb(uri)) return false;
                // Only where the reader pressed something: a page is not to open apps by itself.
                if (asked.hasGesture()) outside(uri);
                return true;
            }

            @Override public void doUpdateVisitedHistory(WebView view, String url, boolean again) {
                at(url);
            }

            @Override public void onPageStarted(WebView view, String url, Bitmap icon) {
                loads(true);
                at(url);
            }

            @Override public void onPageFinished(WebView view, String url) {
                loads(false);
                progress(100);
                if (picks) view.evaluateJavascript(wish.optString("pick"), null);
            }
        });
        web.setWebChromeClient(new WebChromeClient() {
            @Override public void onProgressChanged(WebView view, int percent) {
                progress(percent);
            }

            @Override public void onReceivedTitle(WebView view, String name) {
                title.setText(TextUtils.isEmpty(name) ? host.getText() : name);
            }

            /** What wants another window opens in this one. */
            @Override public boolean onCreateWindow(WebView view, boolean dialog, boolean gesture, Message message) {
                WebView other = new WebView(it);
                other.setWebViewClient(new WebViewClient() {
                    @Override public boolean shouldOverrideUrlLoading(WebView v, WebResourceRequest asked) {
                        if (isWeb(asked.getUrl())) view.loadUrl(asked.getUrl().toString());
                        MAIN.post(v::destroy);
                        return true;
                    }
                });
                ((WebView.WebViewTransport) message.obj).setWebView(other);
                message.sendToTarget();
                return true;
            }
        });
        web.setDownloadListener((url, agent, disposition, type, size) -> {
            if (!picks) download(url, agent, URLUtil.guessFileName(url, disposition, type).replaceAll("[/\\\\:*?\"<>|\\p{Cntrl}]", "_"));
        });
    }

    private void download(String url, String agent, String name) {
        says("downloading", name, null);
        String cookies = CookieManager.getInstance().getCookie(url);
        new Thread(() -> {
            File dir = new File(wish.optString("dir")), file = null;
            boolean good = false;
            try {
                dir.mkdirs();
                int dot = name.lastIndexOf('.');
                for (int n = 0; file == null || !file.createNewFile(); n++) {
                    file = new File(dir, n == 0 ? name : dot > 0 ? name.substring(0, dot) + " (" + n + ")" + name.substring(dot) : name + " (" + n + ")");
                }
                HttpURLConnection to = (HttpURLConnection) new URL(url).openConnection();
                to.setConnectTimeout(15_000);
                to.setReadTimeout(60_000);
                if (agent != null) to.setRequestProperty("User-Agent", agent);
                if (cookies != null) to.setRequestProperty("Cookie", cookies);
                if (to.getResponseCode() / 100 != 2) throw new IOException("HTTP " + to.getResponseCode());
                try (InputStream in = to.getInputStream(); OutputStream out = new FileOutputStream(file)) {
                    byte[] part = new byte[1 << 16];
                    for (int n; (n = in.read(part)) > 0; ) out.write(part, 0, n);
                }
                good = true;
            } catch (IOException | ClassCastException e) {
                if (file != null) file.delete();
            }
            try {
                tell("download", new JSONObject().put("path", file == null ? "" : file.getPath()).put("filename", file == null ? name : file.getName()).put("success", good));
            } catch (JSONException e) {
                // As above.
            }
        }).start();
    }

    // Pages that are only read, one after the other

    private static final int LOOK = 400, LONGEST = 20_000;
    private static final ArrayDeque<JSONObject> WAITING = new ArrayDeque<>();
    private static WebView reads;
    private static JSONObject reading;
    private static boolean loaded;

    private static void render(Activity it) {
        if (reading != null || (reading = WAITING.poll()) == null) return;
        if (reads == null) {
            reads = new WebView(it.getApplicationContext());
            prepare(reads);
            // It is on no screen, but pages ask how large theirs is.
            reads.measure(View.MeasureSpec.makeMeasureSpec(1080, View.MeasureSpec.EXACTLY), View.MeasureSpec.makeMeasureSpec(1920, View.MeasureSpec.EXACTLY));
            reads.layout(0, 0, 1080, 1920);
            reads.setWebViewClient(new WebViewClient() {
                @Override public boolean shouldOverrideUrlLoading(WebView view, WebResourceRequest asked) {
                    return !isWeb(asked.getUrl());
                }

                @Override public void onPageFinished(WebView view, String url) {
                    loaded = true;
                }
            });
        }
        loaded = false;
        reads.loadUrl(reading.optString("url"));
        look(it, reading, android.os.SystemClock.uptimeMillis(), "", 0);
    }

    /** Until its text stays the same. One with little may still be getting it, or asking whether this is a person. */
    private static void look(Activity it, JSONObject what, long since, String last, int same) {
        MAIN.postDelayed(() -> {
            boolean late = android.os.SystemClock.uptimeMillis() - since > LONGEST;
            if (!loaded && !late) {
                look(it, what, since, last, 0);
                return;
            }
            reads.evaluateJavascript("document.readyState + ' ' + (document.body ? document.body.textContent.length : 0)", state -> {
                int again = state.equals(last) && state.startsWith("\"complete") ? same + 1 : 0;
                String[] parts = state.replace("\"", "").split(" ");
                int length = parts.length > 1 ? Integer.parseInt(parts[1]) : 0;
                if (again < (length > 1500 ? 2 : 10) && !late) {
                    look(it, what, since, state, again);
                    return;
                }
                reads.evaluateJavascript("({ url: location.href, html: document.documentElement.outerHTML })", page -> {
                    try {
                        JSONObject got = page.startsWith("{") ? new JSONObject(page) : new JSONObject();
                        tell("rendered", got.put("id", what.getLong("id")));
                    } catch (JSONException e) {
                        // Who waits stops doing so after a while.
                    }
                    reading = null;
                    render(it);
                });
            });
        }, LOOK);
    }
}

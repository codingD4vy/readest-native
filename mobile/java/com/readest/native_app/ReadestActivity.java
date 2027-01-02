package com.readest.native_app;

import android.content.ClipData;
import android.content.ContentValues;
import android.content.Intent;
import android.content.pm.ActivityInfo;
import android.database.Cursor;
import android.graphics.Bitmap;
import android.graphics.Color;
import android.graphics.Insets;
import android.hardware.Sensor;
import android.hardware.SensorEvent;
import android.hardware.SensorEventListener;
import android.hardware.SensorManager;
import android.net.Uri;
import android.os.BatteryManager;
import android.os.Build;
import android.os.Bundle;
import android.os.Environment;
import android.os.VibrationEffect;
import android.os.Vibrator;
import android.provider.DocumentsContract;
import android.provider.MediaStore;
import android.provider.OpenableColumns;
import android.provider.Settings;
import android.system.ErrnoException;
import android.system.Os;
import android.view.Display;
import android.view.HapticFeedbackConstants;
import android.view.InputDevice;
import android.view.KeyEvent;
import android.view.MotionEvent;
import android.view.PixelCopy;
import android.view.Surface;
import android.view.SurfaceHolder;
import android.view.View;
import android.view.Window;
import android.view.WindowInsets;
import android.view.WindowInsetsController;
import android.view.WindowManager;
import android.webkit.MimeTypeMap;
import dev.gpui.mobile.GpuiInputActivity;
import java.io.File;
import java.io.FileInputStream;
import java.io.FileOutputStream;
import java.io.InputStream;
import java.io.OutputStream;
import java.text.SimpleDateFormat;
import java.util.ArrayList;
import java.util.Arrays;
import java.util.Date;
import java.util.List;
import java.util.Locale;
import java.util.concurrent.BlockingQueue;
import java.util.concurrent.LinkedBlockingQueue;

/**
 * What the app wants of the phone, and what the phone has for the app. Rust asks for things with
 * {@link #ask}, and hears of others through {@link #tell}. The bars, the brightness and the keys
 * are handled as in Readest's NativeBridgePlugin.kt and MainActivity.kt.
 */
public class ReadestActivity extends GpuiInputActivity {
    private static volatile ReadestActivity now;
    private static volatile boolean takesVolumeKeys;
    private android.net.wifi.WifiManager.MulticastLock hears;
    private int tookKey = -1;

    static native void tell(String what, String value);

    // Android retains this small checkpoint with the task. A new task has none.
    private static final String SESSION = "reader.session";
    private static native String checkpoint();
    private volatile String restore;
    private boolean presented;
    private Runnable dismissLaunch;

    private static boolean external(Intent intent) {
        String action = intent == null ? null : intent.getAction();
        return Intent.ACTION_VIEW.equals(action) || Intent.ACTION_SEND.equals(action)
                || Intent.ACTION_SEND_MULTIPLE.equals(action);
    }

    @Override protected void onSaveInstanceState(Bundle state) {
        super.onSaveInstanceState(state);
        state.putString(SESSION, checkpoint());
    }

    @Override protected void onCreate(Bundle state) {
        // A recreated task can still carry the original import intent. Only
        // a fresh launch or onNewIntent should import that file.
        restore = state != null ? state.getString(SESSION, "") : external(getIntent()) ? "!external" : "";
        now = this;
        // Snapshot the old directories before any new import can arrive.
        File[] old = new File(getCacheDir(), "taken").listFiles();
        if (old != null && old.length > 0) new Thread(() -> {
            for (File file : old) empty(file);
        }, "clear-imports").start();
        // Older systems leave it to the app where its temporary files go.
        try {
            Os.setenv("TMPDIR", getCacheDir().getPath(), true);
        } catch (ErrnoException e) {
            // Then only what makes such files doesn't work.
        }
        super.onCreate(state);
        if (Build.VERSION.SDK_INT >= 31) getSplashScreen().setOnExitAnimationListener(view -> view.remove());
        Window window = getWindow();
        if (Build.VERSION.SDK_INT >= 28) {
            window.getAttributes().layoutInDisplayCutoutMode = WindowManager.LayoutParams.LAYOUT_IN_DISPLAY_CUTOUT_MODE_SHORT_EDGES;
        }
        window.setStatusBarColor(Color.TRANSPARENT);
        window.setNavigationBarColor(Color.TRANSPARENT);
        if (Build.VERSION.SDK_INT >= 29) window.setNavigationBarContrastEnforced(false);
        if (Build.VERSION.SDK_INT >= 30) window.setDecorFitsSystemWindows(false);
        window.getDecorView().setOnApplyWindowInsetsListener((view, insets) -> {
            around(insets);
            return view.onApplyWindowInsets(insets);
        });
        // One that is made anew was already given what the intent had.
        if (state == null) taken(getIntent());
    }

    // NativeActivity owns the window surface. A child view in that window
    // cannot cover it, even on Android 12 with a SplashScreenView.
    @Override public void onAttachedToWindow() {
        super.onAttachedToWindow();
        if (presented || dismissLaunch != null) return;
        boolean reading = !restore.isEmpty() && !restore.equals("!library");
        View cover = new LaunchSkeleton(this, reading);
        WindowManager.LayoutParams params = new WindowManager.LayoutParams(
                WindowManager.LayoutParams.TYPE_APPLICATION_PANEL,
                WindowManager.LayoutParams.FLAG_NOT_FOCUSABLE
                        | WindowManager.LayoutParams.FLAG_LAYOUT_IN_SCREEN);
        params.token = getWindow().getDecorView().getWindowToken();
        if (Build.VERSION.SDK_INT >= 30) params.setFitInsetsTypes(0);
        if (Build.VERSION.SDK_INT >= 28) params.layoutInDisplayCutoutMode = WindowManager.LayoutParams.LAYOUT_IN_DISPLAY_CUTOUT_MODE_SHORT_EDGES;
        params.windowAnimations = 0;
        getWindowManager().addView(cover, params);
        dismissLaunch = () -> getWindowManager().removeViewImmediate(cover);
    }

    // Vulkan present queues a buffer. PixelCopy waits on its acquire fence,
    // so a busy GPU cannot expose the empty surface during that handoff.
    private void firstBuffer() {
        if (presented || drawn == null || !drawn.getSurface().isValid()) {
            finishLaunch();
            return;
        }
        View decor = getWindow().getDecorView();
        Bitmap pixel = Bitmap.createBitmap(1, 1, Bitmap.Config.ARGB_8888);
        try {
            PixelCopy.request(drawn.getSurface(), pixel, status -> {
                pixel.recycle();
                if (status == PixelCopy.ERROR_SOURCE_NO_DATA && !presented && decor.isAttachedToWindow()) {
                    decor.postOnAnimation(this::firstBuffer);
                } else {
                    finishLaunch();
                }
            }, new android.os.Handler(getMainLooper()));
        } catch (IllegalArgumentException e) {
            pixel.recycle();
            finishLaunch();
        }
    }

    private void finishLaunch() {
        presented = true;
        if (dismissLaunch != null) {
            dismissLaunch.run();
            dismissLaunch = null;
        }
    }

    @Override protected void onNewIntent(Intent intent) {
        if (external(intent)) restore = "!external";
        super.onNewIntent(intent);
        taken(intent);
    }

    @Override protected void onDestroy() {
        finishLaunch();
        super.onDestroy();
        // The native side runs once in a process; the next activity gets a new one. What is read is saved as it is read.
        android.os.Process.killProcess(android.os.Process.myPid());
    }

    /** From the shelf Back leaves the app, which stays as it is. */
    @Override public void onBackPressed() {
        moveTaskToBack(true);
    }

    @Override protected void onResume() {
        super.onResume();
        // The system may have another brightness by now; the app says again what it wants.
        light(-1);
        tell("back", "");
    }

    /** The app asks again once it is back. */
    @Override protected void onStop() {
        super.onStop();
        tell("away", "");
    }

    @Override protected void onPause() {
        super.onPause();
        sense(false);
    }

    private float lux = Float.NaN;
    private final SensorEventListener room = new SensorEventListener() {
        @Override public void onAccuracyChanged(Sensor sensor, int accuracy) {}

        @Override public void onSensorChanged(SensorEvent event) {
            if (Math.abs(event.values[0] - lux) < 0.5f) return;
            lux = event.values[0];
            tell("lux", String.valueOf(lux));
        }
    };

    /** How light it is around the phone is told from now on, or no more. */
    private void sense(boolean on) {
        SensorManager all = (SensorManager) getSystemService(SENSOR_SERVICE);
        all.unregisterListener(room);
        lux = Float.NaN;
        if (on) all.registerListener(room, all.getDefaultSensor(Sensor.TYPE_LIGHT), SensorManager.SENSOR_DELAY_NORMAL);
    }

    /** The native side lets the volume keys through. One whose press is taken is taken when it's let go of, too. */
    @Override public boolean dispatchKeyEvent(KeyEvent event) {
        int key = event.getKeyCode();
        if (event.getAction() == KeyEvent.ACTION_UP && key == tookKey) {
            tookKey = -1;
            return true;
        }
        if (event.getAction() == KeyEvent.ACTION_DOWN && takesVolumeKeys && (key == KeyEvent.KEYCODE_VOLUME_UP || key == KeyEvent.KEYCODE_VOLUME_DOWN)) {
            tookKey = key;
            tell("volume", key == KeyEvent.KEYCODE_VOLUME_UP ? "up" : "down");
            return true;
        }
        String button = event.isFromSource(InputDevice.SOURCE_GAMEPAD) ? button(key) : null;
        if (button != null) {
            if (event.getAction() == KeyEvent.ACTION_DOWN && event.getRepeatCount() == 0) tell("pad", button);
            return true;
        }
        return super.dispatchKeyEvent(event);
    }

    /** A controller's buttons, numbered as browsers do. */
    private static String button(int key) {
        int[] all = {KeyEvent.KEYCODE_BUTTON_A, KeyEvent.KEYCODE_BUTTON_B, KeyEvent.KEYCODE_BUTTON_X, KeyEvent.KEYCODE_BUTTON_Y, KeyEvent.KEYCODE_BUTTON_L1, KeyEvent.KEYCODE_BUTTON_R1, KeyEvent.KEYCODE_BUTTON_L2, KeyEvent.KEYCODE_BUTTON_R2,
            KeyEvent.KEYCODE_BUTTON_SELECT, KeyEvent.KEYCODE_BUTTON_START, KeyEvent.KEYCODE_BUTTON_THUMBL, KeyEvent.KEYCODE_BUTTON_THUMBR, KeyEvent.KEYCODE_DPAD_UP, KeyEvent.KEYCODE_DPAD_DOWN, KeyEvent.KEYCODE_DPAD_LEFT, KeyEvent.KEYCODE_DPAD_RIGHT};
        for (int i = 0; i < all.length; i++) if (all[i] == key) return "Button" + i;
        return null;
    }

    /** Which way the sticks, the cross and the triggers are held: a push is told once. */
    private final int[] held = new int[8];

    @Override public boolean dispatchGenericMotionEvent(MotionEvent event) {
        if (!event.isFromSource(InputDevice.SOURCE_JOYSTICK) || event.getAction() != MotionEvent.ACTION_MOVE) return super.dispatchGenericMotionEvent(event);
        int[] axes = {MotionEvent.AXIS_X, MotionEvent.AXIS_Y, MotionEvent.AXIS_Z, MotionEvent.AXIS_RZ, MotionEvent.AXIS_HAT_X, MotionEvent.AXIS_HAT_Y, MotionEvent.AXIS_LTRIGGER, MotionEvent.AXIS_RTRIGGER};
        String[][] names = {{"Axis0-", "Axis0+"}, {"Axis1-", "Axis1+"}, {"Axis2-", "Axis2+"}, {"Axis3-", "Axis3+"}, {"Button14", "Button15"}, {"Button12", "Button13"}, {null, "Button6"}, {null, "Button7"}};
        for (int i = 0; i < axes.length; i++) {
            float at = event.getAxisValue(axes[i]);
            int way = at > 0.5f ? 1 : at < -0.5f ? -1 : 0;
            if (way == held[i]) continue;
            held[i] = way;
            String name = way == 0 ? null : names[i][way > 0 ? 1 : 0];
            if (name != null) tell("pad", name);
        }
        return true;
    }

    /** What lies over the window: the cutout, the status bar's height, the buttons of the navigation bar, the keyboard, how round its corners are. */
    @SuppressWarnings("deprecation")
    private void around(WindowInsets insets) {
        float dp = getResources().getDisplayMetrics().density;
        int[] cutout = new int[4];
        android.graphics.Rect camera = new android.graphics.Rect();
        int[] buttons = new int[4];
        int keyboard = 0;
        if (Build.VERSION.SDK_INT >= 28 && insets.getDisplayCutout() != null) {
            android.view.DisplayCutout c = insets.getDisplayCutout();
            cutout = new int[] {c.getSafeInsetLeft(), c.getSafeInsetTop(), c.getSafeInsetRight(), c.getSafeInsetBottom()};
            if (Build.VERSION.SDK_INT >= 30 && !insets.isVisible(WindowInsets.Type.statusBars())) {
                for (android.graphics.Rect rect : c.getBoundingRects()) {
                    if (rect.top < cutout[1] && rect.bottom > 0) camera.union(rect);
                }
            }
        }
        if (Build.VERSION.SDK_INT >= 30) {
            keyboard = insets.getInsets(WindowInsets.Type.ime()).bottom;
            // With gestures the bar has nothing to tap on.
            Insets b = Insets.min(insets.getInsetsIgnoringVisibility(WindowInsets.Type.navigationBars()), insets.getInsetsIgnoringVisibility(WindowInsets.Type.tappableElement()));
            buttons = new int[] {b.left, b.top, b.right, b.bottom};
        } else {
            keyboard = Math.max(0, insets.getSystemWindowInsetBottom() - insets.getStableInsetBottom());
        }
        if (Build.VERSION.SDK_INT < 30 && Build.VERSION.SDK_INT != 29 || Build.VERSION.SDK_INT == 29 && Settings.Secure.getInt(getContentResolver(), "navigation_mode", 0) != 2) {
            buttons = new int[] {insets.getStableInsetLeft(), 0, insets.getStableInsetRight(), insets.getStableInsetBottom()};
        }
        int id = getResources().getIdentifier("status_bar_height", "dimen", "android");
        float status = id > 0 ? getResources().getDimensionPixelSize(id) : 0;
        int corner = 0;
        if (Build.VERSION.SDK_INT >= 31) {
            for (int at = 0; at < 4; at++) {
                android.view.RoundedCorner c = insets.getRoundedCorner(at);
                if (c != null) corner = Math.max(corner, c.getRadius());
            }
        }
        tell("around", String.format(Locale.ROOT, "%f %f %f %f %f %f %f %f %f %f %f %f", cutout[0] / dp, cutout[1] / dp, cutout[2] / dp, cutout[3] / dp,
                status / dp, buttons[0] / dp, buttons[2] / dp, buttons[3] / dp, keyboard / dp, corner / dp, camera.left / dp, camera.right / dp));
    }

    /** Files that another app opens with this one or sends to it. */
    @SuppressWarnings("deprecation")
    private void taken(Intent intent) {
        if (intent == null) return;
        List<Uri> uris = new ArrayList<>();
        String action = String.valueOf(intent.getAction());
        boolean view = action.equals(Intent.ACTION_VIEW);
        if (view && intent.getData() != null) {
            Uri uri = intent.getData();
            if ("content".equals(uri.getScheme()) || "file".equals(uri.getScheme())) uris.add(uri);
            else tell("link", uri.toString());
        } else if (action.equals(Intent.ACTION_SEND) || action.equals(Intent.ACTION_SEND_MULTIPLE)) {
            if (action.equals(Intent.ACTION_SEND)) {
                Uri uri = intent.getParcelableExtra(Intent.EXTRA_STREAM);
                if (uri != null) uris.add(uri);
            } else {
                List<Uri> all = intent.getParcelableArrayListExtra(Intent.EXTRA_STREAM);
                if (all != null) for (Uri uri : all) if (uri != null) uris.add(uri);
            }
            // Some providers supply only ClipData. Others duplicate EXTRA_STREAM there.
            ClipData clip = intent.getClipData();
            CharSequence link = intent.getCharSequenceExtra(Intent.EXTRA_TEXT);
            if (uris.isEmpty() && clip != null) {
                for (int i = 0; i < clip.getItemCount(); i++) {
                    ClipData.Item item = clip.getItemAt(i);
                    Uri uri = item.getUri();
                    if (uri != null && "content".equals(uri.getScheme())) uris.add(uri);
                    else if (link == null) link = uri == null ? item.getText() : uri.toString();
                }
            }
            if (uris.isEmpty() && link != null) tell("link", link.toString());
        }
        if (!uris.isEmpty()) new Thread(() -> take(uris, view ? "open" : "add")).start();
    }

    private void take(List<Uri> uris, String for_) {
        StringBuilder paths = new StringBuilder();
        for (Uri uri : uris) {
            try {
                paths.append(copied(uri)).append('\n');
            } catch (Exception e) {
                tell("failed", String.valueOf(e.getMessage()));
            }
        }
        if (paths.length() > 0 || uris.isEmpty()) tell(for_, paths.toString().trim());
    }

    private static void empty(File folder) {
        File[] all = folder.listFiles();
        if (all != null) for (File f : all) empty(f);
        folder.delete();
    }

    /** What a folder and those in it have of files with these endings. */
    private void taken(Uri folder, String in, List<String> endings, List<Uri> into) {
        Uri all = DocumentsContract.buildChildDocumentsUriUsingTree(folder, in);
        try (Cursor c = getContentResolver().query(all, new String[] {DocumentsContract.Document.COLUMN_DOCUMENT_ID, DocumentsContract.Document.COLUMN_DISPLAY_NAME, DocumentsContract.Document.COLUMN_MIME_TYPE}, null, null, null)) {
            while (c != null && c.moveToNext()) {
                String name = String.valueOf(c.getString(1)).toLowerCase(Locale.ROOT);
                if (DocumentsContract.Document.MIME_TYPE_DIR.equals(c.getString(2))) taken(folder, c.getString(0), endings, into);
                else if (endings.contains(name.substring(name.lastIndexOf('.') + 1))) into.add(DocumentsContract.buildDocumentUriUsingTree(folder, c.getString(0)));
            }
        }
    }

    /** What the system's own screens for files answered. */
    @Override protected void onActivityResult(int what, int result, Intent data) {
        Uri uri = result == RESULT_OK && data != null ? data.getData() : null;
        if (what == SAVE) {
            to = uri;
            chosen.add(uri == null ? "" : new File(getCacheDir(), "saved").getPath());
        } else if (what == FOLDER && uri != null) {
            new Thread(() -> {
                List<Uri> uris = new ArrayList<>();
                try {
                    taken(uri, DocumentsContract.getTreeDocumentId(uri), endings, uris);
                } catch (Exception e) {
                    tell("failed", String.valueOf(e.getMessage()));
                }
                take(uris, "add");
            }).start();
        } else {
            super.onActivityResult(what, result, data);
        }
    }

    private static final int SAVE = 71;
    private static final int FOLDER = 72;
    /** Where a file is saved to, once that was chosen; and whether it was, for who waits for that. */
    private static Uri to;
    private static final BlockingQueue<String> chosen = new LinkedBlockingQueue<>();
    private static List<String> endings;

    /** Hands a file that is ready on to where it was to be saved. */
    private void put(File file) throws Exception {
        try (InputStream in = new FileInputStream(file); OutputStream out = getContentResolver().openOutputStream(to, "wt")) {
            copy(in, out);
        }
        file.delete();
    }

    /** Puts a picture with the phone's others, as Readest does, under a name of its own. */
    private void gallery(File file) throws Exception {
        boolean scoped = Build.VERSION.SDK_INT >= 29;
        String ending = file.getName().substring(file.getName().lastIndexOf('.') + 1);
        ContentValues values = new ContentValues();
        values.put(MediaStore.Images.Media.DISPLAY_NAME, new SimpleDateFormat("'readest-'yyyyMMdd-HHmmss-SSS", Locale.ROOT).format(new Date()) + "." + ending);
        values.put(MediaStore.Images.Media.MIME_TYPE, String.valueOf(MimeTypeMap.getSingleton().getMimeTypeFromExtension(ending)));
        if (scoped) {
            values.put(MediaStore.Images.Media.RELATIVE_PATH, Environment.DIRECTORY_PICTURES + "/Readest");
            values.put(MediaStore.Images.Media.IS_PENDING, 1);
        }
        Uri uri = getContentResolver().insert(MediaStore.Images.Media.EXTERNAL_CONTENT_URI, values);
        if (uri == null) throw new Exception("The gallery doesn't take it");
        try {
            try (InputStream in = new FileInputStream(file); OutputStream out = getContentResolver().openOutputStream(uri)) {
                copy(in, out);
            }
            if (scoped) {
                values.clear();
                values.put(MediaStore.Images.Media.IS_PENDING, 0);
                getContentResolver().update(uri, values, null, null);
            }
        } catch (Exception e) {
            // No empty picture stays.
            getContentResolver().delete(uri, null, null);
            throw e;
        }
    }

    private static void copy(InputStream in, OutputStream out) throws Exception {
        byte[] part = new byte[1 << 16];
        for (int n; (n = in.read(part)) > 0; ) out.write(part, 0, n);
    }

    /** A copy of what another app offers, under its own name, in a folder that is emptied when the app starts. */
    private String copied(Uri uri) throws Exception {
        String name = null;
        if ("content".equals(uri.getScheme())) {
            try (Cursor c = getContentResolver().query(uri, new String[] {OpenableColumns.DISPLAY_NAME}, null, null, null)) {
                if (c != null && c.moveToFirst()) name = c.getString(0);
            }
        }
        if (name == null) name = uri.getLastPathSegment();
        // The name is another app's: only a name, never a path.
        name = new File(name == null ? "book" : name).getName().replace('\n', ' ').replace('\r', ' ').trim();
        if (name.isEmpty() || name.equals(".") || name.equals("..")) name = "book";
        File folder = new File(getCacheDir(), "taken/" + System.nanoTime());
        if (!folder.mkdirs()) throw new Exception("No room for " + name);
        File to = new File(folder, name);
        try (InputStream in = getContentResolver().openInputStream(uri); OutputStream out = new FileOutputStream(to)) {
            if (in == null) throw new Exception("Could not open " + name);
            copy(in, out);
        } catch (Exception e) {
            empty(folder);
            throw e;
        }
        return to.getPath();
    }

    /** As much of the screen's light as wanted, from 0 to 1, or what the system has. */
    private void light(float level) {
        WindowManager.LayoutParams p = getWindow().getAttributes();
        p.screenBrightness = level;
        getWindow().setAttributes(p);
    }

    @SuppressWarnings("deprecation")
    private void bars(boolean status, boolean buttons, boolean dark) {
        Window window = getWindow();
        if (Build.VERSION.SDK_INT < 30) {
            window.getDecorView().setSystemUiVisibility(View.SYSTEM_UI_FLAG_LAYOUT_STABLE | View.SYSTEM_UI_FLAG_LAYOUT_HIDE_NAVIGATION | View.SYSTEM_UI_FLAG_LAYOUT_FULLSCREEN | View.SYSTEM_UI_FLAG_IMMERSIVE_STICKY
                    | (status ? 0 : View.SYSTEM_UI_FLAG_FULLSCREEN) | (buttons ? 0 : View.SYSTEM_UI_FLAG_HIDE_NAVIGATION)
                    | (dark ? 0 : View.SYSTEM_UI_FLAG_LIGHT_STATUS_BAR | (buttons && Build.VERSION.SDK_INT >= 26 ? View.SYSTEM_UI_FLAG_LIGHT_NAVIGATION_BAR : 0)));
            return;
        }
        WindowInsetsController c = window.getInsetsController();
        if (c == null) return;
        c.setSystemBarsBehavior(WindowInsetsController.BEHAVIOR_SHOW_TRANSIENT_BARS_BY_SWIPE);
        int light = WindowInsetsController.APPEARANCE_LIGHT_STATUS_BARS | WindowInsetsController.APPEARANCE_LIGHT_NAVIGATION_BARS;
        c.setSystemBarsAppearance(dark ? 0 : light, light);
        int shown = (status ? WindowInsets.Type.statusBars() : 0) | (buttons ? WindowInsets.Type.navigationBars() : 0);
        c.show(shown);
        c.hide(WindowInsets.Type.systemBars() & ~shown);
    }

    private SurfaceHolder drawn;

    @Override public void surfaceCreated(SurfaceHolder holder) {
        super.surfaceCreated(holder);
        drawn = holder;
    }

    /**
     * The screen's highest rate while things move, or whatever the system chooses. Some phones heed only
     * what the surface asks for, and others only the window's mode: they hold back apps that draw by themselves.
     */
    @SuppressWarnings("deprecation")
    private void fast(boolean on) {
        Display.Mode now = getWindowManager().getDefaultDisplay().getMode(), best = now;
        for (Display.Mode m : getWindowManager().getDefaultDisplay().getSupportedModes()) {
            if (m.getPhysicalWidth() == now.getPhysicalWidth() && m.getPhysicalHeight() == now.getPhysicalHeight() && m.getRefreshRate() > best.getRefreshRate()) best = m;
        }
        WindowManager.LayoutParams p = getWindow().getAttributes();
        p.preferredDisplayModeId = on ? best.getModeId() : 0;
        getWindow().setAttributes(p);
        if (Build.VERSION.SDK_INT >= 30 && drawn != null && drawn.getSurface().isValid()) {
            drawn.getSurface().setFrameRate(on ? best.getRefreshRate() : 0, Surface.FRAME_RATE_COMPATIBILITY_DEFAULT);
        }
    }

    /** Has the system look for its reader's finger or face; not for the screen's own PIN, as Readest has one of its own. */
    @android.annotation.TargetApi(29)
    private void recognize(String[] says) {
        new android.hardware.biometrics.BiometricPrompt.Builder(this).setTitle(says[0]).setNegativeButton(says[1], getMainExecutor(), (d, which) -> tell("recognized", "")).build()
            .authenticate(new android.os.CancellationSignal(), getMainExecutor(), new android.hardware.biometrics.BiometricPrompt.AuthenticationCallback() {
                @Override public void onAuthenticationSucceeded(android.hardware.biometrics.BiometricPrompt.AuthenticationResult result) { tell("recognized", "1"); }
                @Override public void onAuthenticationError(int code, CharSequence why) { tell("recognized", ""); }
            });
    }

    /** Asks which app gets it. */
    private void share(Intent what) {
        startActivity(Intent.createChooser(what.setAction(Intent.ACTION_SEND), null));
    }

    private static int px(String dp, float dense) {
        return Math.round(Float.parseFloat(dp) * dense);
    }

    private void keep(boolean awake) {
        if (awake) getWindow().addFlags(WindowManager.LayoutParams.FLAG_KEEP_SCREEN_ON);
        else getWindow().clearFlags(WindowManager.LayoutParams.FLAG_KEEP_SCREEN_ON);
    }

    @Override
    public void onRequestPermissionsResult(int code, String[] names, int[] results) {
        super.onRequestPermissionsResult(code, names, results);
        if (code == Anki.ASKED) Anki.answered = true;
    }

    /** Called by Rust, on a thread of its own. Answers with an empty string where there is nothing to say. */
    public static String ask(String what, String value) {
        ReadestActivity it = now;
        if (it == null) return "";
        try {
            switch (what) {
                case "check-preview": return PreviewUpdate.check(it);
                case "install-preview": return PreviewUpdate.install(it, value);
                case "presented": it.runOnUiThread(it::firstBuffer); break;
                case "restore": return it.restore;
                case "bars": it.runOnUiThread(() -> it.bars(value.charAt(0) == '1', value.charAt(1) == '1', value.charAt(2) == '1')); break;
                case "fast": it.runOnUiThread(() -> it.fast(value.equals("1"))); break;
                case "awake": it.runOnUiThread(() -> it.keep(value.equals("1"))); break;
                case "volume": takesVolumeKeys = value.equals("1"); break;
                // This one waits for the reader.
                case "save": {
                    chosen.clear();
                    String kind = MimeTypeMap.getSingleton().getMimeTypeFromExtension(value.substring(value.lastIndexOf('.') + 1));
                    it.startActivityForResult(new Intent(Intent.ACTION_CREATE_DOCUMENT).addCategory(Intent.CATEGORY_OPENABLE).setType(kind == null ? "application/octet-stream" : kind).putExtra(Intent.EXTRA_TITLE, value), SAVE);
                    return chosen.take();
                }
                case "share": it.share(new Intent().putExtra(Intent.EXTRA_TEXT, value).setType("text/plain")); break;
                case "send": {
                    String[] parts = value.split("\n", 2);
                    empty(Sent.folder(it));
                    Sent.folder(it).mkdirs();
                    File file = new File(Sent.folder(it), new File(parts[1]).getName());
                    try (InputStream in = new FileInputStream(parts[0]); OutputStream out = new FileOutputStream(file)) {
                        copy(in, out);
                    }
                    Uri uri = Sent.uri(file.getName());
                    Intent sent = new Intent().putExtra(Intent.EXTRA_STREAM, uri).setType(it.getContentResolver().getType(uri)).addFlags(Intent.FLAG_GRANT_READ_URI_PERMISSION);
                    // The system's own screen shows its name, too.
                    sent.setClipData(ClipData.newRawUri(null, uri));
                    it.share(sent);
                    break;
                }
                case "put": it.put(new File(value)); break;
                case "gallery": it.gallery(new File(value)); break;
                case "folder":
                    endings = Arrays.asList(value.split(" "));
                    it.startActivityForResult(new Intent(Intent.ACTION_OPEN_DOCUMENT_TREE), FOLDER);
                    break;
                case "says": it.runOnUiThread(() -> VoiceService.says(value)); break;
                case "plays": it.runOnUiThread(() -> VoiceService.plays(it, value)); break;
                case "ends": it.runOnUiThread(VoiceService::ends); break;
                case "light": it.runOnUiThread(() -> it.light(Float.parseFloat(value))); break;
                case "lit": {
                    float own = it.getWindow().getAttributes().screenBrightness;
                    return String.valueOf(own >= 0 ? own : Settings.System.getInt(it.getContentResolver(), Settings.System.SCREEN_BRIGHTNESS) / 255f);
                }
                case "turn":
                    it.setRequestedOrientation(value.equals("portrait") ? ActivityInfo.SCREEN_ORIENTATION_PORTRAIT : value.equals("landscape") ? ActivityInfo.SCREEN_ORIENTATION_LANDSCAPE : ActivityInfo.SCREEN_ORIENTATION_USER);
                    break;
                case "battery": return String.valueOf(((BatteryManager) it.getSystemService(BATTERY_SERVICE)).getIntProperty(BatteryManager.BATTERY_PROPERTY_CAPACITY));
                // The wallpaper's color, as Android has it since 12.
                case "accent": return android.os.Build.VERSION.SDK_INT < 31 ? "" : String.format("%06x", it.getColor(android.R.color.system_accent1_500) & 0xffffff);
                case "metered": return ((android.net.ConnectivityManager) it.getSystemService(CONNECTIVITY_SERVICE)).isActiveNetworkMetered() ? "1" : "0";
                case "still": return Settings.Global.getFloat(it.getContentResolver(), Settings.Global.ANIMATOR_DURATION_SCALE, 1f) == 0 ? "1" : "0";
                // How much more contrast the reader wants, 0 to 1, and whether nothing is to be seen through.
                case "eyes": {
                    float more = Settings.Secure.getInt(it.getContentResolver(), "high_text_contrast_enabled", 0);
                    if (android.os.Build.VERSION.SDK_INT >= 34) more = Math.max(more, it.getSystemService(android.app.UiModeManager.class).getContrast());
                    return more + " " + Settings.Global.getInt(it.getContentResolver(), "disable_window_blurs", 0);
                }
                case "senses": return ((SensorManager) it.getSystemService(SENSOR_SERVICE)).getDefaultSensor(Sensor.TYPE_LIGHT) == null ? "0" : "1";
                case "sense": it.runOnUiThread(() -> it.sense(value.equals("1"))); break;
                case "locale": return java.util.Locale.getDefault().toString();
                case "name": { String name = Settings.Global.getString(it.getContentResolver(), "device_name"); return name == null ? Build.MODEL : name; }
                // Without this the phone doesn't hear what is told to all devices of a network.
                case "multicast": {
                    if (it.hears == null) {
                        it.hears = ((android.net.wifi.WifiManager) it.getApplicationContext().getSystemService(WIFI_SERVICE)).createMulticastLock("nearby");
                        it.hears.setReferenceCounted(false);
                    }
                    if (value.equals("1")) it.hears.acquire(); else it.hears.release();
                    break;
                }
                case "voices": return Voices.all(it);
                case "say": {
                    String[] parts = value.split("\n", 2);
                    return Voices.say(it, parts[0], parts[1]);
                }
                // As the plugin that Readest has for it does.
                case "buzz": {
                    boolean light = value.equals("light");
                    ((Vibrator) it.getSystemService(VIBRATOR_SERVICE)).vibrate(VibrationEffect.createWaveform(new long[] {0, light ? 50 : 43}, new int[] {0, light ? 30 : 50}, -1));
                    break;
                }
                // Where a finger that comes in from the screen's edge isn't the system's, in dp; or nowhere.
                case "edge": it.runOnUiThread(() -> {
                    if (android.os.Build.VERSION.SDK_INT < 29) return;
                    float dense = it.getResources().getDisplayMetrics().density;
                    String[] at = value.split(" ");
                    it.getWindow().getDecorView().setSystemGestureExclusionRects(at.length < 4 ? java.util.Collections.emptyList()
                        : java.util.Collections.singletonList(new android.graphics.Rect(px(at[0], dense), px(at[1], dense), px(at[2], dense), px(at[3], dense))));
                }); break;
                // Whether the phone knows its reader's finger or face; with a title and what cancels it, it looks for one.
                case "biometric": {
                    if (android.os.Build.VERSION.SDK_INT < 29) break;
                    if (it.getSystemService(android.hardware.biometrics.BiometricManager.class).canAuthenticate() != android.hardware.biometrics.BiometricManager.BIOMETRIC_SUCCESS) break;
                    if (!value.isEmpty()) it.runOnUiThread(() -> it.recognize(value.split("\n")));
                    return "1";
                }
                case "widgets": Widgets.tell(it, value); break;
                case "anki": return Anki.tell(it, value);
                // To whichever app takes words: a dictionary, or one that translates.
                case "browser": Browser.take(it, value); break;
                case "define": Lookups.send(it, value); break;
                case "lookups": return Lookups.all(it);
                case "lookup-app": Lookups.choose(it, value); break;
                // Whether an e-ink screen can be drawn anew, and to do so.
                case "eink": {
                    if (value.isEmpty()) return Ink.can(it) ? "1" : "";
                    it.runOnUiThread(() -> Ink.refresh(it.getWindow().getDecorView()));
                    break;
                }
                // And as a web page does when a finger rests on text.
                case "held": it.runOnUiThread(() -> it.getWindow().getDecorView().performHapticFeedback(HapticFeedbackConstants.LONG_PRESS)); break;
            }
        } catch (Exception e) {
            android.util.Log.w("readest", what + ": " + e);
            return "!" + e.getMessage();
        }
        return "";
    }
}

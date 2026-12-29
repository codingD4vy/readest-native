package com.readest.native_app;

import android.content.Context;
import android.graphics.Canvas;
import android.graphics.Paint;
import android.view.View;
import android.view.WindowInsets;

/** Drawn by Android while the NativeActivity is initializing its own renderer.
 * Never reads the library or keeps a snapshot of the last screen. */
final class LaunchSkeleton extends View {
    private final boolean reading;
    private final Paint paint = new Paint(Paint.ANTI_ALIAS_FLAG);

    LaunchSkeleton(Context context, boolean reading) {
        super(context);
        this.reading = reading;
        setBackgroundColor(context.getColor(R.color.launch_page));
        paint.setColor(context.getColor(R.color.launch_placeholder));
        setImportantForAccessibility(IMPORTANT_FOR_ACCESSIBILITY_NO);
    }

    private void bar(Canvas canvas, float x, float y, float w, float h, float radius) {
        canvas.drawRoundRect(x, y, x + w, y + h, radius, radius, paint);
    }

    @Override protected void onDraw(Canvas canvas) {
        float dp = getResources().getDisplayMetrics().density;
        WindowInsets insets = getRootWindowInsets();
        int left = insets == null ? 0 : insets.getSystemWindowInsetLeft();
        int top = insets == null ? 0 : insets.getSystemWindowInsetTop();
        int right = insets == null ? 0 : insets.getSystemWindowInsetRight();
        float width = (getWidth() - left - right) / dp;
        float height = (getHeight() - top) / dp;
        if (width < 160) return;
        canvas.translate(left, top);
        canvas.scale(dp, dp);
        if (reading) {
            float line = Math.min(620, width - 56);
            float x = (width - line) / 2;
            for (int i = 0; i < 12; i++) {
                float y = 48 + i * 26 + i / 6 * 18;
                bar(canvas, x, y, i % 6 == 5 ? line * .6f : line, 10, 5);
            }
            return;
        }

        // Mirror the default shelf's search bar and two rows of book tiles.
        bar(canvas, 16, 8, width - 128, 36, 18);
        bar(canvas, width - 86, 16, 20, 20, 10);
        bar(canvas, width - 46, 16, 20, 20, 10);
        int columns = width >= 1536 ? 12 : width >= 1280 ? 8 : width >= 768 ? 6
                : width >= 640 ? 4 : width >= 360 ? 3 : 2;
        float cell = (float) Math.floor((width - 16) / columns);
        float cover = cell - 16;
        float book = cover * 41 / 28;
        for (int row = 0; row < 2; row++) {
            float y = 60 + row * (book + 60);
            if (y >= height) break;
            for (int i = 0; i < columns; i++) {
                float x = 16 + i * cell;
                bar(canvas, x, y, cover, book, 4);
                bar(canvas, x, y + book + 11, cover * .8f, 9, 4);
                bar(canvas, x, y + book + 28, cover * .45f, 7, 3);
            }
        }
    }
}

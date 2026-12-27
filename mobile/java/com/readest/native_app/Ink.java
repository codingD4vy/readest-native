package com.readest.native_app;

import android.content.Context;
import android.view.View;
import java.lang.reflect.Method;

/** Draws an e-ink screen anew, by whichever way its maker added to Android (Readest's EinkRefreshController.kt). */
final class Ink {
    /** A whole update (32) with all of the ink moved (2). */
    private static final int FULL = 34;
    private static final Class<?> INT = Integer.TYPE;

    private static Method of(Class<?> in, String name, Class<?>... takes) {
        try { return in.getMethod(name, takes); } catch (Throwable e) { return null; }
    }

    private static Method onyx() { return of(View.class, "refreshScreen", INT, INT, INT, INT, INT); }

    private static Method ntx() { return of(View.class, "postInvalidateDelayed", Long.TYPE, INT, INT, INT, INT, INT); }

    private static Object rockchipFull() {
        try {
            for (Object mode : Class.forName("android.view.View$EINK_MODE").getEnumConstants()) if (((Enum<?>) mode).name().equals("EPD_FULL")) return mode;
        } catch (Throwable e) { /* another maker's */ }
        return null;
    }

    private static Object hanvon(Context context) { return context.getSystemService("eink"); }

    static boolean can(Context context) {
        Object hanvon = hanvon(context);
        return onyx() != null || ntx() != null || rockchipFull() != null || hanvon != null && of(hanvon.getClass(), "sendOneFullFrame") != null;
    }

    private static boolean call(Method method, Object on, Object... with) {
        if (method == null) return false;
        try { method.invoke(on, with); return true; } catch (Throwable e) { return false; }
    }

    static void refresh(View view) {
        int width = view.getWidth(), height = view.getHeight();
        if (width <= 0 || height <= 0) return;
        Object full = rockchipFull(), hanvon = hanvon(view.getContext());
        if (call(onyx(), view, 0, 0, width, height, FULL) || call(ntx(), view, 0L, 0, 0, width, height, FULL)) return;
        if (full != null && call(of(View.class, "requestEpdMode", ((Enum<?>) full).getDeclaringClass(), Boolean.TYPE), view, full, true)) return;
        if (hanvon != null) call(of(hanvon.getClass(), "sendOneFullFrame"), hanvon);
    }
}

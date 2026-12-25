package com.readest.native_app;

import android.content.ContentProvider;
import android.content.ContentValues;
import android.content.Context;
import android.database.Cursor;
import android.database.MatrixCursor;
import android.net.Uri;
import android.os.ParcelFileDescriptor;
import android.provider.OpenableColumns;
import android.webkit.MimeTypeMap;
import java.io.File;
import java.io.FileNotFoundException;

/** The files that are sent to other apps: copies, which only the app they are sent to may read. */
public final class Sent extends ContentProvider {
    static File folder(Context context) {
        return new File(context.getCacheDir(), "sent");
    }

    static Uri uri(String name) {
        return new Uri.Builder().scheme("content").authority("com.readest.native_app.sent").appendPath(name).build();
    }

    /** A name and nothing else: never a way out of the folder. */
    private File file(Uri uri) throws FileNotFoundException {
        File file = new File(folder(getContext()), new File(String.valueOf(uri.getLastPathSegment())).getName());
        if (!file.isFile()) throw new FileNotFoundException(uri.toString());
        return file;
    }

    @Override public boolean onCreate() {
        return true;
    }

    @Override public ParcelFileDescriptor openFile(Uri uri, String mode) throws FileNotFoundException {
        return ParcelFileDescriptor.open(file(uri), ParcelFileDescriptor.MODE_READ_ONLY);
    }

    @Override public String getType(Uri uri) {
        String name = String.valueOf(uri.getLastPathSegment());
        String kind = MimeTypeMap.getSingleton().getMimeTypeFromExtension(name.substring(name.lastIndexOf('.') + 1).toLowerCase(java.util.Locale.ROOT));
        return kind == null ? "application/octet-stream" : kind;
    }

    @Override public Cursor query(Uri uri, String[] columns, String where, String[] of, String order) {
        try {
            File file = file(uri);
            MatrixCursor out = new MatrixCursor(new String[] {OpenableColumns.DISPLAY_NAME, OpenableColumns.SIZE});
            out.addRow(new Object[] {file.getName(), file.length()});
            return out;
        } catch (FileNotFoundException e) {
            return null;
        }
    }

    @Override public Uri insert(Uri uri, ContentValues values) {
        return null;
    }

    @Override public int update(Uri uri, ContentValues values, String where, String[] of) {
        return 0;
    }

    @Override public int delete(Uri uri, String where, String[] of) {
        return 0;
    }
}

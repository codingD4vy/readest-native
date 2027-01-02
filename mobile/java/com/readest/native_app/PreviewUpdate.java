package com.readest.native_app;

import android.app.Activity;
import android.content.Intent;
import android.content.pm.PackageInfo;
import android.content.pm.PackageManager;
import android.content.pm.Signature;
import android.os.Build;
import android.util.Base64;
import org.json.JSONArray;
import org.json.JSONObject;

import java.io.ByteArrayOutputStream;
import java.io.File;
import java.io.FileOutputStream;
import java.io.IOException;
import java.io.InputStream;
import java.io.OutputStream;
import java.net.URL;
import java.net.URLEncoder;
import java.nio.charset.StandardCharsets;
import java.security.DigestInputStream;
import java.security.MessageDigest;
import java.util.Arrays;
import java.util.zip.ZipEntry;
import java.util.zip.ZipFile;
import javax.net.ssl.HttpsURLConnection;

/** Only builds with a signed branch identity use Actions. Called off the UI thread. */
final class PreviewUpdate {
    private static final String REPO = "codingD4vy/readest-native";
    private static final long REPO_ID = 1509926770L;
    private static final long LIMIT = 256L << 20;
    private static final int FLAGS = PackageManager.GET_META_DATA | (Build.VERSION.SDK_INT >= 28
            ? PackageManager.GET_SIGNING_CERTIFICATES : PackageManager.GET_SIGNATURES);

    private static String identity(PackageInfo info) {
        return info.applicationInfo.metaData == null ? null : info.applicationInfo.metaData.getString("readest.preview");
    }

    // A successful install replaces this process, so on the next check also clear its old cache.
    private static void clean(Activity activity, long throughRun) {
        File[] files = Sent.folder(activity).listFiles();
        if (files == null) return;
        for (File file : files) {
            String name = file.getName();
            if (name.matches("readest-preview-[0-9]{1,18}[.]apk")
                    && Long.parseLong(name.substring("readest-preview-".length(), name.length() - 4)) <= throughRun) {
                file.delete();
            }
        }
    }

    static String check(Activity activity) throws Exception {
        String here = identity(activity.getPackageManager().getPackageInfo(activity.getPackageName(), PackageManager.GET_META_DATA));
        if (here == null) return "official";
        String[] build = here.split(":");
        long installedRun = Long.parseLong(build[3]);
        clean(activity, installedRun);
        String branch = new String(Base64.decode(build[1], Base64.NO_WRAP), StandardCharsets.UTF_8);
        String name = "readest-native-android-" + build[4];
        JSONArray runs = github("workflows/android.yml/runs?status=success&branch=" + URLEncoder.encode(branch, "UTF-8"))
                .getJSONArray("workflow_runs");
        for (int i = 0; i < runs.length(); ++i) {
            JSONObject run = runs.getJSONObject(i);
            long id = run.getLong("id");
            String sha = run.getString("head_sha");
            if (!branch.equals(run.getString("head_branch")) || !"success".equals(run.getString("conclusion"))
                    || !run.getString("event").matches("push|workflow_dispatch")
                    || run.getJSONObject("head_repository").getLong("id") != REPO_ID
                    || !sha.matches("[0-9a-f]{40}")) continue;
            if (id <= installedRun || sha.equals(build[2])) break;
            JSONArray artifacts = github("runs/" + id + "/artifacts?name=" + name).getJSONArray("artifacts");
            for (int j = 0; j < artifacts.length(); ++j) {
                JSONObject artifact = artifacts.getJSONObject(j);
                if (!name.equals(artifact.getString("name")) || artifact.getBoolean("expired")) continue;
                JSONObject source = artifact.getJSONObject("workflow_run");
                if (source.getLong("id") != id || source.getLong("repository_id") != REPO_ID
                        || source.getLong("head_repository_id") != REPO_ID || !sha.equals(source.getString("head_sha"))
                        || !branch.equals(source.getString("head_branch"))) continue;
                String digest = artifact.getString("digest");
                long size = artifact.getLong("size_in_bytes");
                if (!digest.matches("sha256:[0-9a-f]{64}") || size <= 0 || size > LIMIT) throw new IOException("Invalid artifact");
                return branch + " · " + sha.substring(0, 8) + " · " + ((size + 1048575) >> 20) + " MB\n"
                        + new JSONObject().put("sha", sha).put("run", id).put("digest", digest).put("size", size);
            }
        }
        return "current";
    }

    private static InputStream open(String url) throws IOException {
        HttpsURLConnection connection = (HttpsURLConnection) new URL(url).openConnection();
        connection.setRequestProperty("User-Agent", "Readest-Native");
        connection.setConnectTimeout(15000);
        connection.setReadTimeout(60000);
        if (connection.getResponseCode() != 200) {
            connection.disconnect();
            throw new IOException("Update unavailable");
        }
        return connection.getInputStream();
    }

    private static JSONObject github(String path) throws Exception {
        try (InputStream in = open("https://api.github.com/repos/" + REPO + "/actions/" + path)) {
            ByteArrayOutputStream data = new ByteArrayOutputStream();
            copy(in, data, 2L << 20);
            return new JSONObject(data.toString("UTF-8"));
        }
    }

    private static long copy(InputStream in, OutputStream out, long max) throws IOException {
        long total = 0;
        byte[] buffer = new byte[65536];
        for (int n; (n = in.read(buffer)) != -1;) {
            total += n;
            if (total > max) throw new IOException("Oversized update");
            out.write(buffer, 0, n);
        }
        return total;
    }

    // The public relay carries bytes only. Authenticate the whole ZIP against GitHub before opening it.
    static void download(InputStream data, File archive, long size, String expected) throws Exception {
        MessageDigest hash = MessageDigest.getInstance("SHA-256");
        try (InputStream in = new DigestInputStream(data, hash); OutputStream out = new FileOutputStream(archive)) {
            if (size > LIMIT || copy(in, out, size) != size) throw new IOException("Wrong artifact size");
        }
        StringBuilder digest = new StringBuilder("sha256:");
        for (byte b : hash.digest()) digest.append(String.format("%02x", b));
        if (!expected.contentEquals(digest)) throw new IOException("Wrong artifact digest");
    }

    static void extract(File archive, File apk, String arch) throws IOException {
        try (ZipFile zip = new ZipFile(archive)) {
            ZipEntry entry = zip.getEntry("readest-native-" + arch + ".apk");
            if (zip.size() != 1 || entry == null || entry.isDirectory()) throw new IOException("Unexpected archive");
            try (InputStream in = zip.getInputStream(entry); OutputStream out = new FileOutputStream(apk)) {
                copy(in, out, LIMIT);
            }
        }
        String abi = arch.equals("aarch64") ? "arm64-v8a" : "x86_64";
        try (ZipFile zip = new ZipFile(apk)) {
            if (zip.getEntry("lib/" + abi + "/libreadest_android.so") == null) throw new IOException("Wrong ABI");
        }
    }

    private static Signature[] signers(PackageInfo info) {
        return Build.VERSION.SDK_INT >= 28 ? info.signingInfo.getApkContentsSigners() : info.signatures;
    }

    static String install(Activity activity, String data) throws Exception {
        PackageManager manager = activity.getPackageManager();
        PackageInfo current = manager.getPackageInfo(activity.getPackageName(), FLAGS);
        String[] build = identity(current).split(":");
        JSONObject candidate = new JSONObject(data);
        long run = candidate.getLong("run");
        String arch = build[4];
        String expected = "preview:" + build[1] + ":" + candidate.getString("sha") + ":" + run + ":" + arch;
        String url = "https://nightly.link/" + REPO + "/actions/runs/" + run + "/readest-native-android-" + arch + ".zip";
        File archive = File.createTempFile("update", ".zip", activity.getCacheDir());
        File apk = new File(Sent.folder(activity), "readest-preview-" + run + ".apk");
        boolean handedOff = false;
        try {
            download(open(url), archive, candidate.getLong("size"), candidate.getString("digest"));
            clean(activity, Long.MAX_VALUE);
            Sent.folder(activity).mkdirs();
            extract(archive, apk, arch);
            PackageInfo next = manager.getPackageArchiveInfo(apk.getPath(), FLAGS);
            if (next == null || !current.packageName.equals(next.packageName) || !expected.equals(identity(next))
                    || next.applicationInfo.minSdkVersion > Build.VERSION.SDK_INT
                    || signers(current).length == 0 || !Arrays.equals(signers(current), signers(next))) {
                throw new IOException("Incompatible preview");
            }
            if (Build.VERSION.SDK_INT >= 28 ? next.getLongVersionCode() <= current.getLongVersionCode()
                    : next.versionCode <= current.versionCode) return "older";
            // The system installer prompts for source permission on first use and confirms each install.
            activity.startActivity(new Intent(Intent.ACTION_INSTALL_PACKAGE, Sent.uri(apk.getName()))
                    .addFlags(Intent.FLAG_GRANT_READ_URI_PERMISSION));
            handedOff = true;
            return "installer";
        } finally {
            archive.delete();
            if (!handedOff) apk.delete();
        }
    }
}

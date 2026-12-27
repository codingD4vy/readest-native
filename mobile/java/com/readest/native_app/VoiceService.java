package com.readest.native_app;

import android.app.Notification;
import android.app.NotificationChannel;
import android.app.NotificationManager;
import android.app.PendingIntent;
import android.app.Service;
import android.content.BroadcastReceiver;
import android.content.Context;
import android.content.Intent;
import android.content.IntentFilter;
import android.graphics.Bitmap;
import android.graphics.BitmapFactory;
import android.graphics.drawable.Icon;
import android.media.AudioAttributes;
import android.media.AudioFocusRequest;
import android.media.AudioManager;
import android.media.MediaMetadata;
import android.media.session.MediaSession;
import android.media.session.PlaybackState;
import android.os.IBinder;
import android.view.KeyEvent;

/**
 * Has Read Aloud go on while another app is in front, with the system's media controls for it: as
 * Readest's MediaPlaybackService.kt, without what is there for cars. The sound itself is Rust's.
 */
public class VoiceService extends Service {
    private static final String CHANNEL = "voice";
    private static VoiceService now;
    /** What is read, and by whom, its book, and the file of its cover. */
    private static String[] says = {"", "", "", ""};
    private static Bitmap cover;
    private static long length, at;
    private static boolean wanted, plays;

    private MediaSession session;
    private AudioManager audio;
    private AudioFocusRequest focus;
    /** Another app wanted to be heard for a moment, and this one goes on after. */
    private boolean resumes;

    /** Whether the book with this cover is read aloud, if only for a moment not. */
    static boolean reads(String cover) { return wanted && !cover.isEmpty() && cover.equals(says[3]); }

    static boolean plays() { return plays; }

    /** What does that, from outside of the app. */
    static PendingIntent press(Context context, String key) {
        return PendingIntent.getService(context, 0, new Intent(context, VoiceService.class).setAction(key), PendingIntent.FLAG_IMMUTABLE);
    }

    // All of these are called on the activity's own thread.

    static void says(String value) {
        String[] v = value.split("\n", -1);
        if (!v[3].equals(says[3])) cover = v[3].isEmpty() ? null : BitmapFactory.decodeFile(v[3]);
        says = v;
        length = Long.parseLong(v[4]);
        if (now != null) now.show();
    }

    static void plays(Context context, String value) {
        boolean played = plays;
        plays = value.charAt(0) == '1';
        at = Long.parseLong(value.substring(2));
        wanted = true;
        if (now == null) {
            context.startForegroundService(new Intent(context, VoiceService.class));
        } else {
            // Another app may have had the reader's ear since.
            if (plays && !played) now.audio.requestAudioFocus(now.focus);
            now.show();
        }
        if (plays != played) Widgets.draw(context);
    }

    static void ends() {
        wanted = plays = false;
        // One that is still to come sees that by itself.
        if (now != null) {
            Widgets.draw(now);
            now.stopSelf();
        }
    }

    @Override public void onCreate() {
        now = this;
        audio = (AudioManager) getSystemService(AUDIO_SERVICE);
        getSystemService(NotificationManager.class).createNotificationChannel(new NotificationChannel(CHANNEL, "Media Controls", NotificationManager.IMPORTANCE_LOW));
        session = new MediaSession(this, "Readest");
        session.setCallback(new MediaSession.Callback() {
            @Override public boolean onMediaButtonEvent(Intent intent) {
                KeyEvent key = intent.getParcelableExtra(Intent.EXTRA_KEY_EVENT);
                // Some headsets have a key that only says "pause".
                if (key != null && key.getKeyCode() == KeyEvent.KEYCODE_MEDIA_PAUSE && !plays && !resumes) {
                    if (key.getAction() == KeyEvent.ACTION_DOWN && key.getRepeatCount() == 0) key("play");
                    return true;
                }
                return super.onMediaButtonEvent(intent);
            }
            @Override public void onPlay() { key("play"); }
            @Override public void onPause() { key("pause"); }
            @Override public void onStop() { key("pause"); }
            @Override public void onSkipToNext() { key("next"); }
            @Override public void onSkipToPrevious() { key("previous"); }
            @Override public void onSeekTo(long to) { key("to " + to); }
        });
        session.setSessionActivity(PendingIntent.getActivity(this, 0, getPackageManager().getLaunchIntentForPackage(getPackageName()), PendingIntent.FLAG_UPDATE_CURRENT | PendingIntent.FLAG_IMMUTABLE));
        session.setActive(true);
        registerReceiver(unplugged, new IntentFilter(AudioManager.ACTION_AUDIO_BECOMING_NOISY));
        // Others are quiet meanwhile, and this one is for them: speech under speech can't be understood.
        focus = new AudioFocusRequest.Builder(AudioManager.AUDIOFOCUS_GAIN)
                .setAudioAttributes(new AudioAttributes.Builder().setUsage(AudioAttributes.USAGE_MEDIA).setContentType(AudioAttributes.CONTENT_TYPE_SPEECH).build())
                .setWillPauseWhenDucked(true)
                .setOnAudioFocusChangeListener(change -> {
                    if (change == AudioManager.AUDIOFOCUS_GAIN) {
                        if (resumes) key("play");
                        return;
                    }
                    boolean back = plays && change != AudioManager.AUDIOFOCUS_LOSS;
                    if (plays) key("pause");
                    resumes = back;
                }).build();
        audio.requestAudioFocus(focus);
        show();
    }

    @Override public int onStartCommand(Intent intent, int flags, int id) {
        String key = intent == null ? null : intent.getAction();
        if (key != null) key(key);
        if (!wanted) stopSelf();
        return START_NOT_STICKY;
    }

    @Override public void onDestroy() {
        now = null;
        unregisterReceiver(unplugged);
        audio.abandonAudioFocusRequest(focus);
        session.release();
        stopForeground(STOP_FOREGROUND_REMOVE);
    }

    @Override public IBinder onBind(Intent intent) {
        return null;
    }

    private final BroadcastReceiver unplugged = new BroadcastReceiver() {
        @Override public void onReceive(Context context, Intent intent) {
            key("pause");
        }
    };

    /** A key of the system's or a headset's. What was a wish of the reader's isn't undone by other apps' sounds. */
    private void key(String key) {
        resumes = false;
        ReadestActivity.tell("media", key);
    }

    private void show() {
        session.setMetadata(new MediaMetadata.Builder()
                .putString(MediaMetadata.METADATA_KEY_TITLE, says[0]).putString(MediaMetadata.METADATA_KEY_ARTIST, says[1]).putString(MediaMetadata.METADATA_KEY_ALBUM, says[2])
                .putBitmap(MediaMetadata.METADATA_KEY_ALBUM_ART, cover).putLong(MediaMetadata.METADATA_KEY_DURATION, length).build());
        session.setPlaybackState(new PlaybackState.Builder()
                .setActions(PlaybackState.ACTION_PLAY | PlaybackState.ACTION_PAUSE | PlaybackState.ACTION_PLAY_PAUSE | PlaybackState.ACTION_STOP | PlaybackState.ACTION_SKIP_TO_NEXT | PlaybackState.ACTION_SKIP_TO_PREVIOUS | PlaybackState.ACTION_SEEK_TO)
                .setState(plays ? PlaybackState.STATE_PLAYING : PlaybackState.STATE_PAUSED, at, 1f).build());
        Notification shown = new Notification.Builder(this, CHANNEL)
                .setContentTitle(says[0]).setContentText(says[1]).setLargeIcon(cover).setSmallIcon(R.drawable.notification_icon)
                .setContentIntent(session.getController().getSessionActivity()).setVisibility(Notification.VISIBILITY_PUBLIC)
                .addAction(button(android.R.drawable.ic_media_previous, "Previous", "previous"))
                .addAction(plays ? button(android.R.drawable.ic_media_pause, "Pause", "pause") : button(android.R.drawable.ic_media_play, "Play", "play"))
                .addAction(button(android.R.drawable.ic_media_next, "Next", "next"))
                .setStyle(new Notification.MediaStyle().setMediaSession(session.getSessionToken()).setShowActionsInCompactView(0, 1, 2)).build();
        // The kind of service it is stands in the manifest.
        startForeground(1002, shown);
    }

    private Notification.Action button(int icon, String label, String key) {
        return new Notification.Action.Builder(Icon.createWithResource("android", icon), label, press(this, key)).build();
    }
}

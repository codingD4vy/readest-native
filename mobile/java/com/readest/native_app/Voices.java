package com.readest.native_app;

import android.content.Context;
import android.os.Handler;
import android.os.Looper;
import android.provider.Settings;
import android.speech.tts.TextToSpeech;
import android.speech.tts.UtteranceProgressListener;
import android.speech.tts.Voice;
import java.io.File;
import java.util.HashMap;
import java.util.Locale;
import java.util.Map;
import java.util.Set;
import java.util.UUID;
import java.util.concurrent.ArrayBlockingQueue;
import java.util.concurrent.BlockingQueue;
import java.util.concurrent.ConcurrentHashMap;
import java.util.concurrent.TimeUnit;

/**
 * The phone's own voices, listed as Readest's NativeTTSPlugin.kt has them. They speak into files, which
 * the player plays as it does the online ones': with its pauses, its speed, and the next sentence ready.
 */
final class Voices {
    /** As long as in Readest: then the engine, which another app runs, may rest. */
    private static final long IDLE = 30 * 60_000;
    private static final Handler clock = new Handler(Looper.getMainLooper());
    // It may have to wait for who opens the engine, which the main thread must not.
    private static final Runnable rests = () -> new Thread(Voices::close).start();
    /** Who waits for what is spoken, by its id: for what went wrong, or an empty string. */
    private static final Map<String, BlockingQueue<String>> waits = new ConcurrentHashMap<>();
    private static final Map<String, Voice> voices = new HashMap<>();
    private static TextToSpeech tts;

    private static synchronized TextToSpeech open(Context context) throws Exception {
        clock.removeCallbacks(rests);
        clock.postDelayed(rests, IDLE);
        if (tts != null) return tts;
        BlockingQueue<Integer> ready = new ArrayBlockingQueue<>(1);
        TextToSpeech made = new TextToSpeech(context.getApplicationContext(), ready::offer, Settings.Secure.getString(context.getContentResolver(), Settings.Secure.TTS_DEFAULT_SYNTH));
        Integer status = ready.poll(8, TimeUnit.SECONDS);
        if (status == null || status != TextToSpeech.SUCCESS) {
            made.shutdown();
            throw new Exception("The phone's voices don't answer");
        }
        made.setOnUtteranceProgressListener(new UtteranceProgressListener() {
            @Override public void onStart(String id) {}
            @Override public void onDone(String id) { done(id, ""); }
            @Override public void onError(String id) { done(id, "This voice can't be played"); }
            @Override public void onError(String id, int why) {
                boolean net = why == TextToSpeech.ERROR_NETWORK || why == TextToSpeech.ERROR_NETWORK_TIMEOUT;
                done(id, net ? "This voice needs the internet" : why == TextToSpeech.ERROR_NOT_INSTALLED_YET ? "This voice isn't on the phone yet" : "This voice can't be played (" + why + ")");
            }
            @Override public void onStop(String id, boolean interrupted) { done(id, "This voice can't be played"); }
        });
        // The player makes them faster or slower, whatever the system's own speed is.
        made.setSpeechRate(1);
        Set<Voice> all = made.getVoices();
        voices.clear();
        if (all != null) for (Voice v : all) voices.put(id(v), v);
        return tts = made;
    }

    private static synchronized void close() {
        if (tts != null) tts.shutdown();
        tts = null;
    }

    private static void done(String id, String trouble) {
        BlockingQueue<String> who = waits.get(id);
        if (who != null) who.offer(trouble);
    }

    /** Some engines have one voice for each language, and call it as they call that. */
    private static String id(Voice v) {
        String lang = v.getLocale().toLanguageTag();
        return lang.contains(v.getName()) ? lang : v.getName();
    }

    /** A line for each: its id, its language, and what that is called. */
    static synchronized String all(Context context) throws Exception {
        boolean rested = tts == null;
        open(context);
        StringBuilder all = new StringBuilder();
        for (Voice v : voices.values()) {
            all.append(id(v)).append('\t').append(v.getLocale().toLanguageTag()).append('\t').append(v.getLocale().getDisplayName(Locale.ENGLISH)).append('\n');
        }
        // Nobody may want to hear them.
        if (rested) close();
        return all.toString();
    }

    /** The file with what a voice says. */
    static String say(Context context, String voice, String text) throws Exception {
        String id = UUID.randomUUID().toString();
        File file = new File(context.getCacheDir(), id + ".wav");
        BlockingQueue<String> answer = new ArrayBlockingQueue<>(1);
        waits.put(id, answer);
        try {
            synchronized (Voices.class) {
                TextToSpeech tts = open(context);
                Voice v = voices.get(voice);
                if (v == null) throw new Exception("This voice isn't on the phone any more");
                if (tts.setVoice(v) != TextToSpeech.SUCCESS || tts.synthesizeToFile(text, null, file, id) != TextToSpeech.SUCCESS) {
                    // The engine may have ended: the next try gets a new one.
                    close();
                    throw new Exception("This voice can't be played");
                }
            }
            String trouble = answer.poll(60, TimeUnit.SECONDS);
            if (trouble == null || !trouble.isEmpty()) throw new Exception(trouble == null ? "The phone's voices don't answer" : trouble);
            return file.getPath();
        } catch (Exception e) {
            file.delete();
            throw e;
        } finally {
            waits.remove(id);
        }
    }
}

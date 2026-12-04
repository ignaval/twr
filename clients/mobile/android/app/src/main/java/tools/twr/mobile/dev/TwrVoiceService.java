package tools.twr.mobile.dev;

import android.app.Notification;
import android.app.NotificationChannel;
import android.app.NotificationManager;
import android.app.PendingIntent;
import android.app.Service;
import android.content.Context;
import android.content.Intent;
import android.content.pm.ServiceInfo;
import android.os.Build;
import android.os.IBinder;
import androidx.core.app.NotificationCompat;
import androidx.core.app.ServiceCompat;

/**
 * Voice in the background on Android (docs/mobile.md): a foreground service, of type
 * microphone while a hands-free session listens and media playback otherwise, that keeps twr
 * running while the screen is locked or another app is open. Its ongoing notification says
 * only what voice does and how many requests wait ("twr is listening · 2 waiting"), with a
 * Stop action that ends voice at once (TwrVoicePlugin {@code stopFromNotification}).
 *
 * <p>The plugin starts it with {@code startService} while twr is on screen (a foreground
 * service of type microphone may only start then), and stops it when voice ends.
 */
public class TwrVoiceService extends Service {
    static final String CHANNEL = "twr-voice";
    static final int NOTIFICATION = 7301;
    static final String ACTION_SHOW = "tools.twr.mobile.voice.SHOW", ACTION_STOP = "tools.twr.mobile.voice.STOP";
    static final String EXTRA_TEXT = "text", EXTRA_MICROPHONE = "microphone";

    /** The service is in the foreground now. */
    static volatile boolean running;
    /** Of type microphone. */
    static volatile boolean microphone;
    /** The plugin's: the notification's Stop was tapped. */
    static volatile Runnable onStop;

    /** Starts the service, or changes its type, with {@code text}: while twr is on screen only. */
    static boolean start(Context context, String text, boolean microphone) {
        Intent intent = new Intent(context, TwrVoiceService.class)
                .setAction(ACTION_SHOW)
                .putExtra(EXTRA_TEXT, text)
                .putExtra(EXTRA_MICROPHONE, microphone);
        try {
            return context.startService(intent) != null;
        } catch (RuntimeException e) {
            return false;
        }
    }

    /** New words in the running service's notification. */
    static void update(Context context, String text) {
        if (!running) return;
        NotificationManager manager = context.getSystemService(NotificationManager.class);
        if (manager != null) manager.notify(NOTIFICATION, notification(context, text));
    }

    static void stop(Context context) {
        context.stopService(new Intent(context, TwrVoiceService.class));
    }

    @Override
    public IBinder onBind(Intent intent) {
        return null;
    }

    @Override
    public int onStartCommand(Intent intent, int flags, int startId) {
        if (intent != null && ACTION_STOP.equals(intent.getAction())) {
            Runnable stop = onStop;
            if (stop != null) stop.run();
            end();
            return START_NOT_STICKY;
        }
        String text = intent == null ? null : intent.getStringExtra(EXTRA_TEXT);
        boolean mic = intent != null && intent.getBooleanExtra(EXTRA_MICROPHONE, false);
        int type = 0;
        if (Build.VERSION.SDK_INT >= 29) {
            type = ServiceInfo.FOREGROUND_SERVICE_TYPE_MEDIA_PLAYBACK;
            if (mic && Build.VERSION.SDK_INT >= 30) type |= ServiceInfo.FOREGROUND_SERVICE_TYPE_MICROPHONE;
        }
        try {
            ServiceCompat.startForeground(this, NOTIFICATION, notification(this, text == null ? VoiceStatusText.notification(null, 0) : text), type);
            running = true;
            microphone = mic;
        } catch (RuntimeException e) {
            // Not allowed now (from the background, or the microphone not granted): no service,
            // and voice stops with the app as before.
            end();
        }
        // Killed with the app, it isn't restarted: voice never comes back by itself.
        return START_NOT_STICKY;
    }

    private void end() {
        running = false;
        microphone = false;
        ServiceCompat.stopForeground(this, ServiceCompat.STOP_FOREGROUND_REMOVE);
        stopSelf();
    }

    @Override
    public void onDestroy() {
        running = false;
        microphone = false;
        super.onDestroy();
    }

    private static Notification notification(Context context, String text) {
        NotificationManager manager = context.getSystemService(NotificationManager.class);
        if (Build.VERSION.SDK_INT >= 26 && manager != null && manager.getNotificationChannel(CHANNEL) == null) {
            NotificationChannel channel = new NotificationChannel(CHANNEL, "Voice in the background", NotificationManager.IMPORTANCE_LOW);
            channel.setDescription("Shown while twr listens or reads aloud with the app in the background");
            channel.setShowBadge(false);
            manager.createNotificationChannel(channel);
        }
        int immutable = Build.VERSION.SDK_INT >= 23 ? PendingIntent.FLAG_IMMUTABLE : 0;
        Intent open = context.getPackageManager().getLaunchIntentForPackage(context.getPackageName());
        PendingIntent content = open == null ? null
                : PendingIntent.getActivity(context, 0, open.addFlags(Intent.FLAG_ACTIVITY_SINGLE_TOP), immutable | PendingIntent.FLAG_UPDATE_CURRENT);
        PendingIntent stop = PendingIntent.getService(context, 1,
                new Intent(context, TwrVoiceService.class).setAction(ACTION_STOP), immutable | PendingIntent.FLAG_UPDATE_CURRENT);
        NotificationCompat.Builder builder = new NotificationCompat.Builder(context, CHANNEL)
                .setSmallIcon(R.drawable.ic_stat_voice)
                .setContentTitle(text)
                .setOngoing(true)
                .setOnlyAlertOnce(true)
                .setSilent(true)
                .setShowWhen(false)
                .setCategory(NotificationCompat.CATEGORY_SERVICE)
                // Counts and a state only: nothing to hide on the lock screen.
                .setVisibility(NotificationCompat.VISIBILITY_PUBLIC)
                .setForegroundServiceBehavior(NotificationCompat.FOREGROUND_SERVICE_IMMEDIATE)
                .addAction(0, "Stop", stop);
        if (content != null) builder.setContentIntent(content);
        return builder.build();
    }
}

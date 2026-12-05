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
 * service of type microphone may only start then), and stops it when voice ends. Whether it is
 * wanted is set at once ({@link #wanted}), so a stop that comes before the service has started
 * still stops it. Swiping twr away from Recents ends voice ({@link Listener#removed}).
 */
public class TwrVoiceService extends Service {
    static final String CHANNEL = "twr-voice";
    static final int NOTIFICATION = 7301;
    static final String ACTION_SHOW = "tools.twr.mobile.voice.SHOW", ACTION_STOP = "tools.twr.mobile.voice.STOP";
    static final String EXTRA_TEXT = "text", EXTRA_MICROPHONE = "microphone";

    /** The plugin's: what happens to the service that voice must follow. Called on the main thread. */
    interface Listener {
        /** The notification's Stop was tapped. */
        void stopTapped();
        /** The service ended without being asked (Android refused or ended it). */
        void lost();
        /** twr was swiped away from Recents. */
        void removed();
    }

    /** The plugin asked for the service and has not asked it to stop since. */
    static volatile boolean wanted;
    /** The service is in the foreground now. */
    static volatile boolean running;
    /**
     * Running for a session that listens: of type microphone on Android 11 and later, where
     * that type is what lets it record; any foreground service records before.
     */
    static volatile boolean microphone;
    static volatile Listener listener;
    /** The running service, for changing its type or words without a new start. */
    private static TwrVoiceService instance;

    /** Starts the service, or changes its type, with {@code text}: while twr is on screen only. */
    static boolean start(Context context, String text, boolean microphone) {
        wanted = true;
        Intent intent = new Intent(context, TwrVoiceService.class)
                .setAction(ACTION_SHOW)
                .putExtra(EXTRA_TEXT, text)
                .putExtra(EXTRA_MICROPHONE, microphone);
        try {
            return context.startService(intent) != null;
        } catch (RuntimeException e) {
            wanted = false;
            return false;
        }
    }

    /**
     * New words in the running service's notification; a service of type microphone whose
     * microphone is no longer used ({@code microphone} false) becomes media playback only.
     * Main thread.
     */
    static void update(Context context, String text, boolean microphone) {
        TwrVoiceService service = instance;
        if (!running || service == null) return;
        if (TwrVoiceService.microphone && !microphone) {
            service.foreground(text, false);
            return;
        }
        NotificationManager manager = context.getSystemService(NotificationManager.class);
        if (manager != null) manager.notify(NOTIFICATION, notification(context, text));
    }

    /** Stops the service, whether or not it has started yet. */
    static void stop(Context context) {
        wanted = false;
        context.stopService(new Intent(context, TwrVoiceService.class));
    }

    @Override
    public void onCreate() {
        super.onCreate();
        instance = this;
    }

    @Override
    public IBinder onBind(Intent intent) {
        return null;
    }

    @Override
    public int onStartCommand(Intent intent, int flags, int startId) {
        if (intent != null && ACTION_STOP.equals(intent.getAction())) {
            Listener l = listener;
            wanted = false;
            if (l != null) l.stopTapped();
            end(false);
            return START_NOT_STICKY;
        }
        // Stopped before it started: it never goes to the foreground.
        if (!wanted) {
            end(false);
            return START_NOT_STICKY;
        }
        String text = intent == null ? null : intent.getStringExtra(EXTRA_TEXT);
        boolean mic = intent != null && intent.getBooleanExtra(EXTRA_MICROPHONE, false);
        foreground(text, mic);
        // Killed with the app, it isn't restarted: voice never comes back by itself.
        return START_NOT_STICKY;
    }

    /** Into the foreground (again) of type microphone or media playback, never both. */
    private void foreground(String text, boolean mic) {
        int type = 0;
        if (Build.VERSION.SDK_INT >= 29) {
            type = "microphone".equals(VoiceBackgroundPolicy.serviceType(mic, Build.VERSION.SDK_INT))
                    ? ServiceInfo.FOREGROUND_SERVICE_TYPE_MICROPHONE
                    : ServiceInfo.FOREGROUND_SERVICE_TYPE_MEDIA_PLAYBACK;
        }
        try {
            ServiceCompat.startForeground(this, NOTIFICATION, notification(this, text == null ? VoiceStatusText.notification(null, 0) : text), type);
            running = true;
            // Before Android 11 a foreground service of any type may record (there is no
            // microphone type to ask for): the microphone is on whenever a session listens.
            microphone = mic;
        } catch (RuntimeException e) {
            // Not allowed now (from the background, or the microphone not granted): no service,
            // and voice stops with the app as before.
            end(true);
        }
    }

    @Override
    public void onTaskRemoved(Intent rootIntent) {
        // Swiped away from Recents: nothing of twr's is on screen to own voice any more.
        Listener l = listener;
        wanted = false;
        if (l != null) l.removed();
        end(false);
        super.onTaskRemoved(rootIntent);
    }

    /** Leaves the foreground and stops; {@code lost} when nobody asked for it. */
    private void end(boolean lost) {
        boolean wasWanted = wanted;
        wanted = false;
        running = false;
        microphone = false;
        ServiceCompat.stopForeground(this, ServiceCompat.STOP_FOREGROUND_REMOVE);
        stopSelf();
        Listener l = listener;
        if (lost && wasWanted && l != null) l.lost();
    }

    @Override
    public void onDestroy() {
        // Ended by Android while still wanted (not by stop): voice must not go on without it.
        boolean lost = wanted && running;
        running = false;
        microphone = false;
        if (instance == this) instance = null;
        Listener l = listener;
        if (lost) {
            wanted = false;
            if (l != null) l.lost();
        }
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

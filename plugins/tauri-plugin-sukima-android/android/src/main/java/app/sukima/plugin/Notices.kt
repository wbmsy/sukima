package app.sukima.plugin

import android.app.AlarmManager
import android.app.Notification
import android.app.NotificationChannel
import android.app.NotificationManager
import android.app.PendingIntent
import android.content.BroadcastReceiver
import android.content.Context
import android.content.Intent
import android.net.Uri
import org.json.JSONArray
import org.json.JSONObject

/**
 * Notifications at times the app chose (gaps beginning, task times). The
 * app hands the whole list each time; the alarms set before are replaced.
 * Nothing is decided here.
 */
object Notices {
    private const val PREFS = "sukima_notices"
    private const val IDS = "ids"
    private const val CHANNEL = "sukima_notices"
    private const val ACTION = "app.sukima.NOTICE"
    /** Alarms may come up to this late (inexact: no special permission). */
    private const val WINDOW_MS = 60_000L
    /** Past alarms are remembered this long (Android may delay them more). */
    private const val STALE_MS = 15 * 60_000L

    fun schedule(context: Context, list: JSONArray) {
        val alarms = context.getSystemService(AlarmManager::class.java)
        val prefs = context.getSharedPreferences(PREFS, Context.MODE_PRIVATE)
        val now = System.currentTimeMillis()
        val wanted = (0 until list.length()).map { list.getJSONObject(it) }.filter { it.getLong("at_ms") > now }
        val keep = wanted.map { it.getInt("id") }.toSet()
        // Entries are "id:at_ms". An alarm whose time has passed is left to go
        // off (it may come a little late); one no longer wanted is cancelled.
        val kept = mutableSetOf<String>()
        for (entry in prefs.getStringSet(IDS, emptySet()).orEmpty()) {
            val parts = entry.split(":")
            val id = parts.getOrNull(0)?.toIntOrNull() ?: continue
            val at = parts.getOrNull(1)?.toLongOrNull() ?: continue
            if (at <= now) {
                if (at > now - STALE_MS) kept.add(entry)
            } else if (id !in keep) {
                alarms.cancel(pending(context, id, null))
            }
        }
        for (o in wanted) {
            val id = o.getInt("id")
            val at = o.getLong("at_ms")
            alarms.setWindow(AlarmManager.RTC_WAKEUP, at, WINDOW_MS, pending(context, id, o))
            kept.add("$id:$at")
        }
        prefs.edit().putStringSet(IDS, kept).apply()
    }

    /** Same request code and action: the same PendingIntent (to cancel it). */
    private fun pending(context: Context, id: Int, notice: JSONObject?): PendingIntent {
        val intent = Intent(context, NoticeReceiver::class.java).setAction(ACTION)
        if (notice != null) {
            intent.putExtra("id", id)
            intent.putExtra("title", notice.optString("title"))
            intent.putExtra("body", notice.optString("body"))
            intent.putExtra("link", notice.optString("link"))
        }
        return PendingIntent.getBroadcast(
            context,
            id,
            intent,
            PendingIntent.FLAG_UPDATE_CURRENT or PendingIntent.FLAG_IMMUTABLE,
        )
    }

    fun show(context: Context, intent: Intent) {
        val manager = context.getSystemService(NotificationManager::class.java)
        if (manager.getNotificationChannel(CHANNEL) == null) {
            manager.createNotificationChannel(
                NotificationChannel(
                    CHANNEL,
                    context.getString(R.string.sukima_notice_channel),
                    NotificationManager.IMPORTANCE_DEFAULT,
                ),
            )
        }
        val id = intent.getIntExtra("id", 0)
        val body = intent.getStringExtra("body").orEmpty()
        val open = Intent(Intent.ACTION_VIEW, Uri.parse(intent.getStringExtra("link") ?: "sukima://day"))
            .setPackage(context.packageName)
            .addFlags(Intent.FLAG_ACTIVITY_NEW_TASK or Intent.FLAG_ACTIVITY_SINGLE_TOP)
        val notification = Notification.Builder(context, CHANNEL)
            .setSmallIcon(R.drawable.sukima_notice)
            .setContentTitle(intent.getStringExtra("title").orEmpty())
            .setContentText(body)
            .setStyle(Notification.BigTextStyle().bigText(body))
            .setAutoCancel(true)
            .setContentIntent(
                PendingIntent.getActivity(context, id, open, PendingIntent.FLAG_UPDATE_CURRENT or PendingIntent.FLAG_IMMUTABLE),
            )
            .build()
        try {
            manager.notify(CHANNEL, id, notification)
        } catch (e: SecurityException) {
            // Notifications were turned off: nothing to show.
        }
    }
}

/** Shows a notification when its alarm goes off (also with the app closed). */
class NoticeReceiver : BroadcastReceiver() {
    override fun onReceive(context: Context, intent: Intent) {
        Notices.show(context, intent)
    }
}

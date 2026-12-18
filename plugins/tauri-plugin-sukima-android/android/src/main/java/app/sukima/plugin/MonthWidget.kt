package app.sukima.plugin

import android.content.Context
import android.content.Intent
import android.net.Uri
import androidx.compose.runtime.Composable
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.sp
import androidx.datastore.preferences.core.Preferences
import androidx.datastore.preferences.core.intPreferencesKey
import androidx.glance.GlanceId
import androidx.glance.GlanceModifier
import androidx.glance.GlanceTheme
import androidx.glance.LocalSize
import androidx.glance.action.ActionParameters
import androidx.glance.action.actionParametersOf
import androidx.glance.action.clickable
import androidx.glance.appwidget.GlanceAppWidget
import androidx.glance.appwidget.GlanceAppWidgetReceiver
import androidx.glance.appwidget.SizeMode
import androidx.glance.appwidget.action.ActionCallback
import androidx.glance.appwidget.action.actionRunCallback
import androidx.glance.appwidget.action.actionStartActivity
import androidx.glance.appwidget.appWidgetBackground
import androidx.glance.appwidget.cornerRadius
import androidx.glance.appwidget.provideContent
import androidx.glance.appwidget.state.updateAppWidgetState
import androidx.glance.appwidget.updateAll
import androidx.glance.background
import androidx.glance.color.ColorProvider as DayNight
import androidx.glance.currentState
import androidx.glance.layout.Alignment
import androidx.glance.layout.Box
import androidx.glance.layout.Column
import androidx.glance.layout.Row
import androidx.glance.layout.Spacer
import androidx.glance.layout.height
import androidx.glance.layout.fillMaxHeight
import androidx.glance.layout.fillMaxSize
import androidx.glance.layout.fillMaxWidth
import androidx.glance.layout.padding
import androidx.glance.layout.size
import androidx.glance.state.GlanceStateDefinition
import androidx.glance.state.PreferencesGlanceStateDefinition
import androidx.glance.text.FontWeight
import androidx.glance.text.Text
import androidx.glance.text.TextAlign
import androidx.glance.text.TextStyle
import androidx.glance.unit.ColorProvider
import java.io.File
import java.time.LocalDate
import java.time.YearMonth
import kotlinx.coroutines.CoroutineScope
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.launch
import org.json.JSONObject

/** An event in a day's cell: its title and color (`#rrggbb`). */
/** [bg]/[fg] (and the night ones): soft background, deep text, from Rust; empty when the color could not be read. */
data class WidgetEvent(
    val title: String,
    val color: String,
    val bg: String = "",
    val fg: String = "",
    val bgNight: String = "",
    val fgNight: String = "",
)

/** One day as the app wrote it (see the app's `widget.rs`). */
data class WidgetDay(
    val date: String,
    val day: Int,
    val inMonth: Boolean,
    val weekday: Int,
    val events: Int,
    /** The first events (all-day first). */
    val items: List<WidgetEvent>,
    /** Events not in [items]. */
    val more: Int,
)

data class WidgetMonth(val month: YearMonth, val title: String, val weeks: List<List<WidgetDay>>)

/**
 * The month on the home screen. It draws what the app last wrote, pages
 * between those months, and opens `sukima://day/YYYY-MM-DD` on a tap.
 * Today comes from the phone's own date, so it moves at midnight.
 */
class MonthWidget : GlanceAppWidget() {
    override val stateDefinition: GlanceStateDefinition<*> = PreferencesGlanceStateDefinition

    // The real size, to fit as many event chips per day as there is room for.
    override val sizeMode: SizeMode = SizeMode.Exact

    override suspend fun provideGlance(context: Context, id: GlanceId) {
        val months = load(context)
        provideContent {
            val offset = currentState(OFFSET) ?: 0
            GlanceTheme { Content(context, months, offset) }
        }
    }

    companion object {
        /** Months away from the current one, per widget. */
        val OFFSET: Preferences.Key<Int> = intPreferencesKey("offset")
        /** The data of both widgets (the month and the tasks). */
        const val FILE = "widget.json"

        /** Replaces the data and redraws both widgets (the data is small; written atomically). */
        fun save(context: Context, json: String) {
            val tmp = File(context.filesDir, "$FILE.tmp")
            tmp.writeText(json)
            if (!tmp.renameTo(File(context.filesDir, FILE))) {
                throw IllegalStateException("could not replace $FILE")
            }
            val app = context.applicationContext
            CoroutineScope(Dispatchers.Default).launch {
                MonthWidget().updateAll(app)
                TaskWidget.refreshAll(app)
            }
        }

        fun load(context: Context): List<WidgetMonth> = try {
            parse(File(context.filesDir, FILE).readText())
        } catch (e: Exception) {
            emptyList()
        }

        fun parse(json: String): List<WidgetMonth> {
            val months = JSONObject(json).getJSONArray("months")
            return (0 until months.length()).map { i ->
                val m = months.getJSONObject(i)
                val weeks = m.getJSONArray("weeks")
                WidgetMonth(
                    month = YearMonth.of(m.getInt("year"), m.getInt("month")),
                    title = m.getString("title"),
                    weeks = (0 until weeks.length()).map { w ->
                        val days = weeks.getJSONArray(w)
                        (0 until days.length()).map { d ->
                            val day = days.getJSONObject(d)
                            val items = day.optJSONArray("items")
                            WidgetDay(
                                date = day.getString("date"),
                                day = day.getInt("day"),
                                inMonth = day.getBoolean("in_month"),
                                weekday = day.getInt("weekday"),
                                events = day.getInt("events"),
                                items = (0 until (items?.length() ?: 0)).map { k ->
                                    val e = items!!.getJSONObject(k)
                                    WidgetEvent(
                                        e.getString("title"),
                                        e.optString("color"),
                                        e.optString("bg"),
                                        e.optString("fg"),
                                        e.optString("bg_night"),
                                        e.optString("fg_night"),
                                    )
                                },
                                more = day.optInt("more"),
                            )
                        }
                    },
                )
            }
        }
    }
}

class MonthWidgetReceiver : GlanceAppWidgetReceiver() {
    override val glanceAppWidget: GlanceAppWidget = MonthWidget()
}

private val DELTA = ActionParameters.Key<Int>("delta")

/** Previous / next month. */
class PageAction : ActionCallback {
    override suspend fun onAction(context: Context, glanceId: GlanceId, parameters: ActionParameters) {
        val delta = parameters[DELTA] ?: return
        updateAppWidgetState(context, glanceId) { it[MonthWidget.OFFSET] = (it[MonthWidget.OFFSET] ?: 0) + delta }
        MonthWidget().update(context, glanceId)
    }
}

internal fun openIntent(context: Context, uri: String?): Intent {
    val intent = if (uri == null) {
        context.packageManager.getLaunchIntentForPackage(context.packageName) ?: Intent()
    } else {
        Intent(Intent.ACTION_VIEW, Uri.parse(uri)).setPackage(context.packageName)
    }
    return intent.addFlags(Intent.FLAG_ACTIVITY_NEW_TASK or Intent.FLAG_ACTIVITY_SINGLE_TOP)
}

@Composable
private fun Content(context: Context, months: List<WidgetMonth>, offset: Int) {
    val today = LocalDate.now()
    val shown = YearMonth.from(today).plusMonths(offset.toLong())
    val month = months.find { it.month == shown }
    val base = GlanceModifier.fillMaxSize().appWidgetBackground()
        .background(GlanceTheme.colors.widgetBackground).cornerRadius(16.dp).padding(8.dp)
    if (month == null) {
        // No data yet, or paged past it (the app writes last month to +2).
        Box(base.clickable(actionStartActivity(openIntent(context, null))), contentAlignment = Alignment.Center) {
            Text(
                if (months.isEmpty()) "sukimaを開くと表示されます" else "この月はまだありません",
                style = TextStyle(color = GlanceTheme.colors.onSurface, fontSize = 13.sp),
            )
        }
        return
    }
    val hasPrev = months.any { it.month == shown.minusMonths(1) }
    val hasNext = months.any { it.month == shown.plusMonths(1) }
    Column(base) {
        Row(GlanceModifier.fillMaxWidth(), verticalAlignment = Alignment.CenterVertically) {
            Arrow("‹", hasPrev, -1)
            if (offset != 0) {
                // Back to this month.
                Box(
                    GlanceModifier.cornerRadius(10.dp).background(GlanceTheme.colors.secondaryContainer)
                        .padding(horizontal = 8.dp, vertical = 2.dp)
                        .clickable(actionRunCallback<PageAction>(actionParametersOf(DELTA to -offset))),
                ) {
                    Text("今月", style = TextStyle(color = GlanceTheme.colors.onSecondaryContainer, fontSize = 11.sp))
                }
            }
            Text(
                month.title,
                modifier = GlanceModifier.defaultWeight()
                    .clickable(actionStartActivity(openIntent(context, null))),
                style = TextStyle(
                    color = GlanceTheme.colors.onSurface,
                    fontSize = 15.sp,
                    fontWeight = FontWeight.Bold,
                    textAlign = TextAlign.Center,
                ),
            )
            Arrow("›", hasNext, 1)
        }
        Row(GlanceModifier.fillMaxWidth()) {
            "日月火水木金土".forEachIndexed { i, c ->
                Text(
                    c.toString(),
                    modifier = GlanceModifier.defaultWeight(),
                    style = TextStyle(color = weekdayColor(i), fontSize = 11.sp, textAlign = TextAlign.Center),
                )
            }
        }
        // Room for chips: the height left for the weeks, less the day number.
        val cellHeight = (LocalSize.current.height.value - 16 - 28 - 16) / month.weeks.size.coerceAtLeast(1)
        val chips = ((cellHeight - 20) / 13).toInt().coerceIn(0, 3)
        month.weeks.forEach { week ->
            Row(GlanceModifier.fillMaxWidth().defaultWeight()) {
                week.forEach { day -> DayCell(context, day, day.date == today.toString(), chips) }
            }
        }
    }
}

@Composable
private fun Arrow(label: String, enabled: Boolean, delta: Int) {
    val modifier = GlanceModifier.size(36.dp, 28.dp)
    Box(
        if (enabled) modifier.clickable(actionRunCallback<PageAction>(actionParametersOf(DELTA to delta))) else modifier,
        contentAlignment = Alignment.Center,
    ) {
        Text(
            if (enabled) label else "",
            style = TextStyle(color = GlanceTheme.colors.primary, fontSize = 20.sp, fontWeight = FontWeight.Bold),
        )
    }
}

@Composable
private fun weekdayColor(weekday: Int): ColorProvider = when (weekday) {
    0 -> GlanceTheme.colors.error
    6 -> GlanceTheme.colors.primary
    else -> GlanceTheme.colors.onSurfaceVariant
}

@Composable
private fun androidx.glance.layout.RowScope.DayCell(context: Context, day: WidgetDay, isToday: Boolean, chips: Int) {
    Column(
        GlanceModifier.defaultWeight().fillMaxHeight().padding(horizontal = 1.dp)
            .clickable(actionStartActivity(openIntent(context, "sukima://day/${day.date}"))),
        horizontalAlignment = Alignment.CenterHorizontally,
        verticalAlignment = if (chips > 0) Alignment.Top else Alignment.CenterVertically,
    ) {
        val color = when {
            isToday -> GlanceTheme.colors.onPrimary
            !day.inMonth -> GlanceTheme.colors.outline
            else -> weekdayColor(day.weekday).takeIf { day.weekday == 0 || day.weekday == 6 }
                ?: GlanceTheme.colors.onSurface
        }
        // Events that get no chip: "+N" beside the number, so every chip
        // row can hold an event.
        val shown = if (chips > 0 && day.inMonth) minOf(chips, day.items.size) else 0
        val left = if (chips > 0 && day.inMonth) day.events - shown else 0
        Row(verticalAlignment = Alignment.CenterVertically) {
            val number = GlanceModifier.size(20.dp).cornerRadius(10.dp)
            Box(
                if (isToday) number.background(GlanceTheme.colors.primary) else number,
                contentAlignment = Alignment.Center,
            ) {
                Text(
                    day.day.toString(),
                    style = TextStyle(
                        color = color,
                        fontSize = 11.sp,
                        fontWeight = if (isToday) FontWeight.Bold else FontWeight.Normal,
                        textAlign = TextAlign.Center,
                    ),
                )
            }
            if (left > 0) {
                Text(
                    "+$left",
                    maxLines = 1,
                    style = TextStyle(color = GlanceTheme.colors.onSurfaceVariant, fontSize = 8.sp),
                )
            }
        }
        if (chips == 0 || !day.inMonth) {
            // Small widget (or another month's day): one dot for "has events".
            Text(
                if (day.events > 0 && day.inMonth) "•" else " ",
                style = TextStyle(color = GlanceTheme.colors.secondary, fontSize = 9.sp),
            )
            return@Column
        }
        day.items.take(shown).forEach { e -> EventChip(e) }
    }
}

private fun parseColor(hex: String): Color? = try {
    Color(android.graphics.Color.parseColor(hex))
} catch (e: Exception) {
    null
}

/** An event title on a soft tint of its color, in a deep shade of it (light
 * and dark mode each), so bright colors stay readable. */
@Composable
private fun EventChip(event: WidgetEvent) {
    val bg = parseColor(event.bg)
    val fg = parseColor(event.fg)
    val bgNight = parseColor(event.bgNight)
    val fgNight = parseColor(event.fgNight)
    val chip = GlanceModifier.fillMaxWidth().height(12.dp).cornerRadius(3.dp).padding(horizontal = 2.dp)
    val tinted = bg != null && fg != null && bgNight != null && fgNight != null
    Box(
        if (tinted) chip.background(DayNight(bg!!, bgNight!!)) else chip.background(GlanceTheme.colors.secondaryContainer),
        contentAlignment = Alignment.CenterStart,
    ) {
        Text(
            event.title,
            maxLines = 1,
            style = TextStyle(
                color = if (tinted) DayNight(fg!!, fgNight!!) else GlanceTheme.colors.onSecondaryContainer,
                fontSize = 8.sp,
                fontWeight = FontWeight.Medium,
            ),
        )
    }
    Spacer(GlanceModifier.height(1.dp))
}

package app.sukima.plugin

import android.content.Context
import androidx.compose.runtime.Composable
import androidx.compose.runtime.remember
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.sp
import androidx.datastore.preferences.core.Preferences
import androidx.datastore.preferences.core.intPreferencesKey
import androidx.glance.ColorFilter
import androidx.glance.GlanceId
import androidx.glance.GlanceModifier
import androidx.glance.GlanceTheme
import androidx.glance.Image
import androidx.glance.ImageProvider
import androidx.glance.action.ActionParameters
import androidx.glance.action.actionParametersOf
import androidx.glance.action.clickable
import androidx.glance.appwidget.GlanceAppWidget
import androidx.glance.appwidget.GlanceAppWidgetManager
import androidx.glance.appwidget.GlanceAppWidgetReceiver
import androidx.glance.appwidget.action.ActionCallback
import androidx.glance.appwidget.action.actionRunCallback
import androidx.glance.appwidget.action.actionStartActivity
import androidx.glance.appwidget.appWidgetBackground
import androidx.glance.appwidget.cornerRadius
import androidx.glance.appwidget.lazy.LazyColumn
import androidx.glance.appwidget.lazy.items
import androidx.glance.appwidget.provideContent
import androidx.glance.appwidget.state.updateAppWidgetState
import androidx.glance.background
import androidx.glance.currentState
import androidx.glance.layout.Alignment
import androidx.glance.layout.Box
import androidx.glance.layout.Column
import androidx.glance.layout.Row
import androidx.glance.layout.Spacer
import androidx.glance.layout.fillMaxSize
import androidx.glance.layout.fillMaxWidth
import androidx.glance.layout.height
import androidx.glance.layout.padding
import androidx.glance.layout.size
import androidx.glance.layout.width
import androidx.glance.state.GlanceStateDefinition
import androidx.glance.state.PreferencesGlanceStateDefinition
import androidx.glance.text.FontWeight
import androidx.glance.text.Text
import androidx.glance.text.TextDecoration
import androidx.glance.text.TextStyle
import java.io.File
import org.json.JSONArray
import org.json.JSONObject

/** A task as the app wrote it (see the app's `widget.rs`). */
data class WidgetTask(
    val id: String,
    val title: String,
    /** "today", "later" or "open". */
    val section: String,
    val start: String,
    val end: String,
    /** "12/20 日" for later tasks. */
    val day: String,
    /** "30分・家・体力 低" */
    val meta: String,
    val important: Boolean,
    /** "いま", "次" or empty. */
    val badge: String,
)

/** The header the app wrote: today, the counts and the gap now or next. */
data class TaskSummary(val heading: String, val counts: String, val gap: String, val free: String)

data class TaskData(val summary: TaskSummary, val tasks: List<WidgetTask>)

/** A row of the list: a section heading or a task. */
private sealed interface Row {
    data class Heading(val label: String) : Row
    data class Task(val task: WidgetTask) : Row
}

private val SECTIONS = listOf("today" to "今日", "later" to "これから", "open" to "いつでも")

/**
 * Tasks checked off on the widget, kept until the app applies them (the app
 * owns the data; the widget only records the tap). Shared by all task
 * widgets.
 */
object WidgetChecks {
    private const val PREFS = "sukima_widget"
    private const val KEY = "checked"

    @Synchronized
    fun all(context: Context): Map<String, Long> {
        val raw = context.getSharedPreferences(PREFS, Context.MODE_PRIVATE).getString(KEY, null)
            ?: return emptyMap()
        return try {
            val arr = JSONArray(raw)
            (0 until arr.length()).associate { i ->
                val o = arr.getJSONObject(i)
                o.getString("id") to o.getLong("at")
            }
        } catch (e: Exception) {
            emptyMap()
        }
    }

    @Synchronized
    private fun write(context: Context, items: Map<String, Long>) {
        val arr = JSONArray()
        items.forEach { (id, at) -> arr.put(JSONObject().put("id", id).put("at", at)) }
        context.getSharedPreferences(PREFS, Context.MODE_PRIVATE).edit().putString(KEY, arr.toString()).apply()
    }

    /** Checks the task, or unchecks it when it was checked here. */
    @Synchronized
    fun toggle(context: Context, id: String) {
        val items = all(context).toMutableMap()
        if (items.remove(id) == null) items[id] = System.currentTimeMillis()
        write(context, items)
    }

    /** Hands the checks to the app and forgets them. */
    @Synchronized
    fun take(context: Context): Map<String, Long> {
        val items = all(context)
        write(context, emptyMap())
        return items
    }
}

/**
 * The task list on the home screen (like Google Tasks): today's date and
 * the gap now or next, then the tasks not done yet by section (today, later,
 * any time) with their time, length and tags. ○ checks a task off, a tap on
 * it opens it in the app, and ＋ opens the app to add one.
 */
class TaskWidget : GlanceAppWidget() {
    override val stateDefinition: GlanceStateDefinition<*> = PreferencesGlanceStateDefinition

    override suspend fun provideGlance(context: Context, id: GlanceId) {
        provideContent {
            // Bumped whenever the data or the checks change: read them again.
            val rev = currentState(REV) ?: 0
            val data = remember(rev) { load(context) }
            val checked = remember(rev) { WidgetChecks.all(context).keys }
            GlanceTheme { TaskContent(context, data, checked) }
        }
    }

    companion object {
        val REV: Preferences.Key<Int> = intPreferencesKey("rev")

        fun load(context: Context): TaskData? = try {
            parse(File(context.filesDir, MonthWidget.FILE).readText())
        } catch (e: Exception) {
            null
        }

        fun parse(json: String): TaskData {
            val root = JSONObject(json)
            val s = root.optJSONObject("summary")
            val summary = TaskSummary(
                heading = s?.optString("heading").orEmpty(),
                counts = s?.optString("counts").orEmpty(),
                gap = s?.optString("gap").orEmpty(),
                free = s?.optString("free").orEmpty(),
            )
            val tasks = root.optJSONArray("tasks") ?: JSONArray()
            return TaskData(
                summary,
                (0 until tasks.length()).map { i ->
                    val t = tasks.getJSONObject(i)
                    WidgetTask(
                        id = t.getString("id"),
                        title = t.getString("title"),
                        section = t.optString("section", "open"),
                        start = t.optString("start"),
                        end = t.optString("end"),
                        day = t.optString("day"),
                        meta = t.optString("meta"),
                        important = t.optBoolean("important"),
                        badge = t.optString("badge"),
                    )
                },
            )
        }

        /** Redraws every task widget with what is saved now. */
        suspend fun refreshAll(context: Context) {
            val manager = GlanceAppWidgetManager(context)
            manager.getGlanceIds(TaskWidget::class.java).forEach { id ->
                updateAppWidgetState(context, id) { it[REV] = (it[REV] ?: 0) + 1 }
                TaskWidget().update(context, id)
            }
        }
    }
}

class TaskWidgetReceiver : GlanceAppWidgetReceiver() {
    override val glanceAppWidget: GlanceAppWidget = TaskWidget()
}

private val TASK_ID = ActionParameters.Key<String>("task_id")

/** ○ on a row: checked off (or back) until the app applies it. */
class CheckAction : ActionCallback {
    override suspend fun onAction(context: Context, glanceId: GlanceId, parameters: ActionParameters) {
        val id = parameters[TASK_ID] ?: return
        WidgetChecks.toggle(context, id)
        TaskWidget.refreshAll(context)
    }
}

@Composable
private fun TaskContent(context: Context, data: TaskData?, checked: Set<String>) {
    Column(
        GlanceModifier.fillMaxSize().appWidgetBackground()
            .background(GlanceTheme.colors.widgetBackground).cornerRadius(20.dp)
            .padding(start = 14.dp, end = 10.dp, top = 10.dp, bottom = 4.dp),
    ) {
        Header(context, data?.summary)
        if (data != null && data.summary.gap.isNotEmpty()) {
            Spacer(GlanceModifier.height(8.dp))
            GapBanner(context, data.summary)
        }
        Spacer(GlanceModifier.height(4.dp))
        when {
            data == null -> Empty(context, "sukimaを開くと表示されます")
            data.tasks.isEmpty() -> Empty(context, "まだのタスクはありません")
            else -> {
                val rows = SECTIONS.flatMap { (key, label) ->
                    val tasks = data.tasks.filter { it.section == key }
                    if (tasks.isEmpty()) {
                        emptyList()
                    } else {
                        listOf<Row>(Row.Heading("$label  ${tasks.size}")) + tasks.map { Row.Task(it) }
                    }
                }
                LazyColumn(GlanceModifier.fillMaxSize()) {
                    items(rows, itemId = { row ->
                        when (row) {
                            is Row.Heading -> row.label.hashCode().toLong()
                            is Row.Task -> row.task.id.hashCode().toLong() * 31
                        }
                    }) { row ->
                        when (row) {
                            is Row.Heading -> SectionHeading(row.label)
                            is Row.Task -> TaskRow(context, row.task, row.task.id in checked)
                        }
                    }
                }
            }
        }
    }
}

@Composable
private fun Header(context: Context, summary: TaskSummary?) {
    Row(GlanceModifier.fillMaxWidth(), verticalAlignment = Alignment.CenterVertically) {
        Column(GlanceModifier.defaultWeight().clickable(actionStartActivity(openIntent(context, null)))) {
            Text(
                "タスク",
                style = TextStyle(color = GlanceTheme.colors.onSurface, fontSize = 18.sp, fontWeight = FontWeight.Medium),
            )
            val sub = listOfNotNull(
                summary?.heading?.takeIf { it.isNotEmpty() },
                summary?.counts?.takeIf { it.isNotEmpty() },
            ).joinToString("・")
            if (sub.isNotEmpty()) {
                Text(
                    sub,
                    maxLines = 1,
                    style = TextStyle(color = GlanceTheme.colors.onSurfaceVariant, fontSize = 12.sp),
                )
            }
        }
        Box(
            GlanceModifier.size(40.dp).cornerRadius(20.dp).background(GlanceTheme.colors.primaryContainer)
                .clickable(actionStartActivity(openIntent(context, "sukima://task/new"))),
            contentAlignment = Alignment.Center,
        ) {
            Text(
                "＋",
                style = TextStyle(color = GlanceTheme.colors.onPrimaryContainer, fontSize = 20.sp, fontWeight = FontWeight.Medium),
            )
        }
    }
}

/** The gap now or next, and what is left of today's gaps (tap: today). */
@Composable
private fun GapBanner(context: Context, summary: TaskSummary) {
    Column(
        GlanceModifier.fillMaxWidth().cornerRadius(12.dp).background(GlanceTheme.colors.secondaryContainer)
            .padding(horizontal = 10.dp, vertical = 6.dp)
            .clickable(actionStartActivity(openIntent(context, null))),
    ) {
        Text(
            summary.gap,
            maxLines = 1,
            style = TextStyle(color = GlanceTheme.colors.onSecondaryContainer, fontSize = 13.sp, fontWeight = FontWeight.Medium),
        )
        if (summary.free.isNotEmpty()) {
            Text(
                "今日の隙間 ${summary.free}",
                maxLines = 1,
                style = TextStyle(color = GlanceTheme.colors.onSecondaryContainer, fontSize = 11.sp),
            )
        }
    }
}

@Composable
private fun SectionHeading(label: String) {
    Text(
        label,
        modifier = GlanceModifier.fillMaxWidth().padding(top = 8.dp, bottom = 2.dp),
        style = TextStyle(color = GlanceTheme.colors.primary, fontSize = 12.sp, fontWeight = FontWeight.Medium),
    )
}

@Composable
private fun Empty(context: Context, message: String) {
    Box(
        GlanceModifier.fillMaxSize().clickable(actionStartActivity(openIntent(context, null))),
        contentAlignment = Alignment.Center,
    ) {
        Text(message, style = TextStyle(color = GlanceTheme.colors.onSurfaceVariant, fontSize = 13.sp))
    }
}

@Composable
private fun TaskRow(context: Context, task: WidgetTask, done: Boolean) {
    val now = task.badge == "いま"
    val base = GlanceModifier.fillMaxWidth().padding(vertical = 2.dp)
    Row(
        (if (now) base.cornerRadius(12.dp).background(GlanceTheme.colors.primaryContainer) else base)
            .padding(vertical = 3.dp),
        verticalAlignment = Alignment.CenterVertically,
    ) {
        Box(
            GlanceModifier.size(34.dp).cornerRadius(17.dp)
                .clickable(actionRunCallback<CheckAction>(actionParametersOf(TASK_ID to task.id))),
            contentAlignment = Alignment.Center,
        ) {
            Image(
                provider = ImageProvider(if (done) R.drawable.sukima_task_checked else R.drawable.sukima_task_circle),
                contentDescription = if (done) "完了を取り消す" else "完了にする",
                modifier = GlanceModifier.size(22.dp),
                colorFilter = ColorFilter.tint(
                    if (done) GlanceTheme.colors.primary else GlanceTheme.colors.onSurfaceVariant,
                ),
            )
        }
        Spacer(GlanceModifier.width(6.dp))
        Row(
            GlanceModifier.defaultWeight()
                .clickable(actionStartActivity(openIntent(context, "sukima://task/${task.id}"))),
            verticalAlignment = Alignment.CenterVertically,
        ) {
            if (task.start.isNotEmpty()) {
                // The time, like an agenda: start over end (or the day).
                Column(GlanceModifier.width(50.dp)) {
                    Text(
                        if (task.section == "today") task.start else task.day,
                        maxLines = 1,
                        style = TextStyle(
                            color = if (task.section == "today") GlanceTheme.colors.primary else GlanceTheme.colors.onSurface,
                            fontSize = if (task.section == "today") 14.sp else 11.sp,
                            fontWeight = FontWeight.Medium,
                        ),
                    )
                    Text(
                        if (task.section == "today") "〜${task.end}" else "${task.start}〜",
                        maxLines = 1,
                        style = TextStyle(color = GlanceTheme.colors.onSurfaceVariant, fontSize = 11.sp),
                    )
                }
            }
            Column(GlanceModifier.defaultWeight()) {
                Row(verticalAlignment = Alignment.CenterVertically) {
                    if (task.important) {
                        Text(
                            "！",
                            style = TextStyle(color = GlanceTheme.colors.error, fontSize = 14.sp, fontWeight = FontWeight.Bold),
                        )
                    }
                    Text(
                        task.title,
                        maxLines = 1,
                        modifier = GlanceModifier.defaultWeight(),
                        style = TextStyle(
                            color = if (done) GlanceTheme.colors.onSurfaceVariant else GlanceTheme.colors.onSurface,
                            fontSize = 14.sp,
                            textDecoration = if (done) TextDecoration.LineThrough else TextDecoration.None,
                        ),
                    )
                }
                if (task.meta.isNotEmpty()) {
                    Text(
                        task.meta,
                        maxLines = 1,
                        style = TextStyle(color = GlanceTheme.colors.onSurfaceVariant, fontSize = 11.sp),
                    )
                }
            }
            if (task.badge.isNotEmpty()) {
                Spacer(GlanceModifier.width(4.dp))
                Box(
                    GlanceModifier.cornerRadius(8.dp).background(GlanceTheme.colors.primary)
                        .padding(horizontal = 6.dp, vertical = 1.dp),
                ) {
                    Text(
                        task.badge,
                        style = TextStyle(color = GlanceTheme.colors.onPrimary, fontSize = 10.sp, fontWeight = FontWeight.Bold),
                    )
                }
                Spacer(GlanceModifier.width(6.dp))
            }
        }
    }
}

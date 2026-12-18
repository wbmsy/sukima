package app.sukima.plugin

import android.app.Activity
import androidx.activity.ComponentActivity
import androidx.activity.result.ActivityResultLauncher
import androidx.activity.result.IntentSenderRequest
import androidx.activity.result.contract.ActivityResultContracts
import android.app.NotificationManager
import android.os.Build
import app.tauri.PermissionState
import app.tauri.annotation.Command
import app.tauri.annotation.Permission
import app.tauri.annotation.PermissionCallback
import app.tauri.annotation.InvokeArg
import app.tauri.annotation.TauriPlugin
import app.tauri.plugin.Invoke
import app.tauri.plugin.JSObject
import app.tauri.plugin.Plugin
import com.google.android.gms.auth.api.identity.AuthorizationRequest
import com.google.android.gms.auth.api.identity.AuthorizationResult
import com.google.android.gms.auth.api.identity.Identity
import com.google.android.gms.common.api.Scope
import java.util.concurrent.atomic.AtomicInteger

@InvokeArg
class KeyArgs {
    lateinit var key: String
}

@InvokeArg
class KeyValueArgs {
    lateinit var key: String
    lateinit var value: String
}

@InvokeArg
class AuthorizeArgs {
    var scopes: Array<String> = emptyArray()
    var interactive: Boolean = false
}

@InvokeArg
class AskArgs {
    var ask: Boolean = false
}

@InvokeArg
class WidgetArgs {
    lateinit var json: String
}

/**
 * Called only from the app's Rust code, and never from the main thread (the
 * Rust side blocks until each command resolves).
 */
@TauriPlugin(
    permissions = [Permission(strings = ["android.permission.POST_NOTIFICATIONS"], alias = "notifications")],
)
class SukimaPlugin(private val activity: Activity) : Plugin(activity) {
    private val secrets = Secrets(activity)
    private val launches = AtomicInteger()

    @Command
    fun secretGet(invoke: Invoke) {
        val args = invoke.parseArgs(KeyArgs::class.java)
        val ret = JSObject()
        ret.put("value", secrets.get(args.key))
        invoke.resolve(ret)
    }

    @Command
    fun secretSet(invoke: Invoke) {
        val args = invoke.parseArgs(KeyValueArgs::class.java)
        try {
            secrets.set(args.key, args.value)
            invoke.resolve(JSObject())
        } catch (e: Exception) {
            invoke.reject("Keystore: ${e.message}")
        }
    }

    @Command
    fun secretDelete(invoke: Invoke) {
        val args = invoke.parseArgs(KeyArgs::class.java)
        secrets.delete(args.key)
        invoke.resolve(JSObject())
    }

    /** An access token for the scopes, from Google Play services. */
    @Command
    fun googleAuthorize(invoke: Invoke) {
        val args = invoke.parseArgs(AuthorizeArgs::class.java)
        val request = AuthorizationRequest.builder()
            .setRequestedScopes(args.scopes.map { Scope(it) })
            .build()
        val client = Identity.getAuthorizationClient(activity)
        client.authorize(request)
            .addOnSuccessListener { result ->
                if (!result.hasResolution()) {
                    resolveToken(invoke, result)
                    return@addOnSuccessListener
                }
                val pending = result.pendingIntent
                if (!args.interactive || pending == null) {
                    invoke.reject("Googleの許可が必要です")
                    return@addOnSuccessListener
                }
                askConsent(invoke, IntentSenderRequest.Builder(pending.intentSender).build())
            }
            .addOnFailureListener { e -> invoke.reject("Google: ${e.message}") }
    }

    /** Shows Google's consent screen; runs on the main thread (Task callback). */
    private fun askConsent(invoke: Invoke, request: IntentSenderRequest) {
        val registry = (activity as? ComponentActivity)?.activityResultRegistry
        if (registry == null) {
            invoke.reject("Googleの許可画面を開けません")
            return
        }
        var launcher: ActivityResultLauncher<IntentSenderRequest>? = null
        launcher = registry.register(
            "sukima-google-${launches.incrementAndGet()}",
            ActivityResultContracts.StartIntentSenderForResult(),
        ) { outcome ->
            launcher?.unregister()
            if (outcome.resultCode != Activity.RESULT_OK) {
                invoke.reject("Googleの許可がキャンセルされました")
                return@register
            }
            try {
                val result = Identity.getAuthorizationClient(activity)
                    .getAuthorizationResultFromIntent(outcome.data)
                resolveToken(invoke, result)
            } catch (e: Exception) {
                invoke.reject("Google: ${e.message}")
            }
        }
        launcher.launch(request)
    }

    private fun resolveToken(invoke: Invoke, result: AuthorizationResult) {
        val token = result.accessToken
        if (token == null) {
            invoke.reject("Googleからアクセストークンが返りませんでした")
            return
        }
        val ret = JSObject()
        ret.put("accessToken", token)
        invoke.resolve(ret)
    }

    /** The tasks checked off on the task widget since the last call (for Rust to apply). */
    @Command
    fun widgetTakeChecked(invoke: Invoke) {
        val items = app.tauri.plugin.JSArray()
        WidgetChecks.take(activity).forEach { (id, at) ->
            val o = JSObject()
            o.put("id", id)
            o.put("at", at)
            items.put(o)
        }
        val ret = JSObject()
        ret.put("items", items)
        invoke.resolve(ret)
    }

    /** Saves the widgets' data (from Rust) and redraws every widget. */
    @Command
    fun widgetUpdate(invoke: Invoke) {
        val args = invoke.parseArgs(WidgetArgs::class.java)
        try {
            MonthWidget.save(activity, args.json)
            invoke.resolve(JSObject())
        } catch (e: Exception) {
            invoke.reject("widget: ${e.message}")
        }
    }

    /** Whether notifications may be shown; with `ask`, asks first when not decided. */
    @Command
    fun notificationsPermission(invoke: Invoke) {
        val args = invoke.parseArgs(AskArgs::class.java)
        if (Build.VERSION.SDK_INT < 33) {
            // No runtime permission before Android 13: only the system switch.
            val on = activity.getSystemService(NotificationManager::class.java).areNotificationsEnabled()
            resolvePermission(invoke, if (on) "granted" else "denied")
            return
        }
        if (args.ask && getPermissionState("notifications") != PermissionState.GRANTED) {
            requestPermissionForAlias("notifications", invoke, "notificationsAnswered")
        } else {
            resolvePermission(invoke, getPermissionState("notifications")?.toString() ?: "prompt")
        }
    }

    @PermissionCallback
    private fun notificationsAnswered(invoke: Invoke) {
        resolvePermission(invoke, getPermissionState("notifications")?.toString() ?: "denied")
    }

    private fun resolvePermission(invoke: Invoke, state: String) {
        val ret = JSObject()
        ret.put("notifications", state)
        invoke.resolve(ret)
    }

    /** Replaces the scheduled notifications with the app's list. */
    @Command
    fun noticesSchedule(invoke: Invoke) {
        val args = invoke.parseArgs(WidgetArgs::class.java)
        Notices.schedule(activity, org.json.JSONArray(args.json))
        invoke.resolve(JSObject())
    }
}


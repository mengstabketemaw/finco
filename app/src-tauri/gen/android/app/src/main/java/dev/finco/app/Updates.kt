package dev.finco.app

import android.app.Activity
import android.app.AlertDialog
import android.app.PendingIntent
import android.content.BroadcastReceiver
import android.content.Context
import android.content.Intent
import android.content.pm.PackageInstaller
import android.net.Uri
import android.os.Build
import android.provider.Settings
import android.util.Log
import android.widget.Toast
import java.io.File
import java.lang.ref.WeakReference
import java.net.HttpURLConnection
import java.net.URL
import java.util.concurrent.atomic.AtomicBoolean
import kotlin.concurrent.thread

private const val TAG = "finco-update"
private const val RELEASES = "https://github.com/mengstabketemaw/finco/releases"

/**
 * Keeps the app up to date from its GitHub releases (made by
 * scripts/release.sh). Each time the app is opened it looks for a newer
 * release and downloads it. Installing closes the app, so that waits until
 * the user leaves it. Android itself refuses an APK signed with another key.
 */
object Updates {
  private val busy = AtomicBoolean(false)
  /** Downloaded and waiting to be installed. */
  @Volatile private var ready: File? = null
  /** Android's own "update this app?" screen, when it insists on asking. */
  @Volatile private var confirm: Intent? = null
  /** The activity, while it is on screen. */
  @Volatile private var screen = WeakReference<Activity>(null)
  private var asked = false

  fun onOpen(activity: Activity) {
    // A debug build has another signature: a release can't replace it.
    if (BuildConfig.DEBUG) return
    screen = WeakReference(activity)
    confirm?.let {
      confirm = null
      activity.startActivity(it)
      return
    }
    if (ready != null) return offer(activity)
    val app = activity.applicationContext
    background {
      val file = fetchNewer(app) ?: return@background
      ready = file
      screen.get()?.let { a -> a.runOnUiThread { offer(a) } }
    }
  }

  fun onLeave(activity: Activity) {
    screen.clear()
    val file = ready ?: return
    // Before Android 12 its screen always asks, so that happened in offer().
    if (Build.VERSION.SDK_INT < 31 || !allowed(activity)) return
    val app = activity.applicationContext
    background { install(app, file) }
  }

  /** One job at a time; being offline is normal, so failures only go to the log. */
  private fun background(job: () -> Unit) {
    if (!busy.compareAndSet(false, true)) return
    thread(name = TAG) {
      try {
        job()
      } catch (e: Exception) {
        Log.w(TAG, "update failed", e)
      } finally {
        busy.set(false)
      }
    }
  }

  private fun allowed(ctx: Context) = Build.VERSION.SDK_INT < 26 || ctx.packageManager.canRequestPackageInstalls()

  private fun offer(activity: Activity) {
    val file = ready ?: return
    if (activity.isFinishing || activity.isDestroyed) return
    when {
      !allowed(activity) -> {
        if (asked) return
        asked = true
        AlertDialog.Builder(activity)
          .setTitle("Update ready")
          .setMessage("To update itself, finco needs your permission once. On the next screen, turn on “Allow from this source”.")
          .setPositiveButton("Continue") { _, _ ->
            activity.startActivity(Intent(Settings.ACTION_MANAGE_UNKNOWN_APP_SOURCES, Uri.parse("package:${activity.packageName}")))
          }
          .setNegativeButton("Not now", null)
          .show()
      }
      Build.VERSION.SDK_INT < 31 -> {
        val app = activity.applicationContext
        background { install(app, file) }
      }
      else -> Toast.makeText(activity, "Update ready. It installs when you leave finco.", Toast.LENGTH_LONG).show()
    }
  }

  /** The newest release's APK, downloaded, or null if this is the newest. */
  private fun fetchNewer(ctx: Context): File? {
    val latest = latestVersion() ?: return null
    val dir = File(ctx.cacheDir, "update").apply { mkdirs() }
    val file = File(dir, "finco-$latest.apk")
    val newer = isNewer(latest, BuildConfig.VERSION_NAME)
    dir.listFiles()?.forEach { if (!newer || it != file) it.delete() }
    if (!newer) return null
    if (file.exists()) return file
    val part = File(dir, "finco-$latest.part")
    val c = open("$RELEASES/download/v$latest/finco.apk")
    try {
      if (c.responseCode != 200) throw java.io.IOException("finco.apk: HTTP ${c.responseCode}")
      c.inputStream.use { from -> part.outputStream().use { from.copyTo(it) } }
    } finally {
      c.disconnect()
    }
    if (!part.renameTo(file)) throw java.io.IOException("can't save the update")
    return file
  }

  /** "…/releases/latest" redirects to "…/releases/tag/v1.2.3"; no API, so no rate limit. */
  private fun latestVersion(): String? {
    val c = open("$RELEASES/latest")
    c.instanceFollowRedirects = false
    try {
      val to = c.getHeaderField("Location") ?: return null
      return Regex("/tag/v(\\d+(?:\\.\\d+)*)$").find(to)?.groupValues?.get(1)
    } finally {
      c.disconnect()
    }
  }

  private fun open(url: String) = (URL(url).openConnection() as HttpURLConnection).apply {
    connectTimeout = 10_000
    readTimeout = 30_000
  }

  private fun isNewer(a: String, b: String): Boolean {
    val x = a.split('.').map { it.toIntOrNull() ?: 0 }
    val y = b.split('.').map { it.toIntOrNull() ?: 0 }
    for (i in 0 until maxOf(x.size, y.size)) {
      val d = x.getOrElse(i) { 0 } - y.getOrElse(i) { 0 }
      if (d != 0) return d > 0
    }
    return false
  }

  private fun install(ctx: Context, file: File) {
    val installer = ctx.packageManager.packageInstaller
    val params = PackageInstaller.SessionParams(PackageInstaller.SessionParams.MODE_FULL_INSTALL)
    params.setAppPackageName(ctx.packageName)
    if (Build.VERSION.SDK_INT >= 31) params.setRequireUserAction(PackageInstaller.SessionParams.USER_ACTION_NOT_REQUIRED)
    val id = installer.createSession(params)
    try {
      installer.openSession(id).use { session ->
        session.openWrite("finco.apk", 0, file.length()).use { out ->
          file.inputStream().use { it.copyTo(out) }
          session.fsync(out)
        }
        // Mutable: Android adds the result to it.
        val flags = PendingIntent.FLAG_UPDATE_CURRENT or (if (Build.VERSION.SDK_INT >= 31) PendingIntent.FLAG_MUTABLE else 0)
        val result = PendingIntent.getBroadcast(ctx, id, Intent(ctx, UpdateReceiver::class.java), flags)
        session.commit(result.intentSender)
      }
    } catch (e: Exception) {
      runCatching { installer.abandonSession(id) }
      throw e
    }
  }

  /** On success Android has already replaced the app, so only the rest arrives here. */
  fun onResult(intent: Intent) {
    when (val status = intent.getIntExtra(PackageInstaller.EXTRA_STATUS, PackageInstaller.STATUS_FAILURE)) {
      PackageInstaller.STATUS_SUCCESS -> {}
      PackageInstaller.STATUS_PENDING_USER_ACTION -> {
        @Suppress("DEPRECATION") val ask = intent.getParcelableExtra<Intent>(Intent.EXTRA_INTENT) ?: return
        ask.addFlags(Intent.FLAG_ACTIVITY_NEW_TASK)
        // Screens can't open from the background: next time, then.
        screen.get()?.startActivity(ask) ?: run { confirm = ask }
      }
      else -> {
        Log.w(TAG, "install failed: $status ${intent.getStringExtra(PackageInstaller.EXTRA_STATUS_MESSAGE)}")
        // Damaged: download it again. Otherwise keep it for the next try.
        if (status == PackageInstaller.STATUS_FAILURE_INVALID) {
          ready?.delete()
          ready = null
        }
      }
    }
  }
}

class UpdateReceiver : BroadcastReceiver() {
  override fun onReceive(ctx: Context, intent: Intent) = Updates.onResult(intent)
}

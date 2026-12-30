package ru.olegu621.yandexmusic

import android.Manifest
import android.annotation.SuppressLint
import android.app.ActivityManager
import android.content.ClipData
import android.content.ClipboardManager
import android.content.ComponentCallbacks2
import android.content.ComponentName
import android.content.Context
import android.content.Intent
import android.content.ServiceConnection
import android.content.pm.ActivityInfo
import android.content.pm.PackageManager
import android.graphics.Color
import android.graphics.Typeface
import android.graphics.drawable.GradientDrawable
import android.net.ConnectivityManager
import android.net.NetworkCapabilities
import android.net.Uri
import android.os.Build
import android.os.Bundle
import android.os.Environment
import android.os.IBinder
import android.os.PowerManager
import android.os.Process
import android.os.StatFs
import android.provider.Settings
import android.view.Gravity
import android.view.HapticFeedbackConstants
import android.view.View
import android.view.ViewGroup
import android.view.WindowManager
import android.webkit.JavascriptInterface
import android.webkit.WebChromeClient
import android.webkit.WebSettings
import android.webkit.WebView
import android.webkit.WebViewClient
import android.widget.FrameLayout
import android.widget.ImageView
import android.widget.LinearLayout
import android.widget.ProgressBar
import android.widget.TextView
import androidx.activity.OnBackPressedCallback
import androidx.appcompat.app.AppCompatActivity
import androidx.core.app.ActivityCompat
import androidx.core.content.ContextCompat
import androidx.core.view.ViewCompat
import androidx.core.view.WindowCompat
import androidx.core.view.WindowInsetsCompat
import org.json.JSONArray
import org.json.JSONObject
import java.io.File
import java.util.concurrent.Executors

class MainActivity : AppCompatActivity(), AudioPlaybackService.PlaybackListener {

    private lateinit var webView: WebView
    private var splashView: View? = null
    private var audioService: AudioPlaybackService? = null
    private var isBound = false
    private var topInsetDp = 24
    private var bottomInsetDp = 16
    private var lastImeVisible = false
    private var pendingOpenPlayer = false
    private var notifPermissionAsked = false
    private var activeRefreshHz = 60f
    private var musicStoragePath = ""
    @Volatile
    private var hapticsEnabled = true
    @Volatile
    private var isForeground = true
    private val bootExecutor = Executors.newSingleThreadExecutor { r ->
        Thread({
            Process.setThreadPriority(Process.THREAD_PRIORITY_BACKGROUND)
            r.run()
        }, "ym-boot")
    }

    private val serviceConnection = object : ServiceConnection {
        override fun onServiceConnected(name: ComponentName?, binder: IBinder?) {
            val local = binder as? AudioPlaybackService.LocalBinder ?: return
            audioService = local.service().also { it.setListener(this@MainActivity, isForeground) }
            isBound = true
        }

        override fun onServiceDisconnected(name: ComponentName?) {
            audioService = null
            isBound = false
        }
    }

    @SuppressLint("SetJavaScriptEnabled", "SourceLockedOrientationActivity")
    override fun onCreate(savedInstanceState: Bundle?) {
        super.onCreate(savedInstanceState)

        // Default portrait lock for ergonomic one-handed phone use (toggleable in Settings)
        requestedOrientation = ActivityInfo.SCREEN_ORIENTATION_PORTRAIT

        WindowCompat.setDecorFitsSystemWindows(window, false)
        window.statusBarColor = Color.TRANSPARENT
        window.navigationBarColor = Color.TRANSPARENT
        window.addFlags(WindowManager.LayoutParams.FLAG_HARDWARE_ACCELERATED)
        if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.P) {
            window.attributes = window.attributes.apply {
                layoutInDisplayCutoutMode =
                    WindowManager.LayoutParams.LAYOUT_IN_DISPLAY_CUTOUT_MODE_SHORT_EDGES
            }
        }
        requestHighestRefreshRate()

        if (intent?.getBooleanExtra(AudioPlaybackService.EXTRA_OPEN_PLAYER, false) == true) {
            pendingOpenPlayer = true
        }

        val rootContainer = FrameLayout(this).apply {
            setBackgroundColor(Color.parseColor("#06070A"))
            layoutParams = ViewGroup.LayoutParams(
                ViewGroup.LayoutParams.MATCH_PARENT,
                ViewGroup.LayoutParams.MATCH_PARENT
            )
        }

        webView = WebView(this).apply {
            layoutParams = FrameLayout.LayoutParams(
                FrameLayout.LayoutParams.MATCH_PARENT,
                FrameLayout.LayoutParams.MATCH_PARENT
            )
            setBackgroundColor(Color.parseColor("#06070A"))
            // Activity already sets FLAG_HARDWARE_ACCELERATED; avoid redundant LAYER_TYPE_HARDWARE FBO on PowerVR/Mali GPUs
            setRendererPriorityPolicy(WebView.RENDERER_PRIORITY_IMPORTANT, false)
            overScrollMode = View.OVER_SCROLL_NEVER
            isVerticalScrollBarEnabled = false
            isHorizontalScrollBarEnabled = false

            settings.apply {
                javaScriptEnabled = true
                domStorageEnabled = true
                databaseEnabled = true
                mediaPlaybackRequiresUserGesture = false
                allowFileAccess = false
                mixedContentMode = WebSettings.MIXED_CONTENT_COMPATIBILITY_MODE
                cacheMode = WebSettings.LOAD_DEFAULT
            }

            addJavascriptInterface(JsBridge(), "AndroidBridge")
            webChromeClient = WebChromeClient()
            webViewClient = object : WebViewClient() {
                override fun onPageFinished(view: WebView?, url: String?) {
                    super.onPageFinished(view, url)
                    pushInsetsToJs()
                    dismissSplashSmoothly()
                    if (pendingOpenPlayer) {
                        pendingOpenPlayer = false
                        webView.evaluateJavascript(
                            "window.__openPlayerFromNotif && window.__openPlayerFromNotif();",
                            null
                        )
                    }
                }
            }
        }

        val splash = buildNativeSplash()
        splashView = splash

        rootContainer.addView(webView)
        rootContainer.addView(splash)
        setContentView(rootContainer)

        ViewCompat.setOnApplyWindowInsetsListener(rootContainer) { _, insets ->
            val sys = insets.getInsets(
                WindowInsetsCompat.Type.systemBars() or WindowInsetsCompat.Type.displayCutout()
            )
            val density = resources.displayMetrics.density.coerceAtLeast(1f)
            topInsetDp = (sys.top / density).toInt()
            bottomInsetDp = (sys.bottom / density).toInt()
            val imeVisible = insets.isVisible(WindowInsetsCompat.Type.ime())
            pushInsetsToJs()
            if (imeVisible != lastImeVisible) {
                lastImeVisible = imeVisible
                pushKeyboardVisibility(imeVisible)
            }
            insets
        }

        onBackPressedDispatcher.addCallback(this, object : OnBackPressedCallback(true) {
            override fun handleOnBackPressed() {
                webView.evaluateJavascript("window.__onBackPressed ? window.__onBackPressed() : false") { res ->
                    if (res == "false" || res == "null") {
                        moveTaskToBack(true)
                    }
                }
            }
        })

        val svcIntent = Intent(this, AudioPlaybackService::class.java)
        startService(svcIntent)
        bindService(svcIntent, serviceConnection, Context.BIND_AUTO_CREATE)

        bootExecutor.execute {
            val dataDir = File(filesDir, "ym_rust_data").apply { mkdirs() }
            val musicDir = resolveMusicDirectory()
            musicStoragePath = musicDir.absolutePath

            val port = RustBridge.nativeStartEngine(dataDir.absolutePath, musicDir.absolutePath)
            runOnUiThread {
                if (port > 0) {
                    webView.loadUrl("http://127.0.0.1:$port/")
                } else {
                    dismissSplashSmoothly()
                    webView.loadData(
                        "<html><body style='background:#06070A;color:#fff;font-family:sans-serif;padding:40px'><h2>Rust Engine init error ($port)</h2></body></html>",
                        "text/html",
                        "utf-8"
                    )
                }
            }
        }
    }

    private fun resolveMusicDirectory(): File {
        val prefs = getSharedPreferences("ym_prefs", Context.MODE_PRIVATE)
        val preferSd = prefs.getBoolean("use_sd_card", false)
        val dirs = getExternalFilesDirs(Environment.DIRECTORY_MUSIC)
        val base = if (preferSd && dirs.size > 1 && dirs[1] != null) {
            dirs[1]!!
        } else {
            dirs.firstOrNull { it != null } ?: filesDir
        }
        return File(base, "YandexMusic").apply { mkdirs() }
    }

    private fun buildNativeSplash(): View {
        val d = resources.displayMetrics.density
        val wrap = LinearLayout(this).apply {
            orientation = LinearLayout.VERTICAL
            gravity = Gravity.CENTER
            setBackgroundColor(Color.parseColor("#06070A"))
            layoutParams = FrameLayout.LayoutParams(
                FrameLayout.LayoutParams.MATCH_PARENT,
                FrameLayout.LayoutParams.MATCH_PARENT
            )
        }
        val badgeSize = (72 * d).toInt()
        val badge = FrameLayout(this).apply {
            background = GradientDrawable().apply {
                shape = GradientDrawable.OVAL
                colors = intArrayOf(Color.parseColor("#48A9FF"), Color.parseColor("#8B5CF6"))
                orientation = GradientDrawable.Orientation.TL_BR
            }
            layoutParams = LinearLayout.LayoutParams(badgeSize, badgeSize).apply {
                bottomMargin = (18 * d).toInt()
            }
        }
        val icon = ImageView(this).apply {
            setImageResource(R.drawable.ic_music_note)
            setColorFilter(Color.WHITE)
            val pad = (18 * d).toInt()
            setPadding(pad, pad, pad, pad)
            layoutParams = FrameLayout.LayoutParams(
                FrameLayout.LayoutParams.MATCH_PARENT,
                FrameLayout.LayoutParams.MATCH_PARENT
            )
        }
        badge.addView(icon)

        val title = TextView(this).apply {
            text = "Звуколёт"
            setTextColor(Color.WHITE)
            textSize = 20f
            typeface = Typeface.create("sans-serif-medium", Typeface.BOLD)
            gravity = Gravity.CENTER
        }
        val sub = TextView(this).apply {
            text = "Запуск движка…"
            setTextColor(Color.argb(140, 255, 255, 255))
            textSize = 13f
            gravity = Gravity.CENTER
            setPadding(0, (6 * d).toInt(), 0, (22 * d).toInt())
        }
        val spinner = ProgressBar(this).apply {
            isIndeterminate = true
            layoutParams = LinearLayout.LayoutParams((28 * d).toInt(), (28 * d).toInt())
        }

        wrap.addView(badge)
        wrap.addView(title)
        wrap.addView(sub)
        wrap.addView(spinner)
        return wrap
    }

    private fun dismissSplashSmoothly() {
        val sv = splashView ?: return
        splashView = null
        sv.animate()
            .alpha(0f)
            .setDuration(240L)
            .withEndAction {
                (sv.parent as? ViewGroup)?.removeView(sv)
            }
            .start()
    }

    override fun onNewIntent(intent: Intent) {
        super.onNewIntent(intent)
        if (intent.getBooleanExtra(AudioPlaybackService.EXTRA_OPEN_PLAYER, false)) {
            webView.evaluateJavascript(
                "window.__openPlayerFromNotif && window.__openPlayerFromNotif();",
                null
            )
        }
    }

    @Suppress("DEPRECATION")
    private fun requestHighestRefreshRate() {
        try {
            val disp = if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.R) {
                display
            } else {
                windowManager.defaultDisplay
            } ?: return
            val cur = disp.mode
            val best = disp.supportedModes
                .filter { it.physicalWidth == cur.physicalWidth && it.physicalHeight == cur.physicalHeight }
                .maxByOrNull { it.refreshRate }
                ?: cur
            activeRefreshHz = best.refreshRate
            val lp = window.attributes
            lp.preferredDisplayModeId = best.modeId
            lp.preferredRefreshRate = best.refreshRate
            window.attributes = lp
        } catch (_: Throwable) {
        }
    }

    private fun maybeAskNotificationPermission() {
        if (notifPermissionAsked) return
        notifPermissionAsked = true
        if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.TIRAMISU) {
            if (ContextCompat.checkSelfPermission(this, Manifest.permission.POST_NOTIFICATIONS)
                != PackageManager.PERMISSION_GRANTED
            ) {
                ActivityCompat.requestPermissions(
                    this,
                    arrayOf(Manifest.permission.POST_NOTIFICATIONS),
                    1001
                )
            }
        }
    }

    override fun onResume() {
        super.onResume()
        isForeground = true
        if (::webView.isInitialized) {
            webView.onResume()
        }
        audioService?.setListener(this, true)
    }

    override fun onPause() {
        isForeground = false
        // AudioPlaybackService runs 100% natively (gapless queue, Vibe refill, BT, sleep timer, downloads),
        // so pausing WebView saves 100% of Chromium CPU/GPU battery while screen is off!
        audioService?.setUiActive(false)
        if (::webView.isInitialized) {
            webView.onPause()
        }
        super.onPause()
    }

    private fun pushInsetsToJs() {
        runOnUiThread {
            if (!isForeground || !::webView.isInitialized) return@runOnUiThread
            webView.evaluateJavascript(
                "window.__onInsets && window.__onInsets($topInsetDp, $bottomInsetDp);",
                null
            )
        }
    }

    private fun pushKeyboardVisibility(visible: Boolean) {
        runOnUiThread {
            if (!::webView.isInitialized) return@runOnUiThread
            webView.evaluateJavascript(
                "window.__onKeyboardVisible && window.__onKeyboardVisible($visible);",
                null
            )
        }
    }

    override fun onTrimMemory(level: Int) {
        super.onTrimMemory(level)
        if (level >= ComponentCallbacks2.TRIM_MEMORY_RUNNING_LOW) {
            bootExecutor.execute {
                try {
                    RustBridge.nativeTrimMemory()
                } catch (_: Throwable) {
                }
            }
            if (::webView.isInitialized) {
                if (level >= ComponentCallbacks2.TRIM_MEMORY_RUNNING_CRITICAL || level >= ComponentCallbacks2.TRIM_MEMORY_MODERATE) {
                    try { webView.clearCache(false) } catch (_: Throwable) {}
                }
                webView.evaluateJavascript(
                    "window.__onLowMemory && window.__onLowMemory($level);",
                    null
                )
            }
        }
    }

    override fun onStateChanged(
        playing: Boolean,
        buffering: Boolean,
        positionMs: Long,
        durationMs: Long,
        speed: Float
    ) {
        if (!isForeground) return
        runOnUiThread {
            if (!isForeground || !::webView.isInitialized) return@runOnUiThread
            webView.evaluateJavascript(
                "window.__onNativeAudioState && window.__onNativeAudioState($playing, $positionMs, $durationMs, $speed, $buffering);",
                null
            )
        }
    }

    override fun onTransportAction(action: String) {
        runOnUiThread {
            if (!::webView.isInitialized) return@runOnUiThread
            val safe = JSONObject.quote(action)
            webView.evaluateJavascript(
                "window.__onNativeAction && window.__onNativeAction($safe);",
                null
            )
        }
    }

    override fun onNativeTrackSwitch(trackId: String, queueIndex: Int, liked: Boolean) {
        runOnUiThread {
            if (!::webView.isInitialized) return@runOnUiThread
            val safeId = JSONObject.quote(trackId)
            webView.evaluateJavascript(
                "window.__onNativeTrackSync && window.__onNativeTrackSync($safeId, $queueIndex, $liked);",
                null
            )
        }
    }

    override fun onNativeQueueSynced(queueJson: String, queueIndex: Int) {
        runOnUiThread {
            if (!::webView.isInitialized) return@runOnUiThread
            val safeJson = JSONObject.quote(queueJson)
            webView.evaluateJavascript(
                "window.__onNativeQueueSynced && window.__onNativeQueueSynced($safeJson, $queueIndex);",
                null
            )
        }
    }

    override fun onNativeLikeChanged(trackId: String, liked: Boolean) {
        runOnUiThread {
            if (!::webView.isInitialized) return@runOnUiThread
            val safeId = JSONObject.quote(trackId)
            webView.evaluateJavascript(
                "window.__onNativeLikeSync && window.__onNativeLikeSync($safeId, $liked);",
                null
            )
        }
    }

    override fun onPlaybackError(message: String) {
        runOnUiThread {
            if (!::webView.isInitialized) return@runOnUiThread
            val safe = JSONObject.quote(message)
            webView.evaluateJavascript(
                "window.__onNativePlaybackError && window.__onNativePlaybackError($safe);",
                null
            )
        }
    }

    override fun onSleepTimerUpdate(remainingSec: Int) {
        if (!isForeground) return
        runOnUiThread {
            if (!::webView.isInitialized) return@runOnUiThread
            webView.evaluateJavascript(
                "window.__onNativeSleepUpdate && window.__onNativeSleepUpdate($remainingSec);",
                null
            )
        }
    }

    private fun currentNetworkType(): String {
        return try {
            val cm = getSystemService(Context.CONNECTIVITY_SERVICE) as ConnectivityManager
            val net = cm.activeNetwork ?: return "offline"
            val caps = cm.getNetworkCapabilities(net) ?: return "offline"
            when {
                caps.hasTransport(NetworkCapabilities.TRANSPORT_WIFI) ||
                    caps.hasTransport(NetworkCapabilities.TRANSPORT_ETHERNET) -> "wifi"
                caps.hasTransport(NetworkCapabilities.TRANSPORT_CELLULAR) -> "cellular"
                else -> "wifi"
            }
        } catch (_: Exception) {
            "wifi"
        }
    }

    inner class JsBridge {
        @JavascriptInterface
        fun getAppVersion(): String {
            return try {
                val pm = getPackageManager()
                val pi = pm.getPackageInfo(packageName, 0)
                pi.versionName ?: "0"
            } catch (_: Throwable) {
                "0"
            }
        }

        /** Fingerprint of the installed APK as "size:sha256" — used by the
         * update check to detect a newer GitHub build even when the version
         * name did not change. */
        @JavascriptInterface
        fun getAppApkFingerprint(): String {
            return try {
                val ai = packageManager.getApplicationInfo(packageName, 0)
                val apkFile = java.io.File(ai.sourceDir ?: return "")
                if (!apkFile.exists()) return ""
                val digest = java.security.MessageDigest.getInstance("SHA-256")
                val buf = ByteArray(64 * 1024)
                java.io.FileInputStream(apkFile).use { fis ->
                    var n: Int
                    while (fis.read(buf).also { n = it } > 0) {
                        digest.update(buf, 0, n)
                    }
                }
                val hex = digest.digest().joinToString("") { "%02x".format(it) }
                "${apkFile.length()}:$hex"
            } catch (_: Throwable) {
                ""
            }
        }

        @JavascriptInterface
        fun playTrack(
            trackId: String,
            url: String,
            title: String,
            artist: String,
            album: String,
            coverUrl: String,
            durationMs: Long,
            liked: Boolean
        ) {
            runOnUiThread {
                maybeAskNotificationPermission()
                audioService?.playStream(trackId, url, title, artist, album, coverUrl, durationMs, liked)
            }
        }

        @JavascriptInterface
        fun syncQueue(
            baseUrl: String,
            queueJson: String,
            index: Int,
            repeat: String,
            isVibe: Boolean,
            vibeSessionId: String,
            vibeSeed: String
        ) {
            runOnUiThread {
                audioService?.syncQueue(baseUrl, queueJson, index, repeat, isVibe, vibeSessionId, vibeSeed)
            }
        }

        @JavascriptInterface
        fun restartCurrentTrack() {
            runOnUiThread { audioService?.restartCurrentTrack() }
        }

        @JavascriptInterface
        fun notifyDownloadsStarted(baseUrl: String) {
            runOnUiThread {
                maybeAskNotificationPermission()
                audioService?.startBackgroundDownloadMonitor(baseUrl)
            }
        }

        @JavascriptInterface
        fun setCurrentTrackLiked(trackId: String, liked: Boolean) {
            runOnUiThread {
                audioService?.setCurrentTrackLiked(trackId, liked)
            }
        }

        @JavascriptInterface
        fun setRepeatMode(repeat: String) {
            runOnUiThread { audioService?.setRepeatMode(repeat) }
        }

        @JavascriptInterface
        fun togglePlayPause() {
            runOnUiThread { audioService?.togglePlayPause() }
        }

        @JavascriptInterface
        fun seekTo(ms: Long) {
            runOnUiThread { audioService?.seekTo(ms) }
        }

        @JavascriptInterface
        fun setPlaybackSpeed(speed: Float) {
            runOnUiThread { audioService?.setPlaybackSpeed(speed) }
        }

        @JavascriptInterface
        fun setSleepTimer(minutes: Int) {
            runOnUiThread { audioService?.setSleepTimerMinutes(minutes) }
        }

        @JavascriptInterface
        fun setCrossfadeMs(ms: Int) {
            runOnUiThread { audioService?.setCrossfadeMs(ms) }
        }

        @JavascriptInterface
        fun setEqualizerEnabled(enabled: Boolean) {
            runOnUiThread { audioService?.setEqualizerEnabled(enabled) }
        }

        @JavascriptInterface
        fun setEqualizerBands(bandsJson: String) {
            try {
                val arr = JSONArray(bandsJson)
                val out = IntArray(arr.length()) { i -> arr.optInt(i, 0) }
                runOnUiThread { audioService?.setEqualizerBands(out) }
            } catch (_: Exception) {
            }
        }

        @JavascriptInterface
        fun setLoudnessNorm(enabled: Boolean) {
            runOnUiThread { audioService?.setLoudnessNorm(enabled) }
        }

        @JavascriptInterface
        fun setHapticsEnabled(enabled: Boolean) {
            hapticsEnabled = enabled
        }

        @JavascriptInterface
        @SuppressLint("SourceLockedOrientationActivity")
        fun setLockPortrait(locked: Boolean) {
            runOnUiThread {
                requestedOrientation = if (locked) {
                    ActivityInfo.SCREEN_ORIENTATION_PORTRAIT
                } else {
                    ActivityInfo.SCREEN_ORIENTATION_UNSPECIFIED
                }
            }
        }

        @JavascriptInterface
        fun getNetworkType(): String = currentNetworkType()

        @JavascriptInterface
        fun updateDownloadNotif(activeCount: Int, title: String, progressPct: Int) {
            runOnUiThread {
                if (activeCount > 0) maybeAskNotificationPermission()
                audioService?.updateDownloadNotification(activeCount, title, progressPct)
            }
        }

        @JavascriptInterface
        fun shareText(title: String, text: String) {
            runOnUiThread {
                try {
                    val sendIntent = Intent(Intent.ACTION_SEND).apply {
                        type = "text/plain"
                        putExtra(Intent.EXTRA_SUBJECT, title)
                        putExtra(Intent.EXTRA_TEXT, text)
                    }
                    startActivity(Intent.createChooser(sendIntent, "Поделиться"))
                } catch (_: Throwable) {
                }
            }
        }

        @JavascriptInterface
        fun isIgnoringBatteryOptimizations(): Boolean {
            return try {
                val pm = getSystemService(Context.POWER_SERVICE) as PowerManager
                pm.isIgnoringBatteryOptimizations(packageName)
            } catch (_: Throwable) {
                false
            }
        }

        @JavascriptInterface
        fun openBatterySettings() {
            runOnUiThread {
                try {
                    val intent = Intent(Settings.ACTION_IGNORE_BATTERY_OPTIMIZATION_SETTINGS)
                    startActivity(intent)
                } catch (_: Throwable) {
                    try {
                        val fallback = Intent(
                            Settings.ACTION_APPLICATION_DETAILS_SETTINGS,
                            Uri.parse("package:$packageName")
                        )
                        startActivity(fallback)
                    } catch (_: Throwable) {
                    }
                }
            }
        }

        @JavascriptInterface
        fun setUseSdCard(useSd: Boolean): Boolean {
            val dirs = getExternalFilesDirs(Environment.DIRECTORY_MUSIC)
            if (useSd && (dirs.size < 2 || dirs[1] == null)) return false
            getSharedPreferences("ym_prefs", Context.MODE_PRIVATE)
                .edit()
                .putBoolean("use_sd_card", useSd)
                .apply()
            return true
        }

        @JavascriptInterface
        fun getDeviceDiagnostics(): String {
            return try {
                val am = getSystemService(Context.ACTIVITY_SERVICE) as ActivityManager
                val mi = ActivityManager.MemoryInfo()
                am.getMemoryInfo(mi)
                val dirs = getExternalFilesDirs(Environment.DIRECTORY_MUSIC)
                val hasSd = dirs.size > 1 && dirs[1] != null
                val useSd = getSharedPreferences("ym_prefs", Context.MODE_PRIVATE)
                    .getBoolean("use_sd_card", false)
                val freeMb = try {
                    val stat = StatFs(musicStoragePath.ifEmpty { filesDir.absolutePath })
                    stat.availableBytes / (1024 * 1024)
                } catch (_: Throwable) {
                    0L
                }
                JSONObject().apply {
                    put("refreshHz", Math.round(activeRefreshHz))
                    put("ramTotalMb", mi.totalMem / (1024 * 1024))
                    put("ramAvailMb", mi.availMem / (1024 * 1024))
                    put("model", "${Build.MANUFACTURER} ${Build.MODEL}")
                    put("androidVer", Build.VERSION.RELEASE)
                    put("network", currentNetworkType())
                    put("batteryUnrestricted", isIgnoringBatteryOptimizations())
                    put("hasSdCard", hasSd)
                    put("useSdCard", useSd && hasSd)
                    put("freeMb", freeMb)
                }.toString()
            } catch (_: Throwable) {
                "{}"
            }
        }

        @JavascriptInterface
        fun openOAuthLogin() {
            runOnUiThread {
                OAuthLoginDialog(
                    context = this@MainActivity,
                    onTokenCaptured = { token ->
                        if (::webView.isInitialized) {
                            val safeTok = JSONObject.quote(token)
                            webView.evaluateJavascript(
                                "window.__onOAuthComplete && window.__onOAuthComplete($safeTok);",
                                null
                            )
                        }
                    },
                    onSwitchToDeviceCode = {
                        webView.evaluateJavascript(
                            "window.__openDeviceAuth && window.__openDeviceAuth();",
                            null
                        )
                    }
                ).show()
            }
        }

        @JavascriptInterface
        fun clearOAuthCookies() {
            runOnUiThread {
                OAuthLoginDialog.clearYandexCookies()
            }
        }

        @JavascriptInterface
        fun copyToClipboard(text: String) {
            runOnUiThread {
                try {
                    val cm = getSystemService(Context.CLIPBOARD_SERVICE) as? ClipboardManager
                    cm?.setPrimaryClip(ClipData.newPlainText("YandexMusic", text))
                } catch (_: Throwable) {
                }
            }
        }

        @JavascriptInterface
        fun hapticTick(kind: String) {
            if (!hapticsEnabled) return
            runOnUiThread {
                val code = when (kind) {
                    "heavy" -> HapticFeedbackConstants.LONG_PRESS
                    "confirm" -> if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.R) {
                        HapticFeedbackConstants.CONFIRM
                    } else {
                        HapticFeedbackConstants.VIRTUAL_KEY
                    }
                    else -> HapticFeedbackConstants.CLOCK_TICK
                }
                // Respect user's MIUI / system haptic settings (no FLAG_IGNORE_GLOBAL_SETTING!)
                webView.performHapticFeedback(code)
            }
        }

        @JavascriptInterface
        fun openExternalUrl(url: String) {
            val uri = try { Uri.parse(url) } catch (_: Exception) { null } ?: return
            if (uri.scheme.equals("https", ignoreCase = true) && !uri.host.isNullOrBlank()) {
                runOnUiThread {
                    try {
                        startActivity(Intent(Intent.ACTION_VIEW, uri))
                    } catch (_: Exception) {
                    }
                }
            }
        }
    }

    override fun onDestroy() {
        if (isBound) {
            audioService?.setListener(null, false)
            unbindService(serviceConnection)
            isBound = false
        }
        bootExecutor.shutdownNow()
        super.onDestroy()
    }
}

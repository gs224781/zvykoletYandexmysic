package ru.olegu621.yandexmusic

import android.annotation.SuppressLint
import android.app.Dialog
import android.content.Context
import android.graphics.Bitmap
import android.graphics.Color
import android.graphics.Typeface
import android.graphics.drawable.GradientDrawable
import android.net.Uri
import android.os.Bundle
import android.view.Gravity
import android.view.View
import android.view.ViewGroup
import android.webkit.CookieManager
import android.webkit.WebChromeClient
import android.webkit.WebResourceRequest
import android.webkit.WebView
import android.webkit.WebViewClient
import android.widget.LinearLayout
import android.widget.ProgressBar
import android.widget.TextView
import java.util.Locale

class OAuthLoginDialog(
    context: Context,
    private val onTokenCaptured: (String) -> Unit,
    private val onSwitchToDeviceCode: (() -> Unit)? = null
) : Dialog(context, android.R.style.Theme_DeviceDefault_NoActionBar) {

    companion object {
        // Exact Yandex Music Desktop / YandexMusicMod-XLam & OpenStation OAuth credentials
        const val OAUTH_CLIENT_ID = "97fe03033fa34407ac9bcf91d5afed5b"
        const val OAUTH_REDIRECT_PREFIX = "music-application://desktop/oauth"
        const val OAUTH_AUTHORIZE_URL =
            "https://oauth.yandex.ru/authorize?response_type=token&display=popup" +
                "&scope=music%3Acontent&scope=music%3Aread&scope=music%3Awrite" +
                "&client_id=$OAUTH_CLIENT_ID" +
                "&redirect_uri=music-application%3A%2F%2Fdesktop%2Foauth" +
                "&origin=music_desktop&language=ru"

        private const val CHROME_MOBILE_UA =
            "Mozilla/5.0 (Linux; Android 13; Pixel 7) AppleWebKit/537.36 " +
                "(KHTML, like Gecko) Chrome/126.0.0.0 Mobile Safari/537.36"

        fun normalizeOAuthToken(raw: String?): String {
            var s = (raw ?: "").trim().trim('"', '\'')
            if (s.isEmpty()) return ""
            if (s.contains("access_token=")) {
                val fragOrQuery = s.substringAfter("access_token=")
                val rawTok = fragOrQuery.substringBefore("&").substringBefore("#").trim()
                s = Uri.decode(rawTok).trim()
            }
            val low = s.lowercase(Locale.US)
            if (low.startsWith("oauth ")) {
                s = s.substring(6).trim()
            } else if (low.startsWith("bearer ")) {
                s = s.substring(7).trim()
            }
            return s.trim('"', '\'').trim()
        }

        fun clearYandexCookies() {
            try {
                val cm = CookieManager.getInstance()
                cm.removeAllCookies(null)
                cm.flush()
            } catch (_: Throwable) {
            }
        }
    }

    private var captured = false
    private var webView: WebView? = null

    @SuppressLint("SetJavaScriptEnabled")
    override fun onCreate(savedInstanceState: Bundle?) {
        super.onCreate(savedInstanceState)

        val d = context.resources.displayMetrics.density
        fun dp(v: Int): Int = (v * d).toInt()

        fun makePillButton(label: String, textColor: Int, bgColor: Int, onClick: () -> Unit): TextView {
            return TextView(context).apply {
                text = label
                setTextColor(textColor)
                textSize = 13f
                typeface = Typeface.create("sans-serif-medium", Typeface.BOLD)
                setPadding(dp(12), dp(7), dp(12), dp(7))
                background = GradientDrawable().apply {
                    cornerRadius = dp(99).toFloat()
                    setColor(bgColor)
                }
                layoutParams = LinearLayout.LayoutParams(
                    ViewGroup.LayoutParams.WRAP_CONTENT,
                    ViewGroup.LayoutParams.WRAP_CONTENT
                ).apply {
                    marginStart = dp(8)
                }
                setOnClickListener { onClick() }
            }
        }

        val root = LinearLayout(context).apply {
            orientation = LinearLayout.VERTICAL
            setBackgroundColor(Color.parseColor("#06070A"))
            layoutParams = ViewGroup.LayoutParams(
                ViewGroup.LayoutParams.MATCH_PARENT,
                ViewGroup.LayoutParams.MATCH_PARENT
            )
        }

        val statusBarPx = try {
            val resId = context.resources.getIdentifier("status_bar_height", "dimen", "android")
            if (resId > 0) context.resources.getDimensionPixelSize(resId) else dp(28)
        } catch (_: Throwable) {
            dp(28)
        }
        val header = LinearLayout(context).apply {
            orientation = LinearLayout.HORIZONTAL
            gravity = Gravity.CENTER_VERTICAL
            setPadding(dp(16), statusBarPx + dp(10), dp(14), dp(12))
            setBackgroundColor(Color.parseColor("#0E1118"))
        }

        val title = TextView(context).apply {
            text = "Яндекс ID"
            setTextColor(Color.WHITE)
            textSize = 17f
            typeface = Typeface.create("sans-serif-medium", Typeface.BOLD)
            layoutParams = LinearLayout.LayoutParams(0, ViewGroup.LayoutParams.WRAP_CONTENT, 1f)
        }
        header.addView(title)

        if (onSwitchToDeviceCode != null) {
            header.addView(
                makePillButton(
                    "В браузере / Код",
                    Color.parseColor("#111111"),
                    Color.parseColor("#FED42B")
                ) {
                    dismiss()
                    onSwitchToDeviceCode.invoke()
                }
            )
        }

        header.addView(
            makePillButton(
                "✕",
                Color.WHITE,
                Color.argb(38, 255, 255, 255)
            ) { dismiss() }
        )

        root.addView(header)

        // Smooth live horizontal progress bar while Yandex Passport loads
        val progressBar = ProgressBar(
            context,
            null,
            android.R.attr.progressBarStyleHorizontal
        ).apply {
            max = 100
            progress = 15
            layoutParams = LinearLayout.LayoutParams(
                ViewGroup.LayoutParams.MATCH_PARENT,
                dp(3)
            )
        }
        root.addView(progressBar)

        val wv = WebView(context).apply {
            layoutParams = LinearLayout.LayoutParams(
                ViewGroup.LayoutParams.MATCH_PARENT,
                0,
                1f
            )
            setBackgroundColor(Color.parseColor("#06070A"))
            settings.apply {
                javaScriptEnabled = true
                domStorageEnabled = true
                databaseEnabled = true
                allowFileAccess = false
                useWideViewPort = true
                loadWithOverviewMode = true
                userAgentString = CHROME_MOBILE_UA
            }
            val cm = CookieManager.getInstance()
            cm.setAcceptCookie(true)
            cm.setAcceptThirdPartyCookies(this, true)

            webChromeClient = object : WebChromeClient() {
                override fun onProgressChanged(view: WebView?, newProgress: Int) {
                    progressBar.progress = newProgress
                    progressBar.visibility = if (newProgress >= 100) View.GONE else View.VISIBLE
                }
            }
            webViewClient = object : WebViewClient() {
                override fun shouldOverrideUrlLoading(
                    view: WebView?,
                    request: WebResourceRequest?
                ): Boolean {
                    val url = request?.url?.toString() ?: return false
                    if (checkForToken(url)) return true
                    return url.lowercase(Locale.US).startsWith(OAUTH_REDIRECT_PREFIX)
                }

                @Deprecated("Deprecated in Java")
                override fun shouldOverrideUrlLoading(view: WebView?, url: String?): Boolean {
                    if (url != null && checkForToken(url)) return true
                    return url?.lowercase(Locale.US)?.startsWith(OAUTH_REDIRECT_PREFIX) == true
                }

                override fun onPageStarted(view: WebView?, url: String?, favicon: Bitmap?) {
                    super.onPageStarted(view, url, favicon)
                    progressBar.visibility = View.VISIBLE
                    url?.let { checkForToken(it) }
                }

                override fun onPageFinished(view: WebView?, url: String?) {
                    super.onPageFinished(view, url)
                    progressBar.visibility = View.GONE
                    url?.let { checkForToken(it) }
                }

                override fun doUpdateVisitedHistory(view: WebView?, url: String?, isReload: Boolean) {
                    super.doUpdateVisitedHistory(view, url, isReload)
                    url?.let { checkForToken(it) }
                }
            }
            loadUrl(OAUTH_AUTHORIZE_URL)
        }

        webView = wv
        root.addView(wv)
        setContentView(root)
    }

    override fun onStop() {
        super.onStop()
        try {
            webView?.let { wv ->
                wv.stopLoading()
                wv.clearCache(true)
                (wv.parent as? ViewGroup)?.removeView(wv)
                wv.destroy()
            }
        } catch (_: Throwable) {
        }
        webView = null
    }

    private fun checkForToken(url: String): Boolean {
        if (captured) return true
        if (!url.contains("access_token=")) return false
        val token = normalizeOAuthToken(url)
        if (token.length > 10) {
            captured = true
            try {
                CookieManager.getInstance().flush()
            } catch (_: Throwable) {
            }
            onTokenCaptured(token)
            dismiss()
            return true
        }
        return false
    }
}

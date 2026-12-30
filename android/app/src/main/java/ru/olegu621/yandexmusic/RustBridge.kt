package ru.olegu621.yandexmusic

object RustBridge {
    init {
        System.loadLibrary("ym_liquid")
    }

    external fun nativeStartEngine(dataDir: String, musicDir: String): Int
    external fun nativeSetOAuthToken(token: String): Boolean
    external fun nativeGetPort(): Int
    external fun nativeTrimMemory()
}

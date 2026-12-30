plugins {
    id("com.android.application")
    id("org.jetbrains.kotlin.android")
}

android {
    namespace = "ru.olegu621.yandexmusic"
    compileSdk = 34

    defaultConfig {
        applicationId = "ru.olegu621.yandexmusic"
        minSdk = 26
        targetSdk = 34
        versionCode = 105
        versionName = "1.0.6-rust"

        ndk {
            abiFilters += listOf("arm64-v8a", "armeabi-v7a")
        }
    }

    signingConfigs {
        create("release") {
            val ks = rootProject.file("ym-olegu621.keystore")
            if (ks.exists()) {
                storeFile = ks
                storePassword = System.getenv("YM_KS_PASS") ?: "olegu621ym2026"
                keyAlias = "ymrust"
                keyPassword = System.getenv("YM_KS_PASS") ?: "olegu621ym2026"
            }
        }
    }

    buildTypes {
        release {
            isMinifyEnabled = false
            isShrinkResources = false
            val ks = rootProject.file("ym-olegu621.keystore")
            signingConfig = if (ks.exists()) {
                signingConfigs.getByName("release")
            } else {
                signingConfigs.getByName("debug")
            }
            proguardFiles(
                getDefaultProguardFile("proguard-android-optimize.txt"),
                "proguard-rules.pro"
            )
        }
        debug {
            isMinifyEnabled = false
        }
    }

    compileOptions {
        sourceCompatibility = JavaVersion.VERSION_17
        targetCompatibility = JavaVersion.VERSION_17
    }

    kotlinOptions {
        jvmTarget = "17"
    }

    packaging {
        jniLibs {
            useLegacyPackaging = true
        }
    }
}

dependencies {
    implementation("androidx.core:core-ktx:1.13.1")
    implementation("androidx.appcompat:appcompat:1.7.0")
    implementation("androidx.media:media:1.7.0")
    implementation("androidx.webkit:webkit:1.12.1")
}

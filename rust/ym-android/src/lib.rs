use jni::objects::{JClass, JString};
use jni::sys::{jboolean, jint, JNI_FALSE, JNI_TRUE};
use jni::JNIEnv;
use std::path::PathBuf;
use std::sync::{Arc, OnceLock};
use tokio::runtime::Runtime;
use ym_core::server::AppState;

struct AndroidEngine {
    runtime: Runtime,
    port: u16,
    state: Arc<AppState>,
}

static ENGINE: OnceLock<AndroidEngine> = OnceLock::new();

#[no_mangle]
pub extern "system" fn Java_ru_olegu621_yandexmusic_RustBridge_nativeStartEngine(
    mut env: JNIEnv,
    _class: JClass,
    data_dir: JString,
    music_dir: JString,
) -> jint {
    android_logger::init_once(
        android_logger::Config::default()
            .with_max_level(log::LevelFilter::Info)
            .with_tag("YandexMusicRust"),
    );

    if let Some(existing) = ENGINE.get() {
        return existing.port as jint;
    }

    let data_str: String = match env.get_string(&data_dir) {
        Ok(s) => s.into(),
        Err(_) => return -1,
    };
    let music_str: String = match env.get_string(&music_dir) {
        Ok(s) => s.into(),
        Err(_) => return -2,
    };

    let rt = match tokio::runtime::Builder::new_multi_thread()
        .worker_threads(2)
        .max_blocking_threads(4)
        .thread_stack_size(512 * 1024)
        .thread_name("ym-rust")
        .enable_all()
        .build()
    {
        Ok(r) => r,
        Err(e) => {
            log::error!("Failed to build Tokio runtime: {}", e);
            return -3;
        }
    };

    let handle = match rt.block_on(ym_core::start_engine(
        PathBuf::from(data_str),
        PathBuf::from(music_str),
        0,
    )) {
        Ok(h) => h,
        Err(e) => {
            log::error!("Failed to start Rust engine: {}", e);
            return -4;
        }
    };

    let port = handle.port;
    log::info!("Yandex Music Rust engine listening on 127.0.0.1:{}", port);

    let _ = ENGINE.set(AndroidEngine {
        runtime: rt,
        port,
        state: handle.state,
    });

    port as jint
}

#[no_mangle]
pub extern "system" fn Java_ru_olegu621_yandexmusic_RustBridge_nativeSetOAuthToken(
    mut env: JNIEnv,
    _class: JClass,
    token: JString,
) -> jboolean {
    let Some(engine) = ENGINE.get() else {
        return JNI_FALSE;
    };
    let tok_str: String = match env.get_string(&token) {
        Ok(s) => s.into(),
        Err(_) => return JNI_FALSE,
    };
    let state = engine.state.clone();
    let ok = engine
        .runtime
        .block_on(async move { state.authenticate_with_token(&tok_str).await.is_ok() });
    if ok {
        JNI_TRUE
    } else {
        JNI_FALSE
    }
}

#[no_mangle]
pub extern "system" fn Java_ru_olegu621_yandexmusic_RustBridge_nativeGetPort(
    _env: JNIEnv,
    _class: JClass,
) -> jint {
    ENGINE.get().map(|e| e.port as jint).unwrap_or(0)
}

#[no_mangle]
pub extern "system" fn Java_ru_olegu621_yandexmusic_RustBridge_nativeTrimMemory(
    _env: JNIEnv,
    _class: JClass,
) {
    if let Some(engine) = ENGINE.get() {
        let state = engine.state.clone();
        engine.runtime.spawn(async move {
            state.trim_ram_caches().await;
        });
    }
}

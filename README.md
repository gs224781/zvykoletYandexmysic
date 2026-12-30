# Звуколёт · Rust + Liquid Glass

Кастомный Android-клиент **Звуколёта** с нативным ядром на **Rust** (`arm64-v8a` + `armeabi-v7a`) и дизайном **Apple Liquid Glass** с математическим просчётом оптической рефракции по краям стекла.

> Автор: **[Olegu621](https://github.com/Olegu621)** я только доработал починил много чего а также оптимизировал под слабое железо · Скачать готовый APK можно в разделе [**Releases**](https://github.com/Olegu621/yandex-music-liquid-rust/releases/latest).

## Особенности

- **Оптический Liquid Glass без обводки**:
  - Процедурная SDF-карта нормалей закруглённой линзы (`feImage` + `feDisplacementMap`): центр стекла чистый (`blur 1.0px`, затемнение `30%`), а по краям (`scale 39`) фон физически преломляется.
  - Сферическая купольная линза по всей площади кнопок плеера и мягкая светящаяся глоу-точка за центральной сквиркл-кнопкой Play/Pause в динамическом цвете обложки.
  - Калибровка стекла доступна в Настройках.
- **Привычный UX Звуколёта**:
  - Главная с полноэкранным само-переливающимся кольцом **«Моя волна»**, шторкой «Настроить» (настроение/характер) и строкой `Далее будут: ...`.
  - «Для вас», «Новые релизы», «Чарт», «Обзор / Поиск», «Коллекция» с локальным поиском внутри «Мне нравится» и без раздела «Дети».
  - Полноэкранный плеер с атмосферным фоном в цветах обложки, bokeh-частицами, вертикальным бегунком прогресса, скоростью `0.75x–2x`, синхронным караоке-текстом и очередью.
- **Нативное Rust-ядро (`rust/ym-core` + `rust/ym-android`)**:
  - Клиент музыкального API (`reqwest` + `rustls`), встроенный вход через OAuth (Яндекс ID) WebView и вход по OAuth-токену.
  - Потоковое AES-128-CTR декодирование (`encraw`) и локальный HTTP-прокси с поддержкой `Range 206` (включая Lossless FLAC / 320 kbps согласно правам аккаунта).
  - Офлайн-загрузчик треков, альбомов и плейлистов с ID3v2-тегами и обложками.
  - Синхронизированные тексты песен (включая русский и английский).
  - Динамическое извлечение цветовой палитры обложек в Rust (`image`).
  - Фоновый Android `AudioPlaybackService` с `MediaSession`, управлением на экране блокировки, Bluetooth, скоростью воспроизведения (`PlaybackParams`) и 5-полосным аппаратным эквалайзером.

## Структура проекта

```text
├── rust/
│   ├── ym-core/       # Ядро: Yandex API, AES-128-CTR прокси, Musixmatch, палитра, загрузчик, Axum сервер
│   ├── ym-android/    # JNI-библиотека cdylib -> libym_liquid.so (arm64-v8a / armeabi-v7a)
│   └── ym-desktop/    # Локальный предпросмотр для отладки UI и API
├── ui/                # Liquid Glass фронтенд (встраивается прямо в Rust-бинарник)
├── android/           # Android Gradle-проект (Kotlin shell, MediaSession, OAuth WebView, Equalizer)
└── scripts/
    └── build-apk.ps1  # Сборка Rust NDK + подписанный Release APK
```

## Сборка из исходников

### Требования
- Rust (`rustup target add aarch64-linux-android armv7-linux-androideabi`)
- Android SDK (API 34) + Android NDK 26+
- JDK 17 + Gradle 8.9

### Локальный запуск предпросмотра (Windows / Linux / macOS)
```bash
cargo run -p ym-desktop
# Открой http://127.0.0.1:18473
```

### Сборка Android APK
1. Скопируй `.cargo/config.toml.example` в `.cargo/config.toml` и укажи путь к своему Android NDK.
2. Запусти:
```powershell
powershell -ExecutionPolicy Bypass -File .\scripts\build-apk.ps1
```
Готовый APK появится в корне проекта: `YandexMusic-Rust-LiquidGlass.apk`.

## Лицензия

[MIT](LICENSE) © 2026 [Olegu621](https://github.com/Olegu621)

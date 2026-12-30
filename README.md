<div align="center">

<img src="assets/release-v1.0.7.gif" alt="Звуколёт v1.0.7 · исправленная логика" width="100%" />

<br>

# Звуколёт · Rust + Liquid Glass

**Кастомный Android-клиент Звуколёта с нативным ядром на Rust и дизайном Apple Liquid Glass**
с математическим просчётом оптической рефракции по краям стекла.

[![Rust](https://img.shields.io/badge/Rust-000000?style=for-the-badge&logo=rust&logoColor=white)](https://www.rust-lang.org/)
[![Android](https://img.shields.io/badge/Android-3DDC84?style=for-the-badge&logo=android&logoColor=white)](https://developer.android.com/)
[![Kotlin](https://img.shields.io/badge/Kotlin-7F52FF?style=for-the-badge&logo=kotlin&logoColor=white)](https://kotlinlang.org/)
[![Liquid Glass](https://img.shields.io/badge/Liquid%20Glass-ff4778?style=for-the-badge)](ui/)
[![License: MIT](https://img.shields.io/badge/License-MIT-fed42b?style=for-the-badge&logo=license&logoColor=black)](LICENSE)

<br>

[⬇️ **Скачать APK v1.0.7**](https://drive.google.com/file/d/1DwKI7mfRUgP-lWjSRlvewzKImWPIMGjB/view?usp=sharing)  ·  [📦 Архив кода](https://drive.google.com/file/d/1vc0DcKJW8pl5G0gAnJdGGx5zSR6s-OEV/view?usp=sharing)  ·  [📋 Что нового](CHANGELOG.md)

<br>

| 🦀 Нативное Rust-ядро | 🪟 Оптический Liquid Glass | 📱 Для слабого железа |
| :---: | :---: | :---: |
| `arm64-v8a` + `armeabi-v7a` | SDF-линзы и рефракция | Оптимизации и стабильность |

</div>

<img src="assets/waveform.gif" alt="Лента воспроизведения" width="100%" />

> **Автор оригинала:** **[Olegu621](https://github.com/Olegu621)** · доработки, исправления, обложки, тексты и оптимизация под слабое железо — **[gs224781](https://github.com/gs224781)**.

## ✨ Особенности

### 🪟 Оптический Liquid Glass без обводки

- Процедурная SDF-карта нормалей закруглённой линзы (`feImage` + `feDisplacementMap`): центр стекла чистый (`blur 1.0px`, затемнение `30%`), а по краям (`scale 39`) фон физически преломляется.
- Сферическая купольная линза по всей площади кнопок плеера и мягкая светящаяся глоу-точка за центральной сквиркл-кнопкой Play/Pause в динамическом цвете обложки.
- Калибровка стекла доступна в Настройках.

### 🎧 Привычный UX Звуколёта

- Главная с полноэкранным само-переливающимся кольцом **«Моя волна»**, шторкой «Настроить» (настроение/характер) и строкой `Далее будут: ...`.
- «Для вас», «Новые релизы», «Чарт», «Обзор / Поиск», «Коллекция» с локальным поиском внутри «Мне нравится» и без раздела «Дети».
- Полноэкранный плеер с атмосферным фоном в цветах обложки, bokeh-частицами, вертикальным бегунком прогресса, скоростью `0.75x–2x`, синхронным караоке-текстом и очередью.

### 🦀 Нативное Rust-ядро

- Клиент музыкального API (`reqwest` + `rustls`), вход через OAuth (Яндекс ID) в WebView и вход по OAuth-токену.
- Потоковое AES-128-CTR декодирование (`encraw`) и локальный HTTP-прокси с поддержкой `Range 206` (включая Lossless FLAC / 320 kbps согласно правам аккаунта).
- Офлайн-загрузчик треков, альбомов и плейлистов с ID3v2-тегами и обложками.
- Синхронизированные тексты песен (включая русский и английский).
- Динамическое извлечение цветовой палитры обложек в Rust (`image`).
- Фоновый Android `AudioPlaybackService` с `MediaSession`, управлением на экране блокировки, Bluetooth, скоростью воспроизведения (`PlaybackParams`) и 5-полосным аппаратным эквалайзером.

## 🧱 Архитектура по стекам

<details open>
<summary><b>Разложено по слоям, чтобы не лагало</b></summary>

| Слой | Каталог | Ответственность |
| :---: | :--- | :--- |
| **1. UI / Liquid Glass** | `ui/` | `index.html`, `styles.css`, `app.js`, `shader.js` — SDF-линзы, рефракция, анимации, экраны плеера |
| **2. Главный поток / JS↔Rust** | `rust/ym-android/src/lib.rs` | JNI-мост `cdylib`, передача команд и событий без блокировки UI |
| **3. Нативное ядро** | `rust/ym-core/src/` | `yandex_api.rs` (API), `crypto.rs` (AES-128-CTR), `server.rs` (axum + Range 206), `storage.rs`, `downloader.rs`, `musixmatch.rs`, `palette.rs`, `models.rs` |
| **4. Android-оболочка** | `android/app/src/main/` | Kotlin: `MainActivity`, `AudioPlaybackService` (`MediaSession`), `OAuthLoginDialog`, `RustBridge` |
| **5. Предпросмотр** | `rust/ym-desktop/` | Локальный запуск UI и отладка API без Android |

Тяжёлые задачи (сетевые запросы, расшифровка, загрузки, расчёт палитр) вынесены в Rust и не блокируют отрисовку интерфейса.

</details>

<div align="center">

<img src="assets/orb.gif" alt="Liquid Glass плеер" width="200" />

</div>

## ⬇️ Скачать и установить

- **APK (последняя версия, v1.0.7 · исправленная логика):** [**Звуколёт.apk**](https://drive.google.com/file/d/1DwKI7mfRUgP-lWjSRlvewzKImWPIMGjB/view?usp=sharing) — 7 817 569 байт · [релиз v1.0.7](https://github.com/gs224781/zvykoletYandexmysic/releases/tag/v1.0.7)
- **Полный архив кода (последнее состояние):** [**Звуколёт-полный.zip**](https://drive.google.com/file/d/1vc0DcKJW8pl5G0gAnJdGGx5zSR6s-OEV/view?usp=sharing) — 6 153 365 байт
- **Что изменилось:** [CHANGELOG.md](CHANGELOG.md)

1. Скачайте `Звуколёт.apk` по ссылке выше.
2. На Android включите **«Установка из неизвестных источников»** для браузера/файлового менеджера.
3. Откройте APK, установите и войдите через Яндекс ID или OAuth-токен.

<details>
<summary><b>🛠 Сборка из исходников</b></summary>

#### Требования

- Rust (`rustup target add aarch64-linux-android armv7-linux-androideabi`)
- Android SDK (API 34) + Android NDK 26+
- JDK 17 + Gradle 8.9

#### Локальный запуск предпросмотра (Windows / Linux / macOS)

```bash
cargo run -p ym-desktop
# Открой http://127.0.0.1:18473
```

#### Сборка Android APK

1. Скопируйте `.cargo/config.toml.example` в `.cargo/config.toml` и укажите путь к вашему Android NDK.
2. Запустите:

```powershell
powershell -ExecutionPolicy Bypass -File .\scripts\build-apk.ps1
```

Готовый подписанный APK (`Звуколёт.apk`) появится в `android/app/build/outputs/apk/release/` — для публикации прикрепляйте его как **ассет релиза**, а не в код репозитория (см. [промт релиза](docs/промт-для-агента-релиз.md)).

#### Анимированные изображения README

Все баннеры — лёгкие зацикленные GIF (< 2 МБ каждый), генерируются скриптом:

```bash
python3 scripts/make-animated-assets.py
```

</details>

## 📂 Структура проекта

```text
├── assets/            # Анимированные GIF-баннеры, эквалайзер и стеклянная сфера
├── docs/              # Промт для GitHub-агента по публикации релиза
├── rust/
│   ├── ym-core/       # Ядро: Yandex API, AES-128-CTR прокси, Musixmatch, палитра, загрузчик, Axum сервер
│   ├── ym-android/    # JNI-библиотека cdylib -> libym_liquid.so (arm64-v8a / armeabi-v7a)
│   └── ym-desktop/    # Локальный предпросмотр для отладки UI и API
├── ui/                # Liquid Glass фронтенд (встраивается прямо в Rust-бинарник)
├── android/           # Android Gradle-проект (Kotlin shell, MediaSession, OAuth WebView, Equalizer)
└── scripts/
    ├── build-apk.ps1          # Сборка Rust NDK + подписанный Release APK
    └── make-animated-assets.py # Генерация анимированных GIF для GitHub
```

## 📄 Лицензия и релизный промт

- [MIT](LICENSE) © 2026 [Olegu621](https://github.com/Olegu621)

---

<div align="center">

⭐ Если проект понравился — поставьте звезду или сообщите о проблеме в [Issues](https://github.com/gs224781/zvykoletYandexmysic/issues)

<img src="assets/waveform.gif" alt="Анимированная волна" width="60%" />

</div>

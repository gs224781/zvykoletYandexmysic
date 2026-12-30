<div align="center">

<img src="https://raw.githubusercontent.com/gs224781/zvykoletYandexmysic/main/assets/release-v1.0.8.gif" alt="Звуколёт v1.0.8" width="100%" />

<br>

[![Version](https://img.shields.io/badge/Версия-v1.0.8-ff4778?style=for-the-badge)](https://github.com/gs224781/zvykoletYandexmysic/releases/tag/v1.0.8)
[![Rust](https://img.shields.io/badge/Rust-core-000000?style=for-the-badge&logo=rust&logoColor=white)](https://github.com/gs224781/zvykoletYandexmysic/tree/main/rust)
[![Liquid Glass](https://img.shields.io/badge/Liquid%20Glass-UI-a855f7?style=for-the-badge)](https://github.com/gs224781/zvykoletYandexmysic/tree/main/ui)
[![Android](https://img.shields.io/badge/Android-arm64%20%2B%20armv7-3DDC84?style=for-the-badge&logo=android&logoColor=white)](https://github.com/gs224781/zvykoletYandexmysic/tree/main/android)

# 🎧 Звуколёт v1.0.8

**Обновление с исправленной логикой работы приложения**

[⬇️ **Скачать APK**](https://drive.google.com/file/d/1DwKI7mfRUgP-lWjSRlvewzKImWPIMGjB/view?usp=sharing)  ·  [📦 **Архив кода**](https://drive.google.com/file/d/1vc0DcKJW8pl5G0gAnJdGGx5zSR6s-OEV/view?usp=sharing)  ·  [📋 **Все изменения**](https://github.com/gs224781/zvykoletYandexmysic/blob/main/CHANGELOG.md)

</div>

---

## ✨ Что нового в v1.0.8

- **Обновлённая сборка 1.0.6 с исправленной логикой** — подписанный `Звуколёт.apk`. Тег релиза — `v1.0.8`: GitHub навсегда запретил повторно использовать теги `v1.0.6` и `v1.0.7` ранее опубликованных immutable-релизов.
- **Исходный код в этом же релизе** — архив `Звуколёт-полный.zip` прикреплён ассетом рядом с APK: один релиз — и приложение, и его исходники.
- Обновлён полный архив исходников `Звуколёт-полный.zip` (6 153 365 байт) — последнее состояние кода, соответствующее этой сборке.
- Сохранена архитектура по стекам: интерфейс **Liquid Glass** (`ui/`) → **JNI** (`rust/ym-android`) → **нативное Rust-ядро** (`rust/ym-core`) → **Android-оболочка** (`android/`). Тяжёлые задачи не блокируют UI, приложение не лагает на слабом железе.

## 🧩 Уже в приложении

- 🪟 **Оптический Liquid Glass**: SDF-линзы, физическая рефракция по краям, калибровка стекла в Настройках.
- 🎵 **Узнаваемый Звуколёт**: «Моя волна», «Для вас», «Новые релизы», «Чарт», «Обзор / Поиск», «Коллекция».
- ▶️ **Плеер**: атмосферный фон по палитре обложки, bokeh, вертикальный прогресс, скорость `0.75x–2x`, караоке-текст, очередь.
- 🦀 **Rust-ядро**: API Яндекс.Музыки, OAuth, AES-128-CTR (`encraw`), прокси с `Range 206` (Lossless / 320 kbps по правам аккаунта), офлайн-загрузчик с ID3v2 и обложками, синхронные тексты песен.
- 📱 **Фоновое воспроизведение**: `MediaSession`, экран блокировки, Bluetooth, 5-полосный эквалайзер.

## ⬇️ Установка

1. Скачайте **[Звуколёт.apk](https://drive.google.com/file/d/1DwKI7mfRUgP-lWjSRlvewzKImWPIMGjB/view?usp=sharing)** (7,8 МБ). Если Drive попросит подтвердить скачивание «непросканированного файла» — нажмите **«Скачать всё равно»**.
2. На Android включите **«Установка из неизвестных источников»**.
3. Установите APK поверх предыдущей версии (подпись та же) и войдите через Яндекс ID или OAuth-токен.

> Исходники: **[Звуколёт-полный.zip](https://drive.google.com/file/d/1vc0DcKJW8pl5G0gAnJdGGx5zSR6s-OEV/view?usp=sharing)** · [репозиторий на GitHub](https://github.com/gs224781/zvykoletYandexmysic)

---

<div align="center">

<img src="https://raw.githubusercontent.com/gs224781/zvykoletYandexmysic/main/assets/waveform.gif" alt="Анимированная волна" width="60%" />

Автор оригинала: **[Olegu621](https://github.com/Olegu621)** · доработки и оптимизация: **[gs224781](https://github.com/gs224781)**

</div>

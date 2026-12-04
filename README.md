# File Converter

Кроссплатформенный (Windows, Linux, Android) конвертер файлов.
Flutter + Dart (UI, приложение) · Rust (Conversion Core) · flutter_rust_bridge · SQLite/Drift.

## Соответствие архитектуре

| Слой (диаграмма)        | Где в репозитории |
|-------------------------|-------------------|
| Presentation (Dart) | `apps/converter_app` |
| Preview Cache | `packages/converter_preview` (+ `ConverterCore::thumbnail` в Rust) |
| Application: Task Manager, Queue, Worker Pool, Batch, Validation | `packages/converter_tasks` |
| Conversion Core (Rust)  | `crates/converter_core`: `format/` (Registry, Detector), `planner.rs`, `request.rs`, `converter.rs` |
| Engine Adapter Layer    | `crates/converter_core/src/engine/` (API + `EngineRegistry`), `engine/external/`: FFmpeg, libvips, 7-Zip, PDF-инструменты; `engine/builtin/`: text, jpeg→pdf |
| Platform Abstraction    | Rust: `crates/converter_core/src/platform`; Dart: `packages/converter_platform` |
| Storage Layer           | `packages/converter_storage` (Drift: задачи/история, метаданные файлов, кэш, миниатюры) |
| Логирование             | Rust: `converter_core/src/logging.rs` (tracing → callback), Dart: `packages/converter_logging`; логи Rust попадают в общий Dart-пайплайн |
| Мост Rust ↔ Dart        | `crates/converter_bridge` (+ `flutter_rust_bridge.yaml`), Dart-фасад: `packages/converter_bridge` |

## Структура

```
Cargo.toml, rust-toolchain.toml          Rust workspace
pubspec.yaml                             Dart workspace (pub workspaces)
flutter_rust_bridge.yaml                 конфиг кодогенерации
crates/converter_core                    ядро (без зависимости от Flutter, тестируется отдельно)
crates/converter_bridge                  FRB API: api/core_api.rs, api/types.rs (DTO)
packages/converter_{logging,platform,storage,bridge,tasks,preview}
apps/converter_app
scripts/                                 bootstrap / codegen (sh + ps1)
```

## Быстрый старт

Нужны: Rust (rustup), Flutter ≥ 3.29.

```bash
./scripts/bootstrap.sh        # Windows: .\scripts\bootstrap.ps1 (шаг cargokit — вручную, см. setup_native.sh)
```

Скрипт ставит `flutter_rust_bridge_codegen 2.11.1`, делает `flutter create`, `flutter pub get`,
подключает сборку Rust (`scripts/setup_native.sh`), запускает кодоген FRB и Drift и гоняет `cargo test`.
Дальше: `cd apps/converter_app && flutter run -d linux`.

После изменения Rust-API или Drift-таблиц: `./scripts/codegen.sh`.

## Внешние утилиты (движки)

Движки FFmpeg, libvips, 7-Zip и PDF находят утилиты в `PATH` (и в каталоге `engines/` рядом с приложением).
Если утилиты нет, движок показывается как *unavailable* с подсказкой; кнопка **Re-scan tools** на главном экране перечитывает `PATH`.

| Движок | Что умеет | Утилиты (Arch / Debian / Windows) |
|---|---|---|
| FFmpeg | аудио↔аудио (mp3, wav, flac, ogg, m4a, aac), видео↔видео (mp4, mkv, webm, avi, mov), видео→аудио, сжатие, превью кадра | `ffmpeg` (+`ffprobe` для процентов прогресса) — `pacman -S ffmpeg` / `apt install ffmpeg` / `winget install ffmpeg` |
| libvips | png, jpeg, webp, tiff, gif, heic/avif, svg/bmp (на вход) — набор определяется по `vips -l`; сжатие, превью | `libvips` — `pacman -S libvips` / `apt install libvips-tools` |
| 7-Zip | zip↔7z, zip↔tar, 7z↔tar, tar↔gz | `7zz`/`7z`/`7za` — `pacman -S 7zip` / `apt install 7zip` |
| PDF tools | pdf→png/jpeg/txt; операции `extract_pages`, `rotate`, `merge`, `optimize`, `compress`; превью | `qpdf`, `poppler` (`pdftoppm`, `pdftotext`), `ghostscript` |
| LibreOffice | doc/docx/odt/rtf/txt/html ↔ друг в друга, →pdf/epub/png; xls/xlsx/ods/csv; ppt/pptx/odp; превью офисных файлов | `libreoffice-fresh` / `libreoffice` / установщик (ищется и в `Program Files`) |
| Pandoc | md, html, docx, odt, epub, rtf, tex, rst, txt (набор читается из `pandoc --list-*-formats`) | `pandoc-cli` / `pandoc` / `winget install pandoc` |
| PDFium | pdf→png (любая страница, dpi/max_size), pdf→txt, превью; **без внешних процессов, работает на Android** | `libpdfium.so` / `pdfium.dll` из [pdfium-binaries](https://github.com/bblanchon/pdfium-binaries) |
| builtin: image | png, jpeg, gif, webp, bmp, tiff на чистом Rust (запасной вариант, когда нет libvips / на Android); сжатие jpeg/png, превью | — |
| builtin: office-text | docx/odt/pptx/odp/epub→txt, xlsx→csv на чистом Rust (без LibreOffice, в том числе на Android) | — |
| builtin: text, jpeg→pdf | txt↔md, txt→html, jpeg→pdf без перекодирования | — |

**Android:** запуск внешних утилит там недоступен, поэтому FFmpeg, libvips, 7-Zip, PDF tools, LibreOffice и Pandoc будут *unavailable*.
Работают альтернативные обработчики без процессов: встроенные `image` и `office-text` (чистый Rust) и **PDFium** (нативная библиотека,
кладётся как `android/app/src/main/jniLibs/<abi>/libpdfium.so`). Для видео/аудио на Android нужен нативный FFmpeg (например, ffmpeg-kit) — отдельный шаг.

### PDFium: где взять и куда положить

Скачайте архив под свою платформу (`pdfium-linux-x64.tgz`, `pdfium-win-x64.zip`, `pdfium-android-arm64.tgz`) и возьмите `lib/libpdfium.so` (Windows: `bin/pdfium.dll`).
Путь поиска: переменная `PDFIUM_LIB` → `engines/` рядом с приложением → `<каталог данных приложения>/libs/` → системный загрузчик.
Для разработки на Linux: `export PDFIUM_LIB=/путь/к/libpdfium.so` перед `flutter run`. Библиотека в репозиторий не входит.

### Опции движков (поле `options` запроса, `key=value`)

* FFmpeg: `audio_bitrate` (`192k`), `sample_rate`, `video_crf` (0–63), `preset`, `max_height`.
* libvips: `quality` (1–100), `compression` (0–9, png), `max_size` (длинная сторона, px), `keep_metadata=true`.
* 7-Zip: `level` (0–9).
* PDF → картинка: `page`, `dpi`, `quality`; PDF → txt: `page`, `layout=false`.
* PDF-операции: цель = `pdf`, `operation=<имя>`: `extract_pages` (`pages=1-3,5`), `rotate` (`angle=90`, `pages`),
  `merge` (`extra_inputs` — пути по одному в строке), `optimize`, `compress` (`quality=screen|ebook|printer|prepress`).
* jpeg→pdf: `dpi`.

Пример на экране **Tasks**: файл `a.pdf`, формат `pdf`, опции `operation=rotate,angle=90`.

## Главный экран

Все основные действия на одном экране: **1. Files** (кнопка «Add files…» открывает системное окно выбора, можно несколько файлов; у каждого превью, формат и размер) →
**2. What to do** (Convert: список форматов, в которые можно перевести *все* выбранные файлы; или Compress) →
**3. Options** (пресет качества, сохранять ли метаданные, «рядом с оригиналом» или в выбранную папку) → кнопка запуска.
После запуска там же виден прогресс по каждому файлу, отмена, повтор неудачных и «New conversion». Раздел «Tools and engines» внизу показывает установленные движки.
Экран **Tasks** — вся очередь и история. Логика экрана вынесена в `lib/application/converter_controller.dart` и покрыта тестами.
**Android:** приложению нельзя писать в произвольные папки (а приватный каталог пользователь не видит), поэтому результат
конвертируется в приватную папку, а по завершении копируется в `Download/FileConverter` через MediaStore (Android 10+, без разрешений;
нативная часть — `MainActivity.kt`, ставится `scripts/patch_android_exporter.sh`). Кнопка «Save to Downloads» повторяет экспорт.
Диалоги выбора файлов — плагин `file_picker`; на Linux нужен `zenity` или `kdialog` (`sudo pacman -S zenity`).

## Превью и сжатие

* **Thumbnail Generator** (ядро): `ConverterCore::thumbnail` — первая страница PDF/документа, кадр видео, уменьшенная картинка. Движки пробуются от дешёвого к дорогому
  (libvips → встроенный image → …; PDFium → Poppler; LibreOffice — в последнюю очередь), результат — `.jpg` для фото/видео и `.png` для остального.
* **Preview Cache** (`packages/converter_preview`): файл на диске + индекс в таблице `Thumbnails`; проверка по времени изменения, общий запрос для одинаковых превью,
  ограничение параллелизма, «отрицательный» кэш на сутки для неподдерживаемых файлов, `prune()` по размеру (по умолчанию 200 МБ). Пример: `previews.thumbnailFor(path, size: 96)`.
* **Quality Presets**: `options['quality_preset'] = maximum | high | balanced | small | tiny`. Ядро разворачивает пресет под категорию целевого формата
  (изображения: quality/max_size/metadata; видео: CRF/высота/битрейт; аудио: битрейт; PDF: режим Ghostscript). Явные опции всегда сильнее пресета. Список: `engine.presets`.
* **Compression Manager** (`packages/converter_tasks`): сжатие с сохранением формата через операцию `operation=compress`
  (libvips/встроенный image — jpeg, png, webp…; FFmpeg — видео и аудио; Ghostscript — PDF). Имена `<имя>-compressed.<ext>`, отчёт об экономии, результат, который
  получился больше оригинала, удаляется (`no_gain`).
* **Metadata Preservation**: опция `metadata=keep|strip` (по умолчанию `keep`). Изображения: при `strip` сначала применяется EXIF-ориентация к пикселям (`vips autorot`),
  иначе портретные фото «ложатся набок»; аудио: обложка и теги сохраняются (ID3v2.3), при `strip` удаляются; видео: `-map_metadata -1`.
  Встроенный image-движок метаданные не сохраняет (предупреждение в результате).

## Документы

* Новые форматы: `doc`, `xls`, `ppt` (определяются по OLE-контейнеру и именам потоков), `tex`, `rst`.
* Планировщик сам выбирает движок: Pandoc дешевле для разметки (md/html/docx/odt/epub), LibreOffice — для офисных форматов и PDF; `preferred_engine` в `PlannerOptions` меняет выбор.
* LibreOffice запускается с отдельным профилем на каждую конвертацию (параллельные задачи не блокируют друг друга); первый запуск занимает несколько секунд.

## Task Management (`packages/converter_tasks`)

* **TaskManager** — очередь (приоритет, затем FIFO), состояние хранится в SQLite, поэтому очередь переживает перезапуск.
* **WorkerPool** — не более N одновременных конвертаций (по умолчанию `CPU/2`, 1–4); `pause()` / `resume()`.
* **Progress** — поток `TaskManager.events` (плавный) + запись в БД не чаще 4 раз/с; агрегат по пакету — `BatchSummary`.
* **Cancellation** — для задач в очереди, ожидающих повтора и выполняющихся (отмена доходит до Rust и убивает процесс утилиты).
* **Error recovery** — `RetryPolicy`: повтор с экспоненциальной паузой для `io`/`platform`/`engine_failed`;
  после падения движка следующая попытка идёт по маршруту без него (если планировщик находит другой);
  неповторяемые ошибки (`no_route`, `invalid_request`, …) завершают задачу сразу; прерванные падением приложения задачи возвращаются в очередь при старте.
* **BatchManager** — одна задача на файл, уникальные имена результатов (`photo.png`, `photo (1).png`), отчёт об отклонённых файлах,
  `failFast`, `cancel`, `retryFailed`.

Тесты (не требуют Rust): `cd packages/converter_tasks && flutter test`.

## ⚠️ Состояние проверки

Rust-ядро, мост и приложение собираются и запускаются у автора проекта. Код шагов 2–3 (движки, Task Management, превью, документы)
писался без возможности компиляции в моей среде — после обновления выполните `./scripts/codegen.sh`, `cargo test --workspace`,
`flutter analyze`, `flutter test` в `packages/converter_storage` и `packages/converter_tasks` и пришлите вывод, если что-то упадёт.

Известные ограничения: PDF→картинки конвертирует одну страницу (PDFium и Poppler); у LibreOffice превью рисуется в «родном» размере документа; зашифрованные архивы не поддерживаются;
`gz` — это одиночный gzip-файл (в первую очередь для `tar.gz`); имя файла в `.zip` не перекодируется.

## Что реализовано

- **Monorepo**: Cargo workspace + Dart pub workspace, скрипты, CI (`.github/workflows/ci.yml`).
- **Platform Adapter** (Rust): трейт `PlatformAdapter` — temp-каталоги, перемещение файлов, поиск исполняемых файлов (`bin_dirs` → `PATH`),
  запуск процессов с таймаутом и отменой; на Android запуск процессов отключён (там — native libs через FFI). Dart: `IoPlatformAdapter` (path_provider).
- **Logging**: `tracing` (stderr / файл / callback) + Dart `LogService` с sink'ами (консоль, файл с ротацией, память).
- **Format Registry**: ~40 встроенных форматов, поиск по id / расширению / MIME, `resolve()`.
- **Format Detector**: сигнатуры, контейнеры ZIP (docx/xlsx/pptx/odt/ods/odp/epub), текстовые эвристики, fallback на расширение, уровень уверенности.
- **Engine API**: трейт `ConversionEngine` (`capabilities`, `availability`, `convert` с прогрессом и отменой), `EngineRegistry`.
  Встроенный `TextEngine` (txt↔md, txt→html) — для проверки цепочки целиком.
- **Conversion Planner**: поиск самого дешёвого маршрута по графу (многошаговый, учёт lossy, исключённых/предпочтительного движка, `max_steps`), `reachable_targets`.
- **Conversion Request / Result**: валидация, статусы, шаги, ошибки с кодами.
- **ConverterCore**: исполнение плана с временными файлами, масштабированием прогресса, атомарным перемещением результата.
- **SQLite + Drift**: таблицы `conversion_tasks` (очередь + история), `file_metadata_entries`, `cache_entries`, `thumbnails`; DAO; восстановление после падения.
- **Bridge**: `init_logging` / `init_core` / `detect_format` / `plan_conversion` / `convert` (stream событий) / `cancel_conversion`.

## Дальше

Нативный FFmpeg для Android (ffmpeg-kit), PDF в несколько изображений (zip) и разбиение PDF на страницы, ImageMagick,
нормальный UI: выбор файлов, drag & drop, галерея превью, настройки, история.

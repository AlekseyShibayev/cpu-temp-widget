# Архитектура

Справочное описание текущей архитектуры проекта. Поведенческие требования находятся в capability-спеках `openspec/specs/`.

- `Cargo.toml`, `Cargo.lock`, `src/main.rs` — приложение X11 на `x11rb` без GTK и Python: окно виджета, настройки, меню, drag, автозапуск, локализация ru/en, software-рендеринг через `ab_glyph` в ARGB/RGB canvas, single-instance lock.
- `src/core.rs` — чистая логика: поиск/чтение датчиков, конфиг, autostart, геометрия, локаль; unit-тесты в `#[cfg(test)]`.
- `src/gfx.rs` — программный растеризатор (скругления, текст, цвета) и загрузка системных шрифтов из `/usr/share/fonts` (DejaVu/Noto/Liberation/Ubuntu/Free).
- `icons/`, `packaging/health-widget.desktop.in`, `Makefile` — установка `health-widget` в `~/.local/bin`, desktop-файл и иконка.
- Зависимости: `x11rb` (XCB-протокол, randr), `ab_glyph`, `serde`/`serde_json`, `libc`. Бинарник статически содержит Rust-код и линкуется только с libc.

Изменения поведения и архитектуры вносятся через OpenSpec change-процесс.

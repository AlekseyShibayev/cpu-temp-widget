# Design

## Context

См. `proposal.md` — Why. До миграции вся спецификация проекта находилась в одном файле `SPEC.md`, включая поведение, конфиг, проверку и архитектурные детали. Код приложения при этой миграции не меняется.

Текущая архитектура проекта:

- `Cargo.toml`, `Cargo.lock`, `src/main.rs` — приложение X11 на `x11rb` без GTK и Python: окно виджета, настройки, меню, drag, автозапуск, локализация ru/en, software-рендеринг через `ab_glyph` в ARGB/RGB canvas, single-instance lock.
- `src/core.rs` — чистая логика: поиск/чтение датчиков, конфиг, autostart, геометрия, локаль; unit-тесты в `#[cfg(test)]`.
- `src/gfx.rs` — программный растеризатор (скругления, текст, цвета) и загрузка системных шрифтов из `/usr/share/fonts` (DejaVu/Noto/Liberation/Ubuntu/Free).
- `icons/`, `packaging/health-widget.desktop.in`, `Makefile` — установка `health-widget` в `~/.local/bin`, desktop-файл и иконка.
- Зависимости: `x11rb` (XCB-протокол, randr), `ab_glyph`, `serde`/`serde_json`, `libc`. Бинарник статически содержит Rust-код и линкуется только с libc.

## Goals / Non-Goals

**Goals:**
- Сохранить все действующие требования из `SPEC.md` в baseline-спецификациях OpenSpec на русском языке.
- Разделить требования на независимые capability-спеки с проверяемыми сценариями.
- Оставить `SPEC.md` кратким указателем, не дублируя детальные требования.

**Non-Goals:**
- Изменение поведения приложения или исходного кода.
- Пересмотр действующих требований и добавление новых функций.

## Decisions

- **Baseline через change-процесс.** Требования оформляются как `ADDED Requirements` в change `baseline-specs`, валидируются и архивируются в `openspec/specs/`. Альтернатива — вручную создать основные specs, но change-процесс сохраняет историю миграции и проверяется `openspec validate`.
- **Разбиение на 7 capability.** `widget-behavior`, `sensor-monitoring`, `settings`, `config-storage`, `autostart`, `instance-and-cli`, `packaging` разделяют независимые области поведения; архитектурные детали исходников вынесены в этот design, а не в поведенческие specs.
- **Язык.** Текст требований и сценариев на русском; структурные заголовки OpenSpec и ключевые слова `SHALL`/`MUST` остаются на английском согласно `openspec/config.yaml`.
- **`SPEC.md` и `AGENTS.md`.** `SPEC.md` заменяется кратким указателем на `openspec/specs/`; правило в `AGENTS.md` направляет технические требования в `openspec/specs/`.

## Risks / Trade-offs

- [Архитектурные детали оказываются в архиве change, а не в основных specs] → Детали сохранены в `design.md` этого change и доступны в `openspec/changes/archive/`; поведенческие ограничения продублированы в `packaging`.
- [Расхождение `SPEC.md` и `openspec/specs/`] → `SPEC.md` содержит только указатель без детальных требований.

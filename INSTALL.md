# Установка и запуск

Нужны Linux с X11/XWayland, Rust (cargo/rustc) для сборки и системные шрифты
(DejaVu Sans / DejaVu Sans Mono или совместимые Noto/Liberation/Ubuntu/Free).

```bash
make build
./target/release/health-widget
./target/release/health-widget --settings  # сразу открыть настройки
make install
health-widget
make uninstall
```

Конфиг: `~/.config/health-widget/config.json`.

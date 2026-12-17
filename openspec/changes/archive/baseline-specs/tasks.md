# Tasks

## 1. Baseline-спецификации

- [x] 1.1 Создать capability-спеки в `openspec/changes/baseline-specs/specs/` для всех разделов `SPEC.md` и проверить, что каждая содержит `## Purpose`, требования и сценарии WHEN/THEN.
- [x] 1.2 Проверить baseline-спецификации командой `openspec validate baseline-specs --strict` и убедиться в отсутствии ошибок и предупреждений.

## 2. Указатели в документации

- [x] 2.1 Заменить `SPEC.md` кратким указателем на `openspec/specs/` и проверить, что детальные требования больше не дублируются в нём.
- [x] 2.2 Обновить `AGENTS.md`, направив технические требования в `openspec/specs/`, и проверить, что запрет на правку `README.md` сохранён.

## Workflow follow-up

- Просинхронизировать основные specs и архивировать change `baseline-specs` после проверки человеком.
- Убедиться, что `openspec validate --specs --strict` проходит после архивации.

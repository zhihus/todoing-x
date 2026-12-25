# Todoing-X UI

Локальный Kanban-интерфейс Todoing-X. React-приложение использует встроенный HTTP-сервер Rust и JSON API v1 Todoing. Отдельная база данных или второй backend не создаются.

## Пользовательский запуск

Требуется собранный бинарник Todoing-X и инициализированный проект Todoing.

Из корня проекта:

```bash
todoing ui
```

Откройте http://127.0.0.1:4174.

По умолчанию сервер слушает только loopback-интерфейс. Другой порт можно задать параметром:

```bash
todoing ui --port 4175
```

## Разработка интерфейса

Требуются Node.js и npm. Из корня репозитория:

```bash
npm --prefix ui ci
npm --prefix ui run dev
```

Vite запускается на http://127.0.0.1:5173 и проксирует запросы `/api` на встроенный сервер Todoing. Поэтому параллельно запустите в корне инициализированного тестового проекта:

```bash
todoing ui
```

Проверка production-сборки интерфейса:

```bash
npm --prefix ui run build
```

После сборки Vite создаёт `ui/dist`. Rust включает эти файлы в бинарник при компиляции:

```bash
cargo build --release
```

## Supported prototype operations

- Read active or archived tasks.
- Read workflow columns from `.todoing/config.toml`.
- Create tasks.
- Edit task title, description, and labels.
- Move tasks between configured statuses (Todoing validates transitions).
- Complete, cancel, archive, and restore tasks.
- Search title, description, and labels.

The board intentionally does not persist ordering within a status column: Todoing v1 has no task-order operation. Locked tasks are shown on the board; task locks gate writes only.

Node.js не требуется для запуска собранного Todoing-X.

## MVP

- Просмотр включённых статусов и задач.
- Перемещение карточек между статусами перетаскиванием.
- Создание задач.
- Редактирование названия, описания и меток.

Список колонок берётся из `.todoing/config.toml`. Изменения задач выполняются через существующий JSON API v1 и сохраняются в хранилище Todoing.

## Архитектура

```
Browser (React)
      |
      | HTTP /api
      v
Embedded Rust HTTP server (127.0.0.1)
      |
      v
In-process JSON API v1 handler
      |
      v
Todoing storage (.todoing/)
```

Встроенный сервер вызывает обработчик API непосредственно в процессе Todoing. Запуск дочернего CLI-процесса на каждый запрос, Fastify и отдельный Node.js backend не используются.

## Безопасность

- Сервер привязывается только к `127.0.0.1`.
- Не публикуйте сервер в локальную сеть или интернет.
- Используйте тестовый проект при разработке интерфейса.
- Каталог `.todoing/` содержит локальные данные проекта и не должен попадать в Git.

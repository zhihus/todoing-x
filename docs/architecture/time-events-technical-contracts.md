# Технические контракты расписания и напоминаний

**Дата:** 2026-11-30  
**Статус:** IANA timezone detection/persistence, DST resolver, all-day recurrence, agenda/busy, редактирование recurrence series и базовая persistence-модель recovery реализованы. Schema v10 добавляет lineage сегментов; schema v11 — activation state; schema v14 — missed-delivery audit, recipient-specific recovery outbox и журнал попыток. Recovery использует configurable misfire threshold, атомарно фиксирует missed rows, per-recipient summaries и watermark. Отправка и retry recovery summaries остаются открытыми. CI Run #1435 прошёл OpenSpec validation, formatting, Clippy, полный Rust test suite, SQLite locking и Linux/Windows release packaging/smoke tests.  
**Изменение OpenSpec:** `add-time-events-recurrence-reminders`

**API-контракт:** `docs/api/v1/recurrence-series-edit.md`

> **Разрешение владельца.** 2026-11-29 владелец проекта прямо разрешил архитектору самостоятельно закрыть оставшиеся технические вопросы, принять необходимые технические решения, зафиксировать их в этом документе и привести OpenSpec в соответствие. Продуктовые решения владельца не переопределяются. Это разрешение относится к архитектурным решениям и спецификациям, а не является заявлением о готовности runtime-кода.

## 1. Повторения

### 1.1 Поддерживаемая грамматика

Поддерживается только следующий набор, без обещания совместимости с RFC 5545:

- `DAILY`: каждый день;
- `WEEKLY;BYDAY=MO,TU,WE,TH,FR,SA,SU`: один или несколько дней недели;
- `MONTHLY;BYMONTHDAY=1..31` либо `MONTHLY;BYDAY=ordinal-weekday`;
- `YEARLY;BYMONTH=1..12;BYMONTHDAY=1..31`;
- пользовательские алиасы `WEEKDAYS` и `WEEKEND`.

Для порядкового дня недели допустимы порядковые номера `1..5` и `-1` (последний) с одним днём недели: например, `2TU`, `-1FR`. Ноль, диапазоны, несколько порядковых дней и неоднозначные комбинации отклоняются. Неизвестные поля и значения не игнорируются, а возвращают стабильную ошибку `recurrence.unsupported_component`.

Интервал повторения (например, каждый второй день/месяц), несколько BY*-полей, произвольные комбинации фильтров, часовые правила и вложенные календарные наборы в эту версию не входят.

### 1.2 DTSTART, COUNT, UNTIL, EXDATE

- `DTSTART` — первая плановая локальная дата/дата-время серии, выбранная пользователем; время создания серии не подменяет DTSTART. DTSTART включается, только если удовлетворяет правилу.
- `COUNT` и `UNTIL` взаимоисключающие. COUNT — положительное целое; DTSTART учитывается, если это валидное первое вхождение. COUNT считает кандидаты правила до применения EXDATE; исключение не увеличивает лимит серии и не создаёт дополнительное вхождение взамен.
- UNTIL включителен. Для date-only правила сравнение выполняется по локальной календарной дате; для date-time — по абсолютному instant после разрешения TZ/DST.
- `EXDATE` исключает исходный recurrence ID. Исключённый кандидат остаётся учтённым в COUNT.
- Override адресуется исходным recurrence ID и заменяет исходное вхождение, не меняя счётчик COUNT. Если одновременно есть EXDATE и override, override имеет приоритет: одно вхождение появляется в новом времени, исходное время подавляется.
- Все вычисления ведутся в часовом поясе серии; даты без времени остаются календарными датами, а не полуночными UTC-инстантами.
- Первая реализация recurrence engine — чистый date-only модуль: принимает DTSTART, явное окно, EXDATE, политику отсутствующего monthly day, политику 29 февраля и лимит результата. COUNT учитывает кандидаты до фильтрации EXDATE; UNTIL включителен. Date-time UNTIL отклоняется date-only expansion до появления TZ-aware движка.
- Для WEEKDAYS требуется локальный holiday calendar с ISO country, необязательным subdivision, dataset version, диапазоном покрытия и набором дат. Покрытие должно включать всё запрошенное окно; отсутствие/недостаточное покрытие возвращает `holiday.coverage_missing`. Результат expansion возвращает metadata использованного набора. Получение/обновление набора и timed/persistent recurrence остаются отдельными задачами.


### 1.2.1 Holiday dataset cache

- Источник: Nager.Date Community API v4, фиксированный HTTPS endpoint `https://nagerholidays.com/api/v4/Holidays/{countryCode}/{year}`. Разбираются поля `date`, `name`, `countryCode`, `nationalHoliday`, `subdivisionCodes`, `holidayTypes`.
- Обновление выполняется только явно: `todoing holidays refresh --year YYYY`. `todoing holidays status` показывает локальные версии. Ни init, ни API runtime, ни `tick` не скачивают данные автоматически.
- Включать только `Public`. Национальный праздник применим ко всей стране; региональный — только к совпадающему ISO 3166-2 subdivision. Если источник содержит региональные Public-праздники, а subdivision проекта не задан, refresh завершается `holiday.region_required`; региональные даты нельзя молча исключить. Пустой набор допустим, если API вернул успешный полный год без Public-праздников.
- Cache path: `.todoing/holidays/{country}/{subdivision-or-_}/{year}/`; `versions/{sha256}.json` хранит неизменяемый dataset с исходным JSON payload, normalized dates, source, fetched_at и full-year coverage. `current.json` содержит версию и SHA-256 сериализованного cache-файла.
- Dataset version — SHA-256 исходного ответа. Cache-файл проверяет SHA-256 payload; pointer проверяет SHA-256 cache-файла. Новая версия сохраняется до атомарной замены pointer; прежние версии не удаляются. Ошибка загрузки/валидации не меняет current pointer.
- HTTP: только фиксированный HTTPS host без redirects, timeout 20 секунд, response cap 1 MiB. Любые country/year/date/subdivision mismatches и некорректная применимость — invalid dataset. Успешный пустой Public-набор допустим как полное покрытие года; cache miss или неподтверждённое покрытие — `holiday.coverage_missing`.
- `store.info` возвращает `holiday_datasets` с country/subdivision/year, dataset version, fetched_at, coverage и количеством дат. Runtime получает локальный `HolidayCalendar`; сеть не используется. Для окна, пересекающего несколько календарных лет, runtime объединяет локальные datasets каждого года; отсутствие хотя бы одного года возвращает `holiday.coverage_missing`, composite version — SHA-256 упорядоченного списка годовых версий.

### 1.2.2 All-day recurrence

- Date-only recurrence engine exposes `expand_all_day`: DTSTART and recurrence IDs use local ISO dates; each occurrence contains `start_date` and exclusive `end_date`.
- The query window is half-open `[range_start, range_end)`; duration is a positive number of calendar days. Expansion applies the same COUNT, UNTIL-date, EXDATE, monthly/leap-day and holiday-coverage policies as date-only recurrence.
- No UTC conversion is performed by this engine. DST and timezone offsets therefore do not change all-day date identity or duration.
- Implemented: schema v8 adds local date columns/indexes and schema v9 enforces strict all-day override validation; `recurrence.series.create` with `all_day=true`; bounded date-only `recurrence.series.expand`; `recurrence.series.get` date fields; durable occurrence history and idempotent materialization. All-day create/expand bounds use `YYYY-MM-DD`; create requires positive `duration_days` and rejects `duration_seconds`. For all-day rows, `start_at/end_at/due_at` remain NULL.
- Implemented: all-day date-only override, exclude and status operations; materialized all-day occurrences participate in agenda and busy interval queries after local-date-to-instant resolution in the series timezone. Busy inclusion requires the parent task's `time_blocking=true`; this flag defaults to false. All-day series preview/commit uses date-only recurrence IDs and preserves local dates. Do not encode all-day occurrences as UTC-midnight timestamps.

### 1.2.3 Редактирование одного вхождения и серии

Два механизма имеют разные области ответственности и не должны дублировать друг друга.

**Одно вхождение — `recurrence.occurrence.override`:**
- Единственная операция изменения одного существующего occurrence; выполняется сразу и атомарно, без series preview/commit.
- Адресация идёт по исходному `recurrence_id`; override меняет эффективные атрибуты, но не identity и не правило серии.
- Сохраняются текущие проверки жизненного цикла: `completed`, `skipped`, `in_progress` неизменяемы; восстановление `cancelled` допустимо только по существующему явному сценарию для EXDATE. Даты all-day остаются ISO local dates с exclusive end date.
- Операция не принимает поля правила серии и не меняет другие occurrences, alarms или deliveries. Запись override и append-only occurrence history выполняются в одной транзакции; действует request idempotency.

**Изменение серии — `recurrence.series.edit.preview` + `recurrence.series.edit.commit`:**
- Поддерживаются только `this_and_following` и `series`. Scope `occurrence` запрещён: одиночное редактирование уже обеспечено override API.
- Для `this_and_following` клиент передаёт `boundary_recurrence_id` — исходный recurrence ID последнего кандидата, остающегося на старом правиле. Новое DTSTART — первый валидный кандидат нового правила строго после этой границы в timezone серии.
- Preview — read-only: не создаёт occurrences и не материализует их. Он возвращает детерминированный `preview_id`, fingerprint состояния, каноническое предложение, границу и ограниченные списки pinned occurrences и новых кандидатов.
- Для `series` новое правило начинается от исходного DTSTART. Для обоих scope все уже материализованные occurrences остаются pinned на прежних датах и с прежними атрибутами, включая occurrences после boundary. Нельзя физически удалять/перемещать occurrences или автоматически сопоставлять разные recurrence IDs по совпадению времени.
- Commit принимает `preview_id` и неизменённые канонические входные данные preview. Внутри одной SQLite IMMEDIATE-транзакции пересчитывает preview и fingerprint; если серия, occurrence identities, даты, статусы, overrides или EXDATE, влияющие на bounded affected set, изменились — возвращает `recurrence.preview_stale` без мутации.
- Commit меняет recurrence definition и updated timestamp. Для whole-series scope он также деактивирует дочерние сегменты через `segment_active=0`; строки сегментов и их occurrences не удаляются. Occurrence rows, overrides, EXDATE, alarms, deliveries и lifecycle history не обновляются. Planned deliveries остаются привязаны к существующим occurrence и не пересчитываются/не отменяются. Аудит изменения series definition фиксируется в той же транзакции.
- Preview/commit обязаны иметь явное half-open evaluation window и `max_results`. Если весь затрагиваемый набор нельзя вычислить в пределах лимитов, операция завершается fail-closed. Коллизия, неоднозначное сопоставление или неподдерживаемая date policy возвращает `needs_input` с `mutation_applied: false`.
- `preview_id` детерминированно связывает series ID, fingerprint и canonical proposal; он не является самостоятельным bearer token. Commit повторно проверяет соответствие ID, proposal и fingerprint. Повторный commit защищён request idempotency.
- Реализация сегментов: schema v10 добавляет `parent_series_id`, `segment_start_recurrence_id` и `segment_boundary_recurrence_id`; schema v11 добавляет `segment_active` (default 1). Сегменты — плоские дочерние записи root series. `recurrence.series.get` возвращает массив `segments`; `this_and_following` допускает split только последнего активного сегмента. Scope `series` адресуется root ID и деактивирует все дочерние сегменты, сохраняя их данные. Прямой expand неактивного сегмента возвращает `needs_input`; root expansion учитывает occurrence identities и EXDATE всей семьи сегментов.
- Preview выполняет чтение в SQLite DEFERRED snapshot transaction; commit пересчитывает preview/fingerprint и проверяет canonical request внутри IMMEDIATE transaction. Повторный commit возвращает прежний результат только при точном совпадении сохранённого canonical request; повторное использование preview ID с другим payload отклоняется.

### 1.3 DST и календарные крайние случаи

Используется закреплённая версия IANA TZDB. Несуществующее локальное время сдвигается на размер DST-разрыва; повторяющееся локальное время разрешается в первое вхождение. Смена системного TZ не меняет TZ проекта автоматически.

Для ежемесячных 29/30/31 действует подтверждённое продуктовое правило: при настройке запросить, подразумевается ли последний день; если нет — отсутствующие даты пропускать. День 28 всегда буквальный. Для 29 февраля ежегодно запросить политику; предварительно выбрать 28 февраля, альтернативы — 1 марта или пропуск.

### 1.5 Часовой пояс проекта и системный часовой пояс

- При `todoing init` системный часовой пояс определяется независимо от региональных настроек. Системный TZID сохраняется как baseline, а зона проекта — как `project_timezone_id` в `.todoing/timezone.toml`.
- Системный timezone adapter возвращает исходное значение, нормализованный IANA TZID и статус обнаружения. Использовать только валидный IANA TZID; не выводить timezone из страны/региона.
- Если системный TZID определить нельзя, инициализация без явного `--timezone-id` запрашивает явный IANA TZID. Поддерживаются `todoing init --timezone-id Europe/Berlin` и `timezone_id` в `args` операции JSON API `store.init`.
- Явно заданный TZID проекта может отличаться от системного. Сохраняются обе величины: проектная зона и системная зона на момент инициализации.
- При последующих CLI/API операциях сравнивается текущая системная зона с исходной системной зоной. При изменении выводится предупреждение; проектная зона не меняется автоматически. API `store.info` возвращает текущий статус зоны.
- Повторная инициализация не перезаписывает существующую проектную зону. Изменение зоны проекта — отдельная явная операция.
- Если системную зону не удалось определить даже при явном TZID проекта, системный baseline остаётся отсутствующим; сравнение изменений недоступно.

### 1.6 Регион проекта и обнаружение системного региона

- Регион определяется отдельно от часового пояса. Контракт адаптера возвращает `country_code` (ISO 3166-1 alpha-2), необязательный `subdivision_code` (ISO 3166-2), `source`, `confidence` и `status` (`detected`, `candidate`, `unknown`, `unsupported`).
- Общая логика Todoing не зависит от ОС; платформенные адаптеры используют доступные системные интерфейсы. Отсутствие единого OS API не меняет внешний контракт.
- Приоритет: (1) явная системная настройка страны/региона; (2) региональный subtag locale BCP 47 как кандидат; (3) `unknown`. Locale-кандидат не принимается автоматически и требует подтверждения пользователя.
- Не использовать язык locale как признак страны; не подставлять locale по умолчанию (например, `en-US`). Не определять страну/регион по IP, геолокации или одному лишь timezone.
- Автоматически сохранять только однозначную валидную страну из явной настройки ОС. Иначе вернуть кандидата/ `unknown` и запросить выбор страны. Subdivision запрашивать отдельно, когда он нужен, и не выводить из страны или timezone.
- Системный регион, подтверждённый регион проекта и регион праздничного календаря хранятся раздельно. Смена системного региона не меняет регион проекта автоматически.
- Сохранять provenance обнаружения, чтобы клиент мог объяснить источник кандидата. Проверять значения по ISO; невалидные значения не сохранять.
- Реализация первого этапа: Windows использует системный Win32 `GetUserDefaultGeoName` как явный источник страны; POSIX locale environment variables дают только кандидата. Если доступен только locale-кандидат, он возвращается в отчёте init, но не становится регионом проекта. На Linux дополнительно читаются `/etc/locale.conf` и `/etc/default/locale`, на macOS — `AppleLocale`; оба источника также считаются locale-кандидатами, а `LC_ALL` имеет приоритет над остальными locale переменными.
- Регион проекта хранится отдельно в `.todoing/region.toml`: `project_country_code`, необязательный `project_subdivision_code` и снимок обнаруженного системного региона при инициализации. Повторный init не перезаписывает существующий регион. Явная смена после init выполняется через `todoing region set --country-code CC [--subdivision-code CC-XXX]`; она сохраняет исходный system baseline и timezone. Кэш праздников привязан к точной паре country/subdivision, поэтому после смены региона требуется отдельный refresh.
- Явный регион задаётся при CLI init через `--country-code ES --subdivision-code ES-MD` либо в JSON API `store.init` через `country_code` и `subdivision_code`. Subdivision требует соответствующую страну. Допустимы только ISO 3166-1 alpha-2 коды и subdivision с префиксом выбранной страны.
- API `store.info` возвращает `region` и предупреждает при изменении системного country/subdivision baseline; настройки региона проекта не меняются автоматически.
- Ограничение первого этапа: явная независимая региональная настройка реализована нативно для Windows. На Linux/macOS текущий источник — locale, поэтому он остаётся кандидатом и требует явного подтверждения через init-параметры. Нативные адаптеры этих ОС и полноценная валидация списка ISO 3166-2 остаются незавершёнными.

### 1.7 Agenda, busy intervals и overlap

- API: `schedule.agenda`, `schedule.busy`, `schedule.overlaps`. Query bounds и proposed timed bounds — RFC3339 instants, полуоткрытый диапазон `[start,end)`; `start < end`.
- Активные `calendar_events` всегда busy. Task busy только при `tasks.time_blocking=1`; новое поле добавляется миграцией 0006, default `0`. `task.temporal.set` принимает необязательный `time_blocking`; если поле опущено, текущее значение сохраняется. `true` допускается только при полном timed/all-day диапазоне.
- Tasks с `outcome IS NULL` и `archived_at IS NULL` считаются активными. События — только `status='active'`. Occurrences — только `pending/in_progress`, с активным родителем; override применяется к occurrence. Если у сущности есть recurrence series, master не дублирует occurrences в agenda.
- Timed интервалы разбираются как RFC3339 и сравниваются как UTC instants. All-day `[start_date,end_date)` преобразуется в UTC через local midnight в timezone сущности и общий `resolve_local_datetime`; длительность учитывает DST.
- Busy/overlap: `a.start < b.end && b.start < a.end`. Соприкосновение `a.end == b.start` не является конфликтом. Deadline-only без start/end не создаёт busy interval.
- Agenda включает активные scheduled tasks/events и материализованные occurrences, сортировка детерминирована по start instant, затем kind и stable ID. Каждый элемент содержит стабильный task/event/occurrence reference.
- Create/update события и `task.temporal.set` для blocking task выполняют overlap query в той же транзакции. Изменение всегда сохраняется; ответ содержит `warning` и полный `conflicts[]`. Исключается изменяемый entity/occurrence. Запрет конфликтов не вводится.
- Recurrence expansion/materialization — отдельный этап. Query слой читает materialized `occurrences` и `occurrence_overrides`, не генерирует новые occurrences самостоятельно.

## 2. Праздничный календарь

- Источник первого релиза — Nager.Date Community API v4; лицензия проекта-источника MIT. Загружаются только праздники типа `Public`; банковские, школьные и иные типы не исключаются.
- Поддержка: страна и подразделения первого уровня ISO 3166-2, если они присутствуют в ответе источника. Городские/муниципальные праздники не обещаются.
- Данные хранятся локально как версионируемый dataset: страна, регион, год, дата, название, тип, источник, версия/дата загрузки и checksum. Для каждого расширения повторения сохраняется идентификатор версии набора.
- `tick` и обычное расширение расписания не обращаются в сеть. Обновление выполняется отдельной явной командой; обновление создаёт новую версию, не переписывает исторические решения и не меняет уже материализованные экземпляры.
- При отсутствии данных для нужной страны/региона/года вернуть `needs_input` с указанием отсутствующего покрытия. Нельзя считать неизвестную дату рабочим днём.
- Перед включением WEEKDAYS для проекта проверяется фактическое покрытие выбранных country/region/year. Неподдерживаемые регионы явно показываются как неподдерживаемые. Конкретный регион проекта не предполагается из геолокации пользователя.

## 3. Доставка, retry и recovery

### 3.1 Retry

- Максимум 10 попыток в одном автоматическом цикле, включая первоначальную.
- Задержки после неудачных попыток 1–9: 1, 5, 15, 30 минут, затем 1, 2, 4, 8 и 16 часов.
- Временные ошибки: сетевые ошибки, DNS/connect/TLS timeout, timeout выполнения, HTTP 408, 429 и 5xx. Остальные HTTP 4xx, некорректная конфигурация и невалидный получатель — постоянные, кроме явной классификации адаптером.
- Постоянная ошибка немедленно завершает цикл в `failed`. После десятой неудачной попытки — `failed/dead_letter`; запись и полный журнал попыток сохраняются бессрочно по умолчанию.
- Ручной retry разрешён только для `failed`. Он начинает новый цикл с отдельным cycle ID и счётчиком попыток с нуля, но сохраняет logical delivery ID и исходный outbound idempotency key. Это намеренно сохраняет дедупликацию на стороне sink; если sink уже принял прежнюю попытку, он не должен отправить повторно. Результат каждого цикла и инициатор фиксируются в аудите.
- Ручной retry не сбрасывает успешные доставки других получателей и не повторяет их.

### 3.2 Recovery window

- Окно — `(last_successful_tick_at, current_tick_at]`; начало исключено, конец включён. Для первого запуска без watermark точкой отсчёта становится время инициализации scheduler; исторические события до неё не восстанавливаются автоматически.
- Граница и записи missed occurrences фиксируются атомарно до отправки сводок. Сбой отправки не открывает окно заново и не создаёт новую логическую сводку.
- Ключ сводки детерминирован от project ID, границ окна и recipient identity. Отдельная доставка на каждого получателя; частичный успех сохраняется независимо.
- Успешный получатель не получает сводку повторно из-за ошибки другого. Неуспешные адресаты повторяются с тем же summary ID и ключом.
- Причины пропусков группируются по стабильному коду; исходные записи остаются доступными. Параллельные окна tick используют compare-and-swap по ожидаемому watermark: только одно окно с общей исходной точкой может продвинуть его.

### 3.3 Atomic claims and fencing

- Выбор и перевод due deliveries в `sending` выполняются в одной `BEGIN IMMEDIATE` транзакции. Ошибка при обновлении любой строки откатывает все claims этой пачки.
- Параллельные claimers сериализуются SQLite write lock и получают разные строки; повторный claim не может выдать уже `sending` delivery.
- Каждый claim содержит случайный token, монотонный `claim_generation` и `claim_expires_at`. `complete` и `fail` принимаются только для текущих token + generation до истечения lease.
- Истёкший lease фиксирует `claim_expired` attempt, возвращает delivery в `pending` с backoff; старый worker после повторного claim не может изменить состояние ни через complete, ни через fail. Lease и append-only attempt history сохраняются при закрытии процесса и повторном открытии store.
- Исполняемый sink timeout классифицируется как transient; тест подтверждает timeout на Linux и Windows. Настроенный fallback outbox ещё не реализован: его отдельная запись, idempotency key и одношаговое ограничение остаются открытой зависимостью.

### 3.4 Fallback

Fallback запускается только после терминального `failed` основной доставки и только по явно заданной конфигурации. Это отдельная запись с отдельным idempotency key. Разрешён ровно один переход primary → fallback; сбой fallback не запускает следующий канал. Конфигурация fallback не может быть выведена из списка обычных получателей.

## 4. Контракт внешнего sink `todoing.sink.v1`

### 4.1 Request

JSON request содержит:

- `schema: "todoing.sink.v1"`;
- `delivery_id`, `idempotency_key`, `attempt_id`, `attempt_number`, `cycle_id`;
- `kind` (`reminder`, `recovery_summary`, `fallback_notice`);
- `project_id`, `alarm_id`, `entity_id`, nullable `occurrence_id`;
- `scheduled_at` (RFC 3339 instant), `timezone` (IANA TZID);
- `text`, `recipient` (opaque JSON value), `created_at`.

Все поля обязательны, nullable-поле передаётся явно как null. Секреты в payload не включаются. Максимальный размер request — 256 KiB; текст — 16 KiB; recipient — 16 KiB.

### 4.2 Response

Успех: `{"schema":"todoing.sink.v1","accepted":true,"classification":"success","provider_receipt":null}`.

Ошибка: `{"schema":"todoing.sink.v1","accepted":false,"classification":"transient|permanent","error_code":"stable_code","message":"safe diagnostic","retry_after_seconds":null}`.

Адаптер обязан вернуть валидный JSON response в пределах таймаута; stdout содержит только JSON, диагностический вывод направляется в stderr. Некорректный JSON, неизвестная schema, превышение лимита или timeout считаются временной ошибкой только для timeout/transport; нарушение контракта/конфигурации — постоянной. `provider_receipt` и `message` ограничены по длине и очищаются от секретов.

### 4.3 Запуск и сетевые ограничения

Executable: абсолютный путь из allowlist, фиксированный массив аргументов, без shell; ограниченные environment, рабочая директория, timeout 30 секунд, request 256 KiB, response 64 KiB. Запуск наследует минимально необходимый набор переменных окружения; секреты передаются через ссылки на OS environment/secret provider и не сохраняются в открытом виде.

Webhook: только HTTPS, host allowlist; запрещены loopback, private, link-local, multicast, unspecified и reserved адреса. DNS проверяется перед каждым запросом; запрещены DNS rebinding и redirect на неразрешённый host/IP. Redirect по умолчанию запрещён. Timeout 15 секунд, request 256 KiB, response 64 KiB. TLS certificate verification обязательна.

## 5. SQLite и безопасное обновление схемы

### 5.1 Pre-upgrade backup gate

До любой миграции с текущей схемы на следующую версия приложения обязана:

1. получить эксклюзивный migration lock;
2. создать snapshot через SQLite Online Backup API (не копированием только основного .db файла; snapshot должен включать согласованное состояние WAL);
3. записать snapshot во временный файл в каталоге данных/backup на том же томе;
4. выполнить `PRAGMA integrity_check` на snapshot, сверить schema version и вычислить SHA-256;
5. fsync файла и каталога, затем атомарно переименовать snapshot в имя с timestamp и schema range;
6. сохранить manifest с исходной schema version, целевой version, размером, checksum, временем и версией приложения;
7. только после успешной проверки разрешить миграцию.

При нехватке места, ошибке backup, integrity_check, checksum, fsync или rename миграция не начинается; исходная БД остаётся нетронутой. Snapshot не перезаписывается. Миграции остаются аддитивными и каждая выполняется в отдельной EXCLUSIVE-транзакции с checksum.

Автоматический rollback не выполняется поверх БД, которая могла принять новые записи. Восстановление — отдельная явная команда при остановленных процессах: сначала сохранить текущую БД как аварийный snapshot, затем восстановить выбранный проверенный snapshot атомарной заменой и повторно выполнить integrity_check. Исходный snapshot никогда не удаляется автоматически.

### 5.2 Данные и индексы

Новые сущности добавляются аддитивно; существующие task IDs, versions, history, locks и project identity сохраняются. Минимальные логические таблицы: `calendar_events`, `recurrence_series`, `occurrences`, `occurrence_overrides`, `recurrence_exdates`, `alarms`, `alarm_recipients`, `deliveries`, `delivery_attempts`, `recovery_batches`, `holiday_dataset_versions`, `holiday_dates`, `api_idempotency`. Имена могут быть адаптированы к существующему naming convention без изменения контрактов.

Обязательные ограничения/индексы:
- unique `(series_id, recurrence_id)` для occurrence identity;
- unique `(alarm_id, occurrence_id, recipient_key)` для логической доставки;
- unique `(project_id, actor_key, operation, request_key)` для API idempotency;
- индексы due deliveries по `status,next_attempt_at`;
- индексы occurrences по `project_id,start_at` и `project_id,due_at`;\n- all-day recurrence occurrences хранят `start_date` и exclusive `end_date` как ISO `YYYY-MM-DD`; эти поля взаимоисключаются с timestamp-полями и имеют отдельные индексы по series/task/event; SQLite triggers проверяют форму записи относительно `recurrence_series.all_day`.
- индексы delivery attempts по `delivery_id,cycle_id,attempt_number`;
- foreign keys с явной политикой сохранения истории; физическое удаление задач не добавляется.

Точные физические типы/DDL должны следовать этим ограничениям и существующим миграционным стилю; нельзя вводить destructive table rebuild без отдельного проверенного плана.

## 6. Локальная безопасность, права и аудит

### 6.1 OS trust boundary и ACL

В этом релизе нет сетевого сервера и нет защиты от другого процесса, запущенного тем же OS-пользователем. `actor_id` в JSON — метка для аудита, не credential. Авторитетная actor identity берётся из OS execution context (UID на Linux, SID на Windows) на границе запуска CLI/API; запрос не может подменить её. Клиентский тип/идентификатор устанавливается launcher boundary, а не доверяется произвольному request field.

Linux: каталог .todoing и его закрытые подкаталоги — 0700; DB, WAL/SHM, lock, backup, manifest и секретные файлы — 0600; создавать с umask 077; проверять владельца и запрещать symlink traversal. Windows: защищённый DACL только для SID текущего пользователя и SYSTEM; не наследовать доступ для Users/Authenticated Users/Everyone; применять к каталогу и наследуемым DB/WAL/SHM/backup файлам. Проверять reparse points и фактический DACL до открытия/создания хранилища. При невозможности установить или проверить ACL — fail closed, не открывать store.

### 6.2 Матрица прав

Роли определяются локальной конфигурацией, защищённой OS ACL; default для неизвестного клиента — deny.

| Операция | Reader | Agent | Operator | Owner |
|---|---:|---:|---:|---:|
| Читать задачи/события/расписание/историю | Да | Да | Да | Да |
| Создавать/изменять задачи и события | Нет | Да | Да | Да |
| Архивировать/восстанавливать | Нет | Да | Да | Да |
| Создавать/изменять серии и alarms | Нет | Да | Да | Да |
| Выполнять tick и смотреть delivery history | Нет | Да | Да | Да |
| Ручной retry failed delivery | Нет | Да | Да | Да |
| Обновлять holiday dataset | Нет | Нет | Да | Да |
| Настраивать sink/fallback/secret references | Нет | Нет | Нет | Да |
| Добавлять executable/host allowlist и менять ACL/roles | Нет | Нет | Нет | Да |

Agent может работать только в активном project scope. Привилегированные настройки отделены от обычного CRUD. Секретные значения никогда не возвращаются через обычный API; доступны только имена/статус secret references.

### 6.3 Аудит

Каждая мутация фиксирует OS actor key, client type, request ID, operation, target, timestamp, outcome, entity version и структурированный before/after diff. Событие аудита записывается в той же транзакции, что и изменение. Отказанные привилегированные операции также журналируются без секретов.

## 7. Идемпотентность JSON API

- Все изменяющие операции принимают обязательный `request_id` — UUIDv4 или UUIDv7. Ключ уникален в области `project + authenticated actor + operation`.
- В одной транзакции сохраняются ключ, hash канонизированного нормализованного payload, итоговый HTTP/JSON статус и полный логический response вместе с изменением.
- Повтор с тем же ключом и тем же нормализованным payload возвращает исходный результат и не повторяет мутацию.
- Тот же ключ с другим payload возвращает `idempotency.key_reused` (conflict), без изменения исходной записи.
- Параллельные запросы с одним ключом сериализуются уникальным ограничением; один выполняется, остальные получают сохранённый результат после commit.
- Ошибка валидации до начала мутации не резервирует ключ. После начала транзакции результат (включая стабильный отказ) фиксируется, если операция могла иметь побочный эффект.
- Записи idempotency не очищаются автоматически в рамках бессрочной истории. При явной очистке допускается удалять только полные response bodies, сохраняя tombstone с ключом и payload hash, чтобы старый повтор не превратился в новую мутацию.
- Это отдельный механизм от outbound delivery idempotency: request key защищает повтор API-вызова; delivery key защищает повтор отправки в sink.

## 8. Импорт legacy-файла — не входит в функциональность

Todoing создаёт календарь, расписания и напоминания как новый функционал. Исторического `reminders.txt` в проекте нет и быть не может; миграция или импорт из такого файла не требуются. Упоминания проверки его наличия, формата или получения исходника удалены из критериев готовности. Любой будущий импорт внешних данных потребует отдельного продуктового решения и спецификации.

## 9. Реальные границы готовности

Архитектурные вопросы закрыты настоящим документом и синхронизированными OpenSpec requirements. Реализация частично существует; фактический статус отражён в `openspec/changes/add-time-events-recurrence-reminders/tasks.md`.

Остаются verification prerequisites:
- подтвердить покрытие Nager.Date для целевых country/subdivision/year и валидировать subdivision по официальному ISO 3166-2 registry;
- завершить и проверить OS ACL, actor authorization, API request idempotency и secret redaction;
- завершить delivery/tick, recovery, retry, fallback и sink integration tests на Windows и Linux;
- добавить migration failure/restart и checksum-mismatch recovery tests; backup-gate уже реализован;
- проверить, что приватные данные расписаний и доставок не отслеживаются Git;
- повторно запустить OpenSpec validation и Windows/Linux CI после текущей синхронизации документов.


## 10. JSON API envelope and stable error contract

All API requests remain JSON API v1 and project-scoped. Mutations require `request_id`; reads do not. Every response includes `api_version: 1`, `request_id` (echoed or generated for reads), `status` and either `data`, `needs_input` or `error`. No response may contain secret values.

Structured input response:

```json
{
  "api_version": 1,
  "request_id": "uuid",
  "status": "needs_input",
  "needs_input": {
    "code": "recurrence.monthly_missing_day",
    "message": "Выбранный день отсутствует в некоторых месяцах",
    "context": {"day": 31, "affected_months": ["2027-02", "2027-04"]},
    "options": [
      {"id": "last_day", "label": "Последний день месяца"},
      {"id": "skip", "label": "Пропускать такие месяцы"}
    ],
    "mutation_applied": false
  }
}
```

The client returns the selected option in a new mutation request with a new request_id and an explicit resolution object. The unresolved request is never resumed implicitly and no partial mutation is allowed.

Stable error codes for this change:
- `validation.invalid_field`, `validation.invalid_interval`;
- `recurrence.unsupported_component`, `recurrence.invalid_rule`, `recurrence.invalid_boundary`;
- `project.scope_violation`, `auth.permission_denied`, `auth.store_acl_invalid`;
- `idempotency.key_reused`;
- `storage.backup_failed`, `storage.integrity_check_failed`, `storage.migration_failed`, `storage.schema_checksum_mismatch`;
- `sink.invalid_config`, `sink.contract_violation`, `sink.delivery_failed`;
- `holiday.coverage_missing`;


Error envelope: `{"api_version":1,"request_id":"uuid","status":"error","error":{"code":"stable.code","message":"safe diagnostic","details":{},"retryable":false}}`. Details MUST be structured and secret-free. `retryable` describes whether repeating the same operation can succeed without changing its input; it does not replace delivery retry classification.

Capability discovery MUST return supported API/schema versions, operations, recurrence grammar/version, configured project timezone, installed holiday dataset coverage/version, sink contract version, platform security status and configured limits. It MUST NOT expose secret values or allowlist paths to unprivileged clients.


## 7. Recovery after scheduler downtime

`todoing tick` is one-shot. The caller (cron, service manager, CI runner or another supervisor) owns its cadence. `--recovery-threshold-seconds` controls misfire classification (default 600; valid range 1–604800). Gaps at or below the threshold are routine delay: pending reminders stay eligible for normal dispatch. Only a strictly larger gap is treated as downtime and converts due pending reminders in `(last_successful_tick_at, current_tick_at]` into audited missed records and recipient summaries. Set the threshold above the normal tick cadence and expected jitter. Recovery audit, summary outbox rows and watermark are committed atomically; external sink calls occur only after commit.


Recovery summary outbox lifecycle:
- A recovery batch is claimed independently per recipient using a persisted lease, random claim token and monotonically increasing fencing generation. Sink I/O is always outside the SQLite transaction.
- Claim creation and the corresponding attempt-history row are atomic. A successful sink response marks that attempt and batch delivered only while its lease/token/generation remain current.
- Transient failures and expired claims return the same batch to pending with bounded backoff; the batch ID and idempotency key never change. Permanent failures and exhausted retries become terminal. Recipient batches are isolated: one recipient's failure does not block another recipient's success.
- The tick limit is a shared per-run budget: recovery summaries are claimed first, and remaining capacity is used for individual reminder deliveries. Repeated/concurrent ticks are protected by the scheduler watermark compare-and-swap and deterministic recovery identities.
- Sink protocol v1 requests use `kind: recovery_summary` and carry the aggregate in the optional `payload` field, separate from the immutable `recipient_snapshot`. Existing reminder/fallback requests omit this field.

- Recovery summary construction is bounded: SQLite aggregates by recipient, outbound summaries carry counts/reasons/window rather than an unbounded delivery-ID array, and individual missed delivery IDs remain in the audit table. Previously attempted deliveries are excluded from machine-unavailable summaries and retain their normal retry path.


## Implementation reconciliation — 2026-11-30

This section supersedes earlier implementation-status notes in this document. Architecture decisions remain normative; code status is determined by the current source and the Windows/Linux CI run for the current `develop` HEAD.

### Holiday-aware recurrence
- `WEEKDAYS` recurrence loads only the project's locally installed, immutable Nager.Date dataset. Tick does not call the external holiday service.
- API recurrence creation, bounded expansion and series-edit preview use the local loader. Missing country/region/year coverage returns `needs_input` before mutation.
- Multi-year windows require every year. The dataset version used by expansion is retained with the materialized occurrence.
- For `COUNT`, holiday coverage starts at DTSTART because matching candidates before the requested query window consume the count.
- A `needs_input` response releases the pending API idempotency reservation; the same request ID can be retried after the user installs the required local dataset.
- **Not implemented:** automatic series expansion/materialization from `todoing tick`. Tick dispatches already-materialized occurrences only.

### Busy delivery policies
- `deliver_anyway` is the default.
- `skip` records a terminal skipped outcome with `skipped_at` and reason `busy_policy`; the public delivery-history response reports `status: skipped`.
- `defer_until_free` moves the scheduled delivery to the end of the continuous merged busy interval. Overlapping and touching intervals are merged; the next tick recalculates the interval and can extend the defer time.
- The alarm's own source item is excluded from busy checks.
- **Known contract limitation:** the current skip record stores the policy reason, not a durable list of every overlapping conflict reference. Do not describe that richer conflict audit as implemented.

### Sink v1
The authoritative request/response and transport limits are in [docs/sinks.md](../sinks.md). Both command and webhook paths validate the same response DTO. Empty command stdout or a webhook 2xx without a valid v1 JSON body is not success. Request/response limits are 256 KiB/64 KiB; default timeouts are 30 seconds for commands and 15 seconds for webhooks.

### Local identity, roles and private storage
- The caller-supplied API `actor_id` remains in the v1 envelope for compatibility but is untrusted attribution and is not used as an identity credential.
- The audit/idempotency principal is derived from the executing OS account: UID on Unix, SID on Windows, namespaced by local client type.
- Local project roles are Reader, Agent, Operator and Owner. Unknown operations fail closed; an unregistered operation does not receive a default Agent role.
- Unix private storage uses owner-only directory/file modes (0700/0600). Windows private storage uses a protected DACL intended to grant Full Control only to the current SID and SYSTEM. Reparse points/symlinks are rejected.
- Denials are appended to `.todoing/security-audit.jsonl`; successful domain mutations continue to use their existing append-only operation histories.
- **Trust boundary:** processes running as the same OS user share that OS principal. This does not distinguish two agents running under one account and is not a network authentication service.

### Remaining implementation boundaries
- Explicit one-hop fallback outbox acceptance tests are not complete; a schema shape or serialized fallback request alone is not proof of end-to-end enqueue/dispatch.
- Acknowledgement, completion, snooze and user skip actions are not complete.
- Tick does not yet materialize future recurrence windows.
- API idempotency still needs the full single-transaction mutation/response contract and complete per-operation schemas/structured `needs_input`.
- Migration failure/restart/checksum-mismatch recovery and the official subdivision/holiday-coverage verification remain open.

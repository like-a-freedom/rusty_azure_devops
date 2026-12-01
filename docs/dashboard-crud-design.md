# CRUD дашбордов Azure DevOps для CLI и MCP

Обновлено 1 декабря 2026 года. Этот документ описывает текущий контракт CLI и MCP для дашбордов и виджетов. Реализация использует `rmcp 3.12.0`; ограничения проверки перечислены в конце документа.

## Сценарий и границы первого выпуска

Продакт-менеджер готовит дашборд для личной работы и командных синков. Агент помогает сформулировать решения, подобрать показатели и источники, проверить наличие виджетов, согласовать область и собрать дашборд. Тот же набор операций доступен человеку и автоматизации через `ado-cli`. Созданный объект можно открыть в Azure DevOps; корректность его отображения в портале не входит в проверенный контракт.

Реализованный набор включает чтение, создание, изменение имени, описания и автообновления, удаление дашборда, обнаружение команд и каталога, а также добавление, чтение, изменение конфигурации, перемещение, изменение размера и удаление отдельных виджетов. Настройки виджета остаются непрозрачными данными: typed `query_id` для Query Tile не входит в контракт, а успешная запись не подтверждает отображение в портале. Создание запросов, редактирование ACL, смена владельца или области, клонирование, генерация отчётов и атомарная раскладка нескольких виджетов остаются за пределами этого набора.

### Где находится разрыв

MCP сервер публикует 21 инструмент: десять исходных инструментов Work Item, проектов, запросов и комментариев и одиннадцать dashboard-инструментов. CLI и MCP используют общие операции и отдельные входные адаптеры. `get_query_results` выполняет известный сохранённый запрос и возвращает ID Work Item; это не подтверждает, что Query Tile отображает данные для будущих зрителей. [Реестр инструментов](../crates/rusty_azure_devops/src/tools.rs), [сборка модулей](../crates/rusty_azure_devops/src/bootstrap.rs), [операции запросов](../crates/rusty_azure_devops/src/operations/query.rs).

### Варианты интерфейса

| Вариант | Как выглядит для пользователя | Решение |
|---|---|---|
| Одна операция управления с `action` и произвольным телом | Компактный список инструментов. Проверки командных прав, конфигурации и последствий удаления спрятаны в одном контракте | Отдельные имена лучше выражают назначение, необходимые параметры и действие для подтверждения. |
| Декларативный файл с полным желаемым состоянием | Удобно тиражировать раскладку. Нужны политика удаления отсутствующих виджетов, сопоставление идентификаторов, хранение состояния и отчёт о частичном применении | Имеет смысл как отдельный workflow после проверки конкурентных записей и спроса на тиражирование. |
| CRUD по намерению плюс обнаружение целей и каталога | Один вызов соответствует одному наблюдаемому изменению. Клиент может продолжить с уже полученных ID и ревизий | Выбран. Проектирование и последовательность шагов остаются у агента. Один серверный вызов объединяет детерминированные чтения для валидации записи. |

### Путь пользователя

| Намерение | Что делает агент | Что получает пользователь |
|---|---|---|
| «Спроектируй дашборд для синка» | Уточняет решения и источники. Использует `list_projects`, при необходимости `list_teams`, затем `list_dashboards`, `list_dashboard_widget_types` и `get_query_results` для известных сохранённых запросов. | Предложение с назначением, областью, раскладкой, источниками и известными ограничениями. Если запрос требует только проектирования, цикл заканчивается на предложении. |
| «Создай согласованный дашборд» | Создаёт пустой дашборд, сохраняет ID, добавляет виджеты по одному, перечитывает дашборд. | Имя, область, ссылка при наличии, перечень созданных виджетов и конкретные незавершённые шаги. |
| «Измени этот дашборд» | Выбирает точный ID в нужной области, читает текущие значения и ревизию. Для перемещения читает сетку. Записывает только выбранную правку. | Применённые значения и новая ревизия. На конфликте пользователь видит, что перечитать перед повтором. |
| «Удали виджет / дашборд» | Читает точную цель. Указывает имя, область и для дашборда число удаляемых виджетов. При неоднозначном намерении уточняет цель до записи. | Результат удаления по ID. Для дашборда видно каскадное последствие. |

При совпадении имён агент показывает варианты с областью и ID. Без явного выбора агент может продолжить чтение и планирование. Совпадение имени само по себе не означает совпадения объекта. В примере командного синка полезно сначала проверить пару сохранённых запросов и показать их назначение и объём. Нулевой результат доступного запроса допустим. Для выборки ключевых требований подпись должна отражать ограниченный охват запроса. Доступ PAT к запросу и рендеринг для другого пользователя — отдельные факты. [Требования к доступу](https://learn.microsoft.com/en-us/azure/devops/report/dashboards/faqs?view=azure-devops), [поведение Query Tile](https://learn.microsoft.com/en-us/azure/devops/boards/queries/organize-queries?view=azure-devops#add-a-query-tile-to-a-dashboard).

## Контракт

### Идентичность, область и общие правила

- Сервер и коллекция берутся из действующей конфигурации клиента. `ProjectSelector` в списках — явное имя или GUID проекта. Имя разрешается через Core Projects Get Project, поиск по точному имени. `ProjectRef = {id, name}`. Объектная операция принимает `scope` с каноническим `project_id`. Дефолт проекта из status можно предложить пользователю при выборе, область в аргументах всё равно явная.
- Ответ каталога дашбордов считается полным, если upstream прислал `count`: значение должно совпасть с числом элементов в `value`. Несовпадение возвращается как публичная ошибка `upstream_rejected`; частичный список нельзя выдавать за полный. Внутренний `DashboardClientErrorKind::UnexpectedResponse` отображается в этот публичный токен.
- `Scope` — один из `{kind:"project",project_id}` и `{kind:"team",project_id,team_id}`. `DashboardRef = {scope,dashboard_id}`, `WidgetRef = {scope,dashboard_id,widget_id}`. Поля этих объектов передаются в корне входа. Успешные ответы объектных операций включают scope самой цели. GUID — стандартная строка с дефисами, вывод lowercase, нулевой GUID запрещён для входных ID. Для известных ID аргументы не принимают имена, произвольные URL или пути.
- Команда для создания проверяется через Core Get Team в указанном проекте. Чтение и изменение существующего объекта проверяют совпадение scope и ID в upstream данных. Если GET не несёт scope, его можно подтвердить по списку дашбордов указанного проекта. Список не может опровергнуть несовпадающий `groupId` из GET. Неизвестная область, несовпадение команды или невозможность сопоставить объект блокируют запись. Для проекта удостоверяется `dashboardScope=project` и отсутствие реального `groupId`; для команды — `project_Team` с соответствующим `groupId`. Если уже применённый POST возвращает противоречивый scope, ответ классифицируется как `write_result_unavailable` с `write_outcome=applied`. `ownerId` проектного дашборда не является ID команды.
- Все входы и вложенные объекты закрыты для неизвестных полей. Необязательные поля опускаются. `null` принимается только в явно отмеченных полях. Пустые patch-объекты отклоняются. Для аргументов изменений отсутствующее поле сохраняет своё значение. Для новых имён применяется trim и проверка управляющих символов. При подтверждении удаления исходное имя сравнивается буквально. Непрозрачные настройки передаются без преобразования.
- Локальные ограничения контракта, Azure DevOps может отклонить более узким правилом. Новые имена 1–128 Unicode-символов, буквальное `confirm_name` 1–1024, описание 0–1024, строка поиска 1–128, ID contribution 1–256, токены версии 1–256 без управляющих символов. Для сырой конфигурации предел 65 536 Unicode-символов и 65 536 байт UTF-8. Для координат и размеров локальный диапазон определён ниже. API-сообщения, журналы и текст терминала фильтруются. Настройки и Markdown могут содержать произвольный пользовательский контент, поэтому их нельзя считать инструкциями для агента.
- `PageInput` — `offset` 0–1 000 000 (по умолчанию 0), `limit` 1–100 (25). `Page<T> = {items:T[],offset,limit,next_offset,total?}`. `next_offset` — число или `null`. Для Teams запрашиваем `limit+1` через upstream `$top/$skip` и проверяем `count` страницы, если он присутствует. Неизвестный `total` опускаем. Для остальных списков сортируем, фильтруем и делим полный видимый ответ, выдаём `total`. Это пагинация актуального списка, при параллельных изменениях страницы могут сдвигаться. Если продолжение выходит за максимальный offset, возвращается `response_too_large`. Неизвестная форма ответа или неполный upstream-набор возвращает ошибку вместо пустого списка. Полный ответ означает полноту в рамках видимости вызывающего.
- Объекты `DashboardSummary`, `Dashboard` и `WidgetSummary` возвращают удобочитаемое имя и ID. Поля с `?` ниже опускаются при отсутствии. `web_url` берётся из проверенной ссылки портала из upstream либо строится по подтверждённому маршруту для профиля сервера. Пока маршрут портала не проверен, REST-адаптер опускает `web_url`. Ссылки не используются как REST target.

### Операции и объявления MCP

Параметры в таблице дополняют общие правила. Формулировка в третьем столбце задаёт содержание `description`. Приведённые имена применяются одинаково во всех поддерживаемых ревизиях.

| Tool | Вход | Назначение в `description` | Данные результата |
|---|---|---|---|
| `list_teams` | `project, PageInput` | List visible teams in a project. Use the returned project and team IDs for a team dashboard scope. | `{project, teams:Page<{id,name}>}` |
| `list_dashboards` | `project, scope_kind? ("all"\|"project"\|"team", default all), team_id?, name_contains?, PageInput` | Find visible dashboards by project, scope or name. Use the returned scope and ID to read or change a dashboard. | `{project, dashboards:Page<DashboardSummary>}` |
| `get_dashboard` | `DashboardRef, PageInput` | Read dashboard metadata and a page of its widget layout. Get current revisions before editing or deleting. | `{dashboard:Dashboard, widgets:Page<WidgetSummary>}` |
| `create_dashboard` | `scope, name, description?, refresh_enabled? (default false)` | Create an empty project or team dashboard. Use the returned scope and ID to add widgets. | `{dashboard:Dashboard}` |
| `update_dashboard` | `DashboardRef, expected_revision, changes:{name?,description?,refresh_enabled?}` | Change dashboard metadata at an observed revision. Use widget tools for layout or settings changes. | `{dashboard:Dashboard, changed:boolean}` |
| `delete_dashboard` | `DashboardRef, expected_delete_revision, confirm_name` | Delete a dashboard and all its widgets. Read the dashboard and confirm its exact name and observed delete revision first. | `{dashboard:DashboardRef,name,observed_widget_count,deleted:true}` |
| `list_dashboard_widget_types` | `project_id, search?, include_unavailable? (default false), PageInput` | Look up widget types reported by the project catalog, including allowed sizes and available configuration modes. | `{project_id, widget_types:Page<WidgetType>}` |
| `get_dashboard_widget` | `WidgetRef, include_settings? (default false)` | Inspect one widget and its revision. Request its opaque settings only when needed for configuration. | `{widget:Widget}` |
| `add_dashboard_widget` | `DashboardRef, contribution_id, name, position, size, configuration?` | Add one catalog widget at specified grid coordinates. Look up its contribution ID, supported sizes and configuration modes first. | `{widget:WidgetSummary}` |
| `update_dashboard_widget` | `WidgetRef, expected_revision, changes:{name?,position?,size?,configuration?}` | Rename, move, resize or reconfigure one widget at an observed revision. Omitted fields are preserved. | `{widget:WidgetSummary, changed:boolean}` |
| `delete_dashboard_widget` | `WidgetRef, expected_revision, confirm_name` | Remove one widget. Read its exact name and revision first. Removing the widget leaves the dashboard and its source data in place. | `{widget:WidgetRef,name,deleted:true}` |

`team_id` для `list_dashboards` допустим при `scope_kind=team`. `name_contains` и `search` применяют Unicode lowercase + substring. Дашборды сортируются по lowercase имени и ID, каталог по lowercase имени и contribution ID (неразрешённые ID идут последними при совпадении имён), виджеты по строке, столбцу и ID, виджеты без координат идут последними. `list_teams` сохраняет порядок upstream.

Optional MCP input values are omitted when unchanged; explicit `null` is
`invalid_input`. `changes` on metadata or widget update must contain at least
one field. `settings: null` on widget update is the deliberate exception: it
represents a clear request and returns `unsupported_configuration` before an
Azure request because the verified Server ignores null in PATCH. `team_id` on
dashboard listing is valid only with `scope_kind: "team"`.

- `DashboardSummary = DashboardRef + {name,description?,web_url?}`. `Dashboard = DashboardSummary + {refresh_enabled?, revision?, widget_count?, delete_revision?}`. `widget_count` берётся из полного набора при чтении либо из проверенного ответа записи. `delete_revision` выдаётся только в `get_dashboard`, когда доступен полный снимок и dashboard ETag; для виджета без ETag используется dashboard ETag. `revision` — ETag тела Dashboard. Пустая строка в `changes.description` очищает описание. `changes.refresh_enabled=false` выключает автообновление. REST `refreshInterval=0` означает выключенное обновление. При включении сохраняем уже заданный положительный интервал, иначе запрашиваем 5 минут. Если `refreshInterval` отсутствует, запись метаданных требует явного `refresh_enabled`. Запрос с уже сохранёнными значениями возвращает `changed:false` без записи. [Автообновление](https://learn.microsoft.com/en-us/azure/devops/report/dashboards/dashboards?view=azure-devops#rename-delete-and-automatic-refresh).
- `WidgetSummary = WidgetRef + {name,contribution_id?,position?,size?,revision?}`. `revision` — ETag Widget. `Widget = WidgetSummary + {settings?,settings_version?}`. При `include_settings=true`, `settings:null` означает явный null upstream, отсутствие поля означает отсутствие сведений. `settings_version = {major,minor,patch}` из неотрицательных целых до 2 147 483 647. Ограничение настроек на выходе тоже 65 536 байт. Превышение при явном запросе настроек возвращает `response_too_large`. Успехи операций записи содержат фактическую форму ответа без сырой конфигурации.
- `WidgetType = {contribution_id?,name,description?,visible?,enabled?,allowed_sizes,configuration_modes}`. Для записи используется глобальный `contributionId` из каталога. Устаревший `typeId` и GUID расширения ему не эквивалентны. Если старый каталог не раскрывает глобальный идентификатор и его нельзя однозначно подтвердить в метаданных вклада, запись отображается с пустыми `configuration_modes`, без `contribution_id`. Пропущенные статусы означают неизвестное состояние. По умолчанию возвращаются явно видимые и включённые. `include_unavailable=true` включает остальные. Каталог запрашивается с REST `$scope=project_Team` в контексте проекта. Это `WidgetScope` API каталога с другими значениями и смыслом, чем `DashboardScope`. Доступность в конкретном дашборде и возможность рендеринга определяются Azure DevOps. [Метаданные и значения WidgetScope](https://learn.microsoft.com/en-us/rest/api/azure/devops/dashboard/widget-types/get-widget-types?view=azure-devops-rest-7.1).
- `position={row,column}` — целые 0–999, `size={rows,columns}` — целые 1–1 000. Пользовательские координаты нулевые. Адаптер проверяет соответствие принятой системе координат на профиле, соблюдает более узкие ограничения Azure DevOps. Для добавления и изменения размера размер должен присутствовать в `allowed_sizes`. Пересечение прямоугольников проверяется по полной сетке с исключением изменяемого виджета и допускает касание границ. При неполной сетке операция раскладки блокируется. Сетка нужна при фактическом изменении позиции или размера. Каталог проверяется при фактическом изменении размера. Проверка сетки — снимок, возможна гонка с изменением другого виджета.
- `configuration_modes` содержит только `default` и `opaque`. `configuration` использует дискриминатор `mode`. Для добавления при отсутствии `configuration` используется `{mode:"default"}` и опускаются настройки. У сохранённого виджета может потребоваться настройка в UI. Для opaque add разрешён `{mode:"opaque",settings:string,settings_version?}`; строка settings обязательна. Для opaque update `settings` может быть строкой или явным `null`: строка передаётся как payload, `null` классифицируется как `unsupported_configuration` до обращения к Azure, потому что проверенный Server игнорирует null в PATCH. При обновлении с опущенной версией формата сохраняется прежняя. Проверка синтаксиса JSON внутри настройки не применяется. Query Tile остаётся обычным catalog contribution: typed `query_id` workflow не входит в контракт, пока целевой UI не подтвердит, что созданная и изменённая плитка отображает выбранный запрос. Известный settings payload можно передать как `opaque`; это не обещает валидность или отображение для другого профиля.

### Запись, полномочия и восстановление

1. **Создание и добавление.** Одна операция — один POST. Форма Basic auth выбирается до POST, по умолчанию пустой username и PAT в password. При add сервер читает целевой дашборд и каталог, проверяет позицию, размер и конфигурацию. Имена не являются ключом идемпотентности. Автоматическая повторная отправка, переключение метода аутентификации после отправки и перебор REST-версий для записи запрещены. При недостоверном исходе создать/добавить повторно можно только после разбора текущего состояния. Если похожих кандидатов несколько, агент показывает их, не объявляя найденное совпадение результатом предыдущей записи.
2. **Редактирование дашборда.** Сверить `expected_revision` с текущей версией. Если значимых изменений нет, вернуть `changed:false` без PUT. Иначе сформировать PUT из актуальных изменяемых метаданных, сохраняя поддерживаемые сервером поля, включая позицию. Передать точный `eTag` ресурса в теле. Поле `widgets` всегда отсутствует. `widgets:[]` означало бы замену коллекции на пустую. Устаревший ETag отклоняется без автоматического повторного чтения и записи с новой версией.
3. **Редактирование виджета.** Сверить индивидуальный ETag. Для позиции и размера проверить итоговые координаты на полном снимке. Отправить PATCH с неизменным `id`, `eTag` виджета и выбранными полями. Если проверенный профиль требует `dashboard.eTag` для layout, передать свежий ETag дашборда из того же чтения, которым проверили сетку. Такой токен не подменяет индивидуальный ETag. Проверить сохранение незатронутых настроек и реакцию на устаревшую версию; явный null-clear до PATCH блокируется как `unsupported_configuration`. Если профиль не позволяет сохранить состояние или защитить update, отказ `unsupported_operation`.
4. **Удаление виджета.** До DELETE прочитать текущий виджет в указанном дашборде и сопоставить имя и ETag. **Удаление дашборда.** Вычислить `delete_revision` из полного снимка, включая scope, ID, ETag дашборда и отсортированные пары ID/ETag его виджетов. Формат — `v1:` + lowercase SHA-256 от UTF-8 JSON массива `[collection_base, scope_kind, project_id, team_id_or_null, dashboard_id, dashboard_etag, [[widget_id,widget_etag],...]]` без пробелов. `collection_base` — нормализованный REST base из построителя URL, без завершающего слеша, query и fragment. При отсутствии любой требуемой версии токен опускается, операция блокируется. Перед DELETE перечитать полный снимок, сравнить токен и точное имя. Для обоих удалений имя из GET передаётся буквально и регистр значим. `confirm_name` фиксирует цель. Он не удостоверяет согласие человека и не меняет полномочий. Microsoft не документирует условный DELETE для этих endpoints. Проверка обнаруживает изменения до снимка, между последним чтением и DELETE остаётся гонка. Клиент показывает её в подтверждении удаления. Удаление дашборда каскадно удаляет его виджеты. Удаление виджета оставляет запросы и WorkItem.
5. **Обрыв и частичный результат.** Составление дашборда — последовательность независимых записей. После подтверждённой записи сохраняются возвращённые ID. При добавлении с настройками по умолчанию клиент сообщает, что сохранение виджета не подтверждает готовность его данных. Если очередной шаг упал, дашборд и подтверждённые виджеты показываются пользователю. Клиент перечитывает состояние и согласует оставшиеся шаги. Уже применённые изменения сохраняются. Ошибка после 2xx с непригодным телом — `write_result_unavailable` с `write_outcome:"applied"`. Потеря ответа, таймаут после начала отправки или неясный 5xx — `write_outcome_unknown`. При отмене MCP вызова или завершении процесса клиент может вообще не получить результат. К нему применяется тот же порядок сверки. Успех одиночной операции определяется ответом Azure DevOps, его подтверждение для итогового сценария — отдельным чтением.
6. **Доступ.** Используется существующий PAT, разрешения проекта, команды и дашборда проверяет Azure DevOps. Документируем Dashboard read `vso.dashboards`, Dashboard write `vso.dashboards_manage`, Core project/team read и Work Item read для проверки query. Успешные status и discovery не доказывают доступ на запись. ACL и scopes других пользователей код не меняет. Не выводим headers, тело upstream-ошибки, параметры аутентификации и содержимое настроек в логи. [Конкурентность Azure](https://learn.microsoft.com/en-us/rest/api/azure/devops/dashboard/?view=azure-devops-rest-7.1), [замена Dashboard](https://learn.microsoft.com/en-us/rest/api/azure/devops/dashboard/dashboards/replace-dashboard?view=azure-devops-rest-7.1), [PATCH Widget](https://learn.microsoft.com/en-us/rest/api/azure/devops/dashboard/widgets/update-widget?view=azure-devops-rest-7.1), [DELETE Dashboard](https://learn.microsoft.com/en-us/rest/api/azure/devops/dashboard/dashboards/delete?view=azure-devops-rest-7.1), [DELETE Widget](https://learn.microsoft.com/en-us/rest/api/azure/devops/dashboard/widgets/delete?view=azure-devops-rest-7.1), [ACL дашборда](https://learn.microsoft.com/en-us/azure/devops/report/dashboards/dashboard-permissions?view=azure-devops).

### CLI

Сохраняем существующую форму верхнеуровневых команд с дефисами, поэтому имя в `--help`, команде и карте встроенного навыка совпадает. В справке все новые команды собираются в секцию `Dashboards`. `--json` остаётся глобальным.

| CLI | Аргументы поверх общих |
|---|---|
| `list-teams` | `--project NAME_OR_ID`, `--offset`, `--limit` |
| `list-dashboards` | `--project NAME_OR_ID`, `--scope-kind all\|project\|team`, `--team-id UUID`, `--name-contains TEXT`, `--offset`, `--limit` |
| `get-dashboard DASHBOARD_ID` | Scope, `--offset`, `--limit` |
| `create-dashboard` | Scope, `--name NAME`, `--description TEXT`, `--refresh-enabled true\|false` |
| `update-dashboard DASHBOARD_ID` | Scope, `--if-revision TOKEN`, один или более из `--name`, `--description`, `--refresh-enabled true\|false` |
| `delete-dashboard DASHBOARD_ID` | Scope, `--if-delete-revision TOKEN`, `--confirm-name NAME` или TTY-подтверждение |
| `list-dashboard-widget-types` | `--project-id UUID`, `--search TEXT`, `--include-unavailable`, `--offset`, `--limit` |
| `get-dashboard-widget DASHBOARD_ID WIDGET_ID` | Scope, `--include-settings` |
| `add-dashboard-widget DASHBOARD_ID` | Scope, `--contribution-id ID`, `--name NAME`, Position, Size, Configuration при необходимости |
| `update-dashboard-widget DASHBOARD_ID WIDGET_ID` | Scope, `--if-revision TOKEN`, один или более из `--name`, Position, Size, Configuration |
| `delete-dashboard-widget DASHBOARD_ID WIDGET_ID` | Scope, `--if-revision TOKEN`, `--confirm-name NAME` или TTY-подтверждение |

- Scope в CLI — `--project-id UUID --scope project\|team`, плюс обязательный `--team-id UUID` при `--scope team`. Position — парные `--row --column`. Size — парные `--rows --columns`. Configuration — `--settings-file FILE` (UTF-8, `-` означает stdin без TTY) или `--clear-settings` (только update). `--settings-version MAJOR.MINOR.PATCH` разрешён с file и clear. Пустой файл означает пустую строку. `--description ''` передаёт пустую строку. `--query-id` не поддерживается до проверки отображения Query Tile в целевом UI; catalog settings остаются opaque.
- Human output выводит область, имя, ID и версии рядом с объектом, для get также сетку с колонками row, column, rows, columns. Для страниц выводит фактический диапазон и следующий offset при наличии. Для очистки и отмены полезно видеть точную цель. При TTY без `--json` и `--confirm-name` CLI перечитывает цель, сверяет переданный токен и показывает имя, ID, область, ревизию, число виджетов при каскаде и ограничение проверки конкурентности. Затем просит ввести точное имя. EOF или отказ завершают операцию. При `--json` и вне TTY prompt отсутствует. После любого подтверждения общая операция заново проверяет актуальность снимка и имя.
- Успех с `--json` — один объект в stdout и exit 0. Ошибки выполнения — один объект в stderr и пустой stdout, exit 3 для `confirmation_required`, exit 1 для остальных. `clap` отвечает за синтаксические ошибки и exit 2. Ошибки чтения настроек и конфигурации клиента после разбора команды попадают в структурированный ответ dashboard CLI.
- `ado-cli skills get core --ref references/dashboards.md` описывает workflow, включая проверку каталога и восстановление после обрыва. В `commands.md` остаётся официальный command map и reason tokens. Встроенный CLI-навык доступен независимо от поддержки MCP Skills в хосте.

### Единый результат и разделение ошибок

Обе поверхности используют `{ok:true,data:T}` или `{ok:false,reason,detail,hint,write_outcome?,retry_after_seconds?}`. MCP outputSchema требует поля соответствующей ветки по значению `ok`. Поля `write_outcome` относятся к мутациям и принимают `not_applied|unknown|applied`. `hint` объясняет следующее действие. Коды стабильны, тексты предназначены для чтения. `Retry-After` разбирается как delta-seconds или HTTP-date; нулевое значение и дата в прошлом означают немедленный retry и сообщаются как 0 секунд. Поле не служит разрешением на повторный POST.

| `reason` | Условие и следующий шаг |
|---|---|
| `invalid_input`, `configuration_error` | Исправить указанное поле, flags, параметры подключения или файл настроек. |
| `unauthenticated`, `access_denied` | Проверить PAT, права на целевую область и соответствующий scope. Сервер может маскировать отказ как 404. |
| `not_found`, `scope_unverified` | Перечитать список в нужном проекте. Неверная область не ведёт к попытке записи в другую. |
| `confirmation_required` | Передать точное имя полученной цели, сохранив прочитанную ревизию. |
| `revision_conflict`, `revision_unavailable` | Перечитать конкретный объект, заново показать изменения. Для недоступной версии предложить веб-интерфейс. |
| `layout_conflict` | Перечитать сетку и выбрать свободную позицию. |
| `widget_type_unavailable`, `unsupported_configuration` | Перечитать каталог и выбрать поддерживаемый формат конфигурации. |
| `unsupported_api_version`, `unsupported_operation` | Вывести диагностированный профиль или ограничение. Версию менять только по данным о сервере. Общий 404 сам по себе не доказательство версии. |
| `upstream_rejected`, `upstream_unavailable`, `throttled`, `response_too_large` | Соответственно исправить подтверждённое отклонение Azure, повторить чтение после восстановления связи или окна throttling, либо сузить запрос, если это уменьшит ответ. |
| `write_outcome_unknown`, `write_result_unavailable` | Перечитать целевую область. Для create искать кандидатов через list, для add через get dashboard, для update и delete через чтение по ID. |

Доменные отказы, включая неверные аргументы известного инструмента, возвращаются с `isError:true` и структурированным объектом, который соответствует объявленному `outputSchema`. Для text-only хостов передаётся сериализованный JSON того же объекта. Успех — `isError:false` или отсутствие флага по правилам SDK. JSON-RPC ошибки обрабатывает протокольный слой для неверного сообщения, версии, метода или имени инструмента согласно ревизии. Для обеих эпох `inputSchema` и `outputSchema` имеют корневой тип object, success/error различаются по `ok`. [MCP Tools 2025](https://modelcontextprotocol.io/specification/2025-11-25/server/tools), [MCP Tools 2026](https://modelcontextprotocol.io/specification/2026-07-28/server/tools).

**Успех get-dashboard.** Страница из одного виджета, с доступной ревизией удаления. Токен примера рассчитан для `https://dev.azure.com/demo`.

```json
{
  "ok": true,
  "data": {
    "dashboard": {
      "scope": {"kind":"project","project_id":"10000000-0000-4000-8000-000000000001"},
      "dashboard_id": "10000000-0000-4000-8000-000000000002",
      "name": "Release sync",
      "revision": "7",
      "widget_count": 1,
      "delete_revision": "v1:b147e5704befca0350ae9a4c531e0dd4182f98cb02338eba2e41445f3e79be60"
    },
    "widgets": {
      "items": [{
        "scope": {"kind":"project","project_id":"10000000-0000-4000-8000-000000000001"},
        "dashboard_id": "10000000-0000-4000-8000-000000000002",
        "widget_id": "10000000-0000-4000-8000-000000000003",
        "name": "Key requirements",
        "position": {"row":0,"column":0},
        "size": {"rows":1,"columns":1},
        "revision": "3"
      }],
      "offset": 0,
      "limit": 25,
      "next_offset": null,
      "total": 1
    }
  }
}
```

**Конфликт update-dashboard.** Наблюдаются изменения после версии, переданной клиентом.

```json
{
  "ok": false,
  "reason": "revision_conflict",
  "detail": "The dashboard changed after revision 7.",
  "hint": "Read the dashboard again and review the intended changes before retrying.",
  "write_outcome": "not_applied"
}
```

**Неопределённый результат add-dashboard-widget.** Запрос мог достичь сервера, ответа нет.

```json
{
  "ok": false,
  "reason": "write_outcome_unknown",
  "detail": "Azure DevOps did not confirm whether the widget was added.",
  "hint": "Read the dashboard and inspect matching widgets and their positions before another add.",
  "write_outcome": "unknown"
}
```

**MCP вызовы из сценария.** Ниже объекты параметров `tools/call`. Метаданные версии передаёт транспортный адаптер.

```json
{
  "name": "create_dashboard",
  "arguments": {
    "scope": {"kind":"project","project_id":"10000000-0000-4000-8000-000000000001"},
    "name": "Release sync",
    "description": "Key requirements for the release sync"
  }
}
```

```json
{
  "name": "update_dashboard_widget",
  "arguments": {
    "scope": {"kind":"project","project_id":"10000000-0000-4000-8000-000000000001"},
    "dashboard_id": "10000000-0000-4000-8000-000000000002",
    "widget_id": "10000000-0000-4000-8000-000000000003",
    "expected_revision": "3",
    "changes": {"position":{"row":1,"column":0}}
  }
}
```

```json
{
  "name": "delete_dashboard_widget",
  "arguments": {
    "scope": {"kind":"project","project_id":"10000000-0000-4000-8000-000000000001"},
    "dashboard_id": "10000000-0000-4000-8000-000000000002",
    "widget_id": "10000000-0000-4000-8000-000000000003",
    "expected_revision": "3",
    "confirm_name": "Key requirements"
  }
}
```

В примерах правка и удаление используют один исходный снимок для независимых сценариев. При последовательном выполнении версия для удаления берётся из нового чтения.

**CLI workflow.** ID и ревизии ниже читаются из предыдущих результатов. Этот пример создаёт виджет с настройками по умолчанию; он не настраивает Query Tile. Typed `query_id` workflow ждёт проверки отображения в портале. Для переноса уже известных настроек используйте `opaque` mode.

```sh
ado-cli list-dashboards --project 'Delivery' --name-contains 'release' --json
ado-cli list-dashboard-widget-types --project-id "$project" --search 'Query Tile' --json
ado-cli get-query-results --project Delivery --query-id "$query" --limit 5 --json
ado-cli create-dashboard --project-id "$project" --scope project --name 'Release sync' --json
ado-cli add-dashboard-widget "$dashboard" --project-id "$project" --scope project \
  --contribution-id "$query_tile_contribution" --name 'Key requirements' \
  --row 0 --column 0 --rows 1 --columns 1 --json
ado-cli get-dashboard "$dashboard" --project-id "$project" --scope project --json
ado-cli update-dashboard "$dashboard" --project-id "$project" --scope project \
  --if-revision "$revision" --description 'Key requirements for the release sync' --json
ado-cli get-dashboard "$dashboard" --project-id "$project" --scope project --json
ado-cli delete-dashboard "$dashboard" --project-id "$project" --scope project \
  --if-delete-revision "$delete_revision" --confirm-name 'Release sync' --json
```

## MCP, REST и границы проверки

### MCP

- `ado-mcp` работает через stdio и использует `rmcp 3.12.0`, как зафиксировано в Cargo manifest и lockfile.
- Subprocess-тесты проверяют инициализацию, `tools/list`, `tools/call` и поведение capabilities для ревизий `2025-11-25` и `2026-07-28`. Это проверка протокола и процесса сервера, а не совместимости со всеми MCP-хостами. Приёмка на Codex CLI отложена.
- Read-инструменты объявляют `readOnlyHint:true`, `destructiveHint:false`, `idempotentHint:true`. Create/add объявляют `false,false,false`; update/delete — `false,true,false`; для всех dashboard-инструментов `openWorldHint:true`. Сервер самостоятельно проверяет scope, ревизии, сетку, каталог и подтверждение удаления.
- Dashboard JSON-схемы и runtime DTO проверяются contract-тестами. Штатные ссылки для подробного agent workflow находятся во встроенном CLI skill `references/dashboards.md`.

### Azure DevOps

Dashboard REST реализован отдельным `AzureDashboardClient` на `reqwest`, за портом `DashboardClient`. Это сохраняет разные `api-version` для Dashboard, Widgets и каталога и различает отсутствие списка виджетов от пустого списка. Work Item операции продолжают использовать generated SDK; dashboard transport отключает redirect и автоматические повторы записи, ограничивает время и размер ответа и классифицирует исход записи. Решение зафиксировано в [ADR-0018](adr/0018-dashboard-rest-client-boundary.md).

REST-путь собирается из проверенного collection/organization base. Для Services организация может уже находиться в пути `ADO_BASE_URL`; совпадающий `ADO_ORGANIZATION` не добавляется повторно. Старый URL `https://{org}.visualstudio.com` также уже содержит организацию в имени хоста. В примерах `P` — сегмент project GUID, `T` — сегмент team GUID, когда scope team, `D` — dashboard GUID, `W` — widget GUID.

| Ресурс | Метод и путь после base | Профиль REST |
|---|---|---|
| Project/Team | GET `_apis/projects/{project}`, GET `_apis/projects/P/teams[/{team_id}]` | stable X.Y |
| Dashboard directory | GET `P/_apis/dashboard/dashboards` | X.Y-preview.3 |
| Dashboard | POST `P[/T]/_apis/dashboard/dashboards`, GET/PUT/DELETE `P[/T]/_apis/dashboard/dashboards/D` | X.Y-preview.3 |
| Widgets | GET/POST `P[/T]/_apis/dashboard/dashboards/D/widgets`, GET/PATCH/DELETE `P[/T]/_apis/dashboard/dashboards/D/widgets/W` | X.Y-preview.2 |
| Widget catalog | GET `P/_apis/dashboard/widgettypes?$scope=project_Team` | X.Y-preview.1 |
| Saved query | GET `P/_apis/wit/queries/{query_id}` | stable X.Y |

Клиент реализует профили 6.0, 7.0 и 7.1; для Dashboard, Widgets и каталога он добавляет суффиксы `preview.3`, `preview.2` и `preview.1`, а Core/WIT используют базовый `major.minor`. По официальному сопоставлению Server 2020 использует 6.0, Server 2022 — 7.0, Server 2022.1 и Services — 7.1. Без override Services использует 7.1, другие endpoints — 6.0. Поведение каждого профиля проверяется fixture/wire тестами; наличие профиля в коде само по себе не означает live-приёмку соответствующего сервера. [Microsoft SDK 6.0 Dashboard](https://github.com/microsoft/azure-devops-python-api/blob/6.0.0b4/azure-devops/azure/devops/v6_0/dashboard/dashboard_client.py), [Microsoft SDK 7.0 Dashboard](https://github.com/microsoft/azure-devops-python-api/blob/86c9a559fc4ab309df21e674b236a542f9e77f89/azure-devops/azure/devops/v7_0/dashboard/dashboard_client.py), [REST Dashboard 7.1](https://learn.microsoft.com/en-us/rest/api/azure/devops/dashboard/dashboards?view=azure-devops-rest-7.1), [REST Widgets 7.1](https://learn.microsoft.com/en-us/rest/api/azure/devops/dashboard/widgets?view=azure-devops-rest-7.1), [REST API version mapping](https://learn.microsoft.com/en-us/rest/api/azure/devops/?view=azure-devops-rest-7.1).

### Типичные REST-запросы и ограничения

| Операция | Типичный REST-поток без повтора чтения |
|---|---|
| Список команд или дашбордов | Разрешение проекта при необходимости и чтение коллекции. |
| Получение дашборда | GET дашборда; дополнительный GET Widgets, если сервер не вложил список. |
| Получение виджета | Проверка области родительского дашборда и GET виджета. |
| Создание дашборда | Один POST; для team scope предварительно проверяется команда. |
| Изменение или удаление дашборда | Чтение объекта и одна запись; при удалении при необходимости читается полный список виджетов. |
| Добавление виджета | Чтение дашборда и каталога, затем один POST. |
| Изменение или удаление виджета | Чтение дашборда и виджета, затем одна запись; проверка сетки или размера может читать Widgets и каталог. |

На запрос отводится до 8 секунд в рамках 15-секундного бюджета операции. Декодированное тело ограничено 16 MiB. Чтение можно повторить не более одного раза, если задержка `Retry-After` помещается в оставшийся бюджет; запись отправляется один раз. В runtime логируются профиль, число попыток, длительность и классификация результата. Это ограничители работы API, а не performance-test acceptance criteria.

## Проверка реализации и открытые границы

- Автоматизированные проверки используют `wiremock`, sanitized fixtures, CLI subprocess и MCP stdio subprocess; они охватывают REST маршруты, версии, DTO/схемы, результат операций и командный parity.
- На Azure DevOps Server 2020 выполнялся live CRUD проход. Профиль API 7.0 / Server 2022, проверка на Codex CLI и отображение виджетов в портале отложены. Профиль 7.0 в фикстурах подтверждает форму протокола, но не реальную совместимость с сервером.
- Query Tile принимается как каталоговый тип и opaque settings payload. Пока отображение в портале не подтверждено, CLI/MCP не предлагают typed `query_id` workflow.
- Windows CLI build в PR CI отложен. Производительные замеры и performance-тесты не входят в область проекта.

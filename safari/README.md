# Safari webpage translation / Переклад сторінок Safari

The shared web extension supports iPhone, iPad and Mac. It uses the provider,
model and API key configured in the containing DeepL-oFM app. It does not
replace Safari's built-in page translator; open **DeepL-oFM** from Safari's
extensions menu to use it.

Спільне розширення працює на iPhone, iPad і Mac та використовує сервіс, модель
і ключ доступу, налаштовані в основному застосунку DeepL-oFM. Воно додає власну
дію в меню розширень Safari. Для запуску виберіть у цьому меню **DeepL-oFM**.

## Request limits / Обмеження сервісів

Protected model IDs, URLs, email addresses and numeric-only cells are preserved without sending a translation request. Ordinary prose still requires a validated translation.
After a short request limit, the page keeps completed text, shows a countdown and makes up to three consecutive retries (at least two seconds apart). A server-requested wait over 90 seconds stops automatically. Stop, navigation and showing the original cancel pending retries. Starting again after an error with the same language keeps completed fragments. Error messages identify both providers using safe categories, without exposing credentials or server responses.

Захищені назви моделей, адреси, електронна пошта й числові комірки зберігаються без запиту на переклад. Звичайний текст, як і раніше, потребує перевіреного перекладу.
Після короткого ліміту сторінка зберігає готовий текст, показує відлік і робить до трьох послідовних повторів з інтервалом щонайменше дві секунди. Якщо сервіс просить чекати понад 90 секунд, автоматичні спроби припиняються. Зупинка, перехід і повернення оригіналу скасовують очікування. Повторний запуск після помилки з тією самою мовою зберігає готові фрагменти. Повідомлення пояснює причини відмови обох сервісів без ключів і тексту серверних відповідей.

## Repeated text, pages and slow models / Повторюваний текст, сторінки й повільні моделі

- Repeated or returning text reuses its translation from memory (up to 1,000 units, for this page only). Changing provider settings clears it when you press **Translate page** again.
- Text that a site keeps rewriting in one place, such as a countdown, is sent less and less often, then waits until it stays unchanged for 30 seconds. A hidden tab sends nothing.
- Section links and rewrites of the same address keep translating; a new route stops it. Starting again after Stop with the same page and language continues without resending finished text.
- One answer may take 30 seconds from a cloud service and 120 seconds from a local or home-network model. After that the page says the model is slow or still loading and offers Retry.
- Submit buttons that have a `name` keep their label, because the browser sends it with the form.

- Повторюваний або повернутий текст бере готовий переклад із пам'яті (до 1000 фрагментів, лише для цієї сторінки). Після зміни налаштувань сервісу наступне натискання **Перекласти сторінку** очищує цю пам'ять.
- Текст, який сайт постійно змінює в тому самому місці, як-от зворотний відлік, надсилається дедалі рідше, а потім чекає 30 секунд без змін. Прихована вкладка нічого не надсилає.
- Перехід до розділу чи та сама адреса не зупиняють переклад; нова сторінка застосунку зупиняє. Повторний запуск після зупинки з тією самою сторінкою й мовою не надсилає готовий текст знову.
- На одну відповідь хмарний сервіс має 30 секунд, а локальна модель чи модель у домашній мережі 120. Потім сторінка пише, що модель повільна або ще завантажується, і пропонує повторити.
- Кнопки надсилання форми з атрибутом `name` зберігають свій напис, бо браузер надсилає його разом із формою.

## Local Apple translation / Локальний переклад Apple

On macOS 26 / iOS 26 or newer, **Prefer local Apple translation** in the main
app tries installed language models first. On 26.4+, it explicitly uses the
low-latency strategy. No models are downloaded automatically. A missing pair,
uncertain source language, engine error or invalid inline mapping falls through
to the configured primary/backup services. Apple attempts do not change the
20-request backup recovery counter. The popup discloses this route and the
on-page progress identifies a successful local translation.

На macOS 26 / iOS 26 і новіших перемикач **Спочатку локальний переклад Apple**
в основному застосунку спочатку використовує встановлені мовні моделі. Від26.4
явно вибирається швидкий режим. Мови автоматично не завантажуються. Якщо пари
немає, мову джерела не вдалося впевнено визначити, сталася помилка чи втрачено
відповідність виділень, працюють основний і резервний сервіси. Спроби Apple
не змінюють відлік20 звернень до резервного. Вікно розширення пояснює цей шлях,
а індикатор на сторінці позначає успішний переклад на пристрої.

Adjacent inline text shares one bounded paragraph context. Structured responses
must contain the exact ordered run IDs, nonempty content and valid length before
any original text node changes. Links and emphasis remain the same live elements;
the extension never executes translated HTML or reorders elements. This can
constrain natural word order across links in some languages. Unsafe mappings
leave the source unit unchanged and count a failed fragment. Long prose splits
on sentences, then words, then whole Unicode graphemes; a context unit that
intersects the screen margin may include the rest of its sentence.

Сусідній текст із посиланнями та виділеннями перекладається зі спільним контекстом
обмеженого абзацу. До запису перевіряються точні позначки фрагментів, непорожній
зміст і довжина. Посилання й виділення залишаються тими самими елементами;
перекладений HTML не виконується, елементи не переставляються. У деяких мовах
це обмежує природну перестановку слів навколо посилань. Небезпечна відповідь
залишає початковий текст і враховується як невдалий фрагмент. Довгий текст
ділиться за реченнями, словами та цілими символами Unicode; фрагмент на межі
області екрана може містити решту речення для контексту.

## Use / Використання

1. Install a signed build containing the Safari extension, then open DeepL-oFM
   and configure your provider. On Mac, use the Xcode project in this folder;
   the standard `build.sh` also embeds the extension.
2. On iPhone/iPad, enable DeepL-oFM in **Settings → Apps → Safari → Extensions**.
   On Mac, enable it in **Safari → Settings → Extensions**. Allow access when
   you invoke the extension on the website you want to translate.
3. Open an ordinary webpage, choose **DeepL-oFM** in the extensions menu, check
   the provider and target language, and tap **Translate page**.
4. Text on screen plus 20% of the viewport height above and below translates
   first. Scroll to translate newly visible text; newly added content is also
   detected while this mode is active. **Stop** prevents further requests and
   discards the pending result; a request already sent may still finish at the
   provider. **Show original** restores text changed by this extension.

1. Встановіть підписану збірку з розширенням, відкрийте DeepL-oFM і налаштуйте
   сервіс перекладу. Для Mac використовуйте проєкт Xcode з цієї папки:
   стандартний `build.sh` також включає розширення до настільного пакета.
2. На iPhone/iPad увімкніть DeepL-oFM у **Параметри → Програми → Safari →
   Розширення**. На Mac — у **Safari → Параметри → Розширення**. Надайте доступ
   до сайту, коли викликаєте розширення для перекладу його сторінки.
3. Відкрийте вебсторінку, виберіть **DeepL-oFM** у меню розширень, перевірте
   сервіс і мову та натисніть **Перекласти сторінку**.
4. Спочатку перекладається текст на екрані із запасом 20% його висоти зверху
   й знизу. Під час прокручування перекладається нова область; новий вміст
   також виявляється, поки режим активний. **Зупинити** припиняє наступні запити
   й відкидає пізню відповідь; уже надісланий запит може завершитися в сервісі.
   **Показати оригінал** повертає текст, який змінило саме розширення.

## Language, progress and backup / Мова, прогрес і резервний сервіс

The selected target is saved in Safari extension storage for every page and
survives page reloads and reopening Safari. It is independent of the main app's
language and local to this device. A progress card on the webpage shows completed
fragments in the current screen area, failures and the active backup provider.
The extension requests plain text: existing links, emphasis and page structure
remain DOM elements; technical function-name links keep their exact labels.

When the main app has an enabled, configured, distinct backup provider, native
code switches to it after a primary failure. Later fragments use that backup
until a primary recovery check succeeds. Backup failure immediately retries the
primary; after20 backup requests, the next fragment probes the primary again.
A failed probe starts a new20-request backup window. Each fragment is bounded
to primary→backup→primary or backup→primary, never an endless loop. Disabling
the backup clears the old page hint.
Neither provider's keys, model settings nor addresses are exposed to page scripts.
Old protected configuration snapshots remain readable with no backup configured.

Вибрана мова зберігається у сховищі розширення для всіх сторінок, після їх
перезавантаження та повторного відкриття Safari. Вона не змінює мову основного
застосунку й зберігається окремо на цьому пристрої. Індикатор на сторінці показує
прогрес поточної області екрана, невдалі фрагменти та роботу резервного сервісу.
Для сторінок запитується звичайний текст: посилання, виділення й структура
залишаються елементами сторінки; підписи з назвами функцій не змінюються.

Якщо в застосунку ввімкнено й налаштовано інший резервний сервіс, захищена
частина переходить до нього після відмови основного. Наступні фрагменти йдуть
через резервний до успішного повернення основного. Після помилки резервного
одразу перевіряється основний; після20 звернень до резервного наступний фрагмент
також пробує основний. Невдала перевірка починає новий відлік20. Для одного
фрагмента дозволено основний→резервний→основний або резервний→основний, без
нескінченного циклу. Вимкнення резервного скидає стару ознаку сторінки. Ключі, параметри моделей та адреси обох сервісів недоступні
сценаріям сторінки. Старі захищені записи читаються без налаштованого резервного.

## Boundaries / Межі роботи

- Rendered text, open component roots and explicit input button labels are translated. Editable input fields,
  passwords, editable content, hidden text, code and `translate="no"` sections
  are skipped. PDF, image/canvas text, embedded frames and browser system pages
  are not translated by this version.
- Start is manual for each webpage. After starting, scroll, resize and page
  updates trigger discovery until Stop, Show original or navigation. Pending
  results never overwrite website edits.
- Each native request is at most 2,400 UTF-16 units, sent sequentially. Long
  text nodes are split at sentence/word/grapheme boundaries, so a single huge paragraph does not
  send the whole page. There is no whole-page size rejection. A small boundary
  fragment may include the rest of its intersecting line. Translation failures
  are counted per fragment and do not block later text. Provider limits, access
  and connection failures stop requests with an actionable explanation after
  the configured backup also fails or if no backup is available.
  Scrolling through more text consumes more provider quota.
- Browser scripts never receive provider credentials, model settings or server
  addresses. Native code loads an encrypted shared Keychain snapshot. Mac uses
  the Data Protection Keychain; the existing private provider keys stay intact.

- Перекладається видимий текст, відкриті компоненти сторінки й явні підписи кнопок. Редаговані поля введення, паролі,
  редаговані й приховані ділянки, програмний код та секції з `translate="no"`
  пропускаються. Цей варіант не перекладає PDF, текст на зображеннях чи полотні,
  вбудовані сторінки й системні сторінки браузера.
- Для кожної сторінки потрібно натиснути кнопку запуску. Далі прокручування,
  зміна розміру та новий вміст запускають наступний прохід до зупинки, повернення
  оригіналу або переходу на іншу адресу. Зміни сайту не перезаписуються.
- Запити надсилаються по черзі, не більш ніж 2 400 одиниць UTF-16 (одиниць
  довжини тексту браузера) за запит. Навіть один величезний абзац ділиться
  відповідно до видимих рядків; загальний розмір сторінки не блокує переклад.
  Малий фрагмент на межі може включати решту рядка, який перетинає цю межу.
  Помилки окремих фрагментів обліковуються й не блокують наступний текст.
  Ліміти сервісу, проблеми доступу або з’єднання зупиняють запити зі зрозумілим
  поясненням, якщо резервний сервіс теж не допоміг або не налаштований. Чим більше тексту ви прокручуєте, тим більше ліміту витрачається.
- Ключі доступу, адреси сервісів і параметри моделі не передаються сценаріям
  браузера. Захищена частина читає налаштування зі спільного сховища ключів.
  На Mac використовується захищений режим цього сховища; приватні ключі
  основного застосунку зберігаються як раніше.

## Build and signing / Збирання й підпис

After changing either `project.yml`, regenerate its project with `xcodegen`.

Після зміни відповідного `project.yml` згенеруйте проєкт через `xcodegen`.

```sh
xcodegen generate --spec ios/project.yml
xcodegen generate --spec safari/project.yml
xcodebuild -project ios/DeepL-oFM.xcodeproj -scheme DeepL-oFM \
  -destination 'generic/platform=iOS Simulator' CODE_SIGNING_ALLOWED=NO build
xcodebuild -project safari/DeepL-oFM-Safari.xcodeproj -scheme DeepL-oFM \
  -destination 'platform=macOS' CODE_SIGNING_ALLOWED=NO build
```

For installation, select the same Apple Developer team for each app and its
extension. iOS adds bundle ID `ua.admin.hymt.ios.safari`. Mac uses host bundle ID
`ua.admin.hymt` and extension `ua.admin.hymt.safari`. Both sides need Keychain
Sharing with `TEAMID.ua.admin.hymt.ios.translation`; Xcode expands the team
prefix. The Mac app and extension need matching provisioning profiles for the
restricted Keychain entitlement. Developer ID distribution also needs valid
Developer ID profiles and notarization; an unsigned build is compilation proof,
not an installable release. Do not sign these bundles with unrestricted
entitlements and no matching profile.

Для встановлення виберіть одну команду Apple Developer для застосунку й
розширення. Новий ідентифікатор iOS — `ua.admin.hymt.ios.safari`, Mac —
`ua.admin.hymt` і `ua.admin.hymt.safari`. Обидві частини використовують спільну
групу `TEAMID.ua.admin.hymt.ios.translation`. Для Mac потрібні відповідні
профілі підпису, які дозволяють спільний доступ до ключів. Публічне поширення
Mac також потребує належного підпису Developer ID та перевірки Apple.
Успішна збірка без підпису підтверджує складання коду, але не готовий випуск.

If an older copy of DeepL-oFM is running, the new signed Mac executable can
refresh the protected Safari snapshot without closing the running app:
`DeepL-oFM.app/Contents/MacOS/DeepL-oFM --sync-safari-settings`.
This makes no translation requests and prints no credentials. A Debug-only
`--safari-test-server http://127.0.0.1:PORT/v1` option replaces only this snapshot
with the local QA configuration; always run `--sync-safari-settings` afterward.
Do not use this global Mac override while the user is translating: use an
isolated simulator instead, since concurrent pages share this snapshot.
The QA option is absent from Release builds.

Якщо стара версія DeepL-oFM вже відкрита, команда
`DeepL-oFM.app/Contents/MacOS/DeepL-oFM --sync-safari-settings` із нової
підписаної збірки оновлює захищені налаштування Safari без закриття застосунку.
Вона не виконує перекладів і не виводить ключів. Тестовий параметр
`--safari-test-server http://127.0.0.1:PORT/v1` доступний лише у збірках Debug;
після нього обов’язково поверніть налаштування командою `--sync-safari-settings`.
Не використовуйте цю глобальну підміну Mac під час перекладу користувачем:
паралельні сторінки читають ту саму копію. Перевіряйте в окремому симуляторі.
У збірках Release цього тестового параметра немає.

## Verify / Перевірка

```sh
swift test
cd safari
npm install
npx playwright install chromium
npm test
```

The browser tests use local fixtures and mocked native responses: they check
DOM preservation, protected fields, HTML injection, stop, restore, navigation,
page edits, size limits, popup layout and the native-message sender boundary.
Native tests exercise the actual translation pipeline with URLProtocol, without
paid provider calls. On a signed installation, also verify the complete Safari
flow on both platforms and on a physical iPhone/iPad; simulated browser tests
do not establish that the installed Safari extension is registered or that
Keychain Sharing works with the final signing profiles.

Перевірки браузера використовують локальні сторінки й тестові відповіді:
перевіряють структуру, захищені поля, виконання коду, зупинку, відновлення,
перехід на іншу адресу, зміни сайту, обмеження розміру та вікно керування.
Перевірки захищеної частини використовують справжній механізм перекладу
з тестовим перехопленням запитів, без платних звернень. Після встановлення
підписаної версії окремо перевірте Safari на обох платформах і справжньому
iPhone/iPad. Ці локальні тести не підтверджують реєстрацію розширення чи доступ
до ключів із остаточними профілями підпису.

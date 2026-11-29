# Release 2.0.8 quota recovery / Відновлення після ліміту 2.0.8

- Native technical-only fragments preserve exact runs and recovery counters without contacting a provider. Ordinary English/Ukrainian prose remains eligible for translation. / Суто технічні фрагменти зберігають текст і лічильники без запитів до сервісів; звичайний текст перекладається.
- Public failures identify both provider names and safe categories; no keys, server URLs or response bodies are exposed. Retry-After is forwarded as finite nonnegative seconds. / Відкриті помилки пояснюють відмову обох сервісів без ключів, адрес серверів і тексту відповідей.
- Rate-limit recovery is serial per page: up to three consecutive retries, minimum two seconds, default 15/30/60 seconds; waits over 90 seconds stop. Countdown stays on the page and popup. Scroll cannot bypass it. Stop/navigation cancel timers. / До трьох послідовних повторів із відліком; прокручування не обходить паузу, зупинка та перехід скасовують таймери.
- Automatic/manual continuation preserves completed fragments; a different target language or Show original restores the page. / Продовження зберігає готові фрагменти; інша мова та повернення оригіналу відновлюють сторінку.
- Local checks: 137 Swift tests, no skips/failures (installed Apple engine explicitly enabled); 45 browser tests, zero failures. Evidence: build/safari-rate-limit-fix/{swift-final.log,browser-final.log}. / Локально: 137 перевірок Swift без пропусків та помилок, 45 браузерних перевірок без помилок.
- No live provider translation calls were made for testing. The user's production screenshot is evidence of the incident; synthetic transport/browser fixtures verify recovery. / Платні живі запити для тестування не виконувалися; відновлення перевірене локальними підставними відповідями, не повторним перекладом приватної сторінки користувача.

# Release2.0.7 verification / Перевірка випуску2.0.7

Current source: Safari1.0.7, Mac2.0.7/build20, iOS2.0.4/build18.
Поточні джерела: Safari1.0.7, Mac2.0.7/20, iOS2.0.4/18.

- Fresh gates:135 Swift tests (real installed Apple engine on Mac included),41 browser tests,
  13 iOS unit tests with hosted SwiftUI lifecycle and2 system UI tests passed with no failures.
  / Повторно пройшли135 Swift,41 браузерна,13 модульних iOS і2 системні перевірки інтерфейсу без помилок.
- Actual MobileSMS compose selection and Safari selection both deliver source and translate
  automatically through a loopback fixture. / Виділення в полі Повідомлень та Safari передає текст і запускає переклад через локальний тестовий сервіс.
- Physical iPhone build18 was installed and verified through device metadata. The user then
  confirmed the exact received-message bubble→Translate workflow works. This is human-confirmed
  device acceptance, distinct from automated tests. / Встановлення18 підтверджено метаданими пристрою;
  користувач підтвердив роботу саме отриманого повідомлення→Перекласти.
- The simulator's canned received-message UI ignored a local SQLite fixture; its original
  empty database was restored, all test draft text cleared and the fixture server stopped.
  / Початкову порожню базу симулятора повернено, тестову чернетку й сервер прибрано.
- Canonical build.sh now archives/exports the Mac host plus Safari with DeveloperID profiles.
  Deep signature verification alone missed a missing-profile SIGKILL during preparation;
  Xcode developer-id export fixed it. Both embedded profiles and signed keychain groups were
  checked; real Release settings sync exits0 and backup readiness is true. / Стандартний build.sh
  містить Safari й профілі DeveloperID; виправлено зупинку через відсутній профіль, перевірено реальний запуск і спільне сховище.
- Release artifacts, notarization and live update-channel receipts are recorded under
  build/release-2.0.7/. No paid translation tests or personal messages were sent by automation.
  / Підтвердження файлів випуску, перевірки Apple й каналу оновлень зберігаються в build/release-2.0.7/;
  автоматизація не надсилала платних перекладів чи особистих повідомлень.
- Earlier records below describe their dated local-only state. Older OS runtime, physical
  iPad acceptance and automated received-bubble inspection remain outside the verified scope.
  Follow-up AI reviews were unavailable/interrupted; no new independent PASS is claimed.
  / Нижче наведено історичні записи; виконання на старіших системах, фізичний iPad і автоматичний огляд бульбашки
  не перевірені. Повторний незалежний перегляд ШІ не завершився, його успіх не заявляється.

---

# Viewport, progress, formatting and recovery update, 2026-11-29
# Оновлення області перекладу, прогресу, розмітки й резервного, 2026-11-29

Current extension manifest: **1.0.6**. All changes remain local and uncommitted.
Earlier verification below is historical; current evidence is listed here.

Поточна версія розширення: **1.0.6**. Зміни локальні й не збережені в git.
Попередні перевірки нижче є історичними; актуальні підтвердження наведено тут.

| Requirement / Вимога | Evidence / Підтвердження |
|---|---|
| Visible text +20% above/below; scroll both ways / Екран +20% зверху й знизу | Browser bounds, real wheel, suppressed scroll events, nested scroll, huge paragraph and >3000 nodes pass / Успішні перевірки меж, коліщатка, відсутніх подій, вкладеної області та довгих сторінок |
| Progress for current area / Прогрес поточної області | Live0/3→1/3→3/3 browser check; actual Mac Safari showed2/2 after ordinary downward wheel with popup closed / Проміжні значення перевірено, у справжньому Safari Mac після прокручування показано2/2 |
| One bad fragment does not stop later text / Окрема помилка не зупиняє решту | Fragment failure, counters, systemic errors, late responses, restore and DOM edits pass / Успішні перевірки окремих і загальних помилок, пізніх відповідей та відновлення |
| Plain webpage text and existing links / Звичайний текст і чинні посилання | Native formatting fixture removes added **/HTML; general app Markdown path unchanged; train_test_split link keeps label/href / Додане оформлення прибирається, звичайний перекладач не змінено, назва функції й адреса посилання збережені |
| Remember target globally in extension / Запам’ятовування мови | browser.storage.local reopening/other-page test passes; actual simulator retained French after Safari termination, extension update and different page; build/safari-evidence/language-survives-safari-restart.png / У симуляторі French збережено після закриття Safari, оновлення розширення та відкриття іншої сторінки |
| Backup, recovery and20-call probe / Резервний та повернення після20 звернень | Native URLProtocol:429/401/connection→backup, backup→primary, exactly20 backup requests then primary, failed probe resets count, bounded both-failure sequence, disabled backup recovery, secret boundary / Успішні локальні перевірки перемикання, межі20, нового відліку, обмеження спроб і захисту ключів |
| Latest signed Mac and iOS simulator builds / Остаточні збірки | build/safari-recovery-mac-final.log; build/safari-recovery-ios-final.log; Mac deep signature validation passed / Складання та перевірка підпису Mac успішні |

**124 Swift tests, 29 browser tests pass**, zero failures:
`build/safari-recovery-swift-final.log`, `build/safari-recovery-browser-final.log`.
The Mac protected configuration was refreshed with the signed executable;
`build/safari-recovery-live-sync.log` reports backup ready=true. No paid test
requests were made. The configured Mac backup is enabled; no keys/models were
changed. The latest app was also installed on the dedicated simulator.

**124 перевірки Swift і29 браузерних успішні**, без помилок. Захищені налаштування
Mac оновлено підписаною програмою; журнал показує готовність резервного. Платних
тестових запитів не було. Ключі й моделі користувача не змінювалися. Остаточну
збірку також встановлено на окремий симулятор.

Independent agy design feedback identified stale backup hints after a user
disables backup; implemented and regression-tested recovery to primary.
The final focused routing/security review also returned PASS
(`build/safari-recovery-final-peer.txt`). Other broad review attempts timed out
and are not counted as independent PASS.

Незалежна порада agy виявила стару ознаку резервного після його вимкнення;
повернення до основного додано та перевірено. Остаточна перевірка правил
перемикання й захисту також успішна (`build/safari-recovery-final-peer.txt`).
Ширші перевірки, що перевищили
час очікування, не зараховано як успішні незалежні висновки.

Failure ledger / Журнал виправлень:
- Old whole-page rejection/error-stop tests failed after requirements changed;
  replaced with lazy/partial-error acceptance checks / Старі вимоги замінено
  перевірками поступового перекладу та продовження після окремої помилки.
- Anchor-jump QA did not prove ordinary downward wheel; verified actual wheel
  into previously untranslated sections2–4 and on-page progress / Перехід кнопкою
  не підтверджував коліщатко; перевірено звичайне прокручування до нового тексту.
- Global Mac QA snapshot briefly affected concurrent user translation and
  returned400/setup; restored immediately, explained to user, prohibited further
  global override while user active / Глобальна тестова підміна зачепила спробу
  користувача; налаштування одразу повернуто, причину пояснено; надалі лише ізоляція.

Limits: physical iPhone/iPad installation and final-provider quality/load were
not verified. Native failover uses deterministic local responses. No store
upload, public release or replacement of /Applications was performed.

Межі: встановлення на справжній iPhone/iPad, якість і навантаження реальних
сервісів не перевірялися. Перемикання перевірено локальними відповідями.
Публікації та заміни застосунку в /Applications не виконувалося.

Assessment / Оцінка: functionality8/10, maintainability8/10, usability8/10,
performance8/10 for this local scope, not a public-release readiness score.
Функціональність8/10, супровід8/10, зручність8/10, швидкодія8/10 за локальними
перевірками; це не оцінка готовності публічного випуску.

---

# Local verification, 2026-11-28 / Локальна перевірка

## Popup correction after user report / Виправлення панелі після повідомлення користувача

The first macOS acceptance was incomplete: native accessibility exposed usable
controls, but the screenshot actually showed a narrow empty translucent panel.
The user's follow-up screenshot confirmed that visible defect. Earlier claims
of Mac popup usability must not be read as visual acceptance of that version.

Початкова перевірка Mac була неповною: система доступності бачила робочі кнопки,
але на знімку була порожня вузька панель. Наступний знімок користувача підтвердив
цю помилку. Попередній висновок про роботу розширення не підтверджував
правильного відображення того варіанта вікна.

`body { max-width: 100vw }` clamped the initial popup to its own bootstrap
viewport. A regression check reproduced root width **118 instead of 320**.
The corrected HTML/body explicitly establish a 320px desktop width and a
360px minimum height, with a 100%-width touch-device override. Explicit head/body
markup and an opaque page background complete the correction; manifest version
is now 1.0.1. The registered signed Mac build was rebuilt and visually inspected
on the user's actual Medium page: heading, target-language selector, provider,
translation button and explanatory text are visible at normal width.
All **13 browser checks** pass (`build/safari-popup-tests-after.log`); the new
regression was recorded failing before the correction in
`build/safari-popup-regression-before.log`. No provider request was made.
The signed simulator app was also rebuilt (`build/safari-popup-ios-build.log`)
and installed on the dedicated iPhone QA simulator. Its actual Safari popup
retains full-width readable content, including the provider-setup state;
the screenshot is `build/safari-evidence/popup-ios-sizing-fixed.png`.
Independent CSS/HTML review returned PASS (`build/safari-popup-final-review.txt`).

Обмеження `max-width: 100vw` стискало панель до її початкової ширини. Тест
відтворив **118 замість 320 пікселів**. Виправлена розмітка задає власну ширину
320 і мінімальну висоту360 для Mac, а для сенсорних пристроїв підлаштовує ширину
під системне вікно. Додано явні head/body і суцільне тло; версія розширення1.0.1.
Підписану зареєстровану збірку Mac перебудовано й переглянуто саме на сторінці
Medium користувача: заголовок, вибір мови, сервіс, кнопка й пояснення видимі.
Усі **13 браузерних перевірок** успішні; новий тест до виправлення завершувався
помилкою. Запитів до сервісу перекладу під час цієї перевірки не виконувалося.
Підписану збірку симулятора також перебудовано й встановлено на окремий
тестовий iPhone. Вікно справжнього Safari має читабельний вміст без стискання,
зокрема повідомлення про налаштування сервісу. Знімок збережено в
`build/safari-evidence/popup-ios-sizing-fixed.png`. Незалежна перевірка розмітки
й оформлення завершилася успішно.

Changes are local and uncommitted on top of `abe316766b8b4663e9be699b715e456db0dfa601`.
No public release, App Store upload or replacement of `/Applications/DeepL-oFM.app`
was performed. / Зміни локальні, поверх указаної ревізії. Публічного випуску,
завантаження в App Store чи заміни `/Applications/DeepL-oFM.app` не виконано.

| Check / Перевірка | Observed result / Спостережений результат |
|---|---|
| Swift application and native bridge / Застосунок і захищений обмін | 114 tests passed / 114 перевірок успішні (`build/safari-final-swift-tests.log`) |
| Browser DOM, privacy, stop, restore, route changes, popup / Сторінки, прихований текст, зупинка, відновлення, переходи | 11 tests passed / 11 перевірок успішні (`build/safari-web-tests-final.log`) |
| Delayed selected text and context replacement / Відкладений текст і зміна системного контексту | 6 iOS unit tests passed / 6 перевірок iOS успішні (`build/safari-ios-regression.xcresult`) |
| Default-translation system sheet / Системне вікно типового перекладача | Actual Safari sheet showed Bonjour and Good morning through local fixture / Справжнє системне вікно показало оригінал і переклад (`build/ios-messages-system-test-3.xcresult`) |
| Safari Web Extension, iPhone simulator / Розширення Safari в симуляторі iPhone | Enabled in Safari; translated rendered Bonjour into Good morning, left textarea unchanged; Show original restored Bonjour / Увімкнено в Safari, перекладено текст, поле введення збережено, оригінал відновлено |
| Safari Web Extension, actual Mac Safari / Розширення у справжньому Safari на Mac | Native settings initially showed the user's configured provider and target; local fixture translated Bonjour into Good morning; Show original restored Bonjour / Прочитано чинні налаштування, перевірено переклад і відновлення через локальний сервіс |
| Signed Mac host and extension / Підписані застосунок і розширення Mac | Build and deep signature verification passed / Складання та перевірка підписів успішні (`build/safari-mac-verified-build.log`) |
| Signed iPhone architecture / Підписана збірка для iPhone | Build and deep signature verification passed / Складання та перевірка підписів успішні (`build/safari-iphone-signed.log`) |
| Apple Safari packager / Пакувальник Safari від Apple | Accepted shared manifest without reported compatibility warnings / Спільний опис розширення прийнято без повідомлених застережень сумісності (`build/safari-package-check.log`) |
| Independent native-boundary review / Незалежна перевірка захищеної частини | PASS; no credential/configuration leakage or request-validation defect found / Успішно; витоку ключів чи помилок перевірки запитів не виявлено (`build/safari-native-peer-final.txt`) |

The Mac development signing profiles were generated using the existing Xcode
account and registered Mac. A stale profile-path failure was resolved by using
a fresh derived-data directory. Both bundles use the same team-prefixed shared
Keychain group. Data Protection Keychain access was verified by the host's
successful settings sync and the extension's actual provider display.

Профілі підпису Mac створено через чинний вхід Xcode та реєстрацію Mac.
Помилку застарілого шляху профілю усунено новою папкою складання. Застосунок
і розширення мають однакову спільну групу ключів. Доступ перевірено успішним
збереженням налаштувань і відображенням сервісу в справжньому розширенні.

All provider calls during QA went to a loopback test service. No paid Groq
translation was performed. After Mac testing, `--sync-safari-settings` restored
the real configured provider snapshot. The pre-existing Mac app stayed running;
the test tab was closed and the original Safari tab selected. Changes the user
made to other Safari extensions were preserved. The local fixture was stopped.

Усі тестові звернення йшли до локального сервісу. Платних перекладів через
Groq не виконувалося. Після тесту повернуто чинні налаштування сервісу для Mac.
Відкритий застосунок Mac продовжив працювати; тестову вкладку закрито,
початкову вкладку Safari повернуто. Дії користувача з іншими розширеннями
не скасовувалися. Локальний тестовий сервіс зупинено.

## Limits / Межі підтвердження

- Physical iPhone/iPad installation, Messages' message-bubble entry point and
  broad real-site acceptance remain unverified. The Messages fix addresses the
  lost observation of late system input; it cannot obtain text a host never sends.
- Current runtime QA used iOS 27.2 and current Mac Safari. Older supported OS
  versions were compiled for, but not exercised on devices.
- Mac builds are development-signed. Developer ID distribution/notarization,
  store review, version increments and the existing desktop release packaging
  are separate release work.

- Установлення на справжній iPhone/iPad, меню повідомлення у «Повідомленнях»
  та широку перевірку реальних сайтів ще не підтверджено. Виправлено втрату
  оновлень системного тексту; якщо інша програма взагалі не передає текст,
  перекладач не може його отримати самостійно.
- Перевірки виконано на iOS 27.2 і поточному Safari Mac. Для старіших версій
  задано мінімальні вимоги складання, але перевірок на пристроях не було.
- Збірка Mac підписана для розробки. Публічний підпис і перевірка Apple,
  публікація в магазині, підвищення версії та включення в чинний настільний
  випуск потребують окремої роботи з випуском.

Local assessment / Локальна оцінка: functionality / функціональність **8/10**,
maintainability / зручність супроводу **8/10**, usability / зручність **8/10**,
performance / швидкодія **8/10**. This is a judgment based on the checks above,
not a measured launch-readiness score. / Це оцінка за наведеними перевірками,
а не виміряне підтвердження готовності публічного випуску.


## 2026-11-29 — Apple engine and contextual Safari1.0.7 / Apple та контекстний Safari1.0.7

Implemented locally; not a public release. Existing application/provider preferences
and keys remain in place. No global Mac Safari test-server override was used.
Реалізовано локально, без публікації. Наявні налаштування сервісів і ключі збережено.
Глобальне перемикання Mac Safari на тестовий сервер не використовувалося.

| Acceptance / Критерій | Observed evidence / Перевірене підтвердження |
|---|---|
| Shared Apple engine / Спільний двигун Apple | TranslationService stream/block and Safari bridge use installed models; actual Mac integration with no model/key succeeds. App selected-text route shares stream; file units call the same local method before provider throttling. / Реальна інтеграційна перевірка на Mac без моделі й ключа успішна; виділення та файли використовують спільну службу. |
| Build compatibility / Сумісність збірок | macOS14/iOS17 deployment minimum retained, runtime engine26+, lowLatency26.4+. Signed Mac host+extension build and iOS host/Share/system/Safari targets build. Mac Translation.framework verified LC_LOAD_WEAK_DYLIB. / Мінімальні системи14/17 збережено, локальний двигун26+, слабке підключення бібліотеки підтверджено. |
| Context and layout / Контекст і структура | One contextual request across emphasis/link text; exact integer run IDs, bounds, nonempty text, punctuation, protected tokens and whitespace validated. Only original Text.nodeValue/button.value writes; no element reorder or model HTML parsing. / Спільний контекст, перевірка відповідності та незмінні елементи посилань. |
| Scrolling and privacy / Прокручування й приховані дані | Viewport20%, progress, nested scrolling, completed/failed/new groups, mutation protection, open roots/direct text/slots, hidden slots/asymmetric inset clips and input-button labels covered. / Перевірено область екрана, прогрес, компоненти й приховані ділянки. |
| Provider recovery / Відновлення сервісів | Required P→F→P/F→P and primary probe after20 actual fallback requests retained. Local attempts neither increment nor reset the counter; cancellation starts no next provider. / Правило20 звернень збережено, скасування припиняє переходи. |
| Review / Незалежна перевірка | agy/hermes design advice received; agy implementation findings verified and fixed with dedicated regressions. Follow-up agy interrupted and hermes empty; no final independent PASS. / Підтверджені зауваження виправлено; повторний незалежний перегляд не завершився. |

Verified test logs / Перевірені журнали:

- `build/apple-context-implementation/swift-complete.log`: 135 tests, zero failures; includes real installed Mac engine through product TranslationService and Safari bridge. / 135 перевірок без помилок, з реальним локальним двигуном Mac.
- `build/apple-context-implementation/ios-complete-unit.log`: 9 simulator unit tests, zero failures; shared model keyless result, rendering state and cancellation. / 9 перевірок симулятора без помилок.
- `build/apple-context-implementation/browser-complete.log`: 41 browser fixtures, zero failures. / 41 браузерна перевірка без помилок.
- `build/apple-context-implementation/receipt.json`: command-counted totals and SHA256 source matches for embedded content.js, popup.js and manifest on both platforms. / Підрахунок перевірок і відповідність вбудованих сценаріїв.
- `build/apple-context-implementation/local-popup.png`: visually inspected Ukrainian mobile-width popup with local disclosure. / Переглянуто вигляд української панелі на вузькому екрані.
- `build/apple-context-implementation/mac-complete-build.log`: signed Mac build succeeded; codesign deep/strict validation passed. / Підписана збірка Mac успішна.

Build / Збірка Mac:
`build/safari-mac-profile-final/Build/Products/Debug/DeepL-oFM.app`

Limits / Межі перевірки:

- New1.0.7 native handler was not launched in actual Safari; browser fixtures and native bridge product tests are separate evidence. Physical iPhone and older OS runtime were not tested. / Нове розширення1.0.7 не запускалося в самому Safari; фізичний iPhone і виконання на старіших системах не перевірено.
- Installed language pairs only; no automatic downloads. Explicit style/tone, Markdown documents and writing mode retain the configured model. / Лише встановлені мови; явний стиль, тон, Markdown і редагування залишаються вибраній моделі.
- Fixed DOM order can constrain natural target-language word order around links. Models that do not obey structured mapping leave those source units unchanged with a visible failure count. / Незмінний порядок елементів може обмежувати перестановку слів; некоректна відповідь залишає оригінал із позначеною невдачею.
- No paid translation test calls, commit, push, installed-app replacement or public release. The currently running installed Mac application remains unchanged. / Платних тестових запитів, збереження змін у git, відправлення, заміни встановленої програми та публікації не було.

Implementation self-assessment / Самооцінка реалізації (judgment, not device acceptance / оцінка, не підтвердження роботи на всіх пристроях): functionality8/10, maintainability8/10, usability8/10, performance8/10. Evidence above supports the implemented paths; device/runtime limits remain explicit. / Функціональність8/10, супровід8/10, зручність8/10, швидкодія8/10 з наведеними вище межами перевірки.

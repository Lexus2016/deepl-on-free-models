# Acceptance audit 2.0.9 / Приймальна перевірка 2.0.9

Date / Дата: 2026-11-29. Mac 2.0.9 (23), Safari 1.0.10, iPhone 2.0.5 (20). Windows stable remains 2.0.6. / Чинний випуск Windows залишається 2.0.6.

## Changes / Зміни

- The page progress card has Retry on errors, including partial failures. Retry preserves completed fragments, even after a scan exception with zero failed fragments. Close hides the card without stopping translation; scrolling or resizing can reveal new progress. Completed current areas hide automatically. Buttons support keyboard use and 44-pixel touch targets. / Плашка має повтор після повних і часткових помилок зі збереженням готового тексту, включно з помилкою обходу без невдалих фрагментів. Хрестик ховає плашку без зупинення перекладу. Прокручування й зміна розміру можуть показати новий прогрес; завершена область ховається автоматично. Кнопки підтримують клавіатуру й область дотику 44 пікселі.
- “Install extension in Safari” is available in Mac menus/settings and iPhone settings, with localized instructions. Mac opens Safari extension settings through the official API; activation and site permissions remain manual. The scrollable guide retains a visible Done button at maximum accessibility text size. / У меню й налаштуваннях Mac та налаштуваннях iPhone є «Встановити розширення в Safari» з перекладеною інструкцією. Mac відкриває параметри через офіційний засіб Apple; вмикання й доступ до сайтів підтверджує користувач. Інструкція прокручується, кнопка завершення доступна при найбільшому шрифті.
- Scanning and insertion yield in bounded slices; offscreen geometry is checked early, with cancellation fences after yields. Provider model identifiers survive copied JSON slash escapes. Existing iOS Boolean preferences are read correctly. CI covers Chromium and WebKit. / Обхід і вставлення виконуються порціями; позаекранний текст відсіюється раніше, після пауз перевіряється скасування. Назви моделей захищені від скопійованого екранування JSON. Наявні булеві налаштування iOS читаються правильно. Автоматична перевірка охоплює Chromium і WebKit.

## Verification / Перевірка

264 distinct automated checks passed across the final runs; no skips. / У підсумкових запусках пройшли 264 різні автоматичні перевірки без пропусків.

| Suite / Набір | Passed / Успішно | Local evidence / Локальний журнал |
|---|---:|---|
| Swift, including installed Apple translation / Swift із встановленим перекладом Apple | 140 | `build/safari-setup/swift-final.log` |
| Chromium page/popup / Сторінка й панель Chromium | 52 | `build/safari-setup/chromium-release-final.log` |
| WebKit page/popup / Сторінка й панель WebKit | 52 | `build/safari-setup/webkit-release-final.log` |
| iOS unit / Модульні iOS | 13 | `build/safari-setup/ios-release.log` |
| iOS interface, including setup and Messages compose / Інтерфейс iOS, інструкція й поле Повідомлень | 6 | `build/safari-setup/ios-release.log` |
| Safari selected-text system sheet / Системний переклад виділення Safari | 1 | `build/safari-setup/ios-safari-final.log` |

The initial full iOS run failed at Safari selection: long press placed a caret instead of selecting text. The harness now double-taps actual text and checks exact selected source and matching result, with punctuation preserved. The focused final run passed; the original failed run is retained. / Початковий загальний запуск iOS зупинився на виділенні Safari: довге натискання ставило курсор. Сценарій тепер двічі натискає справжній текст і перевіряє точний оригінал та відповідний переклад зі збереженням пунктуації. Остаточний окремий запуск успішний; початковий невдалий журнал збережено.

Primary Groq and backup Ollama Cloud translated public synthetic fixtures in four short requests total. No private pages/messages/clipboard were sent. Existing keys/models were preserved. Windows localization/command contracts passed. / Основний Groq і резервний Ollama Cloud переклали штучний відкритий текст: загалом чотири короткі запити. Особисті сторінки, повідомлення й буфер не надсилалися. Ключі й моделі збережено. Узгодженість перекладів і команд Windows перевірена.

The first GitHub WebKit run found two keyboard-focus failures with the runner's default keyboard-navigation setting. Local macOS uses AppleKeyboardUIMode=3. CI now explicitly enables that same all-controls navigation before launching WebKit; focus and Enter assertions are unchanged. / Перший запуск WebKit на GitHub виявив дві невдалі перевірки фокуса через початкове налаштування клавіатурної навігації. Локальний Mac використовує AppleKeyboardUIMode=3. Середовище перевірки тепер явно вмикає цей самий режим до запуску WebKit; перевірки фокуса й Enter збережені.

## Scores and limitations / Оцінки й обмеження

Scores cover the bounded checks above, not every site, language pair or device. / Оцінки стосуються перелічених перевірок, а не всіх сайтів, мов і пристроїв.

| Dimension / Напрям | Score / Оцінка | Basis / Підстава |
|---|---:|---|
| Requested controls / Запитані кнопки | 10/10 | Retry, close, auto-hide, preserved text, partial/system errors, scrolling, keyboard, pointer and mobile bounds passed / Повтор, закриття, приховування, збереження тексту, помилки, прокручування, клавіатура, натискання й мобільні межі перевірені |
| Code quality / Якість коду | 9/10 | Reuses existing state and closed shadow root; independent review found a retry-state defect, fixed with regression coverage. No blanket external PASS claimed / Використано наявний стан і закрите дерево; консультант виявив помилку повтору, її виправлено й перевірено. Загальний незалежний успіх не заявляється |
| User experience / Зручність | 9/10 | Native Mac guide visually checked, official settings button worked; iOS guide and maximum font tested. VoiceOver not tested / Інструкцію Mac оглянуто, кнопку параметрів перевірено; iOS і найбільший шрифт перевірено. VoiceOver не перевірявся |
| Performance / Швидкодія | 9/10 | Functional progress/scroll tests pass; strict 50 ms / 650 ms synthetic gates remain unproven / Функціональні перевірки прогресу й прокручування успішні; суворі межі 50 мс / 650 мс не підтверджені |

Primary performance measurements failed absolute gates under current workstation load: a 240k-character paragraph produced Chromium tasks up to 61 ms in two of three repeats. WebKit heartbeat gaps stayed at most 31 ms, but two observations were unfinished at 650 ms and one sent 32/34 expected messages in that window. A narrow same-load comparison did not establish a new badge regression; it does not replace the unfavorable primary results. TaskDuration measures accumulated main-thread work, not whole-process CPU. Privacy/network gates passed. / Основні вимірювання за поточного навантаження не виконали абсолютних умов: абзац 240 тисяч символів дав завдання Chromium до 61 мс у двох із трьох повторів. Проміжки таймера WebKit не перевищили 31 мс, але два спостереження не завершилися за 650 мс, одне надіслало 32 із 34 повідомлень у цьому вікні. Вузьке порівняння не довело нової регресії плашки й не замінює несприятливих основних даних. TaskDuration вимірює сумарну роботу головного потоку, а не всього процесу. Захист полів і мережеві межі виконані.

Performance evidence / Дані швидкодії: `build/qa-audit/performance/final-report.md`, `final-gates.json`, `same-load-comparison-results.json`. Measured source SHA256 / Виміряний сценарій: `581fdaeb23e350334ae0ea4089aefaa3aad94e70885a9dee53e47f3bb7eb34f4`. Final source only adds the error-state resume correction / Остаточний сценарій додатково виправляє лише відновлення після помилки: `e3df3e4c73734147615cb89ec2265f30830920197f9baa30764aa1f1736133d8`.

## Distribution boundaries / Межі поширення

Final Mac build 23 is installed and launches; bundled content.js matches source. Physical iPhone build 20 installation is verified, but its received-message runtime remains untested because of device lock. Earlier build 18 received-message behavior was user-confirmed. Simulator checks are separate evidence. / Остаточну збірку Mac 23 встановлено й запущено; сценарій розширення відповідає джерелу. Встановлення збірки iPhone 20 підтверджено, але отримане повідомлення на ній не перевірено через блокування. Раніше користувач підтвердив цю дію на збірці 18. Симулятор є окремим підтвердженням.

Native Safari settings navigation and extension registration were checked. Full native Safari page translation remains manual acceptance; headless WebKit is not that proof. iPhone distribution is direct signed installation, not App Store/TestFlight. / Перехід до параметрів Safari й реєстрацію розширення перевірено. Повний переклад сторінки у справжньому Safari потребує ручного підтвердження; WebKit без вікна цього не доводить. iPhone встановлено напряму з підписом, без публікації в App Store/TestFlight.

App and DMG notarization accepted. Release v2.0.9 targets `9d93144acc14e88446c54b94a36f71fc07ca0495`; GitHub build run 46284793279 passed Swift, Chromium, WebKit, Mac and iOS Simulator builds. Windows run 46284081003 passed on identical Windows inputs. All six anonymous public assets and the latest DMG alias match local bytes. The signed feed is committed after that comparison, retaining all 15 previous entries. Final feed/site HTTP receipts are recorded under `build/release-2.0.9/`. Local build logs are ignored workstation evidence, not committed artifacts. / Apple прийняла програму та інсталятор. Випуск v2.0.9 указує на `9d93144acc14e88446c54b94a36f71fc07ca0495`; запуск GitHub 46284793279 успішно перевірив Swift, Chromium, WebKit, складання Mac і симулятора iOS. Запуск Windows 46284081003 успішний для тих самих джерел Windows. Усі шість публічних файлів і посилання на останній інсталятор побайтово збігаються з локальними. Підписаний канал додається після цього порівняння зі збереженням усіх 15 попередніх записів. Остаточні підтвердження каналу й сайту містяться в `build/release-2.0.9/`. Локальні журнали складання не входять у репозиторій.

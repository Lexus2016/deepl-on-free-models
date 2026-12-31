# Changelog

All notable changes to DeepL-oFM. The format follows
[Keep a Changelog](https://keepachangelog.com/en/1.1.0/); versions use
[Semantic Versioning](https://semver.org/).

## [2.0.12] (2026-12-31)

Mac only. Mac 2.0.12 (26), Safari extension 1.0.14.

- A failed translation now says when the on-device Apple language for that text is not downloaded. The badge on the page, the extension popup and the app offer to download it: the button opens DeepL-oFM with the system download dialog.
- The error and progress bars no longer cover the last lines of a translation in the app.

### Українською

Лише Mac. Mac 2.0.12 (26), розширення Safari 1.0.14.

- Коли переклад не вдався, а мову Apple для цього тексту не завантажено, про це тепер сказано прямо. Плашка на сторінці, панель розширення й застосунок пропонують завантажити її: кнопка відкриває DeepL-oFM із системним вікном завантаження.
- Плашки помилки та ходу перекладу в застосунку більше не закривають останні рядки перекладу.

## [2.0.11] (2026-12-23)

Mac only. Mac 2.0.11 (25), Safari extension 1.0.13.

- Safari: "Translate page" no longer does nothing after the app was updated while Safari stayed open. If a translation still cannot start, the panel now says to quit Safari and open it again instead of asking for a regular website.

### Українською

Лише Mac. Mac 2.0.11 (25), розширення Safari 1.0.13.

- Safari: «Перекласти сторінку» більше не мовчить після оновлення застосунку з відкритим Safari. Якщо переклад усе ж не запускається, панель радить закрити й знову відкрити Safari, а не відкрити звичайну вебсторінку.

## [2.0.10] (2026-12-22)

Mac and Windows now share the version number. Mac 2.0.10 (24), Windows 2.0.10, Safari extension 1.0.12, iPhone direct build 2.0.6 (23).

- Correct translations such as "I recommend this restaurant" are no longer rejected, and a real opening word ("Of course, …") is no longer cut off.
- Finished paragraphs appear at once. After an error or Stop they stay, marked as incomplete; partly translated files can be saved.
- Lines are translated in blocks, sentences broken by line wraps as a whole. Cloud providers get up to three requests at a time.
- Mac: undo works after the text was replaced, Windows-1251 files are read correctly, a damaged history no longer blocks saving, and a shortcut that is taken is shown in the status bar.
- Windows: changed shortcuts are saved, also when recorded on a Cyrillic layout; a minimised window comes back; "Copied" appears only after a real copy; local servers bypass the system proxy. New installs use Ctrl+Alt+D for the selection, because Ctrl+Alt+C types "ć" on a Polish keyboard. Existing shortcuts stay as they are.
- Safari: large pages that change constantly are translated, repeated labels are cached, hidden tabs send nothing, and named submit buttons keep their form value. The extension supports all nine app languages.
- iPhone and iPad: Replace and Copy keep list numbers and dashes.

### Українською

Mac і Windows тепер мають спільний номер версії. Mac 2.0.10 (24), Windows 2.0.10, розширення Safari 1.0.12, пряма збірка iPhone 2.0.6 (23).

- Правильні переклади на кшталт «I recommend this restaurant» більше не відхиляються, а справжнє вступне слово («Звичайно, …») не зникає.
- Готові абзаци видно одразу. Після помилки або «Зупинити» вони лишаються з позначкою «неповний»; частково перекладений файл можна зберегти.
- Рядки перекладаються блоками, розірвані переносами речення йдуть цілими. Хмарні сервіси отримують до трьох запитів одночасно.
- Mac: скасування працює після заміни тексту, файли Windows-1251 читаються правильно, пошкоджена історія не блокує запис, а зайняту комбінацію видно в рядку стану.
- Windows: змінені комбінації зберігаються, зокрема записані на кириличній розкладці; згорнуте вікно відновлюється; «Скопійовано» з'являється лише після справжнього копіювання; локальні сервери обходять системний проксі. Нові встановлення використовують Ctrl+Alt+D для виділеного тексту, бо Ctrl+Alt+C на польській клавіатурі друкує «ć». Наявні комбінації не змінюються.
- Safari: перекладаються великі сторінки, що постійно змінюються, однакові написи беруться з пам'яті, фонові вкладки нічого не надсилають, а кнопки форм з іменем зберігають своє значення. Розширення підтримує всі дев'ять мов застосунку.
- iPhone та iPad: «Замінити» і «Копіювати» зберігають номери списків і риски.

## [Windows 2.0.7] (2026-12-10)

Windows only. The Mac, iPhone and Safari builds are unchanged (Mac stays at 2.0.9).

- Translate selection now works in apps that do not expose their selection to Windows UI Automation. When no selection can be read that way, the app copies it with Ctrl+C and reads the clipboard.
- The fallback replaces the current clipboard text. It never runs for password fields, after the focus changes, for an oversized selection, or in terminal windows, so the keystroke cannot reach a running command.
- In editors where Ctrl+C without a selection copies the current line (for example VS Code), the hotkey translates that line.
- Fix contributed by @acipat (#5).

### Українською

Лише Windows. Збірки для Mac, iPhone і Safari не змінилися (Mac лишається на 2.0.9).

- Переклад виділеного тепер працює в програмах, які не віддають виділення через Windows UI Automation. Якщо виділення цим шляхом не прочитати, програма копіює його через Ctrl+C і читає буфер обміну.
- Запасний шлях замінює поточний текст у буфері обміну. Він не спрацьовує для полів пароля, після зміни фокуса, для завеликого виділення та у вікнах терміналів, тож натискання не потрапить у команду, що виконується.
- У редакторах, де Ctrl+C без виділення копіює поточний рядок (наприклад, VS Code), комбінація перекладе цей рядок.
- Виправлення запропонував @acipat (#5).

## [2.0.9] (2026-11-29)

Safari progress now has Retry after an error and a close button. Retry preserves completed text. Closing hides only the progress card; scrolling can still translate new text. The card automatically hides when the current area is complete.

The app includes an “Install extension in Safari” entry with localized setup steps on Mac and iPhone. On Mac, its button opens Safari's extension settings. The extension is bundled with the app and updates with it; enabling it and website access remain the user's choice.

Large-page scanning and insertion run in bounded work slices. Protected model names retain exact spelling, including when providers copy JSON slash escapes. Existing provider settings are preserved.

Плашка Safari має кнопку «Повторити» після помилки та хрестик для закриття. Повтор зберігає готовий переклад. Закриття прибирає лише плашку; новий текст під час прокручування перекладається далі. Після завершення поточної області плашка ховається автоматично.

До програми Mac та iPhone додано пункт «Встановити розширення в Safari» з перекладеними кроками налаштування. На Mac є кнопка відкриття параметрів розширення Safari. Розширення входить у програму й оновлюється разом із нею; вмикання та доступ до сайтів підтверджує користувач.

Обхід і переклад великих сторінок виконуються порціями. Технічні назви моделей зберігаються точно, навіть коли сервіс копіює екранування JSON. Наявні налаштування сервісів збережені.

Mac 2.0.9 (23), Safari 1.0.10, macOS 14+ on Apple silicon. iPhone direct build 2.0.5 (20). Windows stable remains 2.0.6.
Mac 2.0.9 (23), Safari 1.0.10, macOS 14+ на Apple silicon. Пряма збірка iPhone 2.0.5 (20). Чинний випуск Windows залишається 2.0.6.

## [2.0.8] (2026-11-29)

- Preserve protected model IDs, URLs, email addresses and numeric cells without provider requests.
- Safari pauses on short request limits, shows a countdown and retries at most three times; completed text is retained. Long quota waits stop without repeated requests.
- Show safe error categories for both primary and backup providers. Continuing after an error keeps completed fragments.

### Українською

- Захищені назви моделей, адреси, електронна пошта й числові комірки зберігаються без звернень до сервісів.
- Після короткого обмеження Safari показує очікування та робить до трьох повторів зі збереженням готового тексту. За довгого обмеження зайві повтори не виконуються.
- Окремо показуються безпечні причини відмови основного та резервного сервісів. Продовження після помилки зберігає готові фрагменти.

## [2.0.7] (2026-11-29)

### macOS and iOS

- Translate installed Apple languages locally on macOS/iOS26+, with configured providers when unavailable. Explicit style/tone and writing remain with the selected model.
- Safari translates the current screen plus20% margins and continues while scrolling, shows progress, remembers the target language and preserves links/emphasis with validated contextual text runs.
- Safari backup recovery retries the primary after backup errors and after20 backup requests.
- iPhone system translation accepts late selected text, expands the sheet and starts once automatically. Messages workflow confirmed on the updated physical iPhone (iOS build18).
- The standard Mac installer now includes the Safari extension.

### Українською

- Локальний переклад встановленими мовами Apple на macOS/iOS26+ із переходом до налаштованих сервісів. Явний стиль, тон і редагування виконує вибрана модель.
- Safari перекладає поточний екран із запасом20%, продовжує під час прокручування, показує прогрес, запам’ятовує мову й зберігає посилання та виділення через перевірені контекстні фрагменти.
- Після помилки резервного сервісу та після20 звернень перевіряється основний.
- Системне вікно iPhone приймає відкладений текст, розгортається та автоматично запускає один переклад. Роботу з Повідомленнями підтверджено користувачем на фізичному iPhone зі збіркою18.
- Стандартний інсталятор Mac тепер містить розширення Safari.

## [2.0.6] (2026-11-24)

- Find a language as you type its name or short code. The list follows the
  alphabet of the interface language, with Auto-detect first for the source.
- Use the same search when choosing languages for documents and writing.

### Українською

- Щоб знайти мову, почніть вводити її назву або код. Назви впорядковано за
  абеткою мови інтерфейсу. Автовизначення стоїть першим у списку мов оригіналу.
- Пошук також доступний під час вибору мови для документів і покращення тексту.

## [2.0.5] (2026-11-24)

- Publish macOS and Windows packages from the same main branch revision.
- Graduate the Windows preview to the regular Windows release channel. Windows
  installers have no publisher signature yet. The updater verifies each
  package's separate signature.

### Українською

- Пакети macOS і Windows зібрано з одного коміту гілки main.
- Windows переходить із попереднього випуску до звичайного каналу. Інсталятор
  поки без підпису видавця. Застосунок перевіряє окремий підпис оновлення.

## [2.0.4] (2026-11-24)

### macOS

- Translate selected text from the system Services menu in compatible apps.
- Install by dragging DeepL-oFM to Applications in the new disk image.
- Open Buy Me a Coffee from the About section in Settings.

### iPhone source

- Translate shared text directly in the iOS share sheet.
- Search local translation history and improve writing in the app.
- Open Buy Me a Coffee from the About section in Settings.

### Українською

- На Mac перекладайте виділений текст через системне меню «Служби».
- Новий образ диска показує, куди перетягнути застосунок для встановлення.
- На iPhone додано переклад із меню «Поділитися», історію та покращення тексту.
- У розділі «Про програму» на Mac та iPhone можна купити розробнику каву.

## [2.0.3] (2026-11-23)

### macOS

- The source and target language pickers sit above their respective panes, with
  the swap button centered over the divider.
- The text fields for translation and writing have more room around the text.

### Українською

- Вибір мови оригіналу й перекладу розташовано над відповідними панелями, а
  кнопку обміну мов — над розділювачем.
- Збільшено внутрішні відступи в полях для перекладу й покращення тексту.

## [2.0.2] (2026-11-23)

### macOS

- Turn on **Open at login** in **Settings → Behavior** to start DeepL-oFM when
  you sign in to macOS.
- The logo and tabs now start at the same left margin as the language picker.

### Українською

- Увімкніть **Налаштування → Поведінка → Запускати під час входу в macOS**,
  щоб DeepL-oFM відкривався автоматично.
- Логотип і вкладки вирівняні за лівим краєм перемикача мов.

## [2.0.1] (2026-11-22)

### macOS

- Opening the app again brings back the running window. Only one process can
  run in a macOS user session.
- Stop a translation while it runs. The app keeps the target language you choose
  and uses the selected source language when asking the model to translate.
- Read long results without the app rechecking the whole response for each
  incoming fragment. Local Ollama models can leave memory after five idle
  minutes. New installations warm them up only if you enable that option.
- Open and save files while the window stays responsive. Text and Markdown keep
  paragraph breaks, and fenced code passes through unchanged. If saving fails,
  you can try again without retranslating the document.
- Open a simpler Files screen and read clearer connection and error messages.
  Keyboard focus and labels make the main controls easier to find.

### iPhone

- Stop a request, paste from the clipboard, and copy or share the final result.
- The app has an App Store privacy manifest. iPhone distribution is separate
  from the macOS download.

### Українською

- Повторний запуск відкриває вікно програми, яка вже працює.
- Переклад можна зупинити. Застосунок використовує вибрану мову перекладу й
  передає моделі явно вибрану мову оригіналу.
- Великі відповіді потребують менше процесорного часу. Локальна модель Ollama
  може звільнити пам’ять після п’яти хвилин без запитів. Попереднє завантаження
  можна увімкнути в налаштуваннях.
- Файли відкриваються і зберігаються у фоновому режимі. Порожні рядки між
  абзацами та блоки коду Markdown зберігаються. Якщо запис не вдався, можна
  спробувати ще раз без повторного перекладу.
- На iPhone можна вставити текст, зупинити запит і поділитися результатом.
  Збірка для iPhone поширюється окремо.

## [1.1.2] — 2026-11-22

### Fixed

- File translation uses the configured fallback provider and model when the
  primary fails, including HTTP 429 rate limits, and shows which fallback is
  active.
- The file form sends one request per paragraph, not one per line; a paragraph
  of three lines is now a single request.
- A 429 rate limit is shown as a short human-readable message instead of the
  provider's raw JSON; cloud file requests are paced and retried.

## [1.1.1] — 2026-11-22

### Changed

- File translation lives only in the **Files** tab. The redundant in-window
  File menu and the global drop target on the translation view were removed, so
  a document can no longer be dropped into the text/chat screen.

## [1.1.0] — 2026-11-22

### Added

- **Files tab**: a dedicated form that takes a document, the target language
  and a Translate button. A percentage progress bar follows the translation,
  the output is created as `name_<language>.<extension>` and Save writes it
  wherever you need. The document text is not loaded into the translation
  panes.
- **DeepL Write** mode: rewrite text for clarity, grammar and style while
  keeping the meaning, with the same rendered/text/Markdown views.
- **Voice picker** for speech, with a stop control that works without quitting
  the app. Enhanced and Premium system voices are listed when installed.
- **Percentage progress** in the text and file translation bars.

### Changed

- The Dock icon appears while the window is open and disappears when the window
  is hidden, even in menu-bar-only mode.

## [1.0.10] — 2026-11-22

### Added

- iPhone app source in `ios/`: the same translation core, SwiftUI interface,
  nine interface languages, cloud providers and a custom LAN endpoint. Build
  instructions are in `ios/README.md`.

### Fixed

- Closing the window keeps DeepL-oFM in the menu bar; the clipboard hotkey now
  brings the window back instead of leaving the app active without a window.

## [1.0.9] — 2026-11-22

### Added

- Dock icon switch: hide DeepL-oFM from the Dock and keep it in the menu bar.
  Turning the Dock icon off enables the menu bar icon automatically when it is
  the last way to reach the app.
- README editions for German, French, Spanish, Polish, Portuguese and Italian,
  with localized screenshots, the demo GIF and a language switch across all
  nine editions.

## [1.0.8] — 2026-11-22

### Added

- Interface languages: German, French, Spanish, Polish, Portuguese and Italian,
  alongside English, Ukrainian and Russian.
- Formatting-aware paste: HTML or RTF copied from a browser or a word processor
  is converted to Markdown, so headings, lists, links and emphasis survive
  translation.
- Rendered Markdown view in both panes, with a toggle back to the raw markup.
- File translation for `.txt`, `.md`, `.pdf` and `.docx`, including drag and
  drop and saving the translation back in the original format.
- DOCX is updated in place (only `word/document.xml`), and PDF keeps the
  original pages, images and layout with the translation drawn over each text
  block.
- Refined style and tone selectors; Settings moved into the ⋯ menu, with Escape
  returning to the translation. The Markdown view keeps the line structure of
  PDF and DOCX documents.
- Result pane with three views — rendered Markdown, plain text without markup,
  and the raw Markdown source — with Copy following the active view.
- Paste from clipboard and Translate now actions in the empty panes.

### Fixed

- A model id at the end of a sentence (`Hy-MT2.`) no longer sends the whole line
  back to the source language.
- The hotkey status text updates immediately when the shortcut changes.

### Changed

- Refreshed interface: gradient background, brand mark, provider icon, grouped
  language switcher and settings card accents.
- The interface-language picker is a menu, ready for nine locales.

## [1.0.7] — 2026-11-22

### Added

- Optional fallback provider and model, with its own Keychain-backed key and a
  live model list.
- “Load the translator at launch”: connects to the provider, refreshes the model
  list and warms up a local model.
- Per-language screenshots in `docs/screenshots/{en,uk,ru}/`.
- Trilingual `CONTRIBUTING` and `SECURITY` documents.

### Fixed

- Groq: Unicode hyphens in model IDs (`Hy‑MT2`, U+2011) no longer make the app
  discard a valid translation.
- History tab is hidden while “Keep translation history” is off.
- Wider translation panes and larger line spacing.

### Changed

- Repository description and update feed for 1.0.7.
- GitHub release assets include the DMG, ZIP and appcast.

## [1.0.6] — 2026-11-22

### Added

- Sparkle 2 automatic updates with a signed appcast and a manual
  **Check for Updates…** action.
- Optional automatic download and installation.
- DMG contains an **Applications** shortcut for drag-and-drop installation.

### Fixed

- Hardened runtime and secure timestamp for notarization.
- Sparkle framework is embedded, signed and loaded from
  `Contents/Frameworks`.

## [1.0.5] — 2026-11-22

### Added

- English, Ukrainian and Russian READMEs.
- Notarized DMG; Developer ID signature survives rebuilds.

### Changed

- Renamed the app to DeepL-oFM; history migrates to
  `~/Library/Application Support/DeepL-oFM`.
- Internal bundle identifier `ua.admin.hymt` is kept for permissions and keys.

## [1.0.4] — 2026-11-22

### Added

- Progress display while translating; the finished text appears once.
- Markdown/HTML/RTF clipboard copy and a visible Copy button.
- Protection for URLs, e-mail, model IDs and inline code.

## [1.0.3] — 2026-11-22

### Fixed

- Accessibility permission survives rebuilds with Developer ID signing.
- Hotkey labels show the actual key (`⌥'`, `⌥є`, `⌥⌘T`).

## [1.0.2] — 2026-11-22

### Added

- Provider catalog, Connect flow and model filtering.
- Ollama Cloud, OpenRouter, Groq, Cerebras, LM Studio, oMLX, llama.cpp and
  custom OpenAI-compatible servers.

## [1.0.1] — 2026-11-22

### Fixed

- First-run connection checks and model selection.

## [1.0.0] — 2026-11-22

### Added

- Initial native SwiftUI translator with Hy-MT2 7B through Ollama.
- Two-pane translation, history, hotkeys and Ukrainian/Russian/English UI.

[1.1.2]: https://github.com/Lexus2016/deepl-on-free-models/releases/tag/v1.1.2
[1.1.1]: https://github.com/Lexus2016/deepl-on-free-models/releases/tag/v1.1.1
[1.1.0]: https://github.com/Lexus2016/deepl-on-free-models/releases/tag/v1.1.0
[1.0.10]: https://github.com/Lexus2016/deepl-on-free-models/releases/tag/v1.0.10
[1.0.9]: https://github.com/Lexus2016/deepl-on-free-models/releases/tag/v1.0.9
[1.0.8]: https://github.com/Lexus2016/deepl-on-free-models/releases/tag/v1.0.8
[1.0.7]: https://github.com/Lexus2016/deepl-on-free-models/releases/tag/v1.0.7
[1.0.6]: https://github.com/Lexus2016/deepl-on-free-models/releases/tag/v1.0.6
[1.0.5]: https://github.com/Lexus2016/deepl-on-free-models/releases/tag/v1.0.5
[1.0.4]: https://github.com/Lexus2016/deepl-on-free-models/releases/tag/v1.0.4
[1.0.3]: https://github.com/Lexus2016/deepl-on-free-models/releases/tag/v1.0.3
[1.0.2]: https://github.com/Lexus2016/deepl-on-free-models/releases/tag/v1.0.2
[1.0.1]: https://github.com/Lexus2016/deepl-on-free-models/releases/tag/v1.0.1
[1.0.0]: https://github.com/Lexus2016/deepl-on-free-models/releases/tag/v1.0.0

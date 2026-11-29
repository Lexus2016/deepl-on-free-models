import XCTest

final class SystemTranslationUITests: XCTestCase {
    @MainActor
    func testSelectedTextReachesSystemSheetAndTranslates() throws {
        guard let endpoint = ProcessInfo.processInfo.environment["DEEPL_TEST_SERVER"],
              let url = URL(string: endpoint), ["127.0.0.1", "localhost"].contains(url.host) else {
            throw XCTSkip("Use a loopback fixture serving a Bonjour. textarea and translation / Використайте локальний тестовий сервіс із текстом Bonjour.")
        }
        let app = XCUIApplication()
        app.launchArguments = [
            "-ios.interface", "en", "-ios.provider", "custom", "-ios.baseURL", endpoint,
            "-ios.model", "test", "-ios.source", "auto", "-ios.target", "en",
            "-ios.preferLocalTranslation", "NO"
        ]
        app.launch()
        XCTAssertTrue(app.buttons["translation-settings"].waitForExistence(timeout: 5))

        let safari = XCUIApplication(bundleIdentifier: "com.apple.mobilesafari")
        safari.open(url.deletingLastPathComponent())
        let field = safari.webViews.textViews.firstMatch
        XCTAssertTrue(field.waitForExistence(timeout: 10), safari.debugDescription)
        field.tap()
        // A long press in an editable field moves the caret; double-tap selects the word.
        // Довге натискання в полі пересуває курсор; подвійне натискання виділяє слово.
        let selectedText = field.staticTexts.matching(NSPredicate(format: "label CONTAINS %@", "Bonjour")).firstMatch
        XCTAssertTrue(selectedText.waitForExistence(timeout: 5))
        selectedText.doubleTap()
        let selectAll = safari.descendants(matching: .any).matching(NSPredicate(
            format: "label IN %@", ["Select All", "Вибрати все", "Вибрати всі", "Вибрати весь текст"]
        )).firstMatch
        if selectAll.waitForExistence(timeout: 2), selectAll.isHittable {
            selectAll.tap()
        }
        try chooseSystemTranslation(in: safari)

        let source = safari.staticTexts["shared-source-text"]
        if !source.waitForExistence(timeout: 3) {
            let consent = safari.buttons.matching(NSPredicate(format: "label IN %@", ["Continue", "Продовжити"])).firstMatch
            if consent.exists { consent.tap() }
        }
        XCTAssertTrue(source.waitForExistence(timeout: 8), safari.debugDescription)
        XCTAssertTrue(["Bonjour", "Bonjour."].contains(source.label))
        let action = safari.buttons["shared-translate"]
        XCTAssertTrue(action.isEnabled)
        let result = safari.staticTexts["shared-translation-result"]
        XCTAssertTrue(result.waitForExistence(timeout: 12), safari.debugDescription)
        XCTAssertEqual(result.label, source.label.replacingOccurrences(of: "Bonjour", with: "Good morning"))
        let attachment = XCTAttachment(screenshot: safari.screenshot())
        attachment.lifetime = .keepAlways
        add(attachment)
    }
    @MainActor
    func testMessagesComposeSelectionAutomaticallyReachesSystemSheet() throws {
        #if !targetEnvironment(simulator)
        throw XCTSkip("Synthetic Messages draft test is simulator-only / Тест штучної чернетки лише для симулятора")
        #else
        guard let endpoint = ProcessInfo.processInfo.environment["DEEPL_TEST_SERVER"],
              let url = URL(string: endpoint), ["127.0.0.1", "localhost"].contains(url.host) else {
            throw XCTSkip("Use a loopback fixture / Потрібен локальний тестовий сервіс")
        }
        let app = XCUIApplication()
        app.launchArguments = ["-ios.interface", "en", "-ios.provider", "custom", "-ios.baseURL", endpoint,
            "-ios.model", "test", "-ios.target", "en", "-ios.preferLocalTranslation", "NO", "-ios.keepHistory", "NO"]
        app.launch()
        XCTAssertTrue(app.buttons["translation-settings"].waitForExistence(timeout: 5))
        let messages = XCUIApplication(bundleIdentifier: "com.apple.MobileSMS")
        messages.launch()
        let field = messages.textFields["messageBodyField"]
        if !field.waitForExistence(timeout: 2) {
            let conversation = messages.collectionViews["ConversationList"].cells.firstMatch
            XCTAssertTrue(conversation.waitForExistence(timeout: 5))
            conversation.tap()
        }
        XCTAssertTrue(field.waitForExistence(timeout: 5))
        let existingDraft = field.value as? String ?? ""
        guard existingDraft.isEmpty || existingDraft == field.placeholderValue else {
            throw XCTSkip("Preserve an existing draft / Зберігаємо наявну чернетку")
        }
        defer {
            // Clear only the exact synthetic draft, never tap Send.
            // Прибираємо лише нашу точну чернетку, не натискаємо Надіслати.
            messages.terminate(); messages.launch()
            if !field.waitForExistence(timeout: 1) {
                let conversation = messages.collectionViews["ConversationList"].cells.firstMatch
                if conversation.exists { conversation.tap() }
            }
            if field.waitForExistence(timeout: 2), field.value as? String == "Bonjour." {
                field.tap(); field.typeText(String(repeating: XCUIKeyboardKey.delete.rawValue, count: 8))
            }
        }
        field.tap(); field.typeText("Bonjour."); field.press(forDuration: 1.2)
        let selectAll = messages.descendants(matching: .any).matching(NSPredicate(format: "label IN %@",
            ["Select All", "Вибрати все", "Вибрати всі", "Вибрати весь текст"])).firstMatch
        if selectAll.waitForExistence(timeout: 2), selectAll.isHittable { selectAll.tap() }
        try chooseSystemTranslation(in: messages)

        let source = messages.staticTexts["shared-source-text"]
        XCTAssertTrue(source.waitForExistence(timeout: 10))
        XCTAssertTrue(source.label.contains("Bonjour"))
        let result = messages.staticTexts["shared-translation-result"]
        XCTAssertTrue(result.waitForExistence(timeout: 12))
        XCTAssertTrue(result.label.contains("Good morning"))
        #endif
    }

    @MainActor
    private func chooseSystemTranslation(in app: XCUIApplication) throws {
        let translate = app.descendants(matching: .any).matching(NSPredicate(format: "label IN %@",
            ["Translate", "Перекласти", "Переклад", "Перевести"])).firstMatch
        let selectAll = app.descendants(matching: .any).matching(NSPredicate(format: "label IN %@",
            ["Select All", "Вибрати все", "Вибрати всі", "Вибрати весь текст"])).firstMatch
        let next = app.buttons.matching(NSPredicate(format: "label IN %@",
            ["Next Page", "Next page", "Наступна сторінка"])).firstMatch
        // Selection commands may themselves be on the next menu page.
        // Команди виділення також можуть бути на наступній сторінці меню.
        for _ in 0..<8 {
            if translate.waitForExistence(timeout: 1), translate.isHittable { translate.tap(); return }
            if selectAll.exists, selectAll.isHittable { selectAll.tap(); continue }
            guard next.waitForExistence(timeout: 1), next.isHittable else { break }
            next.tap()
        }
        XCTFail("System Translate command unavailable / Системна команда перекладу недоступна")
        throw NSError(domain: "SystemTranslationUITests", code: 1)
    }

}

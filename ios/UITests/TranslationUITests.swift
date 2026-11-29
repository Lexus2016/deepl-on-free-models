import XCTest

final class TranslationUITests: XCTestCase {
    @MainActor
    func testSafariSetupInstructionsInEnglishAndUkrainian() {
        for code in ["en", "uk"] {
            let app = XCUIApplication()
            app.launchArguments = ["-ios.interface", code]
            if code == "uk" {
                // Verify that long, accessible text can be scrolled without hiding the Done action.
                // Перевіряємо прокручування великого тексту без втрати доступу до кнопки Готово.
                app.launchArguments += ["-UIPreferredContentSizeCategoryName", "UICTContentSizeCategoryAccessibilityXXXL"]
            }
            app.launch()
            let settings = app.buttons["translation-settings"]
            XCTAssertTrue(settings.waitForExistence(timeout: 5))
            settings.tap()
            let setup = app.buttons["safari-extension-setup"]
            if !setup.isHittable { app.swipeUp() }
            XCTAssertTrue(setup.waitForExistence(timeout: 5))
            setup.tap()
            let step = app.descendants(matching: .any)["safari-setup-step-1"].firstMatch
            XCTAssertTrue(step.waitForExistence(timeout: 5))
            XCTAssertTrue(step.label.contains(code == "uk"
                ? "Відкрийте Параметри → Програми → Safari → Розширення."
                : "Open Settings → Apps → Safari → Extensions."))
            XCTAssertFalse(app.buttons["open-safari-settings"].exists)
            let lastStep = app.descendants(matching: .any)["safari-setup-step-3"].firstMatch
            for _ in 0..<12 where !lastStep.isHittable { app.swipeUp() }
            XCTAssertTrue(lastStep.isHittable)
            let done = app.buttons["safari-setup-done"]
            XCTAssertTrue(done.isHittable)
            let attachment = XCTAttachment(screenshot: app.screenshot())
            attachment.name = "Safari-setup-\(code)"
            attachment.lifetime = .keepAlways
            add(attachment)
            done.tap()
            XCTAssertTrue(setup.waitForExistence(timeout: 5))
            app.terminate()
        }
    }

    @MainActor
    func testLanguagePickerFiltersAndAppliesSelection() {
        let app = XCUIApplication()
        app.launchArguments = ["-ios.interface", "en", "-ios.source", "auto", "-ios.target", "en"]
        app.launch()

        let target = app.buttons["Target language"]
        XCTAssertTrue(target.waitForExistence(timeout: 5))
        target.tap()

        let search = app.textFields["Search language"]
        XCTAssertTrue(search.waitForExistence(timeout: 5))
        search.tap()
        search.typeText("fren")

        let french = app.buttons["French"]
        XCTAssertTrue(french.waitForExistence(timeout: 5))
        XCTAssertFalse(app.buttons["Spanish"].exists)
        XCTAssertFalse(app.buttons["Auto-detect"].exists)
        french.tap()

        let selection = NSPredicate(format: "value == %@", "French")
        expectation(for: selection, evaluatedWith: target)
        waitForExpectations(timeout: 5)
    }

    @MainActor
    func testProviderSetupAndPrivacyLink() {
        let app = XCUIApplication()
        // A remote-only setup needs a key even when Apple translation is available.
        // Для налаштування лише віддаленого перекладу потрібен ключ, навіть за доступності Apple.
        app.launchArguments = ["-ios.interface", "en", "-ios.provider", "groq", "-ios.preferLocalTranslation", "NO"]
        app.launch()

        XCTAssertTrue(app.buttons["translation-settings"].waitForExistence(timeout: 5))
        XCTAssertTrue(app.buttons["Add your API key in Settings."].exists)
        app.buttons["translation-settings"].tap()
        XCTAssertTrue(app.navigationBars["Settings"].waitForExistence(timeout: 5))
        XCTAssertTrue(app.secureTextFields["API key"].exists)
        if #available(iOS 18.4, *) {
            XCTAssertTrue(app.buttons["Open Default Apps"].exists)
        }
        let privacyLink = app.descendants(matching: .any)["privacy-policy"].firstMatch
        if !privacyLink.isHittable { app.swipeUp() }
        XCTAssertTrue(privacyLink.exists)
        XCTAssertTrue(privacyLink.isHittable)
        let support = app.descendants(matching: .any)["support-developer"].firstMatch
        if !support.isHittable { app.swipeUp() }
        XCTAssertTrue(support.isHittable)
        XCTAssertEqual(support.label, "Buy the developer a coffee")
    }

    @MainActor
    func testWritingReturnsTextToCopyOrShare() throws {
        guard let server = ProcessInfo.processInfo.environment["DEEPL_TEST_SERVER"],
              URLComponents(string: server)?.host != nil else {
            throw XCTSkip("Set DEEPL_TEST_SERVER to the local QA provider.")
        }
        let app = XCUIApplication()
        app.launchArguments = [
            "-ios.interface", "en", "-ios.provider", "custom", "-ios.baseURL", server,
            "-ios.model", "test"
        ]
        app.launch()

        let writing = app.buttons["translation-write"]
        XCTAssertTrue(writing.waitForExistence(timeout: 5))
        writing.tap()
        let source = app.textViews["write-editor"]
        let action = app.buttons["write-improve"]
        XCTAssertTrue(source.waitForExistence(timeout: 5))
        XCTAssertFalse(action.isEnabled)
        source.tap()
        source.typeText("Good mornng.")
        action.tap()
        XCTAssertTrue(app.staticTexts["Good morning."].waitForExistence(timeout: 12))
        XCTAssertTrue(app.buttons["Copy"].exists)
        XCTAssertTrue(app.buttons["write-share"].exists)
    }

    @MainActor
    func testTranslationAndCancellation() throws {
        guard let server = ProcessInfo.processInfo.environment["DEEPL_TEST_SERVER"],
              URLComponents(string: server)?.host != nil else {
            throw XCTSkip("Set DEEPL_TEST_SERVER to the local QA provider.")
        }
        let app = XCUIApplication()
        app.launchArguments = [
            "-ios.interface", "en", "-ios.provider", "custom", "-ios.baseURL", server,
            "-ios.model", "test", "-ios.source", "auto", "-ios.target", "en", "-ios.keepHistory", "YES"
        ]
        app.launch()

        let source = app.textViews["source-editor"]
        let action = app.buttons["start-or-stop-translation"]
        XCTAssertTrue(source.waitForExistence(timeout: 5))
        source.tap()
        source.typeText("Bonjour.")
        action.tap()
        XCTAssertTrue(app.staticTexts["Good morning."].waitForExistence(timeout: 12))
        XCTAssertTrue(app.buttons["Copy"].exists)
        XCTAssertTrue(app.buttons["Share"].exists)
        app.buttons["Copy"].tap()

        app.buttons["translation-history"].tap()
        XCTAssertTrue(app.navigationBars["History"].waitForExistence(timeout: 5))
        let entry = app.staticTexts["Good morning."].firstMatch
        XCTAssertTrue(entry.waitForExistence(timeout: 5))
        app.buttons.matching(identifier: "history-entry").firstMatch.tap()
        XCTAssertTrue(app.buttons["Copy translation"].waitForExistence(timeout: 5))
        app.navigationBars["Translation"].buttons["History"].tap()
        app.navigationBars["History"].buttons["Done"].tap()

        app.swipeDown()
        app.buttons["Clear"].tap()
        source.tap()
        source.typeText("Attendez.")
        action.tap()
        let stopping = NSPredicate(format: "label == %@", "Stop")
        expectation(for: stopping, evaluatedWith: action)
        waitForExpectations(timeout: 5)
        action.tap()
        XCTAssertTrue(action.isEnabled)
        XCTAssertEqual(action.label, "Translate now")
        XCTAssertFalse(app.staticTexts["Please wait."].exists)
    }
}

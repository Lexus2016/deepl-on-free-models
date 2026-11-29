import Observation
import SwiftUI
import TranslationUIProvider
import XCTest
@testable import DeepL_oFM

@MainActor
final class SystemTranslationViewTests: XCTestCase {
    func testTextArrivingAfterSceneCreationIsObserved() throws {
        let context = TestTranslationContext()
        let view = SystemTranslationView(context: context, configuration: nil)
        let changed = expectation(description: "Late text invalidates the view / Відкладений текст оновлює екран")

        _ = withObservationTracking {
            view.body
        } onChange: {
            changed.fulfill()
        }
        let initial = view.translationView
        XCTAssertEqual(initial.sourceText, "")

        context.inputText = AttributedString("Bonjour.\nRoaming en la UE.")
        wait(for: [changed], timeout: 1)
        let updated = view.translationView
        XCTAssertEqual(updated.sourceText, "Bonjour.\nRoaming en la UE.")
    }

    func testExistingSelectionIsShownImmediately() throws {
        let context = TestTranslationContext()
        context.inputText = AttributedString("Привіт 👋")
        let view = SystemTranslationView(context: context, configuration: nil)
        let content = view.translationView
        XCTAssertEqual(content.sourceText, "Привіт 👋")
        XCTAssertNil(context.finishedTranslation)
        XCTAssertEqual(context.expansions, 0)
    }

    func testNewSystemContextUsesTheNewMessageAndReplacementCallback() throws {
        let previous = TestTranslationContext()
        previous.inputText = AttributedString("Previous message")
        let next = TestTranslationContext()
        next.inputText = AttributedString("Next message")
        next.allowsReplacement = true

        var view = SystemTranslationView(context: previous, configuration: nil)
        _ = view.body
        view = SystemTranslationView(context: next, configuration: nil)
        let content = view.translationView
        XCTAssertEqual(content.sourceText, "Next message")
        try XCTUnwrap(content.onReplace)("Наступне повідомлення")
        XCTAssertNil(previous.finishedTranslation)
        XCTAssertEqual(next.finishedTranslation, AttributedString("Наступне повідомлення"))
    }

    func testChangedAndClearedSelectionAreObserved() throws {
        let context = TestTranslationContext()
        context.inputText = AttributedString("First message")
        let view = SystemTranslationView(context: context, configuration: nil)
        for input in [AttributedString("Second message"), nil] {
            let changed = expectation(description: "Selection update / Зміна виділення")
            withObservationTracking { _ = view.body } onChange: { changed.fulfill() }
            context.inputText = input
            wait(for: [changed], timeout: 1)
            let content = view.translationView
            XCTAssertEqual(content.sourceText, input.map { String($0.characters) } ?? "")
        }
    }

    func testReplacementAvailabilityIsObservedAndResultIsForwarded() throws {
        let context = TestTranslationContext()
        let view = SystemTranslationView(context: context, configuration: nil)
        let changed = expectation(description: "Replacement availability / Доступність заміни")
        _ = withObservationTracking {
            view.body
        } onChange: { changed.fulfill() }
        let initial = view.translationView
        XCTAssertNil(initial.onReplace)

        context.allowsReplacement = true
        wait(for: [changed], timeout: 1)
        let updated = view.translationView
        let replace = try XCTUnwrap(updated.onReplace)
        replace("Добрий день.")
        XCTAssertEqual(context.finishedTranslation, AttributedString("Добрий день."))
        updated.onTranslationStarted()
        XCTAssertEqual(context.expansions, 1)
    }

    func testEmptyInputCannotStartTranslationAndLateInputEnablesIt() {
        let model = TranslationModel()
        for (text, expected) in [("", false), (" \n\t", false), ("Roaming en la UE.", true), ("", false)] {
            model.sourceText = text
            model.sourceDidChange(language: .uk)
            XCTAssertEqual(model.hasInput, expected)
            XCTAssertFalse(model.isTranslating)
        }
    }

    func testSharedModelRendersLocalTranslationWithoutProviderKey() async throws {
        let model = TranslationModel(service: TranslationService(apple: AppleTranslationEngine(translate: { _, _, _ in "Берег річки." })))
        model.sourceText = "The river bank."
        model.sourceDidChange(language: .uk)
        let configuration = IOSTranslationConfiguration(provider: .groq, baseURL: "https://unused.invalid", model: "",
            apiKey: "", targetCode: "uk", interfaceLanguage: .uk, style: .auto, tone: .standard, preferLocalTranslation: true)
        model.translate(configuration: configuration, sourceCode: "en")
        for _ in 0..<40 {
            if !model.isTranslating { break }
            try await Task.sleep(for: .milliseconds(25))
        }
        XCTAssertNil(model.errorMessage)
        XCTAssertEqual(model.translatedText, "Берег річки.")
        XCTAssertEqual(model.plainText, "Берег річки.")
        XCTAssertEqual(model.engineTitle, "Apple")
    }

    func testEngineCancellationDoesNotLeaveSharedModelBusy() async throws {
        let model = TranslationModel(service: TranslationService(apple: AppleTranslationEngine(translate: { _, _, _ in throw CancellationError() })))
        model.sourceText = "The river bank."
        let configuration = IOSTranslationConfiguration(provider: .groq, baseURL: "https://unused.invalid", model: "",
            apiKey: "", targetCode: "uk", interfaceLanguage: .uk, style: .auto, tone: .standard, preferLocalTranslation: true)
        model.translate(configuration: configuration, sourceCode: "en")
        for _ in 0..<40 {
            if !model.isTranslating { break }
            try await Task.sleep(for: .milliseconds(25))
        }
        XCTAssertFalse(model.isTranslating)
        XCTAssertTrue(model.translatedText.isEmpty)
        XCTAssertNil(model.errorMessage)
    }

    func testSharedModelCancellationStopsLocalWork() async throws {
        let model = TranslationModel(service: TranslationService(apple: AppleTranslationEngine(translate: { _, _, _ in
            try await Task.sleep(for: .seconds(30)); return "Не показувати."
        })))
        model.sourceText = "The river bank."
        let configuration = IOSTranslationConfiguration(provider: .groq, baseURL: "https://unused.invalid", model: "",
            apiKey: "", targetCode: "uk", interfaceLanguage: .uk, style: .auto, tone: .standard, preferLocalTranslation: true)
        model.translate(configuration: configuration, sourceCode: "en")
        model.cancel()
        try await Task.sleep(for: .milliseconds(50))
        XCTAssertFalse(model.isTranslating)
        XCTAssertTrue(model.translatedText.isEmpty)
        XCTAssertNil(model.errorMessage)
    }

    private var localConfiguration: IOSTranslationConfiguration {
        IOSTranslationConfiguration(provider: .groq, baseURL: "https://unused.invalid", model: "", apiKey: "",
            targetCode: "uk", interfaceLanguage: .uk, style: .auto, tone: .standard, preferLocalTranslation: true)
    }

    func testHostedSystemSheetReceivesLateInputAndAutomaticallyTranslatesOnce() async throws {
        let context = TestTranslationContext()
        let recorder = InputRequestRecorder()
        let model = TranslationModel(service: TranslationService(apple: AppleTranslationEngine(translate: { text, _, target in
            await recorder.append(text: text, target: target)
            return "Берег річки."
        })))
        let controller = UIHostingController(rootView: SystemTranslationView(context: context, configuration: localConfiguration, model: model))
        let window = UIWindow(frame: UIScreen.main.bounds)
        window.rootViewController = controller; window.makeKeyAndVisible()
        defer { window.isHidden = true; window.rootViewController = nil }
        try await Task.sleep(for: .milliseconds(100))
        let recordedValue1 = await recorder.countValue()
        XCTAssertEqual(recordedValue1, 0)
        XCTAssertTrue(model.sourceText.isEmpty)
        context.inputText = AttributedString("The river bank.")
        for _ in 0..<60 {
            if model.translatedText == "Берег річки." { break }
            try await Task.sleep(for: .milliseconds(25))
        }
        XCTAssertEqual(model.sourceText, "The river bank.")
        XCTAssertEqual(model.translatedText, "Берег річки.")
        let recordedValue2 = await recorder.countValue()
        XCTAssertEqual(recordedValue2, 1)
        let recordedValue3 = await recorder.lastTarget()
        XCTAssertEqual(recordedValue3, "uk")
        context.allowsReplacement = true
        try await Task.sleep(for: .milliseconds(250))
        let recordedValue4 = await recorder.countValue()
        XCTAssertEqual(recordedValue4, 1)
        context.inputText = AttributedString("A different river.")
        for _ in 0..<60 {
            if await recorder.countValue() == 2, !model.isTranslating { break }
            try await Task.sleep(for: .milliseconds(25))
        }
        XCTAssertEqual(model.sourceText, "A different river.")
        let recordedValue5 = await recorder.countValue()
        XCTAssertEqual(recordedValue5, 2)
        context.inputText = nil
        try await Task.sleep(for: .milliseconds(100))
        XCTAssertTrue(model.sourceText.isEmpty)
        XCTAssertTrue(model.translatedText.isEmpty)
    }

    func testHostedImmediateInputAndInitialUkrainianTargetDoNotCancelAutomaticTranslation() async throws {
        let context = TestTranslationContext()
        context.inputText = AttributedString("The river bank.")
        let recorder = InputRequestRecorder()
        let model = TranslationModel(service: TranslationService(apple: AppleTranslationEngine(translate: { text, _, target in
            await recorder.append(text: text, target: target)
            try await Task.sleep(for: .milliseconds(100))
            return "Берег річки."
        })))
        let controller = UIHostingController(rootView: SystemTranslationView(context: context, configuration: localConfiguration, model: model))
        let window = UIWindow(frame: UIScreen.main.bounds)
        window.rootViewController = controller; window.makeKeyAndVisible()
        defer { window.isHidden = true; window.rootViewController = nil }
        for _ in 0..<60 {
            if model.translatedText == "Берег річки." { break }
            try await Task.sleep(for: .milliseconds(25))
        }
        XCTAssertEqual(model.translatedText, "Берег річки.")
        let recordedValue6 = await recorder.countValue()
        XCTAssertEqual(recordedValue6, 1)
        let recordedValue7 = await recorder.lastTarget()
        XCTAssertEqual(recordedValue7, "uk")
        XCTAssertGreaterThan(context.expansions, 0)
    }

    func testHostedChangedInputCancelsEarlierResultAndDisappearanceCancelsPendingStart() async throws {
        let context = TestTranslationContext()
        context.inputText = AttributedString("First request.")
        let recorder = InputRequestRecorder()
        let model = TranslationModel(service: TranslationService(apple: AppleTranslationEngine(translate: { text, _, target in
            await recorder.append(text: text, target: target)
            if text == "First request." {
                try await Task.sleep(for: .seconds(2))
                return "Перший переклад."
            }
            return "Другий переклад."
        })))
        let controller = UIHostingController(rootView: SystemTranslationView(context: context, configuration: localConfiguration, model: model))
        let window = UIWindow(frame: UIScreen.main.bounds)
        window.rootViewController = controller; window.makeKeyAndVisible()
        defer { window.isHidden = true; window.rootViewController = nil }
        for _ in 0..<40 {
            if await recorder.countValue() == 1 { break }
            try await Task.sleep(for: .milliseconds(25))
        }
        context.inputText = AttributedString("Second request.")
        for _ in 0..<60 {
            if model.translatedText == "Другий переклад." { break }
            try await Task.sleep(for: .milliseconds(25))
        }
        XCTAssertEqual(model.translatedText, "Другий переклад.")
        let completedRequests = await recorder.countValue()
        XCTAssertEqual(completedRequests, 2)
        context.inputText = AttributedString("Third request.")
        window.isHidden = true; window.rootViewController = nil
        try await Task.sleep(for: .milliseconds(300))
        let afterDismissal = await recorder.countValue()
        XCTAssertEqual(afterDismissal, 2)
        XCTAssertFalse(model.isTranslating)
    }

    func testHostedShareSheetStillWaitsForManualTranslation() async throws {
        let recorder = InputRequestRecorder()
        let model = TranslationModel(service: TranslationService(apple: AppleTranslationEngine(translate: { text, _, target in
            await recorder.append(text: text, target: target)
            return "Берег річки."
        })))
        let controller = UIHostingController(rootView: InlineTranslationView(sourceText: "The river bank.", configuration: localConfiguration, model: model))
        let window = UIWindow(frame: UIScreen.main.bounds)
        window.rootViewController = controller; window.makeKeyAndVisible()
        defer { window.isHidden = true; window.rootViewController = nil }
        try await Task.sleep(for: .milliseconds(400))
        XCTAssertEqual(model.sourceText, "The river bank.")
        XCTAssertTrue(model.hasInput)
        XCTAssertTrue(model.translatedText.isEmpty)
        let recordedValue8 = await recorder.countValue()
        XCTAssertEqual(recordedValue8, 0)
    }

}

@Observable
private final class TestTranslationContext: TranslationUIProviderContext {
    var inputText: AttributedString?
    var allowsReplacement = false
    var finishedTranslation: AttributedString?
    var expansions = 0

    func finish(translation: AttributedString?) { finishedTranslation = translation }
    func expandSheet() { expansions += 1 }
}

private actor InputRequestRecorder {
    private var requests: [(text: String, target: String)] = []
    func append(text: String, target: String) { requests.append((text, target)) }
    func countValue() -> Int { requests.count }
    func lastTarget() -> String? { requests.last?.target }
}

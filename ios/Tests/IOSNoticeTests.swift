import SwiftUI
import XCTest
@testable import DeepL_oFM

@MainActor
final class IOSNoticeTests: XCTestCase {
    func testNoticeGrowsWithTheSystemTextSize() {
        func height(_ size: DynamicTypeSize) -> CGFloat {
            let view = IOSNotice(text: "The translation is incomplete.").environment(\.dynamicTypeSize, size)
            return UIHostingController(rootView: view).sizeThatFits(in: CGSize(width: 320, height: CGFloat.greatestFiniteMagnitude)).height
        }
        XCTAssertGreaterThan(height(.accessibility3), height(.large) * 1.3)
    }
}

import SwiftUI

/// A warning under the result; its text follows the system text size.
/// Попередження під результатом; розмір тексту залежить від системного налаштування.
struct IOSNotice: View {
    let text: String

    var body: some View {
        HStack(alignment: .top, spacing: 8) {
            Image(systemName: "exclamationmark.triangle.fill")
                .foregroundStyle(IOSTheme.warning)
                .accessibilityHidden(true)
            Text(text)
                .foregroundStyle(IOSTheme.text.opacity(0.9))
                .fixedSize(horizontal: false, vertical: true)
        }
        .font(.footnote)
        .padding(10)
        .frame(maxWidth: .infinity, alignment: .leading)
        .background(
            RoundedRectangle(cornerRadius: 10, style: .continuous)
                .fill(Color(hex: 0x2A1A1C))
        )
    }
}

import SwiftUI

/// 设计令牌：与只读原型 prototype/index.html 的 :root 变量一一对应。
enum WBTheme {
    static let bg = Color(red: 0xe9 / 255.0, green: 0xed / 255.0, blue: 0xf3 / 255.0)
    static let bg2 = Color(red: 0xf3 / 255.0, green: 0xf5 / 255.0, blue: 0xf9 / 255.0)
    static let surface = Color.white
    static let surface2 = Color(red: 0xf7 / 255.0, green: 0xf9 / 255.0, blue: 0xfc / 255.0)
    static let ink = Color(red: 0x11 / 255.0, green: 0x18 / 255.0, blue: 0x27 / 255.0)
    static let ink2 = Color(red: 0x4b / 255.0, green: 0x55 / 255.0, blue: 0x63 / 255.0)
    static let ink3 = Color(red: 0x8b / 255.0, green: 0x95 / 255.0, blue: 0xa7 / 255.0)
    static let line = Color(red: 0xe3 / 255.0, green: 0xe8 / 255.0, blue: 0xf0 / 255.0)
    static let accent = Color(red: 0x2f / 255.0, green: 0x6b / 255.0, blue: 0xdf / 255.0)
    static let accentInk = Color(red: 0x1f / 255.0, green: 0x4f / 255.0, blue: 0xb0 / 255.0)
    static let accentTint = Color(red: 0xea / 255.0, green: 0xf1 / 255.0, blue: 0xff / 255.0)
    static let ok = Color(red: 0x12 / 255.0, green: 0x85 / 255.0, blue: 0x5f / 255.0)
    static let okBg = Color(red: 0xe9 / 255.0, green: 0xf8 / 255.0, blue: 0xf1 / 255.0)
    static let warn = Color(red: 0xb9 / 255.0, green: 0x76 / 255.0, blue: 0x14 / 255.0)
    static let warnBg = Color(red: 0xff / 255.0, green: 0xf6 / 255.0, blue: 0xe8 / 255.0)
}

/// 内容卡片：白底、14 圆角、细描边，非玻璃层（数据层不玻璃化）。
struct WBCardModifier: ViewModifier {
    var padding: CGFloat = 16
    func body(content: Content) -> some View {
        content
            .padding(padding)
            .frame(maxWidth: .infinity, alignment: .leading)
            .background(WBTheme.surface, in: RoundedRectangle(cornerRadius: 14, style: .continuous))
            .overlay(
                RoundedRectangle(cornerRadius: 14, style: .continuous)
                    .strokeBorder(WBTheme.line, lineWidth: 1)
            )
            .shadow(color: Color.black.opacity(0.04), radius: 4, y: 1)
    }
}

extension View {
    func wbCard(padding: CGFloat = 16) -> some View {
        modifier(WBCardModifier(padding: padding))
    }
}
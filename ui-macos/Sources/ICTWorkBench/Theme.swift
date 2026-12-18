import SwiftUI

/// 设计令牌：与只读原型 prototype/index.html 的 :root 变量对应；玻璃层使用系统 Liquid Glass 采样真实背景。
enum WBTheme {
    static let bg = Color(red: 0xe4 / 255.0, green: 0xec / 255.0, blue: 0xfa / 255.0)
    static let bg2 = Color(red: 0xf3 / 255.0, green: 0xf6 / 255.0, blue: 0xfd / 255.0)
    static let surface = Color.white
    static let surface2 = Color(red: 0xf7 / 255.0, green: 0xf9 / 255.0, blue: 0xfc / 255.0)
    static let ink = Color(red: 0x11 / 255.0, green: 0x18 / 255.0, blue: 0x27 / 255.0)
    static let ink2 = Color(red: 0x4b / 255.0, green: 0x55 / 255.0, blue: 0x63 / 255.0)
    static let ink3 = Color(red: 0x6f / 255.0, green: 0x7a / 255.0, blue: 0x8f / 255.0)
    static let line = Color(red: 0xd8 / 255.0, green: 0xe2 / 255.0, blue: 0xf2 / 255.0)
    static let accent = Color(red: 0x2f / 255.0, green: 0x6b / 255.0, blue: 0xdf / 255.0)
    static let accentInk = Color(red: 0x1f / 255.0, green: 0x4f / 255.0, blue: 0xb0 / 255.0)
    static let accentTint = Color(red: 0xea / 255.0, green: 0xf1 / 255.0, blue: 0xff / 255.0)
    static let ok = Color(red: 0x0f / 255.0, green: 0x85 / 255.0, blue: 0x5f / 255.0)
    static let okBg = Color(red: 0xe4 / 255.0, green: 0xf8 / 255.0, blue: 0xef / 255.0)
    static let warn = Color(red: 0xb0 / 255.0, green: 0x6c / 255.0, blue: 0x0c / 255.0)
    static let warnBg = Color(red: 0xff / 255.0, green: 0xf1 / 255.0, blue: 0xd9 / 255.0)
}

/// 全窗口环境背景：多层色彩、缓慢漂移的光斑与细线网格。
/// 这里的层次不是装饰——原生 Liquid Glass 需要背后有可采样、可折射的内容，
/// 否则玻璃只会呈现一片白。光斑缓慢移动时，玻璃边缘的折射与高光也会随之实时更新。
struct WBAmbientBackdrop: View {
    @Environment(\.accessibilityReduceTransparency) private var reduceTransparency
    @Environment(\.accessibilityReduceMotion) private var reduceMotion
    @State private var drift = false

    var body: some View {
        GeometryReader { geo in
            ZStack {
                LinearGradient(
                    colors: [
                        Color(red: 0xda / 255.0, green: 0xe8 / 255.0, blue: 0xff / 255.0),
                        Color(red: 0xec / 255.0, green: 0xf1 / 255.0, blue: 0xff / 255.0),
                        Color(red: 0xf9 / 255.0, green: 0xea / 255.0, blue: 0xf2 / 255.0),
                        Color(red: 0xdf / 255.0, green: 0xf5 / 255.0, blue: 0xf1 / 255.0),
                    ],
                    startPoint: .topLeading,
                    endPoint: .bottomTrailing
                )

                if !reduceTransparency {
                    // 流动的色团：给玻璃提供折射与透色的来源。
                    Circle()
                        .fill(RadialGradient(colors: [Color(red: 0x6d / 255.0, green: 0xa6 / 255.0, blue: 0xff / 255.0).opacity(0.62), .clear], center: .center, startRadius: 20, endRadius: 390))
                        .frame(width: 780, height: 780)
                        .blur(radius: 18)
                        .position(x: geo.size.width * (drift ? 0.18 : 0.06), y: geo.size.height * (drift ? 0.28 : 0.10))
                    Circle()
                        .fill(RadialGradient(colors: [Color(red: 0x5c / 255.0, green: 0xd8 / 255.0, blue: 0xc6 / 255.0).opacity(0.50), .clear], center: .center, startRadius: 20, endRadius: 340))
                        .frame(width: 660, height: 660)
                        .blur(radius: 22)
                        .position(x: geo.size.width * (drift ? 0.86 : 0.72), y: geo.size.height * (drift ? 0.14 : 0.34))
                    Circle()
                        .fill(RadialGradient(colors: [Color(red: 0xb2 / 255.0, green: 0x92 / 255.0, blue: 0xff / 255.0).opacity(0.46), .clear], center: .center, startRadius: 20, endRadius: 360))
                        .frame(width: 700, height: 700)
                        .blur(radius: 20)
                        .position(x: geo.size.width * (drift ? 0.62 : 0.88), y: geo.size.height * (drift ? 0.96 : 0.76))
                    Circle()
                        .fill(RadialGradient(colors: [Color(red: 0xff / 255.0, green: 0xb6 / 255.0, blue: 0x8f / 255.0).opacity(0.42), .clear], center: .center, startRadius: 20, endRadius: 330))
                        .frame(width: 620, height: 620)
                        .blur(radius: 24)
                        .position(x: geo.size.width * (drift ? 0.16 : 0.38), y: geo.size.height * (drift ? 0.88 : 0.72))
                }

                // 细线网络：玻璃边缘会把经过的线条弯折、位移，让折射肉眼可见。
                Canvas { context, size in
                    let step: CGFloat = 92
                    var vertical = Path()
                    var x: CGFloat = -size.height
                    while x < size.width + size.height {
                        vertical.move(to: CGPoint(x: x, y: 0))
                        vertical.addLine(to: CGPoint(x: x + size.height * 0.42, y: size.height))
                        x += step
                    }
                    context.stroke(vertical, with: .color(.white.opacity(0.46)), lineWidth: 1)

                    var waves = Path()
                    for row in 0..<7 {
                        let baseY = size.height * CGFloat(row) / 6
                        waves.move(to: CGPoint(x: 0, y: baseY))
                        waves.addCurve(
                            to: CGPoint(x: size.width, y: baseY + 26),
                            control1: CGPoint(x: size.width * 0.33, y: baseY - 46),
                            control2: CGPoint(x: size.width * 0.68, y: baseY + 62)
                        )
                    }
                    context.stroke(waves, with: .color(Color(red: 0.16, green: 0.34, blue: 0.68).opacity(0.18)), lineWidth: 1.2)

                    for ring in 0..<5 {
                        let inset = CGFloat(ring) * 76 + 40
                        let rect = CGRect(x: -inset, y: size.height * 0.62 - inset, width: size.width * 0.7 + inset * 2, height: size.height * 0.7 + inset * 2)
                        context.stroke(
                            Path(roundedRect: rect, cornerRadius: 120),
                            with: .color(.white.opacity(0.28)),
                            lineWidth: 1
                        )
                    }
                }
                .blendMode(.softLight)

                if reduceTransparency {
                    Color.white.opacity(0.72)
                }
            }
        }
        .ignoresSafeArea()
        .onAppear {
            guard !reduceMotion else { return }
            withAnimation(.easeInOut(duration: 16).repeatForever(autoreverses: true)) {
                drift = true
            }
        }
    }
}

/// 玻璃边缘：细高光勾边 + 内侧反射 + 随鼠标/指针位置移动的光斑 + 柔和环境阴影。
/// 不使用粗黑描边或大范围发光，避免盖住内部文字。
struct WBGlassRim<S: InsettableShape>: ViewModifier {
    let shape: S
    var lineWidth: CGFloat = 1
    var spotlight: Bool = true
    @State private var pointer: CGPoint?

    func body(content: Content) -> some View {
        content
            .overlay {
                shape.strokeBorder(
                    LinearGradient(
                        colors: [
                            Color.white.opacity(0.94),
                            Color.white.opacity(0.22),
                            Color.white.opacity(0.62),
                            Color(red: 0.10, green: 0.18, blue: 0.32).opacity(0.10),
                        ],
                        startPoint: .topLeading,
                        endPoint: .bottomTrailing
                    ),
                    lineWidth: lineWidth
                )
                .blendMode(.screen)
                .allowsHitTesting(false)
            }
            .overlay {
                shape.strokeBorder(
                    LinearGradient(
                        colors: [
                            Color(red: 0.10, green: 0.18, blue: 0.32).opacity(0.12),
                            .clear,
                            Color.white.opacity(0.30),
                        ],
                        startPoint: .topLeading,
                        endPoint: .bottomTrailing
                    ),
                    lineWidth: 0.6
                )
                .blur(radius: 0.4)
                .allowsHitTesting(false)
            }
            .overlay {
                if spotlight {
                    GeometryReader { geo in
                        let point = normalizedPoint(in: geo.size)
                        shape.fill(
                            RadialGradient(
                                colors: [Color.white.opacity(0.30), Color.white.opacity(0.07), .clear],
                                center: UnitPoint(x: point.x, y: point.y),
                                startRadius: 0,
                                endRadius: max(150, min(geo.size.width, geo.size.height) * 0.95)
                            )
                        )
                        .blendMode(.plusLighter)
                    }
                    .allowsHitTesting(false)
                }
            }
            .onContinuousHover(coordinateSpace: .local) { phase in
                switch phase {
                case .active(let point): pointer = point
                case .ended: pointer = nil
                }
            }
            .shadow(color: Color(red: 0.10, green: 0.19, blue: 0.36).opacity(0.13), radius: 16, x: 0, y: 8)
            .shadow(color: Color.white.opacity(0.50), radius: 1, x: 0, y: 1)
    }

    private func normalizedPoint(in size: CGSize) -> CGPoint {
        guard let pointer, size.width > 0, size.height > 0 else {
            return CGPoint(x: 0.18, y: 0.02)
        }
        return CGPoint(
            x: min(1, max(0, pointer.x / size.width)),
            y: min(1, max(0, pointer.y / size.height))
        )
    }
}

private struct WBGlassSurfaceModifier<S: InsettableShape>: ViewModifier {
    let shape: S
    var interactive: Bool
    var tint: Color?
    var spotlight: Bool
    @Environment(\.accessibilityReduceTransparency) private var reduceTransparency
    @Environment(\.accessibilityReduceMotion) private var reduceMotion

    @ViewBuilder
    func body(content: Content) -> some View {
        if reduceTransparency {
            content
                .background(WBTheme.surface.opacity(0.90), in: shape)
                .overlay(shape.strokeBorder(WBTheme.line, lineWidth: 1))
                .shadow(color: Color.black.opacity(0.05), radius: 6, y: 2)
        } else {
            let glass: Glass = {
                var base: Glass = .regular
                if interactive && !reduceMotion { base = base.interactive() }
                if let tint { base = base.tint(tint) }
                return base
            }()
            content
                .glassEffect(glass, in: shape)
                .modifier(WBGlassRim(shape: shape, spotlight: spotlight))
        }
    }
}

extension View {
    /// 原生 Liquid Glass 表面：折射、模糊、边缘高光全部由系统材质实时计算。
    func wbGlass<S: InsettableShape>(
        _ shape: S,
        interactive: Bool = false,
        tint: Color? = nil,
        spotlight: Bool = true
    ) -> some View {
        modifier(WBGlassSurfaceModifier(shape: shape, interactive: interactive, tint: tint, spotlight: spotlight))
    }

    func wbGlassCard(radius: CGFloat = 18, interactive: Bool = false) -> some View {
        wbGlass(RoundedRectangle(cornerRadius: radius, style: .continuous), interactive: interactive)
    }

    func wbGlassCapsule(interactive: Bool = true, tint: Color? = nil) -> some View {
        wbGlass(Capsule(), interactive: interactive, tint: tint, spotlight: false)
    }

    /// 弹窗底面：让系统 sheet 透明并铺上与主窗口同源的环境背景，内部玻璃控件才有可采样的折射内容。
    func wbGlassSheet() -> some View {
        GlassEffectContainer(spacing: 12) { self }
            .background { WBAmbientBackdrop().opacity(0.96) }
            .presentationBackground(.clear)
    }

    /// 玻璃输入框：透明输入面 + 玻璃底座，保持输入文字清晰。
    func wbGlassField(radius: CGFloat = 10) -> some View {
        self
            .textFieldStyle(.plain)
            .padding(.horizontal, 10)
            .padding(.vertical, 6)
            .wbGlass(RoundedRectangle(cornerRadius: radius, style: .continuous), interactive: true, spotlight: false)
    }
}

/// 内容卡片：原生液态玻璃 + 细边缘高光 + 动态光斑；文字保持清晰。
struct WBCardModifier: ViewModifier {
    var padding: CGFloat = 16
    var radius: CGFloat = 18

    func body(content: Content) -> some View {
        content
            .padding(padding)
            .frame(maxWidth: .infinity, alignment: .leading)
            .wbGlassCard(radius: radius)
    }
}

extension View {
    func wbCard(padding: CGFloat = 16) -> some View {
        modifier(WBCardModifier(padding: padding))
    }
}

/// 按压反馈：按下缩小、轻微提亮，松开用欠阻尼弹簧回弹；用于不自带玻璃的点击控件。
struct WBPressBounceButtonStyle: ButtonStyle {
    var scale: CGFloat = 0.955
    @Environment(\.accessibilityReduceMotion) private var reduceMotion

    func makeBody(configuration: Configuration) -> some View {
        configuration.label
            .scaleEffect(configuration.isPressed ? scale : 1)
            .brightness(configuration.isPressed ? 0.04 : 0)
            .offset(y: configuration.isPressed ? 0.5 : 0)
            .animation(reduceMotion ? nil : .spring(response: 0.26, dampingFraction: 0.56), value: configuration.isPressed)
    }
}

extension ButtonStyle where Self == WBPressBounceButtonStyle {
    static var wbPressable: WBPressBounceButtonStyle { .init() }
}
import SwiftUI
import UIKit

enum AppThemeMode: String, CaseIterable, Identifiable {
    case dark
    case light
    case auto

    var id: String { rawValue }

    var title: String {
        switch self {
        case .dark: return L("Тёмная", "Dark")
        case .light: return L("Светлая", "Light")
        case .auto: return L("Системная", "System")
        }
    }

    var colorScheme: ColorScheme? {
        switch self {
        case .dark: return .dark
        case .light: return .light
        case .auto: return nil
        }
    }
}

enum AppTextSize: String, CaseIterable, Identifiable {
    case small = "s"
    case medium = "m"
    case large = "l"

    var id: String { rawValue }

    var title: String {
        switch self {
        case .small: return L("Мелкий", "Small")
        case .medium: return L("Обычный", "Normal")
        case .large: return L("Крупный", "Large")
        }
    }

    var bodySize: CGFloat {
        switch self {
        case .small: return 14.5
        case .medium: return 15.5
        case .large: return 17.0
        }
    }

    var scaleFactor: CGFloat {
        bodySize / 15.5
    }
}

enum Theme {
    // Adaptive palette matching the web prototype (dark & light warm graphite / paper)
    static let bg = Color.adaptive(dark: 0x1B1B19, light: 0xF7F5EF)
    static let bg2 = Color.adaptive(dark: 0x222220, light: 0xEFECE4)
    static let surface = Color.adaptive(dark: 0x292927, light: 0xFFFFFF)
    static let surface2 = Color.adaptive(dark: 0x323230, light: 0xF0EDE5)
    static let surface3 = Color.adaptive(dark: 0x3B3B38, light: 0xE5E1D6)
    static let sheet = Color.adaptive(dark: 0x242422, light: 0xFBFAF6)
    static let code = Color.adaptive(dark: 0x141413, light: 0xF0EDE5)

    static let line = Color.adaptive(dark: 0xF3F0E8, darkAlpha: 0.09, light: 0x1E1C14, lightAlpha: 0.09)
    static let line2 = Color.adaptive(dark: 0xF3F0E8, darkAlpha: 0.16, light: 0x1E1C14, lightAlpha: 0.17)

    static let text = Color.adaptive(dark: 0xF3F0E8, light: 0x1D1C18)
    static let text2 = Color.adaptive(dark: 0xB6B2A7, light: 0x55524A)
    static let text3 = Color.adaptive(dark: 0x7E7B72, light: 0x8D8A80)

    static let accent = Color.adaptive(dark: 0xEFECE3, light: 0x1D1C18)
    static let onAccent = Color.adaptive(dark: 0x151514, light: 0xF7F5EF)

    static let ok = Color.adaptive(dark: 0x6CCB8D, light: 0x1F9D55)
    static let warn = Color.adaptive(dark: 0xE8B650, light: 0xB7791F)
    static let bad = Color.adaptive(dark: 0xE8705F, light: 0xD14B3A)
    static let info = Color.adaptive(dark: 0x6F9BF5, light: 0x3B6EE0)
    static let glass = Color.adaptive(dark: 0x1B1B19, darkAlpha: 0.78, light: 0xF7F5EF, lightAlpha: 0.80)

    static let claude = Color(hex: 0xD97150)
    static let gpt = Color(hex: 0x6679FF)
    static let gemini = Color(hex: 0xFFFFFF)
    static let purple = Color(hex: 0x8D6CF0)

    // Backwards-compatible aliases
    static let sidebar = bg2
    static let card = surface
    static let cardHi = surface2
    static let input = surface
    static let border = line2
    static let faint = text3

    static func providerColor(_ provider: Provider?) -> Color {
        switch provider {
        case .claude: return claude
        case .codex: return gpt
        case .gemini: return gemini
        case .none: return text2
        }
    }

    static func providerAssetName(_ provider: Provider?) -> String {
        switch provider {
        case .claude: return "ProviderClaude"
        case .codex: return "ProviderCodex"
        case .gemini: return "ProviderGemini"
        case .none: return "ProviderClaude"
        }
    }
}

extension Color {
    init(hex: UInt32, alpha: Double = 1.0) {
        let r = Double((hex >> 16) & 0xFF) / 255.0
        let g = Double((hex >> 8) & 0xFF) / 255.0
        let b = Double(hex & 0xFF) / 255.0
        self.init(.sRGB, red: r, green: g, blue: b, opacity: alpha)
    }

    static func adaptive(
        dark: UInt32,
        darkAlpha: CGFloat = 1.0,
        light: UInt32,
        lightAlpha: CGFloat = 1.0
    ) -> Color {
        Color(uiColor: UIColor { traits in
            let isLight = traits.userInterfaceStyle == .light
            let hex = isLight ? light : dark
            let alpha = isLight ? lightAlpha : darkAlpha
            let r = CGFloat((hex >> 16) & 0xFF) / 255.0
            let g = CGFloat((hex >> 8) & 0xFF) / 255.0
            let b = CGFloat(hex & 0xFF) / 255.0
            return UIColor(red: r, green: g, blue: b, alpha: alpha)
        })
    }
}

// MARK: - Shared Brand & Custom Vector Icons

struct AppLogoView: View {
    var size: CGFloat = 68
    var cornerRadius: CGFloat = 20

    var body: some View {
        Image("AppLogo")
            .resizable()
            .scaledToFit()
            .frame(width: size, height: size)
            .clipShape(RoundedRectangle(cornerRadius: cornerRadius, style: .continuous))
            .shadow(color: Color.black.opacity(0.35), radius: 14, y: 6)
    }
}

struct ProviderIconView: View {
    let provider: Provider?
    var size: CGFloat = 20
    var cornerRadius: CGFloat = 6

    var body: some View {
        Image(Theme.providerAssetName(provider))
            .resizable()
            .scaledToFill()
            .frame(width: size, height: size)
            .clipShape(RoundedRectangle(cornerRadius: cornerRadius, style: .continuous))
    }
}

/// Custom 3-line hamburger icon matching prototype (middle line shorter)
struct HamburgerIcon: View {
    var color: Color = Theme.text
    var size: CGFloat = 22

    var body: some View {
        Canvas { ctx, canvasSize in
            let w = canvasSize.width
            let h = canvasSize.height
            let sx = w / 24.0
            let sy = h / 24.0

            var path = Path()
            path.move(to: CGPoint(x: 4 * sx, y: 7 * sy))
            path.addLine(to: CGPoint(x: 20 * sx, y: 7 * sy))
            path.move(to: CGPoint(x: 4 * sx, y: 12 * sy))
            path.addLine(to: CGPoint(x: 14 * sx, y: 12 * sy))
            path.move(to: CGPoint(x: 4 * sx, y: 17 * sy))
            path.addLine(to: CGPoint(x: 20 * sx, y: 17 * sy))

            ctx.stroke(
                path,
                with: .color(color),
                style: StrokeStyle(lineWidth: 1.9 * sx, lineCap: .round, lineJoin: .round)
            )
        }
        .frame(width: size, height: size)
    }
}

/// Custom gear icon matching the approved web prototype gear SVG
struct GearIcon: View {
    var color: Color = Theme.text2
    var size: CGFloat = 22

    var body: some View {
        Image(systemName: "gearshape")
            .font(.system(size: size * 0.86, weight: .medium))
            .foregroundStyle(color)
            .frame(width: size, height: size)
    }
}

import Foundation
import SwiftUI

/// Язык интерфейса. По умолчанию русский, как было; переключается в настройках.
enum AppLanguage: String, CaseIterable, Identifiable {
    case ru
    case en

    var id: String { rawValue }
    var title: String { self == .ru ? "Русский" : "English" }
    var locale: Locale { Locale(identifier: self == .ru ? "ru_RU" : "en_US") }

    static let defaultsKey = "myagents.language"
    static var current = AppLanguage(rawValue: UserDefaults.standard.string(forKey: defaultsKey) ?? "") ?? .ru
}

private struct AppLanguageKey: EnvironmentKey {
    static let defaultValue: AppLanguage = AppLanguage.current
}

extension EnvironmentValues {
    var appLanguage: AppLanguage {
        get { self[AppLanguageKey.self] }
        set { self[AppLanguageKey.self] = newValue }
    }
}

/// Та же форма, что `t(ru, en)` на ПК.
func L(_ ru: String, _ en: String) -> String {
    AppLanguage.current == .ru ? ru : en
}

/// «1 действие / 2 действия / 5 действий», для английского — единственное и множественное.
func plural(_ n: Int, _ one: String, _ few: String, _ many: String, en: (String, String)) -> String {
    if AppLanguage.current == .en {
        return "\(n) \(n == 1 ? en.0 : en.1)"
    }
    let m100 = n % 100
    let m10 = n % 10
    let word: String
    if (11...14).contains(m100) {
        word = many
    } else if m10 == 1 {
        word = one
    } else if (2...4).contains(m10) {
        word = few
    } else {
        word = many
    }
    return "\(n) \(word)"
}

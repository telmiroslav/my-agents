import Foundation

/// Правила текста поля ввода, общие с ПК: продолжение списков и подсказки «/команд».
enum ComposerText {
    /// Нажат перевод строки в конце строки списка: новая строка получает следующий маркер,
    /// а на пустом пункте список заканчивается. nil — это не тот случай, текст не трогаем.
    static func continueList(old: String, new: String) -> String? {
        guard new == old + "\n" else { return nil }
        let lineStart = old.lastIndex(of: "\n").map { old.index(after: $0) } ?? old.startIndex
        guard let item = listItem(String(old[lineStart...])) else { return nil }
        if item.text.trimmingCharacters(in: .whitespaces).isEmpty {
            return String(old[..<lineStart])
        }
        return new + item.indent + item.nextMarker
    }

    /// Разбор строки списка: отступ, маркер следующего пункта, текст этого пункта.
    private static func listItem(_ line: String) -> (indent: String, nextMarker: String, text: String)? {
        let indent = String(line.prefix { $0 == " " || $0 == "\t" })
        let body = String(line.dropFirst(indent.count))

        for marker in ["- ", "* ", "+ "] where body.hasPrefix(marker) {
            let rest = String(body.dropFirst(marker.count))
            // Пункт с галочкой продолжается пустой галочкой.
            for box in ["[ ] ", "[x] ", "[X] "] where rest.hasPrefix(box) {
                return (indent, marker + "[ ] ", String(rest.dropFirst(box.count)))
            }
            return (indent, marker, rest)
        }

        let digits = body.prefix { $0.isASCII && $0.isNumber }
        guard !digits.isEmpty, digits.count <= 9, let number = Int(digits) else { return nil }
        let afterDigits = body.dropFirst(digits.count)
        guard let delimiter = afterDigits.first, delimiter == "." || delimiter == ")",
              afterDigits.dropFirst().first == " " else { return nil }
        return (indent, "\(number + 1)\(delimiter) ", String(afterDigits.dropFirst(2)))
    }

    /// Незаконченная «/команда» в конце текста: в начале или после пробела и переноса.
    static func slashQuery(_ text: String) -> (start: String.Index, query: String)? {
        let start = text.lastIndex(where: \.isWhitespace).map { text.index(after: $0) } ?? text.startIndex
        let token = text[start...]
        guard token.first == "/" else { return nil }
        let query = token.dropFirst()
        // Вторая косая черта — это путь, а не команда.
        guard !query.contains("/") else { return nil }
        return (start, String(query))
    }

    static func matches(_ commands: [SlashCommand], query: String) -> [SlashCommand] {
        let q = query.lowercased()
        let found = commands.filter { q.isEmpty || $0.name.lowercased().contains(q) }
        let sorted = found.sorted { a, b in
            let aPrefix = a.name.lowercased().hasPrefix(q)
            let bPrefix = b.name.lowercased().hasPrefix(q)
            if aPrefix != bPrefix { return aPrefix }
            return a.name.lowercased() < b.name.lowercased()
        }
        return Array(sorted.prefix(60))
    }

    static func insertCommand(_ name: String, into text: String) -> String {
        guard let token = slashQuery(text) else { return "/\(name) " }
        return String(text[..<token.start]) + "/\(name) "
    }
}

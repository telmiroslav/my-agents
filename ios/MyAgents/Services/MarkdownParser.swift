import Foundation

struct MarkdownListItem: Equatable {
    /// «•», «3.», «☐» или «☑».
    let marker: String
    let blocks: [MarkdownBlock]
}

enum MarkdownColumnAlignment: Equatable {
    case leading
    case center
    case trailing
}

indirect enum MarkdownBlock: Equatable {
    case heading(level: Int, text: String)
    case paragraph(String)
    case code(language: String, code: String)
    case quote([MarkdownBlock])
    case list([MarkdownListItem])
    case table(header: [String], alignments: [MarkdownColumnAlignment], rows: [[String]])
    case rule
}

/// Блочный разбор markdown: заголовки, абзацы, вложенные списки, цитаты, таблицы, код.
/// Строчную разметку (жирный, курсив, код, ссылки) разбирает Foundation при показе.
enum MarkdownParser {
    static func parse(_ markdown: String) -> [MarkdownBlock] {
        parse(lines: markdown.replacingOccurrences(of: "\t", with: "    ").components(separatedBy: "\n"), depth: 0)
    }

    private static func parse(lines: [String], depth: Int) -> [MarkdownBlock] {
        var blocks: [MarkdownBlock] = []
        var paragraph: [String] = []
        var i = 0

        func flush() {
            let joined = paragraph.joined(separator: "\n").trimmingCharacters(in: .whitespacesAndNewlines)
            if !joined.isEmpty { blocks.append(.paragraph(joined)) }
            paragraph = []
        }

        while i < lines.count {
            let line = lines[i]
            let trimmed = line.trimmingCharacters(in: .whitespaces)

            if let fence = fenceMarker(trimmed) {
                flush()
                let indent = leadingSpaces(line)
                let language = String(trimmed.drop { $0 == fence.first }).trimmingCharacters(in: .whitespaces)
                var code: [String] = []
                i += 1
                while i < lines.count {
                    let inner = lines[i].trimmingCharacters(in: .whitespaces)
                    if inner.hasPrefix(fence), inner.allSatisfy({ $0 == fence.first }) { break }
                    code.append(dropSpaces(lines[i], upTo: indent))
                    i += 1
                }
                blocks.append(.code(language: language, code: code.joined(separator: "\n")))
                i += 1
                continue
            }

            if trimmed.isEmpty {
                flush()
                i += 1
                continue
            }

            if let heading = heading(trimmed) {
                flush()
                blocks.append(.heading(level: heading.0, text: heading.1))
                i += 1
                continue
            }

            if isRule(trimmed) {
                flush()
                blocks.append(.rule)
                i += 1
                continue
            }

            if trimmed.hasPrefix(">"), depth < 6 {
                flush()
                var quoted: [String] = []
                while i < lines.count {
                    let q = lines[i].trimmingCharacters(in: .whitespaces)
                    guard q.hasPrefix(">") else { break }
                    var rest = q.dropFirst()
                    if rest.first == " " { rest = rest.dropFirst() }
                    quoted.append(String(rest))
                    i += 1
                }
                blocks.append(.quote(parse(lines: quoted, depth: depth + 1)))
                continue
            }

            if trimmed.contains("|"), i + 1 < lines.count, let alignments = tableSeparator(lines[i + 1]) {
                let header = cells(trimmed)
                if header.count == alignments.count {
                    flush()
                    var rows: [[String]] = []
                    i += 2
                    while i < lines.count {
                        let row = lines[i].trimmingCharacters(in: .whitespaces)
                        guard !row.isEmpty, row.contains("|") else { break }
                        var values = cells(row)
                        while values.count < header.count { values.append("") }
                        rows.append(Array(values.prefix(header.count)))
                        i += 1
                    }
                    blocks.append(.table(header: header, alignments: alignments, rows: rows))
                    continue
                }
            }

            if let first = listItem(line), depth < 6 {
                flush()
                var items: [MarkdownListItem] = []
                while i < lines.count, let item = listItem(lines[i]), item.indent <= first.indent + 1 {
                    var content = [item.text]
                    i += 1
                    var blankSeen = false
                    while i < lines.count {
                        let next = lines[i]
                        let nextTrimmed = next.trimmingCharacters(in: .whitespaces)
                        if nextTrimmed.isEmpty {
                            blankSeen = true
                            content.append("")
                            i += 1
                            continue
                        }
                        let spaces = leadingSpaces(next)
                        if spaces > item.indent + 1 {
                            content.append(dropSpaces(next, upTo: item.contentIndent))
                        } else if !blankSeen, listItem(next) == nil, !startsBlock(nextTrimmed) {
                            content.append(nextTrimmed)
                        } else {
                            break
                        }
                        i += 1
                    }
                    items.append(MarkdownListItem(marker: item.marker, blocks: parse(lines: content, depth: depth + 1)))
                }
                blocks.append(.list(items))
                continue
            }

            paragraph.append(line)
            i += 1
        }

        flush()
        return blocks
    }

    // MARK: - Line kinds

    private static func leadingSpaces(_ line: String) -> Int {
        line.prefix { $0 == " " }.count
    }

    private static func dropSpaces(_ line: String, upTo count: Int) -> String {
        String(line.dropFirst(min(count, leadingSpaces(line))))
    }

    private static func fenceMarker(_ trimmed: String) -> String? {
        for char in ["`", "~"] {
            let marker = String(trimmed.prefix { String($0) == char })
            if marker.count >= 3 { return marker }
        }
        return nil
    }

    private static func heading(_ trimmed: String) -> (Int, String)? {
        let level = trimmed.prefix { $0 == "#" }.count
        guard (1...6).contains(level), trimmed.dropFirst(level).first == " " else { return nil }
        return (level, String(trimmed.dropFirst(level + 1)).trimmingCharacters(in: .whitespaces))
    }

    private static func isRule(_ trimmed: String) -> Bool {
        let compact = trimmed.filter { $0 != " " }
        guard compact.count >= 3, let first = compact.first, "-*_".contains(first) else { return false }
        return compact.allSatisfy { $0 == first }
    }

    private static func startsBlock(_ trimmed: String) -> Bool {
        fenceMarker(trimmed) != nil || heading(trimmed) != nil || isRule(trimmed) || trimmed.hasPrefix(">") || trimmed.hasPrefix("|")
    }

    private static func cells(_ row: String) -> [String] {
        var t = row.trimmingCharacters(in: .whitespaces)
        if t.hasPrefix("|") { t.removeFirst() }
        if t.hasSuffix("|"), !t.hasSuffix("\\|") { t.removeLast() }
        let placeholder = "\u{1}"
        return t.replacingOccurrences(of: "\\|", with: placeholder)
            .components(separatedBy: "|")
            .map { $0.replacingOccurrences(of: placeholder, with: "|").trimmingCharacters(in: .whitespaces) }
    }

    private static func tableSeparator(_ line: String) -> [MarkdownColumnAlignment]? {
        let t = line.trimmingCharacters(in: .whitespaces)
        guard t.contains("-"), t.contains("|"), t.allSatisfy({ "|-: ".contains($0) }) else { return nil }
        var result: [MarkdownColumnAlignment] = []
        for cell in cells(t) {
            guard cell.contains("-") else { return nil }
            switch (cell.hasPrefix(":"), cell.hasSuffix(":")) {
            case (true, true): result.append(.center)
            case (false, true): result.append(.trailing)
            default: result.append(.leading)
            }
        }
        return result
    }

    private struct ListLine {
        let indent: Int
        let contentIndent: Int
        let marker: String
        let text: String
    }

    private static func listItem(_ line: String) -> ListLine? {
        let indent = leadingSpaces(line)
        let body = line.dropFirst(indent)
        var markerLength = 0
        var marker = ""
        if let first = body.first, "-*+•".contains(first) {
            markerLength = 1
            marker = "•"
        } else {
            let digits = body.prefix { $0.isASCII && $0.isNumber }
            guard !digits.isEmpty, digits.count <= 9 else { return nil }
            let after = body.dropFirst(digits.count).first
            guard after == "." || after == ")" else { return nil }
            markerLength = digits.count + 1
            marker = "\(digits)."
        }
        let rest = body.dropFirst(markerLength)
        guard rest.first == " " else { return nil }
        var text = String(rest.drop { $0 == " " })
        if marker == "•" {
            if text.hasPrefix("[ ] ") {
                marker = "☐"
                text.removeFirst(4)
            } else if text.hasPrefix("[x] ") || text.hasPrefix("[X] ") {
                marker = "☑"
                text.removeFirst(4)
            }
        }
        return ListLine(indent: indent, contentIndent: indent + markerLength + 1, marker: marker, text: text)
    }
}

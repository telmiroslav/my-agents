import SwiftUI
import UIKit

private final class MarkdownBlockBox: NSObject {
    let blocks: [MarkdownBlock]
    init(_ blocks: [MarkdownBlock]) { self.blocks = blocks }
}

private enum MarkdownCache {
    static let blocks: NSCache<NSString, MarkdownBlockBox> = {
        let c = NSCache<NSString, MarkdownBlockBox>()
        c.countLimit = 400
        return c
    }()

    static func parse(_ markdown: String) -> [MarkdownBlock] {
        let key = markdown as NSString
        if let hit = blocks.object(forKey: key) {
            return hit.blocks
        }
        let parsed = MarkdownParser.parse(markdown)
        blocks.setObject(MarkdownBlockBox(parsed), forKey: key)
        return parsed
    }
}

/// Markdown ответа: блоки разбирает `MarkdownParser`, строчную разметку — Foundation.
struct MarkdownContentView: View {
    @EnvironmentObject private var store: AppStore
    let markdown: String

    var body: some View {
        MarkdownBlocksView(blocks: MarkdownCache.parse(markdown), size: store.textSize.bodySize, color: Theme.text)
            .equatable()
    }
}

private struct MarkdownBlocksView: View, Equatable {
    let blocks: [MarkdownBlock]
    let size: CGFloat
    let color: Color

    var body: some View {
        VStack(alignment: .leading, spacing: 8) {
            ForEach(Array(blocks.enumerated()), id: \.offset) { _, block in
                blockView(block)
            }
        }
    }

    /// Вложенные блоки (цитаты, пункты списка) заворачиваются в `AnyView`: тип не может ссылаться сам на себя.
    private func nested(_ inner: [MarkdownBlock], color: Color) -> AnyView {
        AnyView(MarkdownBlocksView(blocks: inner, size: size, color: color))
    }

    @ViewBuilder
    private func blockView(_ block: MarkdownBlock) -> some View {
        switch block {
        case let .heading(level, text):
            InlineMarkdownText(text: text, size: size * headingScale(level), weight: .bold, color: color)
                .equatable()
                .padding(.top, 6)
        case let .paragraph(text):
            InlineMarkdownText(text: text, size: size, weight: .regular, color: color)
                .equatable()
        case let .code(language, code):
            CodeBlockView(language: language, code: code)
        case let .quote(inner):
            nested(inner, color: Theme.text2)
                .padding(.leading, 13)
                .overlay(alignment: .leading) {
                    RoundedRectangle(cornerRadius: 2)
                        .fill(Theme.line2)
                        .frame(width: 3)
                }
        case let .list(items):
            VStack(alignment: .leading, spacing: 6) {
                ForEach(Array(items.enumerated()), id: \.offset) { _, item in
                    HStack(alignment: .firstTextBaseline, spacing: 8) {
                        Text(item.marker)
                            .font(.system(size: size))
                            .foregroundStyle(Theme.text3)
                            .monospacedDigit()
                            .frame(minWidth: 14, alignment: .trailing)
                        nested(item.blocks, color: color)
                    }
                }
            }
            .padding(.leading, 2)
        case let .table(header, alignments, rows):
            MarkdownTableView(header: header, alignments: alignments, rows: rows, size: size)
        case .rule:
            Rectangle()
                .fill(Theme.line2)
                .frame(height: 0.5)
                .padding(.vertical, 4)
        }
    }

    private func headingScale(_ level: Int) -> CGFloat {
        switch level {
        case 1: return 1.28
        case 2: return 1.16
        case 3: return 1.06
        default: return 1.0
        }
    }
}

struct InlineMarkdownText: View, Equatable {
    let text: String
    let size: CGFloat
    var weight: Font.Weight = .regular
    var color: Color = Theme.text

    var body: some View {
        Text(InlineMarkdown.attributed(text))
            .font(.system(size: size, weight: weight))
            .lineSpacing(3.5)
            .foregroundStyle(color)
            .tint(Theme.info)
            .textSelection(.enabled)
            .fixedSize(horizontal: false, vertical: true)
    }
}

private final class AttributedBox: NSObject {
    let value: AttributedString
    init(_ value: AttributedString) { self.value = value }
}

enum InlineMarkdown {
    private static let cache: NSCache<NSString, AttributedBox> = {
        let c = NSCache<NSString, AttributedBox>()
        c.countLimit = 800
        return c
    }()

    static func attributed(_ source: String) -> AttributedString {
        let key = source as NSString
        if let hit = cache.object(forKey: key) {
            return hit.value
        }
        let options = AttributedString.MarkdownParsingOptions(interpretedSyntax: .inlineOnlyPreservingWhitespace)
        var result = (try? AttributedString(markdown: source, options: options)) ?? AttributedString(source)
        let codeRanges = result.runs.compactMap { run -> Range<AttributedString.Index>? in
            run.inlinePresentationIntent?.contains(.code) == true ? run.range : nil
        }
        for range in codeRanges {
            result[range].backgroundColor = Theme.surface2
        }
        autolink(&result)
        cache.setObject(AttributedBox(result), forKey: key)
        return result
    }

    static func plain(_ source: String) -> String {
        String(attributed(source).characters)
    }

    private static let detector = try? NSDataDetector(types: NSTextCheckingResult.CheckingType.link.rawValue)

    /// Голые адреса становятся ссылками; домены без схемы и почту не трогаем.
    private static func autolink(_ attributed: inout AttributedString) {
        let plain = String(attributed.characters)
        guard plain.contains("http") || plain.contains("www."), let detector else { return }
        let matches = detector.matches(in: plain, range: NSRange(plain.startIndex..., in: plain))
        for match in matches {
            guard let url = match.url, let range = Range(match.range, in: plain) else { continue }
            let found = plain[range]
            guard found.hasPrefix("http://") || found.hasPrefix("https://") || found.hasPrefix("www.") else { continue }
            let start = plain.distance(from: plain.startIndex, to: range.lowerBound)
            let count = plain.distance(from: range.lowerBound, to: range.upperBound)
            let lower = attributed.characters.index(attributed.startIndex, offsetBy: start)
            let upper = attributed.characters.index(lower, offsetBy: count)
            let linked = attributed[lower..<upper].runs.contains { $0.link != nil || $0.inlinePresentationIntent?.contains(.code) == true }
            if !linked {
                attributed[lower..<upper].link = url
            }
        }
    }
}

private struct MarkdownTableView: View {
    let header: [String]
    let alignments: [MarkdownColumnAlignment]
    let rows: [[String]]
    let size: CGFloat

    private let maxColumn: CGFloat = 240

    /// Ширина столбца по самой длинной ячейке: внутри горизонтальной прокрутки текст сам не переносится.
    private var widths: [CGFloat] {
        let regular = UIFont.systemFont(ofSize: size - 1)
        let bold = UIFont.boldSystemFont(ofSize: size - 1)
        func width(_ text: String, _ font: UIFont) -> CGFloat {
            ceil((InlineMarkdown.plain(text) as NSString).size(withAttributes: [.font: font]).width) + 4
        }
        return header.indices.map { column in
            var best = width(header[column], bold)
            for row in rows where column < row.count {
                best = max(best, width(row[column], regular))
            }
            return min(maxColumn, max(32, best))
        }
    }

    var body: some View {
        let columns = widths
        ScrollView(.horizontal, showsIndicators: false) {
            VStack(alignment: .leading, spacing: 0) {
                row(header, widths: columns, bold: true)
                    .background(Theme.surface2)
                ForEach(Array(rows.enumerated()), id: \.offset) { _, values in
                    Rectangle().fill(Theme.line).frame(height: 0.5)
                    row(values, widths: columns, bold: false)
                }
            }
            .fixedSize(horizontal: true, vertical: false)
            .background(Theme.surface)
            .clipShape(RoundedRectangle(cornerRadius: 12, style: .continuous))
            .overlay(
                RoundedRectangle(cornerRadius: 12, style: .continuous)
                    .stroke(Theme.line2, lineWidth: 0.5)
            )
        }
    }

    private func row(_ values: [String], widths: [CGFloat], bold: Bool) -> some View {
        HStack(alignment: .top, spacing: 16) {
            ForEach(widths.indices, id: \.self) { column in
                InlineMarkdownText(
                    text: column < values.count ? values[column] : "",
                    size: size - 1,
                    weight: bold ? .semibold : .regular
                )
                .frame(width: widths[column], alignment: alignment(column))
                .multilineTextAlignment(textAlignment(column))
            }
        }
        .padding(.horizontal, 12)
        .padding(.vertical, 8)
    }

    private func alignment(_ column: Int) -> Alignment {
        switch column < alignments.count ? alignments[column] : .leading {
        case .leading: return .leading
        case .center: return .center
        case .trailing: return .trailing
        }
    }

    private func textAlignment(_ column: Int) -> TextAlignment {
        switch column < alignments.count ? alignments[column] : .leading {
        case .leading: return .leading
        case .center: return .center
        case .trailing: return .trailing
        }
    }
}

struct CodeBlockView: View {
    @EnvironmentObject private var store: AppStore

    let language: String
    let code: String

    @State private var copied = false

    var body: some View {
        VStack(alignment: .leading, spacing: 0) {
            HStack {
                Text(language.isEmpty ? L("код", "code") : language)
                    .font(.system(size: 11.5, design: .monospaced))
                    .foregroundStyle(Theme.text3)

                Spacer()

                Button {
                    store.copyText(code)
                    copied = true
                    DispatchQueue.main.asyncAfter(deadline: .now() + 1.5) {
                        copied = false
                    }
                } label: {
                    HStack(spacing: 5) {
                        Image(systemName: copied ? "checkmark" : "doc.on.doc")
                            .font(.system(size: 11.5))
                        Text(copied ? L("Скопировано", "Copied") : L("Копировать", "Copy"))
                            .font(.system(size: 11.5, weight: .medium))
                    }
                    .foregroundStyle(copied ? Theme.ok : Theme.text2)
                    .padding(.horizontal, 9)
                    .padding(.vertical, 5)
                    .contentShape(Rectangle())
                }
                .buttonStyle(.plain)
            }
            .padding(.leading, 12)
            .padding(.trailing, 6)
            .padding(.vertical, 4)
            .overlay(alignment: .bottom) {
                Rectangle().fill(Theme.line).frame(height: 0.5)
            }

            ScrollView(.horizontal, showsIndicators: false) {
                Text(code)
                    .font(.system(size: 12.3, design: .monospaced))
                    .lineSpacing(3)
                    .foregroundStyle(Theme.text)
                    .textSelection(.enabled)
                    .fixedSize(horizontal: false, vertical: true)
                    .padding(.horizontal, 13)
                    .padding(.vertical, 11)
            }
        }
        .background(Theme.code)
        .clipShape(RoundedRectangle(cornerRadius: 14, style: .continuous))
        .overlay(
            RoundedRectangle(cornerRadius: 14, style: .continuous)
                .stroke(Theme.line, lineWidth: 0.5)
        )
    }
}

// MARK: - Selection across blocks

/// Весь ответ одним текстом: выделение пальцем через абзацы и блоки кода, двойной и тройной тап.
struct SelectTextSheet: View {
    @Environment(\.dismiss) private var dismiss
    @Environment(\.appLanguage) private var _lang
    let markdown: String
    let size: CGFloat

    var body: some View {
        let _ = _lang
        NavigationStack {
            SelectableTextView(text: SelectableTextView.render(MarkdownParser.parse(markdown), size: size))
                .background(Theme.bg)
                .navigationTitle(L("Выделить текст", "Select text"))
                .navigationBarTitleDisplayMode(.inline)
                .toolbar {
                    ToolbarItem(placement: .confirmationAction) {
                        Button(L("Готово", "Done")) { dismiss() }
                    }
                }
        }
    }
}

private struct SelectableTextView: UIViewRepresentable {
    let text: NSAttributedString

    func makeUIView(context: Context) -> UITextView {
        let view = UITextView()
        view.isEditable = false
        view.isSelectable = true
        view.backgroundColor = .clear
        view.textContainerInset = UIEdgeInsets(top: 16, left: 12, bottom: 24, right: 12)
        view.dataDetectorTypes = [.link]
        return view
    }

    func updateUIView(_ view: UITextView, context: Context) {
        view.attributedText = text
    }

    static func render(_ blocks: [MarkdownBlock], size: CGFloat) -> NSAttributedString {
        let color = UIColor(Theme.text)
        let result = NSMutableAttributedString()

        func add(_ string: String, _ font: UIFont) {
            result.append(NSAttributedString(string: string, attributes: [.font: font, .foregroundColor: color]))
        }

        func walk(_ blocks: [MarkdownBlock], indent: String) {
            for block in blocks {
                switch block {
                case let .heading(_, text):
                    add(indent + InlineMarkdown.plain(text) + "\n\n", .boldSystemFont(ofSize: size + 1))
                case let .paragraph(text):
                    add(indent + InlineMarkdown.plain(text) + "\n\n", .systemFont(ofSize: size))
                case let .code(_, code):
                    add(code + "\n\n", .monospacedSystemFont(ofSize: size - 2.5, weight: .regular))
                case let .quote(inner):
                    walk(inner, indent: indent + "> ")
                case let .list(items):
                    for item in items {
                        add(indent + item.marker + " ", .systemFont(ofSize: size))
                        if case let .paragraph(first) = item.blocks.first {
                            add(InlineMarkdown.plain(first) + "\n", .systemFont(ofSize: size))
                            walk(Array(item.blocks.dropFirst()), indent: indent + "    ")
                        } else {
                            add("\n", .systemFont(ofSize: size))
                            walk(item.blocks, indent: indent + "    ")
                        }
                    }
                    add("\n", .systemFont(ofSize: size * 0.5))
                case let .table(header, _, rows):
                    for row in [header] + rows {
                        add(indent + row.map(InlineMarkdown.plain).joined(separator: "\t") + "\n", .systemFont(ofSize: size - 1))
                    }
                    add("\n", .systemFont(ofSize: size))
                case .rule:
                    add("———\n\n", .systemFont(ofSize: size))
                }
            }
        }

        walk(blocks, indent: "")
        return result
    }
}

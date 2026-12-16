import Foundation

enum MediaKind {
    case image
    case video
    case file

    static let imageExtensions: Set<String> = ["png", "jpg", "jpeg", "gif", "webp", "bmp", "heic"]
    static let videoExtensions: Set<String> = ["mp4", "mov", "m4v", "mp3", "m4a", "wav"]

    /// Что iPhone умеет показать сам; остальное отдаётся через «Поделиться».
    static func of(_ path: String) -> MediaKind {
        let ext = (path as NSString).pathExtension.lowercased()
        if imageExtensions.contains(ext) { return .image }
        if videoExtensions.contains(ext) { return .video }
        return .file
    }
}

struct VideoItem: Identifiable {
    let id = UUID()
    let url: URL
    let title: String
}

struct ShareItem: Identifiable {
    let id = UUID()
    let url: URL
}

/// Своё сообщение в режиме правки.
struct EditingMessage: Equatable {
    let chatKey: String
    let index: Int
    let uuid: String?
    var text: String
    var rollback: Bool
}

struct MediaRef: Equatable {
    let path: String
    let caption: String
}

enum MediaSegment: Equatable {
    case markdown(String)
    case files([MediaRef])
}

/// Разбор ответа агента на текст и файлы, как `split_media` на ПК. Телефон не может проверить,
/// есть ли файл на диске, поэтому принимает только абсолютные пути с расширением.
enum MediaSplit {
    static func split(_ text: String) -> [MediaSegment] {
        if !text.contains("/") { return [.markdown(text)] }

        var out: [MediaSegment] = []
        var md = ""
        var fence = false

        func isBlank(_ s: String) -> Bool {
            s.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty
        }

        func pushFile(_ ref: MediaRef) {
            if !isBlank(md) {
                out.append(.markdown(md))
            }
            md = ""
            if case let .files(refs) = out.last {
                out[out.count - 1] = .files(refs + [ref])
            } else {
                out.append(.files([ref]))
            }
        }

        for line in text.components(separatedBy: "\n") {
            let lead = line.trimmingCharacters(in: .whitespaces)
            if lead.hasPrefix("```") || lead.hasPrefix("~~~") {
                fence.toggle()
                md += line + "\n"
                continue
            }
            if fence {
                md += line + "\n"
                continue
            }
            let (rest, images) = extractImages(line)
            if !images.isEmpty {
                if !isBlank(rest) { md += rest + "\n" }
                images.forEach(pushFile)
                continue
            }
            if let ref = standalone(line) {
                pushFile(ref)
                continue
            }
            // Пустая строка между двумя блоками файлов не разрывает их.
            if isBlank(line), isBlank(md), case .files = out.last {
                continue
            }
            md += line + "\n"
        }
        if !isBlank(md) { out.append(.markdown(md)) }
        return out.isEmpty ? [.markdown("")] : out
    }

    static func resolve(_ target: String) -> String? {
        var t = target.trimmingCharacters(in: .whitespaces)
        t = t.trimmingCharacters(in: CharacterSet(charactersIn: "<>"))
        if let quote = t.range(of: " \"") ?? t.range(of: " '") {
            t = String(t[..<quote.lowerBound]).trimmingCharacters(in: .whitespaces)
        }
        if t.hasPrefix("file://") { t.removeFirst("file://".count) }
        t = t.removingPercentEncoding ?? t
        guard t.hasPrefix("/") || t.hasPrefix("~/"), !t.hasPrefix("//") else { return nil }
        let ext = (t as NSString).pathExtension
        guard !ext.isEmpty, ext.count <= 8, !ext.contains(" ") else { return nil }
        return t
    }

    private static let imagePattern = try! NSRegularExpression(pattern: "!\\[([^\\]]*)\\]\\(([^)]*)\\)")

    private static func extractImages(_ line: String) -> (rest: String, images: [MediaRef]) {
        guard line.contains("![") else { return (line, []) }
        let ns = line as NSString
        var rest = ""
        var last = 0
        var images: [MediaRef] = []
        for match in imagePattern.matches(in: line, range: NSRange(location: 0, length: ns.length)) {
            guard let path = resolve(ns.substring(with: match.range(at: 2))) else { continue }
            rest += ns.substring(with: NSRange(location: last, length: match.range.location - last))
            last = match.range.location + match.range.length
            images.append(MediaRef(path: path, caption: ns.substring(with: match.range(at: 1))))
        }
        rest += ns.substring(from: last)
        return (rest, images)
    }

    /// Вся строка — ссылка `[имя](путь)` или голый путь (в обратных кавычках, в списке).
    private static func standalone(_ line: String) -> MediaRef? {
        var t = line.trimmingCharacters(in: .whitespaces)
        if t.hasPrefix("- ") || t.hasPrefix("* ") {
            t = String(t.dropFirst(2)).trimmingCharacters(in: .whitespaces)
        }
        if t.hasPrefix("["), t.hasSuffix(")") {
            guard let mid = t.range(of: "](") else { return nil }
            guard let path = resolve(String(t[mid.upperBound..<t.index(before: t.endIndex)])) else { return nil }
            let name = String(t[t.index(after: t.startIndex)..<mid.lowerBound])
            return MediaRef(path: path, caption: name)
        }
        var bare = t.trimmingCharacters(in: CharacterSet(charactersIn: "`\"'"))
        while let last = bare.last, ".,;".contains(last) {
            bare.removeLast()
        }
        guard bare.hasPrefix("/") || bare.hasPrefix("~/") || bare.hasPrefix("file://") else { return nil }
        // Строка из нескольких слов через пробел — это команда или фраза, а не путь.
        guard !bare.contains(" -"), let path = resolve(bare) else { return nil }
        return MediaRef(path: path, caption: "")
    }
}

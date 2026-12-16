import XCTest
@testable import MyAgents

/// Ответы настоящего сервера ПК лежат в Fixtures (снимаются с `ui_fixture_server`):
/// так проверяется, что телефон понимает ровно то, что шлёт компьютер.
final class ServerContractTests: XCTestCase {
    private func load<T: Decodable>(_ type: T.Type, _ name: String) throws -> T {
        let url = try XCTUnwrap(Bundle(for: Self.self).url(forResource: name, withExtension: "json"), "нет фикстуры \(name)")
        return try JSONDecoder().decode(type, from: Data(contentsOf: url))
    }

    func testSnapshot() throws {
        let snapshot = try load(RemoteSnapshot.self, "state")
        XCTAssertEqual(snapshot.serverName, "Тестовый ПК")
        XCTAssertEqual(snapshot.tree.first?.name, "Работа")
        XCTAssertEqual(snapshot.tree.first?.children.map(\.name), ["my-agents", "site"])
        XCTAssertEqual(snapshot.pinned.map(\.title), ["Разбор проекта"])
        XCTAssertEqual(snapshot.models(.claude).count, 3)
        XCTAssertEqual(snapshot.catalogMain["claude"], ["opus", "sonnet"])
        XCTAssertEqual(snapshot.modeOptions(.codex).count, 4)
        XCTAssertEqual(snapshot.modeOptions(.claude), [.ask, .edits, .auto, .plan, .bypass])
        XCTAssertEqual(snapshot.newChatPick?.mode, .ask)
        XCTAssertEqual(snapshot.limits.count, 3)
        XCTAssertTrue(snapshot.promptSuggestions)
    }

    func testDemoChatMessages() throws {
        let chat = try load(RemoteChatDetail.self, "chat_demo")
        XCTAssertEqual(chat.messages.count, 6)

        guard case let .user(question) = chat.messages[0] else { return XCTFail("первым идёт вопрос") }
        XCTAssertEqual(question.files.count, 1)
        XCTAssertNotNil(DateFormatting.parse(question.at))

        guard case let .assistant(reply) = chat.messages[1] else { return XCTFail("вторым идёт ответ") }
        XCTAssertTrue(reply.done)
        XCTAssertFalse(reply.parts.contains(.unknown))
        XCTAssertTrue(reply.parts.contains(.asked(question: "Показывать тесты?", answer: "Да")))

        guard case .switch = chat.messages[2] else { return XCTFail("нет разделителя смены модели") }
        guard case .notice = chat.messages[3] else { return XCTFail("нет уведомления") }
        XCTAssertEqual(chat.context?.count, 2)
    }

    func testApprovalAndQueue() throws {
        let chat = try load(RemoteChatDetail.self, "chat_approve")
        XCTAssertTrue(chat.running)
        XCTAssertEqual(chat.approvals.first?.detail, "npm run deploy")
        XCTAssertEqual(chat.approvals.first?.description, "Выложить сайт на сервер")
        XCTAssertEqual(chat.approvals.first?.options.map(\.kind), [.allow, .allowAlways, .deny])
        XCTAssertEqual(chat.queue.map(\.text), ["Потом проверь главную"])
    }

    func testAskAndReplyOptions() throws {
        let ask = try load(RemoteChatDetail.self, "chat_ask")
        XCTAssertEqual(ask.asks.first?.questions.first?.options.map(\.label), ["Синий", "Зелёный"])
        XCTAssertEqual(ask.asks.first?.questions.first?.other, true)

        let options = try load(RemoteChatDetail.self, "chat_options")
        XCTAssertEqual(options.replyOptions?.keepLines, 1)
        XCTAssertEqual(options.replyOptions?.options.count, 2)
    }

    func testAboutAndCommands() throws {
        XCTAssertEqual(try load(AboutInfo.self, "about").clis.count, 3)
        XCTAssertEqual(try load(CommandsResponse.self, "commands").commands.first?.name, "review")
    }

    func testProviderPoolMatchesDesktopRules() throws {
        let snapshot = try load(RemoteSnapshot.self, "state")
        let block = try XCTUnwrap(snapshot.limits.first { $0.provider == .claude })
        let pool = ProviderPool(block)
        XCTAssertEqual(pool.logged, 2)
        XCTAssertEqual(pool.free, 1)
        // Среднее по аккаунтам: (100 + 30) / 2.
        XCTAssertEqual(pool.limits.first?.usedPct ?? 0, 65, accuracy: 0.01)
    }
}

final class TextRulesTests: XCTestCase {
    func testMarkdownBlocks() {
        let blocks = MarkdownParser.parse("""
        ## Итог

        | Файл | Строк |
        |---|---:|
        | main.rs | 120 |

        > Цитата

        1. Первый
           - вложенный
        2. Второй

        ```bash
        cargo test
        ```
        """)
        XCTAssertEqual(blocks.first, .heading(level: 2, text: "Итог"))
        XCTAssertTrue(blocks.contains(.table(header: ["Файл", "Строк"], alignments: [.leading, .trailing], rows: [["main.rs", "120"]])))
        XCTAssertTrue(blocks.contains(.quote([.paragraph("Цитата")])))
        XCTAssertTrue(blocks.contains(.code(language: "bash", code: "cargo test")))
        let lists = blocks.compactMap { block -> [MarkdownListItem]? in
            if case let .list(items) = block { return items }
            return nil
        }
        XCTAssertEqual(lists.first?.map(\.marker), ["1.", "2."])
        XCTAssertEqual(lists.first?.first?.blocks.count, 2, "у первого пункта абзац и вложенный список")
    }

    func testFilesAreSplitFromText() {
        let segments = MediaSplit.split("Готово\n![График](/tmp/chart.png)")
        XCTAssertEqual(segments.last, .files([MediaRef(path: "/tmp/chart.png", caption: "График")]))
        XCTAssertEqual(MediaSplit.split("Просто текст"), [.markdown("Просто текст")])
    }

    func testListContinuation() {
        XCTAssertEqual(ComposerText.continueList(old: "- раз", new: "- раз\n"), "- раз\n- ")
        XCTAssertEqual(ComposerText.continueList(old: "1. раз", new: "1. раз\n"), "1. раз\n2. ")
        XCTAssertEqual(ComposerText.continueList(old: "- [x] раз", new: "- [x] раз\n"), "- [x] раз\n- [ ] ")
        XCTAssertEqual(ComposerText.continueList(old: "- раз\n- ", new: "- раз\n- \n"), "- раз\n")
        XCTAssertNil(ComposerText.continueList(old: "просто", new: "просто\n"))
    }

    func testSlashCommands() {
        XCTAssertEqual(ComposerText.slashQuery("/rev")?.query, "rev")
        XCTAssertEqual(ComposerText.slashQuery("сделай /")?.query, "")
        XCTAssertNil(ComposerText.slashQuery("/home/user"))
        XCTAssertNil(ComposerText.slashQuery("а/б"))
        XCTAssertEqual(ComposerText.insertCommand("review", into: "сделай /rev"), "сделай /review ")
    }
}

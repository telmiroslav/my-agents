import CryptoKit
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

/// Шифр телефона должен давать ровно те же байты, что шифр ПК: числа совпадают с
/// `e2e::tests::cross_platform_vector` в `src/remote/e2e.rs`.
final class E2ETests: XCTestCase {
    private func key(_ byte: UInt8) throws -> Curve25519.KeyAgreement.PrivateKey {
        try Curve25519.KeyAgreement.PrivateKey(rawRepresentation: Data(repeating: byte, count: 32))
    }

    private func hex(_ text: String) throws -> Data {
        try XCTUnwrap(E2E.fromHex(text))
    }

    func testE2EVector() throws {
        let server = try key(0x11)
        let phone = try key(0x22)
        XCTAssertEqual(E2E.hex(server.publicKey.rawRepresentation), "7b4e909bbe7ffe44c465a220037d608ee35897d31ef972f07f74892cb0f73f13")
        XCTAssertEqual(E2E.hex(phone.publicKey.rawRepresentation), "0faa684ed28867b97f4a6a2dee5df8ce974e76b7018e3f22a1c4cf2678570f20")

        let hs = E2E.hello(phone: phone, serverKey: server.publicKey.rawRepresentation, ephemeral: try key(0x33))
        XCTAssertEqual(
            E2E.hex(hs.hello),
            "4d4145317b0d47d93427f8311160781c7c733fd89f88970aef490d8aa0ee19a4cb8a1b140faa684ed28867b97f4a6a2dee5df8ce974e76b7018e3f22a1c4cf2678570f20"
        )
        // Ответ ПК с одноразовым ключом 0x44… и info `{"v":1}`.
        let reply = try hex("4d414531ff2ee45601ec1b67310c7790404585ae697331eee1c1f8cf2419731c1fff3e6b1c3c68546f5164a5e2db88f8f2366c295829778ecb0887")
        let done = try E2E.finish(hs, phone: phone, reply: reply)
        XCTAssertEqual(String(decoding: done.info, as: UTF8.self), #"{"v":1}"#)
        var send = done.send
        var recv = done.recv

        let wire = try send.seal(E2E.record(.event, stream: 0, payload: Data(#"{"type":"ping"}"#.utf8)))
        XCTAssertEqual(E2E.hex(wire), "ad8600dc24832e00f0d6ba87485a9ac8981774806ad906d47de57e6494a7bfeee3c748b3")
        let back = try recv.open(try hex("a2d4fc710506420229e0f8cc8086de81a26b1328"))
        XCTAssertEqual(String(decoding: back, as: UTF8.self), "pong")
    }

    func testWrongServerIsRejected() throws {
        let phone = try key(0x22)
        let impostor = try key(0x55)
        let hs = E2E.hello(phone: phone, serverKey: impostor.publicKey.rawRepresentation, ephemeral: try key(0x33))
        let reply = try hex("4d414531ff2ee45601ec1b67310c7790404585ae697331eee1c1f8cf2419731c1fff3e6b1c3c68546f5164a5e2db88f8f2366c295829778ecb0887")
        XCTAssertThrowsError(try E2E.finish(hs, phone: phone, reply: reply))
    }

    func testReplayAndTamperingAreRejected() throws {
        let key = SymmetricKey(size: .bits256)
        var sender = E2E.Cipher(key: key)
        var receiver = E2E.Cipher(key: key)
        let first = try sender.seal(Data("one".utf8))
        let second = try sender.seal(Data("two".utf8))
        var bad = first
        bad[bad.startIndex] ^= 1
        XCTAssertThrowsError(try receiver.open(bad))
        XCTAssertThrowsError(try receiver.open(second), "не по порядку")
        XCTAssertEqual(try receiver.open(first), Data("one".utf8))
        XCTAssertThrowsError(try receiver.open(first), "повтор")
        XCTAssertEqual(try receiver.open(second), Data("two".utf8))
    }

    func testRecords() {
        let rec = E2E.record(.data, stream: 7, payload: Data("GET".utf8))
        let parsed = E2E.parseRecord(rec)
        XCTAssertEqual(parsed?.kind, E2E.RecordKind.data.rawValue)
        XCTAssertEqual(parsed?.stream, 7)
        XCTAssertEqual(parsed?.payload, Data("GET".utf8))
        XCTAssertNil(E2E.parseRecord(Data([1, 0, 0])))
    }

    func testPairingLink() throws {
        let link = try XCTUnwrap(PairingLink.parse(
            "myagents://pair?v=2&k=e06Qm75__kTEZaIgA31gjuNYl9Me-XLwf3SJLLD3PxM&c=ABCDEFGHJKLM&t=quiet-river-1&l=192.168.1.42:8787,10.0.0.5:8787"
        ))
        XCTAssertEqual(E2E.hex(link.serverKey), "7b4e909bbe7ffe44c465a220037d608ee35897d31ef972f07f74892cb0f73f13")
        XCTAssertEqual(link.code, "ABCDEFGHJKLM")
        XCTAssertEqual(link.tunnelURL, "https://quiet-river-1.trycloudflare.com")
        XCTAssertEqual(link.lanHosts, ["192.168.1.42:8787", "10.0.0.5:8787"])

        // Старый формат с адресом и без ключа больше не принимается.
        XCTAssertNil(PairingLink.parse("myagents://pair?url=http://192.168.1.42:8787&code=ABCDEFGHJKLM"))
        // Чужой домен в поддомене туннеля и мусор в адресах отбрасываются.
        let odd = try XCTUnwrap(PairingLink.parse(
            "myagents://pair?v=2&k=e06Qm75__kTEZaIgA31gjuNYl9Me-XLwf3SJLLD3PxM&c=X&t=evil.example.com/x&l=example.com:80,1.2.3.4:99999"
        ))
        XCTAssertNil(odd.tunnelURL)
        XCTAssertEqual(odd.lanHosts, [])
        XCTAssertEqual(SecureLink.webSocketURL(fromHTTPS: "https://quiet-river-1.trycloudflare.com")?.absoluteString, "wss://quiet-river-1.trycloudflare.com/e2e")
    }
}

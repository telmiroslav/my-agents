import XCTest

/// Сквозные сценарии на тестовом сервере (`ui_fixture_server`): настоящий протокол,
/// выдуманные чаты. Сервер виден симулятору по обратному туннелю на 127.0.0.1:18787.
final class MyAgentsUITests: XCTestCase {
    private let server = "127.0.0.1:18787"
    /// Ссылка из QR тестового сервера: выдуманный ключ ПК (секрет 0x11…) и код `UITEST234567`.
    private var pairingLink: String {
        "myagents://pair?v=2&k=e06Qm75__kTEZaIgA31gjuNYl9Me-XLwf3SJLLD3PxM&c=UITEST234567&l=\(server)"
    }
    private var app: XCUIApplication!

    override func setUp() {
        continueAfterFailure = false
        app = XCUIApplication()
    }

    // MARK: - Scenarios

    func test01PairingByCode() {
        launch(paired: false)
        expect(label("Привязка к ПК"))
        let link = expect(element("pairLink"))
        link.tap()
        link.typeText(pairingLink)
        snap("01-pairing")
        element("pairButton").tap()
        expect(label("Чем могу помочь?"), timeout: 20)
        snap("02-new-chat")
    }

    func test02SidebarAndTranscript() {
        launch()
        openSidebar()
        expect(label("ЗАКРЕПЛЁННЫЕ"))
        snap("03-sidebar")
        element("chat-demo").tap()
        expect(label("Все тесты проходят"))
        snap("04-chat-end")
        scrollUp(until: label("Итог разбора"))
        snap("05-markdown")
        scrollUp(until: element("workLog"))
        element("workLog").tap()
        expect(label("ls -la"))
        snap("06-work-log")
    }

    func test03EarlierMessages() {
        launch()
        openSidebar()
        element("folder-g-work").tap()
        element("folder-f-agents").tap()
        element("chat-long").tap()
        expect(label("Ответ номер 29"))
        let earlier = label("Показать более ранние")
        scrollUp(until: earlier, attempts: 40)
        earlier.tap()
        scrollUp(until: label("Вопрос номер 0"), attempts: 40)
        snap("07-pagination")
    }

    func test04SendAndStop() {
        launch()
        expect(label("Чем могу помочь?"))
        send("Привет из теста")
        expect(label("Принял: Привет из теста"), timeout: 20)
        snap("08-reply")

        send("Теперь думай долго")
        let stop = app.buttons["Остановить"]
        expect(stop, timeout: 20)
        snap("09-running")

        // Пока агент занят, новое сообщение встаёт в очередь; оттуда его можно убрать.
        send("Отложенное сообщение")
        expect(label("В очереди"))
        snap("09-queued")
        app.buttons["Убрать из очереди"].tap()
        XCTAssertTrue(label("Отложенное сообщение").waitForNonExistence(timeout: 10))

        stop.tap()
        expect(app.buttons["Отправить"])
    }

    func test05ApprovalAndQueue() {
        launch()
        openSidebar()
        element("folder-g-work").tap()
        element("folder-f-site").tap()
        element("chat-approve").tap()
        expect(label("npm run deploy"))
        expect(label("Выложить сайт на сервер"))
        expect(label("Потом проверь главную"))
        snap("10-approval")
        app.buttons["Разрешить"].tap()
        expect(label("Действие разрешено"), timeout: 20)
        snap("11-approved")
    }

    func test06QuestionChipsAndOptions() {
        launch()
        openNoFolderChat("chat-ask")
        expect(label("Какой цвет кнопки?"))
        snap("12-question")
        // Один вопрос без мультивыбора уходит сразу по нажатию варианта, как на ПК.
        button(containing: "Синий").tap()
        expect(label("Ответ принят: Синий"), timeout: 20)

        openNoFolderChat("chat-chips", expandFolder: false)
        button(containing: "Да, запускай").tap()
        expect(label("Принял: Да, запускай"), timeout: 20)
        snap("13-quick-reply")

        openNoFolderChat("chat-options", expandFolder: false)
        button(containing: "Завтра утром").tap()
        expect(label("Принял: Завтра утром"), timeout: 20)
        snap("14-options")
    }

    func test07ModelAndFolder() {
        launch()
        expect(element("modelChip")).tap()
        expect(label("Агент и режим"))
        snap("15-model-picker")
        button(containing: "Sonnet").tap()
        element("sheetClose").tap()
        expect(app.buttons.matching(NSPredicate(format: "identifier == 'modelChip' AND label CONTAINS 'Sonnet'")).firstMatch)

        element("folderPill").tap()
        expect(label("Рабочая папка"))
        snap("16-folder-picker")
        button(containing: "my-agents").tap()
        expect(label("Что делаем в «my-agents»?"))
        expect(label("Недавние чаты"))
        snap("17-new-chat-in-folder")
    }

    func test08LimitsSettingsAndLanguage() {
        launch()
        openSidebar()
        app.buttons["Лимиты"].tap()
        expect(label("доступно 1 из 2"))
        snap("18-limits")
        element("sheetClose").tap()

        openSidebar()
        app.buttons["Настройки"].tap()
        expect(label("УВЕДОМЛЕНИЯ"))
        snap("19-settings")
        let english = app.buttons["English"]
        scrollDown(until: english)
        english.tap()
        expect(label("Settings"))
        snap("20-english")
        let russian = app.buttons["Русский"]
        // Смена языка не должна сбрасывать прокрутку настроек вверх.
        XCTAssertTrue(russian.isHittable, "смена языка прокрутила настройки вверх")
        russian.tap()
        expect(label("Настройки"))
    }

    // MARK: - Helpers

    private func launch(paired: Bool = true) {
        app.launchArguments = ["-uitest", "YES"]
        if paired {
            app.launchArguments += ["-uitestServer", server]
        }
        app.launch()
    }

    private func element(_ identifier: String) -> XCUIElement {
        app.descendants(matching: .any).matching(identifier: identifier).firstMatch
    }

    private func label(_ text: String) -> XCUIElement {
        app.descendants(matching: .any).matching(NSPredicate(format: "label CONTAINS %@", text)).firstMatch
    }

    private func button(containing text: String) -> XCUIElement {
        expect(app.buttons.matching(NSPredicate(format: "label CONTAINS %@", text)).firstMatch)
    }

    @discardableResult
    private func expect(_ element: XCUIElement, timeout: TimeInterval = 10, file: StaticString = #filePath, line: UInt = #line) -> XCUIElement {
        XCTAssertTrue(element.waitForExistence(timeout: timeout), "не появилось: \(element)", file: file, line: line)
        return element
    }

    private func openSidebar() {
        expect(app.buttons["Список чатов"]).tap()
        expect(element("folder-__nofolder__"))
    }

    private func openNoFolderChat(_ identifier: String, expandFolder: Bool = true) {
        openSidebar()
        if expandFolder {
            element("folder-__nofolder__").tap()
        }
        expect(element(identifier)).tap()
    }

    private func send(_ text: String) {
        let field = expect(element("composerField"))
        field.tap()
        field.typeText(text)
        app.buttons["sendButton"].tap()
    }

    private func scrollUp(until element: XCUIElement, attempts: Int = 20, file: StaticString = #filePath, line: UInt = #line) {
        for _ in 0..<attempts where !(element.exists && element.isHittable) {
            app.swipeDown()
        }
        XCTAssertTrue(element.exists, "не нашлось при прокрутке вверх: \(element)", file: file, line: line)
    }

    private func scrollDown(until element: XCUIElement, attempts: Int = 12, file: StaticString = #filePath, line: UInt = #line) {
        for _ in 0..<attempts where !(element.exists && element.isHittable) {
            app.swipeUp()
        }
        XCTAssertTrue(element.exists, "не нашлось при прокрутке вниз: \(element)", file: file, line: line)
    }

    /// Снимок в отчёт и в /tmp на Mac; пауза, чтобы за прогоном можно было следить глазами.
    private func snap(_ name: String) {
        Thread.sleep(forTimeInterval: 0.8)
        let shot = XCUIScreen.main.screenshot()
        let attachment = XCTAttachment(screenshot: shot)
        attachment.name = name
        attachment.lifetime = .keepAlways
        add(attachment)
        let directory = URL(fileURLWithPath: "/tmp/myagents-uitest")
        try? FileManager.default.createDirectory(at: directory, withIntermediateDirectories: true)
        try? shot.pngRepresentation.write(to: directory.appendingPathComponent("\(name).png"))
    }
}

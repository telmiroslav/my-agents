import AVFoundation
import Foundation
import Speech

/// Диктовка голосом в поле ввода: системное распознавание речи (Speech), результат приходит
/// по ходу фразы и сразу подставляется в черновик.
@MainActor
final class SpeechDictation: ObservableObject {
    enum State {
        case idle
        case starting
        case recording
    }

    @Published private(set) var state: State = .idle
    /// Короткое сообщение об ошибке для тоста/подписи; сбрасывается при новой попытке.
    @Published var errorMessage: String?

    private let engine = AVAudioEngine()
    private var request: SFSpeechAudioBufferRecognitionRequest?
    private var task: SFSpeechRecognitionTask?
    private var onText: ((String) -> Void)?

    var isRecording: Bool { state == .recording }
    var isBusy: Bool { state != .idle }

    /// Нажатие на микрофон: начать запись или остановить. `onText` получает полный текст фразы целиком.
    func toggle(onText: @escaping (String) -> Void) {
        switch state {
        case .idle:
            errorMessage = nil
            state = .starting
            self.onText = onText
            Task { await start() }
        case .recording:
            stop()
        case .starting:
            break
        }
    }

    /// Остановить запись; окончательный текст ещё может прийти после этого.
    func stop() {
        guard state != .idle else { return }
        if engine.isRunning {
            engine.stop()
            engine.inputNode.removeTap(onBus: 0)
        }
        request?.endAudio()
        state = .idle
        // Через пару секунд отпускаем всё, даже если финальный результат не пришёл.
        let finishing = task
        Task { [weak self] in
            try? await Task.sleep(nanoseconds: 3_000_000_000)
            guard let self, self.task === finishing else { return }
            self.teardown()
        }
    }

    private func teardown() {
        task?.cancel()
        task = nil
        request = nil
        onText = nil
        try? AVAudioSession.sharedInstance().setActive(false, options: .notifyOthersOnDeactivation)
    }

    private func start() async {
        guard await Self.authorize() else {
            fail(L("Нет доступа к микрофону или распознаванию речи. Разрешите в Настройках iPhone.", "No access to the microphone or speech recognition. Allow it in iPhone Settings."))
            return
        }
        guard let recognizer = Self.makeRecognizer(), recognizer.isAvailable else {
            fail(L("Распознавание речи сейчас недоступно", "Speech recognition is unavailable right now"))
            return
        }
        do {
            let session = AVAudioSession.sharedInstance()
            try session.setCategory(.record, mode: .measurement, options: .duckOthers)
            try session.setActive(true, options: .notifyOthersOnDeactivation)

            let request = SFSpeechAudioBufferRecognitionRequest()
            request.shouldReportPartialResults = true
            request.addsPunctuation = true
            self.request = request

            let input = engine.inputNode
            let format = input.outputFormat(forBus: 0)
            input.removeTap(onBus: 0)
            input.installTap(onBus: 0, bufferSize: 1024, format: format) { buffer, _ in
                request.append(buffer)
            }
            engine.prepare()
            try engine.start()

            task = recognizer.recognitionTask(with: request) { [weak self] result, error in
                let text = result?.bestTranscription.formattedString
                let isFinal = result?.isFinal ?? false
                let failed = error != nil
                Task { @MainActor [weak self] in
                    guard let self else { return }
                    if let text, !text.isEmpty {
                        self.onText?(text)
                    }
                    if isFinal || failed {
                        if self.state == .recording {
                            self.stop()
                        }
                        self.teardown()
                    }
                }
            }
            state = .recording
        } catch {
            fail(L("Не удалось включить микрофон", "Could not turn on the microphone"))
        }
    }

    private func fail(_ message: String) {
        errorMessage = message
        state = .idle
        teardown()
    }

    /// Язык берём из предпочтительных языков телефона, по умолчанию русский.
    private static func makeRecognizer() -> SFSpeechRecognizer? {
        for id in Locale.preferredLanguages {
            if let r = SFSpeechRecognizer(locale: Locale(identifier: id)) {
                return r
            }
        }
        return SFSpeechRecognizer(locale: Locale(identifier: "ru-RU"))
    }

    private static func authorize() async -> Bool {
        let speech: Bool = await withCheckedContinuation { cont in
            SFSpeechRecognizer.requestAuthorization { status in
                cont.resume(returning: status == .authorized)
            }
        }
        guard speech else { return false }
        return await withCheckedContinuation { cont in
            AVAudioApplication.requestRecordPermission { granted in
                cont.resume(returning: granted)
            }
        }
    }
}

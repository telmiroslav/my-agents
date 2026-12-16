import PhotosUI
import SwiftUI
import UIKit
import UniformTypeIdentifiers

/// Видео из галереи приходит файлом: в память его целиком не читаем.
private struct PickedVideo: Transferable {
    let url: URL

    static var transferRepresentation: some TransferRepresentation {
        FileRepresentation(contentType: .movie) { video in
            SentTransferredFile(video.url)
        } importing: { received in
            PickedVideo(url: try temporaryCopy(of: received.file))
        }
    }
}

/// Запасной способ забрать фото файлом (для Live Photo, RAW, iCloud-активов).
private struct PickedImageFile: Transferable {
    let url: URL

    static var transferRepresentation: some TransferRepresentation {
        FileRepresentation(importedContentType: .image) { received in
            PickedImageFile(url: try temporaryCopy(of: received.file))
        }
    }
}

/// Копия во временной папке под родным именем: исходник живёт только пока открыт пикер.
private func temporaryCopy(of url: URL) throws -> URL {
    let dir = FileManager.default.temporaryDirectory.appendingPathComponent(UUID().uuidString, isDirectory: true)
    try FileManager.default.createDirectory(at: dir, withIntermediateDirectories: true)
    let copy = dir.appendingPathComponent(url.lastPathComponent)
    try FileManager.default.copyItem(at: url, to: copy)
    return copy
}

/// Снимок в формате, который читают все агенты: HEIC и прочее переводим в JPEG.
private func readableImage(_ data: Data) -> (data: Data, ext: String) {
    let head = [UInt8](data.prefix(12))
    if head.starts(with: [0xFF, 0xD8, 0xFF]) { return (data, "jpg") }
    if head.starts(with: [0x89, 0x50, 0x4E, 0x47]) { return (data, "png") }
    if head.starts(with: Array("GIF8".utf8)) { return (data, "gif") }
    if head.count == 12, head.starts(with: Array("RIFF".utf8)), Array(head[8...]) == Array("WEBP".utf8) {
        return (data, "webp")
    }
    if let jpeg = UIImage(data: data)?.jpegData(compressionQuality: 0.9) {
        return (jpeg, "jpg")
    }
    return (data, "heic")
}

private struct DraftState: Equatable {
    let key: String
    let text: String
}

struct ComposerView: View {
    @EnvironmentObject private var store: AppStore

    let isRunning: Bool
    let canSteer: Bool

    @State private var selectedPhotoItems: [PhotosPickerItem] = []
    @State private var text: String = ""
    @State private var saveDraftTask: Task<Void, Never>?
    @StateObject private var dictation = SpeechDictation()
    @FocusState private var isFocused: Bool

    private var draftKey: String { store.currentDraftKey }

    private var currentAttachments: [PendingAttachment] {
        store.attachments[draftKey] ?? []
    }

    private var hasSendableContent: Bool {
        !text.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty || !currentAttachments.isEmpty
    }

    private var activePick: Pick {
        store.currentPick
    }

    private var slashQuery: String? {
        ComposerText.slashQuery(text)?.query
    }

    private var suggestions: [SlashCommand] {
        guard isFocused, let query = slashQuery, let list = store.commands[activePick.provider] else { return [] }
        return ComposerText.matches(list, query: query)
    }

    private var placeholder: String {
        if !isRunning { return L("Напиши сообщение…", "Write a message…") }
        if canSteer { return L("Дописать агенту на лету…", "Steer the agent…") }
        return L("Написать следующее сообщение…", "Write next message…")
    }

    var body: some View {
        VStack(spacing: 8) {
            if !suggestions.isEmpty {
                commandList
            }

            VStack(spacing: 6) {
                if !currentAttachments.isEmpty || store.isUploadingAttachment {
                    attachmentsBar
                }

                TextField(placeholder, text: $text, axis: .vertical)
                    .lineLimit(1...6)
                    .font(.system(size: 16))
                    .foregroundStyle(Theme.text)
                    .focused($isFocused)
                    .padding(.horizontal, 12)
                    .padding(.top, 9)
                    .padding(.bottom, 4)
                    .accessibilityIdentifier("composerField")

                HStack(spacing: 6) {
                    attachButton
                    modelChip
                    Spacer(minLength: 4)
                    micButton
                    sendOrStopButton
                }
            }
            .padding(.top, 6)
            .padding(.horizontal, 8)
            .padding(.bottom, 8)
            .background {
                RoundedRectangle(cornerRadius: 26, style: .continuous)
                    .fill(Theme.surface)
                    .shadow(color: Color.black.opacity(0.22), radius: 10, y: 4)
            }
            .overlay(
                RoundedRectangle(cornerRadius: 26, style: .continuous)
                    .stroke(isFocused ? Theme.text3 : Theme.line2, lineWidth: 0.5)
            )
            .animation(.easeOut(duration: 0.16), value: currentAttachments.count)
            .animation(.easeOut(duration: 0.16), value: store.isUploadingAttachment)
            .animation(.easeOut(duration: 0.16), value: isFocused)
        }
        .padding(.horizontal, 12)
        .padding(.top, 6)
        .padding(.bottom, 10)
        .background(
            LinearGradient(
                colors: [Theme.bg.opacity(0), Theme.bg.opacity(0.95), Theme.bg],
                startPoint: .top,
                endPoint: .bottom
            )
        )
        .onAppear {
            text = store.drafts[draftKey] ?? ""
        }
        .onChange(of: draftKey) { oldKey, newKey in
            saveDraftTask?.cancel()
            if (store.drafts[oldKey] ?? "") != text {
                store.drafts[oldKey] = text
            }
            text = store.drafts[newKey] ?? ""
        }
        .onChange(of: store.drafts[draftKey] ?? "") { _, external in
            if external != text {
                text = external
            }
        }
        .onChange(of: DraftState(key: draftKey, text: text)) { old, new in
            if old.key == new.key,
               let continued = ComposerText.continueList(old: old.text, new: new.text) {
                text = continued
                scheduleDraftSave(for: new.key, value: continued)
                return
            }
            if old.key == new.key {
                scheduleDraftSave(for: new.key, value: new.text)
            }
        }
        .onChange(of: slashQuery != nil) { _, typing in
            // Список команд спрашиваем у ПК, когда начали набирать «/».
            guard typing else { return }
            let provider = activePick.provider
            Task { await store.loadCommands(provider) }
        }
        .onChange(of: store.composerFocusRequest) { _, _ in
            isFocused = true
        }
        .photosPicker(
            isPresented: $store.showPhotoPicker,
            selection: $selectedPhotoItems,
            matching: .any(of: [.images, .videos]),
            preferredItemEncoding: .compatible
        )
        .onChange(of: selectedPhotoItems) { _, items in
            guard !items.isEmpty else { return }
            selectedPhotoItems = []
            Task { await upload(items) }
        }
        .fileImporter(
            isPresented: $store.showFilePicker,
            allowedContentTypes: [.item],
            allowsMultipleSelection: true
        ) { result in
            if case let .success(urls) = result {
                Task { await importFiles(urls) }
            }
        }
    }

    // MARK: - Slash commands

    private var commandList: some View {
        ScrollView {
            LazyVStack(alignment: .leading, spacing: 0) {
                ForEach(suggestions) { command in
                    Button {
                        UIImpactFeedbackGenerator(style: .light).impactOccurred()
                        text = ComposerText.insertCommand(command.name, into: text)
                        scheduleDraftSave(for: draftKey, value: text)
                    } label: {
                        VStack(alignment: .leading, spacing: 2) {
                            Text("/\(command.name)")
                                .font(.system(size: 14, weight: .medium, design: .monospaced))
                                .foregroundStyle(Theme.text)
                            if !command.description.isEmpty {
                                Text(command.description)
                                    .font(.system(size: 12))
                                    .foregroundStyle(Theme.text3)
                                    .lineLimit(2)
                                    .multilineTextAlignment(.leading)
                            }
                        }
                        .frame(maxWidth: .infinity, alignment: .leading)
                        .padding(.horizontal, 14)
                        .padding(.vertical, 8)
                        .contentShape(Rectangle())
                    }
                    .buttonStyle(.plain)
                }
            }
        }
        .frame(height: min(220, CGFloat(suggestions.count) * 52))
        .background(Theme.surface, in: RoundedRectangle(cornerRadius: 16, style: .continuous))
        .overlay(
            RoundedRectangle(cornerRadius: 16, style: .continuous)
                .stroke(Theme.line2, lineWidth: 0.5)
        )
    }

    // MARK: - Buttons

    private var attachButton: some View {
        Button {
            UIImpactFeedbackGenerator(style: .light).impactOccurred()
            isFocused = false
            withAnimation(.spring(response: 0.34, dampingFraction: 0.88)) {
                store.activeSheet = .attach
            }
        } label: {
            Image(systemName: "plus")
                .font(.system(size: 17, weight: .medium))
                .foregroundStyle(Theme.text2)
                .frame(width: 36, height: 36)
                .background(Theme.surface2, in: Circle())
        }
        .buttonStyle(.plain)
        .accessibilityLabel(L("Прикрепить", "Attach"))
        .accessibilityIdentifier("attachButton")
    }

    /// Пока идёт ответ, модель и режим не меняются — как на ПК.
    private var modelChip: some View {
        let pick = activePick

        return Button {
            UIImpactFeedbackGenerator(style: .light).impactOccurred()
            isFocused = false
            withAnimation(.spring(response: 0.34, dampingFraction: 0.88)) {
                store.activeSheet = .modelPicker
            }
        } label: {
            HStack(spacing: 7) {
                ProviderIconView(provider: pick.provider, size: 20, cornerRadius: 6)

                Text(store.snapshot?.modelName(pick.provider, pick.model) ?? pick.provider.displayName)
                    .font(.system(size: 13.5, weight: .semibold))
                    .foregroundStyle(Theme.text)
                    .lineLimit(1)
                    .layoutPriority(1)

                if pick.ultra || pick.fast {
                    Image(systemName: "bolt.fill")
                        .font(.system(size: 10))
                        .foregroundStyle(Theme.text2)
                }

                Text("· \(pick.mode.label(for: pick.provider))")
                    .font(.system(size: 12.5, weight: .medium))
                    .foregroundStyle(Theme.text3)
                    .lineLimit(1)

                Image(systemName: "chevron.down")
                    .font(.system(size: 10.5, weight: .semibold))
                    .foregroundStyle(Theme.text3)
            }
            .frame(height: 36)
            .padding(.leading, 8)
            .padding(.trailing, 11)
            .background(Theme.surface2, in: Capsule())
        }
        .buttonStyle(.plain)
        .disabled(isRunning)
        .opacity(isRunning ? 0.55 : 1)
        .animation(.easeInOut(duration: 0.18), value: isRunning)
        .accessibilityIdentifier("modelChip")
    }

    /// Микрофон: нажал — идёт запись, текст появляется в поле по ходу фразы; нажал ещё раз — стоп.
    private var micButton: some View {
        Button {
            UIImpactFeedbackGenerator(style: .light).impactOccurred()
            if dictation.isRecording {
                dictation.stop()
                return
            }
            isFocused = false
            let key = draftKey
            let base = text
            let separator = (base.isEmpty || base.last?.isWhitespace == true) ? "" : " "
            dictation.toggle { transcript in
                let updated = base + separator + transcript
                if self.draftKey == key {
                    self.text = updated
                }
                self.store.drafts[key] = updated
            }
        } label: {
            Image(systemName: dictation.isRecording ? "stop.fill" : "mic")
                .font(.system(size: dictation.isRecording ? 14 : 16, weight: .medium))
                .foregroundStyle(dictation.isRecording ? Color.white : Theme.text2)
                .frame(width: 36, height: 36)
                .background(dictation.isRecording ? Color.red.opacity(0.85) : Theme.surface2, in: Circle())
                .symbolEffect(.pulse, isActive: dictation.isRecording)
        }
        .buttonStyle(.plain)
        .disabled(dictation.state == .starting)
        .accessibilityLabel(dictation.isRecording ? L("Остановить диктовку", "Stop dictation") : L("Надиктовать сообщение", "Dictate a message"))
        .alert(
            L("Диктовка", "Dictation"),
            isPresented: Binding(
                get: { dictation.errorMessage != nil },
                set: { if !$0 { dictation.errorMessage = nil } }
            )
        ) {
            Button("OK", role: .cancel) {}
        } message: {
            Text(dictation.errorMessage ?? "")
        }
    }

    private var sendOrStopButton: some View {
        let stopMode = isRunning && !hasSendableContent

        return Button {
            if stopMode {
                UIImpactFeedbackGenerator(style: .medium).impactOccurred()
                Task { await store.stopActiveChat() }
            } else if hasSendableContent {
                UIImpactFeedbackGenerator(style: .light).impactOccurred()
                dictation.stop()
                saveDraftTask?.cancel()
                let key = draftKey
                let payload = text
                // Очищаем поле мгновенно, как в iMessage/Telegram; если запрос упадёт — вернём текст.
                text = ""
                store.drafts[key] = ""
                Task {
                    let ok = await store.sendMessage(text: payload)
                    if !ok && self.draftKey == key && self.text.isEmpty {
                        self.text = payload
                        self.store.drafts[key] = payload
                    }
                }
            }
        } label: {
            Group {
                if store.isSending {
                    SpinningRing(color: Theme.onAccent, size: 16, lineWidth: 2)
                } else if stopMode {
                    RoundedRectangle(cornerRadius: 3, style: .continuous)
                        .fill(Theme.onAccent)
                        .frame(width: 12, height: 12)
                } else {
                    Image(systemName: "arrow.up")
                        .font(.system(size: 16, weight: .bold))
                        .foregroundStyle(hasSendableContent ? Theme.onAccent : Theme.text3)
                }
            }
            .frame(width: 38, height: 38)
            .background(
                (hasSendableContent || stopMode) ? Theme.accent : Theme.surface3,
                in: Circle()
            )
            .animation(.easeOut(duration: 0.16), value: hasSendableContent)
            .animation(.easeOut(duration: 0.16), value: stopMode)
        }
        .buttonStyle(.plain)
        .disabled((!hasSendableContent && !stopMode) || store.isSending || store.isUploadingAttachment)
        .accessibilityLabel(stopMode ? L("Остановить", "Stop") : L("Отправить", "Send"))
        .accessibilityIdentifier("sendButton")
    }

    // MARK: - Attachments

    private var attachmentsBar: some View {
        ScrollView(.horizontal, showsIndicators: false) {
            HStack(spacing: 8) {
                ForEach(currentAttachments) { item in
                    ZStack(alignment: .topTrailing) {
                        attachmentTile(item)

                        Button {
                            store.removeAttachment(item)
                        } label: {
                            Image(systemName: "xmark")
                                .font(.system(size: 10, weight: .bold))
                                .foregroundStyle(Theme.bg)
                                .frame(width: 20, height: 20)
                                .background(Theme.text, in: Circle())
                        }
                        .buttonStyle(.plain)
                        .offset(x: 5, y: -5)
                        .accessibilityLabel(L("Убрать \(item.filename)", "Remove \(item.filename)"))
                    }
                }

                if store.isUploadingAttachment {
                    SpinningRing(color: Theme.text2, size: 18, lineWidth: 2)
                        .frame(width: 58, height: 58)
                        .background(Theme.surface3, in: RoundedRectangle(cornerRadius: 13, style: .continuous))
                }
            }
            .padding(.horizontal, 6)
            .padding(.top, 6)
            .padding(.bottom, 2)
        }
    }

    @ViewBuilder
    private func attachmentTile(_ item: PendingAttachment) -> some View {
        let shape = RoundedRectangle(cornerRadius: 13, style: .continuous)
        if let data = item.thumbnail, let image = UIImage(data: data) {
            Image(uiImage: image)
                .resizable()
                .scaledToFill()
                .frame(width: 58, height: 58)
                .clipShape(shape)
                .overlay(shape.stroke(Theme.line2, lineWidth: 0.5))
        } else {
            VStack(spacing: 3) {
                Image(systemName: "doc")
                Text(item.filename)
                    .font(.system(size: 9))
                    .lineLimit(1)
                    .truncationMode(.middle)
                    .padding(.horizontal, 4)
            }
            .foregroundStyle(Theme.text2)
            .frame(width: 58, height: 58)
            .background(Theme.surface3, in: shape)
            .overlay(shape.stroke(Theme.line2, lineWidth: 0.5))
        }
    }

    private func scheduleDraftSave(for key: String, value: String) {
        saveDraftTask?.cancel()
        saveDraftTask = Task {
            try? await Task.sleep(nanoseconds: 450_000_000)
            guard !Task.isCancelled else { return }
            if (store.drafts[key] ?? "") != value {
                store.drafts[key] = value
            }
        }
    }

    private func upload(_ items: [PhotosPickerItem]) async {
        // Всё выбранное уходит в тот чат, где это выбрали, даже если его потом переключили.
        let key = draftKey
        let stamp = Int(Date().timeIntervalSince1970)
        for (index, item) in items.enumerated() {
            let isVideo = item.supportedContentTypes.contains { $0.conforms(to: .movie) }
                && !item.supportedContentTypes.contains { $0.conforms(to: .image) }
            if isVideo {
                if let video = try? await item.loadTransferable(type: PickedVideo.self) {
                    let name = "video_\(stamp)_\(index + 1).\(video.url.pathExtension)"
                    await store.uploadAttachment(url: video.url, filename: name, removeAfter: true, draft: key)
                } else {
                    store.showToast(L("Не удалось прочитать видео", "Could not read the video"), systemImage: "video.slash", isError: true)
                }
            } else if let data = try? await item.loadTransferable(type: Data.self), !data.isEmpty {
                let image = readableImage(data)
                await store.uploadAttachment(data: image.data, filename: "photo_\(stamp)_\(index + 1).\(image.ext)", draft: key)
            } else if let picked = try? await item.loadTransferable(type: PickedImageFile.self) {
                defer { try? FileManager.default.removeItem(at: picked.url) }
                if let data = try? Data(contentsOf: picked.url), !data.isEmpty {
                    let image = readableImage(data)
                    await store.uploadAttachment(data: image.data, filename: "photo_\(stamp)_\(index + 1).\(image.ext)", draft: key)
                } else {
                    store.showToast(L("Не удалось прочитать фото", "Could not read the photo"), systemImage: "photo", isError: true)
                }
            } else {
                store.showToast(L("Не удалось прочитать фото", "Could not read the photo"), systemImage: "photo", isError: true)
            }
        }
    }

    private func importFiles(_ urls: [URL]) async {
        let key = draftKey
        for url in urls {
            let accessed = url.startAccessingSecurityScopedResource()
            let copy = try? temporaryCopy(of: url)
            if accessed { url.stopAccessingSecurityScopedResource() }
            if let copy {
                await store.uploadAttachment(url: copy, filename: url.lastPathComponent, removeAfter: true, draft: key)
            } else {
                store.showToast(L("Не удалось прочитать «\(url.lastPathComponent)»", "Could not read “\(url.lastPathComponent)”"), systemImage: "doc", isError: true)
            }
        }
    }
}

// MARK: - Attach & Chat Menu Sheets

struct AttachSheetContent: View {
    @EnvironmentObject private var store: AppStore

    var body: some View {
        VStack(spacing: 0) {
            attachRow(title: L("Фото и видео из галереи", "Photos and videos"), icon: "photo", badgeColor: Theme.info) {
                closeAndRun { store.showPhotoPicker = true }
            }
            SheetGroupDivider()
            attachRow(title: L("Снять фото", "Take a photo"), icon: "camera", badgeColor: Theme.ok) {
                closeAndRun {
                    if UIImagePickerController.isSourceTypeAvailable(.camera) {
                        store.showCameraPicker = true
                    } else {
                        store.showToast(L("Камера недоступна на этом устройстве", "Camera is not available on this device"), systemImage: "camera", isError: true)
                    }
                }
            }
            SheetGroupDivider()
            attachRow(title: L("Файл", "File"), icon: "doc", badgeColor: Theme.claude) {
                closeAndRun { store.showFilePicker = true }
            }
        }
        .background(Theme.surface, in: RoundedRectangle(cornerRadius: 18, style: .continuous))
    }

    private func attachRow(title: String, icon: String, badgeColor: Color, action: @escaping () -> Void) -> some View {
        Button(action: action) {
            HStack(spacing: 12) {
                SheetLeadingBadge(systemImage: icon, background: badgeColor, foreground: .white)
                Text(title)
                    .font(.system(size: 15, weight: .medium))
                    .foregroundStyle(Theme.text)
                Spacer()
            }
            .padding(.horizontal, 14)
            .padding(.vertical, 12)
            .frame(minHeight: 52)
            .contentShape(Rectangle())
        }
        .buttonStyle(.plain)
    }

    private func closeAndRun(_ block: @escaping () -> Void) {
        withAnimation(.spring(response: 0.3, dampingFraction: 0.88)) {
            store.activeSheet = nil
        }
        DispatchQueue.main.asyncAfter(deadline: .now() + 0.25) {
            block()
        }
    }
}

struct ChatMenuSheetContent: View {
    @EnvironmentObject private var store: AppStore
    let chat: RemoteChatMeta

    var body: some View {
        let isPinned = store.isChatPinned(chat)
        VStack(spacing: 0) {
            menuRow(
                title: isPinned ? L("Открепить", "Unpin") : L("Закрепить", "Pin"),
                icon: isPinned ? "pin.slash" : "pin"
            ) {
                dismissSheet()
                Task { await store.togglePin(chat) }
            }
            SheetGroupDivider()
            menuRow(title: L("Переименовать", "Rename"), icon: "pencil") {
                dismissSheet()
                DispatchQueue.main.asyncAfter(deadline: .now() + 0.15) {
                    store.activeDialog = CustomDialogRequest(
                        title: L("Переименовать", "Rename"),
                        inputInitial: chat.title,
                        inputPlaceholder: L("Название чата", "Chat name"),
                        confirmTitle: L("Готово", "Done")
                    ) { newTitle in
                        if let newTitle, !newTitle.isEmpty {
                            Task { await store.renameChat(id: chat.id, folder: chat.folder, title: newTitle) }
                        }
                    }
                }
            }
            SheetGroupDivider()
            menuRow(title: L("Скопировать диалог", "Copy conversation"), icon: "doc.on.doc") {
                dismissSheet()
                Task { await store.copyChatTranscript(id: chat.id, folder: chat.folder) }
            }
            SheetGroupDivider()
            menuRow(title: L("Обновить чат", "Reload chat"), icon: "arrow.clockwise") {
                dismissSheet()
                Task { await store.selectChat(id: chat.id, folder: chat.folder) }
            }
            SheetGroupDivider()
            Button {
                dismissSheet()
                DispatchQueue.main.asyncAfter(deadline: .now() + 0.15) {
                    store.activeDialog = CustomDialogRequest(
                        title: L("Удалить чат?", "Delete chat?"),
                        message: L("«\(chat.title)» будет удалён без возможности восстановления.", "“\(chat.title)” will be deleted permanently."),
                        confirmTitle: L("Удалить", "Delete"),
                        isDanger: true
                    ) { _ in
                        Task { await store.deleteChat(id: chat.id, folder: chat.folder) }
                    }
                }
            } label: {
                HStack(spacing: 12) {
                    SheetLeadingBadge(systemImage: "trash", background: Theme.bad, foreground: .white)
                    Text(L("Удалить чат", "Delete chat"))
                        .font(.system(size: 15, weight: .medium))
                        .foregroundStyle(Theme.bad)
                    Spacer()
                }
                .padding(.horizontal, 14)
                .padding(.vertical, 12)
                .frame(minHeight: 52)
                .contentShape(Rectangle())
            }
            .buttonStyle(.plain)
        }
        .background(Theme.surface, in: RoundedRectangle(cornerRadius: 18, style: .continuous))
    }

    private func menuRow(title: String, icon: String, action: @escaping () -> Void) -> some View {
        Button(action: action) {
            HStack(spacing: 12) {
                SheetLeadingBadge(systemImage: icon)
                Text(title)
                    .font(.system(size: 15, weight: .medium))
                    .foregroundStyle(Theme.text)
                Spacer()
            }
            .padding(.horizontal, 14)
            .padding(.vertical, 12)
            .frame(minHeight: 52)
            .contentShape(Rectangle())
        }
        .buttonStyle(.plain)
    }

    private func dismissSheet() {
        withAnimation(.spring(response: 0.3, dampingFraction: 0.88)) {
            store.activeSheet = nil
        }
    }
}

// MARK: - Camera Overlay (Replaces UIImagePickerController sheet)

struct CameraOverlayView: View {
    @EnvironmentObject private var store: AppStore
    let onDismiss: () -> Void

    var body: some View {
        CameraPickerRepresentable(
            onImage: { image in
                if let data = image.jpegData(compressionQuality: 0.82) {
                    let filename = "camera_\(Int(Date().timeIntervalSince1970)).jpg"
                    Task { await store.uploadAttachment(data: data, filename: filename) }
                }
                onDismiss()
            },
            onCancel: onDismiss
        )
        .ignoresSafeArea()
        .transition(.move(edge: .bottom))
    }
}

private struct CameraPickerRepresentable: UIViewControllerRepresentable {
    let onImage: (UIImage) -> Void
    let onCancel: () -> Void

    func makeCoordinator() -> Coordinator {
        Coordinator(onImage: onImage, onCancel: onCancel)
    }

    func makeUIViewController(context: Context) -> UIImagePickerController {
        let picker = UIImagePickerController()
        picker.sourceType = .camera
        picker.delegate = context.coordinator
        return picker
    }

    func updateUIViewController(_ uiViewController: UIImagePickerController, context: Context) {}

    final class Coordinator: NSObject, UINavigationControllerDelegate, UIImagePickerControllerDelegate {
        let onImage: (UIImage) -> Void
        let onCancel: () -> Void

        init(onImage: @escaping (UIImage) -> Void, onCancel: @escaping () -> Void) {
            self.onImage = onImage
            self.onCancel = onCancel
        }

        func imagePickerController(
            _ picker: UIImagePickerController,
            didFinishPickingMediaWithInfo info: [UIImagePickerController.InfoKey: Any]
        ) {
            if let image = info[.originalImage] as? UIImage {
                onImage(image)
            } else {
                onCancel()
            }
        }

        func imagePickerControllerDidCancel(_ picker: UIImagePickerController) {
            onCancel()
        }
    }
}

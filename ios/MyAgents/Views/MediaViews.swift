import AVKit
import ImageIO
import SwiftUI
import UIKit

/// Картинки и файлы сеткой, как под ответом на ПК.
struct MediaGridView: View {
    let files: [MediaRef]
    var alignment: HorizontalAlignment = .leading

    var body: some View {
        if files.count == 1, let only = files.first, MediaKind.of(only.path) == .image {
            MediaTileView(ref: only, side: 232, fill: false)
        } else {
            LazyVGrid(
                columns: [GridItem(.adaptive(minimum: 112, maximum: 118), spacing: 6, alignment: alignment == .trailing ? .trailing : .leading)],
                alignment: alignment,
                spacing: 6
            ) {
                ForEach(Array(files.enumerated()), id: \.offset) { _, ref in
                    MediaTileView(ref: ref, side: 112, fill: true)
                }
            }
        }
    }
}

/// Картинка приезжает позже вёрстки и делает ленту выше: чат об этом должен узнать.
private struct MediaWillResizeKey: EnvironmentKey {
    static let defaultValue: () -> Void = {}
}

extension EnvironmentValues {
    var mediaWillResize: () -> Void {
        get { self[MediaWillResizeKey.self] }
        set { self[MediaWillResizeKey.self] = newValue }
    }
}

struct MediaTileView: View {
    @EnvironmentObject private var store: AppStore
    @Environment(\.mediaWillResize) private var mediaWillResize

    let ref: MediaRef
    var side: CGFloat = 112
    var fill = true

    @State private var thumbnail: UIImage?
    @State private var failed = false

    private var kind: MediaKind { MediaKind.of(ref.path) }
    private var fileName: String { (ref.path as NSString).lastPathComponent }
    private var caption: String { ref.caption.isEmpty ? fileName : ref.caption }

    var body: some View {
        Button {
            Task { await store.openRemoteFile(ref.path) }
        } label: {
            tile
        }
        .buttonStyle(.plain)
        .contextMenu {
            if let thumbnail {
                Button {
                    Task { await copyImage(fallback: thumbnail) }
                } label: {
                    Label(L("Копировать картинку", "Copy image"), systemImage: "doc.on.doc")
                }
            }
            Button {
                Task { await share() }
            } label: {
                Label(L("Поделиться", "Share"), systemImage: "square.and.arrow.up")
            }
            Button {
                store.copyText(ref.path)
            } label: {
                Label(L("Копировать путь", "Copy path"), systemImage: "link")
            }
        }
        .accessibilityLabel(caption)
        .task(id: ref.path) {
            guard kind == .image else { return }
            failed = false
            do {
                let data = try await store.apiClient.fetchFileData(path: ref.path)
                let image = Self.downsample(data, maxPixel: 720)
                // Одиночная картинка выше своей заглушки, плитки в сетке — того же размера.
                if image != nil && !fill { mediaWillResize() }
                thumbnail = image
                failed = image == nil
            } catch {
                failed = true
            }
        }
    }

    @ViewBuilder
    private var tile: some View {
        if let thumbnail, !fill {
            Image(uiImage: thumbnail)
                .resizable()
                .scaledToFit()
                .frame(maxWidth: side, maxHeight: side)
                .clipShape(RoundedRectangle(cornerRadius: 16, style: .continuous))
                .overlay(
                    RoundedRectangle(cornerRadius: 16, style: .continuous)
                        .stroke(Theme.line2, lineWidth: 0.5)
                )
        } else {
            ZStack(alignment: .bottomLeading) {
                if let thumbnail {
                    Image(uiImage: thumbnail)
                        .resizable()
                        .scaledToFill()
                        .frame(width: 112, height: 112)
                        .clipped()
                } else {
                    Group {
                        if kind == .image && !failed {
                            ProgressView().controlSize(.small).tint(Theme.text2)
                        } else {
                            Image(systemName: icon)
                                .font(.system(size: 26))
                                .foregroundStyle(failed ? Theme.warn : Theme.text2)
                        }
                    }
                    .frame(maxWidth: .infinity, maxHeight: .infinity)
                }

                Text(caption)
                    .font(.system(size: 10.5, weight: .medium))
                    .foregroundStyle(.white)
                    .lineLimit(1)
                    .truncationMode(.middle)
                    .padding(.horizontal, 7)
                    .padding(.vertical, 2)
                    .background(Color.black.opacity(0.55), in: RoundedRectangle(cornerRadius: 8, style: .continuous))
                    .padding(6)
            }
            .frame(width: 112, height: 112)
            .background(Theme.surface3)
            .clipShape(RoundedRectangle(cornerRadius: 16, style: .continuous))
            .overlay(
                RoundedRectangle(cornerRadius: 16, style: .continuous)
                    .stroke(Theme.line2, lineWidth: 0.5)
            )
            .contentShape(Rectangle())
        }
    }

    private var icon: String {
        if failed { return "exclamationmark.triangle" }
        switch kind {
        case .image: return "photo"
        case .video: return "play.circle"
        case .file: return "doc.text"
        }
    }

    private func copyImage(fallback: UIImage) async {
        let data = try? await store.apiClient.fetchFileData(path: ref.path)
        UIPasteboard.general.image = data.flatMap(UIImage.init(data:)) ?? fallback
        store.showToast(L("Скопировано", "Copied"))
    }

    private func share() async {
        do {
            store.shareItem = ShareItem(url: try await store.apiClient.downloadFile(path: ref.path))
        } catch {
            store.errorMessage = error.localizedDescription
        }
    }

    static func downsample(_ data: Data, maxPixel: Int) -> UIImage? {
        guard let source = CGImageSourceCreateWithData(data as CFData, nil) else { return nil }
        let options: [CFString: Any] = [
            kCGImageSourceCreateThumbnailFromImageAlways: true,
            kCGImageSourceCreateThumbnailWithTransform: true,
            kCGImageSourceThumbnailMaxPixelSize: maxPixel
        ]
        guard let image = CGImageSourceCreateThumbnailAtIndex(source, 0, options as CFDictionary) else { return nil }
        return UIImage(cgImage: image)
    }
}

// MARK: - Video

struct VideoViewer: View {
    @Environment(\.appLanguage) private var _lang
    let item: VideoItem
    let onClose: () -> Void

    @State private var player: AVPlayer?

    var body: some View {
        let _ = _lang
        ZStack(alignment: .topTrailing) {
            Color.black.ignoresSafeArea()

            if let player {
                VideoPlayer(player: player)
                    .ignoresSafeArea(edges: .bottom)
                    .padding(.top, 52)
            }

            HStack(spacing: 10) {
                Text(item.title)
                    .font(.system(size: 15, weight: .semibold))
                    .foregroundStyle(.white)
                    .lineLimit(1)
                    .truncationMode(.middle)

                Spacer()

                ShareLink(item: item.url) {
                    Image(systemName: "square.and.arrow.up")
                        .font(.system(size: 14, weight: .semibold))
                        .foregroundStyle(.white)
                        .frame(width: 36, height: 36)
                        .background(Color.white.opacity(0.16), in: Circle())
                }

                Button(action: onClose) {
                    Image(systemName: "xmark")
                        .font(.system(size: 14, weight: .semibold))
                        .foregroundStyle(.white)
                        .frame(width: 36, height: 36)
                        .background(Color.white.opacity(0.16), in: Circle())
                }
                .buttonStyle(.plain)
                .accessibilityLabel(L("Закрыть", "Close"))
            }
            .padding(.horizontal, 16)
            .padding(.top, 8)
        }
        .onAppear {
            try? AVAudioSession.sharedInstance().setCategory(.playback)
            let created = AVPlayer(url: item.url)
            player = created
            created.play()
        }
        .onDisappear {
            player?.pause()
        }
    }
}

// MARK: - Share

struct ShareSheet: UIViewControllerRepresentable {
    let url: URL

    func makeUIViewController(context: Context) -> UIActivityViewController {
        UIActivityViewController(activityItems: [url], applicationActivities: nil)
    }

    func updateUIViewController(_ uiViewController: UIActivityViewController, context: Context) {}
}

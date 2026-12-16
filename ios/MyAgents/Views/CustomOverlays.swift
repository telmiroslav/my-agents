import SwiftUI
import UIKit

// MARK: - Presentation Models

enum ActiveSheet: Identifiable, Equatable {
    case modelPicker
    case limits
    case attach
    case folderPicker
    case folderBrowser
    case chatMenu(RemoteChatMeta)

    var id: String {
        switch self {
        case .modelPicker: return "modelPicker"
        case .limits: return "limits"
        case .attach: return "attach"
        case .folderPicker: return "folderPicker"
        case .folderBrowser: return "folderBrowser"
        case let .chatMenu(chat): return "chatMenu-\(chat.compositeKey)"
        }
    }
}

struct CustomDialogRequest: Identifiable {
    let id = UUID()
    let title: String
    let message: String?
    let inputInitial: String?
    let inputPlaceholder: String
    let cancelTitle: String?
    let confirmTitle: String
    let isDanger: Bool
    let onConfirm: (String?) -> Void

    init(
        title: String,
        message: String? = nil,
        inputInitial: String? = nil,
        inputPlaceholder: String = "",
        cancelTitle: String? = L("Отмена", "Cancel"),
        confirmTitle: String = "OK",
        isDanger: Bool = false,
        onConfirm: @escaping (String?) -> Void
    ) {
        self.title = title
        self.message = message
        self.inputInitial = inputInitial
        self.inputPlaceholder = inputPlaceholder
        self.cancelTitle = cancelTitle
        self.confirmTitle = confirmTitle
        self.isDanger = isDanger
        self.onConfirm = onConfirm
    }
}

struct CustomToastItem: Identifiable, Equatable {
    let id = UUID()
    let message: String
    let systemImage: String
    let isError: Bool
}

struct LightboxImageItem: Identifiable {
    let id = UUID()
    let image: UIImage
    let title: String
}

// MARK: - Custom Bottom Sheet

struct CustomBottomSheet<Content: View>: View {
    @Environment(\.appLanguage) private var _lang

    let title: String
    let onDismiss: () -> Void
    @ViewBuilder let content: () -> Content

    @State private var dragOffset: CGFloat = 0
    @State private var contentHeight: CGFloat = 0

    private var maxBodyHeight: CGFloat {
        UIScreen.main.bounds.height * 0.78
    }

    var body: some View {
        let _ = _lang
        ZStack(alignment: .bottom) {
            Color.black.opacity(0.52)
                .ignoresSafeArea()
                .onTapGesture {
                    dismissAnimated()
                }
                .transition(.opacity)

            VStack(spacing: 0) {
                // Grabber + Header (draggable to dismiss)
                VStack(spacing: 0) {
                    Capsule()
                        .fill(Theme.surface3)
                        .frame(width: 38, height: 5)
                        .padding(.top, 10)
                        .padding(.bottom, 8)

                    HStack(spacing: 12) {
                        Text(title)
                            .font(.system(size: 19, weight: .bold))
                            .tracking(-0.2)
                            .foregroundStyle(Theme.text)
                            .lineLimit(1)

                        Spacer()

                        Button {
                            dismissAnimated()
                        } label: {
                            Image(systemName: "xmark")
                                .font(.system(size: 13, weight: .semibold))
                                .foregroundStyle(Theme.text2)
                                .frame(width: 32, height: 32)
                                .background(Theme.surface2, in: Circle())
                        }
                        .buttonStyle(.plain)
                        .accessibilityLabel(L("Закрыть", "Close"))
                        .accessibilityIdentifier("sheetClose")
                    }
                    .padding(.horizontal, 18)
                    .padding(.bottom, 10)
                }
                .contentShape(Rectangle())
                .gesture(
                    DragGesture(minimumDistance: 6)
                        .onChanged { value in
                            if value.translation.height > 0 {
                                dragOffset = value.translation.height
                            }
                        }
                        .onEnded { value in
                            if value.translation.height > 90 || value.predictedEndTranslation.height > 180 {
                                dismissAnimated()
                            } else {
                                withAnimation(.spring(response: 0.28, dampingFraction: 0.88)) {
                                    dragOffset = 0
                                }
                            }
                        }
                )

                ScrollView(showsIndicators: false) {
                    content()
                        .fixedSize(horizontal: false, vertical: true)
                        .padding(.horizontal, 16)
                        .padding(.top, 4)
                        .padding(.bottom, 34)
                        .onGeometryChange(for: CGFloat.self) { proxy in
                            proxy.size.height
                        } action: { measured in
                            guard measured > 0 else { return }
                            if contentHeight == 0 {
                                var t = Transaction(animation: nil)
                                t.disablesAnimations = true
                                withTransaction(t) {
                                    contentHeight = measured
                                }
                            } else if abs(contentHeight - measured) > 1 {
                                withAnimation(.spring(response: 0.26, dampingFraction: 0.90)) {
                                    contentHeight = measured
                                }
                            }
                        }
                }
                .scrollBounceBehavior(.basedOnSize)
                .frame(height: contentHeight > 0 ? min(max(contentHeight, 80), maxBodyHeight) : 120)
            }
            .frame(maxWidth: 540)
            .background {
                UnevenRoundedRectangle(
                    topLeadingRadius: 30,
                    bottomLeadingRadius: 0,
                    bottomTrailingRadius: 0,
                    topTrailingRadius: 30,
                    style: .continuous
                )
                .fill(Theme.sheet)
                .shadow(color: Color.black.opacity(0.35), radius: 18, y: -4)
            }
            .clipShape(
                UnevenRoundedRectangle(
                    topLeadingRadius: 30,
                    bottomLeadingRadius: 0,
                    bottomTrailingRadius: 0,
                    topTrailingRadius: 30,
                    style: .continuous
                )
            )
            .overlay(alignment: .top) {
                UnevenRoundedRectangle(
                    topLeadingRadius: 30,
                    bottomLeadingRadius: 0,
                    bottomTrailingRadius: 0,
                    topTrailingRadius: 30,
                    style: .continuous
                )
                .stroke(Theme.line2, lineWidth: 0.5)
            }
            .offset(y: dragOffset)
            .transition(.move(edge: .bottom).combined(with: .opacity))
        }
        .ignoresSafeArea(edges: .bottom)
        .onAppear {
            UIApplication.shared.sendAction(#selector(UIResponder.resignFirstResponder), to: nil, from: nil, for: nil)
        }
    }

    private func dismissAnimated() {
        UIApplication.shared.sendAction(#selector(UIResponder.resignFirstResponder), to: nil, from: nil, for: nil)
        withAnimation(.spring(response: 0.30, dampingFraction: 0.90)) {
            onDismiss()
        }
    }
}

// MARK: - Custom Centered Dialog Overlay

struct CustomDialogOverlay: View {
    @Environment(\.appLanguage) private var _lang
    let request: CustomDialogRequest
    let onClose: () -> Void

    @State private var inputText: String
    @FocusState private var isFocused: Bool

    init(request: CustomDialogRequest, onClose: @escaping () -> Void) {
        self.request = request
        self.onClose = onClose
        self._inputText = State(initialValue: request.inputInitial ?? "")
    }

    var body: some View {
        let _ = _lang
        ZStack {
            Color.black.opacity(0.5)
                .ignoresSafeArea()
                .onTapGesture {
                    onClose()
                }

            VStack(spacing: 0) {
                VStack(spacing: 6) {
                    Text(request.title)
                        .font(.system(size: 17, weight: .semibold))
                        .foregroundStyle(Theme.text)
                        .multilineTextAlignment(.center)

                    if let msg = request.message, !msg.isEmpty {
                        let msgText = Text(msg)
                            .font(.system(size: 13.5))
                            .foregroundStyle(Theme.text2)
                            .multilineTextAlignment(.center)
                            .lineSpacing(2)
                            .fixedSize(horizontal: false, vertical: true)
                        ViewThatFits(in: .vertical) {
                            msgText
                            ScrollView(.vertical, showsIndicators: true) {
                                msgText
                            }
                            .frame(maxHeight: 240)
                        }
                    }

                    if request.inputInitial != nil {
                        TextField(request.inputPlaceholder, text: $inputText)
                            .font(.system(size: 15))
                            .foregroundStyle(Theme.text)
                            .padding(.horizontal, 12)
                            .frame(height: 40)
                            .background(Theme.surface, in: RoundedRectangle(cornerRadius: 11, style: .continuous))
                            .overlay(
                                RoundedRectangle(cornerRadius: 11, style: .continuous)
                                    .stroke(Theme.line2, lineWidth: 0.5)
                            )
                            .padding(.top, 8)
                            .focused($isFocused)
                            .submitLabel(.done)
                            .onSubmit {
                                submit()
                            }
                    }
                }
                .padding(.horizontal, 18)
                .padding(.top, 20)
                .padding(.bottom, 16)

                Rectangle()
                    .fill(Theme.line2)
                    .frame(height: 0.5)

                HStack(spacing: 0) {
                    if let cancel = request.cancelTitle {
                        Button {
                            onClose()
                        } label: {
                            Text(cancel)
                                .font(.system(size: 16))
                                .foregroundStyle(Theme.info)
                                .frame(maxWidth: .infinity)
                                .frame(height: 48)
                                .contentShape(Rectangle())
                        }
                        .buttonStyle(.plain)

                        Rectangle()
                            .fill(Theme.line2)
                            .frame(width: 0.5, height: 48)
                    }

                    Button {
                        submit()
                    } label: {
                        Text(request.confirmTitle)
                            .font(.system(size: 16, weight: .semibold))
                            .foregroundStyle(request.isDanger ? Theme.bad : Theme.info)
                            .frame(maxWidth: .infinity)
                            .frame(height: 48)
                            .contentShape(Rectangle())
                    }
                    .buttonStyle(.plain)
                }
            }
            .frame(maxWidth: 300)
            .background(Theme.sheet, in: RoundedRectangle(cornerRadius: 22, style: .continuous))
            .overlay(
                RoundedRectangle(cornerRadius: 22, style: .continuous)
                    .stroke(Theme.line2, lineWidth: 0.5)
            )
            .shadow(color: Color.black.opacity(0.45), radius: 24, y: 10)
            .padding(.horizontal, 30)
            .transition(.scale(scale: 0.94).combined(with: .opacity))
        }
        .onAppear {
            if request.inputInitial != nil {
                DispatchQueue.main.asyncAfter(deadline: .now() + 0.1) {
                    isFocused = true
                }
            }
        }
    }

    private func submit() {
        let value = request.inputInitial != nil ? inputText.trimmingCharacters(in: .whitespacesAndNewlines) : nil
        onClose()
        request.onConfirm(value)
    }
}

// MARK: - Custom Toast Banner

struct CustomToastBanner: View {
    let toast: CustomToastItem

    var body: some View {
        HStack(spacing: 8) {
            Image(systemName: toast.systemImage)
                .font(.system(size: 13.5, weight: .semibold))
                .foregroundStyle(toast.isError ? Theme.bad : Theme.ok)
            Text(toast.message)
                .font(.system(size: 13.5, weight: .medium))
                .foregroundStyle(Theme.text)
                .lineLimit(2)
        }
        .padding(.horizontal, 16)
        .padding(.vertical, 10)
        .background(Theme.surface3, in: Capsule())
        .overlay(
            Capsule()
                .stroke(Theme.line2, lineWidth: 0.5)
        )
        .shadow(color: Color.black.opacity(0.35), radius: 14, y: 6)
        .padding(.horizontal, 20)
    }
}

// MARK: - Custom Controls (Toggle, Segmented, List Card)

struct CustomToggle: View {
    @Binding var isOn: Bool

    var body: some View {
        Button {
            UIImpactFeedbackGenerator(style: .light).impactOccurred()
            withAnimation(.spring(response: 0.28, dampingFraction: 0.8)) {
                isOn.toggle()
            }
        } label: {
            ZStack(alignment: isOn ? .trailing : .leading) {
                Capsule()
                    .fill(isOn ? Theme.ok : Theme.surface3)
                    .frame(width: 51, height: 31)

                Circle()
                    .fill(Color.white)
                    .frame(width: 27, height: 27)
                    .shadow(color: Color.black.opacity(0.28), radius: 3, y: 1.5)
                    .padding(2)
            }
        }
        .buttonStyle(.plain)
    }
}

struct SegmentedOption<Value: Hashable>: Identifiable {
    var id: Value { value }
    let value: Value
    let title: String
    var iconAsset: String? = nil
}

struct CustomSegmentedControl<Option: Hashable>: View {
    @Environment(\.appLanguage) private var _lang
    @Namespace private var segmentNS
    let options: [SegmentedOption<Option>]
    @Binding var selection: Option

    var body: some View {
        let _ = _lang
        HStack(spacing: 2) {
            ForEach(options) { opt in
                let isSelected = opt.value == selection
                Button {
                    UIImpactFeedbackGenerator(style: .light).impactOccurred()
                    selection = opt.value
                } label: {
                    HStack(spacing: 6) {
                        if let asset = opt.iconAsset {
                            Image(asset)
                                .resizable()
                                .scaledToFill()
                                .frame(width: 16, height: 16)
                                .clipShape(RoundedRectangle(cornerRadius: 5, style: .continuous))
                        }
                        Text(opt.title)
                            .font(.system(size: 13.5, weight: .semibold))
                            .foregroundStyle(isSelected ? Theme.text : Theme.text2)
                            .lineLimit(1)
                    }
                    .frame(maxWidth: .infinity)
                    .frame(height: 36)
                    .background {
                        if isSelected {
                            RoundedRectangle(cornerRadius: 10, style: .continuous)
                                .fill(Theme.surface3)
                                .shadow(color: Color.black.opacity(0.22), radius: 3, y: 1)
                                .matchedGeometryEffect(id: "activeSegment", in: segmentNS)
                        }
                    }
                    .contentShape(Rectangle())
                }
                .buttonStyle(.plain)
            }
        }
        .padding(3)
        .background(Theme.surface, in: RoundedRectangle(cornerRadius: 13, style: .continuous))
        .animation(.spring(response: 0.22, dampingFraction: 0.88), value: selection)
    }
}

struct SheetSectionLabel: View {
    let title: String

    var body: some View {
        Text(title.uppercased())
            .font(.system(size: 12, weight: .semibold))
            .tracking(0.6)
            .foregroundStyle(Theme.text3)
            .frame(maxWidth: .infinity, alignment: .leading)
            .padding(.horizontal, 4)
            .padding(.top, 18)
            .padding(.bottom, 8)
    }
}

struct SheetLeadingBadge: View {
    let systemImage: String
    var background: Color = Theme.surface3
    var foreground: Color = Theme.text2

    var body: some View {
        Image(systemName: systemImage)
            .font(.system(size: 14, weight: .semibold))
            .foregroundStyle(foreground)
            .frame(width: 30, height: 30)
            .background(background, in: RoundedRectangle(cornerRadius: 9, style: .continuous))
    }
}

struct SheetGroupDivider: View {
    var body: some View {
        Rectangle()
            .fill(Theme.line)
            .frame(height: 0.5)
            .padding(.leading, 14)
    }
}

// MARK: - Custom Image Lightbox

struct CustomImageLightbox: View {
    @Environment(\.appLanguage) private var _lang
    let item: LightboxImageItem
    let onClose: () -> Void

    @State private var scale: CGFloat = 1.0
    @State private var lastScale: CGFloat = 1.0
    @State private var offset: CGSize = .zero
    @State private var lastOffset: CGSize = .zero
    @State private var copied = false

    var body: some View {
        let _ = _lang
        ZStack {
            Color.black.opacity(0.96)
                .ignoresSafeArea()
                .onTapGesture {
                    if scale <= 1.01 {
                        onClose()
                    }
                }

            Image(uiImage: item.image)
                .resizable()
                .scaledToFit()
                .scaleEffect(scale)
                .offset(offset)
                .simultaneousGesture(
                    DragGesture()
                        .onChanged { value in
                            guard scale > 1.01 else { return }
                            offset = CGSize(width: lastOffset.width + value.translation.width, height: lastOffset.height + value.translation.height)
                        }
                        .onEnded { _ in lastOffset = offset }
                )
                .gesture(
                    MagnifyGesture()
                        .onChanged { value in
                            scale = max(1.0, min(4.0, lastScale * value.magnification))
                        }
                        .onEnded { _ in
                            lastScale = scale
                            if scale < 1.05 {
                                withAnimation(.spring()) {
                                    scale = 1.0
                                    lastScale = 1.0
                                    offset = .zero
                                    lastOffset = .zero
                                }
                            }
                        }
                )
                .onTapGesture(count: 2) {
                    withAnimation(.spring()) {
                        if scale > 1.1 {
                            scale = 1.0
                            lastScale = 1.0
                            offset = .zero
                            lastOffset = .zero
                        } else {
                            scale = 2.2
                            lastScale = 2.2
                        }
                    }
                }
                .padding()

            VStack {
                HStack {
                    Text(item.title)
                        .font(.system(size: 15, weight: .semibold))
                        .foregroundStyle(.white)
                        .lineLimit(1)

                    Spacer()

                    Button {
                        UIPasteboard.general.image = item.image
                        UIImpactFeedbackGenerator(style: .light).impactOccurred()
                        copied = true
                        DispatchQueue.main.asyncAfter(deadline: .now() + 1.5) { copied = false }
                    } label: {
                        Image(systemName: copied ? "checkmark" : "doc.on.doc")
                            .font(.system(size: 14, weight: .semibold))
                            .foregroundStyle(.white)
                            .frame(width: 36, height: 36)
                            .background(Color.white.opacity(0.16), in: Circle())
                    }
                    .buttonStyle(.plain)
                    .accessibilityLabel(L("Копировать картинку", "Copy image"))

                    Button(action: onClose) {
                        Image(systemName: "xmark")
                            .font(.system(size: 14, weight: .semibold))
                            .foregroundStyle(.white)
                            .frame(width: 36, height: 36)
                            .background(Color.white.opacity(0.16), in: Circle())
                    }
                    .buttonStyle(.plain)
                }
                .padding(.horizontal, 16)
                .padding(.top, 10)

                Spacer()
            }
        }
        .transition(.opacity)
    }
}

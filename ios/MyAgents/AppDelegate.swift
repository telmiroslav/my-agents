import UIKit
import UserNotifications

final class AppDelegate: NSObject, UIApplicationDelegate, UNUserNotificationCenterDelegate {
    func application(
        _ application: UIApplication,
        didFinishLaunchingWithOptions launchOptions: [UIApplication.LaunchOptionsKey: Any]? = nil
    ) -> Bool {
        UNUserNotificationCenter.current().delegate = self
        UNUserNotificationCenter.current().getNotificationSettings { settings in
            if settings.authorizationStatus == .authorized || settings.authorizationStatus == .provisional {
                DispatchQueue.main.async {
                    application.registerForRemoteNotifications()
                }
            }
        }
        return true
    }

    func application(
        _ application: UIApplication,
        didRegisterForRemoteNotificationsWithDeviceToken deviceToken: Data
    ) {
        let hex = deviceToken.map { String(format: "%02x", $0) }.joined()
        Task { @MainActor in
            AppStore.shared.registerPushToken(hex)
        }
    }

    func application(
        _ application: UIApplication,
        didFailToRegisterForRemoteNotificationsWithError error: Error
    ) {
        Task { @MainActor in
            AppStore.shared.pushStatus = L("Ошибка APNs: \(error.localizedDescription)", "APNs error: \(error.localizedDescription)")
        }
    }

    func userNotificationCenter(
        _ center: UNUserNotificationCenter,
        willPresent notification: UNNotification,
        withCompletionHandler completionHandler: @escaping (UNNotificationPresentationOptions) -> Void
    ) {
        let userInfo = notification.request.content.userInfo
        let chatId = extractChatId(from: userInfo)
        let kind = userInfo["kind"] as? String ?? ""
        Task { @MainActor in
            if !AppStore.shared.wantsNotification(kind: kind) {
                completionHandler([])
            } else if let chatId, AppStore.shared.selectedChatRef?.id == chatId {
                completionHandler([.sound])
            } else {
                completionHandler([.banner, .sound, .badge])
            }
        }
    }

    func userNotificationCenter(
        _ center: UNUserNotificationCenter,
        didReceive response: UNNotificationResponse,
        withCompletionHandler completionHandler: @escaping () -> Void
    ) {
        let userInfo = response.notification.request.content.userInfo
        if let chatId = extractChatId(from: userInfo) {
            Task { @MainActor in
                AppStore.shared.openChatFromNotification(chatId: chatId)
            }
        }
        completionHandler()
    }

    private func extractChatId(from userInfo: [AnyHashable: Any]) -> String? {
        if let chatId = userInfo["chat_id"] as? String, !chatId.isEmpty {
            return chatId
        }
        if let data = userInfo["data"] as? [AnyHashable: Any],
           let chatId = data["chat_id"] as? String,
           !chatId.isEmpty {
            return chatId
        }
        return nil
    }
}

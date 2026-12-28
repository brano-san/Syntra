use super::*;
use block2::{DynBlock, RcBlock};
use objc2::rc::{Retained, autoreleasepool};
use objc2::runtime::{Bool, ProtocolObject};
use objc2::{AnyThread, DefinedClass, define_class, msg_send};
use objc2_foundation::{NSBundle, NSError, NSObject, NSObjectProtocol, NSString};
use objc2_user_notifications::*;
use std::ptr::NonNull;
use std::sync::Mutex;
use std::time::Duration;

struct Routes {
    sink: Sink,
    tickets: Mutex<VecDeque<(String, Option<Destination>)>>,
}

define_class!(
    // SAFETY: NSObject has no subclassing restrictions. All shared state is synchronized.
    #[unsafe(super = NSObject)]
    #[ivars = Routes]
    struct Delegate;

    // SAFETY: NSObject supplies the required protocol methods.
    unsafe impl NSObjectProtocol for Delegate {}

    // SAFETY: delegate selectors and argument types match the UserNotifications protocol.
    unsafe impl UNUserNotificationCenterDelegate for Delegate {
        #[unsafe(method(userNotificationCenter:willPresentNotification:withCompletionHandler:))]
        fn present(&self, _: &UNUserNotificationCenter, _: &UNNotification, finish: &DynBlock<dyn Fn(UNNotificationPresentationOptions)>) {
            finish.call((UNNotificationPresentationOptions::Banner | UNNotificationPresentationOptions::List | UNNotificationPresentationOptions::Sound,));
        }

        #[unsafe(method(userNotificationCenter:didReceiveNotificationResponse:withCompletionHandler:))]
        fn clicked(&self, _: &UNUserNotificationCenter, response: &UNNotificationResponse, finish: &DynBlock<dyn Fn()>) {
            let id = response.notification().request().identifier().to_string();
            if let Ok(mut tickets) = self.ivars().tickets.lock() {
                if let Some(i) = tickets.iter().position(|(key, _)| *key == id) {
                    if let Some((_, dest)) = tickets.remove(i) {
                        self.ivars().sink.activate(dest);
                    }
                }
            }
            finish.call(());
        }
    }
);

fn delegate(sink: Sink) -> Retained<Delegate> {
    let this = Delegate::alloc().set_ivars(Routes { sink, tickets: Mutex::default() });
    // SAFETY: this is a freshly allocated NSObject subclass with initialized ivars.
    unsafe { msg_send![super(this), init] }
}

fn access(center: &UNUserNotificationCenter, request: bool) -> Access {
    let (tx, rx) = bounded(1);
    center.getNotificationSettingsWithCompletionHandler(&RcBlock::new(move |settings: NonNull<UNNotificationSettings>| {
        // SAFETY: the OS owns the settings for the duration of this callback.
        let status = unsafe { settings.as_ref() }.authorizationStatus();
        let _ = tx.try_send(status);
    }));
    match rx.recv_timeout(Duration::from_secs(3)) {
        Ok(UNAuthorizationStatus::Denied) => Access::Denied,
        Ok(UNAuthorizationStatus::NotDetermined) if request => {
            let (tx, rx) = bounded(1);
            let block = RcBlock::new(move |granted: Bool, _: *mut NSError| {
                let _ = tx.try_send(if granted.as_bool() { Access::Available } else { Access::Denied });
            });
            center.requestAuthorizationWithOptions_completionHandler(UNAuthorizationOptions::Alert | UNAuthorizationOptions::Sound, &block);
            rx.recv_timeout(Duration::from_secs(60)).unwrap_or(Access::Unknown)
        }
        Ok(UNAuthorizationStatus::NotDetermined) => Access::Unknown,
        Ok(_) => Access::Available,
        Err(_) => Access::Unavailable,
    }
}

fn show(center: &UNUserNotificationCenter, delegate: &Delegate, alert: Alert) {
    let id = format!("syntra-{}", syntra_core::ids::SessionId::fresh().0);
    let content = UNMutableNotificationContent::new();
    content.setTitle(&NSString::from_str(&alert.title));
    content.setBody(&NSString::from_str(&alert.body));
    if alert.sound {
        content.setSound(Some(&UNNotificationSound::defaultSound()));
    }
    let request = UNNotificationRequest::requestWithIdentifier_content_trigger(&NSString::from_str(&id), &content, None);
    if let Ok(mut tickets) = delegate.ivars().tickets.lock() {
        if tickets.len() >= 64 {
            tickets.pop_front();
        }
        tickets.push_back((id, alert.destination));
    }
    let sink = delegate.ivars().sink.clone();
    center.addNotificationRequest_withCompletionHandler(
        &request,
        Some(&RcBlock::new(move |error: *mut NSError| {
            if !error.is_null() {
                sink.access(Access::Unavailable);
            }
        })),
    );
}

pub(super) fn run(rx: Receiver<Request>, sink: Sink) {
    if NSBundle::mainBundle().bundleIdentifier().is_none() {
        for _ in rx {
            sink.access(Access::Unavailable);
        }
        return;
    }
    let center = UNUserNotificationCenter::currentNotificationCenter();
    let delegate = delegate(sink.clone());
    center.setDelegate(Some(ProtocolObject::from_ref(&*delegate)));
    for request in rx {
        autoreleasepool(|_| {
            if matches!(request, Request::Settings) {
                let _ = std::process::Command::new("/usr/bin/open").arg("x-apple.systempreferences:com.apple.Notifications-Settings.extension").status();
                return;
            }
            let state = access(&center, matches!(request, Request::Show(_)));
            sink.access(state);
            if let Request::Show(alert) = request {
                if state == Access::Available {
                    show(&center, &delegate, alert);
                }
            }
        });
    }
}

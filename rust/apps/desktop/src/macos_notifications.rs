//! Notifications on macOS through `UNUserNotificationCenter`.
//!
//! The notification plugin posts through the legacy `NSUserNotificationCenter`
//! and never asks for permission there, so macOS registers BurnBar with
//! notifications turned off and files every notice silently. Asking through
//! `UNUserNotificationCenter` and then posting through the legacy API does not
//! work either: macOS refuses legacy posts from an app that has used the modern
//! API. So on macOS BurnBar asks and posts through `UNUserNotificationCenter`.
//!
//! The API raises an exception outside an app bundle, as with an unbundled
//! `cargo run`; there [`available`] is false and the plugin is used instead.

use block2::RcBlock;
use objc2::rc::Retained;
use objc2::runtime::{Bool, ProtocolObject};
use objc2::{define_class, msg_send, AllocAnyThread};
use objc2_foundation::{NSBundle, NSError, NSObject, NSObjectProtocol, NSString, NSUUID};
use objc2_user_notifications::{
    UNAuthorizationOptions, UNAuthorizationStatus, UNMutableNotificationContent, UNNotification,
    UNNotificationPresentationOptions, UNNotificationRequest, UNNotificationSettings,
    UNUserNotificationCenter, UNUserNotificationCenterDelegate,
};
use std::ptr::NonNull;
use std::sync::Once;

define_class!(
    /// Shows BurnBar's notices while BurnBar is the active app, for example
    /// while its popup has focus; macOS hides them by default then.
    #[unsafe(super(NSObject))]
    #[name = "BurnBarNotificationPresenter"]
    struct Presenter;

    unsafe impl NSObjectProtocol for Presenter {}

    unsafe impl UNUserNotificationCenterDelegate for Presenter {
        #[unsafe(method(userNotificationCenter:willPresentNotification:withCompletionHandler:))]
        fn will_present(
            &self,
            _center: &UNUserNotificationCenter,
            _notification: &UNNotification,
            completion: &block2::DynBlock<dyn Fn(UNNotificationPresentationOptions)>,
        ) {
            completion.call((UNNotificationPresentationOptions::Banner
                | UNNotificationPresentationOptions::List
                | UNNotificationPresentationOptions::Sound,));
        }
    }
);

/// Whether this process can use `UNUserNotificationCenter`: it is an app bundle.
pub fn available() -> bool {
    NSBundle::mainBundle()
        .bundlePath()
        .to_string()
        .ends_with(".app")
}

fn center() -> Retained<UNUserNotificationCenter> {
    let center = UNUserNotificationCenter::currentNotificationCenter();
    static DELEGATE: Once = Once::new();
    DELEGATE.call_once(|| {
        // SAFETY: `Presenter` has no instance variables, so plain `init` suffices.
        let presenter: Retained<Presenter> = unsafe { msg_send![Presenter::alloc(), init] };
        center.setDelegate(Some(ProtocolObject::from_ref(&*presenter)));
        // The center holds its delegate weakly; keep it for the process lifetime.
        std::mem::forget(presenter);
    });
    center
}

/// Asks for permission to show notices. macOS prompts the first time only;
/// later calls return the user's choice from System Settings.
pub fn request_permission() {
    let completion = RcBlock::new(|granted: Bool, error: *mut NSError| {
        if !granted.as_bool() {
            // SAFETY: the error, when present, is valid for the block's duration.
            match unsafe { error.as_ref() } {
                Some(error) => eprintln!(
                    "notification permission was not granted: {}",
                    error.localizedDescription()
                ),
                None => eprintln!("notifications are turned off for BurnBar in System Settings"),
            }
        }
    });
    center().requestAuthorizationWithOptions_completionHandler(
        UNAuthorizationOptions::Alert | UNAuthorizationOptions::Sound,
        &completion,
    );
}

pub fn show(title: &str, body: &str) {
    let content = UNMutableNotificationContent::new();
    content.setTitle(&NSString::from_str(title));
    content.setBody(&NSString::from_str(body));
    let request = UNNotificationRequest::requestWithIdentifier_content_trigger(
        &NSUUID::UUID().UUIDString(),
        &content,
        None,
    );
    let completion = RcBlock::new(|error: *mut NSError| {
        // SAFETY: the error, when present, is valid for the block's duration.
        if let Some(error) = unsafe { error.as_ref() } {
            eprintln!(
                "notification could not be shown: {}",
                error.localizedDescription()
            );
        }
    });
    center().addNotificationRequest_withCompletionHandler(&request, Some(&completion));
}

/// Opens BurnBar's page in System Settings → Notifications when the user has
/// turned BurnBar's notifications off, since BurnBar cannot turn them on.
/// Returns at once; the check completes in the background.
pub fn open_settings_if_denied() {
    let completion = RcBlock::new(|settings: NonNull<UNNotificationSettings>| {
        // SAFETY: macOS passes valid settings for the block's duration.
        let status = unsafe { settings.as_ref() }.authorizationStatus();
        if status != UNAuthorizationStatus::Denied {
            return;
        }
        let Some(bundle) = NSBundle::mainBundle().bundleIdentifier() else {
            return;
        };
        let url = format!(
            "x-apple.systempreferences:com.apple.Notifications-Settings.extension?id={bundle}"
        );
        let _ = std::process::Command::new("/usr/bin/open")
            .arg(url)
            .status();
    });
    center().getNotificationSettingsWithCompletionHandler(&completion);
}

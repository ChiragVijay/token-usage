//! System notifications, and whether the system lets them through.
//!
//! Clicking one opens the window. Sending happens off the UI thread, and a
//! failure comes back as a message for the Alerts row in Settings.
use super::{Inbox, RefreshMsg, outlook::Notice};

/// Shows a notification.
pub fn send(notice: Notice, inbox: Inbox) {
    std::thread::spawn(move || {
        if let Err(error) = platform::send(&notice, &inbox) {
            inbox.send(RefreshMsg::AlertFailed(error));
        }
    });
}

/// Whether notifications from this app are switched off in the system's own
/// settings. Can take a moment, so not for the UI thread.
pub fn blocked() -> bool {
    platform::blocked()
}

/// Whether macOS keeps the login agent from running: it lists the agent under
/// Login Items, where it can be switched off without removing the file.
#[cfg(target_os = "macos")]
pub fn login_blocked() -> bool {
    use objc2::{class, msg_send};
    use objc2_foundation::{NSString, NSURL};
    #[link(name = "ServiceManagement", kind = "framework")]
    unsafe extern "C" {}
    const REQUIRES_APPROVAL: isize = 2;
    let Some(file) = token_usage::startup::agent_file().filter(|file| file.is_file()) else {
        return false;
    };
    let url = NSURL::fileURLWithPath(&NSString::from_str(&file.to_string_lossy()));
    // A class method of macOS 13 and later, which is the oldest system supported.
    let status: isize = unsafe { msg_send![class!(SMAppService), statusForLegacyURL: &*url] };
    status == REQUIRES_APPROVAL
}

#[cfg(windows)]
mod platform {
    use super::*;
    use std::sync::Mutex;
    use windows::{
        Data::Xml::Dom::XmlDocument,
        Foundation::TypedEventHandler,
        UI::Notifications::{
            NotificationSetting, ToastNotification, ToastNotificationManager, ToastNotifier,
        },
        Win32::{
            Foundation::WIN32_ERROR,
            System::Registry::{HKEY_CURRENT_USER, REG_SZ, RegSetKeyValueW},
        },
        core::{HSTRING, w},
    };

    /// The identity Windows files the notifications under. Its name and icon
    /// come from the registry, so no shortcut has to carry it.
    /// A build from `cargo run` has its own, so it does not rewrite the other.
    fn app_id() -> &'static str {
        if token_usage::development() {
            "dev.chirag.token-usage.development"
        } else {
            "dev.chirag.token-usage"
        }
    }
    /// A click only arrives while its notification is kept. The newest few are.
    static SHOWN: Mutex<Vec<ToastNotification>> = Mutex::new(vec![]);
    const KEPT: usize = 8;

    fn set(name: windows::core::PCWSTR, value: &str) -> Result<(), WIN32_ERROR> {
        let key = HSTRING::from(format!("Software\\Classes\\AppUserModelId\\{}", app_id()));
        let value = HSTRING::from(value);
        // The size counts bytes, with the closing zero every HSTRING has.
        unsafe {
            RegSetKeyValueW(
                HKEY_CURRENT_USER,
                &key,
                name,
                REG_SZ.0,
                Some(value.as_ptr().cast()),
                (value.len() as u32 + 1) * 2,
            )
        }
        .ok()
        .map_err(|_| WIN32_ERROR(1))
    }
    fn register() {
        let _ = set(w!("DisplayName"), crate::ui::window_title());
        // The notification shows without its icon if the file cannot be written.
        if let Ok(folder) = token_usage::config::data_dir() {
            let icon = folder.join("icon.png");
            let image = include_bytes!("../../assets/AppIcon.png");
            if std::fs::metadata(&icon).is_ok_and(|file| file.len() == image.len() as u64)
                || std::fs::write(&icon, image).is_ok()
            {
                let _ = set(w!("IconUri"), &icon.to_string_lossy());
            }
        }
    }
    fn notifier() -> windows::core::Result<ToastNotifier> {
        ToastNotificationManager::CreateToastNotifierWithId(&HSTRING::from(app_id()))
    }

    pub fn send(notice: &Notice, inbox: &Inbox) -> Result<(), String> {
        register();
        show(notice, inbox).map_err(|error| error.message())
    }
    fn show(notice: &Notice, inbox: &Inbox) -> windows::core::Result<()> {
        let content = XmlDocument::new()?;
        content.LoadXml(&HSTRING::from(xml(notice)))?;
        let toast = ToastNotification::CreateToastNotification(&content)?;
        let clicked = inbox.clone();
        toast.Activated(&TypedEventHandler::new(move |_, _| {
            clicked.send(RefreshMsg::AlertOpened);
            Ok(())
        }))?;
        let failed = inbox.clone();
        toast.Failed(&TypedEventHandler::new(
            move |_,
                  details: windows::core::Ref<
                '_,
                windows::UI::Notifications::ToastFailedEventArgs,
            >| {
                let reason = details.ok()?.ErrorCode()?.message();
                failed.send(RefreshMsg::AlertFailed(reason));
                Ok(())
            },
        ))?;
        notifier()?.Show(&toast)?;
        let mut shown = SHOWN.lock().unwrap_or_else(|poison| poison.into_inner());
        if shown.len() >= KEPT {
            shown.remove(0);
        }
        shown.push(toast);
        Ok(())
    }
    pub fn blocked() -> bool {
        register();
        // An app that never sent one has no setting yet, which is an error here.
        notifier()
            .and_then(|notifier| notifier.Setting())
            .is_ok_and(|setting| setting != NotificationSetting::Enabled)
    }
}

/// A Windows notification with a title and a line of text.
#[cfg(any(test, windows))]
fn xml(notice: &Notice) -> String {
    let safe = |text: &str| {
        text.replace('&', "&amp;")
            .replace('<', "&lt;")
            .replace('>', "&gt;")
    };
    format!(
        "<toast><visual><binding template=\"ToastGeneric\"><text>{}</text><text>{}</text></binding></visual></toast>",
        safe(&notice.title),
        safe(&notice.body)
    )
}

#[cfg(target_os = "macos")]
mod platform {
    use super::*;
    use block2::{DynBlock, RcBlock};
    use objc2::{
        AnyThread, DefinedClass, define_class, msg_send,
        rc::Retained,
        runtime::{Bool, NSObject, NSObjectProtocol, ProtocolObject},
    };
    use objc2_foundation::{NSError, NSString};
    use objc2_user_notifications::{
        UNAuthorizationOptions, UNAuthorizationStatus, UNMutableNotificationContent,
        UNNotification, UNNotificationPresentationOptions, UNNotificationRequest,
        UNNotificationResponse, UNNotificationSettings, UNNotificationSound,
        UNUserNotificationCenter, UNUserNotificationCenterDelegate,
    };
    use std::{
        ptr::NonNull,
        sync::{Once, mpsc},
        time::Duration,
    };

    define_class!(
        // Safety: NSObject has no rules for subclasses, and this one has no Drop.
        #[unsafe(super(NSObject))]
        #[name = "TokenUsageNotificationDelegate"]
        #[ivars = Inbox]
        struct Delegate;

        unsafe impl NSObjectProtocol for Delegate {}

        unsafe impl UNUserNotificationCenterDelegate for Delegate {
            /// Show them while the window is in front too.
            #[unsafe(method(userNotificationCenter:willPresentNotification:withCompletionHandler:))]
            fn will_present(
                &self,
                _center: &UNUserNotificationCenter,
                _notification: &UNNotification,
                done: &DynBlock<dyn Fn(UNNotificationPresentationOptions)>,
            ) {
                done.call((UNNotificationPresentationOptions::Banner
                    | UNNotificationPresentationOptions::List
                    | UNNotificationPresentationOptions::Sound,));
            }
            #[unsafe(method(userNotificationCenter:didReceiveNotificationResponse:withCompletionHandler:))]
            fn did_receive(
                &self,
                _center: &UNUserNotificationCenter,
                _response: &UNNotificationResponse,
                done: &DynBlock<dyn Fn()>,
            ) {
                self.ivars().send(RefreshMsg::AlertOpened);
                done.call(());
            }
        }
    );
    impl Delegate {
        fn new(inbox: Inbox) -> Retained<Self> {
            let this = Self::alloc().set_ivars(inbox);
            unsafe { msg_send![super(this), init] }
        }
    }

    /// Only an app bundle has a notification center; asking without one crashes.
    fn center() -> Option<Retained<UNUserNotificationCenter>> {
        token_usage::startup::bundled().then(UNUserNotificationCenter::currentNotificationCenter)
    }

    /// The first one asks for permission. It is shown once that is given.
    pub fn send(notice: &Notice, inbox: &Inbox) -> Result<(), String> {
        static DELEGATE: Once = Once::new();
        let center = center().ok_or("Only the installed app can send them.")?;
        DELEGATE.call_once(|| {
            let delegate = Delegate::new(inbox.clone());
            center.setDelegate(Some(ProtocolObject::from_ref(&*delegate)));
            // The center does not keep it, and it is needed until the app quits.
            std::mem::forget(delegate);
        });
        let (notice, inbox) = (notice.clone(), inbox.clone());
        let answered = RcBlock::new(move |allowed: Bool, error: *mut NSError| {
            if !allowed.as_bool() {
                inbox.send(RefreshMsg::AlertFailed(reason(error).unwrap_or_else(
                    || "They are off in System Settings, under Notifications.".into(),
                )));
                return;
            }
            let content = UNMutableNotificationContent::new();
            content.setTitle(&NSString::from_str(&notice.title));
            content.setBody(&NSString::from_str(&notice.body));
            content.setSound(Some(&UNNotificationSound::defaultSound()));
            // The same text replaces itself instead of piling up.
            let request = UNNotificationRequest::requestWithIdentifier_content_trigger(
                &NSString::from_str(&notice.title),
                &content,
                None,
            );
            let inbox = inbox.clone();
            let added = RcBlock::new(move |error: *mut NSError| {
                if let Some(reason) = reason(error) {
                    inbox.send(RefreshMsg::AlertFailed(reason));
                }
            });
            UNUserNotificationCenter::currentNotificationCenter()
                .addNotificationRequest_withCompletionHandler(&request, Some(&added));
        });
        center.requestAuthorizationWithOptions_completionHandler(
            UNAuthorizationOptions::Alert | UNAuthorizationOptions::Sound,
            &answered,
        );
        Ok(())
    }
    fn reason(error: *mut NSError) -> Option<String> {
        // Safety: null, or an error that lives as long as the callback.
        unsafe { error.as_ref() }.map(|error| error.localizedDescription().to_string())
    }
    pub fn blocked() -> bool {
        let Some(center) = center() else {
            return false;
        };
        let (answer, status) = mpsc::channel();
        let read = RcBlock::new(move |settings: NonNull<UNNotificationSettings>| {
            // Safety: the settings live as long as the callback.
            let _ = answer.send(unsafe { settings.as_ref() }.authorizationStatus());
        });
        center.getNotificationSettingsWithCompletionHandler(&read);
        status.recv_timeout(Duration::from_secs(3)) == Ok(UNAuthorizationStatus::Denied)
    }
}

/// The desktop's notification service, over D-Bus. Clicks arrive as a signal
/// on a thread that runs GLib's loop.
#[cfg(target_os = "linux")]
mod platform {
    use super::*;
    use gio::glib::{self, ToVariant, VariantDict};
    use std::{cell::RefCell, sync::mpsc};

    const SERVICE: &str = "org.freedesktop.Notifications";
    const PATH: &str = "/org/freedesktop/Notifications";
    const NOT_RUNNING: &str = "This desktop has no notification service running.";

    thread_local! {
        static BUS: RefCell<Option<gio::DBusConnection>> = const { RefCell::new(None) };
        static SENT: RefCell<Vec<u32>> = const { RefCell::new(vec![]) };
    }

    pub fn send(notice: &Notice, inbox: &Inbox) -> Result<(), String> {
        run_loop();
        let (notice, inbox) = (notice.clone(), inbox.clone());
        glib::MainContext::default().invoke(move || {
            let Some(bus) = bus(&inbox) else {
                inbox.send(RefreshMsg::AlertFailed(NOT_RUNNING.into()));
                return;
            };
            let hints = VariantDict::new(None);
            hints.insert("desktop-entry", "token-usage");
            let body = glib::markup_escape_text(&notice.body);
            let message = glib::Variant::tuple_from_iter([
                crate::ui::APP_NAME.to_variant(),
                0_u32.to_variant(),
                "token-usage".to_variant(),
                notice.title.to_variant(),
                // Some desktops read the text as markup.
                body.as_str().to_variant(),
                ["default", "Open"].as_slice().to_variant(),
                hints.end(),
                (-1_i32).to_variant(),
            ]);
            bus.call(
                Some(SERVICE),
                PATH,
                SERVICE,
                "Notify",
                Some(&message),
                None,
                gio::DBusCallFlags::NONE,
                5000,
                gio::Cancellable::NONE,
                move |reply| match reply {
                    Ok(reply) => {
                        if let Some((id,)) = reply.get::<(u32,)>() {
                            SENT.with(|sent| sent.borrow_mut().push(id));
                        }
                    }
                    Err(_) => inbox.send(RefreshMsg::AlertFailed(NOT_RUNNING.into())),
                },
            );
        });
        Ok(())
    }
    /// Starts GLib's loop on the first use. It owns the context before this
    /// returns, so what is sent there runs on its thread and not on this one.
    fn run_loop() {
        static STARTED: std::sync::Once = std::sync::Once::new();
        STARTED.call_once(|| {
            let (ready, started) = mpsc::channel();
            std::thread::spawn(move || {
                let context = glib::MainContext::default();
                let _owner = context.acquire();
                let _ = ready.send(());
                glib::MainLoop::new(Some(&context), false).run();
            });
            let _ = started.recv();
        });
    }
    /// The session bus, listening for clicks from the first use on.
    fn bus(inbox: &Inbox) -> Option<gio::DBusConnection> {
        BUS.with(|slot| {
            if slot.borrow().is_none() {
                let bus = gio::bus_get_sync(gio::BusType::Session, gio::Cancellable::NONE).ok()?;
                let inbox = inbox.clone();
                bus.signal_subscribe(
                    Some(SERVICE),
                    Some(SERVICE),
                    Some("ActionInvoked"),
                    Some(PATH),
                    None,
                    gio::DBusSignalFlags::NONE,
                    move |_, _, _, _, _, details| {
                        let ours = details
                            .get::<(u32, String)>()
                            .is_some_and(|(id, _)| SENT.with(|sent| sent.borrow().contains(&id)));
                        if ours {
                            inbox.send(RefreshMsg::AlertOpened);
                        }
                    },
                );
                *slot.borrow_mut() = Some(bus);
            }
            slot.borrow().clone()
        })
    }
    /// The service does not say when the person silenced an app.
    pub fn blocked() -> bool {
        false
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn text_cannot_break_out_of_the_windows_notification() {
        let xml = xml(&Notice {
            title: "A & B <1%".into(),
            body: "</text>".into(),
        });
        assert!(xml.contains("<text>A &amp; B &lt;1%</text><text>&lt;/text&gt;</text>"));
    }
}

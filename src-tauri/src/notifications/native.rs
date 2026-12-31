use super::{book::Loudness, words::Words};
use crate::errors::code;
use crate::storage::{AppError, Result};
use std::sync::OnceLock;

/// A notification as it is handed to the system.
pub(super) struct Shown<'a> {
    /// One of the same name takes the place of the last.
    pub id: &'a str,
    pub words: &'a Words,
    pub loudness: Loudness,
    /// What the click hands back.
    pub target: &'a str,
}
/// Told the target of the notification the user clicked.
type Clicked = Box<dyn Fn(&str) + Send + Sync>;
static CLICKED: OnceLock<Clicked> = OnceLock::new();
fn clicked(target: &str) {
    if let Some(clicked) = CLICKED.get() {
        clicked(target);
    }
}
#[cfg(target_os = "macos")]
pub fn permission(request: bool, _id: &str) -> Result<String> {
    use objc2::{
        class, msg_send,
        rc::Retained,
        runtime::{AnyObject, Bool},
    };
    #[link(name = "UserNotifications", kind = "framework")]
    unsafe extern "C" {}
    let (tx, rx) = std::sync::mpsc::channel();
    unsafe {
        let center: Retained<AnyObject> =
            msg_send![class!(UNUserNotificationCenter), currentNotificationCenter];
        let callback = block2::RcBlock::new(move |settings: *mut AnyObject| {
            let status: isize = msg_send![settings, authorizationStatus];
            let _ = tx.send(status);
        });
        let _: () = msg_send![&*center, getNotificationSettingsWithCompletionHandler:&*callback];
        let status = rx
            .recv_timeout(std::time::Duration::from_secs(10))
            .map_err(|_| AppError::new(code::NOTIFICATION, "通知权限读取超时"))?;
        if status == 0 && request {
            let (tx, rx) = std::sync::mpsc::channel();
            let callback = block2::RcBlock::new(move |granted: Bool, error: *mut AnyObject| {
                let result = if error.is_null() {
                    Ok(granted.as_bool())
                } else {
                    let code: isize = msg_send![error, code];
                    Err(code)
                };
                let _ = tx.send(result);
            });
            let _: () = msg_send![&*center, requestAuthorizationWithOptions:7usize, completionHandler:&*callback];
            let result = rx
                .recv_timeout(std::time::Duration::from_secs(120))
                .map_err(|_| AppError::new(code::NOTIFICATION, "通知授权尚未完成"))?;
            return result
                .map(|ok| if ok { "granted" } else { "denied" }.into())
                .map_err(|code| {
                    AppError::new(code::NOTIFICATION, &format!("系统通知授权失败（{code}）"))
                });
        }
        Ok(match status {
            0 => "prompt",
            1 => "denied",
            2..=4 => "granted",
            _ => "unknown",
        }
        .into())
    }
}
#[cfg(windows)]
pub fn permission(_request: bool, id: &str) -> Result<String> {
    use windows::{
        core::HSTRING,
        UI::Notifications::{NotificationSetting, ToastNotificationManager},
    };
    let setting = ToastNotificationManager::CreateToastNotifierWithId(&HSTRING::from(id))
        .and_then(|n| n.Setting())
        .map_err(|_| AppError::new(code::NOTIFICATION, "无法读取系统通知设置"))?;
    Ok(if setting == NotificationSetting::Enabled {
        "granted"
    } else {
        "denied"
    }
    .into())
}

#[cfg(target_os = "macos")]
mod mac {
    use super::*;
    use objc2::{class, define_class, msg_send, rc::Retained, runtime::AnyObject, ClassType};
    use objc2_foundation::{NSObject, NSObjectProtocol, NSString};
    #[link(name = "UserNotifications", kind = "framework")]
    unsafe extern "C" {}

    /// `UNNotificationPresentationOptions`.
    const SOUND: usize = 1 << 1;
    const LIST: usize = 1 << 3;
    const BANNER: usize = 1 << 4;
    /// `UNNotificationInterruptionLevel`.
    const PASSIVE: usize = 0;
    const ACTIVE: usize = 1;
    /// What the target is kept under.
    const TARGET: &str = "target";

    define_class!(
        #[unsafe(super(NSObject))]
        struct Delegate;
        // Both run on the notification center's own queue.
        impl Delegate {
            /// While Vela is in front its notifications are shown all the
            /// same, those that only bring one up to date in the list alone.
            #[unsafe(method(userNotificationCenter:willPresentNotification:withCompletionHandler:))]
            fn present(
                &self,
                _center: *mut AnyObject,
                notification: *mut AnyObject,
                completion: &block2::Block<dyn Fn(usize)>,
            ) {
                let level: usize = unsafe {
                    let content = content(notification);
                    msg_send![&*content, interruptionLevel]
                };
                completion.call((if level == PASSIVE {
                    LIST
                } else {
                    SOUND | LIST | BANNER
                },));
            }
            #[unsafe(method(userNotificationCenter:didReceiveNotificationResponse:withCompletionHandler:))]
            fn opened(
                &self,
                _center: *mut AnyObject,
                response: *mut AnyObject,
                completion: &block2::Block<dyn Fn()>,
            ) {
                let target: Option<Retained<NSString>> = unsafe {
                    let notification: Retained<AnyObject> = msg_send![response, notification];
                    let content = content(&*notification);
                    let info: Retained<AnyObject> = msg_send![&*content, userInfo];
                    msg_send![&*info, objectForKey: &*NSString::from_str(TARGET)]
                };
                clicked(&target.map(|target| target.to_string()).unwrap_or_default());
                completion.call(());
            }
        }
        unsafe impl NSObjectProtocol for Delegate {}
    );
    /// The content of a `UNNotification`.
    unsafe fn content(notification: *const AnyObject) -> Retained<AnyObject> {
        let request: Retained<AnyObject> = msg_send![notification, request];
        msg_send![&*request, content]
    }
    fn center() -> Retained<AnyObject> {
        unsafe { msg_send![class!(UNUserNotificationCenter), currentNotificationCenter] }
    }
    pub fn initialize() {
        static ONCE: std::sync::Once = std::sync::Once::new();
        ONCE.call_once(|| unsafe {
            let delegate: Retained<Delegate> = msg_send![Delegate::class(), new];
            let _: () = msg_send![&*center(), setDelegate: &*delegate];
            // UNUserNotificationCenter keeps a weak delegate. One process-wide
            // delegate intentionally lives until application termination.
            std::mem::forget(delegate);
        });
    }
    pub fn clear() {
        let _: () = unsafe { msg_send![&*center(), removeAllDeliveredNotifications] };
    }
    pub fn standing(id: &str) -> bool {
        let id = id.to_owned();
        let (tx, rx) = std::sync::mpsc::channel();
        let callback = block2::RcBlock::new(move |delivered: *mut AnyObject| {
            let found = unsafe {
                let count: usize = msg_send![delivered, count];
                (0..count).any(|at| {
                    let notification: Retained<AnyObject> = msg_send![delivered, objectAtIndex: at];
                    let request: Retained<AnyObject> = msg_send![&*notification, request];
                    let identifier: Retained<NSString> = msg_send![&*request, identifier];
                    identifier.to_string() == id
                })
            };
            let _ = tx.send(found);
        });
        let _: () = unsafe {
            msg_send![&*center(), getDeliveredNotificationsWithCompletionHandler: &*callback]
        };
        rx.recv_timeout(std::time::Duration::from_secs(10))
            .unwrap_or(false)
    }
    pub fn send(shown: &Shown<'_>) -> Result<()> {
        initialize();
        let (tx, rx) = std::sync::mpsc::channel();
        unsafe {
            let content: Retained<AnyObject> = msg_send![class!(UNMutableNotificationContent), new];
            let words = shown.words;
            let _: () = msg_send![&*content, setTitle: &*NSString::from_str(&words.title)];
            if let Some(machine) = &words.machine {
                let _: () = msg_send![&*content, setSubtitle: &*NSString::from_str(machine)];
            }
            let _: () = msg_send![&*content, setBody: &*NSString::from_str(&words.body)];
            let info: Retained<AnyObject> = msg_send![
                class!(NSDictionary),
                dictionaryWithObject: &*NSString::from_str(shown.target),
                forKey: &*NSString::from_str(TARGET)
            ];
            let _: () = msg_send![&*content, setUserInfo: &*info];
            let level = if shown.loudness == Loudness::Quiet {
                PASSIVE
            } else {
                ACTIVE
            };
            let _: () = msg_send![&*content, setInterruptionLevel: level];
            if shown.loudness == Loudness::Sound {
                let sound: Retained<AnyObject> =
                    msg_send![class!(UNNotificationSound), defaultSound];
                let _: () = msg_send![&*content, setSound: &*sound];
            }
            let identifier = NSString::from_str(shown.id);
            let request: Retained<AnyObject> = msg_send![
                class!(UNNotificationRequest),
                requestWithIdentifier: &*identifier,
                content: &*content,
                trigger: std::ptr::null::<AnyObject>()
            ];
            let callback = block2::RcBlock::new(move |error: *mut AnyObject| {
                // Never surface NSError descriptions (may embed user paths).
                let code: Option<isize> = if error.is_null() {
                    None
                } else {
                    Some(msg_send![error, code])
                };
                let _ = tx.send(code);
            });
            let _: () = msg_send![
                &*center(),
                addNotificationRequest: &*request,
                withCompletionHandler: &*callback
            ];
        }
        match rx.recv_timeout(std::time::Duration::from_secs(10)) {
            Ok(None) => Ok(()),
            Ok(Some(code)) => Err(AppError::new(
                code::NOTIFICATION,
                &format!("系统拒绝通知（{code}）"),
            )),
            Err(_) => Err(AppError::new(code::NOTIFICATION, "系统未确认接收通知")),
        }
    }
}
/// Has `on_click` told of every notification clicked from here on.
pub(super) fn initialize(on_click: impl Fn(&str) + Send + Sync + 'static) {
    let _ = CLICKED.set(Box::new(on_click));
    #[cfg(target_os = "macos")]
    mac::initialize();
}
/// Takes away every notification of Vela's that is still there.
#[cfg(target_os = "macos")]
pub(super) fn clear(_app: &str) {
    mac::clear();
}
#[cfg(windows)]
pub(super) fn clear(app: &str) {
    use windows::{core::HSTRING, UI::Notifications::ToastNotificationManager};
    let _ = ToastNotificationManager::History()
        .and_then(|history| history.ClearWithId(&HSTRING::from(app)));
}
/// Whether the notification `id` is still among those the user has not
/// cleared away: one that is gone is not brought back to be changed.
#[cfg(target_os = "macos")]
pub(super) fn standing(_app: &str, id: &str) -> bool {
    mac::standing(id)
}
#[cfg(target_os = "macos")]
pub(super) fn send(_app: &str, shown: &Shown<'_>) -> Result<()> {
    mac::send(shown)
}

/// What Vela's toasts are together, as each needs beside its tag.
#[cfg(windows)]
const GROUP: &str = "vela";
#[cfg(windows)]
pub(super) fn standing(app: &str, id: &str) -> bool {
    use windows::{core::HSTRING, UI::Notifications::ToastNotificationManager};
    ToastNotificationManager::History()
        .and_then(|history| history.GetHistoryWithId(&HSTRING::from(app)))
        .is_ok_and(|toasts| {
            toasts
                .into_iter()
                .any(|toast| toast.Tag().is_ok_and(|tag| tag == id))
        })
}
/// A toast's document. The system's own sound goes with one that says
/// nothing of it.
#[cfg(any(windows, test))]
fn toast(shown: &Shown<'_>) -> String {
    let escape = |value: &str| {
        value
            .replace('&', "&amp;")
            .replace('<', "&lt;")
            .replace('>', "&gt;")
            .replace('"', "&quot;")
            .replace('\'', "&apos;")
    };
    let words = shown.words;
    let lines: String = [
        Some(&words.title),
        words.machine.as_ref(),
        Some(&words.body),
    ]
    .into_iter()
    .flatten()
    .map(|line| format!("<text>{}</text>", escape(line)))
    .collect();
    let audio = if shown.loudness == Loudness::Sound {
        ""
    } else {
        "<audio silent=\"true\"/>"
    };
    format!(
        "<toast launch=\"{}\"><visual><binding template=\"ToastGeneric\">{lines}</binding></visual>{audio}</toast>",
        escape(shown.target)
    )
}
#[cfg(windows)]
pub(super) fn send(app: &str, shown: &Shown<'_>) -> Result<()> {
    use windows::{
        core::{IInspectable, Interface, HSTRING},
        Data::Xml::Dom::XmlDocument,
        Foundation::TypedEventHandler,
        UI::Notifications::{ToastActivatedEventArgs, ToastNotification, ToastNotificationManager},
    };
    let run = || -> windows::core::Result<()> {
        let doc = XmlDocument::new()?;
        doc.LoadXml(&HSTRING::from(toast(shown)))?;
        let toast = ToastNotification::CreateToastNotification(&doc)?;
        toast.SetTag(&HSTRING::from(shown.id))?;
        toast.SetGroup(&HSTRING::from(GROUP))?;
        toast.SetSuppressPopup(shown.loudness == Loudness::Quiet)?;
        toast.Activated(&TypedEventHandler::<ToastNotification, IInspectable>::new(
            |_, args| {
                let target = args
                    .as_ref()
                    .and_then(|args| args.cast::<ToastActivatedEventArgs>().ok())
                    .and_then(|args| args.Arguments().ok());
                clicked(&target.unwrap_or_default().to_string_lossy());
                Ok(())
            },
        ))?;
        ToastNotificationManager::CreateToastNotifierWithId(&HSTRING::from(app))?.Show(&toast)
    };
    run().map_err(|e| {
        AppError::new(
            code::NOTIFICATION,
            &format!("系统拒绝通知（{:08X}）", e.code().0 as u32),
        )
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_toast_says_where_it_goes_and_whether_it_is_heard() {
        let words = Words {
            title: "Codex 用不了：<Fixture> 服务出错".into(),
            machine: None,
            body: "a & b".into(),
        };
        let shown = |loudness| Shown {
            id: "fixture",
            words: &words,
            loudness,
            target: r#"{"page":"logs"}"#,
        };
        let heard = toast(&shown(Loudness::Sound));
        assert_eq!(
            heard,
            "<toast launch=\"{&quot;page&quot;:&quot;logs&quot;}\"><visual><binding template=\"ToastGeneric\"><text>Codex 用不了：&lt;Fixture&gt; 服务出错</text><text>a &amp; b</text></binding></visual></toast>"
        );
        for quiet in [Loudness::Banner, Loudness::Quiet] {
            assert!(toast(&shown(quiet)).contains("<audio silent=\"true\"/></toast>"));
        }
    }
}

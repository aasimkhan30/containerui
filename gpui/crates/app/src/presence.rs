//! Whether the screen can be seen at all: not while Windows is locked or the display is off.
//!
//! GPUI reports a window as visible in both cases, so without this the app would go on drawing for
//! nobody. macOS covers it with window visibility; Linux desktops don't report it.

use gpui_kit::*;

use crate::state::AppState;

/// Keeps [`AppState::set_away`] in step with the lock screen and the display.
pub fn watch(state: &Entity<AppState>, cx: &mut App) {
    #[cfg(windows)]
    windows::watch(state, cx);
    #[cfg(not(windows))]
    let _ = (state, cx);
}

/// What is known about the session, from the messages Windows sends.
#[cfg_attr(not(windows), allow(dead_code))]
#[derive(Clone, Copy, Debug, Default)]
struct Presence {
    locked: bool,
    display_off: bool,
}

#[cfg_attr(not(windows), allow(dead_code))]
impl Presence {
    fn away(self) -> bool {
        self.locked || self.display_off
    }
}

#[cfg(windows)]
mod windows {
    use std::cell::{Cell, RefCell};

    use futures::StreamExt;
    use futures::channel::mpsc::{self, UnboundedSender};
    use gpui_kit::{App, Entity};
    use windows_sys::Win32::Foundation::{HWND, LPARAM, LRESULT, WPARAM};
    use windows_sys::Win32::System::Power::{POWERBROADCAST_SETTING, RegisterPowerSettingNotification};
    use windows_sys::Win32::System::RemoteDesktop::*;
    use windows_sys::Win32::System::SystemServices::GUID_SESSION_DISPLAY_STATUS;
    use windows_sys::Win32::UI::WindowsAndMessaging::*;
    use windows_sys::core::GUID;

    use super::Presence;
    use crate::hidden_window;
    use crate::state::AppState;

    thread_local! {
        static PRESENCE: Cell<Presence> = const { Cell::new(Presence { locked: false, display_off: false }) };
        static AWAY: RefCell<Option<UnboundedSender<bool>>> = const { RefCell::new(None) };
    }

    pub fn watch(state: &Entity<AppState>, cx: &mut App) {
        let (tx, mut rx) = mpsc::unbounded();
        hidden_window::run("ContainerUIPresence", on_message, move |hwnd| {
            AWAY.set(Some(tx));
            unsafe { listen(hwnd) }
        });
        let state = state.downgrade();
        cx.spawn(async move |cx| {
            while let Some(away) = rx.next().await {
                if state.update(cx, |s, cx| s.set_away(away, cx)).is_err() {
                    break;
                }
            }
        })
        .detach();
    }

    unsafe fn listen(hwnd: HWND) {
        unsafe {
            if WTSRegisterSessionNotification(hwnd, NOTIFY_FOR_THIS_SESSION) == 0 {
                eprintln!("ContainerUI: can't tell when the screen is locked: {}", std::io::Error::last_os_error());
            }
            // Only changes are sent, so ask for the state now.
            if is_locked() {
                update(|p| p.locked = true);
            }
            // For the display, Windows sends the current state right away, then each change.
            if RegisterPowerSettingNotification(hwnd, &GUID_SESSION_DISPLAY_STATUS, DEVICE_NOTIFY_WINDOW_HANDLE) == 0 {
                eprintln!("ContainerUI: can't tell when the display is off: {}", std::io::Error::last_os_error());
            }
        }
    }

    fn is_locked() -> bool {
        unsafe {
            let (mut info, mut size) = (std::ptr::null_mut(), 0);
            if WTSQuerySessionInformationW(WTS_CURRENT_SERVER_HANDLE, WTS_CURRENT_SESSION, WTSSessionInfoEx, &mut info, &mut size) == 0 {
                return false;
            }
            let session = &*(info as *const WTSINFOEXW);
            let locked = session.Level == 1 && session.Data.WTSInfoExLevel1.SessionFlags as u32 == WTS_SESSIONSTATE_LOCK;
            WTSFreeMemory(info as _);
            locked
        }
    }

    unsafe extern "system" fn on_message(hwnd: HWND, msg: u32, wparam: WPARAM, lparam: LPARAM) -> LRESULT {
        match msg {
            WM_WTSSESSION_CHANGE => match wparam as u32 {
                WTS_SESSION_LOCK => update(|p| p.locked = true),
                WTS_SESSION_UNLOCK => update(|p| p.locked = false),
                _ => {}
            },
            WM_POWERBROADCAST if wparam as u32 == PBT_POWERSETTINGCHANGE && lparam != 0 => {
                let setting = unsafe { &*(lparam as *const POWERBROADCAST_SETTING) };
                if same(&setting.PowerSetting, &GUID_SESSION_DISPLAY_STATUS) {
                    // 0 is off, 1 on and 2 dimmed.
                    let off = setting.Data[0] == 0;
                    update(|p| p.display_off = off);
                }
                return 1;
            }
            _ => return unsafe { DefWindowProcW(hwnd, msg, wparam, lparam) },
        }
        0
    }

    fn update(change: impl FnOnce(&mut Presence)) {
        let before = PRESENCE.get();
        let mut now = before;
        change(&mut now);
        PRESENCE.set(now);
        if now.away() != before.away() {
            AWAY.with_borrow(|tx| {
                if let Some(tx) = tx {
                    let _ = tx.unbounded_send(now.away());
                }
            });
        }
    }

    fn same(a: &GUID, b: &GUID) -> bool {
        (a.data1, a.data2, a.data3, a.data4) == (b.data1, b.data2, b.data3, b.data4)
    }
}

#[cfg(test)]
mod tests {
    use super::Presence;

    #[test]
    fn unlocking_with_the_display_still_off_stays_away() {
        let mut p = Presence { locked: true, display_off: true };
        p.locked = false;
        assert!(p.away());
        p.display_off = false;
        assert!(!p.away());
    }
}

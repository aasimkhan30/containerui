//! One copy of ContainerUI at a time. Closing the window can leave the app running in the tray, so
//! opening it again from the app menu brings that copy's window back instead of starting another.
//!
//! On Linux the running copy owns a name on the session bus, and on Windows a named mutex. On macOS the
//! system already opens an app once.

use futures::channel::mpsc::UnboundedSender;

use crate::tray::Command;

pub enum Claim {
    /// This is the only copy. Keep the guard for as long as the app runs.
    First(Guard),
    /// Another copy is running, and was asked to show its window.
    Elsewhere,
}

pub struct Guard {
    #[cfg(target_os = "linux")]
    _bus: Option<zbus::blocking::Connection>,
    /// The mutex is there for as long as this is open.
    #[cfg(windows)]
    _mutex: Option<std::os::windows::io::OwnedHandle>,
}

/// Becomes the running copy, or hands over to the one already running. `commands` receives
/// [`Command::Open`] whenever a later launch hands over to this one.
#[cfg(target_os = "linux")]
pub use linux::claim;

#[cfg(windows)]
pub use windows::claim;

#[cfg(not(any(target_os = "linux", windows)))]
pub fn claim(_commands: UnboundedSender<Command>) -> Claim {
    Claim::First(Guard {})
}

#[cfg(windows)]
mod windows {
    use std::os::windows::io::{FromRawHandle, OwnedHandle};
    use std::time::Duration;

    use windows_sys::Win32::Foundation::{ERROR_ALREADY_EXISTS, GetLastError};
    use windows_sys::Win32::System::Threading::CreateMutexW;

    use super::{Claim, Command, Guard, UnboundedSender};
    use crate::hidden_window::wide;

    /// Later launches reach this one through the tray's hidden window, which has its own `commands`.
    pub fn claim(_commands: UnboundedSender<Command>) -> Claim {
        // A build from a cargo target folder gets a name of its own, so it runs next to an installed copy.
        let name = wide(if crate::login::is_dev_build() { "Local\\dev.containerui.App.Dev" } else { "Local\\dev.containerui.App" });
        let (mutex, taken) = unsafe {
            let mutex = CreateMutexW(std::ptr::null(), 0, name.as_ptr());
            let taken = GetLastError() == ERROR_ALREADY_EXISTS;
            ((!mutex.is_null()).then(|| OwnedHandle::from_raw_handle(mutex as _)), taken)
        };
        if taken {
            // The other copy may still be starting.
            for _ in 0..20 {
                if crate::tray::ask_to_open() {
                    return Claim::Elsewhere;
                }
                std::thread::sleep(Duration::from_millis(100));
            }
            eprintln!("ContainerUI: another copy is running but didn't answer");
        }
        Claim::First(Guard { _mutex: mutex })
    }
}

#[cfg(target_os = "linux")]
mod linux {
    use super::{Claim, Command, Guard, UnboundedSender};

    const INTERFACE: &str = "dev.containerui.App";
    const PATH: &str = "/dev/containerui/App";

    /// A build from a cargo target folder gets a name of its own, so it runs next to an installed copy.
    fn bus_name() -> &'static str {
        if crate::login::is_dev_build() { "dev.containerui.App.Dev" } else { "dev.containerui.App" }
    }

    struct Instance(UnboundedSender<Command>);

    #[zbus::interface(name = "dev.containerui.App")]
    impl Instance {
        /// Shows the window. A later launch calls this, then exits.
        fn activate(&self) {
            let _ = self.0.unbounded_send(Command::Open);
        }
    }

    pub fn claim(commands: UnboundedSender<Command>) -> Claim {
        let name = bus_name();
        let own = zbus::blocking::connection::Builder::session()
            .and_then(|b| b.name(name))
            // zbus lets a newcomer take a name over by default. The copy already running keeps it.
            .map(|b| b.allow_name_replacements(false).replace_existing_names(false))
            .and_then(|b| b.serve_at(PATH, Instance(commands)))
            .and_then(|b| b.build());
        match own {
            Ok(bus) => Claim::First(Guard { _bus: Some(bus) }),
            Err(zbus::Error::NameTaken) => match ask_to_show(name) {
                Ok(()) => Claim::Elsewhere,
                Err(e) => {
                    eprintln!("ContainerUI: another copy is running but didn't answer: {e}");
                    Claim::First(Guard { _bus: None })
                }
            },
            Err(e) => {
                eprintln!("ContainerUI: couldn't check for another running copy: {e}");
                Claim::First(Guard { _bus: None })
            }
        }
    }

    fn ask_to_show(name: &str) -> zbus::Result<()> {
        let bus = zbus::blocking::Connection::session()?;
        bus.call_method(Some(name), PATH, Some(INTERFACE), "Activate", &())?;
        Ok(())
    }
}

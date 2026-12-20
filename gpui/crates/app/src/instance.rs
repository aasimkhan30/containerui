//! One copy of ContainerUI at a time. Closing the window can leave the app running in the tray, so
//! opening it again from the app menu brings that copy's window back instead of starting another.
//!
//! On Linux the running copy owns a name on the session bus. Elsewhere every launch runs on its own.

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
}

/// Becomes the running copy, or hands over to the one already running. `commands` receives
/// [`Command::Open`] whenever a later launch hands over to this one.
#[cfg(target_os = "linux")]
pub use linux::claim;

#[cfg(not(target_os = "linux"))]
pub fn claim(_commands: UnboundedSender<Command>) -> Claim {
    Claim::First(Guard {})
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

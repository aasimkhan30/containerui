//! Starting ContainerUI when the user signs in (Run key on Windows, a login item on macOS, autostart on Linux).

use anyhow::{Result, anyhow};
use auto_launch::AutoLaunchBuilder;

fn launcher() -> Result<auto_launch::AutoLaunch> {
    let exe = std::env::current_exe()?;
    AutoLaunchBuilder::new()
        .set_app_name("ContainerUI")
        .set_app_path(&exe.to_string_lossy())
        .build()
        .map_err(|e| anyhow!("{e}"))
}

/// Whether this copy is a build from a cargo target folder, which shouldn't start at sign-in.
pub fn is_dev_build() -> bool {
    cfg!(debug_assertions) || std::env::current_exe().is_ok_and(|p| p.components().any(|c| c.as_os_str() == "target"))
}

pub fn set(enabled: bool) -> Result<()> {
    if is_dev_build() {
        return Ok(());
    }
    let l = launcher()?;
    if enabled { l.enable() } else { l.disable() }.map_err(|e| anyhow!("{e}"))
}

/// Points the sign-in entry at this copy when the setting is on, so an update or a move keeps it working.
pub fn refresh(enabled: bool) {
    if enabled && !is_dev_build() {
        let _ = set(true);
    }
}

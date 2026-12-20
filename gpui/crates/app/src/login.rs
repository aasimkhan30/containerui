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

pub fn set(enabled: bool) -> Result<()> {
    // Debug builds never register themselves.
    if cfg!(debug_assertions) {
        return Ok(());
    }
    let l = launcher()?;
    if enabled { l.enable() } else { l.disable() }.map_err(|e| anyhow!("{e}"))
}

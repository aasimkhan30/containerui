//! The icons the app draws: GPUI Kit's default set, the extra Lucide icons the screens use, and a few of its own.

use std::borrow::Cow;

use gpui_kit::assets::{Assets, icon_assets};
use gpui_kit::{AssetSource, Result, SharedString};

icon_assets!(ExtraIcons, [
    Box, Container, CornerLeftUp, Database, Download, Layers, ScrollText, Trash, Upload, X,
]);

/// The sidebar's Networks item.
pub const NETWORKS: &str = "containerui/networks.svg";

/// Lucide draws with a 2-unit line on a 24-unit grid, which is heavy at 16 px. 1.25 comes out a
/// little under one pixel, as light as VS Code's icons.
const STROKE_WIDTH: &str = "stroke-width=\"1.25\"";

fn thinner(path: &str, svg: Cow<'static, [u8]>) -> Cow<'static, [u8]> {
    if !path.ends_with(".svg") {
        return svg;
    }
    match std::str::from_utf8(&svg) {
        Ok(text) if text.contains("stroke-width=\"2\"") => Cow::Owned(text.replace("stroke-width=\"2\"", STROKE_WIDTH).into_bytes()),
        _ => svg,
    }
}

pub struct AppAssets;

impl AssetSource for AppAssets {
    fn load(&self, path: &str) -> Result<Option<Cow<'static, [u8]>>> {
        if path == NETWORKS {
            return Ok(Some(Cow::Borrowed(include_bytes!("../assets/networks.svg"))));
        }
        let data = match ExtraIcons.load(path) {
            Ok(Some(data)) => Some(data),
            _ => Assets.load(path)?,
        };
        Ok(data.map(|svg| thinner(path, svg)))
    }

    fn list(&self, path: &str) -> Result<Vec<SharedString>> {
        let mut all = Assets.list(path)?;
        all.extend(ExtraIcons.list(path).unwrap_or_default());
        Ok(all)
    }
}

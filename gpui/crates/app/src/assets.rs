//! The icons the app draws: GPUI Kit's default set, the extra Lucide icons the screens use, and a few of its own.

use std::borrow::Cow;

use gpui_kit::assets::{Assets, icon_assets};
use gpui_kit::{AssetSource, Result, SharedString};

icon_assets!(ExtraIcons, [
    ArrowDownToLine, BellDot, Box, Boxes, CircleCheck, CircleX, Clock, Container, CornerLeftUp, Database, Download, FileCog, Layers,
    ListChecks, ListCollapse, ListX, RotateCcw, ScrollText, Server, SlidersHorizontal, Trash, TriangleAlert, Upload, X,
]);

/// The title bar's sidebar toggle, drawn the way VS Code draws its own.
pub const SIDEBAR_SHOWN: &str = "containerui/sidebar-shown.svg";
pub const SIDEBAR_HIDDEN: &str = "containerui/sidebar-hidden.svg";
/// The rail's Networks and Engines items, and one network in the tree.
pub const NETWORKS: &str = "containerui/networks.svg";
pub const ENGINE: &str = "containerui/engine.svg";
pub const NETWORK: &str = "containerui/network.svg";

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
        match path {
            SIDEBAR_SHOWN => return Ok(Some(Cow::Borrowed(include_bytes!("../assets/sidebar-shown.svg")))),
            SIDEBAR_HIDDEN => return Ok(Some(Cow::Borrowed(include_bytes!("../assets/sidebar-hidden.svg")))),
            NETWORKS => return Ok(Some(Cow::Borrowed(include_bytes!("../assets/networks.svg")))),
            ENGINE => return Ok(Some(Cow::Borrowed(include_bytes!("../assets/engine.svg")))),
            NETWORK => return Ok(Some(Cow::Borrowed(include_bytes!("../assets/network.svg")))),
            _ => {}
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

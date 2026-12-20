//! The icons the app draws: GPUI Kit's default set plus the extra Lucide icons the screens use.

use std::borrow::Cow;

use gpui_kit::assets::{Assets, icon_assets};
use gpui_kit::{AssetSource, Result, SharedString};

icon_assets!(ExtraIcons, [
    ArrowDownToLine, BellDot, Box, Boxes, Clock, Container, CornerLeftUp, Database, Download, FileCog, Layers,
    ListCollapse, RotateCcw, ScrollText, Server, SlidersHorizontal, Trash, Upload, X,
]);

pub struct AppAssets;

impl AssetSource for AppAssets {
    fn load(&self, path: &str) -> Result<Option<Cow<'static, [u8]>>> {
        match ExtraIcons.load(path) {
            Ok(Some(data)) => Ok(Some(data)),
            _ => Assets.load(path),
        }
    }

    fn list(&self, path: &str) -> Result<Vec<SharedString>> {
        let mut all = Assets.list(path)?;
        all.extend(ExtraIcons.list(path).unwrap_or_default());
        Ok(all)
    }
}

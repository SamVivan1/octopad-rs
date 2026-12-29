//! The icons the window draws beyond the ones the kit's own widgets need.

use std::borrow::Cow;

use gpui_kit::assets::{Assets, icon_assets};
use gpui_kit::*;

// Only these are built in; an icon that is missing here is drawn as nothing.
icon_assets!(
    Extra,
    [
        AppWindow,
        ArrowLeftRight,
        BookOpen,
        Camera,
        Check,
        CircleAlert,
        CircleQuestionMark,
        ClipboardPaste,
        Globe,
        House,
        Keyboard,
        Layers,
        Lightbulb,
        Lock,
        Mic,
        MicOff,
        Monitor,
        MonitorSmartphone,
        Moon,
        MousePointerClick,
        Music,
        Play,
        Plug,
        Plus,
        Power,
        RefreshCw,
        Send,
        SkipBack,
        SkipForward,
        Sparkles,
        SquareTerminal,
        Sun,
        SunMedium,
        Timer,
        Type,
        Volume1,
        Volume2,
        VolumeX,
        Webhook,
        X,
        Zap,
    ]
);

/// The kit's icons and ours.
pub(crate) struct AppAssets;

impl AssetSource for AppAssets {
    fn load(&self, path: &str) -> Result<Option<Cow<'static, [u8]>>> {
        match Extra.load(path)? {
            Some(icon) => Ok(Some(icon)),
            None => Assets.load(path),
        }
    }

    fn list(&self, path: &str) -> Result<Vec<SharedString>> {
        let mut names = Assets.list(path)?;
        names.extend(Extra.list(path)?);
        Ok(names)
    }
}

#[cfg(test)]
mod tests {
    use gpui_kit::assets::IconName;

    use super::*;

    // `use super::*` brings in gpui's own `test` attribute; ask for std's.
    #[::core::prelude::v1::test]
    fn every_icon_the_window_uses_is_built_in() {
        let kinds = octopad_core::Action::KINDS
            .iter()
            .map(|(kind, _)| crate::kinds::kind_icon(kind));
        let hud_icons = crate::hud::HudIcon::ALL
            .iter()
            .filter_map(|icon| icon.icon_name());
        for icon in kinds.chain(hud_icons).chain([
            IconName::ArrowLeftRight,
            IconName::BookOpen,
            IconName::Check,
            IconName::CircleQuestionMark,
            IconName::Lightbulb,
            IconName::Moon,
            IconName::MousePointerClick,
            IconName::Play,
            IconName::Plug,
            IconName::Plus,
            IconName::RefreshCw,
            IconName::Sparkles,
            IconName::Sun,
            IconName::X,
        ]) {
            let path = icon.path();
            assert!(
                matches!(AppAssets.load(&path), Ok(Some(_))),
                "{path} is not built in"
            );
        }
    }
}

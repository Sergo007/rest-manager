//! What the binary carries: the icons (Lucide, ISC License) and the fonts.

use gpui::{AssetSource, Result, SharedString};
use std::borrow::Cow;

macro_rules! icons {
    ($($name:literal),* $(,)?) => {
        const ICONS: &[(&str, &[u8])] = &[
            $((concat!("icons/", $name, ".svg"), include_bytes!(concat!("../assets/icons/", $name, ".svg")))),*
        ];
    };
}

icons!(
    "activity", "alert", "building", "check", "chevron-down", "chevron-left", "chevron-right", "clipboard", "clock",
    "cloud", "code", "command", "copy", "download", "external", "eye", "file-text", "filter", "flask", "history",
    "hourglass", "info", "link", "list", "minus", "moon", "pause", "pencil", "play", "plus", "radio", "refresh",
    "route", "search", "send", "server", "sidebar", "sort-up", "stop", "sun", "trash", "unfold", "user", "user-x",
    "users", "x", "folder", "folder-open", "save", "terminal", "globe", "box", "more", "upload", "braces", "lock",
);

pub struct Assets;

impl AssetSource for Assets {
    fn load(&self, path: &str) -> Result<Option<Cow<'static, [u8]>>> {
        Ok(ICONS.iter().find(|(name, _)| *name == path).map(|(_, bytes)| Cow::Borrowed(*bytes)))
    }

    fn list(&self, path: &str) -> Result<Vec<SharedString>> {
        Ok(ICONS.iter().filter(|(name, _)| name.starts_with(path)).map(|(name, _)| (*name).into()).collect())
    }
}

/// The bundled fonts: IBM Plex Sans and Lilex, as Zed ships them (SIL Open Font License).
pub fn fonts() -> Vec<Cow<'static, [u8]>> {
    vec![
        Cow::Borrowed(include_bytes!("../assets/fonts/ibm-plex-sans-IBMPlexSans-Regular.ttf").as_slice()),
        Cow::Borrowed(include_bytes!("../assets/fonts/ibm-plex-sans-IBMPlexSans-Italic.ttf").as_slice()),
        Cow::Borrowed(include_bytes!("../assets/fonts/ibm-plex-sans-IBMPlexSans-SemiBold.ttf").as_slice()),
        Cow::Borrowed(include_bytes!("../assets/fonts/lilex-Lilex-Regular.ttf").as_slice()),
        Cow::Borrowed(include_bytes!("../assets/fonts/lilex-Lilex-Bold.ttf").as_slice()),
    ]
}

//! The look: Zed's One Dark and One Light, with its type (IBM Plex Sans for the interface, Lilex
//! for ids and code) and its sizes (dense rows, thin borders, 4 px corners).

// Shared with trnzt-admin as it is: not every part is used here.
#![allow(dead_code)]

use gpui::{Hsla, WindowAppearance, rgb, rgba};

/// The interface font, bundled (`assets/fonts`, SIL Open Font License).
pub const FONT: &str = "IBM Plex Sans";
/// The monospace font for ids, paths and JSON, bundled.
pub const MONO: &str = "Lilex";

/// Text sizes, as Zed's interface uses them.
pub const TEXT: f32 = 13.;
pub const SMALL: f32 = 12.;
pub const TINY: f32 = 11.;
pub const HEADLINE: f32 = 15.;

pub const RADIUS: f32 = 4.;
pub const RADIUS_LARGE: f32 = 8.;
/// The title bar, the tab bar, the status bar.
pub const TITLEBAR: f32 = 34.;
pub const TABBAR: f32 = 32.;
pub const STATUSBAR: f32 = 26.;
pub const SIDEBAR: f32 = 252.;
/// Buttons and fields.
pub const CONTROL: f32 = 26.;
/// A table row; one with a second line.
pub const ROW: f32 = 28.;
pub const ROW_TALL: f32 = 44.;

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Theme {
    pub dark: bool,
    /// The window: title bar and status bar.
    pub background: Hsla,
    /// Panels: the sidebar, the tab bar, dialogs.
    pub surface: Hsla,
    /// Where the content is: the active tab and its page.
    pub editor: Hsla,
    pub border: Hsla,
    /// The quieter border between rows and inside panels.
    pub border_variant: Hsla,
    pub border_focused: Hsla,
    /// Buttons and fields at rest, hovered, pressed or selected.
    pub element: Hsla,
    pub element_hover: Hsla,
    pub element_selected: Hsla,
    pub text: Hsla,
    pub muted: Hsla,
    pub placeholder: Hsla,
    pub accent: Hsla,
    /// Text on an accent-filled button.
    pub on_accent: Hsla,
    pub selection: Hsla,
    pub error: Hsla,
    pub error_background: Hsla,
    pub warning: Hsla,
    pub warning_background: Hsla,
    pub success: Hsla,
    pub success_background: Hsla,
    pub info_background: Hsla,
    pub scrollbar_thumb: Hsla,
    /// The dimming behind a dialog.
    pub scrim: Hsla,
}

fn c(hex: u32) -> Hsla {
    rgb(hex).into()
}

fn ca(hex: u32) -> Hsla {
    rgba(hex).into()
}

impl Theme {
    /// Zed's One Dark.
    pub fn dark() -> Self {
        Theme {
            dark: true,
            background: c(0x3b414d),
            surface: c(0x2f343e),
            editor: c(0x282c33),
            border: c(0x464b57),
            border_variant: c(0x363c46),
            border_focused: c(0x47679e),
            element: c(0x2e343e),
            element_hover: c(0x363c46),
            element_selected: c(0x454a56),
            text: c(0xdce0e5),
            muted: c(0xa9afbc),
            placeholder: c(0x878a98),
            accent: c(0x74ade8),
            on_accent: c(0x1b1f27),
            selection: ca(0x74ade83d),
            error: c(0xd07277),
            error_background: ca(0xd0727726),
            warning: c(0xdec184),
            warning_background: ca(0xdec18426),
            success: c(0xa1c181),
            success_background: ca(0xa1c18126),
            info_background: ca(0x74ade826),
            scrollbar_thumb: ca(0xc8ccd44c),
            scrim: ca(0x00000080),
        }
    }

    /// Zed's One Light.
    pub fn light() -> Self {
        Theme {
            dark: false,
            background: c(0xdcdcdd),
            surface: c(0xebebec),
            editor: c(0xfafafa),
            border: c(0xc9c9ca),
            border_variant: c(0xdfdfe0),
            border_focused: c(0x7d82e8),
            element: c(0xebebec),
            element_hover: c(0xdfdfe0),
            element_selected: c(0xcacaca),
            text: c(0x242529),
            muted: c(0x58585a),
            placeholder: c(0x7e8086),
            accent: c(0x5c78e2),
            on_accent: c(0xffffff),
            selection: ca(0x5c78e23d),
            error: c(0xd36151),
            error_background: ca(0xd3615126),
            warning: c(0x9a7b12),
            warning_background: ca(0xdec18440),
            success: c(0x4f8a44),
            success_background: ca(0x669f5926),
            info_background: ca(0x5c78e226),
            scrollbar_thumb: ca(0x3839434c),
            scrim: ca(0x00000059),
        }
    }

    pub fn of(choice: Appearance, system: WindowAppearance) -> Self {
        let dark = match choice {
            Appearance::Dark => true,
            Appearance::Light => false,
            Appearance::System => matches!(system, WindowAppearance::Dark | WindowAppearance::VibrantDark),
        };
        if dark { Theme::dark() } else { Theme::light() }
    }
}

/// The person's choice of look.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Default, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Appearance {
    #[default]
    System,
    Dark,
    Light,
}

impl Appearance {
    /// The next one: the status bar's button cycles through them.
    pub fn next(self) -> Self {
        match self {
            Appearance::System => Appearance::Dark,
            Appearance::Dark => Appearance::Light,
            Appearance::Light => Appearance::System,
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            Appearance::System => "System theme",
            Appearance::Dark => "One Dark",
            Appearance::Light => "One Light",
        }
    }
}

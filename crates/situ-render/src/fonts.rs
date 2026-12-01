//! Fonts, loaded once and shared by layout and painting.
//!
//! EuroScope and its plug-ins draw with GDI. A GDI font is asked for by cell
//! height (`lfHeight`), and its glyph advances are whole pixels. Both rules
//! are reproduced here so text lines up the way it does in EuroScope.
//!
//! The faces come from the user's system when present: the "EuroScope" font
//! installed with EuroScope, and Segoe UI. Without them the bundled DejaVu
//! Sans Mono stands in, silently. Setting `SITUSCOPE_BUNDLED_FONTS` forces
//! the bundled font, for tests that compare pixels.

use std::path::PathBuf;
use std::sync::OnceLock;

static FALLBACK: &[u8] = include_bytes!("../assets/DejaVuSansMono.ttf");

/// Which typeface to draw with.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Face {
    /// The font installed by EuroScope; tags, lists, chat.
    EuroScope,
    /// The EuroScope font emboldened the way GDI synthesises bold: each glyph
    /// painted twice, one pixel apart, one pixel wider.
    EuroScopeBold,
    /// Segoe UI regular; VATCANSitu entry fields, popup menus, windows.
    Segoe,
    /// Segoe UI bold; VATCANSitu menu bar buttons.
    SegoeBold,
}

/// A font's parsed metrics and its file contents, for the hinting
/// rasteriser.
pub struct LoadedFont {
    pub metrics: fontdue::Font,
    pub data: &'static [u8],
}

pub struct Fonts {
    euroscope: LoadedFont,
    segoe: LoadedFont,
    segoe_bold: LoadedFont,
}

/// The process-wide fonts.
pub fn fonts() -> &'static Fonts {
    static FONTS: OnceLock<Fonts> = OnceLock::new();
    FONTS.get_or_init(Fonts::load)
}

impl Fonts {
    fn load() -> Self {
        let fallback = || parse(FALLBACK).expect("bundled font is valid");
        // Loaded once for the whole run, so leaking is fine.
        let parse = |bytes: Vec<u8>| parse(Box::leak(bytes.into_boxed_slice()));
        // Tests that compare pixels must not depend on what is installed.
        let system = std::env::var_os("SITUSCOPE_BUNDLED_FONTS").is_none();
        let find = |names: &[&str]| {
            if !system {
                return None;
            }
            names
                .iter()
                .flat_map(|name| font_dirs().into_iter().map(move |d| d.join(name)))
                .find_map(|path| parse(std::fs::read(path).ok()?))
        };
        Self {
            euroscope: find(&["EuroScope.ttf", "euroscope.ttf"]).unwrap_or_else(fallback),
            segoe: find(&["segoeui.ttf", "Segoe UI.ttf"]).unwrap_or_else(fallback),
            segoe_bold: find(&["segoeuib.ttf", "Segoe UI Bold.ttf"]).unwrap_or_else(fallback),
        }
    }

    pub fn loaded(&self, face: Face) -> &LoadedFont {
        match face {
            Face::EuroScope | Face::EuroScopeBold => &self.euroscope,
            Face::Segoe => &self.segoe,
            Face::SegoeBold => &self.segoe_bold,
        }
    }

    pub fn font(&self, face: Face) -> &fontdue::Font {
        &self.loaded(face).metrics
    }

    /// The em size in pixels that gives a GDI cell of `cell` pixels. GDI
    /// renders at a whole number of pixels per em.
    pub fn em(&self, face: Face, cell: f32) -> f32 {
        match self.font(face).horizontal_line_metrics(1.0) {
            Some(m) if m.ascent - m.descent > 0.0 => {
                (cell / (m.ascent - m.descent)).round().max(1.0)
            }
            _ => cell,
        }
    }

    /// Distance from the top of the cell to the baseline, in whole pixels.
    pub fn ascent(&self, face: Face, cell: f32) -> f32 {
        let em = self.em(face, cell);
        self.font(face)
            .horizontal_line_metrics(em)
            .map_or(cell * 0.8, |m| m.ascent.round())
    }

    /// Whole-pixel advance of one character.
    pub fn advance(&self, face: Face, cell: f32, c: char) -> f32 {
        let em = self.em(face, cell);
        let bold = if face == Face::EuroScopeBold {
            1.0
        } else {
            0.0
        };
        let advance = self.font(face).metrics(c, em).advance_width;
        // The EuroScope font's hinting widens its characters to the next
        // whole pixel: at 14 px it is 12 per em, 7.2 px wide unhinted, and
        // 8 px apart on screen (measured in EuroScope's lists).
        let advance = match face {
            Face::EuroScope | Face::EuroScopeBold => advance.ceil(),
            _ => advance.round(),
        };
        advance + bold
    }

    /// Width of `text`, like GDI's `DT_CALCRECT`.
    pub fn width(&self, face: Face, cell: f32, text: &str) -> f32 {
        text.chars().map(|c| self.advance(face, cell, c)).sum()
    }
}

fn parse(bytes: &'static [u8]) -> Option<LoadedFont> {
    let metrics = fontdue::Font::from_bytes(bytes, fontdue::FontSettings::default()).ok()?;
    Some(LoadedFont {
        metrics,
        data: bytes,
    })
}

/// Where installed fonts live on each platform.
fn font_dirs() -> Vec<PathBuf> {
    let mut dirs = Vec::new();
    let env = |k: &str| std::env::var_os(k).map(PathBuf::from);
    if let Some(windir) = env("WINDIR") {
        dirs.push(windir.join("Fonts"));
    }
    if let Some(local) = env("LOCALAPPDATA") {
        dirs.push(local.join("Microsoft").join("Windows").join("Fonts"));
    }
    if let Some(home) = env("HOME") {
        dirs.push(home.join("Library/Fonts"));
        dirs.push(home.join(".local/share/fonts"));
        dirs.push(home.join(".fonts"));
    }
    dirs.push(PathBuf::from("/Library/Fonts"));
    dirs.push(PathBuf::from("/usr/share/fonts/truetype"));
    dirs.push(PathBuf::from("/usr/local/share/fonts"));
    dirs
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn whole_pixel_advances() {
        let f = fonts();
        for face in [Face::EuroScope, Face::Segoe, Face::SegoeBold] {
            let a = f.advance(face, 14.0, 'A');
            assert!(a >= 4.0 && a.fract() == 0.0, "{face:?} {a}");
            assert_eq!(f.width(face, 14.0, "AA"), 2.0 * a);
            let asc = f.ascent(face, 14.0);
            assert!((8.0..14.0).contains(&asc), "{face:?} ascent {asc}");
        }
    }
}

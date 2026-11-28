//! Reader for EuroScope symbology settings: the colour of each kind of map
//! element. Symbol shapes and text sizes in the file are not used yet.

use std::collections::HashMap;
use std::path::Path;

use crate::sector::Rgb;
use crate::text::decode;

#[derive(Debug, Clone, Default, PartialEq)]
pub struct Symbology {
    colors: HashMap<(String, String), Rgb>,
}

impl Symbology {
    pub fn load(path: &Path) -> std::io::Result<Self> {
        Ok(Self::parse(&decode(&std::fs::read(path)?)))
    }

    pub fn parse(text: &str) -> Self {
        let mut out = Symbology::default();
        for line in text.lines() {
            // Group:Item:Colour:Size:..., colour as a decimal COLORREF.
            let mut it = line.trim().split(':');
            let (Some(group), Some(item), Some(color)) = (it.next(), it.next(), it.next()) else {
                continue;
            };
            if group.starts_with("SYMBOL") {
                continue;
            }
            if let Ok(v) = color.trim().parse::<u32>() {
                out.colors.insert(
                    (group.to_ascii_lowercase(), item.to_ascii_lowercase()),
                    [
                        (v & 0xff) as u8,
                        ((v >> 8) & 0xff) as u8,
                        ((v >> 16) & 0xff) as u8,
                    ],
                );
            }
        }
        out
    }

    /// Colour of e.g. `("Fixes", "name")`; names are not case sensitive.
    pub fn color(&self, group: &str, item: &str) -> Option<Rgb> {
        self.colors
            .get(&(group.to_ascii_lowercase(), item.to_ascii_lowercase()))
            .copied()
    }

    pub fn is_empty(&self) -> bool {
        self.colors.is_empty()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn colors() {
        let s = Symbology::parse(
            "SYMBOLOGY\nSYMBOLSIZE\n\
             Fixes:symbol:6391851:1.0:0:0:7\n\
             Runways:extended centerline:3158064:3.5:2:0:7\n\
             SYMBOL:0\nSYMBOLITEM:MOVETO -1 -2\nm_ClipArea:7\nEND\n",
        );
        assert_eq!(s.color("fixes", "Symbol"), Some([43, 136, 97]));
        assert_eq!(
            s.color("Runways", "extended centerline"),
            Some([48, 48, 48])
        );
        assert_eq!(s.color("Fixes", "name"), None);
        assert_eq!(s.color("SYMBOL", "0"), None);
    }
}

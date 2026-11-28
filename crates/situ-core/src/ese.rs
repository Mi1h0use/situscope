//! Reader for EuroScope sector extension files (`.ese`).
//!
//! Only the `[FREETEXT]` section is read so far: the labels a display can
//! place on the map, such as gate numbers and taxiway names.

use std::path::Path;

use crate::geo::LatLon;
use crate::sector::{parse_lat, parse_lon};
use crate::text::decode;

#[derive(Debug, Clone, PartialEq)]
pub struct FreeText {
    pub group: String,
    pub text: String,
    pub pos: LatLon,
}

#[derive(Debug, Clone, Default, PartialEq)]
pub struct EseData {
    pub free_text: Vec<FreeText>,
}

impl EseData {
    pub fn load(path: &Path) -> std::io::Result<Self> {
        Ok(Self::parse(&decode(&std::fs::read(path)?)))
    }

    pub fn parse(text: &str) -> Self {
        let mut out = EseData::default();
        let mut in_free_text = false;
        for line in text.lines() {
            let line = line.trim();
            if line.is_empty() || line.starts_with(';') {
                continue;
            }
            if line.starts_with('[') {
                in_free_text = line.eq_ignore_ascii_case("[FREETEXT]");
                continue;
            }
            if !in_free_text {
                continue;
            }
            // LAT:LON:GROUP:TEXT, where the text may contain colons.
            let mut it = line.splitn(4, ':');
            let (Some(lat), Some(lon), Some(group), Some(text)) =
                (it.next(), it.next(), it.next(), it.next())
            else {
                continue;
            };
            if let (Some(lat), Some(lon)) = (parse_lat(lat), parse_lon(lon)) {
                out.free_text.push(FreeText {
                    group: group.to_owned(),
                    text: text.to_owned(),
                    pos: LatLon::new(lat, lon),
                });
            }
        }
        out
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn free_text() {
        let ese = EseData::parse(
            "[POSITIONS]\nN045.00.00.000:W073.00.00.000:not:free text\n\
             [FREETEXT]\n; gates\n\
             N045.28.00.000:W073.45.00.000:CYUL gates:11B\n\
             N045.30.00.000:W073.30.00.000:CYUL MVA:41<37:x\n\
             broken\n\
             [SIDSSTARS]\nSID:CYUL:06L:X:Y\n",
        );
        assert_eq!(ese.free_text.len(), 2);
        assert_eq!(ese.free_text[0].group, "CYUL gates");
        assert_eq!(ese.free_text[0].text, "11B");
        assert_eq!(ese.free_text[1].text, "41<37:x");
        assert_eq!(ese.free_text[1].pos, LatLon::new(45.5, -73.5));
    }
}

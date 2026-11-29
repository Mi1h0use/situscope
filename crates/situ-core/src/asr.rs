//! Reader for EuroScope display definitions (`.asr`).
//!
//! An `.asr` file says which sector file elements a display shows, where it
//! opens, how it is rotated and which altitudes it filters out.

use std::collections::{HashMap, HashSet};
use std::path::Path;

use crate::geo::LatLon;
use crate::text::decode;

/// Sector element types as the `.asr` format names them.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Element {
    Airport,
    Fix,
    Vor,
    Ndb,
    Runway,
    Sid,
    Star,
    Artcc,
    ArtccHigh,
    ArtccLow,
    Geo,
    Region,
    FreeText,
    HighAirway,
    LowAirway,
}

impl Element {
    fn from_key(key: &str) -> Option<Self> {
        Some(match key {
            "Airports" => Self::Airport,
            "Fixes" => Self::Fix,
            "VORs" => Self::Vor,
            "NDBs" => Self::Ndb,
            "Runways" => Self::Runway,
            "Sids" => Self::Sid,
            "Stars" => Self::Star,
            "ARTCC boundary" => Self::Artcc,
            "ARTCC high boundary" => Self::ArtccHigh,
            "ARTCC low boundary" => Self::ArtccLow,
            "Geo" => Self::Geo,
            "Regions" => Self::Region,
            "Free Text" => Self::FreeText,
            "High airways" => Self::HighAirway,
            "Low airways" => Self::LowAirway,
            _ => return None,
        })
    }
}

#[derive(Debug, Clone, Default, PartialEq)]
pub struct Asr {
    /// `DisplayTypeName`, e.g. `Standard ES radar screen`.
    pub display_type: String,
    pub tag_family: String,
    /// Targets below this altitude are hidden; 0 for no limit.
    pub below_ft: i32,
    /// Targets above this altitude are hidden; 0 for no limit.
    pub above_ft: i32,
    pub history_dots: u32,
    /// Leader line length (`LEADER`), in the unit the display chose.
    pub leader: i32,
    /// Clockwise rotation of the map, in degrees.
    pub rotation_deg: f64,
    /// South-west and north-east corners of the area shown on opening.
    pub window_area: Option<(LatLon, LatLon)>,
    /// `PLUGIN:<plugin>:<key>:<value>` lines, keyed by plugin then key.
    pub plugin: HashMap<(String, String), String>,
    elements: HashSet<(Element, String, String)>,
}

impl Asr {
    pub fn load(path: &Path) -> std::io::Result<Self> {
        Ok(Self::parse(&decode(&std::fs::read(path)?)))
    }

    pub fn parse(text: &str) -> Self {
        let mut out = Asr::default();
        for line in text.lines() {
            let Some((key, rest)) = line.split_once(':') else {
                continue;
            };
            if let Some(element) = Element::from_key(key) {
                // The name may itself contain colons; the component is last.
                let (name, component) = rest.rsplit_once(':').unwrap_or((rest, ""));
                // A few files carry a doubled trailing colon.
                let name = name.trim_end_matches(':');
                out.elements
                    .insert((element, name.to_ascii_uppercase(), component.to_owned()));
                continue;
            }
            match key {
                "DisplayTypeName" => out.display_type = rest.to_owned(),
                "TAGFAMILY" => out.tag_family = rest.to_owned(),
                "BELOW" => out.below_ft = rest.trim().parse().unwrap_or(0),
                "ABOVE" => out.above_ft = rest.trim().parse().unwrap_or(0),
                "HISTORY_DOTS" => out.history_dots = rest.trim().parse().unwrap_or(0),
                "LEADER" => out.leader = rest.trim().parse().unwrap_or(0),
                "DisplayRotation" => out.rotation_deg = rest.trim().parse().unwrap_or(0.0),
                "WINDOWAREA" => {
                    let v: Vec<f64> = rest
                        .split(':')
                        .filter_map(|p| p.trim().parse().ok())
                        .collect();
                    if let [lat1, lon1, lat2, lon2] = v[..] {
                        out.window_area = Some((LatLon::new(lat1, lon1), LatLon::new(lat2, lon2)));
                    }
                }
                "PLUGIN" => {
                    let mut it = rest.splitn(3, ':');
                    if let (Some(plugin), Some(key), Some(value)) =
                        (it.next(), it.next(), it.next())
                    {
                        out.plugin
                            .insert((plugin.to_owned(), key.to_owned()), value.to_owned());
                    }
                }
                _ => {}
            }
        }
        out
    }

    /// Whether `component` of the named element is switched on. Line and
    /// group elements use an empty component.
    pub fn shows(&self, element: Element, name: &str, component: &str) -> bool {
        self.elements
            .contains(&(element, name.to_ascii_uppercase(), component.to_owned()))
    }

    pub fn element_count(&self) -> usize {
        self.elements.len()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn settings_and_elements() {
        let asr = Asr::parse(
            "DisplayTypeName:Standard ES radar screen\r\n\
             ARTCC low boundary:BW_BTV_TCU::\r\n\
             Fixes:VOLAX:name\r\n\
             Fixes:VOLAX:symbol\r\n\
             Free Text:CYUL FBO\\SHELL/INNOTECH:freetext\r\n\
             Geo:CYUL Centerlines:\r\n\
             Regions:CYUL GND:polygon\r\n\
             Runways:CYUL 06L-24R:extended centerline 1 left ticks\r\n\
             BELOW:500\r\nABOVE:28000\r\nHISTORY_DOTS:5\r\n\
             DisplayRotation:15.50000\r\nTAGFAMILY:CSiT\r\n\
             WINDOWAREA:44.5:-76.0:46.5:-71.5\r\n\
             PLUGIN:VATCANSitu:DisplayTypeName:IFR\r\n",
        );
        assert_eq!(asr.display_type, "Standard ES radar screen");
        assert_eq!(
            (asr.below_ft, asr.above_ft, asr.history_dots),
            (500, 28000, 5)
        );
        assert_eq!(asr.rotation_deg, 15.5);
        assert_eq!(asr.tag_family, "CSiT");
        assert_eq!(
            asr.window_area,
            Some((LatLon::new(44.5, -76.0), LatLon::new(46.5, -71.5)))
        );
        assert_eq!(
            asr.plugin[&("VATCANSitu".to_owned(), "DisplayTypeName".to_owned())],
            "IFR"
        );

        assert!(asr.shows(Element::Fix, "volax", "name"));
        assert!(!asr.shows(Element::Fix, "VOLAX", "frequency"));
        assert!(asr.shows(Element::ArtccLow, "BW_BTV_TCU", ""));
        assert!(asr.shows(Element::Geo, "CYUL Centerlines", ""));
        assert!(asr.shows(Element::Region, "CYUL GND", "polygon"));
        assert!(asr.shows(Element::FreeText, "CYUL FBO\\SHELL/INNOTECH", "freetext"));
        assert!(asr.shows(
            Element::Runway,
            "CYUL 06L-24R",
            "extended centerline 1 left ticks"
        ));
        assert_eq!(asr.element_count(), 7);
    }
}

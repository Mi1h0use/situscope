//! Reader for EuroScope sector extension files (`.ese`).
//!
//! Read so far: `[FREETEXT]`, the labels a display can place on the map
//! such as gate numbers and taxiway names, and `[SIDSSTARS]`, the
//! procedures each runway offers.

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

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ProcedureKind {
    Sid,
    Star,
}

/// A SID or STAR for one runway of an airport.
#[derive(Debug, Clone, PartialEq)]
pub struct Procedure {
    pub kind: ProcedureKind,
    pub airport: String,
    pub runway: String,
    pub name: String,
    /// The fixes it goes through, in order.
    pub route: Vec<String>,
}

#[derive(Debug, Clone, Default, PartialEq)]
pub struct EseData {
    pub free_text: Vec<FreeText>,
    pub procedures: Vec<Procedure>,
}

impl EseData {
    /// SIDs or STARs of `airport`, for `runway` when it is not empty, in
    /// file order without repeats.
    pub fn procedures(&self, kind: ProcedureKind, airport: &str, runway: &str) -> Vec<&str> {
        let mut names: Vec<&str> = Vec::new();
        for p in &self.procedures {
            if p.kind == kind
                && p.airport == airport
                && (runway.is_empty() || p.runway == runway)
                && !names.contains(&p.name.as_str())
            {
                names.push(&p.name);
            }
        }
        names
    }
}

impl EseData {
    pub fn load(path: &Path) -> std::io::Result<Self> {
        Ok(Self::parse(&decode(&std::fs::read(path)?)))
    }

    pub fn parse(text: &str) -> Self {
        let mut out = EseData::default();
        let mut in_free_text = false;
        let mut in_procedures = false;
        for line in text.lines() {
            let line = line.trim();
            if line.is_empty() || line.starts_with(';') {
                continue;
            }
            if line.starts_with('[') {
                in_free_text = line.eq_ignore_ascii_case("[FREETEXT]");
                in_procedures = line.eq_ignore_ascii_case("[SIDSSTARS]");
                continue;
            }
            if in_procedures {
                // SID|STAR:AIRPORT:RUNWAY:NAME:FIX FIX ...
                let fields: Vec<&str> = line.splitn(5, ':').map(str::trim).collect();
                let kind = match fields.first().map(|k| k.to_ascii_uppercase()).as_deref() {
                    Some("SID") => ProcedureKind::Sid,
                    Some("STAR") => ProcedureKind::Star,
                    _ => continue,
                };
                if fields.len() < 4 || fields[3].is_empty() {
                    continue;
                }
                out.procedures.push(Procedure {
                    kind,
                    airport: fields[1].to_owned(),
                    runway: fields[2].to_owned(),
                    name: fields[3].to_owned(),
                    route: fields
                        .get(4)
                        .map(|r| r.split_whitespace().map(str::to_owned).collect())
                        .unwrap_or_default(),
                });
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
        assert_eq!(ese.procedures.len(), 1);
    }

    #[test]
    fn sids_and_stars() {
        let ese = EseData::parse(
            "[SIDSSTARS]
             SID:CYUL:24L:CYUL5:
             SID:CYUL:24R:CYUL5:
             SID:CYUL:24L:OMBRE2:OMBRE
             STAR:CYUL:24L:BOXUM5:BOXUM ESKOP
             STAR:CYOW:25:ALDEP1:ALDEP
             SID:CYUL
",
        );
        assert_eq!(ese.procedures.len(), 5);
        assert_eq!(ese.procedures[3].route, ["BOXUM", "ESKOP"]);
        let sids = |runway| ese.procedures(ProcedureKind::Sid, "CYUL", runway);
        assert_eq!(sids("24L"), ["CYUL5", "OMBRE2"]);
        assert_eq!(sids("24R"), ["CYUL5"]);
        assert_eq!(sids(""), ["CYUL5", "OMBRE2"]);
        assert_eq!(ese.procedures(ProcedureKind::Star, "CYUL", ""), ["BOXUM5"]);
    }
}

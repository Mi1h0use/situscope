//! Reader for EuroScope / VRC sector files (`.sct`).
//!
//! Only what the scope draws is kept: named points, runways, labels and the
//! line sections. Files in the wild are loosely formatted, so the parser is
//! forgiving: a line it cannot understand is counted and skipped, never fatal.

use std::collections::HashMap;
use std::path::Path;

use crate::geo::LatLon;

pub type Rgb = [u8; 3];

#[derive(Debug, Clone, PartialEq)]
pub struct NamedPoint {
    pub name: String,
    pub pos: LatLon,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Runway {
    pub ident_a: String,
    pub ident_b: String,
    pub a: LatLon,
    pub b: LatLon,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum LineKind {
    Artcc,
    ArtccHigh,
    ArtccLow,
    Sid,
    Star,
    Geo,
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Segment {
    pub a: LatLon,
    pub b: LatLon,
    pub color: Option<Rgb>,
}

/// A named run of segments, e.g. one boundary or one SID drawing.
#[derive(Debug, Clone, PartialEq)]
pub struct LineGroup {
    pub kind: LineKind,
    pub name: String,
    pub segments: Vec<Segment>,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Label {
    pub text: String,
    pub pos: LatLon,
    pub color: Option<Rgb>,
}

#[derive(Debug, Clone, Default, PartialEq)]
pub struct SectorData {
    pub name: String,
    /// Display centre from the `[INFO]` section.
    pub center: Option<LatLon>,
    pub vors: Vec<NamedPoint>,
    pub ndbs: Vec<NamedPoint>,
    pub fixes: Vec<NamedPoint>,
    pub airports: Vec<NamedPoint>,
    pub runways: Vec<Runway>,
    pub lines: Vec<LineGroup>,
    pub labels: Vec<Label>,
    /// Number of lines that could not be interpreted.
    pub skipped_lines: usize,
}

#[derive(Clone, Copy, PartialEq)]
enum Section {
    None,
    Info,
    Vor,
    Ndb,
    Fixes,
    Airport,
    Runway,
    Lines(LineKind),
    Labels,
    Ignored,
}

impl SectorData {
    pub fn load(path: &Path) -> std::io::Result<Self> {
        // Sector files are usually Windows-1252; everything we parse is ASCII.
        let bytes = std::fs::read(path)?;
        Ok(Self::parse(&String::from_utf8_lossy(&bytes)))
    }

    pub fn parse(text: &str) -> Self {
        let mut out = SectorData::default();
        let mut colors: HashMap<String, Rgb> = HashMap::new();
        let mut points: HashMap<String, LatLon> = HashMap::new();
        let mut section = Section::None;
        let mut info_line = 0;
        let mut info_lat = None;

        for raw in text.lines() {
            let line = raw.split(';').next().unwrap_or("").trim();
            if line.is_empty() {
                continue;
            }
            if let Some(rest) = line.strip_prefix("#define") {
                let mut it = rest.split_whitespace();
                if let (Some(name), Some(value)) = (it.next(), it.next()) {
                    if let Some(rgb) = parse_color_value(value) {
                        colors.insert(name.to_ascii_lowercase(), rgb);
                        continue;
                    }
                }
                out.skipped_lines += 1;
                continue;
            }
            if line.starts_with('[') {
                section = match line.to_ascii_uppercase().as_str() {
                    "[INFO]" => Section::Info,
                    "[VOR]" => Section::Vor,
                    "[NDB]" => Section::Ndb,
                    "[FIXES]" => Section::Fixes,
                    "[AIRPORT]" => Section::Airport,
                    "[RUNWAY]" => Section::Runway,
                    "[ARTCC]" => Section::Lines(LineKind::Artcc),
                    "[ARTCC HIGH]" => Section::Lines(LineKind::ArtccHigh),
                    "[ARTCC LOW]" => Section::Lines(LineKind::ArtccLow),
                    "[SID]" => Section::Lines(LineKind::Sid),
                    "[STAR]" => Section::Lines(LineKind::Star),
                    "[GEO]" => Section::Lines(LineKind::Geo),
                    "[LABELS]" => Section::Labels,
                    _ => Section::Ignored,
                };
                continue;
            }

            let tokens: Vec<&str> = line.split_whitespace().collect();
            let ok = match section {
                Section::None | Section::Ignored => true,
                Section::Info => {
                    info_line += 1;
                    match info_line {
                        1 => out.name = line.to_owned(),
                        4 => info_lat = parse_lat(line),
                        5 => {
                            if let (Some(lat), Some(lon)) = (info_lat, parse_lon(line)) {
                                out.center = Some(LatLon::new(lat, lon));
                            }
                        }
                        _ => {}
                    }
                    true
                }
                Section::Vor | Section::Ndb | Section::Airport => {
                    // NAME FREQ LAT LON [CLASS]
                    match (tokens.first(), tokens.get(2), tokens.get(3)) {
                        (Some(name), Some(lat), Some(lon)) => match parse_point(lat, lon) {
                            Some(pos) => {
                                points.insert(name.to_ascii_uppercase(), pos);
                                let p = NamedPoint {
                                    name: name.to_string(),
                                    pos,
                                };
                                match section {
                                    Section::Vor => out.vors.push(p),
                                    Section::Ndb => out.ndbs.push(p),
                                    _ => out.airports.push(p),
                                }
                                true
                            }
                            None => false,
                        },
                        _ => false,
                    }
                }
                Section::Fixes => match (tokens.first(), tokens.get(1), tokens.get(2)) {
                    (Some(name), Some(lat), Some(lon)) => match parse_point(lat, lon) {
                        Some(pos) => {
                            points.insert(name.to_ascii_uppercase(), pos);
                            out.fixes.push(NamedPoint {
                                name: name.to_string(),
                                pos,
                            });
                            true
                        }
                        None => false,
                    },
                    _ => false,
                },
                Section::Runway => {
                    // ID ID HDG HDG LAT LON LAT LON [AIRPORT]
                    if tokens.len() >= 8 {
                        match (
                            parse_point(tokens[4], tokens[5]),
                            parse_point(tokens[6], tokens[7]),
                        ) {
                            (Some(a), Some(b)) => {
                                out.runways.push(Runway {
                                    ident_a: tokens[0].to_owned(),
                                    ident_b: tokens[1].to_owned(),
                                    a,
                                    b,
                                });
                                true
                            }
                            _ => false,
                        }
                    } else {
                        false
                    }
                }
                Section::Lines(kind) => {
                    parse_segment_line(&tokens, kind, &points, &colors, &mut out)
                }
                Section::Labels => parse_label(line, &colors, &mut out),
            };
            if !ok {
                out.skipped_lines += 1;
            }
        }
        out
    }

    /// Centre to open the display on: `[INFO]`, else the first airport.
    pub fn default_center(&self) -> Option<LatLon> {
        self.center.or_else(|| self.airports.first().map(|a| a.pos))
    }

    pub fn segment_count(&self) -> usize {
        self.lines.iter().map(|g| g.segments.len()).sum()
    }
}

/// `[NAME WORDS] P1 P2 [COLOR]` where each point is a lat/lon pair or a
/// navaid name written twice. A line without a name continues the last group.
fn parse_segment_line(
    tokens: &[&str],
    kind: LineKind,
    points: &HashMap<String, LatLon>,
    colors: &HashMap<String, Rgb>,
    out: &mut SectorData,
) -> bool {
    let resolve = |a: &str, b: &str| -> Option<LatLon> {
        parse_point(a, b).or_else(|| {
            if a.eq_ignore_ascii_case(b) {
                points.get(&a.to_ascii_uppercase()).copied()
            } else {
                None
            }
        })
    };
    let try_at = |start: usize| -> Option<(LatLon, LatLon)> {
        let t = tokens.get(start..start + 4)?;
        Some((resolve(t[0], t[1])?, resolve(t[2], t[3])?))
    };

    let n = tokens.len();
    let (start, (a, b), color) = if let Some(seg) = n.checked_sub(4).and_then(try_at) {
        (n - 4, seg, None)
    } else if let Some(seg) = n.checked_sub(5).and_then(try_at) {
        let c = tokens[n - 1];
        let color = colors
            .get(&c.to_ascii_lowercase())
            .copied()
            .or_else(|| parse_color_value(c));
        (n - 5, seg, color)
    } else {
        return false;
    };

    let name = tokens[..start].join(" ");
    let continues = name.is_empty() && out.lines.last().is_some_and(|g| g.kind == kind);
    if !continues {
        out.lines.push(LineGroup {
            kind,
            name,
            segments: Vec::new(),
        });
    }
    // Files pad drawings with segments at 0/0 as placeholders.
    let is_null = |p: LatLon| p.lat == 0.0 && p.lon == 0.0;
    if !(is_null(a) || is_null(b)) {
        out.lines
            .last_mut()
            .unwrap()
            .segments
            .push(Segment { a, b, color });
    }
    true
}

/// `"TEXT" LAT LON COLOR`
fn parse_label(line: &str, colors: &HashMap<String, Rgb>, out: &mut SectorData) -> bool {
    let Some(rest) = line.strip_prefix('"') else {
        return false;
    };
    let Some((text, rest)) = rest.split_once('"') else {
        return false;
    };
    let mut it = rest.split_whitespace();
    let (Some(lat), Some(lon)) = (it.next(), it.next()) else {
        return false;
    };
    let Some(pos) = parse_point(lat, lon) else {
        return false;
    };
    let color = it.next().and_then(|c| {
        colors
            .get(&c.to_ascii_lowercase())
            .copied()
            .or_else(|| parse_color_value(c))
    });
    out.labels.push(Label {
        text: text.to_owned(),
        pos,
        color,
    });
    true
}

/// Colours are decimal Windows COLORREF values: `r + g*256 + b*65536`.
fn parse_color_value(s: &str) -> Option<Rgb> {
    let v: u32 = s.parse().ok()?;
    Some([
        (v & 0xff) as u8,
        ((v >> 8) & 0xff) as u8,
        ((v >> 16) & 0xff) as u8,
    ])
}

fn parse_point(lat: &str, lon: &str) -> Option<LatLon> {
    Some(LatLon::new(parse_lat(lat)?, parse_lon(lon)?))
}

pub fn parse_lat(s: &str) -> Option<f64> {
    parse_dms(s.trim(), b'N', b'S', 90.0)
}

pub fn parse_lon(s: &str) -> Option<f64> {
    parse_dms(s.trim(), b'E', b'W', 180.0)
}

/// `N045.28.14.000`: hemisphere, degrees, minutes, seconds, decimals.
fn parse_dms(s: &str, pos: u8, neg: u8, max: f64) -> Option<f64> {
    let first = s.bytes().next()?.to_ascii_uppercase();
    let sign = if first == pos {
        1.0
    } else if first == neg {
        -1.0
    } else {
        return None;
    };
    let mut parts = s[1..].splitn(3, '.');
    let deg: f64 = parts.next()?.parse().ok()?;
    let min: f64 = parts.next()?.parse().ok()?;
    let sec: f64 = parts.next()?.parse().ok()?;
    if !(deg <= max && min < 60.0 && sec < 60.0 && deg >= 0.0 && min >= 0.0 && sec >= 0.0) {
        return None;
    }
    Some(sign * (deg + min / 60.0 + sec / 3600.0))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn coordinates() {
        assert!((parse_lat("N045.28.14.160").unwrap() - 45.470_6).abs() < 1e-4);
        assert!((parse_lon("W073.44.26.880").unwrap() + 73.740_8).abs() < 1e-4);
        assert_eq!(parse_lat("W073.44.26.880"), None);
        assert_eq!(parse_lat("N045.61.00.000"), None);
        assert_eq!(parse_lat("NOPE"), None);
        assert_eq!(parse_lat("N"), None);
    }

    #[test]
    fn sections_names_colors_and_junk() {
        let text = "\
; comment
#define Coast 8421504
#define red 255
[INFO]
Test Sector
TST_CTR
CYAA
N045.00.00.000
W073.00.00.000
60
42
14
1
[VOR]
AAA 112.300 N045.30.00.000 W073.30.00.000
[FIXES]
BBBBB N046.00.00.000 W074.00.00.000 ; trailing comment
broken line here
[ARTCC HIGH]
TEST BOUNDARY ONE   N045.00.00.000 W073.00.00.000 N046.00.00.000 W073.00.00.000
                    N046.00.00.000 W073.00.00.000 N046.00.00.000 W074.00.00.000 red
SECOND AAA AAA BBBBB BBBBB
[GEO]
N000.00.00.000 E000.00.00.000 N000.00.00.000 E000.00.00.000
N045.10.00.000 W073.10.00.000 N045.20.00.000 W073.20.00.000 Coast
[LABELS]
\"TWR A\" N045.00.00.000 W073.00.00.000 red
[REGIONS]
whatever goes here is ignored
";
        let s = SectorData::parse(text);
        assert_eq!(s.name, "Test Sector");
        assert_eq!(s.center, Some(LatLon::new(45.0, -73.0)));
        assert_eq!(s.vors.len(), 1);
        assert_eq!(s.fixes.len(), 1);
        assert_eq!(s.skipped_lines, 1);

        assert_eq!(s.lines.len(), 3);
        assert_eq!(s.lines[0].name, "TEST BOUNDARY ONE");
        assert_eq!(s.lines[0].kind, LineKind::ArtccHigh);
        assert_eq!(s.lines[0].segments.len(), 2);
        assert_eq!(s.lines[0].segments[1].color, Some([255, 0, 0]));
        assert_eq!(s.lines[1].name, "SECOND");
        assert_eq!(s.lines[1].segments[0].a, LatLon::new(45.5, -73.5));
        assert_eq!(s.lines[1].segments[0].b, LatLon::new(46.0, -74.0));
        // The 0/0 placeholder is dropped; the real segment keeps its colour.
        assert_eq!(s.lines[2].kind, LineKind::Geo);
        assert_eq!(s.lines[2].segments.len(), 1);
        assert_eq!(s.lines[2].segments[0].color, Some([128, 128, 128]));

        assert_eq!(s.labels[0].text, "TWR A");
        assert_eq!(s.segment_count(), 4);
    }
}

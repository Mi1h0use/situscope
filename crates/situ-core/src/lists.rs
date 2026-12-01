//! Reader for EuroScope list configuration files (`... list
//! configuration.txt`): where a list sits, how it sizes and sorts, and its
//! columns.

use std::path::Path;

use crate::text::decode;

/// One column of a list.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Column {
    pub title: String,
    /// Width in characters.
    pub width: u32,
    pub centred: bool,
    /// Tag item type, e.g. 9 for the callsign.
    pub item: u32,
    pub left_function: u32,
    pub right_function: u32,
    pub enabled: bool,
    /// Plug-in providing the item, empty for EuroScope's own.
    pub item_plugin: String,
    pub left_plugin: String,
    pub right_plugin: String,
    /// The Coloring choice: 0 default main item, 1 default other item,
    /// 2 based on final level, 3-8 fix colours 1-6, 9 arrival/departure.
    pub coloring: u32,
    /// Font size factor; 0 means "Use TAG size".
    pub font_size: f32,
}

/// How many rows a list shows.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ListSize {
    Unlimited,
    /// Grows with its content up to this many rows.
    Maximum(u32),
    /// Always this many rows.
    Fixed(u32),
}

#[derive(Debug, Clone, PartialEq)]
pub struct ListConfig {
    /// The list's identifier in the file, e.g. `DEP`.
    pub id: String,
    pub visible: bool,
    /// Top-left of the header, in window pixels.
    pub x: i32,
    pub y: i32,
    pub size: ListSize,
    /// 1-based column to sort by among the enabled ones; negative sorts in
    /// reverse; 0 for no sorting.
    pub ordering_column: i32,
    /// Collapsed to its header.
    pub header_only: bool,
    pub columns: Vec<Column>,
}

impl ListConfig {
    pub fn load(path: &Path) -> std::io::Result<Self> {
        Ok(Self::parse(&decode(&std::fs::read(path)?)))
    }

    pub fn parse(text: &str) -> Self {
        let mut out = ListConfig {
            id: String::new(),
            visible: true,
            x: 0,
            y: 0,
            size: ListSize::Unlimited,
            ordering_column: 0,
            header_only: false,
            columns: Vec::new(),
        };
        let (mut lines, mut resizable) = (0u32, true);
        for line in text.lines().map(str::trim) {
            let Some((key, value)) = line.split_once(':') else {
                if out.id.is_empty() && !line.is_empty() && line != "END" {
                    out.id = line.to_owned();
                }
                continue;
            };
            let int = || value.trim().parse::<i32>().unwrap_or(0);
            match key {
                "m_Visible" => out.visible = int() != 0,
                "m_X" => out.x = int(),
                "m_Y" => out.y = int(),
                "m_LineNumber" => lines = int().max(0) as u32,
                "m_Resizable" => resizable = int() != 0,
                "m_OrderingColumn" => out.ordering_column = int(),
                "m_HeaderOnly" => out.header_only = int() != 0,
                "m_Column" => {
                    if let Some(c) = parse_column(value) {
                        out.columns.push(c);
                    }
                }
                _ => {}
            }
        }
        out.size = match (lines, resizable) {
            (0, _) => ListSize::Unlimited,
            (n, true) => ListSize::Maximum(n),
            (n, false) => ListSize::Fixed(n),
        };
        out
    }

    pub fn enabled_columns(&self) -> impl Iterator<Item = &Column> {
        self.columns.iter().filter(|c| c.enabled)
    }
}

/// `title:width:centred:item:left:right:enabled:item plugin:left plugin:
/// right plugin:coloring[:font size]`. The title itself may not contain a
/// colon.
fn parse_column(value: &str) -> Option<Column> {
    let f: Vec<&str> = value.split(':').collect();
    if f.len() < 7 {
        return None;
    }
    let num = |i: usize| {
        f.get(i)
            .and_then(|v| v.trim().parse::<u32>().ok())
            .unwrap_or(0)
    };
    let text = |i: usize| f.get(i).map_or(String::new(), |v| v.trim().to_owned());
    // An out-of-range coloring is treated as the default.
    let coloring = num(10);
    Some(Column {
        title: f[0].to_owned(),
        width: num(1),
        centred: num(2) != 0,
        item: num(3),
        left_function: num(4),
        right_function: num(5),
        enabled: num(6) != 0,
        item_plugin: text(7),
        left_plugin: text(8),
        right_plugin: text(9),
        coloring: if coloring > 9 { 1 } else { coloring },
        font_size: f.get(11).and_then(|v| v.trim().parse().ok()).unwrap_or(0.0),
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_a_list_file() {
        let l = ListConfig::parse(
            "ARR\nm_Visible:1\nm_X:1552\nm_Y:304\nm_LineNumber:6\nm_Resizable:0\n\
             m_OrderingColumn:-3\nm_HeaderOnly:0\n\
             m_Column:ACID:7:0:9:7:0:1::::0\n\
             m_Column:SFI:5:1:19:29:29:1::::1812020302\n\
             m_Column:ASSR:5:1:60:869:871:0::CCAMS:CCAMS:1:0.0\nEND\n",
        );
        assert_eq!(l.id, "ARR");
        assert_eq!((l.x, l.y, l.size), (1552, 304, ListSize::Fixed(6)));
        assert_eq!(l.ordering_column, -3);
        assert_eq!(l.columns.len(), 3);
        assert_eq!(l.columns[0].title, "ACID");
        assert_eq!(l.columns[1].coloring, 1, "garbage value");
        assert!(l.columns[1].centred);
        assert_eq!(l.columns[2].left_plugin, "CCAMS");
        assert_eq!(l.enabled_columns().count(), 2);
    }
}

/// A EuroScope `key:value` settings file, such as the general settings or
/// the screen layout. Values may contain colons; the key ends at the first.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct KeyValues(std::collections::HashMap<String, String>);

impl KeyValues {
    pub fn load(path: &Path) -> std::io::Result<Self> {
        Ok(Self::parse(&decode(&std::fs::read(path)?)))
    }

    pub fn parse(text: &str) -> Self {
        Self(
            text.lines()
                .filter_map(|l| l.trim().split_once(':'))
                .map(|(k, v)| (k.to_owned(), v.to_owned()))
                .collect(),
        )
    }

    pub fn get(&self, key: &str) -> Option<&str> {
        self.0.get(key).map(String::as_str)
    }

    /// A 0/1 flag, or `default` when absent.
    pub fn flag(&self, key: &str, default: bool) -> bool {
        self.get(key)
            .and_then(|v| v.trim().parse::<i32>().ok())
            .map_or(default, |v| v != 0)
    }
}

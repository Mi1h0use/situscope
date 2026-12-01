//! EuroScope's own popups: the list size and columns choosers and the menus
//! opened from list cells (handoff, temporary altitude, communication type).
//!
//! Measured from lossless captures of EuroScope 3.2: the title bar is the
//! list header (11 pixels, title centred), the body uses the header's dark
//! green, rows are 13 pixels, the hovered row is a lighter green, and a
//! scroll bar 11 pixels wide appears when not every row fits.

use crate::display_list::{Color, DisplayList, Face, Item};
use crate::fonts::fonts;
use crate::lists::{self, HEADER_HEIGHT, ROW_HEIGHT};

const LIST_FONT: f32 = 14.0;
const TITLE_FONT: f32 = 11.0;
const PAD: i32 = 3;
const SCROLL_WIDTH: i32 = 11;
const CHECK_WIDTH: i32 = 12;

const BODY_FILL: Color = lists::HEADER_FILL;
const HOVER_FILL: Color = [24, 90, 76];
const TEXT: Color = [255, 255, 255];
const DISABLED_TEXT: Color = [120, 150, 140];
const CHECK_BOX: Color = [255, 255, 255];
const CHECK_MARK: Color = [0, 130, 60];

#[derive(Debug, Clone, PartialEq)]
pub struct Entry {
    pub label: String,
    /// A check box before the label, ticked or not; `None` for no box.
    pub check: Option<bool>,
    pub enabled: bool,
}

impl Entry {
    pub fn new(label: impl Into<String>) -> Self {
        Self {
            label: label.into(),
            check: None,
            enabled: true,
        }
    }
}

#[derive(Debug, Clone, PartialEq)]
pub struct Popup {
    pub title: String,
    pub entries: Vec<Entry>,
    /// Top-left corner in physical pixels.
    pub at: (i32, i32),
    /// First row shown.
    pub scroll: usize,
    /// Most rows shown at once; more scroll.
    pub max_rows: usize,
    /// Row under the pointer.
    pub hover: Option<usize>,
}

impl Popup {
    pub fn new(title: impl Into<String>, entries: Vec<Entry>, at: (i32, i32)) -> Self {
        Self {
            title: title.into(),
            entries,
            at,
            scroll: 0,
            max_rows: 20,
            hover: None,
        }
    }

    /// Scrolls so `row` is shown, a few rows from the top when possible.
    pub fn reveal(&mut self, row: usize) {
        let max_scroll = self.entries.len().saturating_sub(self.max_rows);
        self.scroll = row.saturating_sub(self.max_rows / 3).min(max_scroll);
    }

    /// Scrolls by `rows`, staying in range.
    pub fn scroll_by(&mut self, rows: i32) {
        let max_scroll = self.entries.len().saturating_sub(self.max_rows) as i32;
        self.scroll = (self.scroll as i32 + rows).clamp(0, max_scroll) as usize;
    }
}

/// Clickable parts of a drawn popup.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PopupPart {
    /// Anywhere on the popup that does nothing by itself.
    Frame,
    Entry(usize),
    ScrollUp,
    ScrollDown,
}

/// Draws a popup, kept inside `bounds` (physical pixels). Returns its parts
/// in physical pixels, topmost last.
pub fn draw(
    list: &mut DisplayList,
    popup: &Popup,
    bounds: (i32, i32),
    scale: f32,
) -> Vec<([i32; 4], PopupPart)> {
    let k = |v: i32| (v as f32 * scale).round() as i32;
    let f = fonts();
    let checks = popup.entries.iter().any(|e| e.check.is_some());
    let label_x = PAD + if checks { CHECK_WIDTH } else { 0 };
    let text_w = popup
        .entries
        .iter()
        .map(|e| f.width(Face::EuroScope, LIST_FONT, &e.label).ceil() as i32)
        .max()
        .unwrap_or(0);
    let title_w = f.width(Face::Segoe, TITLE_FONT, &popup.title).ceil() as i32;
    let shown = popup.entries.len().min(popup.max_rows.max(1));
    let scrolls = shown < popup.entries.len();
    let body_w = (label_x + text_w + PAD).max(title_w + 2 * PAD);
    let w = body_w + if scrolls { SCROLL_WIDTH } else { 0 };
    let h = HEADER_HEIGHT + 1 + ROW_HEIGHT * shown as i32 + 3;

    // Keep it on screen.
    let x = popup.at.0.min(bounds.0 - k(w)).max(0);
    let y = popup.at.1.min(bounds.1 - k(h)).max(0);
    let fill = |list: &mut DisplayList, [l, t, r, b]: [i32; 4], color: Color| {
        list.items.push(Item::Rect {
            rect: [x + k(l), y + k(t), x + k(r), y + k(b)],
            color,
            filled: true,
        })
    };
    let text = |list: &mut DisplayList, tx: i32, ty: i32, s: &str, face, cell: f32, color| {
        list.items.push(Item::Text {
            x: (x + k(tx)) as f32,
            y: (y + k(ty)) as f32,
            text: s.to_owned(),
            size: cell * scale,
            face,
            color,
        })
    };
    let mut parts = vec![([x, y, x + k(w), y + k(h)], PopupPart::Frame)];

    // Title bar, as a list header.
    fill(list, [0, 0, w, 1], lists::HEADER_TOP_LINE);
    fill(list, [0, 1, w, 9], lists::HEADER_FILL);
    fill(list, [0, 9, w, 10], lists::HEADER_EDGE[0]);
    fill(list, [0, 10, w, 11], lists::HEADER_EDGE[1]);
    text(
        list,
        (w - title_w) / 2,
        -1,
        &popup.title,
        Face::Segoe,
        TITLE_FONT,
        lists::HEADER_TEXT,
    );

    // Body.
    let top = HEADER_HEIGHT;
    fill(list, [0, top, w, h], BODY_FILL);
    fill(list, [0, top, w, top + 1], lists::HEADER_TOP_LINE);
    fill(list, [0, top + 1, 1, h], lists::HEADER_EDGE[0]);
    fill(list, [w - 1, top + 1, w, h], lists::HEADER_EDGE[0]);
    fill(list, [0, h - 2, w, h - 1], lists::HEADER_EDGE[0]);
    fill(list, [0, h - 1, w, h], lists::HEADER_EDGE[1]);
    for (n, (i, entry)) in popup
        .entries
        .iter()
        .enumerate()
        .skip(popup.scroll)
        .take(shown)
        .enumerate()
    {
        let ry = top + 1 + ROW_HEIGHT * n as i32;
        if popup.hover == Some(i) && entry.enabled {
            fill(list, [1, ry, body_w - 1, ry + ROW_HEIGHT], HOVER_FILL);
        }
        if let Some(checked) = entry.check {
            fill(list, [PAD, ry + 2, PAD + 9, ry + 11], CHECK_BOX);
            if checked {
                let mark = [[2, 6], [4, 8], [8, 2]];
                for w in mark.windows(2) {
                    list.items.push(Item::Pen {
                        points: w
                            .iter()
                            .map(|p| [x + k(PAD + p[0]), y + k(ry + 2 + p[1])])
                            .collect(),
                        closed: false,
                        color: CHECK_MARK,
                    });
                }
            }
        }
        let color = if entry.enabled { TEXT } else { DISABLED_TEXT };
        text(
            list,
            label_x,
            ry,
            &entry.label,
            Face::EuroScope,
            LIST_FONT,
            color,
        );
        parts.push((
            [
                x + k(1),
                y + k(ry),
                x + k(body_w - 1),
                y + k(ry + ROW_HEIGHT),
            ],
            PopupPart::Entry(i),
        ));
    }

    if scrolls {
        let sx = body_w;
        let track_top = top + 1 + SCROLL_WIDTH;
        let track_bottom = h - 2 - SCROLL_WIDTH;
        let span = (track_bottom - track_top).max(1);
        let n = popup.entries.len() as i32;
        let thumb_top = track_top + span * popup.scroll as i32 / n;
        let thumb_bottom = track_top + span * (popup.scroll + shown) as i32 / n;
        fill(
            list,
            [sx + 1, thumb_top, sx + SCROLL_WIDTH - 1, thumb_bottom],
            lists::HEADER_TOP_LINE,
        );
        // Arrow buttons at both ends.
        let up = [[sx + 2, top + 8], [sx + 5, top + 4], [sx + 8, top + 8]];
        let down = [[sx + 2, h - 10], [sx + 5, h - 6], [sx + 8, h - 10]];
        for tri in [up, down] {
            list.items.push(Item::PenFill {
                points: tri.iter().map(|p| [x + k(p[0]), y + k(p[1])]).collect(),
                color: TEXT,
            });
        }
        let half = (track_top + track_bottom) / 2;
        parts.push((
            [x + k(sx), y + k(top), x + k(w), y + k(half)],
            PopupPart::ScrollUp,
        ));
        parts.push((
            [x + k(sx), y + k(half), x + k(w), y + k(h)],
            PopupPart::ScrollDown,
        ));
    }
    parts
}

/// The topmost part at a physical pixel.
pub fn hit(parts: &[([i32; 4], PopupPart)], x: i32, y: i32) -> Option<PopupPart> {
    parts
        .iter()
        .rev()
        .find(|([l, t, r, b], _)| x >= *l && x < *r && y >= *t && y < *b)
        .map(|(_, p)| *p)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn scrolls_and_hits_rows() {
        let entries = (0..10).map(|i| Entry::new(format!("row {i}"))).collect();
        let mut popup = Popup::new("List Size", entries, (100, 100));
        popup.max_rows = 9;
        let mut list = DisplayList::default();
        let parts = draw(&mut list, &popup, (1000, 1000), 1.0);
        // First row starts under the title bar and the body's top line.
        assert_eq!(hit(&parts, 110, 100 + 12 + 2), Some(PopupPart::Entry(0)));
        assert_eq!(
            hit(&parts, 110, 100 + 12 + 13 + 2),
            Some(PopupPart::Entry(1))
        );
        assert!(list.texts().any(|t| t == "row 8"));
        assert!(!list.texts().any(|t| t == "row 9"));
        popup.scroll_by(5);
        assert_eq!(popup.scroll, 1);
        popup.reveal(0);
        assert_eq!(popup.scroll, 0);
    }

    #[test]
    fn stays_on_screen() {
        let popup = Popup::new("Columns", vec![Entry::new("ACID")], (990, 990));
        let mut list = DisplayList::default();
        let parts = draw(&mut list, &popup, (1000, 1000), 1.0);
        let frame = parts[0].0;
        assert!(frame[2] <= 1000 && frame[3] <= 1000);
    }
}

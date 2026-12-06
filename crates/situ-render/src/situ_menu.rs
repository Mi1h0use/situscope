//! VATCANSitu's aircraft popup menu (right-click on a callsign) and its
//! secondary menus, drawn and laid out as the plug-in does.
//!
//! Entries are listed bottom to top, the way the plug-in builds them: the
//! first entry is drawn lowest and the callsign header ends up on top.

use situ_core::store::TrafficStore;

use crate::display_list::{Color, DisplayList, Face, Item};
use crate::fonts::fonts;
use crate::situ::{Aircraft, MENU_GREY2, MENU_GREY3, MENU_GREY4, MENU_TEXT};

const ROW: i32 = 20;
const WIDTH: i32 = 115;
const SUB_WIDTH: i32 = 40;
const FONT: f32 = 14.0;

/// What choosing an entry does.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum MenuAction {
    /// Take jurisdiction, or recall my pending handoff.
    Assume,
    Release,
    /// Hand off to a controller, by callsign.
    Handoff(String),
    /// Hand off to a position ID from the CJS list.
    HandoffTo(String),
    /// Set the SFI letter, or `CLR` to clear it.
    Sfi(String),
    /// Show all letters A-Z in the SFI menu.
    SfiExpand,
    /// `v`, `r` or `t`.
    CommType(char),
    Decorrelate,
    /// Opens EuroScope's flight plan dialog.
    FlightPlan,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Submenu {
    HandoffCjs,
    ModSfi,
    CommType,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Style {
    Normal,
    /// The callsign or "CJS" header: raised, centred.
    Header,
    /// Sunken, e.g. CLR and the CJS menu's EXP.
    Sunken,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Entry {
    label: String,
    style: Style,
    pub action: Option<MenuAction>,
    pub submenu: Option<Submenu>,
}

impl Entry {
    fn new(label: &str, action: MenuAction) -> Self {
        Entry {
            label: label.into(),
            style: Style::Normal,
            action: Some(action),
            submenu: None,
        }
    }

    fn sub(label: &str, submenu: Submenu) -> Self {
        Entry {
            label: label.into(),
            style: Style::Normal,
            action: None,
            submenu: Some(submenu),
        }
    }

    fn header(label: &str) -> Self {
        Entry {
            label: label.into(),
            style: Style::Header,
            action: None,
            submenu: None,
        }
    }
}

/// The aircraft menu's entries, bottom to top. Entries that open
/// VATCANSitu windows not built yet (Controller Remarks, Point Out, Direct
/// To) are left out rather than shown dead.
pub fn entries(ac: &Aircraft, store: &TrafficStore) -> Vec<Entry> {
    let mut out = Vec::new();
    let plan = ac.plan;
    if ac.tracked_by_me {
        out.push(Entry::new("DE Corr", MenuAction::Decorrelate));
        out.push(Entry::sub("Mod SFI", Submenu::ModSfi));
        out.push(Entry::sub("Comm. Type", Submenu::CommType));
        out.push(Entry::new("Flight Plan", MenuAction::FlightPlan));
        let handoff_pending = plan.is_some_and(|p| !p.handoff_target_id.is_empty());
        if handoff_pending {
            out.push(Entry::new("H/O Recall", MenuAction::Assume));
        } else {
            out.push(Entry::sub("H/O -> CJS", Submenu::HandoffCjs));
            let next = plan.map_or("", |p| p.next_controller.as_str());
            let next_id = store
                .controllers()
                .find(|c| !next.is_empty() && c.callsign == next)
                .map(|c| c.position_id.clone())
                .unwrap_or_default();
            if !next_id.is_empty() {
                out.push(Entry::new(
                    &format!("H/O -> {next_id}"),
                    MenuAction::Handoff(next.to_owned()),
                ));
            }
        }
        out.push(Entry::new("Release", MenuAction::Release));
    } else {
        out.push(Entry::new("DE Corr", MenuAction::Decorrelate));
        out.push(Entry::new("Flight Plan", MenuAction::FlightPlan));
        if plan.is_none_or(|p| p.tracking_id.is_empty()) {
            out.push(Entry::new("Take Jurisdiction", MenuAction::Assume));
        }
    }
    out.push(Entry::header(ac.callsign()));
    out
}

/// Online positions offered for a manual handoff: identified position IDs
/// of at most two characters, as VATCANSitu's CJS list.
pub fn nearby_cjs(store: &TrafficStore) -> Vec<String> {
    let mut ids: Vec<String> = store
        .controllers()
        .map(|c| c.position_id.clone())
        .filter(|id| !id.is_empty() && id.len() <= 2)
        .collect();
    ids.sort();
    ids.dedup();
    ids
}

/// A secondary menu's entries, bottom to top.
pub fn submenu_entries(sub: Submenu, store: &TrafficStore, sfi_letters: &str) -> Vec<Entry> {
    let mut out = Vec::new();
    match sub {
        Submenu::HandoffCjs => {
            for id in nearby_cjs(store).iter().rev() {
                out.push(Entry::new(id, MenuAction::HandoffTo(id.clone())));
            }
            out.push(Entry::header("CJS"));
        }
        Submenu::ModSfi => {
            out.push(Entry::new("EXP", MenuAction::SfiExpand));
            let mut clr = Entry::new("CLR", MenuAction::Sfi("CLR".into()));
            clr.style = Style::Sunken;
            out.push(clr);
            for c in sfi_letters.chars().rev() {
                out.push(Entry::new(&c.to_string(), MenuAction::Sfi(c.to_string())));
            }
        }
        Submenu::CommType => {
            for c in ['v', 'r', 't'] {
                out.push(Entry::new(
                    &c.to_ascii_uppercase().to_string(),
                    MenuAction::CommType(c),
                ));
            }
        }
    }
    out
}

/// The scratchpad after picking an SFI letter (or `CLR`), by VATCANSitu's
/// rule: the letter lives in a `" X"` or `" X REMARKS"` prefix.
pub fn modify_sfi(scratchpad: &str, choice: &str) -> String {
    let b = scratchpad.as_bytes();
    let prefixed = |n: usize| b.len() > n && b[0] == b' ';
    if choice == "CLR" {
        return match b.len() {
            0 | 1 => String::new(),
            2 if b[0] == b' ' => String::new(),
            _ if prefixed(2) && b[2] == b' ' => scratchpad[3..].to_owned(),
            _ => scratchpad.to_owned(),
        };
    }
    match b.len() {
        0 => format!(" {choice}"),
        1 => format!(" {choice} {scratchpad}"),
        2 if b[0] == b' ' => format!(" {choice}"),
        _ if prefixed(2) && b[2] == b' ' => format!(" {choice}{}", &scratchpad[2..]),
        _ => format!(" {choice} {scratchpad}"),
    }
}

/// An open aircraft menu.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct OpenMenu {
    pub callsign: String,
    /// Where it was opened, in physical pixels.
    pub at: (i32, i32),
    /// The open secondary menu and the primary row it belongs to.
    pub sub: Option<(Submenu, usize)>,
    /// All letters A-Z in the SFI menu.
    pub sfi_expanded: bool,
    /// The pointer position, for the hover highlight.
    pub hover: Option<(i32, i32)>,
}

/// Where a click on the menu landed.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum MenuHit {
    Primary(usize),
    Secondary(usize),
}

/// The drawn menu's rows, in physical pixels.
#[derive(Debug, Clone, Default)]
pub struct MenuLayout {
    pub primary: Vec<[i32; 4]>,
    pub secondary: Vec<[i32; 4]>,
}

impl MenuLayout {
    pub fn hit(&self, x: i32, y: i32) -> Option<MenuHit> {
        let inside = |r: &[i32; 4]| x >= r[0] && x < r[2] && y >= r[1] && y < r[3];
        if let Some(i) = self.secondary.iter().position(inside) {
            return Some(MenuHit::Secondary(i));
        }
        self.primary.iter().position(inside).map(MenuHit::Primary)
    }
}

/// Draws the menu and its open secondary menu inside a radar area of
/// `bounds` (width, height) physical pixels.
pub fn draw(
    list: &mut DisplayList,
    menu: &OpenMenu,
    primary: &[Entry],
    secondary: &[Entry],
    bounds: (i32, i32),
    scale: f32,
) -> MenuLayout {
    let k = |v: i32| (v as f32 * scale).round() as i32;
    // The plug-in moves the origin down by the menu's height, then keeps it
    // on the radar area.
    let mut origin = (menu.at.0, menu.at.1 + k(ROW) * primary.len() as i32);
    origin.1 = origin.1.min(bounds.1);
    origin.0 = origin.0.min(bounds.0 - k(WIDTH + 5));
    let rows = draw_column(list, primary, origin, k(WIDTH), scale, menu.hover);
    let mut layout = MenuLayout {
        primary: rows,
        secondary: Vec::new(),
    };
    if let Some((_, row)) = menu.sub {
        if let Some(anchor) = layout.primary.get(row).copied() {
            let width = k(SUB_WIDTH);
            let mut x = anchor[2];
            if x + width > bounds.0 {
                x = anchor[0] - width;
            }
            layout.secondary =
                draw_column(list, secondary, (x, anchor[3]), width, scale, menu.hover);
        }
    }
    layout
}

/// Draws entries upward from `origin` (bottom-left); returns their rows.
fn draw_column(
    list: &mut DisplayList,
    entries: &[Entry],
    origin: (i32, i32),
    width: i32,
    scale: f32,
    hover: Option<(i32, i32)>,
) -> Vec<[i32; 4]> {
    let row = (ROW as f32 * scale).round() as i32;
    let mut rects = Vec::new();
    for (i, e) in entries.iter().enumerate() {
        let bottom = origin.1 - row * i as i32;
        let r = [origin.0, bottom - row, origin.0 + width, bottom];
        fill(list, r, MENU_GREY3);
        match e.style {
            Style::Header => bevel(list, r, MENU_GREY4, MENU_GREY2),
            Style::Sunken => bevel(list, r, MENU_GREY2, MENU_GREY3),
            Style::Normal => {}
        }
        let size = FONT * scale;
        let f = fonts();
        let w = f.width(Face::Segoe, size, &e.label) as i32;
        let x = if e.style == Style::Header {
            r[0] + (width - w) / 2
        } else {
            r[0] + (5.0 * scale).round() as i32
        };
        let y = r[1] + (row - size.round() as i32) / 2;
        list.items.push(Item::Text {
            x: x as f32,
            y: y as f32,
            text: e.label.clone(),
            size,
            face: Face::Segoe,
            color: MENU_TEXT,
        });
        if e.submenu.is_some() {
            let k = |v: i32| (v as f32 * scale).round() as i32;
            let (rt, top) = (r[2], r[1]);
            list.items.push(Item::Pen {
                points: vec![
                    [rt - k(6), top + k(9)],
                    [rt - k(12), top + k(6)],
                    [rt - k(12), top + k(14)],
                ],
                closed: false,
                color: MENU_GREY4,
            });
            list.items.push(Item::Pen {
                points: vec![[rt - k(12), top + k(14)], [rt - k(5), top + k(12)]],
                closed: false,
                color: MENU_GREY2,
            });
        }
        rects.push(r);
    }
    if let (Some(first), Some(last)) = (rects.first(), rects.last()) {
        let whole = [first[0], last[1], first[2], first[3]];
        bevel(list, whole, MENU_GREY4, MENU_GREY2);
        if let Some((hx, hy)) = hover {
            if let Some(r) = rects
                .iter()
                .find(|r| hx >= r[0] && hx < r[2] && hy >= r[1] && hy < r[3])
            {
                bevel(list, *r, MENU_GREY4, MENU_GREY2);
            }
        }
    }
    rects
}

fn fill(list: &mut DisplayList, rect: [i32; 4], color: Color) {
    list.items.push(Item::Rect {
        rect,
        color,
        filled: true,
    });
}

/// GDI `Draw3dRect`.
fn bevel(list: &mut DisplayList, [l, t, r, b]: [i32; 4], tl: Color, br: Color) {
    fill(list, [l, t, r - 1, t + 1], tl);
    fill(list, [l, t, l + 1, b - 1], tl);
    fill(list, [l, b - 1, r, b], br);
    fill(list, [r - 1, t, r, b], br);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sfi_follows_vatcansitu() {
        assert_eq!(modify_sfi("", "A"), " A");
        assert_eq!(modify_sfi(" B", "A"), " A");
        assert_eq!(modify_sfi(" B RV", "A"), " A RV");
        assert_eq!(modify_sfi("RV", "A"), " A RV");
        assert_eq!(modify_sfi("X", "A"), " A X");
        assert_eq!(modify_sfi(" B RV", "CLR"), "RV");
        assert_eq!(modify_sfi(" B", "CLR"), "");
        assert_eq!(modify_sfi("RV", "CLR"), "RV");
    }

    #[test]
    fn menu_grows_down_from_the_click_and_hits_rows() {
        let entries = vec![
            Entry::new("Release", MenuAction::Release),
            Entry::sub("Comm. Type", Submenu::CommType),
            Entry::header("ACA1"),
        ];
        let sub = submenu_entries(Submenu::CommType, &TrafficStore::new(), "");
        let menu = OpenMenu {
            callsign: "ACA1".into(),
            at: (100, 100),
            sub: Some((Submenu::CommType, 1)),
            sfi_expanded: false,
            hover: None,
        };
        let mut list = DisplayList::default();
        let layout = draw(&mut list, &menu, &entries, &sub, (800, 600), 1.0);
        // Header on top at the click point, Release at the bottom.
        assert_eq!(layout.primary[2], [100, 100, 215, 120]);
        assert_eq!(layout.primary[0], [100, 140, 215, 160]);
        assert_eq!(layout.hit(110, 150), Some(MenuHit::Primary(0)));
        // The comm menu hangs right of its row, its lowest entry level with it.
        assert_eq!(layout.secondary[0], [215, 120, 255, 140]);
        assert_eq!(layout.hit(220, 130), Some(MenuHit::Secondary(0)));
        assert!(list.texts().any(|t| t == "T"));
    }
}

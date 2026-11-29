//! EuroScope's own window furniture around the radar area: the title bar
//! along the top and the chat area along the bottom.
//!
//! Geometry and colours were measured from lossless captures of EuroScope
//! 3.2 at 100 % scaling. Sizes are in those pixels and get multiplied by the
//! display scale.

use crate::display_list::{Color, DisplayList, Face, Item};
use crate::fonts::fonts;

/// Height of the title bar, including its bottom edge.
pub const TITLE_HEIGHT: i32 = 24;
/// Pitch of chat lines and message handler names.
pub const CHAT_LINE: i32 = 13;
/// Lines of the message area (`MessageLinesNumber` in the screen layout).
pub const CHAT_LINES: i32 = 4;
/// Height of the command line bar.
pub const COMMAND_HEIGHT: i32 = 21;

const TITLE_TOP_LINE: Color = [160, 141, 124];
const TITLE_GRADIENT_TOP: Color = [87, 85, 66];
const TITLE_GRADIENT_BOTTOM: Color = [56, 77, 62];
const TITLE_EDGE: [Color; 2] = [[52, 64, 50], [48, 52, 39]];
const DIVIDER_DARK: Color = [55, 63, 51];
const DIVIDER_LIGHT: Color = [106, 114, 102];
/// Fill of a title bar toggle that is on.
const TOGGLE_ON: Color = [61, 100, 81];
const TITLE_TEXT: Color = [255, 255, 255];
const ICON_ORANGE: Color = [242, 120, 57];

const CHAT_TEXT: Color = [255, 255, 255];
const CHAT_UNREAD: Color = [0, 255, 255];
const COMMAND_BAR: Color = [240, 240, 240];
const COMMAND_BOX: Color = [255, 255, 255];
const COMMAND_BORDER: Color = [130, 135, 144];
const COMMAND_TEXT: Color = [0, 0, 0];

/// Height of the chat area below the radar.
pub fn chat_height() -> i32 {
    CHAT_LINES * CHAT_LINE + 10 + COMMAND_HEIGHT
}

/// What the title bar shows.
#[derive(Debug, Clone, Default)]
pub struct TitleInfo {
    pub connected: bool,
    /// Logged-in callsign, e.g. `CYUL_TWR [TWR]`; `[???]` offline.
    pub callsign: String,
    pub frequency: String,
    /// Name of the open display file.
    pub display: String,
    /// The selected aircraft.
    pub asel: String,
    /// `HH:MM:SS` UTC.
    pub clock: String,
    /// Leader length from the display file.
    pub leader: String,
    /// Altitude filter, e.g. `005-050`.
    pub altitude_filter: String,
}

/// Title bar parts that do something.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TitleButton {
    /// The empty part of the bar: drag to move the window.
    Drag,
    Restore,
    Minimize,
    Maximize,
    Close,
}

struct Painter<'a> {
    list: &'a mut DisplayList,
    s: f32,
}

impl Painter<'_> {
    fn k(&self, v: i32) -> i32 {
        (v as f32 * self.s).round() as i32
    }

    fn fill(&mut self, [l, t, r, b]: [i32; 4], color: Color) {
        let rect = [self.k(l), self.k(t), self.k(r), self.k(b)];
        self.list.items.push(Item::Rect {
            rect,
            color,
            filled: true,
        });
    }

    fn pen(&mut self, points: &[(i32, i32)], color: Color) {
        let points = points
            .iter()
            .map(|&(x, y)| [self.k(x), self.k(y)])
            .collect();
        self.list.items.push(Item::Pen {
            points,
            closed: false,
            color,
        });
    }

    fn text(&mut self, x: i32, y: i32, text: &str, face: Face, cell: f32, color: Color) {
        self.list.items.push(Item::Text {
            x: self.k(x) as f32,
            y: self.k(y) as f32,
            text: text.to_owned(),
            size: cell * self.s,
            face,
            color,
        });
    }

    /// Text centred in the segment `[l, r)` and vertically in the bar.
    fn centred(&mut self, l: i32, r: i32, y: i32, text: &str, face: Face, cell: f32) {
        let w = fonts().width(face, cell, text) as i32;
        self.text(l + (r - l - w) / 2, y, text, face, cell, TITLE_TEXT);
    }
}

/// Main title text: the plain sans-serif EuroScope uses there.
const MAIN_FONT: f32 = 21.0;
/// The small upper labels such as OPEN or OTHER: 4 px per character.
const SMALL_FONT: f32 = 7.0;
/// The bold labels such as SCT, SET or CONNECT: 6 px per character.
const LABEL_FONT: f32 = 9.0;

/// Draws the title bar across `width` pixels. Returns its active parts.
pub fn draw_title_bar(
    list: &mut DisplayList,
    width: i32,
    scale: f32,
    info: &TitleInfo,
) -> Vec<([i32; 4], TitleButton)> {
    let mut p = Painter { list, s: scale };
    let w = (width as f32 / scale) as i32;

    // Background: light top line, vertical gradient, dark bottom edge.
    p.fill([0, 0, w, 1], TITLE_TOP_LINE);
    for y in 1..22 {
        let t = (y - 1) as f32 / 20.0;
        let c = lerp(TITLE_GRADIENT_TOP, TITLE_GRADIENT_BOTTOM, t);
        p.fill([0, y, w, y + 1], c);
    }
    p.fill([0, 22, w, 23], TITLE_EDGE[0]);
    p.fill([0, 23, w, 24], TITLE_EDGE[1]);

    // Segment dividers: x of the dark pixel, and whether a light one follows.
    let dividers: &[(i32, bool)] = &[
        (23, true),
        (71, false),
        (211, true),
        (235, false),
        (295, false),
        (319, false),
        (343, false),
        (367, false),
        (391, true),
        (415, false),
        (555, false),
        (635, false),
        (695, true),
        (719, true),
        (743, true),
        (767, true),
        (791, false),
        (821, true),
        (845, false),
        (869, true),
        (893, false),
        (917, false),
        (1017, true),
        (1041, true),
        (1065, false),
    ];
    for &(x, light) in dividers {
        p.fill([x, 1, x + 1, 22], DIVIDER_DARK);
        p.fill(
            [x + 1, 1, x + 2, 22],
            if light { DIVIDER_LIGHT } else { DIVIDER_DARK },
        );
    }
    // Toggles drawn on, as in the captured CZUL session.
    p.fill([847, 1, 869, 22], TOGGLE_ON);
    p.fill([895, 1, 917, 22], TOGGLE_ON);

    let y_main = 0;
    let y_top = 2;
    let y_bottom = 11;
    // MENU
    p.pen(&[(2, 3), (21, 3), (21, 9), (2, 9), (2, 3)], TITLE_TEXT);
    p.pen(&[(5, 6), (18, 6)], TITLE_TEXT);
    p.centred(0, 23, 13, "MENU", Face::EuroScope, SMALL_FONT);
    // Connection
    if info.connected {
        for x in [28, 44] {
            p.pen(
                &[(x, 5), (x + 12, 5), (x + 12, 13), (x, 13), (x, 5)],
                [0, 200, 0],
            );
        }
        p.pen(&[(40, 9), (44, 9)], [0, 200, 0]);
    } else {
        p.centred(25, 71, 5, "CONNECT", Face::EuroScopeBold, LABEL_FONT);
    }
    p.text(
        76,
        y_main,
        &info.callsign,
        Face::Segoe,
        MAIN_FONT,
        TITLE_TEXT,
    );
    // Voice: a headset.
    p.pen(
        &[(216, 13), (216, 8), (219, 4), (225, 4), (228, 8), (228, 13)],
        TITLE_TEXT,
    );
    p.fill([215, 11, 218, 16], TITLE_TEXT);
    p.fill([226, 11, 229, 16], TITLE_TEXT);
    p.text(229, 11, "1", Face::EuroScope, SMALL_FONT, TITLE_TEXT);
    p.centred(237, 295, y_main, &info.frequency, Face::Segoe, MAIN_FONT);
    for l in [297, 321, 345, 369] {
        p.centred(l, l + 22, y_main, "-", Face::Segoe, MAIN_FONT);
    }
    p.centred(393, 415, y_top - 2, "OPEN", Face::EuroScope, SMALL_FONT);
    p.centred(
        393,
        415,
        y_bottom - 1,
        "SCT",
        Face::EuroScopeBold,
        LABEL_FONT,
    );
    p.text(
        419,
        y_main,
        &info.display,
        Face::Segoe,
        MAIN_FONT,
        TITLE_TEXT,
    );
    p.text(559, y_main, &info.asel, Face::Segoe, MAIN_FONT, TITLE_TEXT);
    p.centred(637, 695, y_main, &info.clock, Face::Segoe, MAIN_FONT);
    for (l, top) in [(697, "OTHER"), (721, "QUICK")] {
        p.centred(l, l + 22, y_top - 2, top, Face::EuroScope, SMALL_FONT);
        p.centred(
            l,
            l + 22,
            y_bottom - 1,
            "SET",
            Face::EuroScopeBold,
            LABEL_FONT,
        );
    }
    // Distance tools.
    p.pen(
        &[(749, 16), (754, 5), (762, 5), (757, 16), (749, 16)],
        TITLE_TEXT,
    );
    p.pen(
        &[(771, 19), (771, 14), (776, 14), (776, 19), (771, 19)],
        TITLE_TEXT,
    );
    p.pen(&[(779, 12), (787, 4)], TITLE_TEXT);
    p.centred(793, 821, y_main, &info.leader, Face::Segoe, MAIN_FONT);
    p.centred(823, 845, 6, "NM", Face::EuroScopeBold, LABEL_FONT);
    // Show leader / STBY / filter toggles.
    p.pen(
        &[(857, 3), (863, 3), (863, 9), (857, 9), (857, 3)],
        TITLE_TEXT,
    );
    p.centred(871, 893, y_top, "STBY", Face::EuroScope, SMALL_FONT);
    p.pen(&[(875, 15), (882, 15)], TITLE_TEXT);
    p.pen(
        &[(884, 12), (890, 12), (890, 18), (884, 18), (884, 12)],
        TITLE_TEXT,
    );
    p.pen(
        &[
            (898, 6),
            (910, 6),
            (905, 12),
            (905, 19),
            (903, 19),
            (903, 12),
            (898, 6),
        ],
        TITLE_TEXT,
    );
    p.text(910, 1, "FL", Face::EuroScope, SMALL_FONT, TITLE_TEXT);
    p.centred(
        919,
        1017,
        y_main,
        &info.altitude_filter,
        Face::Segoe,
        MAIN_FONT,
    );
    // Route and separation tools, drawn in orange.
    p.pen(&[(1022, 19), (1033, 9)], ICON_ORANGE);
    p.pen(
        &[(1033, 6), (1036, 6), (1036, 9), (1033, 9), (1033, 6)],
        TITLE_TEXT,
    );
    p.pen(&[(1047, 18), (1055, 18)], ICON_ORANGE);
    p.pen(&[(1050, 6), (1058, 14)], ICON_ORANGE);

    // Window buttons at the right end.
    let right = w;
    let mut buttons = Vec::new();
    let bx = |i: i32| right - 96 + i * 24;
    for i in 0..4 {
        let x = bx(i);
        p.fill([x - 1, 1, x, 22], DIVIDER_DARK);
        p.fill([x, 1, x + 1, 22], DIVIDER_LIGHT);
    }
    let (x0, x1, x2, x3) = (bx(0) + 2, bx(1) + 2, bx(2) + 2, bx(3) + 2);
    p.pen(
        &[(x0 + 18, 4), (x0 + 2, 4), (x0 + 2, 19), (x0 + 18, 19)],
        TITLE_TEXT,
    );
    p.fill([x0 + 2, 4, x0 + 18, 6], TITLE_TEXT);
    p.pen(&[(x0 + 8, 12), (x0 + 19, 12)], TITLE_TEXT);
    p.fill([x1 + 2, 15, x1 + 14, 19], TITLE_TEXT);
    p.pen(
        &[
            (x2 + 2, 4),
            (x2 + 18, 4),
            (x2 + 18, 19),
            (x2 + 2, 19),
            (x2 + 2, 4),
        ],
        TITLE_TEXT,
    );
    p.fill([x2 + 2, 4, x2 + 18, 7], TITLE_TEXT);
    p.pen(&[(x3 + 2, 3), (x3 + 18, 19)], TITLE_TEXT);
    p.pen(&[(x3 + 18, 3), (x3 + 2, 19)], TITLE_TEXT);
    let k = |v: i32| (v as f32 * scale).round() as i32;
    for (i, b) in [
        TitleButton::Restore,
        TitleButton::Minimize,
        TitleButton::Maximize,
        TitleButton::Close,
    ]
    .into_iter()
    .enumerate()
    {
        let x = bx(i as i32);
        buttons.push(([k(x), 0, k(x + 24), k(TITLE_HEIGHT)], b));
    }
    buttons.push(([k(1067), 0, k(bx(0)), k(TITLE_HEIGHT)], TitleButton::Drag));
    buttons
}

/// A message handler name in the chat area.
#[derive(Debug, Clone)]
pub struct Handler {
    pub name: String,
    pub unread: bool,
    pub selected: bool,
}

/// What the chat area shows.
pub struct Chat<'a> {
    pub handlers: &'a [Handler],
    /// Message lines, oldest first; the last few are shown.
    pub lines: &'a [String],
    /// The command line being typed.
    pub command: &'a str,
    pub background: Color,
}

/// Draws the chat area at the bottom of a window `width` x `height`:
/// handler names over the bottom-left of the radar area, then the message
/// lines and the command line.
pub fn draw_chat(list: &mut DisplayList, width: i32, height: i32, scale: f32, chat: &Chat) {
    let Chat {
        handlers,
        lines,
        command,
        background: chat_background,
    } = *chat;
    let mut p = Painter { list, s: scale };
    let w = (width as f32 / scale) as i32;
    let h = (height as f32 / scale) as i32;
    let command_top = h - COMMAND_HEIGHT;
    let messages_top = command_top - CHAT_LINES * CHAT_LINE - 10;

    let cell = 14.0;
    let mut y = messages_top - handlers.len() as i32 * CHAT_LINE;
    for handler in handlers {
        let width = fonts().width(Face::EuroScope, cell, &handler.name) as i32;
        let color = if handler.selected {
            p.fill([2, y, 4 + width, y + CHAT_LINE], CHAT_UNREAD);
            chat_background
        } else if handler.unread {
            CHAT_UNREAD
        } else {
            CHAT_TEXT
        };
        p.text(3, y - 1, &handler.name, Face::EuroScope, cell, color);
        y += CHAT_LINE;
    }

    p.fill([0, messages_top, w, command_top], chat_background);
    let shown = lines.len().saturating_sub(CHAT_LINES as usize);
    for (i, line) in lines[shown..].iter().enumerate() {
        let y = messages_top + 4 + i as i32 * CHAT_LINE;
        p.text(20, y, line, Face::EuroScope, cell, CHAT_TEXT);
    }

    p.fill([0, command_top, w, h], COMMAND_BAR);
    let label = "Message";
    let label_w = fonts().width(Face::Segoe, 15.0, label) as i32;
    let box_l = 106;
    let box_r = (box_l + 466).min(w - label_w - 8);
    p.text(
        box_l - label_w - 1,
        command_top + 3,
        label,
        Face::Segoe,
        15.0,
        COMMAND_TEXT,
    );
    p.fill([box_l, command_top + 1, box_r, h - 1], COMMAND_BORDER);
    p.fill([box_l + 1, command_top + 2, box_r - 1, h - 2], COMMAND_BOX);
    p.text(
        box_l + 3,
        command_top + 3,
        command,
        Face::Segoe,
        15.0,
        COMMAND_TEXT,
    );
    p.text(
        box_r + 2,
        command_top + 3,
        label,
        Face::Segoe,
        15.0,
        COMMAND_TEXT,
    );
}

fn lerp(a: Color, b: Color, t: f32) -> Color {
    let m = |i: usize| (a[i] as f32 + (b[i] as f32 - a[i] as f32) * t).round() as u8;
    [m(0), m(1), m(2)]
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn title_bar_has_its_fields_and_buttons() {
        let mut list = DisplayList::default();
        let info = TitleInfo {
            callsign: "[???]".into(),
            frequency: "199.998".into(),
            display: "CYUL_TWR".into(),
            clock: "05:15:25".into(),
            leader: "5".into(),
            altitude_filter: "005-050".into(),
            ..Default::default()
        };
        let buttons = draw_title_bar(&mut list, 1720, 1.0, &info);
        let texts: Vec<&str> = list.texts().collect();
        for want in [
            "CONNECT", "[???]", "199.998", "CYUL_TWR", "05:15:25", "005-050", "NM",
        ] {
            assert!(texts.contains(&want), "{want} missing");
        }
        let at = |x: i32| {
            buttons
                .iter()
                .find(|(r, _)| x >= r[0] && x < r[2])
                .map(|(_, b)| *b)
        };
        assert_eq!(at(1710), Some(TitleButton::Close));
        assert_eq!(at(1660), Some(TitleButton::Minimize));
        assert_eq!(at(1640), Some(TitleButton::Restore));
        assert_eq!(at(1300), Some(TitleButton::Drag));
    }

    #[test]
    fn chat_keeps_the_last_lines() {
        let mut list = DisplayList::default();
        let lines: Vec<String> = (0..6).map(|i| format!("line {i}")).collect();
        let handlers = [Handler {
            name: "Situscope".into(),
            unread: true,
            selected: false,
        }];
        let chat = Chat {
            handlers: &handlers,
            lines: &lines,
            command: "",
            background: [8, 8, 8],
        };
        draw_chat(&mut list, 800, 600, 1.0, &chat);
        let texts: Vec<&str> = list.texts().collect();
        assert!(!texts.contains(&"line 1"));
        for want in ["line 2", "line 5", "Situscope", "Message"] {
            assert!(texts.contains(&want), "{want} missing");
        }
    }
}

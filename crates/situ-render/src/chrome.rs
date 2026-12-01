//! EuroScope's chat area below the radar: message handler names, the
//! message lines and the command line.
//!
//! Geometry and colours were measured from lossless captures of EuroScope
//! 3.2 at 100 % scaling. Sizes are in those pixels and get multiplied by the
//! display scale.

use crate::display_list::{Color, DisplayList, Face, Item};
use crate::fonts::fonts;

/// Pitch of chat lines and message handler names.
pub const CHAT_LINE: i32 = 13;
/// Lines of the message area (`MessageLinesNumber` in the screen layout).
pub const CHAT_LINES: i32 = 4;
/// Height of the command line bar.
pub const COMMAND_HEIGHT: i32 = 21;

const CHAT_TEXT: Color = [255, 255, 255];
const CHAT_UNREAD: Color = [0, 255, 255];
const COMMAND_BAR: Color = [240, 240, 240];
const COMMAND_BOX: Color = [255, 255, 255];
const COMMAND_BORDER: Color = [160, 160, 160];
const COMMAND_BORDER_INNER: Color = [105, 105, 105];
const COMMAND_TEXT: Color = [0, 0, 0];

/// Height of the chat area below the radar.
pub fn chat_height() -> i32 {
    CHAT_LINES * CHAT_LINE + 10 + COMMAND_HEIGHT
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
    let box_l = 105;
    let box_r = (box_l + 468).min(w - label_w - 8);
    p.text(
        box_l - label_w - 1,
        command_top + 3,
        label,
        Face::Segoe,
        15.0,
        COMMAND_TEXT,
    );
    // A sunken edit box: grey outer border, darker inner one at top-left.
    p.fill([box_l, command_top + 1, box_r, h - 1], COMMAND_BORDER);
    p.fill(
        [box_l + 1, command_top + 2, box_r - 1, h - 2],
        COMMAND_BORDER_INNER,
    );
    p.fill([box_l + 2, command_top + 3, box_r - 1, h - 2], COMMAND_BOX);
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

#[cfg(test)]
mod tests {
    use super::*;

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

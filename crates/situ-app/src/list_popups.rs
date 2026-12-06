//! EuroScope's popups opened from the lists: what each one offers and what
//! choosing an entry does.

use situ_core::lists::{ListConfig, ListSize};
use situ_core::store::{Track, TrafficStore};
use situ_proto::FlightPlanState;
use situ_render::es_popup::{Entry, Popup};

/// What an open popup acts on, with one choice per entry.
#[derive(Debug, Clone, PartialEq)]
pub enum PopupAction {
    /// List size chooser for a list, by index.
    ListSize(usize, Vec<ListSize>),
    /// Column chooser for a list, by index; entries follow its columns.
    Columns(usize),
    /// A menu for one aircraft.
    Aircraft(String, Vec<Choice>),
}

/// One entry of an aircraft popup.
#[derive(Debug, Clone, PartialEq)]
pub enum Choice {
    Assume,
    Accept,
    Refuse,
    /// Hand off to this controller callsign.
    Transfer(String),
    /// Opens the list of controllers to hand off to.
    ManualTransfer,
    Release,
    Uncorrelate,
    ClearedAltitude(i32),
    Comm(char),
    /// One of [`situ_proto::GROUND_STATES`].
    GroundState(&'static str),
    /// Knots; 0 clears.
    AssignedSpeed(i32),
    /// Mach times 100; 0 clears.
    AssignedMach(i32),
    /// Degrees; 0 clears.
    AssignedHeading(i32),
}

/// The List Size popup, in EuroScope's order.
pub fn list_size(index: usize, config: &ListConfig, at: (i32, i32)) -> (Popup, PopupAction) {
    let mut sizes = vec![ListSize::Unlimited];
    sizes.extend([4, 6, 8, 10, 15, 20].map(ListSize::Maximum));
    sizes.extend([4, 6, 8].map(ListSize::Fixed));
    if !sizes.contains(&config.size) {
        sizes.push(config.size);
    }
    let entries = sizes
        .iter()
        .map(|s| {
            Entry::new(match s {
                ListSize::Unlimited => "unlimited".to_owned(),
                ListSize::Maximum(n) => format!("maximum {n}"),
                ListSize::Fixed(n) => format!("fix {n}"),
            })
        })
        .collect();
    let mut popup = Popup::new("List Size", entries, at);
    popup.max_rows = 9;
    popup.hover = sizes.iter().position(|s| *s == config.size);
    if let Some(current) = popup.hover {
        popup.reveal(current);
    }
    (popup, PopupAction::ListSize(index, sizes))
}

/// The Columns popup: one check box per column. The callsign column cannot
/// be hidden.
pub fn columns_entries(config: &ListConfig) -> Vec<Entry> {
    config
        .columns
        .iter()
        .map(|c| Entry {
            label: c.title.clone(),
            check: Some(c.enabled),
            enabled: c.item != 9 || !c.item_plugin.is_empty(),
        })
        .collect()
}

pub fn columns(index: usize, config: &ListConfig, at: (i32, i32)) -> (Popup, PopupAction) {
    (
        Popup::new("Columns", columns_entries(config), at),
        PopupAction::Columns(index),
    )
}

/// EuroScope's handoff popup: what can be done depends on who tracks the
/// aircraft.
pub fn handoff(
    track: &Track,
    store: &TrafficStore,
    tracked_by_me: bool,
    at: (i32, i32),
) -> Option<(Popup, PopupAction)> {
    let plan = track.flight_plan.as_ref()?;
    let mut choices = Vec::new();
    if plan.state == FlightPlanState::TransferToMe {
        choices.extend([Choice::Accept, Choice::Refuse]);
    } else if tracked_by_me {
        let next = &plan.next_controller;
        if !next.is_empty() && store.controllers().any(|c| &c.callsign == next) {
            choices.push(Choice::Transfer(next.clone()));
        }
        choices.extend([Choice::ManualTransfer, Choice::Release, Choice::Uncorrelate]);
    } else if plan.tracking_controller.is_empty() {
        choices.push(Choice::Assume);
    } else {
        return None;
    }
    let entries = choices
        .iter()
        .map(|c| {
            Entry::new(match c {
                Choice::Assume | Choice::Accept => "Assume",
                Choice::Refuse => "Refuse",
                Choice::Transfer(_) => "Transfer",
                Choice::ManualTransfer => "Manual transfer",
                Choice::Release => "Release",
                Choice::Uncorrelate => "Uncorrelate",
                _ => "",
            })
        })
        .collect();
    Some((
        Popup::new(&track.callsign, entries, at),
        PopupAction::Aircraft(track.callsign.clone(), choices),
    ))
}

/// Online controllers to hand off to, by callsign.
pub fn manual_transfer(
    callsign: &str,
    store: &TrafficStore,
    at: (i32, i32),
) -> (Popup, PopupAction) {
    let me = store.source().map_or("", |s| s.callsign.as_str());
    let controllers: Vec<_> = store
        .controllers()
        .filter(|c| c.callsign != me && !c.position_id.is_empty())
        .collect();
    let entries = controllers
        .iter()
        .map(|c| {
            Entry::new(format!(
                "{:<3} {} {:.3}",
                c.position_id, c.callsign, c.frequency_mhz
            ))
        })
        .collect();
    let choices = controllers
        .iter()
        .map(|c| Choice::Transfer(c.callsign.clone()))
        .collect();
    (
        Popup::new(callsign, entries, at),
        PopupAction::Aircraft(callsign.to_owned(), choices),
    )
}

/// Temporary (cleared) altitude: none, then levels from FL600 down in
/// thousands of feet, opened on the current one.
pub fn temp_altitude(track: &Track, at: (i32, i32)) -> Option<(Popup, PopupAction)> {
    let plan = track.flight_plan.as_ref()?;
    let mut values = vec![0];
    values.extend((1..=60).rev().map(|n| n * 1000));
    let entries = values
        .iter()
        .map(|v| match v {
            0 => Entry::new("--"),
            v => Entry::new(format!("{:03}", v / 100)),
        })
        .collect();
    let mut popup = Popup::new(&track.callsign, entries, at);
    popup.max_rows = 15;
    let current = match plan.cleared_altitude_ft {
        c if c > situ_proto::CLEARED_VISUAL => c,
        _ => plan.cruise_altitude_ft,
    };
    let row = values
        .iter()
        .skip(1)
        .position(|v| *v <= current)
        .map_or(0, |i| i + 1);
    popup.hover = Some(row);
    popup.reveal(row);
    let choices = values.into_iter().map(Choice::ClearedAltitude).collect();
    Some((
        popup,
        PopupAction::Aircraft(track.callsign.clone(), choices),
    ))
}

/// EuroScope's ground states, opened on the current one.
pub fn ground_status(track: &Track, at: (i32, i32)) -> Option<(Popup, PopupAction)> {
    let plan = track.flight_plan.as_ref()?;
    let states = situ_proto::GROUND_STATES;
    let entries = states.iter().map(|s| Entry::new(*s)).collect();
    let mut popup = Popup::new(&track.callsign, entries, at);
    let current = if plan.ground_state.is_empty() {
        "NSTS"
    } else {
        plan.ground_state.as_str()
    };
    popup.hover = states.iter().position(|s| *s == current);
    let choices = states.into_iter().map(Choice::GroundState).collect();
    Some((
        popup,
        PopupAction::Aircraft(track.callsign.clone(), choices),
    ))
}

/// A "--" entry that clears, then `values`, opened on `current` or the
/// nearest value below it.
fn assigned(
    track: &Track,
    values: Vec<i32>,
    current: i32,
    label: impl Fn(i32) -> String,
    choice: fn(i32) -> Choice,
    at: (i32, i32),
) -> (Popup, PopupAction) {
    let mut all = vec![0];
    all.extend(values);
    let entries = all
        .iter()
        .map(|v| match v {
            0 => Entry::new("--"),
            v => Entry::new(label(*v)),
        })
        .collect();
    let mut popup = Popup::new(&track.callsign, entries, at);
    popup.max_rows = 15;
    let row = if current <= 0 {
        0
    } else {
        all.iter()
            .skip(1)
            .position(|v| *v <= current)
            .map_or(all.len() - 1, |i| i + 1)
    };
    popup.hover = Some(row);
    popup.reveal(row);
    let choices = all.into_iter().map(choice).collect();
    (
        popup,
        PopupAction::Aircraft(track.callsign.clone(), choices),
    )
}

/// Assigned speed: 400 down to 100 knots in tens.
pub fn assigned_speed(track: &Track, at: (i32, i32)) -> Option<(Popup, PopupAction)> {
    let plan = track.flight_plan.as_ref()?;
    let current = if plan.assigned_speed_kt > 0 {
        plan.assigned_speed_kt
    } else {
        track.target.as_ref().map_or(0, |t| t.ground_speed_kt)
    };
    Some(assigned(
        track,
        (10..=40).rev().map(|n| n * 10).collect(),
        current,
        |v| v.to_string(),
        Choice::AssignedSpeed,
        at,
    ))
}

/// Assigned Mach: .95 down to .50.
pub fn assigned_mach(track: &Track, at: (i32, i32)) -> Option<(Popup, PopupAction)> {
    let plan = track.flight_plan.as_ref()?;
    Some(assigned(
        track,
        (50..=95).rev().collect(),
        plan.assigned_mach,
        |v| format!(".{v:02}"),
        Choice::AssignedMach,
        at,
    ))
}

/// Assigned heading: 360 down to 005 in fives.
pub fn assigned_heading(track: &Track, at: (i32, i32)) -> Option<(Popup, PopupAction)> {
    let plan = track.flight_plan.as_ref()?;
    let current = if plan.assigned_heading > 0 {
        plan.assigned_heading
    } else {
        track
            .target
            .as_ref()
            .map_or(0, |t| t.track_deg.round() as i32)
    };
    Some(assigned(
        track,
        (1..=72).rev().map(|n| n * 5).collect(),
        current,
        |v| format!("{v:03}"),
        Choice::AssignedHeading,
        at,
    ))
}

/// Voice, receive only or text only.
pub fn comm_type(callsign: &str, at: (i32, i32)) -> (Popup, PopupAction) {
    let options = [('v', "Voice"), ('r', "Receive only"), ('t', "Text only")];
    let entries = options.iter().map(|(_, l)| Entry::new(*l)).collect();
    let choices = options.iter().map(|(c, _)| Choice::Comm(*c)).collect();
    (
        Popup::new(callsign, entries, at),
        PopupAction::Aircraft(callsign.to_owned(), choices),
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn list_size_offers_euroscope_choices() {
        let config = ListConfig::parse("ARR\nm_LineNumber:6\nm_Resizable:0\nEND\n");
        let (popup, action) = list_size(0, &config, (0, 0));
        assert_eq!(popup.entries.len(), 10);
        assert_eq!(popup.entries[0].label, "unlimited");
        assert_eq!(popup.entries[8].label, "fix 6");
        assert_eq!(popup.hover, Some(8));
        assert!(matches!(action, PopupAction::ListSize(0, ref s) if s[8] == ListSize::Fixed(6)));
    }

    #[test]
    fn assigned_popups_open_on_the_current_value() {
        let track = Track {
            callsign: "ACA1".into(),
            flight_plan: Some(situ_proto::FlightPlan {
                assigned_mach: 78,
                ..Default::default()
            }),
            target: Some(situ_proto::Target {
                ground_speed_kt: 287,
                track_deg: 92.0,
                ..Default::default()
            }),
            ..Default::default()
        };
        let label =
            |(popup, _): (Popup, PopupAction)| popup.entries[popup.hover.unwrap()].label.clone();
        assert_eq!(label(assigned_speed(&track, (0, 0)).unwrap()), "280");
        assert_eq!(label(assigned_mach(&track, (0, 0)).unwrap()), ".78");
        assert_eq!(label(assigned_heading(&track, (0, 0)).unwrap()), "090");
        let (_, action) = assigned_heading(&track, (0, 0)).unwrap();
        assert!(
            matches!(action, PopupAction::Aircraft(_, ref c) if c[0] == Choice::AssignedHeading(0))
        );
    }

    #[test]
    fn temp_altitude_opens_on_the_current_level() {
        let track = Track {
            callsign: "ACA1".into(),
            flight_plan: Some(situ_proto::FlightPlan {
                cleared_altitude_ft: 24000,
                ..Default::default()
            }),
            ..Default::default()
        };
        let (popup, _) = temp_altitude(&track, (0, 0)).unwrap();
        let row = popup.hover.unwrap();
        assert_eq!(popup.entries[row].label, "240");
        assert!(popup.scroll <= row && row < popup.scroll + popup.max_rows);
    }
}

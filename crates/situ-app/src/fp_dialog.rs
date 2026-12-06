//! EuroScope's flight plan setting dialog: the flight plan as dialog text,
//! and the dialog text back as an amendment or command values.

use situ_proto::{Amendment, FlightPlan, RoutePoint};

use crate::FpFields;

/// An altitude as EuroScope writes it in the dialog: a flight level above
/// the transition altitude, feet at or below it. Empty for none.
pub fn format_altitude(ft: i32, transition_ft: i32) -> String {
    match ft {
        f if f <= 2 => String::new(),
        f if f > transition_ft => format!("FL{:03}", f / 100),
        f => f.to_string(),
    }
}

/// Reads an altitude typed in the dialog: `FL330`, `F330`, `A050`, `330`
/// (hundreds of feet) or `5000` (feet).
pub fn parse_altitude(text: &str) -> Option<i32> {
    let t = text.trim().to_ascii_uppercase();
    let (digits, hundreds) = if let Some(rest) = t.strip_prefix("FL") {
        (rest, true)
    } else if let Some(rest) = t.strip_prefix('F').or_else(|| t.strip_prefix('A')) {
        (rest, true)
    } else {
        (t.as_str(), false)
    };
    let n: i32 = digits.parse().ok().filter(|n| *n >= 0)?;
    Some(if hundreds || n < 1000 { n * 100 } else { n })
}

/// The dialog's text for a flight plan.
pub fn fields(plan: &FlightPlan, transition_ft: i32) -> FpFields {
    FpFields {
        rules: if plan.rules == "V" { "V" } else { "I" }.into(),
        aircraft_info: plan.aircraft_info.as_str().into(),
        origin: plan.origin.as_str().into(),
        destination: plan.destination.as_str().into(),
        alternate: plan.alternate.as_str().into(),
        tas: match plan.true_airspeed_kt {
            0 => String::new(),
            n => n.to_string(),
        }
        .into(),
        altitude: format_altitude(plan.cruise_altitude_ft, transition_ft).into(),
        squawk: plan.assigned_squawk.as_str().into(),
        departure_estimated: plan.departure_estimated.as_str().into(),
        departure_actual: plan.departure_actual.as_str().into(),
        temp_alt: format_altitude(plan.cleared_altitude_ft, transition_ft).into(),
        enroute_hours: plan.enroute_hours.as_str().into(),
        enroute_minutes: plan.enroute_minutes.as_str().into(),
        fuel_hours: plan.fuel_hours.as_str().into(),
        fuel_minutes: plan.fuel_minutes.as_str().into(),
        rfl: Default::default(),
        route: plan.route.as_str().into(),
        remarks: plan.remarks.as_str().into(),
    }
}

/// Takes in a flight plan update while the dialog is open: fields the user
/// has not touched follow the new values; edited ones are kept.
pub fn merge(original: &FpFields, current: &FpFields, new: &FpFields) -> FpFields {
    let mut out = current.clone();
    macro_rules! follow {
        ($($f:ident),*) => {
            $(if current.$f == original.$f {
                out.$f = new.$f.clone();
            })*
        };
    }
    follow!(
        rules,
        aircraft_info,
        origin,
        destination,
        alternate,
        tas,
        altitude,
        squawk,
        departure_estimated,
        departure_actual,
        temp_alt,
        enroute_hours,
        enroute_minutes,
        fuel_hours,
        fuel_minutes,
        route,
        remarks
    );
    out
}

/// One line of text: EuroScope keeps the route and remarks on one line.
fn one_line(s: &str) -> String {
    s.split_whitespace().collect::<Vec<_>>().join(" ")
}

/// The fields that changed from `original`, as an amendment. `Err` names a
/// field that cannot be read.
pub fn amendment(
    id: u64,
    callsign: &str,
    original: &FpFields,
    edited: &FpFields,
) -> Result<Amendment, String> {
    let changed = |a: &slint::SharedString, b: &slint::SharedString| {
        (a != b).then(|| b.trim().to_uppercase())
    };
    let mut out = Amendment {
        id,
        callsign: callsign.to_owned(),
        rules: changed(&original.rules, &edited.rules),
        aircraft_info: changed(&original.aircraft_info, &edited.aircraft_info),
        origin: changed(&original.origin, &edited.origin),
        destination: changed(&original.destination, &edited.destination),
        alternate: changed(&original.alternate, &edited.alternate),
        departure_estimated: changed(&original.departure_estimated, &edited.departure_estimated),
        departure_actual: changed(&original.departure_actual, &edited.departure_actual),
        enroute_hours: changed(&original.enroute_hours, &edited.enroute_hours),
        enroute_minutes: changed(&original.enroute_minutes, &edited.enroute_minutes),
        fuel_hours: changed(&original.fuel_hours, &edited.fuel_hours),
        fuel_minutes: changed(&original.fuel_minutes, &edited.fuel_minutes),
        route: (original.route != edited.route).then(|| one_line(&edited.route.to_uppercase())),
        remarks: (original.remarks != edited.remarks).then(|| one_line(&edited.remarks)),
        ..Default::default()
    };
    if original.tas != edited.tas {
        let tas = edited.tas.trim();
        out.true_airspeed_kt = Some(if tas.is_empty() {
            0
        } else {
            tas.parse().map_err(|_| format!("TAS: {tas}"))?
        });
    }
    if original.altitude != edited.altitude {
        out.altitude_ft =
            Some(parse_altitude(&edited.altitude).ok_or(format!("Altitude: {}", edited.altitude))?);
    }
    Ok(out)
}

/// Rows of the route list: from, airway, comment, to, ETA.
pub fn route_rows(points: &[RoutePoint]) -> Vec<[String; 5]> {
    points
        .windows(2)
        .map(|w| {
            let (from, to) = (&w[0], &w[1]);
            let airway = if to.airway.is_empty() {
                "direct".to_owned()
            } else {
                to.airway.clone()
            };
            let comment = match to.airway_class {
                situ_proto::AIRWAY_VALID if !to.airway.is_empty() => "ok",
                situ_proto::AIRWAY_DIRECTION_ERROR => "wrong direction",
                situ_proto::AIRWAY_UNCONNECTED => "not connected",
                _ => "",
            };
            [
                from.name.clone(),
                airway,
                comment.to_owned(),
                to.name.clone(),
                to.eta.clone(),
            ]
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn altitudes_read_like_euroscope_writes_them() {
        assert_eq!(format_altitude(33000, 18000), "FL330");
        assert_eq!(format_altitude(5000, 18000), "5000");
        assert_eq!(format_altitude(0, 18000), "");
        for (text, ft) in [
            ("FL330", 33000),
            ("f330", 33000),
            ("A050", 5000),
            ("330", 33000),
            ("5000", 5000),
        ] {
            assert_eq!(parse_altitude(text), Some(ft), "{text}");
        }
        assert_eq!(parse_altitude("high"), None);
    }

    #[test]
    fn amendment_holds_only_changes() {
        let plan = FlightPlan {
            callsign: "ACA1".into(),
            origin: "CYUL".into(),
            route: "KANUR T781".into(),
            cruise_altitude_ft: 35000,
            ..Default::default()
        };
        let original = fields(&plan, 18000);
        let mut edited = original.clone();
        edited.route = "kanur\nt781  rapid".into();
        edited.altitude = "FL370".into();
        let a = amendment(7, "ACA1", &original, &edited).unwrap();
        assert_eq!(a.route.as_deref(), Some("KANUR T781 RAPID"));
        assert_eq!(a.altitude_ft, Some(37000));
        assert_eq!(a.origin, None);
        edited.tas = "fast".into();
        assert!(amendment(7, "ACA1", &original, &edited).is_err());
    }

    #[test]
    fn route_rows_pair_points() {
        let p = |name: &str, airway: &str, class: i32, eta: &str| RoutePoint {
            name: name.into(),
            airway: airway.into(),
            airway_class: class,
            eta: eta.into(),
            ..Default::default()
        };
        let rows = route_rows(&[
            p("EDDF", "", 0, ""),
            p("DF158", "NOMBO4L", 0, ""),
            p("MAH", "", 3, "2350"),
        ]);
        assert_eq!(
            rows[0],
            ["EDDF", "NOMBO4L", "ok", "DF158", ""].map(String::from)
        );
        assert_eq!(
            rows[1],
            ["DF158", "direct", "", "MAH", "2350"].map(String::from)
        );
    }
}

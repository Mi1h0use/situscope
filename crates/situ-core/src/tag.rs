//! Text content of a data tag.

use crate::store::Track;

/// Vertical rates below this are shown as level flight.
const TREND_THRESHOLD_FPM: i32 = 300;

/// Lines of the basic tag: callsign, altitude with trend, speed and type.
/// Returns nothing for a track without a position.
///
/// Above `transition_altitude_ft` the flight level is shown instead of the
/// altitude; 0 means the transition altitude is not known.
pub fn tag_lines(track: &Track, transition_altitude_ft: i32) -> Vec<String> {
    let Some(target) = &track.target else {
        return Vec::new();
    };
    let fp = track.flight_plan.as_ref();

    let level = match target.flight_level_ft {
        Some(fl) if transition_altitude_ft > 0 && target.altitude_ft > transition_altitude_ft => fl,
        _ => target.altitude_ft,
    };
    let mut altitude = if target.mode_c {
        format!("{:03}", hundreds(level))
    } else {
        "---".to_owned()
    };
    if target.mode_c {
        if target.vertical_speed_fpm > TREND_THRESHOLD_FPM {
            altitude.push('↑');
        } else if target.vertical_speed_fpm < -TREND_THRESHOLD_FPM {
            altitude.push('↓');
        }
    }
    // 1 and 2 are approach clearances, not altitudes.
    if let Some(cleared) = fp
        .map(|f| f.cleared_altitude_ft)
        .filter(|&c| c > situ_proto::CLEARED_VISUAL)
    {
        if !target.mode_c || hundreds(cleared) != hundreds(level) {
            if !altitude.ends_with(['↑', '↓']) {
                altitude.push(' ');
            }
            altitude.push_str(&format!("{:03}", hundreds(cleared)));
        }
    }

    let mut speed = format!("{:03}", target.ground_speed_kt.clamp(0, 999));
    if let Some(ty) = fp
        .map(|f| f.aircraft_type.as_str())
        .filter(|t| !t.is_empty())
    {
        speed.push(' ');
        speed.push_str(ty);
    }

    vec![track.callsign.clone(), altitude, speed]
}

fn hundreds(feet: i32) -> i32 {
    ((feet as f64) / 100.0).round() as i32
}

#[cfg(test)]
mod tests {
    use super::*;
    use situ_proto::{FlightPlan, Target};

    fn track(alt: i32, vs: i32, cleared: i32) -> Track {
        Track {
            callsign: "ACA123".into(),
            target: Some(Target {
                callsign: "ACA123".into(),
                altitude_ft: alt,
                vertical_speed_fpm: vs,
                ground_speed_kt: 447,
                mode_c: true,
                ..Default::default()
            }),
            flight_plan: Some(FlightPlan {
                aircraft_type: "B38M".into(),
                cleared_altitude_ft: cleared,
                ..Default::default()
            }),
            ..Default::default()
        }
    }

    #[test]
    fn formats() {
        assert_eq!(
            tag_lines(&track(35000, 0, 0), 0),
            ["ACA123", "350", "447 B38M"]
        );
        assert_eq!(tag_lines(&track(28240, -1500, 24000), 0)[1], "282↓240");
        assert_eq!(tag_lines(&track(5960, 1800, 0), 0)[1], "060↑");
        // Level at the cleared altitude: nothing more to say.
        assert_eq!(tag_lines(&track(24020, 100, 24000), 0)[1], "240");
        assert_eq!(tag_lines(&track(10000, 0, 15000), 0)[1], "100 150");

        let mut t = track(10000, 900, 0);
        t.target.as_mut().unwrap().mode_c = false;
        t.flight_plan = None;
        assert_eq!(tag_lines(&t, 0), ["ACA123", "---", "447"]);
        t.target = None;
        assert!(tag_lines(&t, 0).is_empty());
    }
}

//! Coordinates, map projection and the screen view transform.

/// Mean earth radius in nautical miles.
pub const EARTH_RADIUS_NM: f64 = 3440.065;

#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub struct LatLon {
    pub lat: f64,
    pub lon: f64,
}

impl LatLon {
    pub const fn new(lat: f64, lon: f64) -> Self {
        Self { lat, lon }
    }

    /// Great-circle distance in nautical miles.
    pub fn distance_nm(self, other: LatLon) -> f64 {
        let (p1, p2) = (self.lat.to_radians(), other.lat.to_radians());
        let dp = p2 - p1;
        let dl = (other.lon - self.lon).to_radians();
        let a = (dp / 2.0).sin().powi(2) + p1.cos() * p2.cos() * (dl / 2.0).sin().powi(2);
        2.0 * EARTH_RADIUS_NM * a.sqrt().asin()
    }

    /// Initial true bearing towards `other`, degrees in `[0, 360)`.
    pub fn bearing_deg(self, other: LatLon) -> f64 {
        let (p1, p2) = (self.lat.to_radians(), other.lat.to_radians());
        let dl = (other.lon - self.lon).to_radians();
        let y = dl.sin() * p2.cos();
        let x = p1.cos() * p2.sin() - p1.sin() * p2.cos() * dl.cos();
        y.atan2(x).to_degrees().rem_euclid(360.0)
    }

    /// Point reached after flying `distance_nm` on true track `track_deg`.
    pub fn offset(self, track_deg: f64, distance_nm: f64) -> LatLon {
        let d = distance_nm / EARTH_RADIUS_NM;
        let t = track_deg.to_radians();
        let p1 = self.lat.to_radians();
        let p2 = (p1.sin() * d.cos() + p1.cos() * d.sin() * t.cos()).asin();
        let l2 = self.lon.to_radians()
            + (t.sin() * d.sin() * p1.cos()).atan2(d.cos() - p1.sin() * p2.sin());
        LatLon::new(
            p2.to_degrees(),
            (l2.to_degrees() + 540.0).rem_euclid(360.0) - 180.0,
        )
    }
}

/// Stereographic projection about a centre point. Output is in nautical
/// miles, x east and y north. Conformal, so tracks and bearings look right
/// anywhere on the scope, which is why radar displays use it.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Projection {
    center: LatLon,
    sin_p0: f64,
    cos_p0: f64,
}

impl Projection {
    pub fn new(center: LatLon) -> Self {
        let p0 = center.lat.to_radians();
        Self {
            center,
            sin_p0: p0.sin(),
            cos_p0: p0.cos(),
        }
    }

    pub fn center(&self) -> LatLon {
        self.center
    }

    pub fn project(&self, p: LatLon) -> (f64, f64) {
        let phi = p.lat.to_radians();
        let dl = (p.lon - self.center.lon).to_radians();
        let (sin_p, cos_p) = phi.sin_cos();
        let denom = 1.0 + self.sin_p0 * sin_p + self.cos_p0 * cos_p * dl.cos();
        // The antipode is unprojectable; clamp so far-away junk stays finite.
        let k = 2.0 * EARTH_RADIUS_NM / denom.max(1e-6);
        (
            k * cos_p * dl.sin(),
            k * (self.cos_p0 * sin_p - self.sin_p0 * cos_p * dl.cos()),
        )
    }

    pub fn unproject(&self, x: f64, y: f64) -> LatLon {
        let rho = (x * x + y * y).sqrt();
        if rho < 1e-9 {
            return self.center;
        }
        let c = 2.0 * (rho / (2.0 * EARTH_RADIUS_NM)).atan();
        let (sin_c, cos_c) = c.sin_cos();
        let lat = (cos_c * self.sin_p0 + y * sin_c * self.cos_p0 / rho).asin();
        let lon = self.center.lon.to_radians()
            + (x * sin_c).atan2(rho * self.cos_p0 * cos_c - y * self.sin_p0 * sin_c);
        LatLon::new(lat.to_degrees(), lon.to_degrees())
    }
}

/// Maps projected nautical miles to screen pixels.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct View {
    /// Projected coordinates shown at the middle of the screen.
    pub center_x: f64,
    pub center_y: f64,
    pub px_per_nm: f64,
    pub width: f64,
    pub height: f64,
}

impl View {
    pub const MIN_PX_PER_NM: f64 = 0.05;
    pub const MAX_PX_PER_NM: f64 = 2000.0;

    pub fn new(width: f64, height: f64, px_per_nm: f64) -> Self {
        Self {
            center_x: 0.0,
            center_y: 0.0,
            px_per_nm,
            width,
            height,
        }
    }

    pub fn to_screen(&self, x: f64, y: f64) -> (f32, f32) {
        (
            (self.width / 2.0 + (x - self.center_x) * self.px_per_nm) as f32,
            (self.height / 2.0 - (y - self.center_y) * self.px_per_nm) as f32,
        )
    }

    pub fn to_world(&self, sx: f64, sy: f64) -> (f64, f64) {
        (
            self.center_x + (sx - self.width / 2.0) / self.px_per_nm,
            self.center_y - (sy - self.height / 2.0) / self.px_per_nm,
        )
    }

    /// Moves the map by a screen-space delta (dragging right moves it right).
    pub fn pan_px(&mut self, dx: f64, dy: f64) {
        self.center_x -= dx / self.px_per_nm;
        self.center_y += dy / self.px_per_nm;
    }

    /// Zooms by `factor`, keeping the world point under `(sx, sy)` fixed.
    pub fn zoom_at(&mut self, sx: f64, sy: f64, factor: f64) {
        let (wx, wy) = self.to_world(sx, sy);
        self.px_per_nm = (self.px_per_nm * factor).clamp(Self::MIN_PX_PER_NM, Self::MAX_PX_PER_NM);
        self.center_x = wx - (sx - self.width / 2.0) / self.px_per_nm;
        self.center_y = wy + (sy - self.height / 2.0) / self.px_per_nm;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const CYUL: LatLon = LatLon::new(45.4706, -73.7408);
    const CYOW: LatLon = LatLon::new(45.3225, -75.6692);

    #[test]
    fn distance_and_bearing() {
        let d = CYUL.distance_nm(CYOW);
        assert!((d - 81.8).abs() < 1.0, "{d}");
        let b = CYUL.bearing_deg(CYOW);
        assert!((b - 264.5).abs() < 1.5, "{b}");
        let back = CYUL.offset(b, d);
        assert!(back.distance_nm(CYOW) < 0.01);
    }

    #[test]
    fn projection_roundtrip_and_scale() {
        let p = Projection::new(CYUL);
        assert_eq!(p.project(CYUL), (0.0, 0.0));
        let (x, y) = p.project(CYOW);
        assert!(x < 0.0 && y < 0.0);
        // Near the centre projected distance matches great-circle distance.
        let d = (x * x + y * y).sqrt();
        assert!((d - CYUL.distance_nm(CYOW)).abs() < 0.05);
        let q = p.unproject(x, y);
        assert!(q.distance_nm(CYOW) < 1e-6);
    }

    #[test]
    fn view_zoom_keeps_anchor() {
        let mut v = View::new(800.0, 600.0, 4.0);
        v.pan_px(40.0, -20.0);
        let before = v.to_world(123.0, 456.0);
        v.zoom_at(123.0, 456.0, 1.7);
        let after = v.to_world(123.0, 456.0);
        assert!((before.0 - after.0).abs() < 1e-9 && (before.1 - after.1).abs() < 1e-9);
        let (sx, sy) = v.to_screen(before.0, before.1);
        assert!((sx - 123.0).abs() < 1e-3 && (sy - 456.0).abs() < 1e-3);
    }
}

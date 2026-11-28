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
    rotation_deg: f64,
    rot_sin: f64,
    rot_cos: f64,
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
            rotation_deg: 0.0,
            rot_sin: 0.0,
            rot_cos: 1.0,
        }
    }

    /// Clockwise rotation of the map. With the local magnetic variation
    /// (west positive) this puts magnetic north at the top.
    pub fn rotation_deg(&self) -> f64 {
        self.rotation_deg
    }

    pub fn set_rotation_deg(&mut self, degrees: f64) {
        self.rotation_deg = degrees;
        (self.rot_sin, self.rot_cos) = degrees.to_radians().sin_cos();
    }

    pub fn to_screen(&self, x: f64, y: f64) -> (f32, f32) {
        let (dx, dy) = (x - self.center_x, y - self.center_y);
        let rx = dx * self.rot_cos + dy * self.rot_sin;
        let ry = dy * self.rot_cos - dx * self.rot_sin;
        (
            (self.width / 2.0 + rx * self.px_per_nm) as f32,
            (self.height / 2.0 - ry * self.px_per_nm) as f32,
        )
    }

    pub fn to_world(&self, sx: f64, sy: f64) -> (f64, f64) {
        let (dx, dy) = self.unrotate(
            (sx - self.width / 2.0) / self.px_per_nm,
            -(sy - self.height / 2.0) / self.px_per_nm,
        );
        (self.center_x + dx, self.center_y + dy)
    }

    /// Moves the map by a screen-space delta (dragging right moves it right).
    pub fn pan_px(&mut self, dx: f64, dy: f64) {
        let (wx, wy) = self.unrotate(dx / self.px_per_nm, -dy / self.px_per_nm);
        self.center_x -= wx;
        self.center_y -= wy;
    }

    /// Zooms by `factor`, keeping the world point under `(sx, sy)` fixed.
    pub fn zoom_at(&mut self, sx: f64, sy: f64, factor: f64) {
        let (wx, wy) = self.to_world(sx, sy);
        self.px_per_nm = (self.px_per_nm * factor).clamp(Self::MIN_PX_PER_NM, Self::MAX_PX_PER_NM);
        let (dx, dy) = self.unrotate(
            (sx - self.width / 2.0) / self.px_per_nm,
            -(sy - self.height / 2.0) / self.px_per_nm,
        );
        self.center_x = wx - dx;
        self.center_y = wy - dy;
    }

    /// Centres on the middle of two world points and zooms so that both are
    /// just inside the screen.
    pub fn fit(&mut self, a: (f64, f64), b: (f64, f64)) {
        self.center_x = (a.0 + b.0) / 2.0;
        self.center_y = (a.1 + b.1) / 2.0;
        let (dx, dy) = (b.0 - a.0, b.1 - a.1);
        let rx = (dx * self.rot_cos + dy * self.rot_sin).abs();
        let ry = (dy * self.rot_cos - dx * self.rot_sin).abs();
        let scale = (self.width / rx.max(1e-9)).min(self.height / ry.max(1e-9));
        if scale.is_finite() {
            self.px_per_nm = scale.clamp(Self::MIN_PX_PER_NM, Self::MAX_PX_PER_NM);
        }
    }

    /// Turns a screen-oriented offset back into a world-oriented one.
    fn unrotate(&self, rx: f64, ry: f64) -> (f64, f64) {
        (
            rx * self.rot_cos - ry * self.rot_sin,
            rx * self.rot_sin + ry * self.rot_cos,
        )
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

    #[test]
    fn rotation_puts_magnetic_north_up() {
        let mut v = View::new(800.0, 600.0, 10.0);
        v.set_rotation_deg(15.5);
        // A point 10 nm away on true bearing 344.5 is magnetic north of the
        // centre where the variation is 15.5 west, so it is drawn straight up.
        let b = 344.5f64.to_radians();
        let (sx, sy) = v.to_screen(10.0 * b.sin(), 10.0 * b.cos());
        assert!((sx - 400.0).abs() < 1e-3 && (sy - 200.0).abs() < 1e-3);

        v.pan_px(40.0, -20.0);
        let before = v.to_world(123.0, 456.0);
        v.zoom_at(123.0, 456.0, 0.6);
        let after = v.to_world(123.0, 456.0);
        assert!((before.0 - after.0).abs() < 1e-9 && (before.1 - after.1).abs() < 1e-9);
        let (sx, sy) = v.to_screen(before.0, before.1);
        assert!((sx - 123.0).abs() < 1e-3 && (sy - 456.0).abs() < 1e-3);
    }

    #[test]
    fn fit_shows_both_corners() {
        for rotation in [0.0, 15.5] {
            let mut v = View::new(800.0, 600.0, 1.0);
            v.set_rotation_deg(rotation);
            let (a, b) = ((-40.0, -10.0), (60.0, 30.0));
            v.fit(a, b);
            for p in [a, b] {
                let (sx, sy) = v.to_screen(p.0, p.1);
                assert!((-0.5..=800.5).contains(&sx) && (-0.5..=600.5).contains(&sy));
            }
            let (cx, cy) = v.to_screen(10.0, 10.0);
            assert!((cx - 400.0).abs() < 1e-3 && (cy - 300.0).abs() < 1e-3);
        }
    }
}

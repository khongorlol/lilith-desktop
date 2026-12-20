//! Drag and fall maths, platform-independent so it is tested headless (plan section 5).
//! All values are physical pixels and seconds.

/// Time-based fall: v += g*dt, y += v*dt, dt clamped to 50 ms, so it looks the same at 60/144/240 Hz.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Fall { pub y: f64, pub v: f64, pub floor: f64, pub g: f64 }

impl Fall {
    /// g = work-area height * 2.5 per s² (main.js fall(): ~0.9 s for a full-screen drop).
    pub fn new(y: f64, floor: f64, work_area_h: f64) -> Self { Fall { y, v: 0.0, floor, g: work_area_h * 2.5 } }
    /// Returns true once she has landed (y snapped to floor).
    pub fn step(&mut self, dt: f64) -> bool {
        if self.y >= self.floor - 2.0 { self.y = self.floor; return true; }
        let dt = dt.clamp(0.0, 0.05);
        self.v += self.g * dt;
        self.y += self.v * dt;
        if self.y >= self.floor { self.y = self.floor; return true; }
        false
    }
}

/// Where the window goes while dragged: the grab point stays under the cursor.
pub fn drag_pos(cursor: (i32, i32), grab: (i32, i32)) -> (i32, i32) { (cursor.0 - grab.0, cursor.1 - grab.1) }

/// Window motion fed to the hair physics this frame, clamped like pet.js (120 DIP).
pub fn physics_delta(prev: (i32, i32), now: (i32, i32), dpi_scale: f64) -> (f64, f64) {
    let lim = 120.0 * dpi_scale;
    (((now.0 - prev.0) as f64).clamp(-lim, lim), ((now.1 - prev.1) as f64).clamp(-lim, lim))
}

/// One poof sparkle (pet.js poof + index.html @keyframes spk), in window px and seconds since the burst.
#[derive(Clone, Copy, Debug)]
pub struct Sparkle { pub x: f64, pub y: f64, pub z: f64, pub delay: f64, pub dx: f64, pub dy: f64, pub dot: bool }

pub const SPARK_LIFE: f64 = 0.9 + 0.18;

/// 34 sparkles over her bounds (x0, y0, x1, y1), biased to her middle; sizes and drift in CSS px times dpi.
pub fn burst(r: &mut impl FnMut() -> f64, b: (f64, f64, f64, f64), dpi: f64) -> Vec<Sparkle> {
    (0..34).map(|_| {
        let mid = |r: &mut dyn FnMut() -> f64| (r() + r()) / 2.0;
        let dot = r() < 0.35;
        let (mx, my) = (mid(r), mid(r));
        Sparkle { x: b.0 + (b.2 - b.0) * mx, y: b.1 + (b.3 - b.1) * my, z: (9.0 + r() * 16.0) * dpi, delay: r() * 0.18,
            dx: (r() - 0.5) * 30.0 * dpi, dy: (-8.0 - r() * 22.0) * dpi, dot }
    }).collect()
}

impl Sparkle {
    /// (x, y, size, rotation deg, opacity) at t s after the burst; None before its delay or once it's gone.
    /// 0-30%: fades in, scale .2 -> 1, 0 -> 40 deg; 30-100%: drifts by (dx, dy), scale 1 -> .3, 40 -> 110 deg, fades out.
    pub fn at(&self, t: f64) -> Option<(f64, f64, f64, f64, f64)> {
        let u = (t - self.delay) / 0.9;
        if !(0.0..1.0).contains(&u) { return None; }
        let ease = |p: f64| 1.0 - (1.0 - p) * (1.0 - p);
        Some(if u < 0.3 {
            let p = ease(u / 0.3);
            (self.x, self.y, self.z * (0.2 + 0.8 * p), 40.0 * p, p)
        } else {
            let p = ease((u - 0.3) / 0.7);
            (self.x + self.dx * p, self.y + self.dy * p, self.z * (1.0 - 0.7 * p), 40.0 + 70.0 * p, 1.0 - p)
        })
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn sparkles_burst_then_fade() {
        let mut seed = 7u64;
        let mut r = || { seed = seed.wrapping_mul(6364136223846793005).wrapping_add(1442695040888963407); (seed >> 11) as f64 / (1u64 << 53) as f64 };
        let s = super::burst(&mut r, (100.0, 50.0, 300.0, 650.0), 1.0);
        assert_eq!(s.len(), 34);
        assert!(s.iter().all(|k| (100.0..=300.0).contains(&k.x) && (50.0..=650.0).contains(&k.y) && (9.0..=25.0).contains(&k.z)));
        let k = s[0];
        assert!(k.at(k.delay - 0.01).is_none() && k.at(k.delay + 0.95).is_none());
        let peak = k.at(k.delay + 0.27).unwrap();
        assert!((peak.4 - 1.0).abs() < 1e-9 && (peak.2 - k.z).abs() < 1e-9);
        let late = k.at(k.delay + 0.85).unwrap();
        assert!(late.4 < 0.1 && late.1 < k.y, "fading and drifting up");
    }

    use super::*;

    fn land_time(hz: f64) -> f64 {
        let mut f = Fall::new(0.0, 1000.0, 1040.0);
        let mut t = 0.0;
        while !f.step(1.0 / hz) { t += 1.0 / hz; }
        t
    }

    #[test]
    fn fall_is_refresh_rate_independent() {
        let (a, b, c) = (land_time(60.0), land_time(144.0), land_time(240.0));
        // analytic: sqrt(2*1000/2600) = 0.877 s; discrete steps land within one 60 Hz frame of it
        for t in [a, b, c] { assert!((t - 0.877).abs() < 1.0 / 60.0 + 0.005, "{t}"); }
    }

    #[test]
    fn stall_frames_do_not_teleport() {
        let mut f = Fall::new(0.0, 1e9, 1040.0);
        f.step(2.0);   // a 2 s hitch counts as 50 ms
        assert!((f.v - 2600.0 * 0.05).abs() < 1e-9);
    }

    #[test]
    fn already_on_floor_lands_at_once() {
        let mut f = Fall::new(999.0, 1000.0, 1040.0);
        assert!(f.step(0.016) && f.y == 1000.0);
    }

    #[test]
    fn drag_and_physics() {
        assert_eq!(drag_pos((500, 400), (120, 300)), (380, 100));
        assert_eq!(physics_delta((0, 0), (500, -10), 1.5), (180.0, -10.0));
    }
}

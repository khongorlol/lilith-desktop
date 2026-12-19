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

#[cfg(test)]
mod tests {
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

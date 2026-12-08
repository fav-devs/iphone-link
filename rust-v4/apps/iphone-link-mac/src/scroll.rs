//! Scroll wheel and trackpad scrolling as iPhone swipes.
//!
//! A scroll puts a finger down where the pointer is and moves it with the
//! scroll deltas, so the page follows the trackpad the way it follows a finger.
//! The finger lifts after a short pause, and iOS adds its own momentum. Before
//! it would run off the picture it lifts and starts again from where it began.
//!
//! Works in normalized picture coordinates (0..=1 of the picture as shown);
//! the caller maps them to the digitizer for the current rotation. Pure Rust,
//! tested on any host.

/// A finger event to send: contact flag and normalized position.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Finger {
    pub down: bool,
    pub nx: f32,
    pub ny: f32,
}

/// Lift the finger after this long without scroll events.
pub const IDLE_RELEASE_MS: u64 = 70;
/// Keep the finger this far inside the picture's edges.
const EDGE: f32 = 0.04;

#[derive(Debug, Default)]
pub struct ScrollGesture {
    active: bool,
    start: (f32, f32),
    cur: (f32, f32),
    last_ms: u64,
}

impl ScrollGesture {
    #[cfg(test)]
    fn is_active(&self) -> bool {
        self.active
    }

    /// One scroll event. `at` is the pointer in normalized picture
    /// coordinates; `dx`/`dy` are Slint's scroll deltas in logical pixels;
    /// `shown_w`/`shown_h` the picture's size on screen; `speed_pct` 30..=200.
    pub fn on_scroll(
        &mut self,
        at: (f32, f32),
        dx: f32,
        dy: f32,
        shown_w: f32,
        shown_h: f32,
        speed_pct: u32,
        now_ms: u64,
    ) -> Vec<Finger> {
        let mut out = Vec::new();
        if shown_w <= 0.0 || shown_h <= 0.0 || (dx == 0.0 && dy == 0.0) {
            return out;
        }
        let scale = speed_pct.clamp(30, 200) as f32 / 100.0;
        // Content moves the way the finger does, and Slint's deltas already
        // follow the Mac's scroll direction setting.
        let mx = dx * scale / shown_w;
        let my = dy * scale / shown_h;
        if !self.active {
            let sx = at.0.clamp(0.15, 0.85);
            let sy = at.1.clamp(0.15, 0.85);
            self.start = (sx, sy);
            self.cur = (sx, sy);
            self.active = true;
            out.push(Finger { down: true, nx: sx, ny: sy });
        }
        let mut nx = self.cur.0 + mx;
        let mut ny = self.cur.1 + my;
        let outside = |v: f32| !(EDGE..=1.0 - EDGE).contains(&v);
        if outside(nx) || outside(ny) {
            // Lift at the edge and put the finger back where it started, so a
            // long scroll keeps going.
            let ex = nx.clamp(EDGE, 1.0 - EDGE);
            let ey = ny.clamp(EDGE, 1.0 - EDGE);
            out.push(Finger { down: true, nx: ex, ny: ey });
            out.push(Finger { down: false, nx: ex, ny: ey });
            let (sx, sy) = self.restart_point(mx, my);
            out.push(Finger { down: true, nx: sx, ny: sy });
            nx = sx;
            ny = sy;
            self.start = (sx, sy);
        }
        self.cur = (nx, ny);
        self.last_ms = now_ms;
        out.push(Finger { down: true, nx, ny });
        out
    }

    /// Where to put the finger down again after running into an edge: the
    /// side the motion comes from, so there is room to keep going.
    fn restart_point(&self, mx: f32, my: f32) -> (f32, f32) {
        let pick = |m: f32, start: f32| {
            if m > 0.0 {
                0.2
            } else if m < 0.0 {
                0.8
            } else {
                start
            }
        };
        if mx.abs() > my.abs() {
            (pick(mx, self.start.0), self.start.1)
        } else {
            (self.start.0, pick(my, self.start.1))
        }
    }

    /// Call regularly (e.g. every 16 ms). Returns the lift when the scroll
    /// has paused long enough.
    pub fn on_tick(&mut self, now_ms: u64) -> Option<Finger> {
        if self.active && now_ms.saturating_sub(self.last_ms) >= IDLE_RELEASE_MS {
            self.active = false;
            return Some(Finger {
                down: false,
                nx: self.cur.0,
                ny: self.cur.1,
            });
        }
        None
    }

    /// Ends a gesture at once (e.g. when a click starts a real touch).
    pub fn cancel(&mut self) -> Option<Finger> {
        if self.active {
            self.active = false;
            return Some(Finger {
                down: false,
                nx: self.cur.0,
                ny: self.cur.1,
            });
        }
        None
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn scroll_moves_finger_then_lifts_when_idle() {
        let mut g = ScrollGesture::default();
        let ev = g.on_scroll((0.5, 0.5), 0.0, -40.0, 400.0, 800.0, 100, 0);
        assert_eq!(ev.first(), Some(&Finger { down: true, nx: 0.5, ny: 0.5 }));
        let last = ev.last().unwrap();
        assert!((last.ny - (0.5 - 40.0 / 800.0)).abs() < 1e-6);
        assert!(g.on_tick(30).is_none());
        let up = g.on_tick(100).unwrap();
        assert!(!up.down);
        assert!(!g.is_active());
    }

    #[test]
    fn long_scroll_restarts_inside_the_picture() {
        let mut g = ScrollGesture::default();
        let mut downs = 0;
        let mut ups = 0;
        for i in 0..100 {
            for f in g.on_scroll((0.5, 0.5), 0.0, -30.0, 400.0, 800.0, 100, i * 10) {
                assert!((0.0..=1.0).contains(&f.ny));
                if f.down {
                    downs += 1;
                } else {
                    ups += 1;
                }
            }
        }
        assert!(ups >= 2, "lifted at the edge");
        assert!(downs > ups);
    }

    #[test]
    fn speed_scales_and_zero_is_ignored() {
        let mut g = ScrollGesture::default();
        assert!(g.on_scroll((0.5, 0.5), 0.0, 0.0, 400.0, 800.0, 100, 0).is_empty());
        let ev = g.on_scroll((0.5, 0.5), 40.0, 0.0, 400.0, 800.0, 200, 0);
        let last = ev.last().unwrap();
        assert!((last.nx - (0.5 + 80.0 / 400.0)).abs() < 1e-6);
        assert!(g.cancel().is_some());
        assert!(g.cancel().is_none());
    }
}

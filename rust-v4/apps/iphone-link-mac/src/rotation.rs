//! Picture rotation shared by the UI, the video thread and the button code:
//! auto-rotate for landscape apps (the Windows app's content heuristics) and
//! the Rotate buttons.

use std::sync::atomic::{AtomicBool, AtomicU32, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Instant;

use iphone_link_apple::diag_log;
use iphone_link_video::autorotate::{HevcAutoRotateTracker, ProbeGrid120x260};

/// Rotation shared between the UI and the video thread.
pub struct Rotation {
    auto: AtomicBool,
    /// The rotation frames are drawn with (0 or 270 from auto-rotate; any
    /// multiple of 90 by hand).
    current: AtomicU32,
    tracker: Mutex<HevcAutoRotateTracker>,
    clock: Instant,
}

impl Rotation {
    pub fn new(auto: bool) -> Arc<Rotation> {
        Arc::new(Rotation {
            auto: AtomicBool::new(auto),
            current: AtomicU32::new(0),
            tracker: Mutex::new(HevcAutoRotateTracker::new()),
            clock: Instant::now(),
        })
    }

    fn now_ms(&self) -> u64 {
        self.clock.elapsed().as_millis() as u64
    }

    pub fn current(&self) -> u32 {
        self.current.load(Ordering::Relaxed)
    }

    pub fn auto(&self) -> bool {
        self.auto.load(Ordering::Relaxed)
    }

    pub fn set_auto(&self, on: bool) {
        self.auto.store(on, Ordering::Relaxed);
        if let Ok(mut t) = self.tracker.lock() {
            t.reset();
        }
        if !on {
            self.current.store(0, Ordering::Relaxed);
        }
    }

    /// The Rotate button: portrait <-> landscape. Auto-rotate leaves it alone
    /// for 30 s, as on Windows.
    pub fn toggle_by_hand(&self) -> u32 {
        let next = if self.current() == 0 { 270 } else { 0 };
        self.current.store(next, Ordering::Relaxed);
        if let Ok(mut t) = self.tracker.lock() {
            t.notify_manual_override(self.now_ms(), next != 0);
        }
        diag_log::record("rotate", &format!("manual {next}"));
        next
    }

    /// The Windows "cycle rotation" action: a quarter turn clockwise.
    pub fn cycle_by_hand(&self) -> u32 {
        let next = (self.current() + 90) % 360;
        self.current.store(next, Ordering::Relaxed);
        if let Ok(mut t) = self.tracker.lock() {
            t.notify_manual_override(self.now_ms(), next != 0);
        }
        diag_log::record("rotate", &format!("manual {next}"));
        next
    }

    /// Home or App Switcher pressed: back to portrait now.
    pub fn notify_home(&self) {
        if let Ok(mut t) = self.tracker.lock() {
            t.notify_nav_home_recent(self.now_ms());
        }
        if self.auto() {
            self.current.store(0, Ordering::Relaxed);
        }
    }

    pub fn reset(&self) {
        if let Ok(mut t) = self.tracker.lock() {
            t.reset();
        }
        self.current.store(0, Ordering::Relaxed);
    }

    /// Feeds one probe sample; updates the rotation on a transition.
    pub fn sample(&self, grid: &ProbeGrid120x260, w: u32, h: u32) {
        if !self.auto() {
            return;
        }
        let now = self.now_ms();
        let Ok(mut t) = self.tracker.lock() else { return };
        if let Some(deg) = t.update_sample(grid, w, h, now, false) {
            let deg = u32::from(deg);
            self.current.store(deg, Ordering::Relaxed);
            diag_log::record("rotate", &format!("auto {deg} ({})", t.last_reason()));
        }
    }
}

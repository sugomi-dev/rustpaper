//! Degraded WE, from the frame rate (docs/ENGINE.md, "Switching wallpapers
//! never opens or closes windows").
//!
//! WE degrades after many windows opened and closed: its windows come up
//! black, or pixelated with a wrong clock, at ~3 fps, while they still
//! exist. The watchdog only restarted WE when windows went missing, so a
//! degraded WE stayed until the next restart. This watches each WE window's
//! rate (the mirror's frames per minute): a window that played at
//! [`HEALTHY_FPS`] or more and then, while nothing paused it, delivered under
//! [`DEGRADED_FPS`] for [`STRIKES`] minutes in a row means WE degraded. A
//! wallpaper that is slow from the start never counts (it never was
//! healthy), and every restart waits [`COOLDOWN`] before the next.

use std::collections::HashMap;
use std::time::{Duration, Instant};

/// A window that reached this rate is known to play normally.
pub const HEALTHY_FPS: f64 = 15.0;
/// Under this, a once healthy window is degraded (seen: ~3 fps).
pub const DEGRADED_FPS: f64 = 4.0;
/// Minutes in a row under [`DEGRADED_FPS`] before WE restarts.
pub const STRIKES: u32 = 2;
/// Between two restarts for a degraded WE.
pub const COOLDOWN: Duration = Duration::from_secs(15 * 60);

#[derive(Default)]
struct Window {
    /// The wallpaper it plays (a new one starts over).
    project: String,
    healthy: bool,
    strikes: u32,
}

#[derive(Default)]
pub struct Health {
    windows: HashMap<String, Window>,
    last_restart: Option<Instant>,
}

/// One window's minute: its rate, the wallpaper, and whether that minute
/// counts (WE's own window, on the desktop, never paused).
pub struct Sample<'a> {
    pub title: &'a str,
    pub project: &'a str,
    pub fps: f64,
    pub counts: bool,
}

impl Health {
    /// Records a minute of samples; true when WE degraded and should
    /// restart now (the caller restarts it).
    pub fn observe(&mut self, samples: &[Sample], now: Instant) -> bool {
        let mut degraded = None;
        for s in samples {
            let w = self.windows.entry(s.title.to_string()).or_default();
            if w.project != s.project {
                *w = Window {
                    project: s.project.to_string(),
                    ..Window::default()
                };
            }
            if !s.counts {
                w.strikes = 0;
                continue;
            }
            if s.fps >= HEALTHY_FPS {
                w.healthy = true;
            }
            if w.healthy && s.fps < DEGRADED_FPS {
                w.strikes += 1;
                if w.strikes >= STRIKES {
                    degraded = Some((s.title, s.fps));
                }
            } else {
                w.strikes = 0;
            }
        }
        let Some((title, fps)) = degraded else {
            return false;
        };
        if self
            .last_restart
            .is_some_and(|t| now.duration_since(t) < COOLDOWN)
        {
            return false;
        }
        eprintln!(
            "watchdog: {title} dropped to {fps:.1} fps for {STRIKES} minutes: Wallpaper Engine degraded, restarting it"
        );
        self.last_restart = Some(now);
        // every window starts over with the new WE
        self.windows.clear();
        true
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn minute(h: &mut Health, fps: f64, counts: bool, at: Instant) -> bool {
        h.observe(
            &[Sample {
                title: "rustpaper-DP-1",
                project: "/w/1/project.json",
                fps,
                counts,
            }],
            at,
        )
    }

    #[test]
    fn a_healthy_window_that_drops_restarts_we_once() {
        let mut h = Health::default();
        let t = Instant::now();
        assert!(!minute(&mut h, 60.0, true, t));
        assert!(
            !minute(&mut h, 3.0, true, t),
            "one slow minute is not enough"
        );
        assert!(minute(&mut h, 3.0, true, t));
        // the new WE starts over: healthy again first
        assert!(!minute(&mut h, 3.0, true, t));
        assert!(!minute(&mut h, 3.0, true, t));
    }

    #[test]
    fn slow_from_the_start_or_paused_never_counts() {
        let mut h = Health::default();
        let t = Instant::now();
        for _ in 0..5 {
            assert!(!minute(&mut h, 2.0, true, t), "never healthy");
        }
        let mut h = Health::default();
        assert!(!minute(&mut h, 60.0, true, t));
        for _ in 0..5 {
            assert!(!minute(&mut h, 0.0, false, t), "paused minutes");
        }
        assert!(!minute(&mut h, 3.0, true, t));
        assert!(!minute(&mut h, 0.0, false, t), "a pause resets the strikes");
        assert!(!minute(&mut h, 3.0, true, t));
    }

    #[test]
    fn restarts_wait_for_the_cooldown() {
        let mut h = Health::default();
        let t = Instant::now();
        minute(&mut h, 60.0, true, t);
        minute(&mut h, 1.0, true, t);
        assert!(minute(&mut h, 1.0, true, t));
        let soon = t + Duration::from_secs(60);
        minute(&mut h, 60.0, true, soon);
        minute(&mut h, 1.0, true, soon);
        assert!(!minute(&mut h, 1.0, true, soon), "within the cooldown");
        // still degraded once the cooldown ran out: restarts then
        let later = t + COOLDOWN;
        assert!(minute(&mut h, 1.0, true, later));
    }

    #[test]
    fn a_new_wallpaper_starts_over() {
        let mut h = Health::default();
        let t = Instant::now();
        minute(&mut h, 60.0, true, t);
        let other = |h: &mut Health| {
            h.observe(
                &[Sample {
                    title: "rustpaper-DP-1",
                    project: "/w/2/project.json",
                    fps: 3.0,
                    counts: true,
                }],
                t,
            )
        };
        assert!(!other(&mut h));
        assert!(!other(&mut h), "never healthy with this wallpaper");
    }
}

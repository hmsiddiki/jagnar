//! Owner 2026-12-22: how much of Jagnar's main window other apps cover, so the big face can become the floating head
//! while it is out of sight and come back when the user returns. Read from the system's own window list (front first);
//! no picture is taken and no window names are kept.

use crate::screen::Rect;

/// Grid points across the window: enough to tell a corner from a half, cheap enough to ask every second or two.
const GRID_X: i32 = 24;
const GRID_Y: i32 = 14;

/// The share (0.0 to 1.0) of `ours` under the windows in `above`. Points, not summed areas, so windows overlapping
/// each other are not counted twice.
pub fn covered_share(ours: &Rect, above: &[Rect]) -> f64 {
    if ours.width <= 0 || ours.height <= 0 {
        return 1.0;
    }
    let mut hidden = 0;
    for gy in 0..GRID_Y {
        for gx in 0..GRID_X {
            let x = ours.x + (2 * gx + 1) * ours.width / (2 * GRID_X);
            let y = ours.y + (2 * gy + 1) * ours.height / (2 * GRID_Y);
            if above
                .iter()
                .any(|r| x >= r.x && x < r.x + r.width && y >= r.y && y < r.y + r.height)
            {
                hidden += 1;
            }
        }
    }
    f64::from(hidden) / f64::from(GRID_X * GRID_Y)
}

/// Whether two places are the same window's, give or take its frame and shadow.
fn about_same(a: &Rect, b: &Rect) -> bool {
    const SLACK: i32 = 40;
    (a.x - b.x).abs() <= SLACK
        && (a.y - b.y).abs() <= SLACK
        && (a.width - b.width).abs() <= 2 * SLACK
        && (a.height - b.height).abs() <= 2 * SLACK
}

/// From the windows front first: the other apps' windows in front of ours (`own` = this process). Ours is the first
/// window of this process at about our place, else its first window at all; not in the list at all = not on screen
/// (another desktop), which is fully hidden.
pub fn others_above(front: &[(u32, Rect)], own: u32, ours: &Rect) -> Option<Vec<Rect>> {
    let at = front
        .iter()
        .position(|(p, r)| *p == own && about_same(r, ours))
        .or_else(|| front.iter().position(|(p, _)| *p == own))?;
    Some(
        front[..at]
            .iter()
            .filter(|(p, _)| *p != own)
            .map(|(_, r)| r.clone())
            .collect(),
    )
}

/// The share of the main window that is out of sight: 1.0 when minimized, hidden or on another desktop; None where
/// other windows cannot be known (Wayland).
#[cfg(feature = "desktop")]
pub fn main_window_covered(w: &tauri::WebviewWindow) -> Option<f64> {
    if w.is_minimized().unwrap_or(false) || !w.is_visible().unwrap_or(true) {
        return Some(1.0);
    }
    let pos = w.outer_position().ok()?;
    let size = w.outer_size().ok()?;
    let mut ours = Rect {
        x: pos.x,
        y: pos.y,
        width: size.width as i32,
        height: size.height as i32,
    };
    // The Mac's window list is in points.
    if cfg!(target_os = "macos") {
        let s = w.scale_factor().unwrap_or(1.0);
        ours = Rect {
            x: (f64::from(ours.x) / s).round() as i32,
            y: (f64::from(ours.y) / s).round() as i32,
            width: (f64::from(ours.width) / s).round() as i32,
            height: (f64::from(ours.height) / s).round() as i32,
        };
    }
    let front = crate::screen::front_windows()?;
    Some(match others_above(&front, std::process::id(), &ours) {
        Some(above) => covered_share(&ours, &above),
        None => 1.0,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn r(x: i32, y: i32, width: i32, height: i32) -> Rect {
        Rect {
            x,
            y,
            width,
            height,
        }
    }

    #[test]
    fn nothing_above_is_in_sight() {
        assert_eq!(covered_share(&r(0, 0, 1200, 800), &[]), 0.0);
    }

    #[test]
    fn a_window_over_half_covers_half_and_overlaps_count_once() {
        let ours = r(0, 0, 1200, 800);
        let left = r(0, 0, 600, 800);
        let s = covered_share(&ours, &[left.clone(), left]);
        assert!((s - 0.5).abs() < 0.01, "{s}");
        assert_eq!(covered_share(&ours, &[r(-50, -50, 1400, 900)]), 1.0);
    }

    #[test]
    fn only_other_apps_in_front_of_our_window_count() {
        let ours = r(100, 100, 1000, 700);
        let front = vec![
            (7, r(0, 0, 500, 500)),      // another app, in front
            (42, r(900, 700, 168, 168)), // our own floating face: not counted
            (42, r(102, 98, 1000, 700)), // our main window
            (9, r(0, 0, 2000, 2000)),    // behind us
        ];
        let above = others_above(&front, 42, &ours).unwrap();
        assert_eq!(above, vec![r(0, 0, 500, 500)]);
    }

    #[test]
    fn our_window_not_on_screen_is_fully_hidden() {
        assert!(others_above(&[(7, r(0, 0, 10, 10))], 42, &r(0, 0, 10, 10)).is_none());
    }
}

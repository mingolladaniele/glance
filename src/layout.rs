//! Panel placement next to the tray icon, ported from focusdot v0.2.0 (`src/layout.rs`).

#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub struct Rect {
    pub left: i32,
    pub top: i32,
    pub right: i32,
    pub bottom: i32,
}

impl Rect {
    pub fn width(self) -> i32 {
        self.right - self.left
    }

    pub fn height(self) -> i32 {
        self.bottom - self.top
    }

    fn overlaps(self, other: Rect) -> bool {
        self.left < other.right
            && other.left < self.right
            && self.top < other.bottom
            && other.top < self.bottom
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub enum Edge {
    Left,
    Top,
    Right,
    #[default]
    Bottom,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Taskbar {
    pub edge: Edge,
    pub rect: Rect,
}

pub fn edge_from_abe(u_edge: u32) -> Edge {
    match u_edge {
        0 => Edge::Left,
        1 => Edge::Top,
        2 => Edge::Right,
        _ => Edge::Bottom,
    }
}

pub fn usable_area(monitor: Rect, work: Rect, taskbar: Option<Taskbar>) -> Rect {
    if work.width() < monitor.width() || work.height() < monitor.height() {
        return work;
    }
    let Some(tb) = taskbar.filter(|tb| tb.rect.overlaps(monitor)) else {
        return work;
    };
    match tb.edge {
        Edge::Bottom => Rect {
            bottom: (monitor.bottom - tb.rect.height()).max(monitor.top),
            ..monitor
        },
        Edge::Top => Rect {
            top: (monitor.top + tb.rect.height()).min(monitor.bottom),
            ..monitor
        },
        Edge::Left => Rect {
            left: (monitor.left + tb.rect.width()).min(monitor.right),
            ..monitor
        },
        Edge::Right => Rect {
            right: (monitor.right - tb.rect.width()).max(monitor.left),
            ..monitor
        },
    }
}

pub fn icon_edge(icon: Rect, usable: Rect, fallback: Edge) -> Edge {
    let cx = (icon.left + icon.right) / 2;
    let cy = (icon.top + icon.bottom) / 2;
    if cx >= usable.right {
        Edge::Right
    } else if cx < usable.left {
        Edge::Left
    } else if cy >= usable.bottom {
        Edge::Bottom
    } else if cy < usable.top {
        Edge::Top
    } else {
        fallback
    }
}

fn clamp_span(start: i32, len: i32, lo: i32, hi: i32) -> i32 {
    start.min(hi - len).max(lo)
}

pub fn popup_near_icon(
    icon: Rect,
    edge: Edge,
    usable: Rect,
    size: (i32, i32),
    focus: (i32, i32),
    margin: i32,
) -> (i32, i32) {
    let (w, h) = size;
    let cx = (icon.left + icon.right) / 2;
    let cy = (icon.top + icon.bottom) / 2;
    let (lo_x, hi_x) = (usable.left + margin, usable.right - margin);
    let (lo_y, hi_y) = (usable.top + margin, usable.bottom - margin);
    let (x, y) = match edge {
        Edge::Right => (icon.left.min(usable.right) - margin - w, cy - focus.1),
        Edge::Left => (icon.right.max(usable.left) + margin, cy - focus.1),
        Edge::Bottom => (cx - focus.0, icon.top.min(usable.bottom) - margin - h),
        Edge::Top => (cx - focus.0, icon.bottom.max(usable.top) + margin),
    };
    (clamp_span(x, w, lo_x, hi_x), clamp_span(y, h, lo_y, hi_y))
}

#[cfg(test)]
mod tests {
    use super::*;

    const fn r(left: i32, top: i32, right: i32, bottom: i32) -> Rect {
        Rect {
            left,
            top,
            right,
            bottom,
        }
    }

    const MON: Rect = r(0, 0, 1920, 1080);
    const SIZE: (i32, i32) = (450, 700);
    const FOCUS: (i32, i32) = (225, 26);

    #[test]
    fn right_taskbar_opens_left_of_icon_level_with_it() {
        let usable = r(0, 0, 1860, 1080);
        let icon = r(1860, 300, 1920, 335);
        let edge = icon_edge(icon, usable, Edge::Bottom);
        assert_eq!(edge, Edge::Right);
        let (x, y) = popup_near_icon(icon, edge, usable, SIZE, FOCUS, 15);
        assert_eq!(x, 1860 - 15 - 450);
        assert_eq!(y, 317 - 26);
    }

    #[test]
    fn right_taskbar_icon_near_bottom_is_clamped_inside() {
        let usable = r(0, 0, 1860, 1080);
        let icon = r(1860, 874, 1920, 909);
        let (x, y) = popup_near_icon(icon, Edge::Right, usable, SIZE, FOCUS, 15);
        assert_eq!(x, 1395);
        assert_eq!(y, 1080 - 15 - 700);
    }

    #[test]
    fn bottom_top_left_edges() {
        let icon = r(1700, 1032, 1740, 1080);
        let usable = r(0, 0, 1920, 1032);
        assert_eq!(icon_edge(icon, usable, Edge::Left), Edge::Bottom);
        assert_eq!(
            popup_near_icon(icon, Edge::Bottom, usable, SIZE, FOCUS, 15),
            (1920 - 15 - 450, 1032 - 15 - 700)
        );
        let usable = r(0, 48, 1920, 1080);
        let icon = r(1700, 0, 1740, 48);
        assert_eq!(icon_edge(icon, usable, Edge::Left), Edge::Top);
        assert_eq!(
            popup_near_icon(icon, Edge::Top, usable, SIZE, FOCUS, 15),
            (1455, 63)
        );
        let usable = r(60, 0, 1920, 1080);
        let icon = r(0, 900, 60, 935);
        assert_eq!(icon_edge(icon, usable, Edge::Bottom), Edge::Left);
        assert_eq!(
            popup_near_icon(icon, Edge::Left, usable, SIZE, FOCUS, 15),
            (75, 1080 - 15 - 700)
        );
    }

    #[test]
    fn second_monitor_with_negative_coordinates() {
        let usable = r(-1920, 0, -60, 1080);
        let icon = r(-60, 200, 0, 235);
        let edge = icon_edge(icon, usable, Edge::Bottom);
        assert_eq!(edge, Edge::Right);
        let (x, _) = popup_near_icon(icon, edge, usable, SIZE, FOCUS, 15);
        assert_eq!(x, -60 - 15 - 450);
    }

    #[test]
    fn overflow_icon_inside_area_uses_shell_edge() {
        let usable = r(0, 0, 1860, 1080);
        let icon = r(1700, 900, 1740, 940);
        assert_eq!(icon_edge(icon, usable, Edge::Right), Edge::Right);
    }

    #[test]
    fn autohide_taskbar_is_subtracted() {
        let tb = Taskbar {
            edge: Edge::Right,
            rect: r(1860, 0, 1920, 1080),
        };
        assert_eq!(usable_area(MON, MON, Some(tb)), r(0, 0, 1860, 1080));
        let work = r(0, 0, 1860, 1080);
        assert_eq!(usable_area(MON, work, Some(tb)), work);
        assert_eq!(edge_from_abe(2), Edge::Right);
    }
}

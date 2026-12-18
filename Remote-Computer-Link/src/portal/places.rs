//! The monitors of a screen-cast session, where they are on the desktop.
//!
//! The rules:
//!
//! 1. **Each stream is a monitor at its place**: its `position` and `size`,
//!    in the compositor's logical coordinates; a stream that says no
//!    position is at the origin, as a single monitor's is. The desktop is the
//!    union of them (`screen::bounds`).
//! 2. **A point of the desktop is a point of one stream**, relative to its
//!    position, as `NotifyPointerMotionAbsolute` takes it ([`on_stream`]):
//!    the stream that holds the point, or, for a point in a gap between
//!    monitors or past the desktop, the nearest point of the nearest stream.

use remote_computer_protocol::Desktop;

/// One monitor's stream: its PipeWire node and its place.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Place {
    /// The stream's PipeWire node, as the portal names it.
    pub node: u32,
    /// Where it is, and its size, in logical coordinates.
    pub place: Desktop,
}

/// A stream's place from what the portal says of it: rule 1. `None` for a
/// stream that says no size, or an empty one.
pub fn place(node: u32, position: Option<(i32, i32)>, size: Option<(i32, i32)>) -> Option<Place> {
    let (x, y) = position.unwrap_or((0, 0));
    let (width, height) = size?;
    let (width, height) = (u32::try_from(width).ok().filter(|width| *width > 0)?, u32::try_from(height).ok().filter(|height| *height > 0)?);
    Some(Place { node, place: Desktop { x, y, width, height } })
}

/// The stream a point of the desktop is on, and the point relative to the
/// stream's position: rule 2. `None` where there is no stream.
pub fn on_stream(places: &[Place], (x, y): (i32, i32)) -> Option<(u32, f64, f64)> {
    let nearest = |place: &Desktop| -> (i64, i64) {
        let (left, top) = (i64::from(place.x), i64::from(place.y));
        let (right, bottom) = (left + i64::from(place.width) - 1, top + i64::from(place.height) - 1);
        (i64::from(x).clamp(left, right), i64::from(y).clamp(top, bottom))
    };
    let distance = |place: &Desktop| {
        let (near_x, near_y) = nearest(place);
        (near_x - i64::from(x)).pow(2) + (near_y - i64::from(y)).pow(2)
    };
    let stream = places.iter().min_by_key(|stream| distance(&stream.place))?;
    let (near_x, near_y) = nearest(&stream.place);
    Some((stream.node, (near_x - i64::from(stream.place.x)) as f64, (near_y - i64::from(stream.place.y)) as f64))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::screen::bounds;

    /// A monitor left of and above the primary, the primary (scaled 2×:
    /// 3840×2160 pixels, 1920×1080 logical), and one right of it, lower,
    /// leaving gaps.
    fn three() -> Vec<Place> {
        vec![
            place(41, Some((-1280, -200)), Some((1280, 1024))).expect("a place"),
            place(42, Some((0, 0)), Some((1920, 1080))).expect("a place"),
            place(43, Some((1920, 300)), Some((1600, 900))).expect("a place"),
        ]
    }

    #[test]
    fn the_desktop_is_the_union_of_the_streams() {
        let places: Vec<Desktop> = three().iter().map(|stream| stream.place).collect();
        assert_eq!(bounds(&places), Some(Desktop { x: -1280, y: -200, width: 1280 + 1920 + 1600, height: 1400 }));
        // A single stream that says no position is at the origin.
        assert_eq!(place(7, None, Some((2560, 1440))), Some(Place { node: 7, place: Desktop { x: 0, y: 0, width: 2560, height: 1440 } }));
        // One with no size, or an empty one, is none.
        assert_eq!(place(7, Some((0, 0)), None), None);
        assert_eq!(place(7, Some((0, 0)), Some((0, 1080))), None);
        assert_eq!(place(7, Some((0, 0)), Some((-5, 1080))), None);
    }

    #[test]
    fn a_point_is_on_its_stream_relative_to_it() {
        let places = three();
        assert_eq!(on_stream(&places, (100, 50)), Some((42, 100.0, 50.0)));
        assert_eq!(on_stream(&places, (-1, -200)), Some((41, 1279.0, 0.0)));
        assert_eq!(on_stream(&places, (2000, 400)), Some((43, 80.0, 100.0)));
        // In the gap above the right monitor, beside the primary: the
        // primary's edge is nearest.
        assert_eq!(on_stream(&places, (1925, 100)), Some((42, 1919.0, 100.0)));
        // In the gap below the primary, under the right monitor's left edge:
        // the right monitor is nearest.
        assert_eq!(on_stream(&places, (1930, 1150)), Some((43, 10.0, 850.0)));
        // Past the desktop: the nearest stream's nearest point.
        assert_eq!(on_stream(&places, (-5000, 2000)), Some((41, 0.0, 1023.0)));
        assert_eq!(on_stream(&places, (99_999, 99_999)), Some((43, 1599.0, 899.0)));
        assert_eq!(on_stream(&[], (0, 0)), None);
    }
}

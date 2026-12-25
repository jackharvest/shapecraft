//! What a pen stroke drawn with Line is, while it's being drawn: a line, the arc it bends along, or the circle it
//! goes round. Worked out anew as the pen moves, so the shape is on the screen before the pen lifts.

use std::f64::consts::TAU;

use glam::DVec2;

#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub(super) enum Shape {
    #[default]
    Line,
    /// Half the arc's sweep, counter-clockwise positive: the angle from the way it sets off to its chord.
    Arc {
        half: f64,
    },
    Circle {
        center: DVec2,
        radius: f64,
    },
}

/// The shape of the stroke through `pts` (in the sketch, evenly spaced), `px` being a screen point's length there.
/// `was` is what it read as a moment ago: a shape is kept a little longer than it takes to get it, so it doesn't flicker.
pub(super) fn fit(pts: &[DVec2], px: f64, was: Shape, arcs: bool, circles: bool) -> Shape {
    let (Some(&a), Some(&b)) = (pts.first(), pts.last()) else { return Shape::Line };
    if !(px.is_finite() && px > 0.0) || pts.iter().any(|p| !p.is_finite()) {
        return Shape::Line;
    }
    let len: f64 = pts.windows(2).map(|w| w[0].distance(w[1])).sum();
    let turns = turns(pts, (len / 40.0).max(6.0 * px));
    let turned: f64 = turns.iter().map(|t| t.1).sum();
    if circles && let Some(circle) = circle(pts, px, turned, matches!(was, Shape::Circle { .. })) {
        return circle;
    }
    let was_arc = matches!(was, Shape::Arc { .. });
    if arcs && turns.len() >= 4 && !at_a_corner(&turns, len, turned, if was_arc { 0.8 } else { 0.7 }) {
        if a.distance(b) < 6.0 * px {
            // About to close: too short a chord to measure, so it stays what it was until it's a circle.
            return was;
        }
        if let Some(half) = arc(pts, px, len, turned, was_arc) {
            return Shape::Arc { half };
        }
    }
    Shape::Line
}

/// How much the stroke turns at points at least `step` apart: (how far along, angle).
fn turns(pts: &[DVec2], step: f64) -> Vec<(f64, f64)> {
    let mut knots: Vec<(f64, DVec2)> = Vec::new();
    let (mut along, mut last) = (0.0, None::<DVec2>);
    for &p in pts {
        along += last.map_or(0.0, |l| l.distance(p));
        last = Some(p);
        if knots.last().is_none_or(|(_, k)| k.distance(p) >= step) {
            knots.push((along, p));
        }
    }
    knots
        .windows(3)
        .map(|w| {
            let (u, v) = (w[1].1 - w[0].1, w[2].1 - w[1].1);
            (w[1].0, u.perp_dot(v).atan2(u.dot(v)))
        })
        .collect()
}

/// Whether more than `share` of the turning happens within a quarter of the stroke: a corner (a line swung round to fix
/// its angle, too), not an arc.
fn at_a_corner(turns: &[(f64, f64)], len: f64, turned: f64, share: f64) -> bool {
    turns.iter().any(|(from, _)| {
        let here: f64 = turns.iter().filter(|(s, _)| (*from..=from + len * 0.25).contains(s)).map(|t| t.1).sum();
        here.abs() > share * turned.abs()
    })
}

/// The circle a stroke goes round once it has come (nearly) back to where it began.
fn circle(pts: &[DVec2], px: f64, turned: f64, was: bool) -> Option<Shape> {
    if turned.abs() < if was { 3.9 } else { 4.4 } {
        return None;
    }
    let (center, radius) = through(pts)?;
    // Come round to where it began it can't be anything else, so it may be quite an egg: a circle as it looks on screen,
    // drawn in a tilted view, is one in the sketch.
    let round = was || pts.first()?.distance(*pts.last()?) < (0.45 * radius).max(12.0 * px);
    let off = rms(pts.iter().map(|p| p.distance(center) - radius));
    let closed = round || turned.abs() > 5.76;
    (closed && radius > 6.0 * px && off < if round { 0.3 } else { 0.22 } * radius).then_some(Shape::Circle { center, radius })
}

/// The circle nearest these points (least squares, Kåsa's).
fn through(pts: &[DVec2]) -> Option<(DVec2, f64)> {
    let n = pts.len() as f64;
    let middle = pts.iter().sum::<DVec2>() / n;
    let (mut xx, mut xy, mut yy, mut xz, mut yz, mut zz) = (0.0, 0.0, 0.0, 0.0, 0.0, 0.0);
    for p in pts {
        let d = *p - middle;
        let z = d.length_squared();
        xx += d.x * d.x;
        xy += d.x * d.y;
        yy += d.y * d.y;
        xz += d.x * z;
        yz += d.y * z;
        zz += z;
    }
    let det = xx * yy - xy * xy;
    if det <= 1e-12 * zz * zz {
        return None;
    }
    let c = DVec2::new(xz * yy - yz * xy, yz * xx - xz * xy) / (2.0 * det);
    let r = (c.length_squared() + zz / n).sqrt();
    (c.is_finite() && r.is_finite()).then_some((middle + c, r))
}

/// Half the sweep of the arc from the stroke's start to its end that bends as the stroke does; `None` where that is as
/// good as straight.
pub(super) fn bend(pts: &[DVec2], px: f64) -> Option<f64> {
    let len: f64 = pts.windows(2).map(|w| w[0].distance(w[1])).sum();
    let turned: f64 = turns(pts, (len / 40.0).max(6.0 * px)).iter().map(|t| t.1).sum();
    let half = half_sweep(pts, px, len, turned)?.clamp(-3.0, 3.0);
    let across = pts.first()?.distance(*pts.last()?);
    (across / 2.0 * (half.abs() / 2.0).tan() >= 2.5 * px).then_some(half)
}

/// Half the sweep of that arc for a stroke `len` long that turns by `turned`.
fn half_sweep(pts: &[DVec2], px: f64, len: f64, turned: f64) -> Option<f64> {
    let (a, b) = (*pts.first()?, *pts.last()?);
    // From any point of an arc, the way to its end is turned from the way out of its start by half its sweep.
    let (mut sum, mut weight, mut along, mut last) = (0.0, 0.0, 0.0, a);
    for &p in pts {
        along += last.distance(p);
        last = p;
        let (u, v) = (p - a, b - p);
        let w = u.length().min(v.length());
        if !(0.1 * len..=0.9 * len).contains(&along) || w < 2.0 * px {
            continue;
        }
        let half = u.perp_dot(v).atan2(u.dot(v));
        // Past three quarters of a turn it wraps: the whole turning says which side it's on.
        sum += w * (half + TAU * ((turned / 2.0 - half) / TAU).round());
        weight += w;
    }
    Some(sum / weight).filter(|half: &f64| half.is_finite())
}

/// The same, for a stroke that is an arc and nothing else.
fn arc(pts: &[DVec2], px: f64, len: f64, turned: f64, was: bool) -> Option<f64> {
    let (a, b) = (*pts.first()?, *pts.last()?);
    let half = half_sweep(pts, px, len, turned)?;
    let (least, bulge) = if was { (0.13, 3.0) } else { (0.2, 5.0) };
    if half.abs() < least || half.abs() > 3.0 || half * turned < 0.0 {
        return None;
    }
    let chord = b - a;
    let across = chord.length();
    if across / 2.0 * (half.abs() / 2.0).tan() < bulge * px {
        return None;
    }
    // It has to follow the stroke well, not just better than a line does.
    let side = chord.perp() / across;
    let radius = across / (2.0 * half.sin().abs());
    let center = (a + b) / 2.0 + side * half.signum() * radius * half.cos();
    let from_arc = rms(pts.iter().map(|p| p.distance(center) - radius));
    let from_line = rms(pts.iter().map(|p| (*p - a).dot(side)));
    (from_arc < (0.45 * from_line).max(1.5 * px)).then_some(half)
}

fn rms(off: impl Iterator<Item = f64>) -> f64 {
    let (sum, n) = off.fold((0.0, 0.0), |(s, n), d| (s + d * d, n + 1.0));
    if n > 0.0 { (sum / n).sqrt() } else { 0.0 }
}

#[cfg(test)]
mod tests {
    use super::{Shape, fit};
    use glam::{DVec2, dvec2};

    /// A hand's wobble: up to `by` either way, the same each run.
    fn shaky(pts: Vec<DVec2>, by: f64) -> Vec<DVec2> {
        let wave = |k: f64| (k * 0.9).sin() * 0.6 + (k * 0.37 + 1.0).sin() * 0.4;
        pts.into_iter().enumerate().map(|(k, p)| p + dvec2(wave(k as f64), wave(k as f64 + 40.0)) * by).collect()
    }

    /// Points 4 apart round an arc of radius `r` about the origin, from +X through `deg`.
    fn round(r: f64, deg: f64) -> Vec<DVec2> {
        let sweep = deg.to_radians();
        let n = (r * sweep.abs() / 4.0).ceil();
        (0..=n as usize).map(|k| DVec2::from_angle(sweep * k as f64 / n) * r).collect()
    }

    fn straight(a: DVec2, b: DVec2) -> Vec<DVec2> {
        let n = (a.distance(b) / 4.0).ceil();
        (0..=n as usize).map(|k| a.lerp(b, k as f64 / n)).collect()
    }

    /// The shape at each moment of a stroke, as it's drawn.
    fn drawn(pts: &[DVec2]) -> Vec<Shape> {
        let mut was = Shape::Line;
        (1..=pts.len())
            .map(|n| {
                was = fit(&pts[..n], 1.0, was, true, true);
                was
            })
            .collect()
    }

    #[test]
    fn a_straight_stroke_is_a_line_all_the_way() {
        for to in [dvec2(300.0, 0.0), dvec2(40.0, 25.0), dvec2(-200.0, 170.0)] {
            let pts = shaky(straight(DVec2::ZERO, to), 1.2);
            assert!(drawn(&pts).iter().all(|s| *s == Shape::Line), "{to}: {:?}", drawn(&pts).last());
        }
        // A slight bow, as a wrist makes.
        assert_eq!(drawn(&shaky(round(600.0, 14.0), 0.8)).last(), Some(&Shape::Line));
    }

    #[test]
    fn a_bent_stroke_is_the_arc_it_follows() {
        for (r, deg) in [(80.0, 60.0), (150.0, 90.0), (60.0, 180.0), (100.0, -120.0), (90.0, 230.0), (90.0, -230.0)] {
            let last = drawn(&shaky(round(r, deg), 1.0)).pop();
            let Some(Shape::Arc { half }) = last else { panic!("{r} {deg}: {last:?}") };
            assert!((half.to_degrees() * 2.0 - deg).abs() < 8.0, "{r} {deg}: {}", half.to_degrees() * 2.0);
        }
    }

    #[test]
    fn the_arc_is_there_while_the_pen_still_moves() {
        let pts = shaky(round(100.0, 120.0), 0.8);
        let at = drawn(&pts).iter().position(|s| matches!(s, Shape::Arc { .. }));
        assert!(at.is_some_and(|k| k * 2 < pts.len()), "at {at:?} of {}", pts.len());
    }

    #[test]
    fn a_closed_loop_is_a_circle_where_it_was_drawn() {
        for r in [15.0, 60.0, 200.0] {
            // Not quite closed, closed, and run on past the start; either way round.
            for deg in [335.0, 360.0, 400.0, -360.0] {
                let last = drawn(&shaky(round(r, deg), r * 0.03)).pop();
                let Some(Shape::Circle { center, radius }) = last else { panic!("{r} {deg}: {last:?}") };
                assert!(center.length() < 0.08 * r && (radius - r).abs() < 0.08 * r, "{r} {deg}: {center} {radius}");
            }
        }
        // An egg is a circle too.
        for flat in [0.75, 0.4] {
            let egg: Vec<DVec2> = round(80.0, 360.0).into_iter().map(|p| p * dvec2(1.0, flat)).collect();
            assert!(matches!(drawn(&egg).last(), Some(Shape::Circle { .. })), "{flat}");
        }
    }

    #[test]
    fn a_loop_goes_from_arc_to_circle_without_flickering() {
        let shapes = drawn(&shaky(round(80.0, 380.0), 1.0));
        let rank = |s: &Shape| match s {
            Shape::Line => 0,
            Shape::Arc { .. } => 1,
            Shape::Circle { .. } => 2,
        };
        let ranks: Vec<i32> = shapes.iter().map(rank).collect();
        assert!(ranks.windows(2).all(|w| w[1] >= w[0]), "{ranks:?}");
    }

    #[test]
    fn corners_and_steered_lines_stay_lines() {
        let mut corner = straight(DVec2::ZERO, dvec2(100.0, 0.0));
        corner.extend(straight(dvec2(100.0, 0.0), dvec2(100.0, 100.0)));
        assert_eq!(drawn(&corner).last(), Some(&Shape::Line));
        // Drawn out, then swung round about its start to fix its angle (#14).
        let mut swung = straight(DVec2::ZERO, dvec2(160.0, 0.0));
        swung.extend(round(160.0, 60.0));
        assert_eq!(drawn(&swung).last(), Some(&Shape::Line));
        // Out and pulled back.
        let mut back = straight(DVec2::ZERO, dvec2(200.0, 0.0));
        back.extend(straight(dvec2(200.0, 0.0), dvec2(120.0, 6.0)));
        assert_eq!(drawn(&back).last(), Some(&Shape::Line));
    }

    #[test]
    fn it_can_be_turned_off_and_takes_nonsense() {
        assert_eq!(fit(&round(80.0, 120.0), 1.0, Shape::Line, false, true), Shape::Line);
        assert_eq!(fit(&round(80.0, 360.0), 1.0, Shape::Line, false, false), Shape::Line);
        assert_eq!(fit(&[], 1.0, Shape::Line, true, true), Shape::Line);
        assert_eq!(fit(&[DVec2::NAN; 30], 1.0, Shape::Line, true, true), Shape::Line);
        assert_eq!(fit(&[DVec2::ONE; 30], 1.0, Shape::Line, true, true), Shape::Line);
        assert_eq!(fit(&round(80.0, 120.0), 0.0, Shape::Line, true, true), Shape::Line);
    }
}

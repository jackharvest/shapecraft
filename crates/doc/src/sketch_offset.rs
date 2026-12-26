//! A spline's copy at a distance, true all along it and not only at its points. The offset of a spline isn't a spline,
//! so the copy gets as many points as it takes to stay [`WITHIN`] of it. Where a bend is tighter than the distance the
//! offset crosses over itself: what lies past the crossing is nearer to the curve than the distance, so it goes, and two
//! pieces meet in a corner there.

use glam::DVec2;

use crate::sketch::{SketchEntity, spline_fit};
use crate::sketch_curve::Curve;
use crate::sketch_ops::offset;

/// How far (mm) the copy may stray from the true offset.
const WITHIN: f64 = 2e-3;
/// The most points one piece gets.
const MOST: usize = 240;
/// How fast the spacing of a copy's points may change along it.
const GENTLY: f64 = 0.35;

/// A copy of the curve moved sideways by `d`, as [`offset`] has it, a spline's exact: one curve, or a few that meet in
/// corners where the curve bends tighter than `d`. `None` when nothing is left of it.
pub fn offset_exact(e: &SketchEntity, d: f64) -> Option<Vec<SketchEntity>> {
    let own = match e {
        SketchEntity::Spline { points, handles, closed } => spline_fit(points, handles, *closed)?.params,
        SketchEntity::ControlSpline { poles } => (0..poles.len()).map(|i| i as f64 / (poles.len().max(2) - 1) as f64).collect(),
        _ => return offset(e, d).map(|e| vec![e]),
    };
    if !d.is_finite() {
        return None;
    }
    let side = Side::new(Curve::of(e)?, d, own.len());
    let runs = side.runs();
    // A gentle curve's copy keeps its points, and its handles.
    if let ([run], Some(same)) = (&runs[..], offset(e, d))
        && run.whole()
        && let Some(copy) = Curve::of(&same)
        && side.strays(&copy, &own, &own).iter().all(|far| *far <= WITHIN)
    {
        return Some(vec![same]);
    }
    let through = |points| SketchEntity::Spline { points, handles: Vec::new(), closed: false };
    let made: Vec<SketchEntity> = runs.iter().filter_map(|r| side.follow(r, &[])).map(through).collect();
    (!made.is_empty()).then_some(made)
}

/// A curve and the line beside it at a distance.
struct Side {
    curve: Curve,
    d: f64,
    /// Parameters all along the curve, and the points of both lines there.
    at: Vec<f64>,
    on: Vec<DVec2>,
    beside: Vec<DVec2>,
}

/// A part of the offset that stays, by parameter, and where it ends (a corner's two pieces share the very point).
#[derive(Clone, Copy, Debug)]
struct Run {
    from: (f64, DVec2),
    to: (f64, DVec2),
}

impl Run {
    fn whole(&self) -> bool {
        self.from.0 == 0.0 && self.to.0 == 1.0
    }
}

/// The distance from `p` to the segment.
fn to_segment(p: DVec2, a: DVec2, b: DVec2) -> f64 {
    let t = ((p - a).dot(b - a) / (b - a).length_squared().max(1e-300)).clamp(0.0, 1.0);
    p.distance(a.lerp(b, t))
}

impl Side {
    fn new(curve: Curve, d: f64, points: usize) -> Self {
        let steps = (points.saturating_sub(1) * 48).clamp(256, 1536);
        let at: Vec<f64> = (0..=steps).map(|k| k as f64 / steps as f64).collect();
        let on = at.iter().map(|&u| curve.at(u)).collect();
        let mut side = Self { curve, d, at, on, beside: Vec::new() };
        side.beside = side.at.iter().map(|&u| side.point(u)).collect();
        side
    }

    /// The direction the curve runs at `u`.
    fn way(&self, u: f64) -> DVec2 {
        let along = |h: f64| (self.curve.at((u + h).min(1.0)) - self.curve.at((u - h).max(0.0))).try_normalize();
        let exact = match &self.curve {
            Curve::Fit(f) => f.derivative(u).truncate().try_normalize(),
            _ => None,
        };
        exact.or_else(|| along(1e-6)).or_else(|| along(1e-3)).unwrap_or(DVec2::X)
    }

    /// The offset's point at `u`.
    fn point(&self, u: f64) -> DVec2 {
        self.curve.at(u) + self.way(u).perp() * self.d
    }

    /// How the offset's point moves with `u`.
    fn speed(&self, u: f64) -> DVec2 {
        let (a, b) = ((u - 1e-6).max(0.0), (u + 1e-6).min(1.0));
        (self.point(b) - self.point(a)) / (b - a)
    }

    /// Which of the steps the offset stays at: it runs the curve's way there, and no part of the curve is nearer than
    /// the distance.
    fn stays(&self) -> Vec<bool> {
        let last = self.at.len() - 1;
        // How far each chord is from the curve it stands for: a point that much nearer is measured again.
        let sags: Vec<f64> =
            (0..last).map(|k| self.curve.at((self.at[k] + self.at[k + 1]) / 2.0).distance((self.on[k] + self.on[k + 1]) / 2.0)).collect();
        (0..=last)
            .map(|i| {
                let (a, b) = (i.saturating_sub(1), (i + 1).min(last));
                let forward = (self.beside[b] - self.beside[a]).dot(self.on[b] - self.on[a]) > 0.0;
                let p = self.beside[i];
                let room = self.d.abs() * (1.0 - 1e-6) - 1e-9;
                forward
                    && (0..last).all(|k| {
                        let far = to_segment(p, self.on[k], self.on[k + 1]);
                        far >= room || far >= room - 2.0 * sags[k] && self.nearest_in(p, k) >= room
                    })
            })
            .collect()
    }

    /// The distance from `p` to the part of the curve between two steps.
    fn nearest_in(&self, p: DVec2, k: usize) -> f64 {
        let far = |u: f64| self.curve.at(u).distance(p);
        let (mut lo, mut hi) = (self.at[k], self.at[k + 1]);
        for _ in 0..40 {
            let third = (hi - lo) / 3.0;
            if far(lo + third) < far(hi - third) { hi -= third } else { lo += third }
        }
        far((lo + hi) / 2.0)
    }

    fn runs(&self) -> Vec<Run> {
        let stays = self.stays();
        let mut spans: Vec<(usize, usize)> = Vec::new();
        for (i, _) in stays.iter().enumerate().filter(|(_, s)| **s) {
            match spans.last_mut() {
                Some((_, to)) if *to + 1 == i => *to = i,
                _ => spans.push((i, i)),
            }
        }
        spans.retain(|(from, to)| to > from);
        let end = |i: usize| (self.at[i], self.beside[i]);
        let mut runs: Vec<Run> = spans.iter().map(|&(a, b)| Run { from: end(a), to: end(b) }).collect();
        for k in 1..runs.len() {
            if let Some((s, t)) = self.crossing(spans[k - 1], spans[k]) {
                let corner = self.point(s);
                (runs[k - 1].to, runs[k].from) = ((s, corner), (t, corner));
            }
        }
        // (The whole of a closed curve's ends where it starts.)
        let round = self.curve.comes_round();
        runs.retain(|r| r.to.0 - r.from.0 > 1e-6 && (r.from.1.distance(r.to.1) > 1e-6 || round && r.whole()));
        runs
    }

    /// Where the offset, past the end of one run, crosses itself before the start of the next.
    fn crossing(&self, a: (usize, usize), b: (usize, usize)) -> Option<(f64, f64)> {
        const NEAR: usize = 12;
        let last = self.at.len() - 1;
        let first = a.1.saturating_sub(NEAR).max(a.0)..(a.1 + NEAR).min(b.0);
        let second = b.0.saturating_sub(NEAR).max(a.1)..(b.0 + NEAR).min(b.1).min(last);
        let (mut s, mut t) = first.into_iter().find_map(|i| {
            second.clone().filter(|j| *j > i + 1).find_map(|j| {
                let (p, r) = (self.beside[i], self.beside[i + 1] - self.beside[i]);
                let (q, w) = (self.beside[j], self.beside[j + 1] - self.beside[j]);
                let den = r.perp_dot(w);
                let (x, y) = ((q - p).perp_dot(w) / den, (q - p).perp_dot(r) / den);
                let on = |v: f64| (-1e-9..=1.0 + 1e-9).contains(&v);
                (on(x) && on(y)).then(|| (self.at[i] + (self.at[i + 1] - self.at[i]) * x, self.at[j] + (self.at[j + 1] - self.at[j]) * y))
            })
        })?;
        let step = 1.0 / last as f64;
        for _ in 0..20 {
            let (gap, ds, dt) = (self.point(t) - self.point(s), self.speed(s), self.speed(t));
            let det = ds.perp_dot(dt);
            if det.abs() < 1e-12 || !det.is_finite() {
                break;
            }
            let (es, et) = (gap.perp_dot(dt) / det, gap.perp_dot(ds) / det);
            (s, t) = ((s + es.clamp(-step, step)).clamp(0.0, 1.0), (t + et.clamp(-step, step)).clamp(0.0, 1.0));
        }
        let corner = self.point(s);
        // (Where the curve itself crosses, the offset does too, near to it: no corner.)
        let clear = self.on.windows(2).all(|w| to_segment(corner, w[0], w[1]) > self.d.abs() * 0.98);
        (corner.distance(self.point(t)) < 1e-6 && clear && s < t && s > self.at[a.0] && t < self.at[b.1]).then_some((s, t))
    }

    /// How far `copy`, which passes this offset's points at `ours` where its own parameter is `theirs`, strays from it
    /// between each two of them.
    fn strays(&self, copy: &Curve, ours: &[f64], theirs: &[f64]) -> Vec<f64> {
        const EACH: usize = 6;
        let spans = ours.windows(2).zip(theirs.windows(2));
        let far = |o: &[f64], t: &[f64], k: usize| {
            let f = k as f64 / EACH as f64;
            let p = copy.at(t[0] + (t[1] - t[0]) * f);
            let mut u = o[0] + (o[1] - o[0]) * f;
            for _ in 0..6 {
                let along = self.speed(u);
                u = (u + ((p - self.point(u)).dot(along) / along.length_squared().max(1e-300)).clamp(o[0] - o[1], o[1] - o[0]))
                    .clamp(0.0, 1.0);
            }
            p.distance(self.point(u))
        };
        spans.map(|(o, t)| (1..EACH).map(|k| far(o, t, k)).fold(0.0, f64::max)).collect()
    }

    /// The run as a spline through as few points of the offset as keep it close enough: closer together in a bend, their
    /// spacing changing gently, and the first and last chords a quarter of what's beside them. That's how a spline
    /// through points runs evenly (its parameters go by the square root of the chords, the end ones counting half), and
    /// so follows best.
    ///
    /// It goes through the offset's points at `through`, too (none of them an end).
    fn follow(&self, run: &Run, through: &[f64]) -> Option<Vec<DVec2>> {
        let inside = self.at.iter().zip(&self.beside).filter(|(u, _)| **u > run.from.0 && **u < run.to.0).map(|(u, p)| (*u, *p));
        let line: Vec<(f64, DVec2)> = [run.from].into_iter().chain(inside).chain([run.to]).collect();
        let steps: Vec<f64> = line.windows(2).map(|w| w[0].1.distance(w[1].1).max(1e-12)).collect();
        let all: f64 = steps.iter().sum();
        // How far apart points may be at each step, by the bend there, and never much more than beside it.
        let mut apart: Vec<f64> = (0..line.len())
            .map(|i| {
                let bend = match (i.checked_sub(1).and_then(|h| line.get(h)), line.get(i + 1)) {
                    (Some(a), Some(b)) => (line[i].1 - a.1).angle_to(b.1 - line[i].1).abs() / (steps[i - 1] + steps[i]) * 2.0,
                    _ => 0.0,
                };
                1.0 / (bend + 2.0 / all).sqrt()
            })
            .collect();
        let each = apart.iter().copied().fold(f64::MAX, f64::min) / apart.iter().copied().fold(0.0, f64::max).max(1e-300);
        let slope = GENTLY * (1.0 - each) * apart.iter().copied().fold(0.0, f64::max) / (all / 8.0);
        for i in 1..apart.len() {
            apart[i] = apart[i].min(apart[i - 1] + slope * steps[i - 1]);
        }
        for i in (1..apart.len()).rev() {
            apart[i - 1] = apart[i - 1].min(apart[i] + slope * steps[i - 1]);
        }
        let mut gone = vec![0.0];
        for (i, step) in steps.iter().enumerate() {
            gone.push(gone.last().copied().unwrap_or(0.0) + step * 2.0 / (apart[i] + apart[i + 1]));
        }
        let length = gone.last().copied().unwrap_or(0.0);
        // The parameter a way along (counted in points' spacings).
        let after = |way: f64| {
            let k = gone.partition_point(|g| *g < way).clamp(1, line.len() - 1);
            let f = ((way - gone[k - 1]) / (gone[k] - gone[k - 1]).max(1e-300)).clamp(0.0, 1.0);
            line[k - 1].0 + (line[k].0 - line[k - 1].0) * f
        };
        let mut best: Option<(f64, Vec<DVec2>)> = None;
        let mut spans = 4;
        while spans < MOST {
            if spans < through.len() + 2 {
                spans += 1;
                continue;
            }
            let even = length / (spans as f64 - 1.5);
            let mut at: Vec<f64> = (0..=spans)
                .map(|i| match i {
                    0 => run.from.0,
                    _ if i == spans => run.to.0,
                    _ => after(even * (i as f64 - 0.75)),
                })
                .collect();
            if !take_in(&mut at, through) {
                spans += (spans / 4).max(1);
                continue;
            }
            let end = |i: usize, u: f64| {
                if i == 0 {
                    run.from.1
                } else if i == spans {
                    run.to.1
                } else {
                    self.point(u)
                }
            };
            let points: Vec<DVec2> = at.iter().enumerate().map(|(i, &u)| end(i, u)).collect();
            let Some(fit) = spline_fit(&points, &[], false) else { break };
            let theirs = fit.params.clone();
            let worst = self.strays(&Curve::Fit(Box::new(fit)), &at, &theirs).into_iter().fold(0.0, f64::max);
            if best.as_ref().is_none_or(|b| worst < b.0) {
                best = Some((worst, points));
            }
            if worst <= WITHIN {
                break;
            }
            spans += (spans / 4).max(1);
        }
        best.map(|(_, points)| points)
    }
}

/// Moves the nearest of the rising numbers `at` (never the first or last) to each one of `through`. False when two of
/// them have the same nearest.
fn take_in(at: &mut [f64], through: &[f64]) -> bool {
    let mut free = 1;
    through.iter().all(|&u| {
        let Some(last) = at.len().checked_sub(1) else { return false };
        let near = (free..last).min_by(|a, b| (at[*a] - u).abs().total_cmp(&(at[*b] - u).abs()));
        let Some(k) = near.filter(|k| at[k - 1] < u && u < at[k + 1]) else { return false };
        at[k] = u;
        free = k + 1;
        true
    })
}

/// A spline whose tangent handles are set, or that is closed, as one that is neither, through more points: the points, and
/// which of them each old one is. `None` for a curve there is nothing to fit.
pub(crate) fn without_handles(points: &[DVec2], handles: &[Option<DVec2>], closed: bool) -> Option<(Vec<DVec2>, Vec<u32>)> {
    let e = SketchEntity::Spline { points: points.to_vec(), handles: handles.to_vec(), closed };
    let own = spline_fit(points, handles, closed)?.params;
    let inner = own.get(1..own.len().checked_sub(1)?)?;
    let side = Side::new(Curve::of(&e)?, 0.0, own.len());
    let run = Run { from: (0.0, *points.first()?), to: (1.0, *points.last()?) };
    let mut new = side.follow(&run, inner)?;
    let last = new.len() - 1;
    let nearest = |p: DVec2, from: usize| (from..last).min_by(|a, b| new[*a].distance(p).total_cmp(&new[*b].distance(p)));
    let mut places = vec![0];
    for p in points.get(1..points.len() - 1)? {
        places.push(nearest(*p, places.last()? + 1)?);
    }
    places.push(last);
    for (p, k) in points.iter().zip(&places) {
        new[*k] = *p;
    }
    Some((new, places.into_iter().map(|k| k as u32).collect()))
}
#[cfg(test)]
#[allow(clippy::unwrap_used, clippy::panic)]
mod tests {
    use super::*;

    fn v(x: f64, y: f64) -> DVec2 {
        DVec2::new(x, y)
    }

    fn along(e: &SketchEntity, n: usize) -> Vec<DVec2> {
        let c = Curve::of(e).unwrap();
        (0..=n).map(|k| c.at(k as f64 / n as f64)).collect()
    }

    /// The least and the most the copies are away from the curve.
    fn spread(e: &SketchEntity, copies: &[SketchEntity]) -> (f64, f64) {
        let curve = along(e, 4000);
        let far = |p: DVec2| curve.windows(2).map(|w| to_segment(p, w[0], w[1])).fold(f64::MAX, f64::min);
        copies.iter().flat_map(|c| along(c, 120)).map(far).fold((f64::MAX, 0.0), |(lo, hi), f| (lo.min(f), hi.max(f)))
    }

    fn spline(points: &[(f64, f64)], handles: Vec<Option<DVec2>>) -> SketchEntity {
        SketchEntity::Spline { points: points.iter().map(|p| v(p.0, p.1)).collect(), handles, closed: false }
    }

    fn curves() -> Vec<SketchEntity> {
        let bent = [(0.0, 0.0), (4.0, 9.0), (12.0, 1.0), (20.0, 6.0)];
        vec![
            spline(&bent, Vec::new()),
            spline(&bent, vec![None, Some(v(1.8, 1.6))]),
            // A sharp bend at a handle, and a long flat curve.
            spline(&bent, vec![None, Some(v(-0.6, 0.4)), None, Some(v(3.0, 3.0))]),
            spline(&[(0.0, 0.0), (10.0, 14.0), (20.0, 0.0)], Vec::new()),
            spline(&[(0.0, 0.0), (100.0, 3.0), (200.0, -3.0), (300.0, 0.0), (400.0, 20.0)], Vec::new()),
            spline(&[(0.0, 0.0), (10.0, 5.0)], vec![Some(v(0.0, 6.0)), Some(v(0.0, 6.0))]),
            SketchEntity::ControlSpline { poles: vec![v(0.0, 0.0), v(3.0, 9.0), v(12.0, -4.0), v(20.0, 0.0)] },
        ]
    }

    #[test]
    fn a_copy_is_as_far_as_asked_all_along() {
        for (k, e) in curves().iter().enumerate() {
            for d in [0.05, 0.5, 1.0, 2.0, 5.0].into_iter().flat_map(|d| [d, -d]) {
                let made = offset_exact(e, d).unwrap_or_else(|| panic!("curve {k} by {d}"));
                let (lo, hi) = spread(e, &made);
                assert!(lo > d.abs() - 0.005 && hi < d.abs() + 0.005, "curve {k} by {d}: {lo} to {hi} away");
                let points = |m: &SketchEntity| if let SketchEntity::Spline { points, .. } = m { points.len() } else { 0 };
                assert!(made.iter().map(points).sum::<usize>() <= 80, "curve {k} by {d}: {made:?}");
            }
        }
    }

    #[test]
    fn a_spline_goes_on_without_its_handles() {
        for e in curves() {
            let SketchEntity::Spline { points, handles, .. } = &e else { continue };
            if handles.is_empty() {
                continue;
            }
            let (new, places) = without_handles(points, handles, false).unwrap();
            assert_eq!(places.iter().map(|k| new[*k as usize]).collect::<Vec<_>>(), *points, "its own points are among them");
            assert!(places.windows(2).all(|w| w[0] < w[1]) && new.len() < MOST);
            let plain = SketchEntity::Spline { points: new, handles: Vec::new(), closed: false };
            let far = spread(&e, std::slice::from_ref(&plain)).1.max(spread(&plain, std::slice::from_ref(&e)).1);
            assert!(far < 0.004, "{far} off for {points:?}");
        }
        assert!(without_handles(&[DVec2::ZERO], &[], false).is_none());
    }

    #[test]
    fn a_bend_tighter_than_the_distance_leaves_a_corner() {
        let e = spline(&[(0.0, 0.0), (10.0, 14.0), (20.0, 0.0)], Vec::new());
        let made = offset_exact(&e, -5.0).unwrap();
        let [SketchEntity::Spline { points: a, .. }, SketchEntity::Spline { points: b, .. }] = &made[..] else { panic!("{made:?}") };
        assert_eq!(a.last(), b.first(), "the two meet in one point");
        assert!((a.last().unwrap().x - 10.0).abs() < 1e-6, "in the middle");
        // The other side has no corner, and a gentle curve's copy keeps its number of points.
        assert_eq!(offset_exact(&e, 5.0).unwrap().len(), 1);
        let flat = spline(&[(0.0, 0.0), (100.0, 1.0), (200.0, 0.0)], Vec::new());
        assert!(matches!(&offset_exact(&flat, 0.1).unwrap()[..], [SketchEntity::Spline { points, .. }] if points.len() == 3));
        assert!(offset_exact(&e, f64::NAN).is_none());
        let line = SketchEntity::Line { a: v(0.0, 0.0), b: v(10.0, 0.0) };
        assert_eq!(offset_exact(&line, 2.0), offset(&line, 2.0).map(|l| vec![l]));
    }
}

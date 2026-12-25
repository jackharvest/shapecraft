//! The fit-point spline as the reference makes it, so a spline drawn here is the same curve in Shapr3D: a clamped
//! B-spline (cubic, lower with fewer points) through the points, each point's parameter set by the square root of
//! the chord before it with the first and last chords counting half, and the inner knots averaged from those
//! parameters. Measured on Shapr3D's own splines (4 and 6 points: poles to 1e-17, knots to 1e-16).
//!
//! A point can have its tangent set by a handle: the curve then gets one more pole and one more knot for it, the point's
//! parameter counting twice in the averages. Measured on screen (3 and 5 points, one or two set: half a pixel).

use glam::DVec3;

#[derive(Clone, Debug, PartialEq)]
pub struct Fit {
    pub degree: usize,
    pub poles: Vec<DVec3>,
    /// Every knot, ends repeated `degree + 1` times, 0 to 1.
    pub knots: Vec<f64>,
    /// Where the curve passes each point.
    pub params: Vec<f64>,
}

/// The most points a spline has, and the most poles it's built with.
pub const MOST: usize = 1000;

/// The spline through `points`; `None` for fewer than two, more than 1000, or two in the same place.
pub fn fit(points: &[DVec3]) -> Option<Fit> {
    fit_with(points, params_of(points)?)
}

/// How many times longer the derivative at a point (over the 0–1 parameter) is than its handle, for `n` points.
pub fn handle_scale(n: usize) -> f64 {
    2.0 * n as f64
}

/// The spline through `points` with the tangents some of them are given: `handles[i]` reaches from point `i` to the end
/// of its handle. Without any it's [`fit`]'s; `None` as there, or when the handles ask for too much.
pub fn fit_handles(points: &[DVec3], handles: &[Option<DVec3>]) -> Option<Fit> {
    let k = handle_scale(points.len());
    let slopes: Vec<Option<DVec3>> = (0..points.len()).map(|i| handles.get(i).copied().flatten().map(|h| h * k)).collect();
    through(points, &slopes, params_of(points)?)
}

/// Where a fit passes each point.
fn params_of(points: &[DVec3]) -> Option<Vec<f64>> {
    let n = points.len();
    if !(2..=MOST).contains(&n) || points.iter().any(|p| !p.is_finite()) {
        return None;
    }
    let mut w: Vec<f64> = points.windows(2).map(|s| s[0].distance(s[1]).sqrt()).collect();
    if w.iter().any(|&x| x < 1e-9) {
        return None;
    }
    if w.len() > 2 {
        w[0] *= 0.5;
        let last = w.len() - 1;
        w[last] *= 0.5;
    }
    let total: f64 = w.iter().sum();
    let mut params = vec![0.0];
    let mut at = 0.0;
    for x in &w {
        at += x / total;
        params.push(at);
    }
    params[n - 1] = 1.0;
    Some(params)
}

/// The spline through `points` passing each at the parameter given (0 to 1, rising): two point sets fitted at the same
/// parameters share their knots, so a ruled surface can run between them pole for pole.
pub fn fit_with(points: &[DVec3], params: Vec<f64>) -> Option<Fit> {
    through(points, &[], params)
}

/// The spline through `points` at `params`, with the first derivative `slopes[i]` at point `i` where one is given.
fn through(points: &[DVec3], slopes: &[Option<DVec3>], params: Vec<f64>) -> Option<Fit> {
    let n = points.len();
    if !(2..=MOST).contains(&n) || params.len() != n || points.iter().any(|p| !p.is_finite()) {
        return None;
    }
    let slope = |i: usize| slopes.get(i).copied().flatten();
    if (0..n).filter_map(slope).any(|d| !d.is_finite()) {
        return None;
    }
    if params.first() != Some(&0.0)
        || params.last() != Some(&1.0)
        || params.windows(2).any(|w| w[1].partial_cmp(&w[0]) != Some(std::cmp::Ordering::Greater))
    {
        return None;
    }
    // What the curve has to meet, one pole for each: its points, and the slope after a point that has one.
    let at: Vec<f64> = (0..n).flat_map(|i| std::iter::repeat_n(params[i], 1 + usize::from(slope(i).is_some()))).collect();
    let count = at.len();
    if count > MOST {
        return None;
    }
    // (A straight line can't turn: two points with a slope get a parabola, and with both a second one that joins it
    // halfway, as in the reference.)
    let p = if n == 2 { (count - 1).min(2) } else { (n - 1).min(3) };
    let mut knots = vec![0.0; p + 1];
    knots.extend((1..count - p).map(|j| at[j..j + p].iter().sum::<f64>() / p as f64));
    knots.extend(std::iter::repeat_n(1.0, p + 1));
    // Solve basis(params) · poles = points.
    let mut a = vec![vec![0.0; count]; count];
    let mut x = Vec::with_capacity(count);
    for (i, &u) in params.iter().enumerate() {
        let (span, b) = basis(&knots, p, u);
        for (k, v) in b.iter().enumerate() {
            a[x.len()][span - p + k] = *v;
        }
        x.push(points[i]);
        if let Some(d) = slope(i) {
            let (_, b) = crate::nurbs::basis_ders(&knots, p, span, u);
            for (k, v) in b.iter().enumerate() {
                a[x.len()][span - p + k] = *v;
            }
            x.push(d);
        }
    }
    let poles = solve(a, x)?;
    if poles.iter().any(|p| !p.is_finite()) {
        return None;
    }
    Some(Fit { degree: p, poles, knots, params })
}

impl Fit {
    pub fn point(&self, u: f64) -> DVec3 {
        let (span, b) = basis(&self.knots, self.degree, u.clamp(0.0, 1.0));
        b.iter().enumerate().map(|(k, v)| self.poles[span - self.degree + k] * *v).sum()
    }

    /// The first derivative over the 0–1 parameter.
    pub fn derivative(&self, u: f64) -> DVec3 {
        let p = self.degree;
        if p == 0 {
            return DVec3::ZERO;
        }
        let poles: Vec<DVec3> = (0..self.poles.len() - 1)
            .map(|i| {
                let gap = self.knots[i + p + 1] - self.knots[i + 1];
                if gap > 0.0 { (self.poles[i + 1] - self.poles[i]) * (p as f64 / gap) } else { DVec3::ZERO }
            })
            .collect();
        let d = Fit { degree: p - 1, poles, knots: self.knots[1..self.knots.len() - 1].to_vec(), params: Vec::new() };
        d.point(u)
    }

    /// Every point's handle: from the point to the handle's end, as it's drawn and as [`fit_handles`] takes it.
    pub fn handles(&self) -> Vec<DVec3> {
        let k = handle_scale(self.params.len());
        self.params.iter().map(|&u| self.derivative(u) / k).collect()
    }

    /// Points along the curve, `per_span` between each pair of points it passes.
    pub fn sample(&self, per_span: usize) -> Vec<DVec3> {
        let mut out = Vec::new();
        for s in self.params.windows(2) {
            for k in 0..per_span.max(1) {
                out.push(self.point(s[0] + (s[1] - s[0]) * k as f64 / per_span.max(1) as f64));
            }
        }
        out.push(self.point(1.0));
        out
    }

    /// The distinct knots and how often each repeats.
    pub fn knot_runs(&self) -> (Vec<f64>, Vec<usize>) {
        let (mut ks, mut ms) = (Vec::new(), Vec::<usize>::new());
        for &k in &self.knots {
            if ks.last() == Some(&k) {
                if let Some(m) = ms.last_mut() {
                    *m += 1;
                }
            } else {
                ks.push(k);
                ms.push(1);
            }
        }
        (ks, ms)
    }
}

/// The knot span holding `u` and the `p + 1` basis functions that don't vanish there (Piegl & Tiller A2.1/A2.2); a fit's
/// knots always have room for its degree.
fn basis(knots: &[f64], p: usize, u: f64) -> (usize, Vec<f64>) {
    crate::nurbs::basis(knots, p, u).unwrap_or_else(|| (p, vec![0.0; p + 1]))
}

/// Gaussian elimination with partial pivoting.
// Row operations read best with explicit indices.
#[allow(clippy::needless_range_loop)]
fn solve(mut a: Vec<Vec<f64>>, mut x: Vec<DVec3>) -> Option<Vec<DVec3>> {
    let n = x.len();
    // Past its last value a row is all zeros, and stays so until a longer row is taken from it.
    let mut ends: Vec<usize> = a.iter().map(|r| r.iter().rposition(|v| *v != 0.0).map_or(0, |k| k + 1)).collect();
    for c in 0..n {
        let pivot = (c..n).max_by(|&i, &j| a[i][c].abs().total_cmp(&a[j][c].abs()))?;
        if a[pivot][c].abs() < 1e-14 {
            return None;
        }
        a.swap(c, pivot);
        x.swap(c, pivot);
        ends.swap(c, pivot);
        for r in c + 1..n {
            let f = a[r][c] / a[c][c];
            if f != 0.0 {
                for k in c..ends[c] {
                    a[r][k] -= f * a[c][k];
                }
                ends[r] = ends[r].max(ends[c]);
                x[r] = x[r] - x[c] * f;
            }
        }
    }
    for c in (0..n).rev() {
        let mut v = x[c];
        for k in c + 1..ends[c] {
            v -= x[k] * a[c][k];
        }
        x[c] = v / a[c][c];
    }
    Some(x)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn v(x: f64, y: f64) -> DVec3 {
        DVec3::new(x, y, 0.0)
    }

    #[test]
    fn handles_are_as_long_as_the_reference_draws_them() {
        // Read off the screen, in its points: a spline's points and the ends of the handles they had.
        let q = [v(300.0, 600.0), v(376.0, 376.5), v(500.0, 300.0), v(624.5, 542.0), v(780.0, 580.0)];
        let seen = [v(33.4, -164.5), v(47.6, -84.0), v(32.4, 27.5), v(69.5, 53.2), v(145.6, -8.4)];
        for (h, s) in fit(&q).unwrap().handles().iter().zip(seen) {
            assert!(h.distance(s) < 1.0, "{h} for {s}");
        }
        let three = fit(&[v(400.0, 600.0), v(520.0, 400.0), v(760.0, 400.0)]).unwrap();
        assert!(three.handles()[1].distance(v(59.5, -34.0)) < 0.7);
    }

    #[test]
    fn a_set_handle_bends_the_curve_as_the_reference_does() {
        // One handle of three set: the free ones at the ends turn to where the reference showed them.
        let q = [v(400.0, 600.0), v(520.0, 400.0), v(760.0, 400.0)];
        let set = v(120.0, 40.0);
        let f = fit_handles(&q, &[None, Some(set), None]).unwrap();
        assert_eq!((f.degree, f.poles.len()), (2, 4));
        let h = f.handles();
        assert!(h[1].distance(set) < 1e-9);
        assert!(h[0].distance(v(-39.0, -174.0)) < 1.0 && h[2].distance(v(39.0, -40.0)) < 1.0, "{h:?}");
        // And with five points: spots of its curve on the screen.
        let q = [v(300.0, 600.0), v(376.0, 376.5), v(500.0, 300.0), v(624.5, 542.0), v(780.0, 580.0)];
        let f = fit_handles(&q, &[None, None, Some(v(100.0, -40.0)), None, None]).unwrap();
        for s in [v(385.0, 351.0), v(580.0, 279.0), v(626.0, 340.0), v(617.0, 485.0), v(700.0, 594.0)] {
            let near = (0..=4000).map(|k| f.point(f64::from(k) / 4000.0).distance(s)).fold(f64::MAX, f64::min);
            assert!(near < 3.0, "{near} px from {s}");
        }
    }

    /// One curve as points came and went in the reference, read off the screen: its points, the handles set, spots of the
    /// curve and the length it gave (mm, at 20.4 points each).
    #[test]
    fn set_handles_keep_their_slope_as_points_come_and_go() {
        let (a, m, b) = (v(428.7, 584.8), v(594.5, 369.5), v(734.8, 381.3));
        let two = [Some(v(40.8, -145.3)), Some(v(15.3, 81.7))];
        let three = [Some(v(27.2, -96.6)), None, Some(v(10.3, 54.3))];
        let q = [v(376.4, 656.4), v(469.5, 380.9), v(622.3, 286.5), v(966.8, 631.6)];
        let four = [None, None, Some(v(154.3, -61.4)), None];
        let seen_two = [v(480.0, 473.0), v(520.0, 425.0), v(560.0, 391.0), v(600.0, 366.5), v(640.0, 347.5), v(680.0, 337.5)];
        let seen_three = [v(480.0, 468.0), v(500.0, 441.5), v(520.0, 420.5), v(560.0, 388.0), v(680.0, 349.5), v(715.0, 354.5)];
        let seen_four = [v(420.0, 566.0), v(530.0, 332.5), v(700.0, 264.0), v(780.0, 264.0), v(860.0, 305.5), v(930.0, 422.0)];
        let cases: [(&[DVec3], &[Option<DVec3>], &[DVec3], f64); 3] =
            [(&[a, b], &two, &seen_two, 22.0583), (&[a, m, b], &three, &seen_three, 21.5597), (&q, &four, &seen_four, 54.2137)];
        for (q, handles, seen, length) in cases {
            let line = fit_handles(q, handles).unwrap().sample(4000);
            for s in seen {
                let near = line.iter().map(|p| p.distance(*s)).fold(f64::MAX, f64::min);
                assert!(near < 1.5, "{} points: {near} px from {s}", q.len());
            }
            let long = line.windows(2).map(|w| w[0].distance(w[1])).sum::<f64>() / 20.4;
            assert!((long - length).abs() < 3e-3 * length, "{} points: {long} for {length}", q.len());
        }
        // The same slope: the handle times the number of points.
        assert!((two[0].unwrap() * 2.0).distance(three[0].unwrap() * 3.0) < 1.0);
        assert!((two[1].unwrap() * 2.0).distance(three[2].unwrap() * 3.0) < 1.0);
        // One handle of two makes a parabola, both make two that meet halfway.
        let one = fit_handles(&[a, b], &[two[0], None]).unwrap();
        assert_eq!((one.degree, one.poles.len()), (2, 3));
        let both = fit_handles(&[a, b], &two).unwrap();
        assert_eq!((both.degree, both.knot_runs()), (2, (vec![0.0, 0.5, 1.0], vec![3, 1, 3])));
    }

    #[test]
    fn handles_hold_with_any_number_of_points() {
        for n in 2..=9usize {
            let q: Vec<DVec3> = (0..n).map(|i| v(i as f64 * 10.0, (i * i % 7) as f64 * 3.0)).collect();
            let plain = fit(&q).unwrap();
            assert_eq!(fit_handles(&q, &[]).unwrap(), plain);
            assert_eq!(fit_handles(&q, &vec![None; n]).unwrap(), plain);
            for set in 1..1usize << n {
                let handles: Vec<_> = (0..n).map(|i| (set >> i & 1 == 1).then(|| v(4.0 - i as f64, 3.0))).collect();
                let f = fit_handles(&q, &handles).unwrap();
                assert!(f.knots.windows(2).all(|w| w[0] <= w[1]));
                for (i, p) in q.iter().enumerate() {
                    assert!(f.point(f.params[i]).distance(*p) < 1e-8, "{n} points, set {set:b}");
                    if let Some(h) = handles[i] {
                        assert!(f.handles()[i].distance(h) < 1e-8, "{n} points, set {set:b}");
                    }
                }
            }
        }
        let (a, b) = (v(0.0, 0.0), v(10.0, 0.0));
        assert!(fit_handles(&[a, b], &[Some(v(f64::NAN, 0.0)), None]).is_none());
        let many: Vec<DVec3> = (0..600).map(|i| v(f64::from(i), 0.0)).collect();
        assert!(fit_handles(&many, &vec![Some(v(1.0, 0.0)); 600]).is_none());
    }

    #[test]
    fn six_points_make_shapr3ds_knots_and_poles() {
        // A spline Shapr3D made through six points (meters): its knots and first inner pole.
        let q = [
            (0.0025, 0.003),
            (0.0048706503584980968, 0.0066141304560005669),
            (0.007345651276409626, 0.001664130948483944),
            (0.009820651262998581, 0.007439130451530218),
            (0.012295651249587536, 0.0024891304783523084),
            (0.01477065123617649, 0.006201631389558315),
        ];
        let f = fit(&q.map(|(x, y)| DVec3::new(x, y, 0.0))).unwrap();
        assert_eq!(f.knot_runs(), (vec![0.0, 0.3699659378017636, 0.6282446147862379, 1.0], vec![4, 1, 1, 4]));
        assert!((f.poles[1] - DVec3::new(0.005891249220690948, 0.011952877437305934, 0.0)).length() < 1e-15);
        assert!((f.derivative(0.0) - DVec3::new(0.027499146874229747, 0.07259758147332278, 0.0)).length() < 1e-12);
        for (u, p) in f.params.iter().zip(&q) {
            assert!((f.point(*u) - DVec3::new(p.0, p.1, 0.0)).length() < 1e-15);
        }
    }
}

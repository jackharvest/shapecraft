//! Links between a whole shape and the bodies around it: which curves are one shape, where they go when some of its points
//! are given, and how the points placed while drawing it link. (Lines and arcs on their own are in [`crate::links`].)

use std::cell::OnceCell;
use std::collections::{BTreeSet, HashMap, HashSet};

use glam::{DVec2, DVec3};
use serde_json::{Map, Value, json};
use shapecraft_doc::constraints::{
    curve, error, is_rectangle, params, placed as place_of, point_of, points, residuals, solve, with_params, with_point,
};
use shapecraft_doc::{Along, Constraint, EdgeShape, Element, ItemId, Sketch, SketchEntity, rectangle_loop};

use crate::cmd::slot_curves;
use crate::links::{KEYS, has_links, link_at, log, now, only_moved, parsed, reach, with_curves, yields_to_origin};
use crate::{Params, Result, Session};

/// The curves that move as one when a point of theirs is linked.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Shape {
    /// A circle, ellipse, polygon or spline.
    One(u32),
    /// The four sides, in order around it.
    Rectangle([u32; 4]),
    /// The curves in the order of [`slot_curves`].
    Slot([u32; 5]),
}

impl Shape {
    pub(crate) fn curves(&self) -> &[u32] {
        match self {
            Shape::One(k) => std::slice::from_ref(k),
            Shape::Rectangle(lines) => lines,
            Shape::Slot(curves) => curves,
        }
    }

    /// Whether [`moved`] can put this element somewhere: a point of the curve, a rectangle's corner or middle, or a slot's
    /// center or middle.
    pub(crate) fn has(&self, el: Element) -> bool {
        match (self, el) {
            (Shape::One(k), Element::Point { entity, .. }) => entity == *k,
            (Shape::Rectangle(lines), Element::Point { entity, .. }) => lines.contains(&entity),
            (Shape::Rectangle(lines), Element::Center { lines: of }) => of == sorted(*lines),
            (Shape::Slot(_), _) => self.along_slot(el).is_some(),
            _ => false,
        }
    }

    /// Its curves by number, to compare shapes by.
    pub(crate) fn numbers(&self) -> [u32; 5] {
        let mut numbers = [u32::MAX; 5];
        numbers.iter_mut().zip(self.curves()).for_each(|(slot, k)| *slot = *k);
        numbers.sort_unstable();
        numbers
    }

    /// A rectangle's or slot's middle, which a recorded join has as the third point of this line of it. (Or of another of a
    /// rectangle's sides, when this one is another shape's too.)
    fn middle(&self) -> Option<(u32, Element)> {
        match *self {
            Shape::One(_) => None,
            Shape::Rectangle(lines) => {
                let lines = sorted(lines);
                Some((lines[0], Element::Center { lines }))
            }
            Shape::Slot([.., entity]) => Some((entity, Element::Segment { entity, index: 0 })),
        }
    }

    /// The point of the shape that a recorded join has as `[curve, point]`.
    pub(crate) fn key(&self, [entity, index]: [u32; 2]) -> Option<Element> {
        let names = |k: u32| index == 2 && (entity == k || matches!(self, Shape::Rectangle(lines) if lines.contains(&entity)));
        let middle = self.middle().filter(|(k, _)| names(*k)).map(|(_, el)| el);
        middle.or_else(|| Some(Element::Point { entity, index }).filter(|el| self.has(*el)))
    }

    /// The points that [`moved`] can put somewhere, as [`Shape::key`] takes them, and where they are.
    pub(crate) fn keys(&self, entities: &[SketchEntity]) -> Vec<([u32; 2], DVec2)> {
        let of = |k: u32| (0..).zip(entities.get(k as usize).map(points).unwrap_or_default()).map(move |(i, p)| ([k, i], p));
        let mut keys: Vec<_> = self.curves().iter().flat_map(|k| of(*k)).filter(|(key, _)| self.key(*key).is_some()).collect();
        keys.extend(self.middle().and_then(|(k, el)| Some(([k, 2], point_of(entities, el)?))));
        keys
    }

    /// The center of a slot beside this end of one of its sides.
    pub(crate) fn center_beside(&self, el: Element) -> Option<Element> {
        let (Shape::Slot([top, _, bottom, _, middle]), Element::Point { entity, index: index @ (0 | 1) }) = (*self, el) else {
            return None;
        };
        // (The sides run opposite ways.)
        let index = if entity == top { index } else { 1 - index };
        (entity == top || entity == bottom).then_some(Element::Point { entity: middle, index })
    }

    /// Where an element is on a slot's center line, from 0 to 1.
    fn along_slot(&self, el: Element) -> Option<f64> {
        let Shape::Slot([_, right, _, left, middle]) = *self else { return None };
        match el {
            Element::Point { entity, index } if (entity, index) == (middle, 0) || (entity, index) == (left, 2) => Some(0.0),
            Element::Point { entity, index } if (entity, index) == (middle, 1) || (entity, index) == (right, 2) => Some(1.0),
            Element::Segment { entity, index: 0 } if entity == middle => Some(0.5),
            _ => None,
        }
    }
}

fn sorted(mut lines: [u32; 4]) -> [u32; 4] {
    lines.sort_unstable();
    lines
}

/// The shape curve `entity` belongs to. None for a line or arc on its own, and for text.
#[cfg(test)]
pub(crate) fn shape_of(entities: &[SketchEntity], constraints: &[Constraint], entity: u32) -> Option<Shape> {
    Shapes::new(entities, constraints).at(Element::Curve { entity })
}

/// A curve's points that constraints join to others: its point, and the other curve and its point.
type Joints = Vec<(u32, [u32; 2])>;

/// Finds which of a sketch's curves are one shape.
pub(crate) struct Shapes<'a> {
    entities: &'a [SketchEntity],
    constraints: &'a [Constraint],
    /// By curve. (Read only for lines and arcs.)
    joined: OnceCell<HashMap<u32, Joints>>,
}

impl<'a> Shapes<'a> {
    pub(crate) fn new(entities: &'a [SketchEntity], constraints: &'a [Constraint]) -> Self {
        Shapes { entities, constraints, joined: OnceCell::new() }
    }

    /// The shape this element is of: a rectangle's middle names its four sides.
    pub(crate) fn at(&self, el: Element) -> Option<Shape> {
        if let Element::Center { lines } = el {
            return is_rectangle(self.entities, lines).then_some(Shape::Rectangle(lines));
        }
        let entity = *el.curves().first()?;
        match self.entities.get(entity as usize)? {
            SketchEntity::Text { .. } => None,
            SketchEntity::Line { .. } | SketchEntity::Arc { .. } => {
                self.slot_of(entity).map(Shape::Slot).or_else(|| self.rectangle_of(entity).map(Shape::Rectangle))
            }
            _ => Some(Shape::One(entity)),
        }
    }

    /// The points that constraints join to those of curve `k`, with its own point's number.
    fn joined(&self, k: u32) -> &[(u32, [u32; 2])] {
        let read = || {
            let mut joined: HashMap<u32, Joints> = HashMap::new();
            for c in self.constraints {
                if let Constraint::Coincident { a: Element::Point { entity: a, index: i }, b: Element::Point { entity: b, index: j } } = *c
                {
                    joined.entry(a).or_default().push((i, [b, j]));
                    joined.entry(b).or_default().push((j, [a, i]));
                }
            }
            joined
        };
        self.joined.get_or_init(read).get(&k).map_or(&[], Vec::as_slice)
    }

    /// The curve, those joined to it and those joined to these.
    fn around(&self, entity: u32) -> Vec<u32> {
        let beside = |k: u32| self.joined(k).iter().map(|(_, to)| to[0]);
        let mut seen = HashSet::new();
        let all = std::iter::once(entity).chain(beside(entity)).chain(beside(entity).flat_map(beside));
        all.filter(|k| seen.insert(*k)).collect()
    }

    /// The slot curve `entity` belongs to, read off the joins it was drawn with.
    fn slot_of(&self, entity: u32) -> Option<[u32; 5]> {
        let is_arc = |k: u32| matches!(self.entities.get(k as usize), Some(SketchEntity::Arc { .. }));
        let is_line = |k: u32| matches!(self.entities.get(k as usize), Some(SketchEntity::Line { .. }));
        let on = |[k, i]: [u32; 2], index: u32| {
            self.joined(k).iter().filter(move |(from, to)| *from == i && to[1] == index).map(|(_, to)| to[0])
        };
        let slot = |middle: u32| {
            let left = on([middle, 0], 2).find(|k| is_arc(*k))?;
            let right = on([middle, 1], 2).find(|k| is_arc(*k))?;
            let top = on([right, 0], 1).find(|k| is_line(*k) && on([*k, 0], 1).any(|a| a == left))?;
            let bottom = on([right, 1], 0).find(|k| is_line(*k) && on([*k, 1], 0).any(|a| a == left))?;
            Some([top, right, bottom, left, middle])
        };
        // (The center line is joined to both arcs, and they to the sides.)
        self.around(entity).into_iter().filter(|k| is_line(*k)).filter_map(slot).find(|curves| curves.contains(&entity))
    }

    /// The rectangle line `entity` is a side of: of the lines it's joined to by constraints, else of any that meet it (where
    /// two rectangles touch, only the constraints tell whose side a line is).
    fn rectangle_of(&self, entity: u32) -> Option<[u32; 4]> {
        let lines = self.around(entity);
        let own: Option<Vec<SketchEntity>> = lines.iter().map(|k| self.entities.get(*k as usize).cloned()).collect();
        let in_own = own.and_then(|own| rectangle_loop(&own, 0)).map(|sides| sides.map(|i| lines[i as usize]));
        in_own.or_else(|| rectangle_loop(self.entities, entity))
    }
}

/// Where the two ends of a length that were at `was` go, with these places along it (0 to 1) given: one moves it, two
/// that differ size it. `None` when the rest are further than `hair` from where that puts them.
fn span(was: [f64; 2], given: &[(f64, f64)], hair: f64) -> Option<[f64; 2]> {
    let at = |[a, b]: [f64; 2], t: f64| a * (1.0 - t) + b * t;
    let Some(&(t, x)) = given.first() else { return Some(was) };
    let now = match given.iter().find(|(other, _)| *other != t) {
        Some((other, y)) => {
            let length = (y - x) / (other - t);
            [x - length * t, x + length * (1.0 - t)]
        }
        None => was.map(|end| end + (x - at(was, t))),
    };
    given.iter().all(|(t, x)| (at(now, *t) - x).abs() <= hair).then_some(now)
}

/// The shape's curves with these points of it where they're given. None when it can't be fitted.
///
/// One point moves the whole shape. With more, a rectangle is resized along its own sides, a polygon turns and grows about
/// its center, a slot is made again between its centers and a spline's free points go along with the given ones beside them.
pub(crate) fn moved(entities: &[SketchEntity], shape: &Shape, to: &[(Element, DVec2)]) -> Option<Vec<(u32, SketchEntity)>> {
    let curve = |k: u32| entities.get(k as usize);
    if !to.iter().all(|(el, p)| shape.has(*el) && p.is_finite()) {
        return None;
    }
    if let [] | [_] = to {
        let by = match to {
            [(el, to)] => *to - point_of(entities, *el)?,
            _ => DVec2::ZERO,
        };
        return shape.curves().iter().map(|&k| Some((k, shifted(curve(k)?, by)))).collect();
    }
    let hair = to.iter().map(|(_, p)| reach(p.extend(0.0))).fold(0.0, f64::max);
    match *shape {
        Shape::One(k) => {
            let mut to: Vec<(usize, DVec2)> = to
                .iter()
                .filter_map(|(el, p)| if let Element::Point { index, .. } = el { Some((*index as usize, *p)) } else { None })
                .collect();
            // (A polygon's center comes first: its corner then turns it about there.)
            to.sort_by_key(|(index, _)| *index);
            let e = match curve(k)? {
                e @ (SketchEntity::Spline { .. } | SketchEntity::ControlSpline { .. }) => bent(e, &to)?,
                e => {
                    let (first, at) = *to.first()?;
                    let start = shifted(e, at - *points(e).get(first)?);
                    to.iter().skip(1).try_fold(start, |e, (index, p)| with_point(&e, *index, *p))?
                }
            };
            Some(vec![(k, e)])
        }
        Shape::Rectangle(lines) => {
            let [p, q] = points(curve(lines[0])?)[..] else { return None };
            let u = (q - p).try_normalize()?;
            let axes = [u, u.perp()];
            let corners: Vec<DVec2> = lines.iter().filter_map(|k| curve(*k)).flat_map(points).collect();
            let was = axes.map(|axis| {
                let along = corners.iter().map(|p| p.dot(axis));
                along.fold([f64::INFINITY, f64::NEG_INFINITY], |[lo, hi], x| [lo.min(x), hi.max(x)])
            });
            // Which side of the rectangle a corner is on, along each axis.
            let side = |p: DVec2, i: usize| {
                let x = p.dot(axes[i]);
                if (x - was[i][0]).abs() <= (x - was[i][1]).abs() { 0.0 } else { 1.0 }
            };
            let mut now = was;
            for (i, now) in now.iter_mut().enumerate() {
                let given: Option<Vec<(f64, f64)>> = to
                    .iter()
                    .map(|(el, to)| {
                        let t = if matches!(el, Element::Center { .. }) { 0.5 } else { side(point_of(entities, *el)?, i) };
                        Some((t, to.dot(axes[i])))
                    })
                    .collect();
                *now = span(was[i], &given?, hair).filter(|[lo, hi]| hi - lo >= 1e-9)?;
            }
            let corner = |p: DVec2| axes[0] * now[0][side(p, 0) as usize] + axes[1] * now[1][side(p, 1) as usize];
            let placed = |k: u32| match curve(k)? {
                SketchEntity::Line { a, b } => Some((k, SketchEntity::Line { a: corner(*a), b: corner(*b) })),
                _ => None,
            };
            lines.into_iter().map(placed).collect()
        }
        Shape::Slot(curves) => {
            let (SketchEntity::Line { a, b }, SketchEntity::Line { a: side, .. }) = (curve(curves[4])?, curve(curves[0])?) else {
                return None;
            };
            let along = |axis: DVec2| {
                let given: Option<Vec<(f64, f64)>> = to.iter().map(|(el, to)| Some((shape.along_slot(*el)?, to.dot(axis)))).collect();
                span([a.dot(axis), b.dot(axis)], &given?, hair)
            };
            let ([ax, bx], [ay, by]) = (along(DVec2::X)?, along(DVec2::Y)?);
            let made = slot_curves(DVec2::new(ax, ay), DVec2::new(bx, by), a.distance(*side))?;
            Some(curves.into_iter().zip(made).collect())
        }
    }
}

/// The curves with these shapes, that share sides, stretched along the first one's sides: these points of them go where they're
/// given, and what lies between them goes along in proportion, so all that's in line stays so. None when that turns one around,
/// or two in line are given different ways.
pub(crate) fn stretched(entities: &[SketchEntity], shapes: &[Shape], to: &[(Element, DVec2)]) -> Option<Vec<SketchEntity>> {
    let [p, q] = ends(entities, *shapes.first()?.curves().first()?)?;
    let u = (q - p).try_normalize()?;
    let axes = [u, u.perp()];
    let near = to.iter().map(|(_, p)| reach(p.extend(0.0))).fold(0.0, f64::max);
    let mut given: [Vec<(f64, f64)>; 2] = [Vec::new(), Vec::new()];
    for (el, to) in to {
        let was = point_of(entities, *el)?;
        given.iter_mut().zip(axes).for_each(|(given, axis)| given.push((was.dot(axis), to.dot(axis))));
    }
    for given in &mut given {
        given.sort_unstable_by(|a, b| a.0.total_cmp(&b.0));
        let fits = |[(a, p), (b, q)]: [(f64, f64); 2]| if b - a <= near { (q - p).abs() <= near } else { q - p > near };
        if !given.windows(2).all(|w| matches!(*w, [a, b] if fits([a, b]))) {
            return None;
        }
        given.dedup_by(|b, a| b.0 - a.0 <= near);
    }
    let along = |x: f64, given: &[(f64, f64)]| {
        let after = given.partition_point(|(was, _)| *was < x);
        match (after.checked_sub(1).and_then(|k| given.get(k)), given.get(after)) {
            (Some((a, p)), Some((b, q))) => p + (q - p) * (x - a) / (b - a),
            (Some((a, p)), None) | (None, Some((a, p))) => p + (x - a),
            (None, None) => x,
        }
    };
    let place = |p: DVec2| axes[0] * along(p.dot(axes[0]), &given[0]) + axes[1] * along(p.dot(axes[1]), &given[1]);
    let mut now = entities.to_vec();
    // (A slot keeps its radius; its sides are as a rectangle needs them that has one too.)
    for shape in shapes {
        let Shape::Slot([.., middle]) = *shape else { continue };
        let centers = [0, 1].map(|index| Element::Point { entity: middle, index });
        let to = centers.into_iter().map(|el| Some((el, place(point_of(entities, el)?)))).collect::<Option<Vec<_>>>()?;
        now = with_curves(&now, &moved(entities, shape, &to)?);
    }
    for k in shapes.iter().filter(|shape| matches!(shape, Shape::Rectangle(_))).flat_map(Shape::curves) {
        let [a, b] = ends(entities, *k)?;
        *now.get_mut(*k as usize)? = SketchEntity::Line { a: place(a), b: place(b) };
    }
    Some(now)
}

/// The curve moved by `by`, its sizes untouched.
fn shifted(e: &SketchEntity, by: DVec2) -> SketchEntity {
    let mut numbers = params(e);
    // What comes after the center of these are its sizes and its angle.
    let round = matches!(e, SketchEntity::Circle { .. } | SketchEntity::Polygon { .. } | SketchEntity::Ellipse { .. });
    // (An arc's are its ends, then its bow.)
    let end = if round {
        2
    } else if matches!(e, SketchEntity::Arc { .. }) {
        4
    } else {
        numbers.len()
    };
    for (i, x) in numbers.iter_mut().take(end).enumerate() {
        *x += by[i % 2];
    }
    with_params(e, &numbers)
}

/// The spline with the points `to` (by number, in order) in their places, and each of the others moved by a mix of what
/// the given ones on either side of it move. None when that leaves two in one place.
fn bent(e: &SketchEntity, to: &[(usize, DVec2)]) -> Option<SketchEntity> {
    let was = points(e);
    let by: Vec<(usize, DVec2)> = to.iter().map(|(i, p)| Some((*i, *p - *was.get(*i)?))).collect::<Option<_>>()?;
    let mut numbers = Vec::with_capacity(was.len() * 2);
    let mut last: Option<DVec2> = None;
    for (i, p) in was.iter().enumerate() {
        let after = by.partition_point(|(k, _)| *k < i);
        let moves = match (after.checked_sub(1).and_then(|k| by.get(k)), by.get(after)) {
            (Some((k, d)), Some((l, e))) => d.lerp(*e, (i - k) as f64 / (l - k) as f64),
            (Some((_, d)), None) | (None, Some((_, d))) => *d,
            (None, None) => DVec2::ZERO,
        };
        let q = *p + moves;
        if last.is_some_and(|last| last.distance(q) < 1e-9) {
            return None;
        }
        last = Some(q);
        numbers.extend(q.to_array());
    }
    Some(with_params(e, &numbers))
}

/// The curves with the shape [`moved`] to its `given` points, or to those that can't slide along an edge when it can't have
/// them all where they're given. None when it can't be fitted to those either.
pub(crate) fn placed(
    entities: &[SketchEntity],
    constraints: &[Constraint],
    shape: &Shape,
    given: &[(Element, DVec2)],
) -> Option<Vec<SketchEntity>> {
    let slides =
        |el: Element| constraints.iter().any(|c| matches!(*c, Constraint::Coincident { a, b: Element::BodyEdge { .. } } if a == el));
    let without_sliding = || {
        let fixed: Vec<(Element, DVec2)> = given.iter().copied().filter(|(el, _)| !slides(*el)).collect();
        moved(entities, shape, &fixed)
    };
    Some(with_curves(entities, &moved(entities, shape, given).or_else(without_sliding)?))
}

/// What lets a rectangle or slot only move: its sides keep their length and which way they run, and a slot's ends their radius.
/// Nothing for any other shape.
pub(crate) fn rigid(entities: &[SketchEntity], shape: &Shape) -> Vec<Constraint> {
    let (sides, lengths, round): (&[u32], &[u32], &[u32]) = match shape {
        Shape::One(_) => return Vec::new(),
        Shape::Rectangle(sides) => (sides, &sides[..2], &[]),
        Shape::Slot([top, right, bottom, left, middle]) => (&[*top, *bottom, *middle], &[*middle], &[*right, *left]),
    };
    let side = |entity: u32| Element::Segment { entity, index: 0 };
    // (Parallel to a long line, as an edge's ends are kept to a millionth of a millimeter.)
    let way = |k: &u32| {
        let [a, b] = ends(entities, *k)?;
        let shape = EdgeShape::of(&SketchEntity::Line { a: DVec2::ZERO, b: (b - a).try_normalize()? * 1000.0 })?;
        Some(Constraint::Parallel { a: side(*k), b: Element::BodyEdge { body: ItemId(0), edge: 0, shape, far: false } })
    };
    let length = |k: &u32| {
        let [a, b] = ends(entities, *k)?;
        Some(Constraint::Distance { a: side(*k), value: a.distance(b), along: Along::Absolute, spot: None })
    };
    let radius = |k: &u32| {
        let (_, value) = curve(entities.get(*k as usize)?)?;
        Some(Constraint::Radius { a: Element::Curve { entity: *k }, value, spot: None })
    };
    sides.iter().filter_map(way).chain(lengths.iter().filter_map(length)).chain(round.iter().filter_map(radius)).collect()
}

/// The curves with the shape where its `given` points put it, moved as little further as its constraints need: earlier
/// curves hold still, unless `others_move` and there's no other way. It changes size only when it can't just move, with the
/// others if they do. None when they can't all hold, or when a rectangle would turn.
pub(crate) fn fitted(
    entities: &[SketchEntity],
    constraints: &[Constraint],
    shape: &Shape,
    given: &[(Element, DVec2)],
    others_move: bool,
) -> Option<Vec<SketchEntity>> {
    let ours: BTreeSet<u32> = shape.curves().iter().copied().collect();
    let start = placed(entities, constraints, shape, given)?;
    let own: Vec<Constraint> = constraints.iter().filter(|c| !c.entities().is_disjoint(&ours)).cloned().collect();
    let size = start.iter().flat_map(points).fold(1.0f64, |m, p| m.max(p.length()));
    let fitted = if error(&start, &own) <= size * 1e-9 {
        start
    } else {
        let others: BTreeSet<u32> = (0..).zip(entities).map(|(k, _)| k).filter(|k| !ours.contains(k)).collect();
        let kept: Vec<Constraint> = own.iter().cloned().chain(rigid(&start, shape)).collect();
        let all_free = || if others_move { solve(&start, constraints, &BTreeSet::new()) } else { None };
        let all_moved = || if others_move { only_moved(&start, constraints) } else { None };
        solve(&start, &kept, &others).or_else(all_moved).or_else(|| solve(&start, &own, &others)).or_else(all_free)?
    };
    let level = |k: &u32| {
        let (Some([a, b]), Some([p, q])) = (ends(entities, *k), ends(&fitted, *k)) else { return false };
        (b - a).normalize_or_zero().perp_dot(q - p).abs() <= reach(q.extend(0.0))
    };
    (!matches!(shape, Shape::Rectangle(_)) || shape.curves().iter().all(level)).then_some(fitted)
}

fn ends(entities: &[SketchEntity], line: u32) -> Option<[DVec2; 2]> {
    match entities.get(line as usize)? {
        SketchEntity::Line { a, b } => Some([*a, *b]),
        _ => None,
    }
}

/// The sketch and the shape that a drawing command's result names.
fn drawn(out: &Value) -> Option<(ItemId, Shape)> {
    let number = |v: &Value| v.as_u64().and_then(|n| u32::try_from(n).ok());
    let curves: Vec<u32> = match out["entities"].as_array() {
        Some(list) => list.iter().map(number).collect::<Option<_>>()?,
        None => vec![number(&out["entity"])?],
    };
    let shape = match curves[..] {
        [k] => Shape::One(k),
        [a, b, c, d] => Shape::Rectangle([a, b, c, d]),
        [a, b, c, d, e] => Shape::Slot([a, b, c, d, e]),
        _ => return None,
    };
    Some((ItemId(out["sketch"].as_u64()?), shape))
}

/// Draws a shape with `draw`; with "hold", links its `placed` points. A replay draws it by what was recorded.
///
/// `placed` gets the numbers of the curves drawn, and names the points that were placed in that order.
pub(crate) fn draw(
    s: &mut Session,
    p: &Params,
    placed: impl FnOnce(&[u32]) -> Vec<Element>,
    draw: impl FnOnce(&mut Session, &Params) -> Result<Value>,
) -> Result<Value> {
    let (hold, far, record) = (p.bool_or("hold", false), p.bool_or("far", false), KEYS.map(|k| p.raw(k)));
    let out = draw(s, p)?;
    let Some((sketch, shape)) = drawn(&out) else { return Ok(out) };
    if s.replaying {
        // (Most steps have no record, and without "hold" the keys mean nothing.)
        if hold
            && !s.links_off
            && record.iter().all(Option::is_some)
            && let Some((holds, joins)) = recorded(s, sketch, &shape, record, placed(shape.curves()).len())
            && let Some(again) = linked_again(s, sketch, &shape, &holds, &joins)
        {
            put(s, sketch, again);
        }
        return Ok(out);
    }
    let mut new = Map::new();
    if hold && let Some((linked, holds, joins)) = link(s, sketch, &shape, &placed(shape.curves()), far) {
        put(s, sketch, linked);
        if !(holds.is_empty() && joins.is_empty()) && has_links(s, sketch) {
            new.extend([("entity".into(), json!(shape.curves().first())), ("holds".into(), json!(holds)), ("joins".into(), json!(joins))]);
        }
    }
    log(s, p, &KEYS, new);
    Ok(out)
}

/// A sketch's curves and constraints.
type Contents = (Vec<SketchEntity>, Vec<Constraint>);

/// A shape's point and the point of an earlier curve that it was drawn onto.
type Join = [Element; 2];

fn put(s: &mut Session, sketch: ItemId, contents: Contents) {
    if let Some(sk) = s.doc.sketch_mut(sketch) {
        (sk.entities, sk.constraints) = contents;
    }
}

/// Links the `placed` points of the shape just drawn to what they're on, and gives the sketch then, the links and the
/// joins. A point on an earlier curve's point is joined to that. A link that would change the shape, or can't hold together
/// with the rest, is left out.
fn link(s: &Session, sketch: ItemId, shape: &Shape, placed: &[Element], far: bool) -> Option<(Contents, Vec<Constraint>, Vec<Join>)> {
    let sk = s.doc.sketch(sketch)?;
    let drawn = &sk.entities;
    let earlier = drawn.get(..*shape.curves().first()? as usize)?;
    let (mut given, mut free, mut joins) = (Vec::new(), Vec::new(), Vec::new());
    for &el in placed {
        let at = point_of(drawn, el)?;
        match point_at(earlier, at) {
            Some((other, to)) => {
                joins.push([el, other]);
                given.push((el, to));
            }
            None => free.push((el, at)),
        }
    }
    let as_drawn = |now: &Vec<SketchEntity>| {
        // (A corner that wasn't placed goes as far as the three others together.)
        let near = |(p, q): (DVec2, DVec2)| p.distance(q) <= 3.0 * reach(sk.plane.to_world(p));
        let pair = |k: &u32| drawn.get(*k as usize).zip(now.get(*k as usize));
        shape.curves().iter().filter_map(pair).all(|(a, b)| points(a).into_iter().zip(points(b)).all(near))
    };
    let (mut entities, mut constraints, mut links) = (drawn.clone(), sk.constraints.clone(), Vec::new());
    for (el, at) in free {
        let Some((link, to)) = link_at(s, sketch, el, at, far) else { continue };
        let on_origin = is_origin(sk, at);
        if on_origin && yields_to_origin(&link) {
            continue;
        }
        let mut with_link = constraints.clone();
        if on_origin {
            leave_origin(&mut with_link, shape);
        }
        with_link.push(link.clone());
        given.push((el, to));
        let all: Vec<(Element, DVec2)> = given.iter().copied().chain(on_the_origin(&with_link, shape)).collect();
        if let Some(now) = fitted(drawn, &with_link, shape, &all, false).filter(as_drawn) {
            (entities, constraints) = (now, with_link);
            links.push(link);
        } else {
            given.pop();
        }
    }
    Some(((entities, constraints), links, joins))
}

/// The point of these curves at `at`, centers included, and exactly where it is.
pub(crate) fn point_at(entities: &[SketchEntity], at: DVec2) -> Option<(Element, DVec2)> {
    let near = at.length().max(1.0) * 1e-7;
    (0..).zip(entities).filter(|(_, e)| !matches!(e, SketchEntity::Text { .. })).find_map(|(entity, e)| {
        let (index, p) = (0..).zip(points(e)).find(|(_, p)| p.distance(at) < near)?;
        Some((Element::Point { entity, index }, p))
    })
}

/// Whether a point drawn at `p` is on the origin, where drawing it holds it.
fn is_origin(sk: &Sketch, p: DVec2) -> bool {
    p.distance(sk.plane.to_local(DVec3::ZERO)) < 1e-9
}

/// The shape's points that these constraints hold on the origin, and where that is.
pub(crate) fn on_the_origin<'a>(constraints: &'a [Constraint], shape: &'a Shape) -> impl Iterator<Item = (Element, DVec2)> + 'a {
    constraints.iter().filter_map(|c| match *c {
        Constraint::Coincident { a, b: b @ Element::Origin { .. } } if shape.has(a) => Some((a, point_of(&[], b)?)),
        _ => None,
    })
}

/// Frees the shape from the origin: something else holds its point there.
fn leave_origin(constraints: &mut Vec<Constraint>, shape: &Shape) {
    let ours = |a: Element| a.curves().iter().any(|k| shape.curves().contains(k));
    constraints.retain(|c| !matches!(*c, Constraint::Coincident { a, b: Element::Origin { .. } } if ours(a)));
}

/// What was recorded about the shape just drawn again, if it fits: the shape has the same number, and its points are held on
/// bodies and joined to points of earlier curves, each once and no more of them than were `placed`.
fn recorded(
    s: &Session,
    sketch: ItemId,
    shape: &Shape,
    [entity, holds, joins]: [Option<&Value>; 3],
    placed: usize,
) -> Option<(Vec<Constraint>, Vec<Join>)> {
    let first = *shape.curves().first()?;
    let (holds, joins): (Vec<Constraint>, Vec<Join>) = (parsed(holds)?, parsed(joins)?);
    if entity?.as_u64() != Some(u64::from(first)) || holds.len() + joins.len() > placed {
        return None;
    }
    let entities = &s.doc.sketch(sketch)?.entities;
    let mut named = HashSet::new();
    let mut ours = |el: Element| shape.has(el) && point_of(entities, el).is_some() && named.insert(el);
    let links = holds.iter().all(|c| match *c {
        Constraint::Coincident { a, b } | Constraint::Midpoint { a, b } => ours(a) && b.on_body() && residuals(entities, c).is_some(),
        _ => false,
    });
    let earlier = |el: Element| matches!(el, Element::Point { entity, .. } if entity < first) && point_of(entities, el).is_some();
    (links && joins.iter().all(|&[a, b]| ours(a) && earlier(b))).then_some((holds, joins))
}

/// The sketch with the shape just drawn again where its links and joins put it now. A link whose edge or face can't be found
/// lets go of its point. None when the rest can't hold together: the shape stays as drawn, without any.
fn linked_again(s: &Session, sketch: ItemId, shape: &Shape, holds: &[Constraint], joins: &[Join]) -> Option<Contents> {
    let sk = s.doc.sketch(sketch)?;
    let (mut constraints, mut given, mut leaves) = (sk.constraints.clone(), Vec::new(), false);
    for &[el, other] in joins {
        let to = point_of(&sk.entities, other)?;
        // (Joined to a point that has left the origin, it goes along.)
        leaves |= is_origin(sk, point_of(&sk.entities, el)?) && !is_origin(sk, to);
        given.push((el, to));
    }
    for c in holds {
        let [el, was] = c.elements()[..] else { continue };
        let at = point_of(&sk.entities, el)?;
        if let Some(b) = now(s, sketch, was)
            && let Some((to, link)) = place_of(c, at, b).zip(c.with_elements(&[el, b]))
        {
            leaves |= is_origin(sk, at);
            given.push((el, to));
            constraints.push(link);
        }
    }
    if leaves {
        leave_origin(&mut constraints, shape);
    }
    given.extend(on_the_origin(&constraints, shape));
    let entities = fitted(&sk.entities, &constraints, shape, &given, true)?;
    Some((entities, constraints))
}

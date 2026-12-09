//! The Print workspace's per-project settings: each print object's orientation, which bodies print together as one
//! object, and the plates. The model itself is never turned or moved: these only change how things are laid on the
//! plates in the Print workspace and in files sent to a slicer.

use glam::{DQuat, DVec3};
use serde::{Deserialize, Serialize};

use crate::ItemId;

/// Most poses a project keeps (one per body).
pub const MAX_POSES: usize = 100_000;
/// Most plates a project has (Bambu Studio's own limit is 36).
pub const MAX_PLATES: usize = 36;
/// Longest plate name kept.
const MAX_NAME: usize = 120;

/// A plate the person named or added.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct PlateSpec {
    /// Empty: "Plate N".
    pub name: String,
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct PrintSettings {
    /// Each body's turn from the model onto the plate, as a quaternion (x, y, z, w). Bodies not listed print as
    /// modelled.
    pub poses: Vec<(ItemId, [f64; 4])>,
    /// Plates added or named by hand, in order; more follow when what's left doesn't fit.
    pub plates: Vec<PlateSpec>,
    /// Objects kept on a plate: (the object's main body, plate index from 0).
    pub pins: Vec<(ItemId, u32)>,
    /// Bodies printed as parts of another body's object, set by hand: (part, a body of the object it joins).
    pub joined: Vec<(ItemId, ItemId)>,
    /// Bodies that print as their own object even though they'd join another on their own (an inlay printed apart).
    pub apart: Vec<ItemId>,
}

impl PrintSettings {
    /// The turn `body` prints with (identity when it has none, or a broken one).
    pub fn pose(&self, body: ItemId) -> DQuat {
        self.poses.iter().find(|(id, _)| *id == body).map_or(DQuat::IDENTITY, |(_, q)| quat(*q))
    }

    pub fn has_pose(&self, body: ItemId) -> bool {
        self.poses.iter().any(|(id, q)| *id == body && quat(*q) != DQuat::IDENTITY)
    }

    /// Sets (or, for the identity, clears) a body's pose.
    pub fn set_pose(&mut self, body: ItemId, q: DQuat) {
        self.poses.retain(|(id, _)| *id != body);
        let q = q.normalize();
        if q.is_finite() && q.angle_between(DQuat::IDENTITY) > 1e-9 && self.poses.len() < MAX_POSES {
            self.poses.push((body, [q.x, q.y, q.z, q.w]));
        }
    }

    /// The plate an object is kept on, if it's kept on one.
    pub fn pin(&self, root: ItemId) -> Option<usize> {
        self.pins.iter().find(|(id, _)| *id == root).map(|(_, p)| *p as usize)
    }

    /// Keeps an object on a plate (`None`: wherever it fits).
    pub fn set_pin(&mut self, root: ItemId, plate: Option<usize>) {
        self.pins.retain(|(id, _)| *id != root);
        if let Some(p) = plate.filter(|p| *p < MAX_PLATES) {
            self.pins.push((root, p as u32));
            while self.plates.len() <= p {
                self.plates.push(PlateSpec::default());
            }
        }
    }

    /// A plate's name as shown: its own, else "Plate N".
    pub fn plate_name(&self, i: usize) -> String {
        match self.plates.get(i) {
            Some(p) if !p.name.trim().is_empty() => p.name.clone(),
            _ => format!("Plate {}", i + 1),
        }
    }

    pub fn rename_plate(&mut self, i: usize, name: &str) {
        if i >= MAX_PLATES {
            return;
        }
        while self.plates.len() <= i {
            self.plates.push(PlateSpec::default());
        }
        let name: String = name.trim().chars().filter(|c| !c.is_control()).take(MAX_NAME).collect();
        self.plates[i].name = if name == format!("Plate {}", i + 1) { String::new() } else { name };
    }

    /// Takes a plate away: what was kept on it goes back to wherever it fits, later plates move up one.
    pub fn remove_plate(&mut self, i: usize) {
        if i < self.plates.len() {
            self.plates.remove(i);
        }
        self.pins.retain(|(_, p)| *p as usize != i);
        for (_, p) in &mut self.pins {
            if *p as usize > i {
                *p -= 1;
            }
        }
    }

    /// Prints `part` as a part of `with`'s object (or, with `None`, as its own object).
    pub fn join(&mut self, part: ItemId, with: Option<ItemId>) {
        self.joined.retain(|(p, _)| *p != part);
        self.apart.retain(|p| *p != part);
        match with {
            Some(w) if w != part => self.joined.push((part, w)),
            _ => self.apart.push(part),
        }
    }

    /// Drops broken poses and those of bodies that no longer exist; the same for pins and joins.
    pub fn sanitized(mut self, alive: impl Fn(ItemId) -> bool) -> Self {
        self.poses.retain(|(id, q)| alive(*id) && q.iter().all(|v| v.is_finite()) && q.iter().map(|v| v * v).sum::<f64>() > 1e-12);
        self.poses.truncate(MAX_POSES);
        self.plates.truncate(MAX_PLATES);
        for p in &mut self.plates {
            p.name = p.name.chars().filter(|c| !c.is_control()).take(MAX_NAME).collect();
        }
        self.pins.retain(|(id, p)| alive(*id) && (*p as usize) < MAX_PLATES);
        self.pins.truncate(MAX_POSES);
        self.joined.retain(|(a, b)| alive(*a) && alive(*b) && a != b);
        self.joined.truncate(MAX_POSES);
        self.apart.retain(|a| alive(*a));
        self.apart.truncate(MAX_POSES);
        self
    }
}

fn quat(q: [f64; 4]) -> DQuat {
    let q = DQuat::from_xyzw(q[0], q[1], q[2], q[3]);
    if q.is_finite() && q.length_squared() > 1e-12 { q.normalize() } else { DQuat::IDENTITY }
}

/// The turn that brings `down` (a direction in the model) to point at the plate (−Z).
pub fn pose_with_down(down: DVec3) -> DQuat {
    let d = down.normalize_or_zero();
    if d == DVec3::ZERO { DQuat::IDENTITY } else { DQuat::from_rotation_arc(d, DVec3::NEG_Z) }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_pose_brings_its_down_to_the_plate_and_the_identity_is_not_kept() {
        let mut p = PrintSettings::default();
        let q = pose_with_down(DVec3::X);
        assert!((q * DVec3::X - DVec3::NEG_Z).length() < 1e-9);
        p.set_pose(ItemId(3), q);
        assert!(p.has_pose(ItemId(3)));
        assert!((p.pose(ItemId(3)) * DVec3::X - DVec3::NEG_Z).length() < 1e-9);
        p.set_pose(ItemId(3), DQuat::IDENTITY);
        assert!(p.poses.is_empty());
        p.poses.push((ItemId(4), [f64::NAN, 0.0, 0.0, 1.0]));
        p.poses.push((ItemId(5), [0.0, 0.0, 0.0, 1.0]));
        let p = p.sanitized(|id| id != ItemId(5));
        assert!(p.poses.is_empty());
    }

    #[test]
    fn plates_keep_their_pins_and_names_in_step() {
        let mut p = PrintSettings::default();
        p.set_pin(ItemId(1), Some(2));
        assert_eq!(p.plates.len(), 3);
        assert_eq!(p.pin(ItemId(1)), Some(2));
        p.rename_plate(0, "  Wheel and feet ");
        assert_eq!(p.plate_name(0), "Wheel and feet");
        assert_eq!(p.plate_name(1), "Plate 2");
        p.remove_plate(1);
        assert_eq!(p.pin(ItemId(1)), Some(1));
        p.remove_plate(1);
        assert_eq!(p.pin(ItemId(1)), None);
        p.join(ItemId(7), Some(ItemId(1)));
        assert_eq!(p.joined, vec![(ItemId(7), ItemId(1))]);
        p.join(ItemId(7), None);
        assert!(p.joined.is_empty() && p.apart == vec![ItemId(7)]);
        let p = p.sanitized(|id| id != ItemId(7));
        assert!(p.apart.is_empty());
    }
}

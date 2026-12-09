//! The Print workspace's per-project settings: each body's print orientation. The model itself is never turned;
//! a pose only changes how the body is laid on the plate in the Print workspace and in files sent to a slicer.

use glam::{DQuat, DVec3};
use serde::{Deserialize, Serialize};

use crate::ItemId;

/// Most poses a project keeps (one per body).
pub const MAX_POSES: usize = 100_000;

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct PrintSettings {
    /// Each body's turn from the model onto the plate, as a quaternion (x, y, z, w). Bodies not listed print as
    /// modelled.
    pub poses: Vec<(ItemId, [f64; 4])>,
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

    /// Drops broken poses and those of bodies that no longer exist.
    pub fn sanitized(mut self, alive: impl Fn(ItemId) -> bool) -> Self {
        self.poses.retain(|(id, q)| alive(*id) && q.iter().all(|v| v.is_finite()) && q.iter().map(|v| v * v).sum::<f64>() > 1e-12);
        self.poses.truncate(MAX_POSES);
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
}

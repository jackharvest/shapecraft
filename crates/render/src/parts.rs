//! Bodies drawn in parts. Most faces with a material of their own are drawn with their body, the material in their corners. A
//! face of glass, a see-through one or one with a picture needs a draw of its own, and so does any face with its own
//! material on a body that is one of those.

use std::collections::HashMap;
use std::sync::Arc;

use shapecraft_doc::{Appearance, Body, ItemId};
use shapecraft_kernel::Mesh;

/// Faces of a body that share a material, as a mesh that keeps their numbers.
pub(crate) struct Part {
    pub mesh: Arc<Mesh>,
    pub look: Option<Appearance>,
}

struct Split {
    mesh: Arc<Mesh>,
    body: Option<Appearance>,
    faces: Vec<(u32, Appearance)>,
    parts: Arc<[Part]>,
    used: bool,
}

/// The parts of the bodies that have any, kept until the body changes.
#[derive(Default)]
pub(crate) struct Splits(HashMap<ItemId, Split>);

/// Whether a material can't be drawn along with others.
fn alone(a: &Appearance) -> bool {
    a.texture.is_some() || a.transmission > 0.0 || a.opacity < 0.999
}

impl Splits {
    /// Takes note of the bodies drawn now.
    pub fn update(&mut self, bodies: &[Body]) {
        self.0.values_mut().for_each(|s| s.used = false);
        for b in bodies {
            let whole = b.appearance.as_ref().is_some_and(alone);
            if b.face_appearances.is_empty() || !(whole || b.face_appearances.iter().any(|(_, a)| alone(a))) {
                continue;
            }
            if let Some(s) = self.0.get_mut(&b.id)
                && Arc::ptr_eq(&s.mesh, &b.mesh)
                && s.body == b.appearance
                && s.faces == b.face_appearances
            {
                s.used = true;
                continue;
            }
            let split = Split {
                mesh: b.mesh.clone(),
                body: b.appearance.clone(),
                faces: b.face_appearances.clone(),
                parts: split(b, whole).into(),
                used: true,
            };
            self.0.insert(b.id, split);
        }
        self.0.retain(|_, s| s.used);
    }

    /// The body's parts, the first one everything that's drawn with the body itself. `None`: it is drawn whole.
    pub fn of(&self, body: ItemId) -> Option<Arc<[Part]>> {
        self.0.get(&body).map(|s| s.parts.clone())
    }
}

/// With `whole` every face with a material of its own is taken out of the body, else only those that need it.
fn split(b: &Body, whole: bool) -> Vec<Part> {
    let mut looks: Vec<Option<Appearance>> = vec![b.appearance.clone()];
    let (mut by_look, mut part_of) = (HashMap::new(), HashMap::new());
    for (face, a) in b.face_appearances.iter().filter(|(_, a)| whole || alone(a)) {
        let part = *by_look.entry(format!("{a:?}")).or_insert_with(|| {
            looks.push(Some(a.clone()));
            looks.len() - 1
        });
        part_of.insert(*face, part);
    }
    let mut meshes: Vec<Mesh> = looks.iter().map(|_| Mesh::default()).collect();
    // Each of the body's corners: the part it was last copied to, and its number there.
    let mut latest = vec![(usize::MAX, 0u32); b.mesh.positions.len()];
    for (t, tri) in b.mesh.indices.as_chunks::<3>().0.iter().enumerate() {
        let face = b.mesh.triangle_faces.get(t).copied().unwrap_or(0);
        let part = part_of.get(&face).copied().unwrap_or(0);
        let Some(mesh) = meshes.get_mut(part).filter(|_| tri.iter().all(|i| (*i as usize) < latest.len())) else { continue };
        for &i in tri {
            let (Some(seen), Some(p)) = (latest.get_mut(i as usize), b.mesh.positions.get(i as usize)) else { continue };
            if seen.0 != part {
                *seen = (part, mesh.positions.len() as u32);
                mesh.positions.push(*p);
                mesh.normals.push(b.mesh.normals.get(i as usize).copied().unwrap_or([0.0, 0.0, 1.0]));
            }
            mesh.indices.push(seen.1);
        }
        mesh.triangle_faces.push(face);
    }
    meshes.into_iter().zip(looks).map(|(mesh, look)| Part { mesh: Arc::new(mesh), look }).collect()
}

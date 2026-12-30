use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};

use bevy::prelude::*;
use engine::prelude::*;
use serde::Deserialize;

use crate::variety::{Variant, Variation};

/// What an object is. Everything but its looks, which come with [`Objects::load`].
#[derive(Clone, Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Spec {
    pub id: String,
    /// What detectors trained on COCO call it, or what it is if COCO has no name for it.
    pub class: String,
    pub mass_kg: f32,
    pub place: Place,
    /// Against most things. 0.5 if `None`.
    #[serde(default)]
    pub friction: Option<f32>,
    /// Page of the original.
    pub source: String,
    pub credit: String,
    pub license: String,
}

/// Where in a room it belongs. Only things on the floor can be pushed around.
#[derive(Clone, Copy, Debug, Deserialize, PartialEq, Eq)]
pub enum Place {
    /// With its back to a wall.
    Wall,
    /// Chairs stand around it.
    DiningTable,
    Chair,
    /// Anywhere, upright.
    Free,
    Floor,
    /// A small thing that lies about and can be carried. Only rooms made from a recipe have them.
    Thing,
    /// Stands still, in rooms made from a recipe only.
    Furniture,
}

impl Place {
    /// Of the objects that [`crate::RoomLayout::generate`] uses.
    pub fn is_old(self) -> bool {
        !matches!(self, Place::Thing | Place::Furniture)
    }
}

#[derive(Debug)]
pub struct Object {
    pub spec: Spec,
    pub mesh: Arc<MeshAsset>,
    /// How high it is, seen from above.
    pub top: Arc<Top>,
    pub balance: Arc<Balance>,
}

/// Where the weight of an object is and what it can stand on: from its convex pieces, of even
/// density.
#[derive(Clone, Debug)]
pub struct Balance {
    pub center_of_mass: Vec3,
    corners: Vec<Vec3>,
}

impl Balance {
    pub fn of(hulls: &[Vec<Vec3>]) -> Self {
        let (mut sum, mut weight) = (Vec3::ZERO, 0.0);
        for hull in hulls {
            let low = hull.iter().copied().fold(Vec3::INFINITY, Vec3::min);
            let high = hull.iter().copied().fold(Vec3::NEG_INFINITY, Vec3::max);
            let volume = (high - low).element_product().max(1e-12);
            let middle = hull.iter().copied().sum::<Vec3>() / hull.len() as f32;
            sum += middle * volume;
            weight += volume;
        }
        Self {
            center_of_mass: sum / weight.max(1e-12),
            corners: hulls.concat(),
        }
    }

    pub(crate) fn scaled(&self, scale: Vec3) -> Self {
        Self {
            center_of_mass: self.center_of_mass * scale,
            corners: self.corners.iter().map(|&c| c * scale).collect(),
        }
    }

    /// Whether, turned so, it stays at rest on a flat surface: its center of mass is over what it
    /// stands on, or a ball's or a cylinder's is right over where it touches.
    pub fn stands(&self, turn: Quat) -> bool {
        let turned: Vec<Vec3> = self.corners.iter().map(|&c| turn * c).collect();
        let low = turned.iter().map(|c| c.y).fold(f32::INFINITY, f32::min);
        let high = turned.iter().map(|c| c.y).fold(f32::NEG_INFINITY, f32::max);
        // A sole or a base that isn't quite flat rocks onto what is within this of its bottom.
        let flat = 0.006 + 0.02 * (high - low);
        let feet: Vec<Vec2> = turned
            .iter()
            .filter(|c| c.y < low + flat)
            .map(|c| c.xz())
            .collect();
        let outline = convex_outline(feet);
        let center = turn * self.center_of_mass;
        // Leaned 6° it still comes back, as a thin book on its edge on a bed does not.
        inside(&outline, center.xz()) >= 0.1 * (center.y - low) - 0.003
    }
}

/// How far a point is inside a counter-clockwise outline; less than 0 outside, and for an outline of
/// one or two points, minus its distance to them.
fn inside(outline: &[Vec2], at: Vec2) -> f32 {
    let to_segment = |a: Vec2, b: Vec2| {
        let t = ((at - a).dot(b - a) / (b - a).length_squared().max(1e-12)).clamp(0.0, 1.0);
        at.distance(a + (b - a) * t)
    };
    match outline {
        [] => f32::NEG_INFINITY,
        [a] => -at.distance(*a),
        [a, b] => -to_segment(*a, *b),
        _ => {
            let edges = (0..outline.len()).map(|i| (outline[i], outline[(i + 1) % outline.len()]));
            let into = edges
                .clone()
                .map(|(a, b)| (b - a).perp_dot(at - a) / (b - a).length().max(1e-9))
                .fold(f32::INFINITY, f32::min);
            if into >= 0.0 {
                into
            } else {
                -edges
                    .map(|(a, b)| to_segment(a, b))
                    .fold(f32::INFINITY, f32::min)
            }
        }
    }
}

/// Andrew's monotone chain, counter-clockwise.
fn convex_outline(mut points: Vec<Vec2>) -> Vec<Vec2> {
    points.sort_by(|a, b| a.x.total_cmp(&b.x).then(a.y.total_cmp(&b.y)));
    points.dedup();
    if points.len() < 3 {
        return points;
    }
    let half = |points: &mut dyn Iterator<Item = Vec2>| {
        let mut chain: Vec<Vec2> = Vec::new();
        for p in points {
            while let [.., a, b] = chain[..]
                && (b - a).perp_dot(p - a) <= 0.0
            {
                chain.pop();
            }
            chain.push(p);
        }
        chain.pop();
        chain
    };
    let mut hull = half(&mut points.iter().copied());
    hull.extend(half(&mut points.iter().rev().copied()));
    hull
}

/// The height of the highest surface of an object over a grid on the floor, in its own frame.
#[derive(Clone, Debug)]
pub struct Top {
    low: Vec2,
    cell: Vec2,
    heights: Vec<f32>,
}

const TOP_CELLS: usize = 24;

impl Top {
    /// From triangles given by their corners.
    pub fn of(triangles: impl Iterator<Item = [Vec3; 3]> + Clone) -> Self {
        let corners = triangles.clone().flatten();
        let low = corners.clone().fold(Vec2::INFINITY, |a, c| a.min(c.xz()));
        let high = corners.fold(Vec2::NEG_INFINITY, |a, c| a.max(c.xz()));
        let cell = ((high - low) / TOP_CELLS as f32).max(Vec2::splat(1e-4));
        let mut heights = vec![f32::NEG_INFINITY; TOP_CELLS * TOP_CELLS];
        let index = |p: Vec2| ((p - low) / cell).floor().as_ivec2();
        for [a, b, c] in triangles {
            let (l, h) = (
                index(a.xz().min(b.xz()).min(c.xz())),
                index(a.xz().max(b.xz()).max(c.xz())),
            );
            for z in l.y.max(0)..=h.y.min(TOP_CELLS as i32 - 1) {
                for x in l.x.max(0)..=h.x.min(TOP_CELLS as i32 - 1) {
                    let lo = low + cell * Vec2::new(x as f32, z as f32);
                    let (hi, cell) = (lo + cell, &mut heights[z as usize * TOP_CELLS + x as usize]);
                    // Corners inside the cell, or else where the triangle covers its middle.
                    let inside = |p: Vec3| p.x >= lo.x && p.x <= hi.x && p.z >= lo.y && p.z <= hi.y;
                    for p in [a, b, c].into_iter().filter(|&p| inside(p)) {
                        *cell = cell.max(p.y);
                    }
                    if let Some(y) = height_over(a, b, c, (lo + hi) / 2.0) {
                        *cell = cell.max(y);
                    }
                }
            }
        }
        Self { low, cell, heights }
    }

    pub(crate) fn scaled(&self, scale: Vec3) -> Self {
        Self {
            low: self.low * scale.xz(),
            cell: self.cell * scale.xz(),
            heights: self.heights.iter().map(|h| h * scale.y).collect(),
        }
    }

    /// Highest surface over a point, or `None` where there is nothing.
    pub fn height(&self, at: Vec2) -> Option<f32> {
        let i = ((at - self.low) / self.cell).floor().as_ivec2();
        let n = TOP_CELLS as i32;
        if i.x < 0 || i.y < 0 || i.x >= n || i.y >= n {
            return None;
        }
        Some(self.heights[(i.y * n + i.x) as usize]).filter(|h| h.is_finite())
    }
}

fn height_over(a: Vec3, b: Vec3, c: Vec3, p: Vec2) -> Option<f32> {
    let (v0, v1, v2) = (b.xz() - a.xz(), c.xz() - a.xz(), p - a.xz());
    let d = v0.perp_dot(v1);
    if d.abs() < 1e-12 {
        return None;
    }
    let (u, v) = (v2.perp_dot(v1) / d, v0.perp_dot(v2) / d);
    (u >= 0.0 && v >= 0.0 && u + v <= 1.0).then_some(a.y + u * (b.y - a.y) + v * (c.y - a.y))
}

impl Object {
    /// Width, height and depth.
    pub fn size(&self) -> Vec3 {
        let (low, high) = self.mesh.bounds();
        high - low
    }

    /// Of its mesh, which is right for closed meshes only.
    pub fn density_kg_m3(&self) -> f32 {
        self.spec.mass_kg / self.mesh.volume().max(1e-9)
    }
}

/// Every object, with textures for floors.
#[derive(Debug)]
pub struct Objects {
    pub all: Vec<Object>,
    /// And how much of a real floor each covers, m.
    pub floors: Vec<(Arc<Texture>, f32)>,
    variants: Mutex<HashMap<VariantKey, Arc<Variant>>>,
}

/// Object, variant, and the bits of the scale, aspect and hue of the variation.
type VariantKey = (usize, u8, u32, u32, bool);

/// Where `go-task objects:get` puts the objects: `$ROBOTS_OBJECTS`, or else `robots/objects/<version>` in
/// [`cache_folder`].
pub fn default_folder() -> PathBuf {
    if let Some(folder) = std::env::var_os("ROBOTS_OBJECTS") {
        return folder.into();
    }
    cache_folder()
        .join("robots/objects")
        .join(env!("CARGO_PKG_VERSION"))
}

/// The user's cache: `$XDG_CACHE_HOME`, or else `.cache` in their home folder, on every system. That is where
/// the Python tools of the project write (`Path.home() / ".cache"`), so both find the same files. Without a home
/// folder it is the system's folder for temporary files, never a folder relative to where the program started.
pub fn cache_folder() -> PathBuf {
    let set = |name| std::env::var_os(name).filter(|v| !v.is_empty());
    let home = || set("HOME").or_else(|| set("USERPROFILE"));
    set("XDG_CACHE_HOME")
        .map(PathBuf::from)
        .or_else(|| home().map(|h| PathBuf::from(h).join(".cache")))
        .unwrap_or_else(std::env::temp_dir)
}

#[derive(Deserialize)]
struct Index {
    objects: Vec<Spec>,
    /// File and side in meters.
    floors: Vec<(String, f32)>,
}

#[derive(Deserialize)]
struct MoreObjects {
    objects: Vec<Spec>,
}

impl Objects {
    /// Reads `index.ron`, the objects and the floors in `folder`, then those in `rooms.ron` if it is
    /// there, and adds the things that this module makes itself. Takes a second or so; share the
    /// result between worlds.
    pub fn load(folder: &Path) -> Result<Self, String> {
        let read = |name: &str| {
            let path = folder.join(name);
            std::fs::read(&path).map_err(|e| format!("{}: {e}", path.display()))
        };
        let index = String::from_utf8(read("index.ron")?).map_err(|e| e.to_string())?;
        let index: Index = ron::from_str(&index).map_err(|e| format!("index.ron: {e}"))?;
        let object = |spec: Spec| {
            let file = format!("{}.glb", spec.id);
            let (mesh, top, balance) =
                mesh(&read(&file)?, &spec).map_err(|e| format!("{file}: {e}"))?;
            let (mesh, top, balance) = (Arc::new(mesh), Arc::new(top), Arc::new(balance));
            Ok::<_, String>(Object {
                spec,
                mesh,
                top,
                balance,
            })
        };
        let more = match std::fs::read_to_string(folder.join("rooms.ron")) {
            Ok(text) => {
                let more: MoreObjects =
                    ron::from_str(&text).map_err(|e| format!("rooms.ron: {e}"))?;
                more.objects
            }
            Err(_) => Vec::new(),
        };
        let floor = |(file, side): (String, f32)| {
            let floor = texture(&read(&file)?).map_err(|e| format!("{file}: {e}"))?;
            Ok::<_, String>((floor, side))
        };
        let mut all = index
            .objects
            .into_iter()
            .chain(more)
            .map(object)
            .collect::<Result<Vec<_>, _>>()?;
        all.extend(crate::made::things());
        let floors = index
            .floors
            .into_iter()
            .map(floor)
            .collect::<Result<_, _>>()?;
        Ok(Self::new(all, floors))
    }

    pub fn new(all: Vec<Object>, floors: Vec<(Arc<Texture>, f32)>) -> Self {
        Self {
            all,
            floors,
            variants: Mutex::default(),
        }
    }

    pub(crate) fn variant(&self, i: usize, k: u8, v: &Variation) -> Arc<Variant> {
        let key = (i, k, v.scale.to_bits(), v.aspect.to_bits(), v.hue);
        let mut variants = self.variants.lock().expect("not poisoned");
        variants
            .entry(key)
            .or_insert_with(|| Arc::new(crate::variety::variant(&self.all[i], k, v)))
            .clone()
    }

    /// Names that [`crate::RoomConfig::target`] can be.
    pub fn classes(&self) -> Vec<&str> {
        let old = self.all.iter().filter(|o| o.spec.place.is_old());
        let mut classes: Vec<_> = old.map(|o| o.spec.class.as_str()).collect();
        classes.sort_unstable();
        classes.dedup();
        classes
    }

    /// The object with this id.
    pub fn find(&self, id: &str) -> Option<usize> {
        self.all.iter().position(|o| o.spec.id == id)
    }
}

fn texture(file: &[u8]) -> Result<Arc<Texture>, String> {
    let picture = image::load_from_memory(file).map_err(|e| e.to_string())?;
    Texture::new(picture.into_rgba8().into_raw()).map(Arc::new)
}

/// Things that hold others, whose hollow matters.
const HOLLOW: [&str; 12] = [
    "cup",
    "bowl",
    "vase",
    "plate",
    "wine glass",
    "waste basket",
    "toy bin",
    "frying pan",
    "pot",
    "basket",
    "teapot",
    "dustpan",
];

/// Small solid things collide as one convex piece: a toy of thirty pieces costs some thirty
/// times as much to simulate while it moves, for a shape that a hand can't tell apart.
const ONE_PIECE_M: f32 = 0.2;

/// The first mesh of a .glb is what it looks like, the second its convex pieces.
fn mesh(file: &[u8], spec: &Spec) -> Result<(MeshAsset, Top, Balance), String> {
    let file = gltf::Gltf::from_slice(file).map_err(|e| e.to_string())?;
    let data = file.blob.as_deref().ok_or("has no data")?;
    let buffer = |_: gltf::Buffer| Some(data);
    let surface = |m: gltf::Material| {
        let look = m.pbr_metallic_roughness();
        let picture = look.base_color_texture().map(|t| {
            let gltf::image::Source::View { view, .. } = t.texture().source().source() else {
                return Err("its pictures must be inside the file".to_string());
            };
            texture(&data[view.offset()..view.offset() + view.length()])
        });
        let [r, g, b, _] = look.base_color_factor();
        let roughness = look.roughness_factor();
        Ok::<_, String>(Surface {
            color: Color::linear_rgb(r, g, b),
            texture: picture.transpose()?,
            // Very rough surfaces look matte, which is faster to draw.
            roughness: (roughness < 0.7).then_some(roughness),
        })
    };
    let surfaces = file.materials().map(surface).collect::<Result<_, _>>()?;
    let mut meshes = file.meshes();
    let (Some(looks), Some(pieces)) = (meshes.next(), meshes.next()) else {
        return Err("needs two meshes: looks and convex pieces".into());
    };
    let mut vertices = Vec::new();
    let mut triangles = Vec::new();
    for part in looks.primitives() {
        let reader = part.reader(buffer);
        let first = vertices.len() as u32;
        let (Some(positions), Some(normals), Some(uvs), Some(indices)) = (
            reader.read_positions(),
            reader.read_normals(),
            reader.read_tex_coords(0),
            reader.read_indices(),
        ) else {
            return Err("needs positions, normals, texture positions and indices".into());
        };
        let corners = positions.zip(normals).zip(uvs.into_f32());
        vertices.extend(corners.map(|((position, normal), uv)| Vertex {
            position: position.into(),
            normal: normal.into(),
            uv: uv.into(),
        }));
        let surface = part.material().index().ok_or("needs materials")? as u32;
        let indices: Vec<u32> = indices.into_u32().map(|i| i + first).collect();
        let corners = indices.as_chunks::<3>().0.iter();
        triangles.extend(corners.map(|&vertices| Triangle { vertices, surface }));
    }
    // The convex pieces reach up to 16 mm past what one sees, which stands on the floor and
    // against walls; they would be inside them.
    let looks_low = vertices
        .iter()
        .map(|v| v.position)
        .fold(Vec3::INFINITY, Vec3::min);
    let looks_high = vertices
        .iter()
        .map(|v| v.position)
        .fold(Vec3::NEG_INFINITY, Vec3::max);
    let hulls: Vec<Vec<Vec3>> = pieces
        .primitives()
        .filter_map(|p| p.reader(buffer).read_positions())
        .map(|corners| {
            corners
                .map(|c| Vec3::from(c).clamp(looks_low, looks_high))
                .collect()
        })
        .collect();
    let balance = Balance::of(&hulls);
    let low = hulls
        .iter()
        .flatten()
        .copied()
        .fold(Vec3::INFINITY, Vec3::min);
    let high = hulls
        .iter()
        .flatten()
        .copied()
        .fold(Vec3::NEG_INFINITY, Vec3::max);
    let small = (high - low).max_element() < ONE_PIECE_M;
    let hulls = if spec.place == Place::Thing && small && !HOLLOW.contains(&spec.class.as_str()) {
        vec![hulls.concat()]
    } else {
        hulls
    };
    let corners = triangles
        .iter()
        .map(|t: &Triangle| t.vertices.map(|v| vertices[v as usize].position));
    let top = Top::of(corners);
    Ok((
        MeshAsset::new(vertices, triangles, surfaces, hulls)?,
        top,
        balance,
    ))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_tall_box_stands_and_a_tilted_one_falls() {
        let corners = (0..8)
            .map(|i| {
                Vec3::new(
                    (i & 1) as f32 * 0.1,
                    (i >> 1 & 1) as f32 * 0.3,
                    (i >> 2) as f32 * 0.1,
                )
            })
            .collect();
        let balance = Balance::of(&[corners]);
        assert!(balance.stands(Quat::IDENTITY));
        assert!(balance.stands(Quat::from_rotation_x(std::f32::consts::FRAC_PI_2)));
        assert!(!balance.stands(Quat::from_rotation_x(0.6)));
        let ball: Vec<Vec3> = (0..200)
            .map(|i| {
                let (a, b) = (i as f32 * 2.4, (i as f32 / 100.0) - 1.0);
                let r = (1.0 - b * b).sqrt();
                Vec3::new(r * a.cos(), b, r * a.sin()) * 0.1
            })
            .collect();
        assert!(Balance::of(&[ball]).stands(Quat::IDENTITY));
    }
}

use std::path::{Path, PathBuf};
use std::sync::Arc;

use bevy::prelude::*;
use engine::prelude::*;
use serde::Deserialize;

/// What an object is. Everything but its looks, which come with [`Objects::load`].
#[derive(Clone, Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Spec {
    pub id: String,
    /// What detectors trained on COCO call it, or what it is if COCO has no name for it.
    pub class: String,
    pub mass_kg: f32,
    pub place: Place,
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
}

/// Every object, with textures for floors.
#[derive(Debug)]
pub struct Objects {
    pub all: Vec<Object>,
    /// And how much of a real floor each covers, m.
    pub floors: Vec<(Arc<Texture>, f32)>,
}

/// Where `go-task objects:get` puts the objects: `$ROBOTS_OBJECTS`, or else in the user's cache.
pub fn default_folder() -> PathBuf {
    if let Some(folder) = std::env::var_os("ROBOTS_OBJECTS") {
        return folder.into();
    }
    let cache = std::env::var_os("XDG_CACHE_HOME").map(PathBuf::from);
    let home = || PathBuf::from(std::env::var_os("HOME").unwrap_or_default()).join(".cache");
    cache
        .unwrap_or_else(home)
        .join("robots/objects")
        .join(env!("CARGO_PKG_VERSION"))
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
            let (mesh, top) = mesh(&read(&file)?).map_err(|e| format!("{file}: {e}"))?;
            let (mesh, top) = (Arc::new(mesh), Arc::new(top));
            Ok::<_, String>(Object { spec, mesh, top })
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
        Ok(Self {
            all,
            floors: index
                .floors
                .into_iter()
                .map(floor)
                .collect::<Result<_, _>>()?,
        })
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

/// The first mesh of a .glb is what it looks like, the second its convex pieces.
fn mesh(file: &[u8]) -> Result<(MeshAsset, Top), String> {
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
    let hulls = pieces
        .primitives()
        .filter_map(|p| p.reader(buffer).read_positions())
        .map(|corners| corners.map(Vec3::from).collect())
        .collect();
    let corners = triangles
        .iter()
        .map(|t: &Triangle| t.vertices.map(|v| vertices[v as usize].position));
    let top = Top::of(corners);
    Ok((MeshAsset::new(vertices, triangles, surfaces, hulls)?, top))
}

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
}

#[derive(Debug)]
pub struct Object {
    pub spec: Spec,
    pub mesh: Arc<MeshAsset>,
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

impl Objects {
    /// Reads `index.ron`, the objects and the floors in `folder`. Takes a second or so; share the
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
            let mesh = mesh(&read(&file)?).map_err(|e| format!("{file}: {e}"))?;
            let mesh = Arc::new(mesh);
            Ok::<_, String>(Object { spec, mesh })
        };
        let floor = |(file, side): (String, f32)| {
            let floor = texture(&read(&file)?).map_err(|e| format!("{file}: {e}"))?;
            Ok::<_, String>((floor, side))
        };
        Ok(Self {
            all: index
                .objects
                .into_iter()
                .map(object)
                .collect::<Result<_, _>>()?,
            floors: index
                .floors
                .into_iter()
                .map(floor)
                .collect::<Result<_, _>>()?,
        })
    }

    /// Names that [`crate::RoomConfig::target`] can be.
    pub fn classes(&self) -> Vec<&str> {
        let mut classes: Vec<_> = self.all.iter().map(|o| o.spec.class.as_str()).collect();
        classes.sort_unstable();
        classes.dedup();
        classes
    }
}

fn texture(file: &[u8]) -> Result<Arc<Texture>, String> {
    let picture = image::load_from_memory(file).map_err(|e| e.to_string())?;
    Texture::new(picture.into_rgba8().into_raw()).map(Arc::new)
}

/// The first mesh of a .glb is what it looks like, the second its convex pieces.
fn mesh(file: &[u8]) -> Result<MeshAsset, String> {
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
    MeshAsset::new(vertices, triangles, surfaces, hulls)
}

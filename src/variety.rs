//! Variants of objects: other sizes, proportions, colours, densities and friction, drawn per room.

use std::sync::Arc;

use bevy::prelude::*;
use engine::prelude::*;
use rand::{Rng, SeedableRng};
use rand_chacha::ChaCha8Rng;

use crate::load::{Balance, Object, Objects, Place, Top};

/// How much the objects of a room differ from the originals. A room without one (`None` in the
/// configs) has the originals.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Variation {
    /// Relative spread of the size, within the real sizes of the object's class.
    pub scale: f32,
    /// Relative spread of each side on top of that.
    pub aspect: f32,
    /// Relative spread of the density.
    pub density: f32,
    /// Friction from the range of the material, else 0.5.
    pub friction: bool,
    /// Colours change as much as the material allows.
    pub hue: bool,
}

impl Default for Variation {
    fn default() -> Self {
        Self {
            scale: 0.12,
            aspect: 0.04,
            density: 0.2,
            friction: true,
            hue: true,
        }
    }
}

/// Variants of each object; a room picks one. Each is a mesh that the cameras keep.
pub const VARIANTS: u8 = 8;
/// Furniture is made in few sizes.
const FURNITURE_SCALE: f32 = 0.05;
const FURNITURE_ASPECT: f32 = 0.02;
const VARIETY_SALT: u64 = 0x7661_7269_6574_7921;
const VARIANT_SALT: u64 = 0x7661_7269_616e_7473;

struct Material {
    friction: (f32, f32),
    /// Relative spread of colour channels.
    tint: f32,
}

const WOOD: Material = Material {
    friction: (0.35, 0.6),
    tint: 0.12,
};
const CERAMIC: Material = Material {
    friction: (0.4, 0.7),
    tint: 0.2,
};
const PLASTIC: Material = Material {
    friction: (0.3, 0.5),
    tint: 0.35,
};
const METAL: Material = Material {
    friction: (0.3, 0.6),
    tint: 0.05,
};
const FABRIC: Material = Material {
    friction: (0.5, 0.8),
    tint: 0.35,
};
const FOOD: Material = Material {
    friction: (0.4, 0.7),
    tint: 0.08,
};
const PAPER: Material = Material {
    friction: (0.35, 0.55),
    tint: 0.15,
};
const RUBBER: Material = Material {
    friction: (0.7, 1.0),
    tint: 0.3,
};

fn material(class: &str) -> &'static Material {
    match class {
        "chair" | "dining table" | "bed" | "side table" | "nightstand" | "shelf" | "stool"
        | "bench" | "cutting board" | "crate" | "bookend" | "picture frame" | "xylophone"
        | "puzzle" | "blocks" | "pull toy" | "broom" | "clipboard" => &WOOD,
        "cup" | "bowl" | "plate" | "vase" | "teapot" | "casserole" | "potted plant" => &CERAMIC,
        "frying pan" | "pot" | "kettle" | "spoon" | "fork" | "knife" | "scissors" | "toaster"
        | "oven" | "microwave" | "coffee maker" | "fire hydrant" | "lamp" | "dish rack" => &METAL,
        "couch" | "towel" | "teddy bear" | "backpack" | "hat" | "gloves" | "handbag"
        | "pencil case" | "suitcase" | "doll" | "toy animal" => &FABRIC,
        "apple" | "banana" | "lemon" | "bread" | "croissant" | "donut" | "cake" => &FOOD,
        "book" | "board game" | "cereal box" | "paper ball" | "crayons" | "basket" => &PAPER,
        "shoe" | "boot" | "boots" | "sports ball" => &RUBBER,
        _ => &PLASTIC,
    }
}

/// Real largest sides of a class, m.
fn real_size(class: &str) -> Option<(f32, f32)> {
    Some(match class {
        "cup" => (0.07, 0.14),
        "bowl" => (0.1, 0.3),
        "plate" => (0.15, 0.32),
        "bottle" => (0.15, 0.35),
        "book" => (0.15, 0.35),
        "shoe" | "boot" | "boots" => (0.2, 0.34),
        "sports ball" => (0.06, 0.3),
        "apple" | "lemon" => (0.06, 0.1),
        "banana" => (0.15, 0.25),
        "spoon" | "fork" => (0.13, 0.22),
        "knife" => (0.17, 0.33),
        "teddy bear" => (0.15, 0.6),
        "chair" => (0.75, 1.1),
        "couch" => (1.4, 2.6),
        "bed" => (1.9, 2.2),
        "dining table" => (0.8, 2.2),
        _ => return None,
    })
}

/// One of the [`VARIANTS`] of an object: its shape, without what a room draws anew.
#[derive(Debug)]
pub(crate) struct Variant {
    scale: Vec3,
    mesh: Arc<MeshAsset>,
    top: Arc<Top>,
    balance: Arc<Balance>,
}

/// FNV-1a, which stays the same in every build.
fn hash(text: &str) -> u64 {
    text.bytes().fold(0xcbf2_9ce4_8422_2325, |h, b| {
        (h ^ b as u64).wrapping_mul(0x0100_0000_01b3)
    })
}

fn is_furniture(object: &Object) -> bool {
    !matches!(object.spec.place, Place::Floor | Place::Thing)
}

pub(crate) fn variant(object: &Object, k: u8, v: &Variation) -> Variant {
    let mut rng = ChaCha8Rng::seed_from_u64(hash(&object.spec.id) ^ k as u64 ^ VARIANT_SALT);
    let (spread, aspect) = if is_furniture(object) {
        (v.scale.min(FURNITURE_SCALE), v.aspect.min(FURNITURE_ASPECT))
    } else {
        (v.scale, v.aspect)
    };
    let largest = object.size().max_element().max(1e-3);
    let (mut low, mut high) = (1.0 - spread, 1.0 + spread);
    if let Some((small, big)) = real_size(&object.spec.class) {
        low = low.max((small / largest).min(1.0));
        high = high.min((big / largest).max(1.0));
    }
    let overall = if low < high {
        rng.random_range(low..=high)
    } else {
        1.0
    };
    let mut side = || 1.0 + aspect * rng.random_range(-1.0f32..=1.0);
    let scale = overall * Vec3::new(side(), side(), side());
    let tint = if v.hue {
        material(&object.spec.class).tint
    } else {
        0.0
    };
    let rng = std::cell::RefCell::new(rng);
    let mesh = object.mesh.varied(scale, |s| {
        let mut rng = rng.borrow_mut();
        let light = 1.0 + tint * rng.random_range(-0.5f32..=0.5);
        let mut channel = || light * (1.0 + tint * rng.random_range(-0.5f32..=0.5));
        let (r, g, b) = (channel(), channel(), channel());
        let c = s.color.to_linear();
        Surface {
            color: Color::linear_rgba(
                (c.red * r).min(1.0),
                (c.green * g).min(1.0),
                (c.blue * b).min(1.0),
                c.alpha,
            ),
            ..s.clone()
        }
    });
    Variant {
        scale,
        mesh: Arc::new(mesh),
        top: Arc::new(object.top.scaled(scale)),
        balance: Arc::new(object.balance.scaled(scale)),
    }
}

impl Objects {
    /// A copy, in the same order, with each object one of its [`VARIANTS`] and its density and
    /// friction drawn anew, all from `seed`. Call it on the loaded objects, which keep the variants.
    pub fn varied(&self, seed: u64, v: &Variation) -> Objects {
        let mut rng = ChaCha8Rng::seed_from_u64(seed ^ VARIETY_SALT);
        let all = self
            .all
            .iter()
            .enumerate()
            .map(|(i, object)| {
                let k = rng.random_range(0..VARIANTS);
                let density = 1.0 + v.density * rng.random_range(-1.0f32..=1.0);
                let range = material(&object.spec.class).friction;
                let friction = rng.random_range(range.0..=range.1);
                let variant = self.variant(i, k, v);
                let mut spec = object.spec.clone();
                spec.mass_kg *= density * variant.scale.element_product();
                if v.friction {
                    spec.friction = Some(friction);
                }
                Object {
                    spec,
                    mesh: variant.mesh.clone(),
                    top: variant.top.clone(),
                    balance: variant.balance.clone(),
                }
            })
            .collect();
        Objects::new(all, self.floors.clone())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::load::Spec;

    fn box_triangles(low: Vec3, high: Vec3) -> Vec<[Vec3; 3]> {
        let corner = |i: u32| {
            Vec3::new(
                if i & 1 == 0 { low.x } else { high.x },
                if i & 2 == 0 { low.y } else { high.y },
                if i & 4 == 0 { low.z } else { high.z },
            )
        };
        let faces = [
            [0, 2, 3, 1],
            [4, 5, 7, 6],
            [0, 1, 5, 4],
            [2, 6, 7, 3],
            [0, 4, 6, 2],
            [1, 3, 7, 5],
        ];
        faces
            .iter()
            .flat_map(|&[a, b, c, d]| [[a, b, c], [a, c, d]])
            .map(|t| t.map(corner))
            .collect()
    }

    fn cube(id: &str, class: &str, place: Place, side: f32) -> Object {
        let (low, high) = (
            Vec3::new(-0.5, 0.0, -0.5) * side,
            Vec3::new(0.5, 1.0, 0.5) * side,
        );
        let triangles = box_triangles(low, high);
        let top = Top::of(triangles.clone().into_iter());
        let vertices = triangles
            .iter()
            .flatten()
            .map(|&position| Vertex {
                position,
                normal: Vec3::Y,
                uv: Vec2::ZERO,
            })
            .collect();
        let triangles = (0..triangles.len() as u32)
            .map(|t| Triangle {
                vertices: [3 * t, 3 * t + 1, 3 * t + 2],
                surface: 0,
            })
            .collect();
        let hull: Vec<Vec3> = box_triangles(low, high).into_iter().flatten().collect();
        let balance = Balance::of(std::slice::from_ref(&hull));
        let surface = Surface {
            color: Color::srgb(0.5, 0.3, 0.2),
            texture: None,
            roughness: None,
        };
        let mesh = MeshAsset::new(vertices, triangles, vec![surface], vec![hull]).unwrap();
        Object {
            spec: Spec {
                id: id.into(),
                class: class.into(),
                mass_kg: 0.4,
                place,
                friction: None,
                source: String::new(),
                credit: String::new(),
                license: String::new(),
            },
            mesh: Arc::new(mesh),
            top: Arc::new(top),
            balance: Arc::new(balance),
        }
    }

    fn objects() -> Objects {
        Objects::new(
            vec![
                cube("block", "blocks", Place::Thing, 0.1),
                cube("mug", "cup", Place::Thing, 0.1),
                cube("stand", "side table", Place::Wall, 0.5),
            ],
            Vec::new(),
        )
    }

    #[test]
    fn same_seed_same_variants_and_mass_follows_volume() {
        let objects = objects();
        let v = Variation::default();
        let mut sizes = std::collections::HashSet::new();
        for seed in 0..40 {
            let varied = objects.varied(seed, &v);
            for (base, other) in objects.all.iter().zip(&varied.all) {
                assert_eq!(base.spec.id, other.spec.id);
                let ratio = other.density_kg_m3() / base.density_kg_m3();
                assert!((ratio - 1.0).abs() <= v.density + 1e-3, "{ratio}");
                assert!((0.3..=0.7).contains(&other.spec.friction.unwrap()));
                let grown = other.size() / base.size();
                let spread = if is_furniture(base) { 0.08 } else { 0.17 };
                assert!((grown - 1.0).abs().max_element() < spread, "{grown}");
            }
            sizes.insert(varied.all[0].size().x.to_bits());
            assert!((0.07..=0.14).contains(&varied.all[1].size().max_element()));
        }
        assert!(sizes.len() > 1 && sizes.len() <= VARIANTS as usize);
        let (a, b) = (objects.varied(3, &v), objects.varied(3, &v));
        for (x, y) in a.all.iter().zip(&b.all) {
            assert_eq!(x.spec.mass_kg, y.spec.mass_kg);
            assert!(Arc::ptr_eq(&x.mesh, &y.mesh));
        }
    }

    #[test]
    fn a_scaled_top_and_balance_match_the_scaled_mesh() {
        let base = cube("block", "blocks", Place::Thing, 0.1);
        let v = Variation {
            aspect: 0.3,
            ..default()
        };
        let variant = variant(&base, 2, &v);
        let (low, high) = variant.mesh.bounds();
        let top = Top::of(box_triangles(low, high).into_iter());
        for (x, z) in [(0.0, 0.0), (0.03, -0.02), (-0.04, 0.04)] {
            let at = Vec2::new(x, z) * variant.scale.xz();
            let (a, b) = (top.height(at).unwrap(), variant.top.height(at).unwrap());
            assert!((a - b).abs() < 1e-5, "{a} {b}");
        }
        let middle = (low + high) / 2.0;
        assert!(variant.balance.center_of_mass.distance(middle) < 1e-5);
    }
}

use std::collections::VecDeque;
use std::f32::consts::{PI, TAU};

use bevy::prelude::*;
use engine::light::Room;
use engine::prelude::*;
use rand::seq::{IndexedRandom, SliceRandom};
use rand::{Rng, SeedableRng};
use rand_chacha::ChaCha8Rng;

use crate::load::{Object, Objects, Place};

#[derive(Clone, Debug)]
pub struct RoomConfig {
    /// Range of the side of the square floor, m.
    pub size_m: (f32, f32),
    /// Range of the number of small things on the floor.
    pub things: (usize, usize),
    /// Class of an object that has to be there and that the robot can get to. Any if `None`.
    pub target: Option<String>,
    /// Space that the robot needs around its center.
    pub robot_radius_m: f32,
    /// How close the robot has to be able to come to the edge of the target.
    pub reach_m: f32,
    pub lighting: LightingConfig,
}

impl Default for RoomConfig {
    fn default() -> Self {
        Self {
            size_m: (4.0, 6.0),
            things: (5, 12),
            target: None,
            robot_radius_m: 0.2,
            reach_m: 0.3,
            lighting: LightingConfig {
                margin_m: 0.0,
                ..default()
            },
        }
    }
}

/// An object standing in a room.
#[derive(Clone, Debug, PartialEq)]
pub struct Piece {
    /// In [`Objects::all`].
    pub object: usize,
    /// x and z of its center.
    pub at: Vec2,
    pub yaw: f32,
    /// Half its width and depth.
    half: Vec2,
}

impl Piece {
    fn new(object: usize, at: Vec2, yaw: f32, objects: &Objects) -> Self {
        let half = objects.all[object].size().xz() / 2.0;
        Self {
            object,
            at,
            yaw,
            half,
        }
    }

    /// Distance on the floor from a point to the rectangle around the object, 0 inside.
    pub fn distance(&self, point: Vec2) -> f32 {
        let (sin, cos) = self.yaw.sin_cos();
        let d = point - self.at;
        let local = Vec2::new(cos * d.x - sin * d.y, sin * d.x + cos * d.y);
        (local.abs() - self.half).max(Vec2::ZERO).length()
    }

    fn corners(&self) -> [Vec2; 4] {
        let (sin, cos) = self.yaw.sin_cos();
        [(-1.0, -1.0), (1.0, -1.0), (1.0, 1.0), (-1.0, 1.0)].map(|(x, z)| {
            let v = self.half * Vec2::new(x, z);
            self.at + Vec2::new(cos * v.x + sin * v.y, cos * v.y - sin * v.x)
        })
    }

    /// Whether the rectangles of two objects come closer than `gap`, seen along the four
    /// directions of their sides.
    fn meets(&self, other: &Self, gap: f32) -> bool {
        let (a, b) = (self.corners(), other.corners());
        [self.yaw, other.yaw].iter().all(|yaw| {
            let (sin, cos) = yaw.sin_cos();
            [Vec2::new(cos, -sin), Vec2::new(sin, cos)]
                .iter()
                .all(|&axis| {
                    let range = |c: [Vec2; 4]| {
                        let along = c.map(|v| v.dot(axis));
                        let low = along.into_iter().fold(f32::INFINITY, f32::min);
                        (low, along.into_iter().fold(f32::NEG_INFINITY, f32::max))
                    };
                    let ((a0, a1), (b0, b1)) = (range(a), range(b));
                    a0 < b1 + gap && b0 < a1 + gap
                })
        })
    }

    fn inside(&self, half_room: f32) -> bool {
        let edge = half_room - 0.01;
        self.corners().iter().all(|c| c.abs().max_element() <= edge)
    }
}

#[derive(Clone, Debug)]
pub struct RoomLayout {
    pub size_m: f32,
    pub pieces: Vec<Piece>,
    /// The robot's place, and which way it faces.
    pub start: Vec2,
    pub heading: f32,
    /// In `pieces`.
    pub target: usize,
    pub lighting: Lighting,
    floor: usize,
}

/// Distance between the points where a robot is tried, m.
const CELL_M: f32 = 0.1;
/// Walls farther apart than this have room for another piece of furniture.
const WALL_M_PER_PIECE: f32 = 2.2;

impl RoomLayout {
    /// Furniture along the walls, perhaps a dining table, and things on the floor. There is
    /// always a way from the start to the target.
    pub fn generate(seed: u64, config: &RoomConfig, objects: &Objects) -> Result<Self, String> {
        let class = config.target.as_deref();
        let wanted: Vec<usize> = (0..objects.all.len())
            .filter(|&i| class.is_none_or(|c| objects.all[i].spec.class == c))
            .collect();
        if wanted.is_empty() || objects.floors.is_empty() {
            let known = objects.classes().join(", ");
            return Err(format!(
                "no object is a `{}`; there are {known}",
                class.unwrap_or("")
            ));
        }
        let mut rng = ChaCha8Rng::seed_from_u64(seed);
        for _ in 0..200 {
            let target = *wanted.choose(&mut rng).expect("not empty");
            if let Some(layout) = Self::attempt(&mut rng, config, objects, target) {
                return Ok(layout);
            }
        }
        Err("found no way to furnish the room: make it larger or use fewer things".into())
    }

    fn attempt(
        rng: &mut ChaCha8Rng,
        config: &RoomConfig,
        objects: &Objects,
        target: usize,
    ) -> Option<Self> {
        let (low, high) = config.size_m;
        let size = if low < high {
            rng.random_range(low..high)
        } else {
            low
        };
        let half = size / 2.0;
        let of = |place: Place| -> Vec<usize> {
            let all = objects.all.iter().enumerate();
            all.filter(|(_, o)| o.spec.place == place)
                .map(|(i, _)| i)
                .collect()
        };
        let mut pieces: Vec<Piece> = Vec::new();
        let place_of_target = objects.all[target].spec.place;

        let against_wall = |rng: &mut ChaCha8Rng, object: usize| {
            let depth = objects.all[object].size().z;
            let side = rng.random_range(0..4) as f32 * PI / 2.0;
            let inward = Vec2::new(side.sin(), side.cos());
            let along = Vec2::new(inward.y, -inward.x);
            let gap = rng.random_range(0.02..0.08);
            let at = inward * (depth / 2.0 + gap - half) + along * rng.random_range(-half..half);
            Piece::new(object, at, side, objects)
        };
        let anywhere = |rng: &mut ChaCha8Rng, object: usize| {
            let at = Vec2::new(rng.random_range(-half..half), rng.random_range(-half..half));
            Piece::new(object, at, rng.random_range(0.0..TAU), objects)
        };
        // The target first, while there is room.
        if place_of_target == Place::Wall {
            try_add(&mut pieces, half, 0.1, || against_wall(rng, target))?;
        } else if !matches!(place_of_target, Place::Chair | Place::DiningTable) {
            try_add(&mut pieces, half, 0.1, || anywhere(rng, target))?;
        }

        let tables = of(Place::DiningTable);
        let chairs = of(Place::Chair);
        let with_table = matches!(place_of_target, Place::DiningTable) || rng.random_bool(0.5);
        if with_table && !tables.is_empty() {
            let table = if place_of_target == Place::DiningTable {
                target
            } else {
                *tables.choose(rng)?
            };
            let turned = |rng: &mut ChaCha8Rng| {
                let mut piece = anywhere(rng, table);
                piece.yaw = rng.random_range(0..4) as f32 * PI / 2.0 + rng.random_range(-0.1..0.1);
                piece
            };
            let at = try_add(&mut pieces, half, 0.5, || turned(rng))?;
            let (table, chair) = (pieces[at].clone(), *chairs.choose(rng)?);
            let depth = objects.all[chair].size().z;
            for side in 0..4 {
                if rng.random_bool(0.3) {
                    continue;
                }
                // Facing the table, pulled out a bit.
                let yaw = table.yaw + side as f32 * PI / 2.0;
                let out = Vec2::new(yaw.sin(), yaw.cos());
                let edge = if side % 2 == 0 {
                    table.half.y
                } else {
                    table.half.x
                };
                let at = table.at + out * (edge + depth * rng.random_range(0.35..0.8));
                let turn = PI + rng.random_range(-0.3..0.3);
                let piece = Piece::new(chair, at, yaw + turn, objects);
                let others = pieces
                    .iter()
                    .enumerate()
                    .filter(|(i, _)| *i + 1 != pieces.len());
                let free = others
                    .map(|(_, p)| p)
                    .all(|p| *p == table || !p.meets(&piece, 0.05));
                if piece.inside(half) && free {
                    pieces.push(piece);
                }
            }
        }
        if place_of_target == Place::Chair && !pieces.iter().any(|p| p.object == target) {
            try_add(&mut pieces, half, 0.1, || anywhere(rng, target))?;
        }

        let mut furniture = of(Place::Wall);
        furniture.extend(of(Place::Free));
        furniture.shuffle(rng);
        let count = (4.0 * size / WALL_M_PER_PIECE) as usize;
        for object in furniture.into_iter().filter(|&o| o != target).take(count) {
            // Full rooms are fine without it.
            let _ = match objects.all[object].spec.place {
                Place::Wall => try_add(&mut pieces, half, 0.1, || against_wall(rng, object)),
                _ => try_add(&mut pieces, half, 0.1, || anywhere(rng, object)),
            };
        }
        let mut things = of(Place::Floor);
        things.shuffle(rng);
        let count = rng.random_range(config.things.0..=config.things.1);
        for object in things.into_iter().filter(|&o| o != target).take(count) {
            let _ = try_add(&mut pieces, half, 0.1, || anywhere(rng, object));
        }

        let target = pieces.iter().position(|p| p.object == target)?;
        let start = find_start(rng, &pieces, half, config, target)?;
        let lighting = Lighting::generate(rng.random(), size, 0, &config.lighting);
        Some(Self {
            size_m: size,
            pieces,
            start,
            heading: rng.random_range(-PI..PI),
            target,
            lighting,
            floor: rng.random_range(0..objects.floors.len()),
        })
    }

    /// Distance on the floor from a point to the nearest object of the target's class.
    pub fn distance_to_target(&self, point: Vec2, objects: &Objects) -> f32 {
        let class = |p: &Piece| &objects.all[p.object].spec.class;
        let wanted = class(&self.pieces[self.target]);
        let same = self.pieces.iter().filter(|p| class(p) == wanted);
        same.map(|p| p.distance(point))
            .fold(f32::INFINITY, f32::min)
    }

    /// Spawns everything but the robot. To replace a room, first despawn every `StaticGeom`,
    /// `BodyTree`, `SimBody` and `Lamp`.
    pub fn spawn(&self, commands: &mut Commands, objects: &Objects, floor: &MaterialSpec) {
        let light = &self.lighting;
        for (lamp, pose) in &light.lamps {
            commands.spawn((Name::new("lamp"), *lamp, *pose));
        }
        commands.insert_resource(light.sky.clone());
        commands.insert_resource(light.clone());
        let mut wall = floor.clone();
        wall.roughness = None;
        for &(center, size, color) in &light.room {
            let geom = GeomDef::new("wall", Shape::Box(size), 0.0, wall.clone()).colored(color);
            let pose = Transform::from_translation(center);
            commands.spawn((Name::new("wall"), Room, StaticGeom(geom), pose));
        }
        let size = Vec3::new(self.size_m + 0.4, 0.2, self.size_m + 0.4);
        let (texture, side_m) = &objects.floors[self.floor];
        let geom = GeomDef::new("floor", Shape::Box(size), 0.0, floor.clone())
            .colored(Color::WHITE)
            .textured(texture.clone(), *side_m);
        let pose = Transform::from_xyz(0.0, -size.y / 2.0, 0.0);
        commands.spawn((Floor, Name::new("floor"), StaticGeom(geom), pose));
        for (i, piece) in self.pieces.iter().enumerate() {
            let object = &objects.all[piece.object];
            let pose = Transform::from_xyz(piece.at.x, 0.001, piece.at.y)
                .with_rotation(Quat::from_rotation_y(piece.yaw));
            spawn_object(commands, object, pose, &format!("{} {i}", object.spec.id));
        }
    }
}

/// Things on the floor can be pushed, the rest is too heavy for a small robot and stands still.
fn spawn_object(commands: &mut Commands, object: &Object, pose: Transform, name: &str) {
    let material = MaterialSpec {
        id: object.spec.id.clone(),
        density_kg_m3: 0.0,
        friction: 0.5,
        restitution: 0.0,
        roughness: None,
        source: "estimate".into(),
    };
    let mass_kg = object.spec.mass_kg;
    let geom = GeomDef::new(
        "object",
        Shape::Mesh(object.mesh.clone()),
        mass_kg,
        material,
    );
    if object.spec.place == Place::Floor {
        let mut body = BodyDef::new(name, JointDef::Free).at(pose);
        body.geoms.push(geom);
        commands.spawn((Name::new(name.to_string()), BodyTree(body)));
    } else {
        commands.spawn((Name::new(name.to_string()), StaticGeom(geom), pose));
    }
}

/// Tries a few places and returns the index of the new piece.
fn try_add(
    pieces: &mut Vec<Piece>,
    half_room: f32,
    gap: f32,
    mut draw: impl FnMut() -> Piece,
) -> Option<usize> {
    for _ in 0..30 {
        let piece = draw();
        if piece.inside(half_room) && pieces.iter().all(|p| !p.meets(&piece, gap)) {
            pieces.push(piece);
            return Some(pieces.len() - 1);
        }
    }
    None
}

/// A free place at least 1 m from the target, from where the robot can drive up to it.
fn find_start(
    rng: &mut ChaCha8Rng,
    pieces: &[Piece],
    half_room: f32,
    config: &RoomConfig,
    target: usize,
) -> Option<Vec2> {
    let radius = config.robot_radius_m;
    let n = ((half_room - radius) / CELL_M) as i32;
    let side = 2 * n + 1;
    let point = |i: i32| Vec2::new((i % side - n) as f32, (i / side - n) as f32) * CELL_M;
    let free: Vec<bool> = (0..side * side)
        .map(|i| pieces.iter().all(|p| p.distance(point(i)) > radius))
        .collect();
    let mut reached = vec![false; free.len()];
    let goal = &pieces[target];
    let mut todo: VecDeque<i32> = (0..side * side)
        .filter(|&i| free[i as usize] && goal.distance(point(i)) < config.reach_m)
        .collect();
    while let Some(i) = todo.pop_front() {
        if std::mem::replace(&mut reached[i as usize], true) {
            continue;
        }
        let (x, z) = (i % side, i / side);
        for (dx, dz) in [(-1, 0), (1, 0), (0, -1), (0, 1)] {
            let next = (z + dz) * side + x + dx;
            let inside = (0..side).contains(&(x + dx)) && (0..side).contains(&(z + dz));
            if inside && free[next as usize] && !reached[next as usize] {
                todo.push_back(next);
            }
        }
    }
    let starts: Vec<Vec2> = (0..side * side)
        .filter(|&i| reached[i as usize] && goal.distance(point(i)) > 1.0)
        .map(point)
        .collect();
    starts.choose(rng).copied()
}

#[cfg(test)]
mod tests {
    use std::sync::Arc;

    use super::*;
    use crate::load::Spec;

    /// A box of this size, upright on the floor.
    fn object(id: &str, class: &str, place: Place, size: Vec3) -> Object {
        let corner = |i: u32| {
            let sign = |bit: u32| if i & bit == 0 { -0.5 } else { 0.5 };
            (Vec3::new(sign(1), sign(2), sign(4)) + Vec3::Y / 2.0) * size
        };
        let vertices = (0..8)
            .map(|i| Vertex {
                position: corner(i),
                normal: Vec3::Y,
                uv: Vec2::ZERO,
            })
            .collect();
        let triangles = [[0, 2, 3], [4, 5, 7], [0, 1, 5], [2, 6, 7]]
            .map(|vertices| Triangle {
                vertices,
                surface: 0,
            })
            .to_vec();
        let surface = Surface {
            color: Color::WHITE,
            texture: None,
            roughness: None,
        };
        let hull = (0..8).map(corner).collect();
        let mesh = MeshAsset::new(vertices, triangles, vec![surface], vec![hull]).unwrap();
        Object {
            spec: Spec {
                id: id.into(),
                class: class.into(),
                mass_kg: 0.5,
                place,
                source: String::new(),
                credit: String::new(),
                license: String::new(),
            },
            mesh: Arc::new(mesh),
        }
    }

    fn objects() -> Objects {
        let pixels = vec![200; (Texture::SIDE * Texture::SIDE * 4) as usize];
        Objects {
            all: vec![
                object("sofa", "couch", Place::Wall, Vec3::new(1.8, 0.7, 0.8)),
                object("bed", "bed", Place::Wall, Vec3::new(2.0, 1.1, 0.9)),
                object(
                    "table",
                    "dining table",
                    Place::DiningTable,
                    Vec3::new(1.6, 0.8, 0.9),
                ),
                object("chair", "chair", Place::Chair, Vec3::new(0.45, 1.0, 0.55)),
                object(
                    "plant",
                    "potted plant",
                    Place::Free,
                    Vec3::new(0.6, 1.3, 0.6),
                ),
                object("ball", "sports ball", Place::Floor, Vec3::splat(0.22)),
                object("mug", "cup", Place::Floor, Vec3::splat(0.1)),
            ],
            floors: vec![(Arc::new(Texture::new(pixels).unwrap()), 1.7)],
        }
    }

    #[test]
    fn rooms_have_space_and_a_target_out_of_reach() {
        let objects = objects();
        for seed in 0..200 {
            let class = objects.classes()[seed as usize % 7].to_string();
            let config = RoomConfig {
                target: Some(class.clone()),
                ..default()
            };
            let room = RoomLayout::generate(seed, &config, &objects).unwrap();
            let target = &room.pieces[room.target];
            assert_eq!(objects.all[target.object].spec.class, class);
            for (i, a) in room.pieces.iter().enumerate() {
                assert!(a.inside(room.size_m / 2.0), "seed {seed}: {a:?}");
                assert!(a.distance(room.start) > 0.2, "seed {seed}: {a:?}");
                let place = |p: &Piece| objects.all[p.object].spec.place;
                for b in &room.pieces[..i] {
                    let seated = matches!((place(a), place(b)), (Place::Chair, Place::DiningTable));
                    assert!(seated || !a.meets(b, 0.0), "seed {seed}: {a:?} {b:?}");
                }
            }
        }
        let none = RoomConfig {
            target: Some("unicorn".into()),
            ..default()
        };
        assert!(RoomLayout::generate(0, &none, &objects).is_err());
    }

    #[test]
    fn same_seed_same_room_and_things_stay_where_they_are_put() {
        let objects = objects();
        let config = RoomConfig::default();
        let room = RoomLayout::generate(5, &config, &objects).unwrap();
        let again = RoomLayout::generate(5, &config, &objects).unwrap();
        assert_eq!((&room.pieces, room.start), (&again.pieces, again.start));

        let floor = MaterialSpec {
            id: "floor".into(),
            density_kg_m3: 0.0,
            friction: 0.7,
            restitution: 0.0,
            roughness: None,
            source: String::new(),
        };
        let mut app = headless_app(5);
        room.spawn(&mut app.world_mut().commands(), &objects, &floor);
        app.finish();
        app.cleanup();
        for _ in 0..120 {
            app.update();
        }
        let world = app.world_mut();
        let mut count = 0;
        for (pose, name) in world
            .query_filtered::<(&Transform, &Name), With<BodyTree>>()
            .iter(world)
        {
            let piece = name.rsplit(' ').next().unwrap().parse::<usize>().unwrap();
            let moved =
                pose.translation - Vec3::new(room.pieces[piece].at.x, 0.0, room.pieces[piece].at.y);
            assert!(moved.length() < 0.005, "{name} moved by {moved}");
            count += 1;
        }
        assert!(count > 0);
    }
}

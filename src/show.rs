//! Spawning a room made from a recipe, and its light.

use bevy::prelude::*;
use engine::light::Room;
use engine::prelude::{
    BodyDef, BodyTree, Carpet, Catch, Catches, Dirt as Specks, Fabric, Floor as FloorMark,
    Garment as Cloth, GarmentKind as ClothKind, GeomDef, JointDef, Lay, Lighting, LightingKind,
    MaterialSpec, Shape, StaticGeom, Window as SkyWindow,
};

use crate::built::{self, Stuff};
use crate::interior::{Draped, GarmentKind, Interior, Look};
use crate::inventory::{Listed, furniture_id, garment_id, thing_id};
use crate::load::Objects;
use crate::room::spawn_object;

pub const WALL_M: f32 = 0.1;

/// Boxes of a wall's face with holes for its doors and windows: center, size.
fn wall_boxes(interior: &Interior, w: usize) -> Vec<(Vec3, Vec3)> {
    let wall = interior.walls[w];
    let height = interior.ceiling_m;
    // Openings along the wall: from, to, bottom, top.
    let mut holes: Vec<(f32, f32, f32, f32)> = Vec::new();
    for d in interior.doors.iter().filter(|d| d.wall == w) {
        holes.push((
            d.along_m - d.width_m / 2.0,
            d.along_m + d.width_m / 2.0,
            0.0,
            d.height_m,
        ));
    }
    for o in interior.windows.iter().filter(|o| o.wall == w) {
        holes.push((
            o.along_m - o.width_m / 2.0,
            o.along_m + o.width_m / 2.0,
            o.sill_m,
            o.head_m,
        ));
    }
    holes.sort_by(|a, b| a.0.total_cmp(&b.0));
    // Past the corners where the wall turns away from the room, so that they close.
    let reach = |s: f32| {
        !interior
            .floor
            .holds(wall.at(s) - wall.inward() * (WALL_M / 2.0), 0.0)
    };
    let start = if reach(-WALL_M / 2.0) { -WALL_M } else { 0.0 };
    // The next wall closes the corner at the end; where it turns away from the room, it is
    // already in that corner.
    let next = interior.walls[(w + 1) % interior.walls.len()];
    let away = next.along().dot(-wall.inward()) > 0.5;
    let end = wall.length() - if away { WALL_M } else { 0.0 };
    let mut boxes = Vec::new();
    let mut push = |from: f32, to: f32, bottom: f32, top: f32| {
        if to - from > 1e-3 && top - bottom > 1e-3 {
            let middle = wall.at((from + to) / 2.0) - wall.inward() * (WALL_M / 2.0);
            let along = wall.along().abs();
            let size = Vec3::new(
                along.x * (to - from) + along.y * WALL_M,
                top - bottom,
                along.y * (to - from) + along.x * WALL_M,
            );
            boxes.push((Vec3::new(middle.x, (bottom + top) / 2.0, middle.y), size));
        }
    };
    let mut s = start;
    for &(from, to, bottom, top) in &holes {
        push(s, from, 0.0, height);
        push(from, to, 0.0, bottom);
        push(from, to, top, height);
        s = to;
    }
    push(s, end, 0.0, height);
    boxes
}

/// Lamps over the floor, daylight through the windows, and the room's own walls.
pub fn fit_light(light: &mut Lighting, interior: &Interior) {
    let size = interior.floor.size;
    let side = size.max_element();
    for (_, pose) in &mut light.lamps {
        let mut at = pose.translation.xz() / side * size;
        if !interior.floor.holds(at, 0.3) {
            at = -at;
        }
        if !interior.floor.holds(at, 0.3) {
            at = Vec2::ZERO;
        }
        pose.translation = Vec3::new(at.x, interior.ceiling_m - 0.005, at.y);
    }
    let color = light.wall_color;
    light.room.clear();
    for w in 0..interior.walls.len() {
        light.room.extend(
            wall_boxes(interior, w)
                .into_iter()
                .map(|(c, s)| (c, s, color)),
        );
    }
    let t = 0.2;
    light.room.push((
        Vec3::new(0.0, interior.ceiling_m + t / 2.0, 0.0),
        Vec3::new(size.x + 2.0 * t, t, size.y + 2.0 * t),
        Color::linear_rgb(0.75, 0.75, 0.75),
    ));
    light.sky.windows = interior
        .windows
        .iter()
        .map(|o| {
            let wall = interior.walls[o.wall];
            let at = wall.at(o.along_m);
            let along = wall.along();
            SkyWindow {
                center: Vec3::new(at.x, (o.sill_m + o.head_m) / 2.0, at.y),
                half_width: Vec3::new(along.x, 0.0, along.y) * o.width_m / 2.0,
                half_height: Vec3::Y * (o.head_m - o.sill_m) / 2.0,
            }
        })
        .collect();
    if light.kind == LightingKind::SunThroughWindow
        && let Some(o) = interior.windows.first()
    {
        // The sun stands outside the first window.
        let out = -interior.walls[o.wall].inward();
        let d = light.sky.sun_direction;
        let flat = Vec2::new(d.x, d.z).length();
        light.sky.sun_direction = Vec3::new(out.x * flat, d.y, out.y * flat);
    }
}

fn stuff(id: &str, friction: f32) -> MaterialSpec {
    MaterialSpec {
        id: id.into(),
        density_kg_m3: 0.0,
        friction,
        restitution: 0.0,
        roughness: None,
        source: "estimate".into(),
        ..default()
    }
}

/// Spawns a room made from a recipe; see [`crate::RoomLayout::spawn`].
pub fn spawn(
    interior: &Interior,
    light: &Lighting,
    commands: &mut Commands,
    objects: &Objects,
    floor: &MaterialSpec,
    floor_texture: usize,
) {
    for (lamp, pose) in &light.lamps {
        commands.spawn((Name::new("lamp"), *lamp, *pose));
    }
    commands.insert_resource(light.sky.clone());
    commands.insert_resource(light.clone());
    let mut wall = floor.clone();
    wall.roughness = None;
    for &(center, size, color) in &light.room {
        let geom = GeomDef::new("wall", Shape::Box(size), 0.0, wall.clone()).colored(color);
        commands.spawn((
            Name::new("wall"),
            Room,
            StaticGeom(geom),
            Transform::from_translation(center),
        ));
    }
    let size = interior.floor.size;
    let slab = Vec3::new(size.x + 0.4, 0.2, size.y + 0.4);
    let mut geom =
        GeomDef::new("floor", Shape::Box(slab), 0.0, floor.clone()).colored(Color::WHITE);
    if let Some((texture, side_m)) = objects.floors.get(floor_texture) {
        geom = geom.textured(texture.clone(), *side_m);
    }
    commands.spawn((
        FloorMark,
        Name::new("floor"),
        StaticGeom(geom),
        Transform::from_xyz(0.0, -0.1, 0.0),
    ));

    for d in 0..interior.doors.len() {
        if let Some(body) = door_body(interior, d) {
            commands.spawn((Name::new(format!("door {d}")), BodyTree(body)));
        }
    }
    for (i, (rect, bottom, top)) in interior.radiators.iter().enumerate() {
        let size = Vec3::new(rect.half.x * 2.0, top - bottom, rect.half.y * 2.0);
        let geom = GeomDef::new("radiator", Shape::Box(size), 0.0, Stuff::Steel.spec())
            .colored(Color::srgb(0.95, 0.95, 0.95));
        let pose = Transform::from_xyz(rect.at.x, (bottom + top) / 2.0, rect.at.y)
            .with_rotation(Quat::from_rotation_y(rect.yaw));
        commands.spawn((Name::new(format!("radiator {i}")), StaticGeom(geom), pose));
    }
    for (i, f) in interior.furniture.iter().enumerate() {
        let pose = Transform::from_xyz(f.rect.at.x, f.base_m, f.rect.at.y)
            .with_rotation(Quat::from_rotation_y(f.rect.yaw));
        let name = format!("{} {i}", f.name);
        match &f.look {
            Look::Object(o) => {
                let lift = 0.001 + rug_under(interior, f);
                let pose = pose.with_translation(pose.translation + Vec3::Y * lift);
                let entity = spawn_object(commands, &objects.all[*o], pose, &name);
                commands.entity(entity).insert(Listed(furniture_id(i)));
            }
            Look::Built(built) => {
                let open: Vec<(usize, f32)> = interior
                    .open
                    .iter()
                    .filter(|o| o.furniture == Some(i))
                    .map(|o| (o.part, o.by))
                    .collect();
                let free = f.loose || (!anchored(interior, i));
                // It stands on a rug under any of its feet, not in it.
                let pose =
                    pose.with_translation(pose.translation + Vec3::Y * rug_under(interior, f));
                let catches = built
                    .moving
                    .iter()
                    .filter(|m| m.catch_n > 0.0)
                    .map(catch_of)
                    .collect();
                commands.spawn((
                    Name::new(name.clone()),
                    Listed(furniture_id(i)),
                    BodyTree(built.body(&name, pose, free, &open)),
                    Catches(catches),
                ));
            }
            Look::Mat { color, thickness_m } => {
                let size = Vec3::new(f.rect.half.x * 2.0, *thickness_m, f.rect.half.y * 2.0);
                let geom =
                    GeomDef::new("rug", Shape::Box(size), 0.0, stuff("rug", 0.8)).colored(*color);
                let pose = pose.with_translation(pose.translation + Vec3::Y * thickness_m / 2.0);
                let rug = (Name::new(name), Listed(furniture_id(i)), Carpet);
                commands.spawn((rug, StaticGeom(geom), pose));
            }
        }
    }
    for (i, t) in interior.things.iter().enumerate() {
        let object = &objects.all[t.object];
        let name = format!("{} thing {i}", object.spec.id);
        let entity = spawn_object(commands, object, t.pose, &name);
        commands.entity(entity).insert(Listed(thing_id(i)));
    }
    for (i, g) in interior.garments.iter().enumerate() {
        let (kind, fabric, color) = cloth_of(g.kind);
        let lay = match g.how {
            Draped::Crumpled => Lay::Crumpled,
            Draped::OverChairBack | Draped::Hung => Lay::Hung,
            Draped::Folded => Lay::Folded(2),
            Draped::Flat => Lay::Flat,
        };
        let pose = Transform::from_translation(g.at).with_rotation(Quat::from_rotation_y(g.yaw));
        let mut cloth = Cloth::new(kind).laid(lay).colored(color).seeded(i as u64);
        cloth.fabric = fabric;
        let name = Name::new(format!("garment {i}"));
        commands.spawn((name, Listed(garment_id(i)), cloth, pose));
    }
    let scatters = interior.dirt.clone();
    commands.queue(move |world: &mut World| {
        let Some(mut specks) = world.get_resource_mut::<Specks>() else {
            return;
        };
        for s in &scatters {
            if let Some(kind) = specks.kind(s.kind.name()) {
                specks.scatter(kind, s.count, s.low, s.high);
            }
        }
    });
}

/// The engine's garment for ours: it has no jacket or scarf yet.
/// The engine's cloth for a garment. Jackets and scarves stand in as a T-shirt and a dish towel
/// of heavier fabric, so that they weigh what real ones do (0.7 and 0.15 kg); a throw is a
/// heavier fleece (0.8 kg).
fn cloth_of(kind: GarmentKind) -> (ClothKind, Fabric, Color) {
    let heavier = |kind: ClothKind, name, g_per_m2, bending_n_m| Fabric {
        name,
        g_per_m2,
        bending_n_m,
        ..kind.fabric()
    };
    match kind {
        GarmentKind::Shirt => (
            ClothKind::TShirt,
            ClothKind::TShirt.fabric(),
            Color::srgb(0.85, 0.85, 0.8),
        ),
        GarmentKind::Trousers => (
            ClothKind::Trousers,
            ClothKind::Trousers.fabric(),
            Color::srgb(0.2, 0.25, 0.4),
        ),
        GarmentKind::Sock => (
            ClothKind::Sock,
            ClothKind::Sock.fabric(),
            Color::srgb(0.15, 0.15, 0.15),
        ),
        GarmentKind::Jacket => (
            ClothKind::TShirt,
            heavier(ClothKind::TShirt, "padded jacket", 800.0, 4.0e-5),
            Color::srgb(0.3, 0.35, 0.3),
        ),
        GarmentKind::Scarf => (
            ClothKind::DishTowel,
            heavier(ClothKind::DishTowel, "knitted scarf", 470.0, 1.5e-5),
            Color::srgb(0.6, 0.2, 0.2),
        ),
        GarmentKind::Towel => (
            ClothKind::BathTowel,
            ClothKind::BathTowel.fabric(),
            Color::srgb(0.9, 0.9, 0.95),
        ),
        GarmentKind::DishTowel => (
            ClothKind::DishTowel,
            ClothKind::DishTowel.fabric(),
            Color::srgb(0.85, 0.8, 0.7),
        ),
        GarmentKind::Blanket => (
            ClothKind::Blanket,
            heavier(ClothKind::Blanket, "heavy fleece", 410.0, 2.0e-5),
            Color::srgb(0.55, 0.45, 0.6),
        ),
    }
}

/// Whether a built piece is fixed in place. Kitchen units are screwed to the wall, and so are
/// tall storage pieces, as ASTM F2057 and EN 14749 advise for chests over 0.69 m: free, most of
/// them would tip with a drawer open and a child's weight on it. Low open storage, such as shoe
/// racks, stands free and slides or tips when leaned on, and so does low storage with drawers
/// or doors (bedside tables, TV benches, pedestals) if `free_storage`; what stands on a free
/// piece is free too. Tables, beds and benches stay put for now.
/// The thickest rug under a piece's feet.
fn rug_under(interior: &Interior, f: &crate::interior::Furniture) -> f32 {
    let mut feet = f.feet();
    // A real object stands on whatever is under its outline.
    if feet.is_empty() {
        feet.push(f.rect);
    }
    let mats = interior.furniture.iter().filter_map(|m| match m.look {
        Look::Mat { thickness_m, .. } if feet.iter().any(|r| r.meets(&m.rect, 0.0)) => {
            Some(thickness_m)
        }
        _ => None,
    });
    mats.fold(0.0, f32::max)
}

pub fn anchored(interior: &Interior, i: usize) -> bool {
    let f = &interior.furniture[i];
    if f.base_m > 0.0 {
        return f.partner.is_none_or(|p| anchored(interior, p));
    }
    let kitchen = matches!(
        f.name.as_str(),
        "counter" | "sink" | "hob" | "dishwasher" | "fridge" | "pantry"
    );
    let Some(built) = f.built() else {
        return true;
    };
    if f.name == "bench" {
        return true;
    }
    let opens = !built.moving.is_empty();
    let storage = opens || built.surfaces.iter().any(|s| s.name != "top");
    kitchen || !storage || f.height_m > 0.69 || (opens && !interior.free_storage)
}

/// The catch that holds a door or drawer shut: the pull at its handle, gone some 6 mm open.
fn catch_of(m: &built::Moving) -> Catch {
    match m.motion {
        built::Motion::Slide { .. } => Catch {
            body: m.name.clone(),
            holds: m.catch_n,
            within: 0.006,
        },
        built::Motion::Hinge { axis } => {
            let lever = m.handle.reject_from(axis).length().max(0.05);
            Catch {
                body: m.name.clone(),
                holds: m.catch_n * lever,
                within: 0.006 / lever,
            }
        }
    }
}

/// A room door's leaf on its hinges, and the pin that they turn on.
pub fn door_body(interior: &Interior, d: usize) -> Option<BodyDef> {
    let door = &interior.doors[d];
    let leaf = door.leaf.as_ref()?;
    let walls = &interior.walls;
    let wall = walls[door.wall];
    let hinge = door.hinge(walls)?;
    let toward_latch = wall.along() * leaf.latch_side;
    let opens = if leaf.into_room {
        wall.inward()
    } else {
        -wall.inward()
    };
    // Clear of the wall on the side where it opens, so that it turns freely.
    let off = if leaf.into_room {
        leaf.thickness_m / 2.0 + 0.003
    } else {
        WALL_M + leaf.thickness_m / 2.0 + 0.003
    };
    let pivot =
        hinge + toward_latch * 0.01 + wall.inward() * if leaf.into_room { off } else { -off };
    // Local +x along the closed leaf toward the latch; turning about +Y moves +x toward −z.
    let yaw = (-toward_latch.y).atan2(toward_latch.x);
    let local_z = Vec2::new(yaw.sin(), yaw.cos());
    let axis = if local_z.dot(opens) < 0.0 {
        Vec3::Y
    } else {
        Vec3::NEG_Y
    };
    let start = interior
        .open
        .iter()
        .find(|o| o.furniture.is_none() && o.part == d)
        .map_or(0.0, |o| o.by);
    let pose = Transform::from_xyz(pivot.x, 0.0, pivot.y).with_rotation(Quat::from_rotation_y(yaw));
    let mut root = BodyDef::new(format!("door frame {d}"), JointDef::Fixed).at(pose);
    let pin = GeomDef::solid(
        "hinge pin",
        Shape::Box(Vec3::new(0.012, door.height_m - 0.1, 0.012)),
        Stuff::Steel.spec(),
    )
    .at(Transform::from_xyz(-0.012, door.height_m / 2.0, 0.0));
    root.geoms.push(pin);
    let color = Color::srgb(0.92, 0.91, 0.88);
    let panels = built::leaf(
        leaf.width_m,
        door.height_m - 0.01,
        leaf.thickness_m,
        leaf.handle_height_m,
        color,
    );
    let mut body = BodyDef::new(
        format!("door {d}"),
        JointDef::Hinge {
            axis,
            armature: 0.0,
            damping: 0.3,
            frictionloss: leaf.friction_nm,
            limits_rad: Some((0.0, leaf.open_rad)),
            start_rad: start,
        },
    )
    .at(Transform::from_xyz(0.0, 0.005, 0.0));
    let numbered = panels.iter().enumerate();
    body.geoms.extend(numbered.map(|(k, p)| GeomDef {
        name: format!("leaf {k} {}", p.name),
        ..built::geom(p)
    }));
    root.children.push(body);
    Some(root)
}

use super::*;
use crate::load::Place;
use crate::recipe::ROOM_TYPES;

/// The real objects if they are there, else boxes of about their size.
fn objects() -> Objects {
    if let Ok(objects) = Objects::load(&crate::default_folder()) {
        return objects;
    }
    let furniture = |id: &str| match id {
        id if id.starts_with("sofa") => Some(Vec3::new(2.0, 0.85, 0.9)),
        "armchair" | "green_chair" | "lounge_chair" => Some(Vec3::new(0.8, 0.9, 0.85)),
        "dining_chair" | "plastic_chair" | "school_chair" => Some(Vec3::new(0.45, 0.9, 0.5)),
        id if id.starts_with("basket") || id == "bin_small" => Some(Vec3::splat(0.4)),
        "waste_basket" => Some(Vec3::new(0.3, 0.35, 0.3)),
        "desk_lamp" => Some(Vec3::new(0.2, 0.45, 0.2)),
        "mirror" => Some(Vec3::new(0.5, 1.4, 0.04)),
        "plant" | "plant_tall" => Some(Vec3::new(0.45, 1.1, 0.45)),
        "side_table" | "side_table_tall" => Some(Vec3::new(0.5, 0.55, 0.5)),
        _ => None,
    };
    let mut all = crate::made::things();
    let mut add = |id: &str, class: &str| {
        if all.iter().any(|o| o.spec.id == id) {
            return;
        }
        let size = furniture(id).unwrap_or(Vec3::new(0.12, 0.08, 0.12));
        let mut object = crate::made::one_box(id, class, 0.3, size, Color::WHITE);
        if furniture(id).is_some() {
            object.spec.place = Place::Furniture;
        }
        all.push(object);
    };
    for name in ROOM_TYPES {
        let recipe = Recipe::named(name).unwrap();
        for item in &recipe.furniture {
            for (_, look) in &item.looks {
                if let Make::Object(ids) = look {
                    let class = item.class.as_deref().unwrap_or(&item.name);
                    ids.iter().for_each(|id| add(id, class));
                }
            }
        }
        for mess in &recipe.mess {
            mess.things.iter().for_each(|id| add(id, &mess.item));
        }
        for decor in &recipe.decor {
            decor.things.iter().for_each(|id| add(id, id));
        }
    }
    Objects::new(all, Vec::new())
}

fn summary(room: &RoomLayout) -> String {
    format!("{:?} {:?} {:?}", room.pieces, room.start, room.interior)
}

#[test]
fn a_footprint_turns_with_its_thing() {
    let objects = objects();
    let (low, high) = objects.all[0].mesh.bounds();
    let pose = Transform::from_xyz(1.0, 0.0, 2.0).with_rotation(Quat::from_rotation_y(0.7));
    let rect = footprint(&objects, 0, &pose);
    assert!((rect.yaw - 0.7).abs() < 1e-5);
    assert!(rect.half.abs_diff_eq((high - low).xz() / 2.0, 1e-4));
    let middle = pose.transform_point((low + high) / 2.0).xz();
    assert!(rect.at.abs_diff_eq(middle, 1e-4));
}

#[test]
fn same_seed_same_room() {
    let objects = objects();
    let config = FurnishConfig {
        mess: Some(2),
        ..Default::default()
    };
    for name in ROOM_TYPES {
        let recipe = Recipe::named(name).unwrap();
        let make = |seed| RoomLayout::furnish(seed, &recipe, &config, &objects).unwrap();
        assert_eq!(summary(&make(7)), summary(&make(7)));
        assert_ne!(summary(&make(7)), summary(&make(8)));
    }
}

#[test]
fn varied_rooms_keep_the_rules_and_off_is_as_before() {
    let objects = objects();
    let off = FurnishConfig {
        mess: Some(2),
        ..Default::default()
    };
    let on = FurnishConfig {
        variation: Some(Variation::default()),
        ..off.clone()
    };
    for name in ROOM_TYPES {
        let recipe = Recipe::named(name).unwrap();
        let plain = RoomLayout::furnish(4, &recipe, &off, &objects).unwrap();
        assert!(std::ptr::eq(plain.objects(&objects), &objects));
        for seed in 0..5 {
            let room = RoomLayout::furnish(seed, &recipe, &on, &objects).unwrap();
            let varied = room.objects(&objects);
            assert!(!std::ptr::eq(varied, &objects));
            let must: Vec<_> = rules::check(&room, &objects)
                .into_iter()
                .filter(|v| v.must)
                .collect();
            assert!(must.is_empty(), "{name} {seed}: {must:?}");
        }
    }
}

#[test]
fn every_kind_of_room_runs_in_physics() {
    let objects = objects();
    for name in ROOM_TYPES {
        let recipe = Recipe::named(name).unwrap();
        let config = FurnishConfig {
            mess: Some(3),
            dirt_specks: 2000,
            garments: 2,
            ..Default::default()
        };
        let room = RoomLayout::furnish(1, &recipe, &config, &objects).unwrap();
        let mut app = engine::prelude::headless_app(0);
        app.add_plugins(engine::prelude::DirtPlugin);
        let floor = engine::prelude::MaterialSpec::default();
        let world = app.world_mut();
        let mut queue = bevy::ecs::world::CommandQueue::default();
        room.spawn(&mut Commands::new(&mut queue, world), &objects, &floor);
        queue.apply(world);
        app.finish();
        app.cleanup();
        for _ in 0..30 {
            app.update();
        }
        let specks = app.world().resource::<engine::prelude::Dirt>().count();
        assert!(specks > 1000, "{name}: {specks} specks");
        let world = app.world_mut();
        let cloths: Vec<f32> = world
            .query::<&engine::prelude::ClothShape>()
            .iter(world)
            .map(|c| c.mass_kg.iter().sum())
            .collect();
        let garments = &room.interior.as_ref().unwrap().garments;
        assert_eq!(cloths.len(), garments.len(), "{name}");
        let (cloth, said): (f32, f32) = (
            cloths.iter().sum(),
            garments.iter().map(|g| g.mass_kg).sum(),
        );
        assert!(
            (cloth - said).abs() <= 0.15 * said + 0.01,
            "{name}: {cloth} kg of cloth, {said} kg said"
        );
    }
}

#[test]
fn wall_space_is_kept_free() {
    let objects = objects();
    let config = FurnishConfig {
        mess: Some(3),
        robot_radius_m: 0.3,
        wall_space: Some(Vec2::new(1.4, 1.0)),
        ..Default::default()
    };
    for name in ROOM_TYPES {
        let recipe = Recipe::named(name).unwrap();
        for seed in 0..20 {
            let room = RoomLayout::furnish(seed, &recipe, &config, &objects)
                .unwrap_or_else(|e| panic!("{name} {seed}: {e}"));
            let interior = room.interior.as_ref().unwrap();
            let kept = interior.wall_space.unwrap();
            assert!(
                kept.distance(room.start) > 0.3,
                "{name} {seed}: starts in it"
            );
            for f in &interior.furniture {
                let over = f.is_mat() || f.base_m >= 1.0;
                assert!(
                    over || !f.rect.meets(&kept, 0.0),
                    "{name} {seed}: {}",
                    f.name
                );
            }
            for t in &interior.things {
                let on_floor = matches!(t.on, Support::Floor | Support::Rug(_));
                assert!(
                    !on_floor || !t.rect.meets(&kept, 0.0),
                    "{name} {seed}: {}",
                    t.item
                );
            }
        }
    }
}

#[test]
fn nothing_starts_inside_anything_else() {
    let objects = objects();
    for variation in [None, Some(Variation::default())] {
        let config = FurnishConfig {
            mess: Some(3),
            variation,
            ..Default::default()
        };
        nothing_inside(&config, &objects);
    }
}

fn nothing_inside(config: &FurnishConfig, objects: &Objects) {
    for name in ROOM_TYPES {
        let recipe = Recipe::named(name).unwrap();
        for seed in 0..10 {
            let room = RoomLayout::furnish(seed, &recipe, config, objects).unwrap();
            let mut app = engine::prelude::headless_app(0);
            let floor = engine::prelude::MaterialSpec::default();
            let world = app.world_mut();
            let mut queue = bevy::ecs::world::CommandQueue::default();
            room.spawn(&mut Commands::new(&mut queue, world), objects, &floor);
            queue.apply(world);
            app.finish();
            app.cleanup();
            app.update();
            let mut physics = app.world_mut().resource_mut::<engine::prelude::Physics>();
            let overlaps = physics.overlaps(0.002);
            assert!(
                overlaps.is_empty(),
                "{name} {seed} {:?}: {overlaps:?}",
                config.variation
            );
        }
    }
}

#[test]
fn every_room_keeps_every_must_rule() {
    let objects = objects();
    let config = FurnishConfig::default();
    for name in ROOM_TYPES {
        let recipe = Recipe::named(name).unwrap();
        for seed in 0..200 {
            let room = RoomLayout::furnish(seed, &recipe, &config, &objects)
                .unwrap_or_else(|e| panic!("{name} {seed}: {e}"));
            let broken: Vec<_> = rules::check(&room, &objects)
                .into_iter()
                .filter(|v| v.must)
                .collect();
            assert!(broken.is_empty(), "{name} {seed}: {broken:?}");
            let interior = room.interior.as_ref().unwrap();
            for f in &interior.furniture {
                let Some(built) = f.built() else { continue };
                let moving = built.moving.iter().flat_map(|m| &m.panels);
                for panel in built.panels.iter().chain(moving) {
                    let size = panel.size;
                    assert!(size.min_element() > 0.0, "{name} {seed}: {} {size}", f.name);
                }
            }
        }
    }
}

//! Whether the solids of a furnished room start clear of each other.

use super::*;

/// Deeper than this, two solids of a room start inside each other.
pub(super) const INSIDE_M: f64 = 0.0005;
/// Most that a thing is lifted out of what it lies on.
pub(super) const LIFT_M: f32 = 0.04;

/// Whether the solids of a room start clear of each other, as the physics engine finds their
/// collision shapes. Furnishing works with footprints and the heights of surfaces, which are only
/// near them: a thing on a sofa's seat, a shelf or a rug may start in it. Such things are lifted
/// out, with what lies on them; one that is still in something when lifted 4 cm, such as one in
/// the side of a bookcase, throws the room away.
pub(super) fn solids_apart(layout: &mut RoomLayout, objects: &Objects) -> bool {
    let mut lifted = Vec::new();
    loop {
        let mut world = World::new();
        let mut queue = bevy::ecs::world::CommandQueue::default();
        let floor = engine::prelude::MaterialSpec::default();
        layout.spawn(&mut Commands::new(&mut queue, &world), objects, &floor);
        queue.apply(&mut world);
        let found = engine::prelude::start_penetrations(&mut world, INSIDE_M);
        if found.is_empty() {
            return true;
        }
        let Some(interior) = layout.interior.as_mut() else {
            return false;
        };
        lifted.resize(interior.things.len(), 0.0);
        let mut lift = vec![0.0f32; interior.things.len()];
        for (a, b, depth) in &found {
            let things = &interior.things;
            let upper = match (thing_named(a), thing_named(b)) {
                (Some(x), Some(y))
                    if things[x].pose.translation.y < things[y].pose.translation.y =>
                {
                    y
                }
                (Some(x), _) | (None, Some(x)) => x,
                (None, None) => return false,
            };
            lift[upper] = lift[upper].max(*depth as f32 + INSIDE_M as f32);
        }
        for t in 0..lift.len() {
            let up: f32 = (0..lift.len())
                .filter(|&below| on_pile_above(interior, t, below))
                .map(|below| lift[below])
                .sum();
            interior.things[t].pose.translation.y += up;
            lifted[t] += up;
            if lifted[t] > LIFT_M {
                return false;
            }
        }
    }
}

/// Whether thing `t` is `below` or lies on it, in a pile.
pub(super) fn on_pile_above(interior: &Interior, mut t: usize, below: usize) -> bool {
    loop {
        if t == below {
            return true;
        }
        match interior.things[t].stacked_on {
            Some(next) => t = next,
            None => return false,
        }
    }
}

/// The thing that a geom of a spawned room belongs to, by the name that `spawn` gives it.
pub(super) fn thing_named(geom: &str) -> Option<usize> {
    let body = geom.split('/').nth(1)?;
    body.rsplit_once(" thing ")?.1.parse().ok()
}

//! How things lie: tilts, turned boxes and footprints.

use super::*;

/// How a thing lying so is tilted, and the box around it when also turned by `yaw`.
pub fn turned_bounds(
    objects: &Objects,
    object: usize,
    lying: Lying,
    yaw: f32,
) -> (Quat, Vec3, Vec3) {
    let (low, high) = objects.all[object].mesh.bounds();
    let tilt = tilt(objects, object, lying);
    let (lo, hi) = turned_box(low, high, Quat::from_rotation_y(yaw) * tilt);
    (tilt, lo, hi)
}

pub(super) fn tilt(objects: &Objects, object: usize, lying: Lying) -> Quat {
    let size = objects.all[object].size();
    match lying {
        Lying::Upright => Quat::IDENTITY,
        // On its side, about its longer flat axis.
        Lying::Tipped | Lying::Flat if size.x >= size.z => Quat::from_rotation_x(FRAC_PI_2),
        Lying::Tipped | Lying::Flat => Quat::from_rotation_z(FRAC_PI_2),
    }
}

/// So, or the other way if it would fall over so and not that way.
pub(super) fn steady(objects: &Objects, object: usize, lying: Lying) -> Lying {
    let other = if lying == Lying::Upright {
        Lying::Tipped
    } else {
        Lying::Upright
    };
    let stands = |l| objects.all[object].balance.stands(tilt(objects, object, l));
    match (stands(lying), stands(other)) {
        (false, true) => other,
        // Standing neither way, it lies down, where it soon comes to rest.
        (false, false) => Lying::Tipped,
        _ => lying,
    }
}

pub(super) fn turned_box(low: Vec3, high: Vec3, rotation: Quat) -> (Vec3, Vec3) {
    let mut lo = Vec3::INFINITY;
    let mut hi = Vec3::NEG_INFINITY;
    for i in 0..8 {
        let pick = |bit: u32, a: f32, b: f32| if i & bit == 0 { a } else { b };
        let corner = Vec3::new(
            pick(1, low.x, high.x),
            pick(2, low.y, high.y),
            pick(4, low.z, high.z),
        );
        let p = rotation * corner;
        lo = lo.min(p);
        hi = hi.max(p);
    }
    (lo, hi)
}

/// The footprint of a thing at a pose.
pub fn footprint(objects: &Objects, object: usize, pose: &Transform) -> Rect {
    let (low, high) = objects.all[object].mesh.bounds();
    // In the frame turned by the thing's heading only, so that the rectangle hugs it.
    let up = pose.rotation * Vec3::Y;
    let flat = if up.y.abs() > 0.7 {
        pose.rotation * Vec3::Z
    } else {
        pose.rotation * Vec3::X
    };
    let yaw = flat.x.atan2(flat.z);
    let (lo, hi) = turned_box(low, high, Quat::from_rotation_y(-yaw) * pose.rotation);
    let middle = turn(yaw, ((lo + hi) / 2.0).xz());
    Rect::new(pose.translation.xz() + middle, yaw, (hi - lo).xz() / 2.0)
}

/// Whether a footprint's middle lies on a surface, at least `margin` inside its edge.
pub fn surface_holds(piece: &Furniture, s: usize, rect: &Rect, margin: f32) -> bool {
    let Some(surface) = piece.surfaces.get(s) else {
        return true;
    };
    let local = piece.rect.local(rect.at) - surface.at.xz();
    (surface.half - local.abs()).min_element() >= margin - 1e-4
}

/// Height of the seat or top of a downloaded piece: a low third of the heights near its middle.
pub fn seat_height(object: &crate::load::Object, rect: &Rect) -> Option<f32> {
    let mut heights: Vec<f32> = Vec::new();
    for i in 0..5 {
        for j in 0..5 {
            let local = Vec2::new(
                (i as f32 / 4.0 - 0.5) * 1.2 * rect.half.x,
                (j as f32 / 4.0 - 0.3) * rect.half.y,
            );
            heights.extend(object.top.height(local));
        }
    }
    heights.sort_by(f32::total_cmp);
    heights.get(heights.len() / 3).copied()
}

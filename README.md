# objects

Real furniture and things for simulated rooms: 80 objects of 36 kinds in their real size, most of them
kinds that detectors trained on COCO know, and rooms furnished with them. Rooms made from recipes add
82 downloaded things (dishes, toys, shoes, books, food...) and a few that this module makes itself,
and build cabinets, wardrobes, kitchens, beds and doors from panels, with doors and drawers on real
joints.

The objects are not in this repository. `go-task objects:get` downloads the originals from
[Poly Haven](https://polyhaven.com) (CC0) and Google's
[scanned objects](https://github.com/kevinzakka/mujoco_scanned_objects) (CC-BY 4.0), checks them
against `tools/sources.json`, and prepares them on your computer. `CREDITS.txt` beside them names
every author: keep it with the objects if you pass them on, and credit Google Research for pictures
of its objects. The weights are estimates.

## Public API

Everything other modules and users may rely on. If it's not listed here, it's internal.

- `Objects::load(folder)`: reads the prepared folder (about a second; share it between worlds).
  `default_folder()` is `$ROBOTS_OBJECTS`, or else a folder in the user's cache. `cache_folder()` is that cache
  (`$XDG_CACHE_HOME`, or `.cache` in the home folder, as the project's Python tools have it), for others that keep
  files there. `classes()` lists the kinds.
- `Object { spec, mesh, balance }`, with `spec.id`, `class`, `mass_kg`, `place`, `friction` (0.5 if `None`),
  `source`, `credit`, `license`, and `size()`, `density_kg_m3()`. `balance.stands(turn)` says whether it stays standing turned so (its centre
  of mass at least a tenth of its height inside what it stands on). Small solid things (under 0.2 m,
  not hollow like cups and bowls) collide as one convex piece.
- `RoomLayout::generate(seed, &RoomConfig, &objects)`: a room with furniture along the walls, perhaps a
  dining table, things on the floor, light, and always a way from the robot's `start` to the `target`.
  `spawn` puts it in a world. `distance_to_target(point)` is the distance to the nearest one.
- `Objects::new(all, floors)`: objects of your own.
- `objects.varied(seed, &Variation)`: a copy in the same order, each object one of its `VARIANTS` (8) in size,
  proportions and colour, and with density and friction drawn anew. `Variation { scale, aspect, density, friction,
  hue }` says how much; sizes stay within the real ones of a class, furniture changes by 5 % at most. The loaded
  objects keep the variants, so that cameras keep a bounded number of meshes: call it on them.
- `RoomConfig { size_m, things, target, robot_radius_m, reach_m, platform_m, lighting, variation }`. `platform_m` is a range
  of step heights: four steps up to a platform against a wall, with a railing (`RoomLayout::platform`).
- `variation: Some(Variation)` in either config makes the room of objects varied from `seed`. Pass the loaded
  objects to `spawn`, `entries`, `distance_to_target` and `check` as before; `layout.objects(&objects)` is the
  varied copy that a room's `Piece::object` and things index.
- `RoomLayout::is_free(point, radius_m)`: whether a robot can stand there, on the platform too.
  `floor_height(point, radius_m)`: the top of the thickest rug within the radius, where a robot there starts.
- `Piece`: an object's place in a room; `Piece::placed(object, rect)`, `rect()` its footprint, `distance(point)`.
- `Rect`: engine's `footprint::Rect` (see its README), re-exported.

### Rooms from recipes

- `Recipe::named(name)` for one of `ROOM_TYPES` (`living`, `kitchen`, `bedroom`, `child`, `hall`,
  `office`; the RON files in `rooms/`), or `Recipe::from_ron(text)` for your own.
- `RoomLayout::furnish(seed, &recipe, &FurnishConfig, &objects)`: one room with walls, doors,
  windows, furniture, things where they belong and, by `mess` level (0 tidy to 3), things out of
  place, clothes and dirt. It tries rooms until one breaks no "must" rule of `check` and at most two
  "should" rules, or fails after `tries` saying why most rooms failed. `layout.interior` holds it
  all; `spawn` puts it in a world like a generated room.
- `FurnishConfig { robot_radius_m, reach_m, reach_band_m, push_n, vacuum_m, mess, dirt_specks,
  garments, target, lighting, tries, free_storage, wall_space, variation }`: the robot it is for (handles and homes only count within
  `reach_band_m` and below `push_n`), and the dirt budget in specks. `wall_space: Some(size)` keeps a stretch of
  wall `size.x` wide and the floor `size.y` deep before it free of furniture, things on the floor and the robot's
  start, such as for a bench of tools; `interior.wall_space` is that `Rect`, its back along the wall.
- `check(&layout, &objects) -> Vec<Violation { rule, must, what }>` and `RULES`: the rules of the
  interior spec (`docs/rooms/rooms.md`, section 9), one violation per rule at most.
- `presence(&recipe, &[&Interior]) -> Vec<Presence { name, mess, wanted, placed }>`: how often rooms
  hold each piece (share of rooms) and each mess item (per room) against the recipe; it should be at
  least 0.7 of it (`Presence::ok`).
- Mess items may say `stacks: Some((p, most))`: with chance `p` one goes on top of a same item on a
  surface, at most `most` high, smaller on bigger (plates, bowls). `Thing::stacked_on` and
  `Interior::pile_of(thing)` tell the pile.
- Recipe items may say `or:` (a second place, such as a pedestal beside the desk when it doesn't fit
  under it) and `hung_m:` (on the wall with its bottom this high, such as a mirror). A piece placed
  `Facing` another is placed with it as a pair; a recipe may set `max_mean_g_m2` (rule M8).
- `Interior { kind, mess, floor, walls, ceiling_m, doors, windows, radiators, furniture, things,
  garments, homes, dirt, dirt_zones, open, .. }` with `Furniture { name, class, rect, look, surfaces,
  .. }`, `Thing { object, item, pose, on, belongs, mess, .. }` and `Home`.
- Furniture that opens is `Look::Built(Built)`: panels, and `moving` parts with a `Motion` (`Hinge` or
  `Slide` about an axis), limits, dry friction, damping and the force to open it. `spawn` makes each a
  `BodyTree` with engine `Hinge` and `Slide` joints; `Opened` lists what starts open. A part's
  `catch_n` (magnet catches, the fridge's seal) becomes an engine `Catch` that holds it shut until
  pulled harder. Kitchen units and storage over 0.69 m (chests, wardrobes, shelves) are fixed, as if
  anchored to the wall as ASTM F2057 advises; low open storage (shoe racks) stands free, and so does
  low storage with drawers or doors (bedside tables, TV benches, pedestals) unless
  `FurnishConfig::free_storage` is off; a free piece starts with its drawers and lids at most 0.4
  open, so that it doesn't tip; what stands on a free piece is free too (`anchored(&interior, i)`). Tables, beds and benches are fixed. Drawer boxes have 3 mm hardboard bottoms and 8 mm backs; their runners' friction
  is fixed, not growing with the load. Room doors are unlatched leaves on a hinge. `Cabinet`, `Row`,
  `Fittings` build your own.
- Dirt: `Interior::dirt` is a list of `Scatter { kind, count, low, high, kg, zone, .. }` in 10 cm
  squares, that `spawn` hands to the engine's `Dirt::scatter`; `Dirt` names the engine's kinds.
  `dirt_specks` (10^5) caps the specks per room; each speck stands for more mass when real dirt
  would need more.
- Clothes: `Interior::garments` are `Garment { kind, item, at, yaw, on, how, rect, mass_kg, belongs,
  mess }`, plain data, at most `FurnishConfig::garments` (8) per room: cloth at rest costs nothing, laying it down costs
  about 0.6 s a garment when the room is made.
  `spawn` makes each the engine's cloth (`engine::prelude::Garment`, laid `Crumpled`, `Hung`, `Folded`
  or `Flat`); jackets and scarves are a T-shirt and a dish towel of heavier fabric (0.7 and 0.15 kg)
  until the engine has them.
- `layout.entries(&objects)` lists furniture (`f3`), things (`t12`) and garments (`g0`) with class,
  place, what they are on, the class of where they belong and whether they are open;
  `layout.dirt_patches()` the dirt of each zone; `support_at(point)` what a moved thing is on.
  `spawn` marks their entities with `Listed(id)`.

## Usage

```toml
[dependencies]
objects = { git = "https://github.com/timroboticus/objects", tag = "v0.15.0" }
```

## Development

```sh
go-task check          # fmt, clippy, tests
go-task objects:get    # into artifacts/, needs uv
cargo run --release --example rooms -- kitchen 3 --mess 2   # describe one room and its rule breaks
cargo run --release --example rooms -- --many 200 --out DIR # contact sheet, rule pass rates, times
go-task objects:lock   # after adding to tools/objects.toml: pins the new downloads
```

## License

[MIT](LICENSE-MIT) or [Apache-2.0](LICENSE-APACHE), at your option.

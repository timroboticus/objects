# objects

Real furniture and things for simulated rooms: 80 objects of 36 kinds in their real size, most of them
kinds that detectors trained on COCO know, and rooms furnished with them.

The objects are not in this repository. `go-task objects:get` downloads the originals from
[Poly Haven](https://polyhaven.com) (CC0) and Google's
[scanned objects](https://github.com/kevinzakka/mujoco_scanned_objects) (CC-BY 4.0), checks them
against `tools/sources.json`, and prepares them on your computer. `CREDITS.txt` beside them names
every author: keep it with the objects if you pass them on, and credit Google Research for pictures
of its objects. The weights are estimates.

## Public API

Everything other modules and users may rely on. If it's not listed here, it's internal.

- `Objects::load(folder)`: reads the prepared folder (about a second; share it between worlds).
  `default_folder()` is `$ROBOTS_OBJECTS`, or else a folder in the user's cache. `classes()` lists
  the kinds.
- `Object { spec, mesh }`, with `spec.id`, `class`, `mass_kg`, `place`, `source`, `credit`, `license`,
  and `size()`.
- `RoomLayout::generate(seed, &RoomConfig, &objects)`: a room with furniture along the walls, perhaps a
  dining table, things on the floor, light, and always a way from the robot's `start` to the `target`.
  `spawn` puts it in a world. `distance_to_target(point)` is the distance to the nearest one.
- `RoomConfig { size_m, things, target, robot_radius_m, reach_m, platform_m, lighting }`. `platform_m` is a range
  of step heights: four steps up to a platform against a wall, with a railing (`RoomLayout::platform`).
- `RoomLayout::is_free(point, radius_m)`: whether a robot can stand there, on the platform too.
- `Piece`: an object's place in a room.

## Usage

```toml
[dependencies]
objects = { git = "https://github.com/timroboticus/objects", tag = "v0.3.0" }
```

## Development

```sh
go-task check          # fmt, clippy, tests
go-task objects:get    # into artifacts/, needs uv
go-task objects:lock   # after adding to tools/objects.toml: pins the new downloads
```

## License

[MIT](LICENSE-MIT) or [Apache-2.0](LICENSE-APACHE), at your option.

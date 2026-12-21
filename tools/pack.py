# /// script
# requires-python = ">=3.12,<3.13"
# dependencies = [
#     "coacd==1.0.14",
#     "meshoptimizer==0.2.30a0",
#     "numpy==2.5.5",
#     "pillow==13.0.0",
#     "pygltflib==1.16.5",
#     "scipy==1.18.1",
#     "trimesh==5.2.5",
# ]
# ///
"""Downloads the originals in `objects.toml` and prepares them for `Objects::load`.

    uv run tools/pack.py build DOWNLOADS OUT   # checks every download against sources.json
    uv run tools/pack.py lock DOWNLOADS        # pins what objects.toml added to sources.json

Each object becomes one .glb of a few thousand triangles with 1024-pixel textures, and convex pieces
for the physics.
"""

import hashlib
import io
import json
import multiprocessing
import os
import shutil
import sys
import tomllib
import urllib.request
from concurrent.futures import ThreadPoolExecutor
from pathlib import Path

import coacd
import meshoptimizer
import numpy as np
import trimesh
from PIL import Image
from pygltflib import (
    GLTF2,
    Accessor,
    Attributes,
    Buffer,
    BufferView,
    Material,
    Mesh,
    Node,
    PbrMetallicRoughness,
    Primitive,
    Scene,
    Texture,
    TextureInfo,
)
from pygltflib import Image as GltfImage

HERE = Path(__file__).parent
CATALOG = tomllib.loads((HERE / "objects.toml").read_text())
SOURCES = HERE / "sources.json"
POLY_HAVEN = "https://api.polyhaven.com"
SCANNED = "kevinzakka/mujoco_scanned_objects"
SCANNED_COMMIT = "6ff8d275cebfd5b47e49685e3cfbe64b20e49a3c"

TEXTURE_SIDE = 1024
TRIANGLES = 5000
HULL_CORNERS = 32


# Downloads


def fetch(url: str) -> bytes:
    request = urllib.request.Request(url, headers={"User-Agent": "generic-client"})
    with urllib.request.urlopen(request, timeout=120) as answer:
        return answer.read()


def lock(downloads: Path) -> None:
    """Asks both collections for the files of every object, and pins new ones by SHA-256. Files that
    are pinned already keep their pin, so that objects prepared earlier stay valid."""
    origins = sorted({o["from"] for o in CATALOG["objects"].values()})
    assets = json.loads(fetch(f"{POLY_HAVEN}/assets"))
    tree = (
        f"https://api.github.com/repos/{SCANNED}/git/trees/{SCANNED_COMMIT}?recursive=1"
    )
    scanned = [f["path"] for f in json.loads(fetch(tree))["tree"]]
    files, credits = {}, {}
    for origin in origins:
        kind, name = origin.split("/")
        if kind == "ph":
            gltf = json.loads(fetch(f"{POLY_HAVEN}/files/{name}"))["gltf"]["1k"]["gltf"]
            files[f"{origin}/{name}.gltf"] = gltf["url"]
            files |= {
                f"{origin}/{path}": f["url"] for path, f in gltf["include"].items()
            }
            credits[origin] = {
                "source": f"https://polyhaven.com/a/{name}",
                "credit": ", ".join(assets[name]["authors"]),
                "license": "CC0-1.0",
            }
        else:
            raw = f"https://raw.githubusercontent.com/{SCANNED}/{SCANNED_COMMIT}"
            for path in scanned:
                wanted = path.endswith((".obj", ".mtl", "/texture.png"))
                if path.startswith(f"models/{name}/") and wanted:
                    files[f"gso/{path.removeprefix('models/')}"] = f"{raw}/{path}"
            credits[origin] = {
                "source": f"https://github.com/{SCANNED}/tree/{SCANNED_COMMIT}/models/{name}",
                "credit": "Google Research",
                "license": "CC-BY-4.0",
            }
    for name in CATALOG["floors"]:
        files[f"floors/{name}.jpg"] = json.loads(fetch(f"{POLY_HAVEN}/files/{name}"))[
            "Diffuse"
        ]["1k"]["jpg"]["url"]

    old = json.loads(SOURCES.read_text())["files"] if SOURCES.exists() else {}

    def pin(item: tuple[str, str]) -> tuple[str, dict]:
        path, url = item
        if path in old:
            return path, old[path]
        content = fetch(url)
        save(downloads / path, content)
        return path, {"url": url, "sha256": hashlib.sha256(content).hexdigest()}

    with ThreadPoolExecutor(12) as pool:
        pinned = dict(pool.map(pin, sorted(files.items())))
    SOURCES.write_text(
        json.dumps({"credits": credits, "files": pinned}, indent=1) + "\n"
    )


def save(path: Path, content: bytes) -> None:
    path.parent.mkdir(parents=True, exist_ok=True)
    part = path.with_name(path.name + ".part")
    part.write_bytes(content)
    part.replace(path)


def download(downloads: Path, files: dict[str, dict]) -> None:
    def get(item: tuple[str, dict]) -> None:
        path, source = item
        target = downloads / path
        if (
            target.exists()
            and hashlib.sha256(target.read_bytes()).hexdigest() == source["sha256"]
        ):
            return
        content = fetch(source["url"])
        if hashlib.sha256(content).hexdigest() != source["sha256"]:
            raise SystemExit(f"{source['url']} changed since sources.json was written")
        save(target, content)

    with ThreadPoolExecutor(12) as pool:
        list(pool.map(get, files.items()))


# Reading the originals: lists of parts with positions, normals, uvs, triangles and a look


def load_gltf(path: Path) -> list[dict]:
    gltf = GLTF2().load(path)
    buffers = [(path.parent / b.uri).read_bytes() for b in gltf.buffers]
    types = {5121: np.uint8, 5123: np.uint16, 5125: np.uint32, 5126: np.float32}
    widths = {"SCALAR": 1, "VEC2": 2, "VEC3": 3, "VEC4": 4}

    def numbers(index: int) -> np.ndarray:
        accessor = gltf.accessors[index]
        view = gltf.bufferViews[accessor.bufferView]
        kind, width = types[accessor.componentType], widths[accessor.type]
        size = np.dtype(kind).itemsize * width
        stride = view.byteStride or size
        start = (view.byteOffset or 0) + (accessor.byteOffset or 0)
        count = stride * (accessor.count - 1) + size
        raw = np.frombuffer(buffers[view.buffer], np.uint8, count=count, offset=start)
        rows = np.lib.stride_tricks.as_strided(
            raw, (accessor.count, size), (stride, 1)
        ).copy()
        return rows.view(kind).reshape(accessor.count, width)

    def picture(info: TextureInfo | None) -> Image.Image | None:
        if info is None:
            return None
        return Image.open(
            path.parent / gltf.images[gltf.textures[info.index].source].uri
        )

    def placed(node: Node) -> np.ndarray:
        if node.matrix:
            return np.array(node.matrix).reshape(4, 4).T
        x, y, z, w = node.rotation or [0, 0, 0, 1]
        move = trimesh.transformations.translation_matrix(node.translation or [0, 0, 0])
        turn = trimesh.transformations.quaternion_matrix([w, x, y, z])
        return move @ turn @ np.diag([*(node.scale or [1, 1, 1]), 1])

    parts = []

    def walk(index: int, parent: np.ndarray) -> None:
        node = gltf.nodes[index]
        world = parent @ placed(node)
        for part in gltf.meshes[node.mesh].primitives if node.mesh is not None else []:
            material = gltf.materials[part.material]
            transmits = "KHR_materials_transmission" in (material.extensions or {})
            if material.alphaMode == "BLEND" or transmits:
                continue  # The cameras can't simulate glass.
            normals = numbers(part.attributes.NORMAL) @ np.linalg.inv(world[:3, :3])
            triangles = numbers(part.indices).reshape(-1, 3).astype(np.uint32)
            if np.linalg.det(world[:3, :3]) < 0:
                triangles = triangles[:, ::-1]
            look = material.pbrMetallicRoughness
            rough = picture(look.metallicRoughnessTexture)
            if rough:
                roughness = float(np.asarray(rough.convert("RGB"))[..., 1].mean() / 255)
            else:
                roughness = look.roughnessFactor or 1.0
            parts.append(
                {
                    "pos": numbers(part.attributes.POSITION) @ world[:3, :3].T
                    + world[:3, 3],
                    "nor": normals
                    / (np.linalg.norm(normals, axis=1, keepdims=True) + 1e-12),
                    "uv": numbers(part.attributes.TEXCOORD_0),
                    "idx": triangles,
                    "picture": picture(look.baseColorTexture),
                    "holes": material.alphaMode == "MASK",
                    "roughness": roughness,
                    "material": part.material,
                }
            )
        for child in node.children or []:
            walk(child, world)

    for root in gltf.scenes[gltf.scene or 0].nodes:
        walk(root, np.eye(4))
    return parts


def load_scanned(folder: Path) -> tuple[list[dict], list[np.ndarray]]:
    def upright(v: np.ndarray) -> np.ndarray:
        return np.stack([v[:, 0], v[:, 2], -v[:, 1]], 1)

    mesh = trimesh.load(folder / "model.obj", process=False, maintain_order=True)
    part = {
        "pos": upright(np.asarray(mesh.vertices)),
        "nor": upright(np.asarray(mesh.vertex_normals)),
        "uv": np.asarray(mesh.visual.uv) * [1, -1] + [0, 1],
        "idx": np.asarray(mesh.faces).astype(np.uint32),
        "picture": Image.open(folder / "texture.png"),
        "holes": False,
        "roughness": 0.5,
        "material": 0,
    }
    pieces = sorted(folder.glob("model_collision_*.obj"))
    return [part], [
        upright(np.asarray(trimesh.load(p, process=False).vertices)) for p in pieces
    ]


# Simplifying


def weld(part: dict) -> None:
    corners = np.concatenate([part["pos"], part["nor"], part["uv"]], 1).astype(
        np.float32
    )
    keys = np.round(corners / 1e-5).astype(np.int64)
    _, first, inverse = np.unique(keys, axis=0, return_index=True, return_inverse=True)
    part["idx"] = inverse.reshape(-1)[part["idx"]].astype(np.uint32)
    for key in ("pos", "nor", "uv"):
        part[key] = np.ascontiguousarray(part[key][first], dtype=np.float32)


def smooth(part: dict) -> None:
    """One normal per place, so that edges between flat faces don't stop the simplifier."""
    places = np.round(part["pos"] / 1e-5).astype(np.int64)
    _, place = np.unique(places, axis=0, return_inverse=True)
    place = place.reshape(-1)
    corners = part["pos"][part["idx"]]
    faces = np.cross(corners[:, 1] - corners[:, 0], corners[:, 2] - corners[:, 0])
    normals = np.zeros((place.max() + 1, 3))
    for k in range(3):
        np.add.at(normals, place[part["idx"][:, k]], faces)
    normals /= np.linalg.norm(normals, axis=1, keepdims=True) + 1e-20
    part["nor"] = normals[place].astype(np.float32)
    weld(part)


def simplify(part: dict, target: int) -> None:
    if len(part["idx"]) <= target:
        return

    def attempt(error: float) -> bool:
        indices = np.ascontiguousarray(part["idx"].reshape(-1))
        out = np.zeros_like(indices)
        count = meshoptimizer.simplify(
            out, indices, part["pos"], target_index_count=target * 3, target_error=error
        )
        attempt.result = out[:count].reshape(-1, 3).copy()
        return count <= target * 3 * 1.3

    if not attempt(0.02) and not part["holes"]:
        smooth(part)
        any(attempt(error) for error in (0.02, 0.05, 0.1))
    part["idx"] = attempt.result


def drop_unused(part: dict) -> None:
    used, inverse = np.unique(part["idx"], return_inverse=True)
    part["idx"] = inverse.reshape(-1, 3).astype(np.uint32)
    for key in ("pos", "nor", "uv"):
        part[key] = part[key][used]


def convex(points: np.ndarray) -> np.ndarray:
    """Corners of the convex hull; of many, those farthest from each other."""
    corners = np.asarray(trimesh.PointCloud(points).convex_hull.vertices)
    if len(corners) <= HULL_CORNERS:
        return corners
    chosen = [int(np.argmax(np.linalg.norm(corners - corners.mean(0), axis=1)))]
    distance = np.linalg.norm(corners - corners[chosen[0]], axis=1)
    while len(chosen) < HULL_CORNERS:
        chosen.append(int(np.argmax(distance)))
        distance = np.minimum(
            distance, np.linalg.norm(corners - corners[chosen[-1]], axis=1)
        )
    return corners[chosen]


def convex_pieces(parts: list[dict]) -> list[np.ndarray]:
    solid = [p for p in parts if not p["holes"]]
    starts = np.cumsum([0] + [len(p["pos"]) for p in solid])
    triangles = [p["idx"] + start for p, start in zip(solid, starts, strict=False)]
    mesh = trimesh.Trimesh(
        np.concatenate([p["pos"] for p in solid]), np.concatenate(triangles)
    )
    mesh.merge_vertices()
    shape = coacd.Mesh(mesh.vertices, mesh.faces)
    options = {
        "threshold": 0.08,
        "max_convex_hull": 16,
        "preprocess_resolution": 40,
        "seed": 0,
    }
    return [piece[0] for piece in coacd.run_coacd(shape, **options)]


def prepare(origin: Path, out: Path, keep: list[int] | None, stand: bool) -> None:
    if origin.parent.name == "gso":
        parts, hulls = load_scanned(origin)
    else:
        parts, hulls = load_gltf(origin / f"{origin.name}.gltf"), None
    if keep:
        parts = [parts[i] for i in keep]
    if stand:  # From its back onto its feet.
        for part in parts:
            for key in ("pos", "nor"):
                v = part[key]
                part[key] = np.stack([v[:, 0], -v[:, 2], v[:, 1]], 1)
        hulls = hulls and [np.stack([h[:, 0], -h[:, 2], h[:, 1]], 1) for h in hulls]
    total = sum(len(p["idx"]) for p in parts)
    for part in parts:
        weld(part)
        simplify(part, max(60, int(TRIANGLES * len(part["idx"]) / total)))
        drop_unused(part)
    corners = np.concatenate([p["pos"] for p in parts])
    low, high = corners.min(0), corners.max(0)
    bottom = np.array([(low[0] + high[0]) / 2, low[1], (low[2] + high[2]) / 2])
    for part in parts:
        part["pos"] = (part["pos"] - bottom).astype(np.float32)
    hulls = convex_pieces(parts) if hulls is None else [h - bottom for h in hulls]
    write_glb(out, parts, [convex(h) for h in hulls])


def write_glb(out: Path, parts: list[dict], hulls: list[np.ndarray]) -> None:
    gltf, data = GLTF2(), bytearray()

    def view(content: bytes) -> int:
        data.extend(bytes(-len(data) % 4))
        gltf.bufferViews.append(
            BufferView(buffer=0, byteOffset=len(data), byteLength=len(content))
        )
        data.extend(content)
        return len(gltf.bufferViews) - 1

    def numbers(array: np.ndarray, kind: str) -> int:
        integers = kind == "SCALAR"
        array = array.astype(np.uint32 if integers else np.float32)
        limits = {"min": array.min(0).tolist(), "max": array.max(0).tolist()}
        gltf.accessors.append(
            Accessor(
                bufferView=view(array.tobytes()),
                componentType=5125 if integers else 5126,
                count=len(array),
                type=kind,
                **(limits if kind == "VEC3" else {}),
            )
        )
        return len(gltf.accessors) - 1

    def texture(part: dict) -> TextureInfo | None:
        if part["picture"] is None:
            return None
        content, size = io.BytesIO(), (TEXTURE_SIDE, TEXTURE_SIDE)
        mode, kind = ("RGBA", "png") if part["holes"] else ("RGB", "jpeg")
        picture = part["picture"].convert(mode).resize(size, Image.Resampling.LANCZOS)
        picture.save(content, kind, **({} if part["holes"] else {"quality": 88}))
        image = GltfImage(bufferView=view(content.getvalue()), mimeType=f"image/{kind}")
        gltf.images.append(image)
        gltf.textures.append(Texture(source=len(gltf.images) - 1))
        return TextureInfo(index=len(gltf.textures) - 1)

    materials, looks = {}, []
    for part in parts:
        if part["material"] not in materials:
            look = PbrMetallicRoughness(
                baseColorTexture=texture(part),
                metallicFactor=0,
                roughnessFactor=part["roughness"],
            )
            alpha = "MASK" if part["holes"] else "OPAQUE"
            gltf.materials.append(Material(pbrMetallicRoughness=look, alphaMode=alpha))
            materials[part["material"]] = len(gltf.materials) - 1
        corners = Attributes(
            POSITION=numbers(part["pos"], "VEC3"),
            NORMAL=numbers(part["nor"], "VEC3"),
            TEXCOORD_0=numbers(part["uv"], "VEC2"),
        )
        indices = numbers(part["idx"].reshape(-1), "SCALAR")
        material = materials[part["material"]]
        looks.append(Primitive(attributes=corners, indices=indices, material=material))
    pieces = [
        Primitive(attributes=Attributes(POSITION=numbers(h, "VEC3")), mode=0)
        for h in hulls
    ]
    gltf.meshes = [
        Mesh(name="looks", primitives=looks),
        Mesh(name="pieces", primitives=pieces),
    ]
    gltf.nodes = [Node(mesh=0)]
    gltf.scenes, gltf.scene = [Scene(nodes=[0])], 0
    gltf.buffers = [Buffer(byteLength=len(data))]
    gltf.set_binary_blob(bytes(data))
    gltf.save_binary(out)


def job(work: tuple[str, Path, Path]) -> str:
    name, downloads, out = work
    coacd.set_log_level("error")
    item = CATALOG["objects"][name]
    prepare(
        downloads / item["from"],
        out / f"{name}.glb",
        item.get("keep"),
        item.get("stand", False),
    )
    return name


def build(downloads: Path, out: Path) -> None:
    sources = json.loads(SOURCES.read_text())
    print(
        f"Downloading {len(sources['files'])} files (those already there are only checked)"
    )
    download(downloads, sources["files"])
    # The folder only gets its name once everything in it is ready.
    part = out.with_name(out.name + ".part")
    shutil.rmtree(part, ignore_errors=True)
    part.mkdir(parents=True)
    names = list(CATALOG["objects"])
    with multiprocessing.Pool(max(1, (os.cpu_count() or 2) // 2)) as pool:
        jobs = pool.imap_unordered(job, [(n, downloads, part) for n in names])
        for count, name in enumerate(jobs, 1):
            print(f"[{count}/{len(names)}] {name}", flush=True)

    rows, credits = {"index": [], "rooms": []}, []
    for name, item in CATALOG["objects"].items():
        credit = sources["credits"][item["from"]]
        fields = {"id": name, "class": item["class"], "mass_kg": item["mass_kg"]}
        texts = ", ".join(
            f"{k}: {json.dumps(v, ensure_ascii=False)}" for k, v in fields.items()
        )
        origin = ", ".join(
            f"{k}: {json.dumps(v, ensure_ascii=False)}" for k, v in credit.items()
        )
        rows[item.get("index", "index")].append(
            f"        ({texts}, place: {item['place']}, {origin}),\n"
        )
        credits.append(
            f"{name}: {credit['credit']}, {credit['license']}, {credit['source']}\n"
        )
    floors = []
    for name, side in CATALOG["floors"].items():
        picture = Image.open(downloads / "floors" / f"{name}.jpg").convert("RGB")
        picture.resize((TEXTURE_SIDE, TEXTURE_SIDE)).save(
            part / f"{name}.jpg", quality=88
        )
        floors.append(f'("{name}.jpg", {side})')
        credits.append(f"{name}: Poly Haven, CC0-1.0, https://polyhaven.com/a/{name}\n")
    index = f"(\n    objects: [\n{''.join(rows['index'])}    ],\n    floors: [{', '.join(floors)}],\n)\n"
    (part / "index.ron").write_text(index)
    (part / "rooms.ron").write_text(
        f"(\n    objects: [\n{''.join(rows['rooms'])}    ],\n)\n"
    )
    note = "The originals were simplified and their textures resized.\n\n"
    (part / "CREDITS.txt").write_text(note + "".join(credits))
    shutil.rmtree(out, ignore_errors=True)
    part.rename(out)
    print(f"{len(CATALOG['objects'])} objects in {out}")


if __name__ == "__main__":
    os.environ.setdefault("OMP_NUM_THREADS", "2")
    match sys.argv[1:]:
        case ["lock", downloads]:
            lock(Path(downloads))
        case ["build", downloads, out]:
            build(Path(downloads), Path(out).absolute())
        case _:
            raise SystemExit(__doc__)

"""Renders the 16 built-in avatars (docs/design/m3-interface-projetos-e-bots.md 4.3).

    blender --background --factory-startup --python scripts/avatars/render.py -- OUT [id ...]

Matte solids with soft edges, white on a transparent background: the interface multiplies them by
the bot's colour, so the lit side must stay near white and the shadow side never go black.
Writes OUT/<id>.png (512 px); scripts/avatars/build.sh turns them into web/public/avatars/*.webp.
"""

import math
import sys

import bmesh
import bpy
from mathutils import Matrix, Vector

SIZE = 512
# Where the camera looks from: three-quarter view, a little above.
VIEW = Vector((0.75, -1.6, 0.95)).normalized()
FILL = 0.88  # share of the square the solid takes


def obj(name, bm):
    mesh = bpy.data.meshes.new(name)
    bm.to_mesh(mesh)
    bm.free()
    o = bpy.data.objects.new(name, mesh)
    bpy.context.collection.objects.link(o)
    return o


def soft(o, width, segments=8, angle=30):
    """Rounds the hard edges and shades the rest smooth."""
    m = o.modifiers.new("bevel", "BEVEL")
    m.width, m.segments, m.limit_method, m.angle_limit = width, segments, "ANGLE", math.radians(angle)
    m.use_clamp_overlap = True
    for p in o.data.polygons:
        p.use_smooth = True
    o.modifiers.new("normals", "WEIGHTED_NORMAL").keep_sharp = False
    return o


def turned(o, x=0, y=0, z=0):
    o.rotation_euler = [math.radians(a) for a in (x, y, z)]
    return o


def sphere(radius=1.0, at=(0, 0, 0)):
    bm = bmesh.new()
    bmesh.ops.create_uvsphere(bm, u_segments=96, v_segments=48, radius=radius, matrix=Matrix.Translation(at))
    o = obj("sphere", bm)
    for p in o.data.polygons:
        p.use_smooth = True
    return o


def prism(sides, radius=1.0, depth=1.6, at=(0, 0, 0)):
    bm = bmesh.new()
    bmesh.ops.create_cone(
        bm, cap_ends=True, segments=sides, radius1=radius, radius2=radius, depth=depth, matrix=Matrix.Translation(at)
    )
    return obj("prism", bm)


def torus(big=0.72, small=0.34, start=0.0, end=math.tau, rings=128, sides=48):
    """A ring, or an arc of it with round ends, standing up (axis along Y)."""
    bm = bmesh.new()
    closed = end - start >= math.tau
    loops = []
    for i in range(rings if closed else rings + 1):
        a = start + (end - start) * i / rings
        out = Vector((math.cos(a), 0, math.sin(a)))
        loops.append(
            [
                bm.verts.new(out * (big + small * math.cos(b)) + Vector((0, small * math.sin(b), 0)))
                for b in (math.tau * k / sides for k in range(sides))
            ]
        )
    for i in range(len(loops) if closed else len(loops) - 1):
        a, b = loops[i], loops[(i + 1) % len(loops)]
        for k in range(sides):
            bm.faces.new((a[k], a[(k + 1) % sides], b[(k + 1) % sides], b[k]))
    if not closed:
        for angle in (start, end):
            at = Vector((math.cos(angle) * big, 0, math.sin(angle) * big))
            bmesh.ops.create_uvsphere(bm, u_segments=48, v_segments=24, radius=small, matrix=Matrix.Translation(at))
    bmesh.ops.recalc_face_normals(bm, faces=bm.faces)
    o = obj("torus", bm)
    for p in o.data.polygons:
        p.use_smooth = True
    return o


def octahedron():
    bm = bmesh.new()
    v = [bm.verts.new(c) for c in ((1, 0, 0), (0, 1, 0), (-1, 0, 0), (0, -1, 0), (0, 0, 1.2), (0, 0, -1.2))]
    for i in range(4):
        bm.faces.new((v[i], v[(i + 1) % 4], v[4]))
        bm.faces.new((v[(i + 1) % 4], v[i], v[5]))
    return turned(soft(obj("octahedron", bm), 0.16), z=18)


def cube():
    bm = bmesh.new()
    bmesh.ops.create_cube(bm, size=1.6)
    return turned(soft(obj("cube", bm), 0.3), z=8)


def capsule():
    parts = [prism(96, 0.62, 1.3), sphere(0.62, (0, 0, 0.65)), sphere(0.62, (0, 0, -0.65))]
    for p in parts[0].data.polygons:
        p.use_smooth = len(p.vertices) == 4
    return [turned(p, y=24) for p in parts]


def icosahedron():
    bm = bmesh.new()
    bmesh.ops.create_icosphere(bm, subdivisions=1, radius=1.0)
    return turned(soft(obj("icosahedron", bm), 0.1, 6, 20), x=8, z=12)


def drop():
    """A leaning drop: a teardrop of revolution, bent to one side, with a round tip."""
    bm = bmesh.new()
    sides, rings, first = 96, 96, 0.72

    def ring(a):
        z = 1.2 * math.cos(a)
        lean = 0.5 * max(0.0, (z + 0.3) / 1.2) ** 1.8
        return Vector((lean, 0, z)), 0.95 * math.sin(a) * math.sin(a / 2) ** 1.4

    loops = []
    for i in range(rings):
        at, r = ring(first + (math.pi - 0.02 - first) * i / (rings - 1))
        loops.append([bm.verts.new(at + Vector((r * math.cos(b), r * math.sin(b), 0))) for b in (math.tau * k / sides for k in range(sides))])
    for a, b in zip(loops, loops[1:]):
        for k in range(sides):
            bm.faces.new((a[k], a[(k + 1) % sides], b[(k + 1) % sides], b[k]))
    bm.faces.new(loops[-1])
    bmesh.ops.recalc_face_normals(bm, faces=bm.faces)
    at, r = ring(first)
    bmesh.ops.create_uvsphere(bm, u_segments=48, v_segments=24, radius=r * 1.04, matrix=Matrix.Translation(at))
    o = obj("drop", bm)
    # One skin for the body and its tip.
    m = o.modifiers.new("skin", "REMESH")
    m.mode, m.voxel_size, m.use_smooth_shade = "VOXEL", 0.025, True
    o.modifiers.new("smooth", "SMOOTH").iterations = 20
    return o


def rounded(corners, radius, steps=10):
    """A polygon (counter-clockwise) with round corners, as 2D points."""
    out = []
    n = len(corners)
    for i, c in enumerate(corners):
        c = Vector(c)
        a, b = (Vector(corners[i - 1]) - c).normalized(), (Vector(corners[(i + 1) % n]) - c).normalized()
        half = a.angle(b) / 2
        centre = c + (a + b).normalized() * radius / math.sin(half)
        start = c + a * radius / math.tan(half) - centre
        first, turn = math.atan2(start.y, start.x), math.pi - 2 * half
        for k in range(steps + 1):
            at = first + turn * k / steps
            out.append(centre + Vector((math.cos(at), math.sin(at))) * radius)
    return out


def sweep(place, edge, steps=96, cap=10):
    """Skins the sections `place(t, inset)` for t in 0..1; `edge` rounds both ends."""
    bm = bmesh.new()
    turn = [(edge * (1 - math.cos(a)), edge * (1 - math.sin(a))) for a in (math.pi / 2 * k / cap for k in range(cap))]
    rows = [(t, inset) for t, inset in turn]
    rows += [(edge + (1 - 2 * edge) * i / steps, 0.0) for i in range(steps + 1)]
    rows += [(1 - t, inset) for t, inset in reversed(turn)]
    loops = [[bm.verts.new(v) for v in place(t, inset)] for t, inset in rows]
    n = len(loops[0])
    for a, b in zip(loops, loops[1:]):
        for k in range(n):
            bm.faces.new((a[k], a[(k + 1) % n], b[(k + 1) % n], b[k]))
    bm.faces.new(loops[0])
    bm.faces.new(loops[-1])
    bmesh.ops.recalc_face_normals(bm, faces=bm.faces)
    o = obj("sweep", bm)
    for p in o.data.polygons:
        p.use_smooth = len(p.vertices) == 4
    return o


def wave():
    """A thick ribbon that rises, falls and grows to one side."""

    def place(t, inset):
        half, deep = 0.25 + 0.15 * t - inset, 0.62 - inset
        z = 0.42 * math.sin(math.tau * (t * 1.08 + 0.02))
        box = rounded([(-deep, -half), (deep, -half), (deep, half), (-deep, half)], max(0.03, 0.16 - inset))
        return [(-1.25 + 2.5 * t, y, z + h) for y, h in box]

    return turned(sweep(place, 0.055), z=10)


def sliced():
    """A sphere cut on a slant, its two halves slid apart."""
    out = []
    normal = Vector((-0.35, 0, 1)).normalized()
    along = Vector((1, 0, 0.35)).normalized()
    for side in (1, -1):
        bm = bmesh.new()
        bmesh.ops.create_uvsphere(bm, u_segments=128, v_segments=64, radius=1.0)
        geom = bm.verts[:] + bm.edges[:] + bm.faces[:]
        cut = bmesh.ops.bisect_plane(bm, geom=geom, plane_co=(0, 0, 0), plane_no=normal * side, clear_inner=True)
        bmesh.ops.contextual_create(bm, geom=[e for e in cut["geom_cut"] if isinstance(e, bmesh.types.BMEdge)])
        bmesh.ops.recalc_face_normals(bm, faces=bm.faces)
        o = soft(obj("half", bm), 0.07, 6, 40)
        o.location = along * 0.26 * side + normal * 0.045 * side
        out.append(o)
    return out


def blend(balls, name="blend"):
    """Balls melted into one body."""
    data = bpy.data.metaballs.new(name)
    data.resolution = data.render_resolution = 0.05
    data.threshold = 0.6
    for (x, y, z), r in balls:
        e = data.elements.new()
        e.co, e.radius = (x, y, z), r
    o = bpy.data.objects.new(name, data)
    bpy.context.collection.objects.link(o)
    return o


def pebble():
    o = sphere(1.0)
    for v in o.data.vertices:
        d = v.co.normalized()
        k = 1 + 0.16 * math.sin(2.1 * d.x + 0.6) + 0.12 * math.cos(2.6 * d.z - d.x * 1.7) + 0.1 * d.x * d.y
        v.co = Vector((d.x * 1.18 * k, d.y * 0.92 * k, d.z * 0.74 * k))
    return turned(o, y=-14)


def twisted():
    """A triangular column that turns and narrows as it rises."""

    def place(t, inset):
        r = 1.12 - 0.3 * t - inset * 2
        turn = Matrix.Rotation(math.radians(75) * t, 2)
        base = [(r * math.cos(math.tau * k / 3), r * math.sin(math.tau * k / 3)) for k in range(3)]
        return [(*(turn @ p), -1.15 + 2.3 * t) for p in rounded(base, max(0.05, 0.2 - inset))]

    return turned(sweep(place, 0.07), z=-20)


def discs():
    """Three discs of different sizes, out of line."""
    stack = [((-0.12, 0, -0.62), 1.0), ((0.3, -0.05, 0.0), 0.8), ((-0.16, 0.05, 0.6), 0.6)]
    return [soft(prism(128, r, 0.54, at), 0.2) for at, r in stack]


def arch():
    return [torus(0.78, 0.3, 0.0, math.pi), sphere(0.36, (0.02, -0.1, -0.02))]


SHAPES = {
    # Symmetric
    "generalist": sphere,
    "architect": octahedron,
    "developer": cube,
    "reviewer": lambda: soft(prism(128, 0.86, 1.6), 0.24),
    "analyst": lambda: turned(soft(prism(6, 1.0, 1.15), 0.16), z=12),
    "tester": capsule,
    "coordinator": lambda: turned(torus(), z=14),
    "security": icosahedron,
    # Asymmetric
    "writer": drop,
    "designer": wave,
    "researcher": sliced,
    "translator": lambda: blend([((-0.42, 0, -0.18), 1.35), ((0.72, -0.1, 0.52), 0.85)]),
    "support": pebble,
    "ops": twisted,
    "teacher": discs,
    "assistant": arch,
}


def setup():
    s = bpy.context.scene
    s.render.engine = "CYCLES"
    s.cycles.device = "CPU"
    s.cycles.samples = 32
    s.cycles.use_denoising = True
    s.cycles.max_bounces = 4
    s.render.threads_mode, s.render.threads = "FIXED", 8
    s.render.film_transparent = True
    s.render.resolution_x = s.render.resolution_y = SIZE
    s.render.image_settings.file_format = "PNG"
    s.render.image_settings.color_mode = "RGBA"
    s.view_settings.view_transform = "Standard"

    world = bpy.data.worlds.new("world")
    s.world = world
    world.use_nodes = True
    world.node_tree.nodes["Background"].inputs["Strength"].default_value = 0.68

    clay = bpy.data.materials.new("clay")
    clay.use_nodes = True
    p = clay.node_tree.nodes["Principled BSDF"].inputs
    p["Base Color"].default_value = (0.9, 0.9, 0.9, 1)
    p["Roughness"].default_value = 0.7
    p["Specular IOR Level"].default_value = 0.25

    # One soft light, high on the left; a faint one keeps the shadow side readable.
    for at, power, size in (((-3.2, -3.4, 4.6), 400, 3.2), ((3.6, -2.6, 0.4), 90, 4)):
        data = bpy.data.lights.new("light", "AREA")
        data.energy, data.size = power, size
        o = bpy.data.objects.new("light", data)
        o.location = at
        o.rotation_euler = (-Vector(at)).to_track_quat("-Z", "Y").to_euler()
        s.collection.objects.link(o)

    cam = bpy.data.objects.new("camera", bpy.data.cameras.new("camera"))
    cam.data.type = "ORTHO"
    cam.rotation_euler = (-VIEW).to_track_quat("-Z", "Y").to_euler()
    s.collection.objects.link(cam)
    s.camera = cam
    return s, clay, cam


def frame(cam, objects):
    """Centres the solid and fits it in the square, measured on its evaluated mesh."""
    bpy.context.view_layer.update()
    deps = bpy.context.evaluated_depsgraph_get()
    turn = cam.rotation_euler.to_matrix()
    right, up = turn.col[0], turn.col[1]
    xs, ys = [], []
    for o in objects:
        e = o.evaluated_get(deps)
        for v in e.to_mesh().vertices:
            w = e.matrix_world @ v.co
            xs.append(w.dot(right))
            ys.append(w.dot(up))
        e.to_mesh_clear()
    cx, cy = (min(xs) + max(xs)) / 2, (min(ys) + max(ys)) / 2
    cam.data.ortho_scale = max(max(xs) - min(xs), max(ys) - min(ys)) / FILL
    cam.location = right * cx + up * cy + VIEW * 10


def main():
    args = sys.argv[sys.argv.index("--") + 1 :]
    out, only = args[0], args[1:]
    bpy.ops.wm.read_factory_settings(use_empty=True)
    scene, clay, cam = setup()
    for name in only or SHAPES:
        made = SHAPES[name]()
        made = made if isinstance(made, list) else [made]
        for o in made:
            o.data.materials.append(clay)
        frame(cam, made)
        scene.render.filepath = f"{out}/{name}.png"
        bpy.ops.render.render(write_still=True)
        for o in made:
            bpy.data.objects.remove(o)


main()

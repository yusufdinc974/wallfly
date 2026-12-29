struct Globals {
    center: vec2f,
    window: vec2f,      // pixels
    scale: f32,         // pixels per cell
    now: f32,
    anim: f32,          // seconds since photos last set off
    uncrop: f32,        // 0: square tiles, 1: whole photos
    focus: f32,         // how far the other photos step back
    focus_id: f32,
    hover_id: f32,
    encode: f32,        // 1 when the screen wants gamma-encoded colour
    per_tiny: f32,      // tiles along one side of each atlas page
    per_small: f32,
    per_large: f32,
    pad: f32,
};
@group(0) @binding(0) var<uniform> g: Globals;
@group(0) @binding(1) var samp: sampler;
@group(0) @binding(2) var tiny: texture_2d_array<f32>;
@group(0) @binding(3) var small: texture_2d_array<f32>;
@group(0) @binding(4) var large: texture_2d_array<f32>;
@group(1) @binding(0) var photo: texture_2d<f32>;

struct In {
    @location(0) path: vec4f,    // from xy, to xy
    @location(1) shape: vec4f,   // size from, size to, delay, width over height
    @location(2) slots: vec3u,   // small, large, photo number
    @location(3) since: vec3f,   // when small, large and full photo arrived (<0: not here)
    @builtin(vertex_index) v: u32,
};

struct Out {
    @builtin(position) at: vec4f,
    @location(0) uv: vec2f,
    @location(1) local: vec2f,                      // pixels from the photo's middle
    @location(2) @interpolate(flat) half: vec2f,    // half size in pixels
    @location(3) @interpolate(flat) id: u32,
    @location(4) @interpolate(flat) slots: vec2u,
    @location(5) @interpolate(flat) fade: vec3f,
    @location(6) @interpolate(flat) px: f32,        // the whole picture's side on screen
    @location(7) @interpolate(flat) light: f32,
};

const SECONDS: f32 = 0.95;

@vertex
fn vs(i: In) -> Out {
    let id = i.slots.z;
    // Keep in step with `Flock::at` in wall.rs.
    let t0 = clamp((g.anim - i.shape.z) / SECONDS, 0.0, 1.0);
    let t = t0 * t0 * t0 * (t0 * (t0 * 6.0 - 15.0) + 10.0);
    let d = i.path.zw - i.path.xy;
    let bend = vec2f(-d.y, d.x) * 0.12 * sin(t * 3.14159265);
    let cell = mix(i.path.xy, i.path.zw, t) + bend;
    var size = mix(i.shape.x, i.shape.y, t);
    let hover = f32(f32(id) == g.hover_id) * (1.0 - g.uncrop);
    size *= 1.0 + 0.10 * hover;

    let a = i.shape.w;
    let whole = select(vec2f(a, 1.0), vec2f(1.0, 1.0 / a), a > 1.0);
    let box = mix(vec2f(1.0), whole, g.uncrop);
    let side = size * g.scale;
    let gap = 0.045 * smoothstep(9.0, 28.0, side);
    let half = box * side * (1.0 - gap) * 0.5;

    // Which part of the picture shows through the box.
    let r = box.x / box.y;
    let part = select(vec2f(1.0, a / r), vec2f(r / a, 1.0), r < a);

    var corner = vec2f(f32(i.v & 1u), f32(i.v >> 1u)) * 2.0 - 1.0;
    // One pixel of margin for soft edges, once there are gaps to show them.
    let soft = select(0.0, 1.0, gap > 0.0);
    let local = corner * (half + soft);
    let mid = (cell + 0.5 - g.center) * g.scale;
    var p = (mid + local) / (g.window * 0.5);
    if (side < 0.05) { p = vec2f(9.0); }

    var o: Out;
    o.at = vec4f(p.x, -p.y, 0.0, 1.0);
    o.local = local;
    o.half = half;
    o.uv = 0.5 + (local / max(half, vec2f(0.001))) * 0.5 * part;
    o.id = id;
    o.slots = i.slots.xy;
    o.px = side / min(part.x, part.y);
    let age = clamp((vec3f(g.now) - i.since) / 0.22, vec3f(0.0), vec3f(1.0));
    o.fade = select(vec3f(0.0), age, i.since >= vec3f(0.0));
    o.light = select(1.0 - 0.86 * g.focus, 1.0, f32(id) == g.focus_id) * (1.0 + 0.12 * hover);
    return o;
}

fn tile(t: texture_2d_array<f32>, slot: u32, per_side: f32, size: f32, top_mip: f32, uv: vec2f, px: f32) -> vec3f {
    let lod = clamp(log2(size / max(px, 0.5)) - 0.25, 0.0, top_mip);
    let n = u32(per_side);
    let page = slot / (n * n);
    let rest = slot % (n * n);
    let cell = vec2f(f32(rest % n), f32(rest / n));
    // Stay half a texel inside, so neighbours never bleed in.
    let edge = 0.5 * exp2(ceil(lod)) / size;
    let at = (cell + clamp(uv, vec2f(edge), vec2f(1.0 - edge))) / per_side;
    return textureSampleLevel(t, samp, at, page, lod).rgb;
}

fn finish(c: vec3f, i: Out, alpha: f32) -> vec4f {
    var a = alpha;
    let side = min(i.half.x, i.half.y);
    if (i.half.x > 0.0 && side > 4.0) {
        let round = min(side * 0.07, 10.0) * (1.0 - g.uncrop * 0.6);
        let q = abs(i.local) - i.half + round;
        let d = length(max(q, vec2f(0.0))) + min(max(q.x, q.y), 0.0) - round;
        a *= clamp(0.5 - d, 0.0, 1.0);
    }
    let lit = c * i.light;
    let lo = lit * 12.92;
    let hi = 1.055 * pow(max(lit, vec3f(0.0)), vec3f(1.0 / 2.4)) - 0.055;
    let enc = select(hi, lo, lit <= vec3f(0.0031308));
    return vec4f(mix(lit, enc, g.encode) * a, a);
}

@fragment
fn fs(i: Out) -> @location(0) vec4f {
    var c = tile(tiny, i.id, g.per_tiny, 16.0, 4.0, i.uv, i.px);
    if (i.fade.x > 0.0 && i.px > 20.0) {
        c = mix(c, tile(small, i.slots.x, g.per_small, 64.0, 2.0, i.uv, i.px), i.fade.x * smoothstep(20.0, 27.0, i.px));
    }
    if (i.fade.y > 0.0) {
        c = mix(c, tile(large, i.slots.y, g.per_large, 256.0, 2.0, i.uv, i.px), i.fade.y);
    }
    return finish(c, i, 1.0);
}

@fragment
fn fs_photo(i: Out) -> @location(0) vec4f {
    let c = textureSample(photo, samp, clamp(i.uv, vec2f(0.0), vec2f(1.0))).rgb;
    return finish(c, i, i.fade.z);
}

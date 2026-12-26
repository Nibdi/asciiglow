// Bloom: bright parts, separable blur at four sizes, composite.

struct P {
    // texel_w, texel_h, dir_x, dir_y
    a: vec4<f32>,
    // threshold, strength, gamma_out (1 = encode for non-sRGB target), unused
    b: vec4<f32>,
};

@group(0) @binding(0) var src: texture_2d<f32>;
@group(0) @binding(1) var samp: sampler;
@group(0) @binding(2) var<uniform> p: P;

struct VOut {
    @builtin(position) pos: vec4<f32>,
    @location(0) uv: vec2<f32>,
};

@vertex
fn vs_full(@builtin(vertex_index) vi: u32) -> VOut {
    let x = f32((vi << 1u) & 2u);
    let y = f32(vi & 2u);
    var o: VOut;
    o.pos = vec4(x * 2.0 - 1.0, 1.0 - y * 2.0, 0.0, 1.0);
    o.uv = vec2(x, y);
    return o;
}

fn lum(c: vec3<f32>) -> f32 {
    return dot(c, vec3(0.2126, 0.7152, 0.0722));
}

// The source at a pixel centre of the target, held inside the target's edge
// pixels: the source may be twice the size.
fn at(uv: vec2<f32>) -> vec3<f32> {
    return textureSampleLevel(src, samp, clamp(uv, p.a.xy * 0.5, 1.0 - p.a.xy * 0.5), 0.0).rgb;
}

// Only the bright parts of it.
fn bright_at(uv: vec2<f32>) -> vec3<f32> {
    let c = at(uv);
    return c * smoothstep(p.b.x, p.b.x + 0.3, lum(c));
}

const W = array<f32, 5>(0.2270270, 0.1945946, 0.1216216, 0.0540541, 0.0162162);

@fragment
fn fs_bright(in: VOut) -> @location(0) vec4<f32> {
    let step = p.a.xy * p.a.zw;
    var w = W;
    var c = bright_at(in.uv) * w[0];
    for (var i = 1; i < 5; i++) {
        let o = step * f32(i);
        c += (bright_at(in.uv + o) + bright_at(in.uv - o)) * w[i];
    }
    return vec4(c, 1.0);
}

@fragment
fn fs_blur(in: VOut) -> @location(0) vec4<f32> {
    let step = p.a.xy * p.a.zw;
    var w = W;
    var c = at(in.uv) * w[0];
    for (var i = 1; i < 5; i++) {
        let o = step * f32(i);
        c += (at(in.uv + o) + at(in.uv - o)) * w[i];
    }
    return vec4(c, 1.0);
}

@group(1) @binding(0) var b0: texture_2d<f32>;
@group(1) @binding(1) var b1: texture_2d<f32>;
@group(1) @binding(2) var b2: texture_2d<f32>;
@group(1) @binding(3) var b3: texture_2d<f32>;

@fragment
fn fs_composite(in: VOut) -> @location(0) vec4<f32> {
    let scene = textureSample(src, samp, in.uv).rgb;
    let bloom = textureSample(b0, samp, in.uv).rgb
        + textureSample(b1, samp, in.uv).rgb
        + textureSample(b2, samp, in.uv).rgb
        + textureSample(b3, samp, in.uv).rgb;
    var c = scene + bloom * p.b.y * 0.5;
    c = clamp(c, vec3(0.0), vec3(1.0));
    if (p.b.z > 0.5) {
        c = pow(c, vec3(1.0 / 2.2));
    }
    return vec4(c, 1.0);
}

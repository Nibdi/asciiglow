// Instanced glyph quads, additive into a linear HDR scene texture.

struct Globals {
    // screen_w, screen_h, cell_w, cell_h
    a: vec4<f32>,
    // offset_x, offset_y, uv_cell_w, uv_cell_h
    b: vec4<f32>,
    // atlas_cols, grid_cols, unused
    c: vec4<f32>,
};

@group(0) @binding(0) var<uniform> g: Globals;
@group(0) @binding(1) var atlas: texture_2d<f32>;
@group(0) @binding(2) var samp: sampler;

struct VOut {
    @builtin(position) pos: vec4<f32>,
    @location(0) uv: vec2<f32>,
    @location(1) color: vec4<f32>,
};

// Corner `vi` of the letter at `ipos`. `ipacked`: glyph, alpha (0 to 65535).
fn quad(vi: u32, ipos: vec2<f32>, icolor: vec4<f32>, ipacked: vec2<u32>) -> VOut {
    var corners = array<vec2<f32>, 6>(
        vec2(0.0, 0.0), vec2(1.0, 0.0), vec2(0.0, 1.0),
        vec2(0.0, 1.0), vec2(1.0, 0.0), vec2(1.0, 1.0),
    );
    let corner = corners[vi];
    let iglyph = ipacked.x;
    let px = ipos + g.b.xy + corner * g.a.zw;
    var ndc = vec2(px.x / g.a.x * 2.0 - 1.0, 1.0 - px.y / g.a.y * 2.0);
    if (ipacked.y == 0u) {
        // Dark: all corners in one spot outside the screen.
        ndc = vec2(-2.0, -2.0);
    }

    // Atlas slots as Atlas::slot: ASCII 32..=126 at 0..95, braille
    // U+2800..=U+28FF at 95..351, anything else at '?'.
    var i = 63u - 32u;
    if (iglyph >= 32u && iglyph <= 126u) {
        i = iglyph - 32u;
    } else if (iglyph >= 0x2800u && iglyph <= 0x28FFu) {
        i = 95u + iglyph - 0x2800u;
    }
    let cols = u32(g.c.x);
    let cell = vec2(f32(i % cols), f32(i / cols));

    var o: VOut;
    o.pos = vec4(ndc, 0.0, 1.0);
    o.uv = (cell + corner) * g.b.zw;
    // Source colours are sRGB; the scene is linear.
    o.color = vec4(pow(icolor.rgb, vec3(2.2)), f32(ipacked.y) / 65535.0);
    return o;
}

// A letter anywhere.
@vertex
fn vs_loose(
    @builtin(vertex_index) vi: u32,
    @location(0) ipos: vec2<f32>,
    @location(1) icolor: vec4<f32>,
    @location(2) ipacked: vec2<u32>,
) -> VOut {
    return quad(vi, ipos, icolor, ipacked);
}

// The letter of grid cell `ii`.
@vertex
fn vs_cells(
    @builtin(vertex_index) vi: u32,
    @builtin(instance_index) ii: u32,
    @location(1) icolor: vec4<f32>,
    @location(2) ipacked: vec2<u32>,
) -> VOut {
    let cols = u32(g.c.y);
    return quad(vi, vec2(f32(ii % cols), f32(ii / cols)) * g.a.zw, icolor, ipacked);
}

@fragment
fn fs_main(in: VOut) -> @location(0) vec4<f32> {
    let cov = textureSample(atlas, samp, in.uv).r * in.color.a;
    return vec4(in.color.rgb * cov, cov);
}

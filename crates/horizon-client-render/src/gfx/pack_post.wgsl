// Helpers of a shader pack's post-processing (pack_post.rs): the world into colortex0 and
// depthtex0 (a depth attachment, for terrain's depth test), and colortex0 onto the screen for
// packs without `final`.

@vertex
fn vs_full(@builtin(vertex_index) i: u32) -> @builtin(position) vec4<f32> {
    let uv = vec2<f32>(f32((i << 1u) & 2u), f32(i & 2u));
    return vec4<f32>(uv * 2.0 - 1.0, 0.0, 1.0);
}

@group(0) @binding(0) var source: texture_2d<f32>;
// A depth view read as an unfilterable float: naga's GLSL backend cannot
// `textureLoad` a depth texture, and the texel is the same either way.
@group(0) @binding(1) var world_depth: texture_2d<f32>;

struct World {
    @location(0) color: vec4<f32>,
    @builtin(frag_depth) depth: f32,
}

// Pack buffers keep GL's rows (row 0 at the bottom), and GL's window depth: Horizon's
// reverse-Z depth is 1 - d for the same near and far planes.
@fragment
fn fs_blit(@builtin(position) p: vec4<f32>) -> World {
    let size = vec2<i32>(textureDimensions(source));
    let at = vec2<i32>(i32(p.x), size.y - 1 - i32(p.y));
    var out: World;
    out.color = textureLoad(source, at, 0);
    out.depth = 1.0 - textureLoad(world_depth, at, 0).r;
    return out;
}

// The same without depthtex0, for packs that never read it.
@fragment
fn fs_blit_color(@builtin(position) p: vec4<f32>) -> @location(0) vec4<f32> {
    let size = vec2<i32>(textureDimensions(source));
    return textureLoad(source, vec2<i32>(i32(p.x), size.y - 1 - i32(p.y)), 0);
}

@group(0) @binding(2) var linear: sampler;

struct Full {
    @builtin(position) position: vec4<f32>,
    @location(0) uv: vec2<f32>,
}

@vertex
fn vs_uv(@builtin(vertex_index) i: u32) -> Full {
    let uv = vec2<f32>(f32((i << 1u) & 2u), f32(i & 2u));
    // Screen top (uv.y = 0 in wgpu) shows the buffer's top row, GL's last.
    return Full(vec4<f32>(uv.x * 2.0 - 1.0, 1.0 - uv.y * 2.0, 0.0, 1.0), vec2<f32>(uv.x, 1.0 - uv.y));
}

// The screen's own rows: a picture a shader pack's `final` drew (not a GL-rows buffer).
@vertex
fn vs_screen(@builtin(vertex_index) i: u32) -> Full {
    let uv = vec2<f32>(f32((i << 1u) & 2u), f32(i & 2u));
    return Full(vec4<f32>(uv.x * 2.0 - 1.0, 1.0 - uv.y * 2.0, 0.0, 1.0), uv);
}

@fragment
fn fs_copy(v: Full) -> @location(0) vec4<f32> {
    // Both final and colortex0 reach this pass. Contract the interpolation
    // ramp only on enlarged axes. Preserve the original gradients for mips.
    let size = vec2<f32>(textureDimensions(source));
    let dx = dpdx(v.uv);
    let dy = dpdy(v.uv);
    let footprint = (abs(dx) + abs(dy)) * size;
    // Fullscreen affine UVs have the same footprint across the draw.
    // Only supersampled frames need a wider reconstruction filter.
    // Integrate four quadrants; at exactly 2x bilinear already covers 2x2.
    if any(footprint > vec2(1.001)) && any(footprint < vec2(1.999)) {
        let shift = sqrt(clamp(footprint - 1.0, vec2(0.0), vec2(1.0))) * 0.5 / size;
        let other = vec2(shift.x, -shift.y);
        return 0.25 * (textureSampleLevel(source, linear, v.uv + shift, 0.0)
                     + textureSampleLevel(source, linear, v.uv - shift, 0.0)
                     + textureSampleLevel(source, linear, v.uv + other, 0.0)
                     + textureSampleLevel(source, linear, v.uv - other, 0.0));
    }
    if all(footprint >= vec2(0.999)) {
        return textureSampleGrad(source, linear, v.uv, dx, dy);
    }
    let texel = v.uv * size;
    let delta = texel - floor(texel) - 0.5;
    // Keep the transition width capped at 2x. Ease the shoulders of the
    // ramp towards texel centers without overshoot or extra texture reads.
    let ratio = clamp(footprint, vec2(0.5), vec2(1.0));
    let gain = 1.0 / ratio;
    let ramp = max(vec2(0.0), 0.5 - (0.5 - abs(delta)) * gain);
    let ease = (gain - 1.0) * 0.45;
    let weight = ramp - ease * ramp * (1.0 - ramp) * (1.0 - 2.0 * ramp);
    let at = floor(texel) + 0.5 + sign(delta) * weight;
    let uv = select(v.uv, at / size, footprint < vec2(0.999));
    return textureSampleGrad(source, linear, uv, dx, dy);
}

// One level of a buffer's mip chain from the level above (6.1.7): a box filter, the average
// of the texels under each destination texel (OpenGL 4.6, 8.14.4, recommends one). Along an
// even side a texel covers two of the level above; along an odd side of 2d + 1 texels, texel i
// covers 2 + 1 / d of them: 2i, 2i + 1 and 2i + 2, weighted d - i, d and i + 1 over 2d + 1.
// Every texel of the level above then counts as much, so a small bright spot keeps its share
// down to the last level, which is the buffer's mean.
fn down_weights(i: u32, side: u32) -> vec3<f32> {
    if side == 1u {
        return vec3<f32>(1.0, 0.0, 0.0);
    }
    if side % 2u == 0u {
        return vec3<f32>(0.5, 0.5, 0.0);
    }
    let d = f32(side / 2u);
    return vec3<f32>(d - f32(i), d, f32(i) + 1.0) / f32(side);
}

@fragment
fn fs_down(@builtin(position) p: vec4<f32>) -> @location(0) vec4<f32> {
    let above = textureDimensions(source);
    let at = vec2<u32>(p.xy);
    let wx = down_weights(at.x, above.x);
    let wy = down_weights(at.y, above.y);
    let first = vec2<i32>(at * 2u);
    let last = vec2<i32>(above) - 1;
    var sum = vec4<f32>(0.0);
    for (var y = 0; y < 3; y++) {
        for (var x = 0; x < 3; x++) {
            let w = wx[x] * wy[y];
            if w > 0.0 {
                sum += w * textureLoad(source, min(first + vec2<i32>(x, y), last), 0);
            }
        }
    }
    return sum;
}

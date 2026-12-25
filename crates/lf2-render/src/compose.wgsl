// Same algorithm as compose.glsl; the data layout is described in compose.rs.
@group(0) @binding(0) var u_atlas: texture_2d_array<u32>;
@group(0) @binding(1) var u_quads: texture_2d<u32>;
@group(0) @binding(2) var u_words: texture_2d<u32>;

@vertex
fn vs_main(@builtin(vertex_index) id: u32) -> @builtin(position) vec4<f32> {
    let corner = vec2<f32>(f32(id & 1u), f32(id >> 1u));
    return vec4<f32>(corner.x * 4.0 - 1.0, 1.0 - corner.y * 4.0, 0.0, 1.0);
}

fn word(i: u32) -> u32 {
    return textureLoad(u_words, vec2<u32>(i & 1023u, i >> 10u), 0).r;
}

fn atlas(x: u32, y: u32, layer: u32) -> vec4<u32> {
    return textureLoad(u_atlas, vec2<u32>(x, y), layer, 0);
}

// value / 255 for products of two bytes, rounded to nearest.
fn by255(value: vec3<u32>) -> vec3<u32> {
    let t = value + 128u;
    return (t + (t >> vec3<u32>(8u))) >> vec3<u32>(8u);
}

@fragment
fn fs_main(@builtin(position) position: vec4<f32>) -> @location(0) vec4<f32> {
    let pixel = vec2<u32>(position.xy);
    let tile = word((pixel.y >> 5u) * 25u + (pixel.x >> 5u));
    let first = tile & 0xFFFFFu;
    let end = first + (tile >> 20u);
    var rgb = vec3<u32>(0u);
    for (var next = first; next < end; next++) {
        let pair = word(next >> 1u);
        let index = select(pair >> 16u, pair & 0xFFFFu, (next & 1u) == 0u);
        let quad = textureLoad(u_quads, vec2<u32>(index & 255u, index >> 8u), 0);
        let size = vec2<u32>(quad.y & 1023u, quad.y >> 10u);
        // Wraps around for pixels left of or above the quad.
        var at = pixel - vec2<u32>(quad.x & 1023u, (quad.x >> 10u) & 1023u);
        if (at.x >= size.x || at.y >= size.y) {
            continue;
        }

        var source = vec3<u32>(quad.w & 255u, (quad.w >> 8u) & 255u, (quad.w >> 16u) & 255u);
        var alpha = quad.w >> 24u;
        let kind = (quad.x >> 23u) & 3u;
        if (kind == 1u) {
            if (((quad.x >> 20u) & 1u) != 0u) {
                at.x = size.x - 1u - at.x;
            }
            let texel = atlas((quad.z & 2047u) + at.x, ((quad.z >> 11u) & 2047u) + at.y, quad.z >> 22u);
            source = texel.rgb;
            alpha = by255(vec3<u32>(texel.a * alpha)).x;
        } else if (kind == 2u) {
            let cell = (at + vec2<u32>(quad.z & 1023u, (quad.z >> 10u) & 1023u)) / (quad.x >> 25u);
            let glyph = quad.z >> 20u;
            if (atlas((glyph & 15u) * 8u + cell.x, (glyph >> 4u) * 10u + cell.y, 0u).a == 0u) {
                continue;
            }
        }

        let blend = (quad.x >> 21u) & 3u;
        if (blend == 0u) {
            rgb = by255(source * alpha + rgb * (255u - alpha));
        } else if (blend == 1u) {
            rgb = source;
        } else {
            rgb = min(rgb + by255(source * alpha), vec3<u32>(255u));
        }
    }
    return vec4<f32>(vec3<f32>(rgb) / 255.0, 1.0);
}

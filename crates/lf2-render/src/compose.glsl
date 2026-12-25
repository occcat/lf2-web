#version 300 es
// Same algorithm as compose.wgsl; the data layout is described in compose.rs.
precision highp float;
precision highp int;
precision highp usampler2D;
precision highp usampler2DArray;

uniform usampler2DArray u_atlas;
uniform usampler2D u_quads;
uniform usampler2D u_words;
out vec4 color;

uint word(uint i) {
  return texelFetch(u_words, ivec2(i & 1023u, i >> 10), 0).r;
}

uvec4 atlas(uint x, uint y, uint layer) {
  return texelFetch(u_atlas, ivec3(x, y, layer), 0);
}

// value / 255 for products of two bytes, rounded to nearest.
uvec3 by255(uvec3 value) {
  uvec3 t = value + 128u;
  return (t + (t >> 8)) >> 8;
}

void main() {
  uvec2 pixel = uvec2(gl_FragCoord.xy);
  uint tile = word((pixel.y >> 5) * 25u + (pixel.x >> 5));
  uint next = tile & 0xFFFFFu;
  uint end = next + (tile >> 20);
  uvec3 rgb = uvec3(0u);
  for (; next < end; next++) {
    uint pair = word(next >> 1);
    uint index = (next & 1u) == 0u ? pair & 0xFFFFu : pair >> 16;
    uvec4 quad = texelFetch(u_quads, ivec2(index & 255u, index >> 8), 0);
    uvec2 size = uvec2(quad.y & 1023u, quad.y >> 10);
    // Wraps around for pixels left of or above the quad.
    uvec2 at = pixel - uvec2(quad.x & 1023u, (quad.x >> 10) & 1023u);
    if (at.x >= size.x || at.y >= size.y) continue;

    uvec3 source = uvec3(quad.w & 255u, (quad.w >> 8) & 255u, (quad.w >> 16) & 255u);
    uint alpha = quad.w >> 24;
    uint kind = (quad.x >> 23) & 3u;
    if (kind == 1u) {
      if (((quad.x >> 20) & 1u) != 0u) at.x = size.x - 1u - at.x;
      uvec4 texel = atlas((quad.z & 2047u) + at.x, ((quad.z >> 11) & 2047u) + at.y, quad.z >> 22);
      source = texel.rgb;
      alpha = by255(uvec3(texel.a * alpha)).x;
    } else if (kind == 2u) {
      uvec2 cell = (at + uvec2(quad.z & 1023u, (quad.z >> 10) & 1023u)) / (quad.x >> 25);
      uint glyph = quad.z >> 20;
      if (atlas((glyph & 15u) * 8u + cell.x, (glyph >> 4) * 10u + cell.y, 0u).a == 0u) continue;
    }

    uint blend = (quad.x >> 21) & 3u;
    if (blend == 0u) rgb = by255(source * alpha + rgb * (255u - alpha));
    else if (blend == 1u) rgb = source;
    else rgb = min(rgb + by255(source * alpha), uvec3(255u));
  }
  color = vec4(vec3(rgb) / 255.0, 1.0);
}

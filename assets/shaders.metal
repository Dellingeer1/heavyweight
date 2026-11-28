// Shaders de Heavyweight. Se compilan al arrancar con newLibraryWithSource
// (macOS cachea el resultado). Todo se dibuja con quads instanciados.

#include <metal_stdlib>
using namespace metal;

struct Uniforms {
    float2 viewport;
};

constant float2 CORNERS[4] = { float2(0, 0), float2(1, 0), float2(0, 1), float2(1, 1) };

static float4 to_ndc(float2 p, float2 viewport) {
    return float4(p.x / viewport.x * 2.0 - 1.0, 1.0 - p.y / viewport.y * 2.0, 0.0, 1.0);
}

// ---------------------------------------------------------------- Rects SDF

struct RectInstance {
    float2 pos;
    float2 size;
    uint color;
    uint border_color;
    float radius;
    float border;
    float4 sdf;     // (dx, dy, w, h): forma SDF relativa al quad; w == 0 → igual al quad
};

struct RectOut {
    float4 position [[position]];
    float2 local;
    float2 half_size;
    float4 color;
    float4 border_color;
    float radius;
    float border;
};

vertex RectOut rect_vs(uint vid [[vertex_id]],
                       uint iid [[instance_id]],
                       const device RectInstance* rects [[buffer(0)]],
                       constant Uniforms& u [[buffer(1)]]) {
    RectInstance r = rects[iid];
    float2 c = CORNERS[vid];
    RectOut o;
    o.position = to_ndc(r.pos + c * r.size, u.viewport);
    if (r.sdf.z > 0.0) {
        // La forma puede ser más grande que el quad (p. ej. un cuarto de arco).
        float2 shape_center = r.sdf.xy + r.sdf.zw * 0.5;
        o.local = c * r.size - shape_center;
        o.half_size = r.sdf.zw * 0.5;
    } else {
        o.local = (c - 0.5) * r.size;
        o.half_size = r.size * 0.5;
    }
    o.color = unpack_unorm4x8_to_float(r.color);
    o.border_color = unpack_unorm4x8_to_float(r.border_color);
    o.radius = min(r.radius, min(o.half_size.x, o.half_size.y));
    o.border = r.border;
    return o;
}

fragment float4 rect_fs(RectOut in [[stage_in]]) {
    float4 fill = float4(in.color.rgb * in.color.a, in.color.a);
    if (in.radius <= 0.0 && in.border <= 0.0) {
        return fill;
    }
    float2 q = abs(in.local) - in.half_size + in.radius;
    float d = length(max(q, 0.0)) + min(max(q.x, q.y), 0.0) - in.radius;
    float coverage = clamp(0.5 - d, 0.0, 1.0);
    float4 c = fill;
    if (in.border > 0.0) {
        float4 bc = float4(in.border_color.rgb * in.border_color.a, in.border_color.a);
        float inner = clamp(0.5 - (d + in.border), 0.0, 1.0);
        c = mix(bc, fill, inner);
    }
    return c * coverage;
}

// ---------------------------------------------------------------- Glifos

struct GlyphInstance {
    float2 pos;
    float2 size;
    ushort4 uv;     // x, y, w, h en píxeles del atlas
    uint color;
    uint flags;     // bit 0: glifo a color (emoji)
};

struct GlyphOut {
    float4 position [[position]];
    float2 uv;
    float4 color;
};

vertex GlyphOut glyph_vs(uint vid [[vertex_id]],
                         uint iid [[instance_id]],
                         const device GlyphInstance* glyphs [[buffer(0)]],
                         constant Uniforms& u [[buffer(1)]]) {
    GlyphInstance g = glyphs[iid];
    float2 c = CORNERS[vid];
    GlyphOut o;
    o.position = to_ndc(g.pos + c * g.size, u.viewport);
    o.uv = float2(g.uv.xy) + c * float2(g.uv.zw);
    o.color = unpack_unorm4x8_to_float(g.color);
    return o;
}

constexpr sampler atlas_sampler(coord::pixel, address::clamp_to_edge, filter::nearest);

fragment float4 glyph_fs(GlyphOut in [[stage_in]], texture2d<float> atlas [[texture(0)]]) {
    float a = atlas.sample(atlas_sampler, in.uv).r * in.color.a;
    return float4(in.color.rgb * a, a);
}

fragment float4 color_glyph_fs(GlyphOut in [[stage_in]], texture2d<float> atlas [[texture(0)]]) {
    // El atlas de color ya está premultiplicado (BGRA leído como RGBA por Metal).
    return atlas.sample(atlas_sampler, in.uv) * in.color.a;
}

#version 300 es
precision highp float;
precision highp int;
uniform vec2 viewport;
uniform highp sampler2D source;
in vec2 localPos;
in vec2 uv;
flat in vec4 color;
flat in vec2 extent;
flat in vec4 clipRect;
flat in vec2 params;
flat in uint kind;
out vec4 pixel;

float distanceToBox(vec2 p, vec2 bounds, float radius) {
    float r = min(radius, min(bounds.x, bounds.y));
    vec2 q = abs(p) - bounds + r;
    return length(max(q, vec2(0.))) + min(max(q.x, q.y), 0.) - r;
}

void main() {
    vec2 p = vec2(gl_FragCoord.x, viewport.y - gl_FragCoord.y);
    if (any(lessThan(p, clipRect.xy)) || any(greaterThanEqual(p, clipRect.zw))) discard;
    if (kind == 1u || kind == 7u) {
        pixel = color * textureLod(source, uv, 0.).a;
    } else if (kind == 2u || kind == 3u) {
        vec4 texel = textureLod(source, uv, 0.);
        if (kind == 3u) texel.rgb *= texel.a;
        pixel = texel * color.a;
    } else if (kind == 8u) {
        float t = clamp((localPos.y - uv.x) / max(uv.y - uv.x, 0.001), 0., 1.);
        float coverage = clamp(min(localPos.y - uv.x, uv.y - localPos.y) + 0.5, 0., 1.);
        pixel = color * (coverage * mix(params.x, params.y, t));
    } else if (kind == 9u) {
        vec2 delta = extent - uv;
        vec2 offset = localPos - uv;
        float t = clamp(dot(offset, delta) / max(dot(delta, delta), 0.000001), 0., 1.);
        pixel = color * clamp(params.x + 0.5 - length(offset - t * delta), 0., 1.);
    } else {
        vec2 bounds = extent * 0.5;
        float border = params.y;
        if (kind == 5u && border > 0.) {
            float d = distanceToBox(localPos - bounds, max(bounds - border, vec2(0.)), params.x);
            float a = 1. - smoothstep(-border, border, d);
            pixel = color * (a * a);
        } else if (params.x <= 0. && border <= 0.) {
            pixel = color;
        } else {
            float d = distanceToBox(localPos - bounds, bounds, params.x);
            float a = clamp(0.5 - d, 0., 1.);
            if (border > 0.) a *= clamp(0.5 + d + border, 0., 1.);
            pixel = color * a;
        }
    }
}

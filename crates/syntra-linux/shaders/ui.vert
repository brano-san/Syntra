#version 300 es
precision highp float;
precision highp int;
uniform vec2 viewport;
layout(location=0) in vec4 rect;
layout(location=1) in vec4 texBounds;
layout(location=2) in vec4 clipBounds;
layout(location=3) in vec4 tint;
layout(location=4) in vec2 shape;
layout(location=5) in uint mode;
out vec2 localPos;
out vec2 uv;
flat out vec4 color;
flat out vec2 extent;
flat out vec4 clipRect;
flat out vec2 params;
flat out uint kind;

void main() {
    vec2 corner = vec2(float(gl_VertexID & 1), float(gl_VertexID >> 1));
    localPos = corner * rect.zw;
    vec2 p = rect.xy + localPos;
    gl_Position = vec4(p / viewport * vec2(2., -2.) + vec2(-1., 1.), 0., 1.);
    uv = mix(texBounds.xy, texBounds.zw, mode == 8u ? corner.xx : corner);
    if (mode == 9u) uv = texBounds.xy;
    color = vec4(tint.rgb * tint.a, tint.a);
    extent = mode == 9u ? texBounds.zw : rect.zw;
    clipRect = clipBounds;
    params = shape;
    kind = mode;
}

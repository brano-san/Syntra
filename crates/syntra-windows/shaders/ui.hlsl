cbuffer Globals : register(b0) {
    float2 viewport;
    float mask_scale;
    float color_scale;
};

struct VSIn {
    float4 rect   : RECT;
    float4 uv     : UV;
    float4 clip   : CLIP;
    float4 color  : COLOR;
    float2 params : PARAMS;
    uint   kind   : KIND;
    uint   vid    : SV_VertexID;
};

struct PSIn {
    float4 pos : SV_Position;
    float2 local : LOCAL;
    float2 uv : UV;
    nointerpolation float4 color : COLOR;
    nointerpolation float2 size : SIZE;
    nointerpolation float4 clip : CLIP;
    nointerpolation float2 params : PARAMS;
    nointerpolation uint kind : KIND;
};

PSIn vs_main(VSIn i) {
    float2 corner = float2(i.vid & 1, i.vid >> 1);
    float2 p = i.rect.xy + corner * i.rect.zw;
    PSIn o;
    o.pos = float4(p / viewport * float2(2, -2) + float2(-1, 1), 0, 1);
    o.local = corner * i.rect.zw;
    o.uv = lerp(i.uv.xy, i.uv.zw, i.kind == 8 ? corner.xx : corner);
    if (i.kind == 9) o.uv = i.uv.xy;
    o.color = float4(i.color.rgb * i.color.a, i.color.a);
    o.size = i.kind == 9 ? i.uv.zw : i.rect.zw;
    o.clip = i.clip;
    o.params = i.params;
    o.kind = i.kind;
    return o;
}

Texture2D atlas : register(t0);
Texture2D image : register(t1);
Texture2D colors : register(t2);
SamplerState samp : register(s0);

float rounded_box(float2 p, float2 half_size, float r) {
    float2 q = abs(p) - half_size + r;
    return length(max(q, 0)) + min(max(q.x, q.y), 0) - r;
}

float4 ps_main(PSIn i) : SV_Target {
    float2 px = i.pos.xy;
    if (px.x < i.clip.x || px.y < i.clip.y || px.x >= i.clip.z || px.y >= i.clip.w) discard;
    if (i.kind == 1 || i.kind == 7) {
        float a = atlas.Sample(samp, i.uv * float2(1, mask_scale)).a;
        float k = 0.5;
        a = a * (k + 1) / (a * k + 1);
        return i.color * a;
    }
    if (i.kind == 2) {
        return colors.Sample(samp, i.uv * float2(1, color_scale)) * i.color.a;
    }
    if (i.kind == 3) {
        float4 texel = image.Sample(samp, i.uv);
        return float4(texel.rgb * texel.a,texel.a) * i.color.a;
    }
    if (i.kind == 8) {
        float t = saturate((i.local.y - i.uv.x) / max(i.uv.y - i.uv.x, 0.001));
        float coverage = saturate(min(i.local.y - i.uv.x, i.uv.y - i.local.y) + 0.5);
        return i.color * (coverage * lerp(i.params.x, i.params.y, t));
    }
    if (i.kind == 9) {
        float2 delta = i.size - i.uv;
        float2 offset = i.local - i.uv;
        float t = saturate(dot(offset, delta) / max(dot(delta, delta), 0.000001));
        return i.color * saturate(i.params.x + 0.5 - length(offset - t * delta));
    }
    float r = i.params.x;
    float border = i.params.y;
    float2 half_size = i.size * 0.5;
    if (i.kind == 5) {
        float2 shape = max(half_size - border, 0);
        float d = rounded_box(i.local - half_size, shape, min(r, min(shape.x, shape.y)));
        float a = 1 - smoothstep(-border, border, d);
        return i.color * (a * a);
    }
    if (r <= 0 && border <= 0) return i.color;
    float d = rounded_box(i.local - half_size, half_size, min(r, min(half_size.x, half_size.y)));
    float a = saturate(0.5 - d);
    if (border > 0) a *= saturate(0.5 + d + border);
    return i.color * a;
}

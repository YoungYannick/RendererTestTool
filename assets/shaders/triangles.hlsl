#define ROOTSIG "RootFlags(ALLOW_INPUT_ASSEMBLER_INPUT_LAYOUT), RootConstants(num32BitConstants=8, b0, visibility=SHADER_VISIBILITY_VERTEX)"
#ifdef LEGACY
float4 rotation : register(c0);
float4 viewport : register(c1);
#define POSITION_OUT POSITION
#else
cbuffer View : register(b0) { float4 rotation; float4 viewport; };
#define POSITION_OUT SV_Position
#endif

struct Varying {
    float4 position : POSITION_OUT;
    float4 color : COLOR;
    float2 edge : TEXCOORD0;
};

float3 rotate_model(float3 p) {
    float3 t = 2 * cross(rotation.xyz, p);
    return p + rotation.w * t + cross(rotation.xyz, t);
}

Varying vs_main(float4 position : POSITION, float4 color : COLOR, float4 other : TEXCOORD0) {
    Varying output;
    output.edge = float2(0,1);
    float2 xy = position.xy * viewport.xy * float2(1,-1) + float2(-1,1);
    if (position.w != 0) {
        float3 a = rotate_model(position.xyz), b = rotate_model(other.xyz);
        float2 p = a.xy * (3 * viewport.z / (3 - a.z));
        float2 d = b.xy * (3 * viewport.z / (3 - b.z)) - p;
        float2 normal = float2(-d.y,d.x) / max(length(d),0.0001);
        float band = viewport.w * (abs(normal.x) + abs(normal.y));
        float radius = 1 + 0.5 * band;
        xy = (p + normal * (other.w * radius)) * viewport.xy;
        if (band > 0) output.edge = float2(2*color.r-1,1) * (radius/band);
        float z = (a.z + b.z) * 0.5;
        color.rgb = position.w < 0 ? 0.3 + 0.7*saturate((z+1)*0.5) : saturate(0.2 + position.w*z);
        if (position.w > 0 && min(a.z,b.z) <= 0) xy = float2(2,2);
    }
    output.position = float4(xy, 0, 1);
    output.color = color;
    return output;
}

#ifdef LEGACY
float4 ps_main(float4 color : COLOR0, float2 edge : TEXCOORD0) : COLOR0 {
#else
float4 ps_main(Varying input) : SV_Target {
    float4 color = input.color;
    float2 edge = input.edge;
#endif
    color.a *= saturate(edge.y - abs(edge.x));
    return color;
}

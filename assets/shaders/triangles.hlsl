#define ROOTSIG "RootFlags(ALLOW_INPUT_ASSEMBLER_INPUT_LAYOUT)"

struct Varying {
    float4 position : SV_Position;
    float4 color : COLOR;
};

Varying vs_main(float2 position : POSITION, float4 color : COLOR) {
    Varying output;
    output.position = float4(position, 0, 1);
    output.color = color;
    return output;
}

float4 ps_main(Varying input) : SV_Target {
    return input.color;
}

// Where a turn of the camera about its eye takes each place of the picture, and from where it brings what is seen there, as parts of the picture's
// size: what DLSS frame generation is told of a picture that was turned (its "bidirectional distortion field"). About the eye it is the same at any
// depth. Compiled: dxc -T cs_6_0 -E main -Fo warp_field.dxil warp_field.hlsl
// From Darner's dlss/framewarp/field.rs (GPL-3.0-or-later).
cbuffer Turn : register(b0) {
    row_major float4x4 turned_to_drawn;
    row_major float4x4 drawn_to_turned;
    uint2 size;
    // Nothing is turned.
    uint still;
};
RWTexture2D<float4> field : register(u0);

float2 moved(float4 clip, float2 uv) {
    return (clip.xy / clip.w) * float2(0.5, -0.5) + 0.5 - uv;
}

[numthreads(8, 8, 1)]
void main(uint3 id : SV_DispatchThreadID) {
    if (any(id.xy >= size))
        return;
    if (still != 0) {
        field[id.xy] = 0;
        return;
    }
    float2 uv = (float2(id.xy) + 0.5) / float2(size);
    float4 clip = float4(uv.x * 2 - 1, 1 - uv.y * 2, 0, 1);
    field[id.xy] = float4(moved(mul(clip, turned_to_drawn), uv), moved(mul(clip, drawn_to_turned), uv));
}

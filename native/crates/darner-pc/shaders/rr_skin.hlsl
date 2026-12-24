// How much light the engine's scattering under skin adds to the picture, for DLSS Ray Reconstruction (src/render/rr/skin.rs): from Darner.
//
//   dxc -T cs_6_0 -E main -Fo rr_skin.dxil rr_skin.hlsl
//
// It runs twice: before the scattering it writes how bright the picture is, behind it by how much that changed.
cbuffer Constants : register(b0) {
    uint width;
    uint height;
    float least;
    uint behind;
};
Texture2D<float4> picture : register(t0);
RWTexture2D<float> added : register(u0);

[numthreads(8, 8, 1)]
void main(uint3 id : SV_DispatchThreadID) {
    if (id.x >= width || id.y >= height) {
        return;
    }
    float3 c = picture[id.xy].rgb;
    float bright = (c.r + 2.0 * c.g + c.b) * 0.25;
    bright = isfinite(bright) ? clamp(bright, -65504.0, 65504.0) : 0.0;
    if (behind == 0) {
        added[id.xy] = bright;
        return;
    }
    // (As half a float, which is what the first run left: what did not change comes out as nought.)
    float d = f16tof32(f32tof16(bright)) - added[id.xy];
    added[id.xy] = !isfinite(d) || abs(d) <= least ? 0.0 : d;
}

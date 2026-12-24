// A picture and its depth in larger textures: what is beyond an edge is the picture mirrored there, so that a turn has something to show where it
// brings a strip into view that was not drawn. Compiled: dxc -T cs_6_0 -E main -Fo warp_edges.dxil warp_edges.hlsl
// From Darner's dlss/framewarp/margin.rs (GPL-3.0-or-later).
cbuffer Bounds : register(b0) {
    int2 colour_size, depth_size;
    // How much there is of it on every side; never more than the picture has.
    int2 colour_edge, depth_edge;
};
Texture2D<float4> colour_in : register(t0);
Texture2D<float> depth_in : register(t1);
RWTexture2D<float4> colour_out : register(u0);
RWTexture2D<float> depth_out : register(u1);

int2 mirrored(int2 p, int2 size) {
    return min(max(p, -1 - p), 2 * size - 1 - p);
}

[numthreads(8, 8, 1)]
void main(uint3 id : SV_DispatchThreadID) {
    int2 p = int2(id.xy);
    if (all(p < colour_size + 2 * colour_edge))
        colour_out[p] = colour_in.Load(int3(mirrored(p - colour_edge, colour_size), 0));
    if (all(p < depth_size + 2 * depth_edge))
        depth_out[p] = depth_in.Load(int3(mirrored(p - depth_edge, depth_size), 0));
}

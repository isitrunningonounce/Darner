// Takes the darker rim out of a picture, or lays it over one (`way`: -1, 1), by the curve of rim_solve.hlsl. Without it the picture is as light
// everywhere as in its corners, so nothing in it gets lighter than white, which would come back darker than it was. (Under a strong one the middle
// stays as it is from a quarter of its light on: there are not that many steps of light.)
// The one it is laid over lies between two that had it taken out by two curves: it gets what is between them.
// Compiled: dxc -T cs_6_0 -E main -Fo rim_lay.dxil rim_lay.hlsl
cbuffer Frame : register(b0) {
    uint2 size;
    float way;
};
Texture2D<float4> from : register(t0);
Texture2D<float4> curve : register(t1);
RWTexture2D<float4> to : register(u0);

[numthreads(8, 8, 1)]
void main(uint3 id : SV_DispatchThreadID) {
    if (any(id.xy >= size))
        return;
    float2 q = (float2(id.xy) + 0.5) / float2(size) * 2 - 1;
    float d = dot(q, q) * 0.5;
    float4 both = curve.Load(int3(0, 0, 0));
    float2 c = way > 0 ? (both.xy + both.zw) * 0.5 : both.xy;
    float4 t = from.Load(int3(id.xy, 0));
    t.rgb *= exp(way * min(c.x * (d - 1) + c.y * (d * d - 1), 1.4));
    to[id.xy] = t;
}

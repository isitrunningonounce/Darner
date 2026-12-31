// Between two real pictures, narrow foreground bars can pass over an
// equally spaced neighbour. Only correct a repeating motion discontinuity
// when both real pictures agree on the colour where it should be.
cbuffer Frame : register(b0) {
    uint2 outputSize;
    uint2 renderSize;
};
Texture2D<float4> earlier : register(t0);
Texture2D<float4> current : register(t1);
Texture2D<float4> generated : register(t2);
Texture2D<float2> vectors : register(t3);
SamplerState linearClamp : register(s0);
RWTexture2D<float4> result : register(u0);

float2 motion(int2 at) {
    return vectors.Load(int3(clamp(at, 0, int2(renderSize) - 1), 0)) * (float2(outputSize) / renderSize);
}

float3 resolve(float2 pixel, float3 original) {
    float2 scale = float2(renderSize) / outputSize;
    int2 at = int2(pixel * scale);
    // Flat motion needs no search.
    float2 v = motion(at);
    float delta = 0.0;
    [unroll] for (int j = -12; j <= 12; j += 4)
        delta = max(delta, abs(motion(at + int2(j, 0)).x - v.x));
    if (delta <= 4.0) return original;

    float2 front = v, back = v;
    float speeds[27];
    [unroll] for (int x = -13; x <= 13; x++) {
        float2 m = motion(at + int2(x, 0));
        if (!all(isfinite(m))) return original;
        speeds[x + 13] = abs(m.x);
        if (abs(m.x) > abs(front.x)) front = m;
        if (abs(m.x) < abs(back.x)) back = m;
    }
    float span = abs(front.x - back.x);
    if (span <= 4.0 || abs(front.x) >= 65.0 || abs(front.y) >= 0.45 * abs(front.x) || front.x * back.x <= 0.0) return original;
    float mid = (abs(front.x) + abs(back.x)) * 0.5;
    uint changes = 0;
    [unroll] for (int i = 1; i < 27; i++) changes += (speeds[i] > mid) != (speeds[i-1] > mid);
    if (changes < 4u) return original;

    // Vectors point back from the current real frame. Refine the estimate
    // there, without averaging the moving foreground with its background.
    [unroll] for (uint step = 0; step < 2; step++) {
        int2 source = int2((pixel - 0.5 * front) * scale);
        float2 sum = 0.0;
        float weight = 0.0;
        [unroll] for (int tap = -5; tap <= 5; tap++) {
            float2 m = motion(source + int2(tap, 0));
            if (length(m - front) < min(0.5 * span, 6.0)) {
                float w = exp(-0.065 * float(tap * tap));
                sum += m * w;
                weight += w;
            }
        }
        if (weight <= 0.6) return original;
        front = sum / weight;
    }
    float2 halfStep = front * 0.5;
    if (any(pixel - abs(halfStep) < 0.5) || any(pixel + abs(halfStep) > float2(outputSize) - 0.5)) return original;
    float3 a = earlier.SampleLevel(linearClamp, (pixel + halfStep) / outputSize, 0).rgb;
    float3 b = current.SampleLevel(linearClamp, (pixel - halfStep) / outputSize, 0).rgb;
    float3 difference = abs(a - b);
    float agree = saturate(1.0 - 11.0 * max(difference.r, max(difference.g, difference.b)));
    return lerp(original, (a + b) * 0.5, agree);
}

[numthreads(8, 8, 1)]
void main(uint3 id : SV_DispatchThreadID) {
    if (any(id.xy >= outputSize)) return;
    float4 color = generated.Load(int3(id.xy, 0));
    result[id.xy] = float4(resolve(float2(id.xy) + 0.5, color.rgb), color.a);
}

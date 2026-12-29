// From Darner (src/render/sharpen.rs):
//
//   dxc -T cs_6_0 -E main -Fo cas.dxil cas.hlsl
//   dxc -T cs_6_0 -E main -D CAS_HDR=1 -Fo cas_hdr.dxil cas.hlsl
//
// AMD FidelityFX Contrast Adaptive Sharpening (CAS), the sharpen-only filter,
// written out from GPUOpen-Effects/FidelityFX-CAS ffx-cas/ffx_cas.h (its
// default cross shape and green-channel weight, with exact division and
// square root). Changed: the colour is clamped at the edges of the picture,
// and the sharpness is the weight itself ("peak"). With CAS_HDR 1 the input
// is linear scene-referred colour (the upscaler's HDR output): it is taken
// into [0, 1) by c / (1 + c) for the filter and back after it, and the
// weight is held back where the result would be far too bright ("held").
//
// Copyright (c) 2020 Advanced Micro Devices, Inc. All rights reserved.
//
// Permission is hereby granted, free of charge, to any person obtaining a copy
// of this software and associated documentation files (the "Software"), to deal
// in the Software without restriction, including without limitation the rights
// to use, copy, modify, merge, publish, distribute, sublicense, and/or sell
// copies of the Software, and to permit persons to whom the Software is
// furnished to do so, subject to the following conditions:
//
// The above copyright notice and this permission notice shall be included in
// all copies or substantial portions of the Software.
//
// THE SOFTWARE IS PROVIDED "AS IS", WITHOUT WARRANTY OF ANY KIND, EXPRESS OR
// IMPLIED, INCLUDING BUT NOT LIMITED TO THE WARRANTIES OF MERCHANTABILITY,
// FITNESS FOR A PARTICULAR PURPOSE AND NONINFRINGEMENT.  IN NO EVENT SHALL THE
// AUTHORS OR COPYRIGHT HOLDERS BE LIABLE FOR ANY CLAIM, DAMAGES OR OTHER
// LIABILITY, WHETHER IN AN ACTION OF CONTRACT, TORT OR OTHERWISE, ARISING FROM,
// OUT OF OR IN CONNECTION WITH THE SOFTWARE OR THE USE OR OTHER DEALINGS IN
// THE SOFTWARE.

cbuffer cb : register(b0) {
    float peak; // the weight of a neighbour at full amplitude, 0 to -1/5
    uint2 size; // the region sharpened
};
Texture2D in_texture : register(t0);
RWTexture2D<float4> out_texture : register(u0);

#ifndef CAS_HDR
#define CAS_HDR 0
#endif

#if CAS_HDR
// Linear HDR colour into [0, 1) and back, each channel by itself: c / (1 + c), t / (1 - t).
// (By the strongest of the three, as before, there is a bend where two of them are alike. The
// filter sharpens that like an edge, and near 1 a little more is many times the light: a thin
// line through a bright sky.)
float3 load(int2 at) {
    float3 c = max(in_texture.Load(int3(clamp(at, int2(0, 0), int2(size) - 1), 0)).rgb, 0.0);
    return c / (1.0 + c);
}
// The nearer to 1, the more light a little more is on the way back. A pixel gets as bright as 999
// at the most, or 5/3 of the brightest of the five: the sun is far brighter than 999, and as no
// more than that it had no flare. (The last is what a half can hold.)
float3 store(float3 t, float3 most) {
    t = min(t, max(0.999, most * (5.0 / 3.0) / (1.0 - most + most * (5.0 / 3.0))));
    return min(t / max(1.0 - t, 1e-6), 65000.0);
}
// Near 1 a little more is many times the light on the way back: a bright pixel among
// dark ones came out hundreds of times too bright. No channel gets above 5/3 of the
// brightest of the five, which is the most the filter makes where 1 is far away.
float held(float w, float3 around, float3 e, float3 most) {
    float3 to = most * (5.0 / 3.0) / (1.0 - most + most * (5.0 / 3.0));
    float3 least = (e - to) / max(4.0 * to - around, 1e-6);
    return max(w, max(max(least.r, least.g), least.b));
}
#else
// Display-coded colour to linear and back as AMD suggests for CAS: gamma 2.0.
float3 load(int2 at) {
    float3 c = saturate(in_texture.Load(int3(clamp(at, int2(0, 0), int2(size) - 1), 0)).rgb);
    return c * c;
}
float3 store(float3 c, float3 most) {
    return sqrt(c);
}
#endif

[numthreads(8, 8, 1)]
void main(uint3 id : SV_DispatchThreadID) {
    if (any(id.xy >= size)) return;
    int2 at = int2(id.xy);
    //   b
    // d e f
    //   h
    float3 b = load(at + int2(0, -1));
    float3 d = load(at + int2(-1, 0));
    float3 e = load(at);
    float3 f = load(at + int2(1, 0));
    float3 h = load(at + int2(0, 1));
    float mn = min(min(min(d.g, e.g), min(f.g, b.g)), h.g);
    float mx = max(max(max(d.g, e.g), max(f.g, b.g)), h.g);
    // The smooth distance to the signal's limit, over the maximum (all black: none).
    float amp = sqrt(saturate(min(mn, 1.0 - mx) / max(mx, 1e-6)));
    float w = amp * peak;
    float3 most = max(max(max(b, d), max(f, h)), e);
#if CAS_HDR
    w = held(w, b + d + f + h, e, most);
#endif
    float3 c = saturate(((b + d + f + h) * w + e) / (1.0 + 4.0 * w));
    out_texture[id.xy] = float4(store(c, most), in_texture.Load(int3(at, 0)).a);
}

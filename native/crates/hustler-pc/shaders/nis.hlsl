// From Darner (src/sharpen.rs):
//
//   dxc -HV 2018 -T cs_6_0 -E main -D NIS_HDR_MODE=0 -D NIS_CLAMP_OUTPUT=1 -Fo nis.dxil nis.hlsl
//   dxc -HV 2018 -T cs_6_0 -E main -D NIS_HDR_MODE=1 -D NIS_CLAMP_OUTPUT=0 -Fo nis_hdr.dxil nis.hlsl
//
// NVIDIA Image Scaling 1.0.3, the sharpening alone. NVIDIA's files are in nis/ as they are, under the MIT licence
// (Copyright(c) 2022 NVIDIA CORPORATION & AFFILIATES; nis/LICENSE.txt). The numbers are what its NISOptimizer gives for
// NVIDIA's cards: 32 by 32 pixels to a group of 128 threads. With NIS_HDR_MODE 1 the input is linear light.
#define NIS_SCALER 0
#define NIS_BLOCK_WIDTH 32
#define NIS_BLOCK_HEIGHT 32
#define NIS_THREAD_GROUP_SIZE 128
#include "nis/NIS_Main.hlsl"

// For the `no-rays` build of a replacement that traces: the same program on a host without
// inline ray queries (DXR tier 1.0), which refuses a shader that has one. Every ray misses, as
// with ray tracing off, and everything else the program does stays. The build includes this
// before the replacement's own source (`apps/darner/build.rs`).

#ifndef DARNER_NO_RAYS_HLSLI
#define DARNER_NO_RAYS_HLSLI

template<uint FLAGS>
struct NoRays
{
    // The ray's TMax, which DXR gives as the committed distance of a miss.
    float farthest;

    void TraceRayInline(ByteAddressBuffer scene, uint flags, uint mask, RayDesc ray) { farthest = ray.TMax; }
    bool Proceed() { return false; }
    void Abort() {}
    void CommitNonOpaqueTriangleHit() {}

    uint CandidateType() { return CANDIDATE_NON_OPAQUE_TRIANGLE; }
    float CandidateTriangleRayT() { return 0.0; }
    float2 CandidateTriangleBarycentrics() { return 0.0; }
    bool CandidateTriangleFrontFace() { return false; }
    uint CandidateInstanceID() { return 0; }
    uint CandidateInstanceContributionToHitGroupIndex() { return 0; }
    uint CandidateGeometryIndex() { return 0; }
    uint CandidatePrimitiveIndex() { return 0; }

    uint CommittedStatus() { return COMMITTED_NOTHING; }
    float CommittedRayT() { return farthest; }
    float2 CommittedTriangleBarycentrics() { return 0.0; }
    bool CommittedTriangleFrontFace() { return false; }
    uint CommittedInstanceIndex() { return 0; }
    uint CommittedInstanceID() { return 0; }
    uint CommittedInstanceContributionToHitGroupIndex() { return 0; }
    uint CommittedGeometryIndex() { return 0; }
    uint CommittedPrimitiveIndex() { return 0; }
    float3x4 CommittedObjectToWorld3x4() { return (float3x4)0.0; }
};

#define RayQuery NoRays
// Named and passed on by the programs, read by none now: no view of it is bound.
#define RaytracingAccelerationStructure ByteAddressBuffer

#endif

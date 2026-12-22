// The entries of `by_hash::IDLE_LDS_READS`: data only, read by the code there (which says what
// an entry means); not part of the translator's identity (`crate::sources`): each
// program's cache key takes what applies to it (`crate::emit::rules_for`).
&[
    // - the mip scans (levels 0 to 3): the lanes with an odd x or y at the reads of the 2 x 2
    //   reduction (0x3d4-0x43c in level 0, 0x338-0x398 in levels 1 to 3; the addresses are made
    //   under the same mask: v19 at 0x424 of level 0 still holds a gathered texel in the other
    //   lanes), three of four lanes at the second reduction (0x510-0x550 / 0x464-0x4ac), and every
    //   lane but thread 0 at 0x5dc / 0x534.
    // - the opaque temporal resolve with frame statistics: the lanes without work (s6 at 0x520) at
    //   the reads of the 8 x 8 cache (0x67c-0xb5c), and every lane but thread 0 at 0x1fc0.
    // - the shadow mask builder (hair only): the read at 0x7ad8, which the wave-wide branches keep
    //   under EXEC as a guard; the shadow mask builder and its ray-traced form: the same read at
    //   0x7aa8 / 0x7a18.
    // - the opaque tile list builder: in the class loop the read of LDS[0] at 0x49c by the lanes
    //   that are not in it (their address register holds a gathered value's bits), and every
    //   lane but thread 0 at the read at 0x758 behind it.
    0x3c196d81eca7ff15, // The mip scan (level 0)
    0xacf14a70f37fb012, // The mip scan (level 1)
    0xf79824724d8e2daf, // The mip scan (level 2)
    0xf0aa2b1e79275592, // The mip scan (level 3)
    0x71883e40620a567a, // The opaque temporal resolve with frame statistics
    0x0a5ecfee6b79e13b, // The shadow mask builder (hair only)
    0xbc76c37f9fa3672b, // The shadow mask builder
    0x12b0005a30bc18a9, // The shadow mask builder (ray-traced)
    0x2cc4c197ee29e291, // The opaque tile list builder
    // - the density shadow map's mip builder: three reductions through LDS, each under an EXEC that
    //   a `v_cmpx_eq_u32` on the lane's coordinate bits narrows in front of an `s_cbranch_execz`
    //   the translation leaves out (0xf4 / 0xf8 with the reads 0x11c-0x188, 0x1e4 / 0x1e8 with
    //   0x22c-0x254, 0x2cc / 0x2d0 with 0x318-0x348); the address registers are made under the
    //   same mask, and a lane outside it holds a float's bits there: an NVIDIA card with its
    //   shader error reporting on stops the program at such a read ("Out-Of-Range Address").
    0x5b2ce592c3a5dd09, // The density shadow map's mip builder
    // - the tiled water transmission pass and the tiled water transmission pass with local lights:
    //   the read of the tile's max and min words (LDS[0] and LDS[1], 0x4c4 / 0x4e4) by the lanes
    //   that `v_cmpx_eq_u32 exec, 0, v14` and the `s_andn2_b64` after it (0x454-0x470 /
    //   0x468-0x490) take out of EXEC: v22, the address register, is set to 0 under that EXEC
    //   (0x4ac / 0x4d4), and a lane outside it still holds a gathered texel's bits there
    //   (`image_gather4_lz v[20:23]`, 0xe8 / 0xf8).
    0x5dc3b25986622949, // The tiled water transmission pass
    0x6f225b641c5b0708, // The tiled water transmission pass with local lights
    // The other programs that read LDS in a form with skips or early-outs left out and have no
    // replacement shader: the same holds for each (every `ds_read` behind a branch left out is
    // reached by the lanes the console kept from it), the places not listed one by one.
    0x03e3e26783a5799b, // The ray budget culler and binner
    0x119ee96f602f1668, // The quad merger
    0x55679a0547649d0b, // The tree batch culler
    0x647443e8b7b68415, // The power-of-two mip builder
    0x7168dd781ca7efb9, // The ray pre-pass (opaque, screen-space reflections)
    0x78c04f8d197a2904, // The classified sky ambient map (32 form)
    0x7c4002c5baa28f33, // The non-power-of-two mip builder (along Y)
    0x89d08e561897d4e5, // The tree batch culler (far trees only)
    0xd2b169b82f67ec5b, // The ray pre-pass (alpha)
    0xdd411d22d78b3625, // The ray bin builder
    0xdf3cf10a274e26ca, // The static cylinder emitter
    0xe24dff38794241ab, // The classified sky ambient map (16 form)
    0xeae3498e6553afa8, // The raster classification's list counts
    0xe798cc38df9dabc0, // The light map propagation
    0xf8f50ab85e7b10bb, // The draw batch builder
    0xeb9a057a81d18c42, // The screen-space-only local shadow trace (full resolution)
    // From Vodka (larp #3531 and #4059): group-memory reads from lanes outside EXEC.
    0x34992f2b65a789a5, // the transparent reflections' first temporal resolve
    0x67353810417f6c19, // the ray classification list counter
    0xbad01f53f53248e5, // a shader fault seen in flight
    0xcbf9b65f2249ba96, // the water patch culling by calming areas
]

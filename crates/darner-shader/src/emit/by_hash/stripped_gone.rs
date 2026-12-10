// The entries of `by_hash::STRIPPED_GONE`: data only, read by the code there (which says what
// an entry means); not part of the translator's identity (`crate::sources`): each
// program's cache key takes what applies to it (`crate::emit::rules_for`).
&[
    // What in the console code asks for it is the same in each: an `s_cbranch_execz` that the
    // console takes when no lane of the wave is left, in front of scalar code. The console then
    // runs none of it; the stripped form, which needs every lane at the group barriers of its
    // exchanges, walked it with the wave's scalars as they were: scalar loads at offsets taken from
    // registers or from loaded records the console never reads (the tree batch culler: 0x58 loads
    // the group's record offset into s88 before the test at 0x78-0x7c, and behind it 0x84.. loads
    // at s88 + 52 and + 40 and 0x124-0x128 picks a descriptor by a loaded index), and loops on
    // those values to the translation's limit of 4,096 iterations a loop
    // (the projected-decal classification reducer (vector form): the loop 0x14d8-0x1680, left only
    // by the tests at 0x1624 / 0x1644 behind its body). The offsets are the first branch each
    // program has left out. The tiled water transmission pass (not its first): the skip at 0x2da8,
    // taken when no lane of the march is the tile's max lane, in front of the `v_readfirstlane_b32`
    // at 0x2e1c / 0x2e20 and the loop 0x2e60-0x2eb4, whose exit test at 0x2e8c lies behind the
    // `s_cbranch_execz` at 0x2e6c; a wave with no lane that walked it could go round to the limit
    // and leave the program before its stores at 0x3814-0x382c.
    0xe75ab410050ae3e0, // The vegetation particle spawner (without skips; 4 branches left out)
    0x5c6224a6bc3a4066, // The alpha transmission depth tiles (mip form 1) (without early-outs; 3 branches left out)
    0x9bdd33d77fb8ca0f, // The alpha transmission depth tiles (mip form 25) (without early-outs; 3 branches left out)
    0xe24dff38794241ab, // The classified sky ambient map (16 form) (without skips; 5 branches left out)
    0x78c04f8d197a2904, // The classified sky ambient map (32 form) (without skips; 6 branches left out)
    0xeae3498e6553afa8, // The raster classification's list counts (without skips; 8 branches left out)
    0x058b0f6379a8e312, // The feedback list builder (without early-outs; 2 branches left out)
    0x5b2ce592c3a5dd09, // The density shadow map's mip builder (without skips; 3 branches left out)
    0xa1f6cdf8874960a9, // The distant-window emissive culler (without early-outs; 3 branches left out)
    0xf8f50ab85e7b10bb, // The draw batch builder (without skips; 18 branches left out)
    0xdf3cf10a274e26ca, // The static cylinder emitter (without skips; 10 branches left out)
    0x92c12c7a7d607a9a, // The blur argument builder (without skips; 4 branches left out)
    0x7c4002c5baa28f33, // The non-power-of-two mip builder (along Y) (without skips; 4 branches left out)
    0x647443e8b7b68415, // The power-of-two mip builder (without skips; 4 branches left out)
    0x9d1d228b02e56a96, // The ray bin offsets (without skips; 13 branches left out)
    0x2809db6c31de483d, // The ray bin offsets (without skips; 13 branches left out)
    0xdd411d22d78b3625, // The ray bin builder (without skips; 4 branches left out)
    0xbfad8c6743ac5977, // The hair tile classifier (without early-outs; 3 branches left out)
    0xe07a678d3f79d4cd, // The irradiance cache's allocation requests (without skips; 6 branches left out)
    0xe798cc38df9dabc0, // The light map propagation (without skips; 3 branches left out)
    0x119ee96f602f1668, // The quad merger (without early-outs; 2 branches left out)
    0x14264103296aa43a, // The primary allocation requests (without skips; 6 branches left out)
    0x0e90505eff274aa4, // The projected-decal classifier (without skips; 3 branches left out)
    0x1f1fbd86759b3da2, // The projected-decal classification reducer (scalar form) (without skips, scalars followed; 24 branches left out)
    0xb96880482a17f632, // The projected-decal classification reducer (vector form) (without early-outs; 2 branches left out)
    0x03e3e26783a5799b, // The ray budget culler and binner (without early-outs; 3 branches left out)
    0xd2b169b82f67ec5b, // The ray pre-pass (alpha) (without skips, scalars followed; 20 branches left out)
    0x7168dd781ca7efb9, // The ray pre-pass (opaque, screen-space reflections) (without skips; 54 branches left out)
    // The next six tiled shadow programs, which have no `WHOLE` entry. Unlike the tiled shadow
    // programs `WHOLE` gives lane pairs, they have code that moves values between lanes (DPP
    // rows, `v_permlanex16_b32`, `v_readlane_b32`). Lane pairs (`Rule::LanePairs`) draw dark
    // tile-sized blocks for them on foliage, fences and clothes on 32-lane hosts, so they have no
    // rule; why is still open. Without one, and with the whole stall guard of
    // `ir::without_skips`, no exact form takes them on such a host: they run as approximate local
    // waves from the program as it is, each 32-lane half deciding for itself the wave-wide values
    // their filtering steers by ("every lane's three weights are 1.0", "every lane holds the
    // first lane's value", the wave's least and greatest depth ratio, "some lane's sample is
    // below 0"). Their entries here matter only if a stripped form is taken: it then keeps its
    // marks.
    0xf133e35efed2a48a, // The tiled shadow rasterizer (cascades, alpha, form c, form p) (without skips, scalars followed)
    0x20b78ee12ecdb57d, // The tiled shadow rasterizer (cascades, form c, form p) (without skips, scalars followed)
    0xce79e9eba7ae0348, // The tiled shadow rasterizer (cascades, form p) (without skips, scalars followed)
    0xfa0bd10a35bfef3c, // The tiled shadow rasterizer (misc, alpha, form p) (without skips, scalars followed)
    0x922e1d0ee1e19a85, // The tiled shadow rasterizer (cascades, alpha, form c) (without skips, scalars followed)
    0xbe6ce5d849d51127, // The tiled shadow rasterizer (cascades, form c) (without skips, scalars followed)
    0xd7db57731ada919b, // The tiled shadow rasterizer (cascades, alpha, form p) (without skips, scalars followed; 316 branches left out)
    0xab5455fc6abb804f, // The tiled shadow rasterizer (cascades, alpha) (without skips, scalars followed; 163 branches left out)
    0x191ecaed66eea3b1, // The tiled shadow rasterizer (cascades) (without skips, scalars followed; 161 branches left out)
    0x31d703207b51549a, // The tiled shadow rasterizer (misc, alpha) (without skips, scalars followed; 155 branches left out)
    0x56f3bf2d9388e5a7, // The tiled shadow rasterizer (misc, form c, form p) (without skips, scalars followed; 280 branches left out)
    0x804b342cb4b9d1e9, // The tiled shadow rasterizer (misc, form c) (without skips, scalars followed; 145 branches left out)
    0xabd7a22106898c66, // The tiled shadow rasterizer (misc, alpha, hair, form p) (without skips, scalars followed; 300 branches left out)
    0x1d44a723bdebbf27, // The tiled shadow rasterizer (misc, alpha, hair) (without skips, scalars followed; 155 branches left out)
    0xb4b0427232707598, // The tiled shadow rasterizer (misc, hair, form p) (without skips, scalars followed; 296 branches left out)
    0x240cb516c1af0bc3, // The tiled shadow rasterizer (misc, hair) (without skips, scalars followed; 153 branches left out)
    0x466ec41d3f9d24c0, // The tiled shadow rasterizer (misc, form p) (without skips, scalars followed; 280 branches left out)
    0x65de113e23fa4fdd, // The tiled shadow rasterizer (misc) (without skips, scalars followed; 145 branches left out)
    0x0c028454b58543f0, // The shadow raster clear (without skips; 5 branches left out)
    0xa1bf269d5b19f025, // The ray tile sort (without skips; 6 branches left out)
    0x5dc3b25986622949, // The tiled water transmission pass (wave-wide branches (last resort), without skips, scalars followed; 36 branches left out)
    0x2b17036bf3a1d615, // The tile classifier (3x3 neighbourhood) (without skips; 5 branches left out)
    0xf8a6133bfedc5759, // The tile classifier (neighbourhood boundary) (without early-outs; 2 branches left out)
    0xb22a16a178976e1b, // The aligned transposed matrix product (without early-outs; 6 branches left out)
    0x89d08e561897d4e5, // The tree batch culler (far trees only) (local waves (idiom), without early-outs; 2 branches left out)
    0x55679a0547649d0b, // The tree batch culler (local waves (idiom), without early-outs; 2 branches left out)
    0x369cbe906ea72764, // The visibility pass (wave-wide branches (last resort); 5 branches left out)
    0xb8f3f7979d6bbc50, // The raster classification's results (without skips; 8 branches left out)
    0xc9da71da40af2e28, // The particle sprite pre-render (without skips; 16 branches left out)
]

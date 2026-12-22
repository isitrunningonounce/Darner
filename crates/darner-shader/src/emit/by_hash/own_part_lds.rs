// The entries of `by_hash::OWN_PART_LDS`: data only, read by the code there (which says what
// an entry means); not part of the translator's identity (`crate::sources`): each
// program's cache key takes what applies to it (`crate::emit::rules_for`).
&[
    // The local exposure grid: a group of 8 x 8 threads, one console wave64, each with 32 dwords
    // of LDS (64 x 128 = 8192 bytes, all the program has) to sort a tile's brightness into 32
    // steps. Every write goes through one address, v4 = (v1 + 8 * v0) * 128 at 0x0054-0x0068,
    // v0 and v1 the thread's x and y, 0..7: 8x + y is each of 0..63 for one thread, so v4 starts
    // a part of 128 bytes no other thread has. The writes:
    // - 16 `ds_write2_b32` of zero at 0x0070-0x0140, dwords 0..31 of v4;
    // - in the loop over 8 x 8 texels (s99, s104: 0, 8, .. 56, the wave's own counters), for the
    //   lanes `s_and_saveexec_b64` 0x01bc leaves, `ds_add_u32` at 0x060c and 0x0614 to
    //   v4 + 4 * step. The steps are `v_min_u32 31` at 0x05b0 and 0x05f0, so 0..31 whatever the
    //   texel holds (a NaN too): at most v4 + 124.
    // Neither returns a value, and the loop reads no LDS and holds no lane read or lane count.
    // Other threads' parts are read only behind the loop (`ds_read2st64_b32` 0x068c-0x092c, by the
    // threads below 32: one step of all 64 parts); the meeting before that region stays. The one
    // unordered-access write is behind those reads.
    0xfd46_5200_3220_8bed,
]

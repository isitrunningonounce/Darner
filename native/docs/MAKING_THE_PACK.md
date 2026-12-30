# Making `render.pack` on the player's PC

`render.pack` holds the finished PC programs, which are content of the game, so nobody is given it: each PC makes its own from the game files its owner
has. `render.pipelines` holds the engine's pipelines: the programs' hashes and the states they draw with. `darner.exe` carries one. This is about the pack; what was measured is marked so, on the ready pair of 2026-12-23.

## `render.pack`

Little endian. `HUSTLER2`, number of programs (u32), nought (u32). For each program 56 bytes, by rising (hash, stage, form):

| at | what |
|---|---|
| 0 | hash, u64 |
| 8 | stage, u8: 0 pixel with the quad mask, 1 vertex, 2 pixel, 3 compute, 4 mesh |
| 9 | form, u8 |
| 10 | nought, u16 |
| 12 | length of the code, u32 |
| 16 | place in the file, u64: binding data, then the code directly behind it |
| 24 | 24 bytes that mark what it was made from; the reader does not look at them |
| 48 | length of the binding data, u32 |
| 52 | nought, u32 |

* **Hash**: the first 8 bytes, read big endian, of the BLAKE3 of the whole console container as the engine passes it (`created::hash`). Darner's
  `created-shaders.bin` and the names in `shaders/replace` use the same one. So a container out of `shaders.rpf` must be the same bytes, header
  and all, as the one the engine hands over.
* **Form**: 0 the program as it is, 2 one half of a joined pair (below): its code alone, without binding data; what it binds stands with form 0. 3 a plain form of a program that some drivers refuse as it is (below), also its code alone. 1, 16, 32, 48, 64 and 128 are in the ready file too (144 programs); the
  reader skips them, so they need not be made.
* **Code**: a DXIL container, shader model 6.6, with its digest set.

Measured, form 0: 1,172 vertex, 6,701 mesh, 8,546 pixel, 8,548 with the quad mask, 2,682 compute. Form 2: 66 mesh, 69 pixel, 69 with the quad mask.

## `render.pipelines`

`VICPSOS1`, then records behind their length: the format of Darner's `created-pipelines.bin` (`created.rs` has it in full). Measured: 99,168
pipelines, which name 19,104 programs; 3 of those are not in the ready pack.

## The binding data

`VSH5`, written out in `bindings.rs`. It is a later form of the entry of Darner's own shader cache (`VSH2`, `darner-gpu/src/shader_cache.rs`):
the same lists in the same order and the same numbers for the sources. The tool that made the pack descends from Darner's converter. What it has more:
constants (`b128..`, `rooted` with Darner), raw buffers (`t128..`), views and samplers in descriptor tables of space 2, the number of views that share
a table, two words behind, and a keyed digest of 32 bytes. The reader does not check the digest: we write noughts.

## The contract of a program

| register | what | Darner's converter |
|---|---|---|
| `b0, space0` | up to 64 words | the same |
| `s<n>, space0` | static samplers | the same |
| `b`, `t`, `u<root parameter>, space1` | the engine's root views | the same |
| `b128.., space1` | constants at an entry of a table | the same, by `with_rooted`; its `WHOLE_LIST` entry has no counterpart here |
| `t128.., space1` | raw buffers at an entry of a table | the same, by `with_tables` |
| `t`, `u`, `s, space2` | views and samplers in tables | the same, by `with_tables` |
| `t248..251, space1` | structures for rays | the same |
| `u248..251`, `u254, space1` | places in the pool, and the pool | the same |
| `t252`, `t253`, `t255, space1` | the tables' words, shifts, strides | the same |
| view heap | slots 0 .. 606,781 the engine's, 606,782 nothing, 606,783 the arena, raw | the same, with both limits set to fit |

A table's word is a slot, or with bit 31 a short address divided by 16: the same in both. With the flag at 1
the word also holds the view's shift, in bits 28 and 29, and nobody reads `t253` for it: Darner's programs ask for that where they read such words. Our
programs written by hand have flag 0.

## What stands in the root signature

After the planner of Hustler by CoinTosser (`darner-shader`, `emit/abi.rs`; what may be bound so is in `emit/lower/tables.rs`):

* **Who may**: a view, raw buffer, sampler or constant at a fixed place of a table, or of the sampler heap, that the program uses in one way only.
* **Who first**: the most uses for each root word. A use counts eight times as much for each loop around it, and by its kind and stage.
* **How much**: 64 root words for a compute program, 36 for a pixel program, 28 for a vertex or mesh program.
* **As what**: a raw buffer read only at offsets the code fixes is bound by its address (`t128..`); one read elsewhere is in a table, whose view bounds
  it. Views for which no table of their own is left share one. Samplers come last.
* **The rest** is looked up in the heap, as before.

Darner's own renderer does not ask for any of this.

What `bindings.rs` of `crates/darner-pack` bridges:

1. **Words with the same number and another meaning.** `0x10b` is the raw views' shifts here and the reflections' frame with Darner. How far a root view
   begins early (`0x103`) is nought here: the renderer binds the very address. `0x105..0x108` (which structure) becomes the structure's row. Darner's own
   effects (`0x10b..0x10f`: reflections, glass, screen effects) are nought, which is the game's own way.
2. **`EVERY_ENTRY`**: Darner's hand-written programs take all entries of a table as slots. The reader wants them named: they are those the game's
   program says it uses.
3. **Counters at `u252`**: only for Darner's log. The lines that count are left out when our HLSL is compiled for the pack.
4. **Memory by address (`t254`, `u253`)**: not served here. Only the translations of ray programs ask for it, and for all 52 of those there is one of
   ours, which binds what its code declares and nothing else.
   For a card that traces no rays (`nvidia-32-without-rays`) each of ours that traces, 64 of them, is compiled once more with `no_rays.hlsli` in front:
   every ray misses, no structure is bound, and the rest of what the program does stays.
5. **Which signature elements share a row**: the validator wants those of one register in the order of the elements, and one interpolation mode for all.
   95 and 6 programs of Darner's converter had it otherwise.

## Joined pairs

A mesh program of the PC hands on 32 rows and 32 KB at most. Fifty of the game's hand on more. Their form 0 hands on the position alone. For the pixel
programs behind them both halves are made with what the pixel program reads: a value nobody reads is left out, any other goes as far as its last
component that is read (`darner-shader`, `emit/handed.rs`).

* **Which belong together** needs no list of pipelines: the pixel program declares the very values its mesh program hands on. Measured: that finds
  all 85 pairs the 99,168 pipelines have, with 69 pixel programs and 116 forms where the pipelines need 66. So a first start makes the whole pack.
* **Their keys**: the ready pack's stand in a list (`joined.rs`). What they are a digest of could not be made out, so a pack made here numbers its
  forms: key `n` of a mesh program is its hash xor the first eight bytes, little endian, of the BLAKE3 of `n` as a word, from 0 on without a gap.
  The renderer looks for both.

## Programs written by hand

Measured: 68 programs of the ready pack were compiled from HLSL (they alone have no `STAT` part): 65 compute, 3 pixel. For all 65 compute programs
the source is ours, in `shaders/replace`. The 3 pixel programs (`64ea0f3428db6a24`, `43e24028d4a1faef`, `43fc2af1f70920f1`) have no source here: ours have to
come from the converter. `shaders/replace` has 28 more, which the ready pack has converted. All 93 are programs of the ready pack.
Our HLSL has no content of the game in it, so its compiled form may be handed out with the port; the player's PC needs no HLSL compiler.

## How it is made

`crates/darner-pack`, called by the first start (`apps/darner/src/native/programs.rs`) or by itself:
`make-pack <the game's folder> <render.pack> [--check] [--against <a pack>] [--before <a pack>]`. With `--raw` it makes `render.raw.pack` alone: the raw forms of four programs
of the reflections and twenty-one of the light for Ray Reconstruction (PC_RENDER.md), in a file of the same kind and under the same hashes.

Programs that are in none of the game's files, because a mod brings them, come one start later: the renderer writes down each it was asked for and does
not have (`render/met.rs`, `programs-wanted.bin` in the cache), and what is drawn or computed with it is left out in that session. The next start takes
them over into `render.more.bin` beside the packs and converts them within seconds into `render.more.pack`, which the renderer opens behind the other
(`Pack::with_more`): where both have a program, the game's own counts. One that cannot be converted is named in that start's log and stays out.

1. Every container out of the game's files (`darner-archive`).
2. Each through `darner-shader` with the renderer's heap (`set_view_heap_limit(999_999)`, `set_view_title_limit(606_782)`), constants at root views, no
   lists behind root views; a pixel program once more with the quad mask. Where `shaders/replace` has the program, our compiled code with the bindings of
   the translation.
3. Written as `VSH5`; then the joined pairs.
4. A program that fails is written down with its reason (`render.pack.missing.txt`) and left out; the rest goes on. Only a fault of the disk ends it.

What is made stays in the step's folder with a row for each program and a digest, so a stopped start goes on behind the last whole program.
The converter makes different programs for NVIDIA, AMD and others and for the most lanes of a wave, so a pack is for one kind of card
(`nvidia-32`, `amd-64-rdna2`, `amd-64-later`), and is made again when another is put in.
Cards that are neither NVIDIA's nor AMD's get pixel programs that name barycentrics only where they read them: Intel's Arc A series has none and refuses the
others, which was two pipelines in five. 468 of 8,616 pixel programs read them and are still refused there. (Not tried on such a card.)

## AMD's cards (`amd-64-rdna2`, `amd-64-later`)

With the packs named `amd-64` RX 6000 cards were lost within the first minutes, at addresses that belong to the heaps for views and hold nothing. AMD's compiler may
work out the address of a view from the number of a lane that does not run, and does so before the number is bounded. Since there are two words
for AMD's cards (`emit::set_radeon`, all of it Vodka's, see `NOTICE.md`), which has every pack for one made again:

* a pixel program reads a place that is the same for all its lanes of the first one, and bounds it after that (`views_of_the_first_lane`). It is the
  last thing done to a program, because the clean-up before it takes such reads away as needless;
* no lane asks its quad whether it goes on past a kill: on RX 6000 cards killed lanes leave there, on later ones all go on, and what the killed ones
  write is thrown away. On RX 6000 cards the neighbours of a killed lane so read textures at a wrong level: thin stepped lines above trees (issue 1303).
  `DARNER_KILLS_GO_ON=1` has all lanes go on there too, in a pack of its own word, `amd-64-rdna2-going-on`; on trial, since a wrong form of these
  programs costs AMD's driver the card;
* what the threads of a group hand each other through a view behind a barrier is coherent for the whole card;
* `3e28ebd6128bd351` says of its places that they differ between lanes, on RX 6000 cards.

Which of the two kinds a card is goes by its number (`darner_pack::is_rdna2`). NVIDIA's programs are the same as before, byte for byte.

## Constants at rows the driver does not know (NVIDIA, version 4)

NVIDIA's driver returns stale values for some constants that a pixel program of a mesh-shader pipeline reads from a root constant buffer at a row the
code names (`darner-shader`, `emit/shader.rs`, `USER_ZERO`): clothes in the colours of others, or changing them several times a second. The words
of `b0` have been read at the row plus a nought the renderer hands in since long; from version 4 on `b128..` are too, in the pixel programs that may
stand behind a mesh program. Those are found as the joined pairs are: by the values they take.

Measured on the list of 104,000 pipelines: the rule finds the pixel program of every one of its 35,580 mesh pipelines that has one. With the change in every
program that draws, 77,753 pipelines would have been the driver's to make again; so it is 19,520.

**A wait in a loop (version 4 too).** A group of 64 is one wave on the console and two of 32 here; the halves tell each other what they need through
group memory, with a wait of the whole group. Such a wait must not stand in a loop that lanes leave one after the other: those that left wait at the
next one behind the loop, and each half reads what the other put down for something else. `1f1fbd86759b3da2`, which looks for the tiles projected
decals lie in, had it in the loops that take one vertex buffer a round: where two meshes met in a tile, the tile lost its decals (squares of 8 x 8
pixels without blood or stains). `own_turns` in the converter finds these loops, and each half asks its own lanes; no other program of the game has
one. Nothing of it applies to Classic, which runs that program by hand.

**Reads outside a group's memory (version 4 too).** The console leaves a part of a program out when no lane has work there. Here the lanes without
work walk through it with the others, for they have to come to the waits behind it, and at a read of group memory their address is whatever their
register last held. What they read is thrown away, but where they read it is outside the group's memory, and what a card does then is not laid down
anywhere. The converter's own list (`by_hash/idle_lds_reads.rs`) sends such lanes to the first word instead; `IDLE_READS` in `darner-pack` has the 26
programs that were missing there. One of them, the hair's shadows with "Ray-traced local shadows" raised, is where a card stopped for good. That this
read was the cause has not been shown.

**One answer for both halves (version 5).** The console loads a number once for its wave of 64. Here each half loads it for itself, and if somebody
writes that memory in between, the two halves have two numbers. Where a branch asks for the number and the halves wait for each other behind it, one of
them then waits for good, and the card with it. The shadow mask builders are such programs: they walk the list of lights, which the game's processor
writes, into one of two places by turns. `emit::with_agreed_branches` has the lower half's answer count for both at these branches, for one exchange
more at each (7 to 10 a program); `AGREED` in `darner-pack` names the five builders. Cards with one wave of 64 do not cut a group in two and have
nothing of this. In the records of lost NVIDIA cards one of the five is by far the most frequent, but that the list was written just then has not been
shown.

**No rounds for a number of nothing.** `CS_DefragHeap_ProcessFreeRequests` puts freed places of the visibility heap together: as many rounds as the
count of its lists has bits, with a wait of the whole group in each. It takes that count from the frame's constants and does not look at it: of 0 the
lowest set bit is -1, and counting down from there takes 4,294,967,295 rounds, which no driver lets a card finish. With
`emit::with_first_bits_of_nothing` it is 0 for the two builds of the program (`ROUNDS` in `darner-pack`), which then has nothing to do. Another port's
card was reported to stop in this loop, on Linux; that the count was 0 there, or that ours ever stopped here, has not been shown.

**The light grid at sizes that are no multiple of 32 (version 5 for NVIDIA, 4 for the others).** The renderer asks a grid of tiles of 32 by 32 pixels which
lights reach glass and other see-through things. The outline of a light was placed by the picture's true size, and a tile's edges by the count of whole
tiles, so the two were apart by up to a tile toward the right and lower edge: at 1704 by 960 (2560 by 1440 with DLSS Quality) by three quarters of one
in width. A light missing from a tile it reaches is a dark triangle there. The edges go by the true size now (`by_hash/code.rs`, "Light grid").

**A lamp's shadow, written by one lane and read by all (version 7 for NVIDIA, 6 for the others).** The program that lights by the lamps
(`5cf00dc39042edaf`) has one lane write the place of a lamp's shadow into the group's memory, and all lanes read it there. Its group is one wave of a
PC's card, so no meeting stood between, and nothing else said that the lanes see what was written. A fence of the group's memory stands before the read
now (`emit::with_fenced_lds`), without a wait for the group: not every lane has to come by. That it went wrong on a card was never seen.

**The depth is tested first where only the loops' limit discards (the same version).** The converter ends a loop that goes on for too long, and a pixel
program then discards. That one discard kept the word from 674 programs that nothing but their colours comes of them, and with it the early test of the
depth. Now it does not count (`lean_writes_outputs_alone`). `stops.rs` of `darner-pack` names them, for those who have a pack already. What it gains is
not measured.

**Eight cells in a loop (version 8 for NVIDIA, 7 for the others).** The program that places the light probes (`39f0e9aeb156a61c`) asks in two places whether
one of the eight cells about a point is free. The title's compiler wrote that out for every way it can go: 320 of the program's 326 KiB. AMD's compiler
runs out of registers over it, and the whole program works out of memory: 3 ms a frame on an RX 6600. The converter puts a loop of 77 instructions in
either place (`by_hash/code.rs`, "Light probes"), with the same answer; a test walks through it for every way the eight can lie and be used.

**The clean-up on AMD's RX 6000 cards too (version 8 there).** NVIDIA's programs go through a clean-up stage of their own since version 2 (`emit::set_lean`,
`emit/bitcode/opt/lean.rs`); those of the RX 6000 kind do now too (`emit::set_tidy`), but for what else goes with it there: the slots looked up in the heap keep their bounds, our
own programs stay ours, mesh programs keep their groups, and nothing asks for the early depth test. Most of what it saves is the console's rule that 0 times
anything is 0, for which AMD's driver has no instruction from DXIL: two compares, an `or` and a select for each product. The stage writes `c ? false : true` as
a negation, and AMD's driver can take the wrong side of a branch on one: in `CS_ShadowTileClassify` (`9991e29feaa26e3e`) that put out the sun. So each branch is
put on the plain condition once more behind it (`clean_up_for`). Every program of these cards is made again for this version, and none is taken from a pack
from before 8 (`rdna2_anew` of `making.rs` in the app, which knows the old pack's number; `--before` of `make-pack` takes what it is given). From 8 on only what
has changed is made, as elsewhere. Later Radeons keep the programs they had: nobody has seen the shorter ones there yet. `DARNER_AMD_CLEAN_UP=1` makes them, in a pack of its
own word, `amd-64-later-cleaned`.

**Loops that end by their own end (version 8 for NVIDIA, 7 for the others).** The converter ends a loop that goes on for too long. In a compute program a
lane left the whole program for it, from the middle of the loop, and AMD's compiler kept the values of the whole program through the loop for that way
out: 3 KB a lane in the two programs that put the light of lamps into the air, 2 ms a frame on an RX 6600 in a room. A lane leaves by the loop's own end
now, where the loop has one behind which it only jumps back, and the loops around it end with it (`emit/leave.rs`). 1,310 programs come out otherwise;
`loops.rs` of `darner-pack` names them, for those who have a pack already.

**One way out of a loop (version 9 for AMD's RX 6000 cards).** The console's code leaves a loop from several places, with what it found in the same
registers. In ours each way out brings its own values to the join behind the loop, and AMD's compiler keeps registers for each of them through the
whole loop. More registers are fewer lanes on the card at once. So four programs (`WAYS` of `darner-pack`) stand in the pack a second time (`ONE_WAY`),
with all ways out of such a loop led to one block together with the way back (`emit/bitcode/opt/ways_out.rs`). The renderer takes that form, with the
bindings of the usual one, but not under Wine, whose compiler nobody has looked at with it, nor with `DARNER_ONE_WAY_OUT=0`; and where the driver
refuses it, the usual one. On an RX 6600 the program that puts the light together takes 24 to 28 % less time so, the one that evens out the screen
probes 23 %: 0.1 ms a frame in all. Thirteen more programs come out otherwise and gain no lanes, so they stay. `renewed/ways.rs` of the renderer runs
both forms over the same made-up things and compares every word. All else is taken from the pack before.

**What a new version costs.** `make` takes the pack of the version before (`--before`), and only what has changed is converted. Version 4 of the last
release was for NVIDIA's cards alone; the next one (5 there, 4 elsewhere) changes some sixty programs for everybody.

## Programs a driver refuses (NVIDIA, version 4)

Some older drivers refuse the 32 forms of the pass that gathers the light of lamps (`REFUSED` in `darner-pack`), on RTX 30 and 40 cards alone: 0x8007000E, which is Windows' word for
no memory, after a fifth of a second. In 69 starts with such a card and driver whose logs were looked at, 65 had exactly these 32 refused; in the others they were not asked for, as
far as can be told. RTX 50 cards with the same drivers take them, and so do newer drivers. The same drivers take the programs from Darner's classic way, whose converter does not
run the clean-up that the pack's programs get (`emit::set_lean`). Which of its steps it is was not found out: no such card was at hand.

So the pack has these programs twice: as they are, and as form 3 without that clean-up (`emit::without_lean`), with the same bindings. The renderer takes the second when the driver
refuses the first (PC_RENDER.md, "When the driver's compiler crashes").

## What was measured (2026-12-23, for `nvidia-32`)

From the game's files alone: 25,985 different containers, of which 25,728 are programs the renderer can have.

* Every one of the ready pack's 27,649 usual programs is there, and as many again that no pipeline seen so far uses: 37,795 in all, with 315 halves
  of pairs. 1.28 GB. The Windows SDK's validator takes every one.
* 257 containers are not made. None of them is in the ready pack or in a pipeline of the list: most are of stages the renderer does not have or hold no
  program; some are ray programs that read the game's memory by address and of which there is no version of ours.
* The renderer's reader reads all of them, every register they declare is in their root signatures, and nothing is in those that no program declares.
  All 99,168 pipelines of the list get a signature (`HUSTLER_TEST_PACK`, `HUSTLER_TEST_LIST` and the ignored tests of `darner-pc`).
* Windows' software device makes the pipelines of all 2,454 sets with a vertex program. It refuses 1,310 of 2,682 compute programs, and as many (1,311)
  of the ready pack: it has no waves of 32 and traces no rays.

## Longer than the ready ones (2026-12-23)

Counted in the disassembly of 60 programs of each kind, chosen at random, ready and ours (made by version 1 of the step): g-buffer pixel programs
3,292 and 4,919 instructions, other pixel programs 2,367 and 3,403, mesh 1,954 and 2,580, vertex 610 and 766, compute without our own HLSL 5,472 and
8,666. What a g-buffer program had more:

* the console's rule that 0 times anything is 0, as two compares, an `or` and a select: 198 products against 0.3. `DARNER_CLASS_CONE` takes it off
  where no test of a float's class reads the product. It was off by default. Version 2 has it on for NVIDIA (`emit::set_lean`);
* the bound of a raw read's address, four instructions for each of some 95 reads: from version 2 on the reads of one view share it, with two each
  (`share_address_bounds`: the same address as long as a view begins less than 2 GiB early, which the short addresses here see to);
* views looked up in the heap (37 handles against 19) with the reads of the tables' words before them. They stand in the root signature now, as above;
  the binding data names the same places as the ready pack's in 99.9 of 100 pixel programs, all vertex and mesh programs and 98.7 of 100 compute
  programs. For NVIDIA the slots looked up have no bound, which the ready pack has not either (none in 800 of its programs).

After that, 200 programs of each kind chosen at random; the pack of the step before had the clean-up stage and the views in the heap:

| | instructions: ready, before, now | heap handles: ready, before, now |
|---|---|---|
| g-buffer pixel | 3,490 / 3,836 / 3,517 | 18.9 / 37.9 / 17.3 |
| other pixel | 2,016 / 2,245 / 2,041 | 9.0 / 25.2 / 8.7 |
| vertex | 1,205 / 1,340 / 1,306 | 9.2 / 10.2 / 8.9 |
| mesh, now also in groups of 32 threads | 1,550 / 1,861 / 1,774 | 12.0 / 15.8 / 12.0 |
| compute | 7,591 / 8,650 / 8,095 | 23.6 / 69.5 / 20.2 |

Not measured: what each is worth on the card, and whether the first shows as bright or black dots (an infinity read from memory is not seen).

Not known without a run of the game: whether the picture is right, and what the views in the root signature are worth on the card.

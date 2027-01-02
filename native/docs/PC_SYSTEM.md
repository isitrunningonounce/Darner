# The game's side of the system on a PC

The renderer (`docs/PC_RENDER.md`) replaced what the game asks of the graphics card. This is about everything else it asked of the console:
how it is started, memory, files, saves, the player, work in the background, sound, input. It is a PC program: Windows starts the
game's own exe, what Windows has is asked of Windows, and what only a console has is code of ours (`crates/darner-pc/src/system/`,
`crates/darner-input`, `crates/darner-sound`). Nothing of the layer that ran the game before is compiled any more.

Nothing here translates calls. A console function that has a meaning on a PC is replaced by a PC function that does it; one that has none
goes away where the game calls it.

## The program

`darner-native pc-program <the game's exe> <out> [<the version's name>]` (`system/program.rs`) writes a copy of the exe with two sections added at its end.
No byte of the game's code moves.

- `.pcdata`: what our library needs of the original (its hash, its headers' values), what this version is called, a new import table, exports. The name
  is there so that no two versions have the same file: what is new in one is in our library, and launchers tell programs apart by their files.
- `.pctext`: one jump, to our beginning.

The new import table begins with our library (`darner_native.dll`, function `darner_start`) and goes on with every function of the original's
that this Windows has: 437 of 587, asked of Windows when the program is made. Their addresses go straight into the game's own slots, before
any code of the game's runs. That matters: Windows calls the program's thread callbacks for every new thread, ours included, and they call
plain functions of the C library.

Three things that are easy to get wrong:

- Windows passes over a library whose first address slot is empty. Our own row's slot therefore holds the name's address in the file.
- The name of a library has to lie in a section of the file like any other text; ours are written into `.pcdata`.
- Libraries whose names Windows knows but that mean something else on the console (`ws2_32`, `winhttp`, `gameinput`) are never asked of Windows:
  the game stays off the network.

Windows starts it; our library sets everything up on the program's first thread and jumps to the game's own beginning. The process *is* the
game's program, so its thread-local storage, its exception tables and its handle are the real ones: 53,246 rewritten reads of the thread's
storage, which mapping the exe like a library needed, are gone.

The program needs beside it: `darner_native.dll` (`apps/game`) and `render.pack` with its list `render.pipelines` (PC_RENDER.md). The game's folder is
the program's own or `DARNER_GAME_DIR`.

## The start

`src/start.rs`, from Windows' first call to the engine's own beginning, about two seconds, all of it on the program's first thread:

Before it, `darner.exe` writes the monitor's size into the settings of a player who never chose one, if it is smaller than the game's own 3840x2160 (once, as before a classic start).

1. A game that begins anew waits for the one before it to be gone.
2. The program says which original it was made from. Another build ends here.
3. Folders: the game's, the player's (`<data>/7952987A/`: `saves`, `storage`, `temp`, `settings.ini`, `crashes.log`), and what can be made again
   (`<cache>/`: `pipelines`, `dstorage`, `images`). In `crashes.log` a crash is written down in two steps: what and where it is first, then the
   stack and what the registers point at, so a second fault meanwhile loses only the rest. A process has one filter for crashes nobody handled, and
   a library that sets its own takes our place: it is taken back whenever the status lines are written, and the log names the library. The program's own log has the same report behind its line `the game ends here: …`, and says why if `crashes.log` could not be written; that line comes with the reason where the engine stops itself for one that is
   known (`system/ending.rs`); after an end at the start, `darner.exe` says the same. What can be made again leaves the last 4 GiB of its disk alone: they are the saves'.
   (The process that only compiles pipelines goes no further than this: PC_RENDER.md, "Pipelines before play".)
4. Nobody else plays with the same saves (`system/alone.rs`): two would write over each other's. A file in the player's folder is held open that nobody can
   open meanwhile. If another game has it, that one's window comes to the front and this one ends; if it is just about to end, it is waited for.
5. Mods (`src/mods.rs`): others change the program as it is, before us. The `mods` folders are those `darner.exe` reads (above it, beside it, in `%LOCALAPPDATA%`), then the one beside this program; a mod's loader beside `darner.exe` that goes by the name of one of Windows' libraries (`winmm.dll`, `xinput1_4.dll`) comes first, unless one of that name lies beside this program. (`darner.exe` itself takes none of them: it asks Windows for the libraries in Windows' own folder, `/DEPENDENTLOADFLAG:0x800`. A mod's `dxgi.dll` there stopped the start before.) `DARNER_NO_MODS=1`: no folder is read. Mods know the build by the size, the number of sections and the date in the headers in memory, or by the size in Windows' list of modules; the program made is larger than the original by its two sections, so the original's numbers are written to both first (`system/program.rs`, `shows_the_original`). The program's file stays as it is: a mod that reads that one finds ours. While they load they read `darner.exe`'s folder as the program's, and it is the current folder from then on.
6. The settings, for the next steps ask for them.
7. The engine's recording threads: that step aims the engine's instructions at larger arrays, so it comes before everything that copies instructions.
8. The card and its device; the size the game draws in; the sound; the changes in the engine; the settings' hook; the renderer.
9. The system: its services, memory, files, and the last free places of what the program asks others for. One that nobody fills ends the start by name.
10. Input; it leaves the game alone while our menu is open, and never else: whoever watches a test can take over at any time.

Whatever goes wrong is said in the log, and in a window if there is nobody to read one. What tests ask for (`DARNER_SCENE`, `DARNER_PC_CENSUS`) comes in
between and does nothing otherwise.

## Settings

`src/settings/`. One file, `settings.ini` beside the saves, with the keys and meanings it has always had, so other programs that share the saves
read it too: a key we do not know is said in the log and left as it is, and a change replaces one line. Darner's file is read as it stands: options have its
names (former ones are read and written again under those), and what only Darner has something for stays without a warning. `resolution` counts from the next start on. An editor may write it in any of the usual ways.
Whoever has it open just then is waited for, up to three seconds; if it cannot be read at the start, the panel says so.

When the world is there for the first time the log has a line with every option that is not left as usual, the menu's too, of those the bug bundle
has (no folders and no names), but for the controllers' and those of our panels' looks: a picture that is blurred or flickers cannot be judged without them. What is changed later has a line of its own.

Most options are fields of the engine's own settings, for which the console's version has no menu. They go into every block of settings the engine is
about to make current, the first one included. Some are ours: `frame_rate`, the engine's own too, also sets how long a frame takes from then on (`render/frames.rs`), `display_mode` the
window, `texture_detail`, `sharper_textures`, `first_person` (F7), the people and cars in the streets, `reflex`, `hdr` (from the next start), frame generation, and the four effects of the screen that the engine has no setting
for. The log names those that are set and that this program has nothing for yet.

**While the game runs** the player changes them in the menu (F1 or F10, `src/panels/`). Ours change by themselves. For the engine's own, the function its
keeper of settings is asked by once a frame, whether there is anything to do (+0x4F6C90), gets a step before it: a copy of what is current with the
new values in it goes to the keeper's own function for that, the way the console's menus would do it, and it makes them current when it is time. It is
given one change at a time: while a former one still waits, the next one does too.

**Sharper textures** (`sharper_textures`, `engine/finer.rs`, off unless the player turns it on). The engine loads the levels of a texture by how large the
thing is in the picture as it draws it, which under an upscaler is smaller than the screen, while its samplers read finer levels then: those are not
there. It has a scale for that and takes 1 for it at every quality of its streaming. On, that 1 is how much wider the screen is than what is drawn, at most 2
(one level). And from 28 m/s on the engine holds back every texture that would get finer; on, that comparison reads a speed nobody reaches. Both are one
instruction each that reads a number of ours. It has not been measured in the game yet: what it costs in memory and reads is to be seen there.

**The effects** (`engine/effects.rs`) are left out at their source, so that no work is done for them and no program of the game's is another one:

| | |
|---|---|
| dark edges | after the engine has worked out the colours and strengths of the darkening towards the top and the bottom of the picture (+0x25F2A60), they are white and nought |
| vignette | the same for the darkening of the corners (+0x67E110), except the one while aiming, which has an option of its own |
| edges and overlay by a part (`darkening_strength`) | the colours go so far towards white, and the strengths of the edges and of the overlay are multiplied; it has the say over their own two options |
| overlay | how much there is of the texture the composite lays over the picture (+0x1FB4190) is nought, and its program skips it |
| lens flare | every frame, where the engine goes through what changes its picture (+0x494DCB), it is handed its own set of numbers without flares |
| heat haze | the engine asks itself whether a frame has any (+0xAA1290): it has none, and the engine skips that part |
| depth of field | the object that has it knows a way to be off; it is that at the beginning of every frame |

## What is changed in the engine

`src/engine/`, apart from the functions that reached for the console. Each change compares the bytes it replaces.

| | |
|---|---|
| `threads` | eight recording threads instead of five |
| `jobs` | workers look a moment longer for the next job before they sleep (below) |
| `ranges`, `tables` | two races between recording threads that a PC's speed brings out |
| `textures` | streaming of textures names files and levels instead of memory |
| `small` | the upscaler there is only on the console; a limit on how far the camera turns in a frame; how far reflected light reaches at the finest quality; the limit on how far apart the light's probes are, which the engine overwrote (after "ultra" every other quality was dark, dotted and slow); probes twice as far apart at "ultra" in pictures so large that a ray's 16 bits cannot name them all (above 2560x1440 the lower part had no light but that of lamps); the dark edges when aiming |
| `requests` | a crash (`+0x1EC8C3D`, reading at 0x28): a request of an object that is emptied while the engine works on it is left alone |
| `cutscene_question` | a crash (`+0x1d7b3b0`): whether a cutscene plays, asked by a mod while the world loads, is answered with no |
| `shared_shader` | a crash (`+0x5387667`): a shader that a frame on its way still draws with stays when a setting has the engine make its pictures anew |
| `event_room` | with 32 groups of jobs waited for at once the engine lost eight of its 40 events and gave out one that does not exist (`+0x55d43ac`) |
| `budget` | room for the back buffers of this output |
| `rain_range` | the ground's fog jumped in the rain |
| `first_person`, `view_angle`, `crowds`, `effects` | what the player's settings ask for |
| `weather`, `rain` | only when asked for |

## The trainer

`src/trainer/` is Darner's: what F1's Trainer tab does (`rows.rs` is what the menu shows and calls), by the engine's own script functions, called after its script update (`src/scripthook.rs`). Each function is checked by the hash its handler names before the start; one that does not match is never called, and without the player's all are off. `trainer.ini` beside `settings.ini` keeps the switches, the keys and "Don't tempt me". Time, weather, wind, rain, waves and the sea's level are among its rows. Bound keys and noclip's steering are taken out of the frame's input before the game sees it (`darner-input`'s `flight.rs`).

## The census

`DARNER_PC_CENSUS=<file>` (`system/census.rs`) counts every call through every import slot and every request for a service, with who asked, a line
each ten seconds. Of a tour through the city (seven minutes):

| | |
|---|---|
| Places called at all | 659 |
| Services called | 65 of 161, and 40 of those only by the online service's library |
| Decoder and reverb commands | 8,600 and 467 a second |
| Pages mapped | 53,276, all at the start |
| Files opened / read | 81 / 107,368 at the start, 4 reads a second later |
| Clock asked | 593,000 times a second |

## The services

The game reaches the console's services through 161 small functions of its own. Each asked a helper for an object by two identifiers and
called one of its methods. Eighty-odd are replaced at their first instruction by ours (`system/services.rs` has the table: where, how each
begins, what stands in its place). So no object of the console's exists any more, and no library is looked for.
Where another program's hook (a mod's, an overlay's) is at one of them already, ours goes over it, and the log says so. Only the photo service
is left to whoever was there first. The same goes for the functions for files, streams and memory.

The helper itself is replaced by one that finds nothing. A function that is not in the table then answers "not implemented" (or no, or nothing),
which the game handles everywhere, and the log says once who asked:

    the game asks for a service there is none of: +55dce7c, asked at +5a75f9e

**The online service's library is part of the exe** (+0x55EA000 to +0x5640000, with its own HTTP client). It is begun by one call (+0x55EA1B0), whose
answer the game does not look at. That call does nothing here. Everything else in the library checks whether it was begun and says that it was not;
the game takes that as "no service". With it go the calls that made up more than half of the services' traffic.

### Tasks

`system/tasks.rs`. The game has queues of callbacks with two ports, one for work and one for telling that it is done. A port's callbacks run when
asked for, on the Windows pool, on the pool one after another, or at once.

For work it does not wait for the game hands in a block of 0x38 bytes: queue, context, callback, and room for us, where the answer and the size
of the outcome stand. **The game frees the block in the callback, or as soon as it reads an answer other than "pending".** Hence:

- what is needed of the block later is copied when the work begins;
- the answer is written last, and whoever waits is woken by the address alone (`WaitOnAddress`);
- work that is called off before it began never looks at the block again.

A callback handed in is always run, also by a queue that has ended: a block is only freed by its own.

### The player

`system/user.rs`. One, signed in from the start, grown up, allowed everything a player may do; no token, because there is no service that
would want one. **Their number must stay 0009000000000001: the saves are filed under it.**

### Saves

`system/saves.rs`. The files are those the saves always had, so either way of starting reads the other's:

    <data>/7952987A/saves/0009000000000001/<configuration>/<slot>~<hash of its name>/v<n>/
        manifest   the slot's name, the name to show, the parts' names, each behind its length
        blobs      how many parts
        0, 1, …    the parts, by name

- A change is written into `v<n+1>.new`, flushed, and renamed: a version is there whole or not at all. What the change leaves alone is linked.
- Reading takes the newest version that is whole and removes nothing. If there are versions and none is whole, that is an error, not an empty slot. The
  next save into it puts them out of the way (`v<n>.broken`, or `v<n>.broken-2` and so on if there is one; nobody deletes them, and no version of the game looks at them) and begins anew.
  A save that is refused (too large, no room) leaves them where they are.
- Once the new version is in its place and has been looked at, the ones before it go, but for two: the last one, and the one there was when the game
  started. If a whole evening's saves turn out to be of no use, those of the evening before are still there.
- **What somebody else has open** just then is waited for, up to five seconds for one thing the game asks (`system/patience.rs`): a virus scanner or a
  backup looks into every file that is a moment old, and Windows renames no folder as long as anybody has a file of it open.
- **A slot Windows keeps from being read**, all of it or a part, is an error at first and not an empty slot, or the next automatic save would go over it.
  But the game asks for the list of slots before all it does with saves, and reads a part of each; so only the first time: from then on the slot is left
  out until all of it can be read, the others can be played, and nothing is written to one whose names cannot be read.
- A file that leads elsewhere is no save's. One that OneDrive looks after is marked as well, but it is itself.
- Everybody who touches the saves waits for those who asked before, updates under way included.
- 256 MiB in all, 16 MiB in one update.
- When the game ends, updates handed in have eight seconds to get to disk. (It takes some hundredths of a second.)

### The game and its machine

`system/title.rs`. The game's number; the names of the machine (the game picks its settings by them); the screen's high range; the folder for other
files, a real path; no network; the game as a package that is there whole; the add-ons the player says they own (`DARNER_OWNED`), and no
others.

## Memory

`system/memory.rs`, `system/pieces.rs`, `system/streamed.rs`, `system/imports.rs`. The console gives a program pages of four kinds and lets it say which of them show the
same memory. Here all of it is ordinary memory from Windows, and the renderer lays the card's view over it where a draw needs one
(PC_RENDER.md, "Space").

| What | On the console | Here |
|---|---|---|
| The engine's own heaps | one range each | the same, each one piece for the card |
| The heap both processors use | one range, mapped piece by piece | a range of our own, given a piece of 16 MiB wherever the engine's allocator hands something out for the first time |
| The engine's pools of objects | the smaller console: 220 MiB of pages shared by all, put behind whatever part is in use | each has memory of its own, with either console's settings (as on the larger one), and the heaps they are in are as large as there |
| Render targets | aliased pages | the engine's pool with a table of our own, 3 GiB of pages that are only numbers (the engine stops where a frame needs more: 2406 MiB at 3840x2160 with every option at its most); the pictures themselves are the renderer's |
| The frames' data | written combined | the first 120 MiB on the card, the rest ordinary memory with a copy (PC_RENDER.md) |
| Streamed resources | a pool of 64 KiB pages, mapped twice | `streamed.rs` |
| `XMemAlloc` and its like | the console's library | the engine's own heap; what it wants below that, whole pages of 64 KiB, are pieces |

**Memory the card is shown where it lies.** The card writes results the processor reads, and reads what the processor writes with no window around it, in
the middle of the engine's heaps. The renderer opens that memory for it (`Space::show`). Windows can open memory by its address: then it reads the first
byte of every page and writes it back. That is not one step, and what another thread wrote to that byte in between is lost: with twelve threads counting
in the first words of 4096 pages, about 140 of the counts for each time. The engine's heap for small blocks has its books there, one word at every 16 KiB with
the first free block and how many there are. When it lost a step of them, two threads got the same block, and the game crashed some milliseconds later, wherever that
hurt first; that was one start in ten, or in three on a bad day. The other way is by the handle of a section, whose bytes nobody touches; but Windows
(11, build 26300) keeps such a section for good, whatever is closed, even when the process is gone. Every start of the game cost the PC 2 GB until its own next
start: after some 40 of them nothing was left to promise to anybody. (`nothing_stays_behind_when_the_program_ends` sees to that: it starts itself and looks.)

So a piece is opened by its address *when it is new* (`system/pieces.rs`): nobody has it yet, there is nothing in it to lose. It is let go again at once
(`Evict`), and comes into the card's reach as a whole when somebody first wants to see it there (`MakeResident`, which touches nothing). Bytes of two
pieces cannot be opened as one. So no block of the shared heap may cross from one into the next: the engine's allocator can see to that, it does it for
pages of the card's elsewhere.
Memory that came from somewhere else is still opened by its address, no more of it than somebody asks for; the log counts those, and there are none.

**Streamed resources.** The engine asks for a resource's chunks all at once and gives them back when it likes, in pieces if it likes: a chunk
of 64 KiB may come back as 13 parts of 4 KiB and later 3 more. So the pool counts parts, not chunks. What is under 61,442 bytes shares a page with others
of its side (processor or card), everything else gets pages of its own in blocks of a power of two. 256 MiB of what came back stays filled with
what was in it, for it is often asked for again. What came back last goes last, also if it
had come back before and was used again in between.

- The renderer hears of memory that goes back **before** anybody else can get it (`render::memory_goes`).
- A place a read is still going to rests until the read has landed (`reads::into`).
- When nothing is left the engine asks again next frame. After 16 refusals in a row we wait up to a millisecond for something to come back.

How much the engine aims for (its *budget*) is the console's. A card with less than 10 GiB, or a figure of the player's, lowers it by the same ratio
for every category. The ten categories together are 1446 MiB on the smaller console (of a pool of 3977), 1029 of them for textures. Of those the engine
keeps 200 back. With a third of an 8 GiB card that was 490 MiB instead of 829, and roads and signs were blurry there with a gigabyte of the card free.
(The engine also has code that makes all textures smaller while they are over the rest, down to half in both directions, title+0x5497190. It does nothing
here: a byte switches it on, title+0x7129388, which is nought and which nobody sets. In ten runs, twenty hours, their size was always the whole.
`DARNER_PC_TEXTURES_SHRINK=1`, a test and not seen in the game yet, sets it while the card has more than Windows gives it, until 512 MiB are free again. A
player's card of 10 GB had 1750 MiB of textures in place of 996 after a drive, a gigabyte moved out by Windows, and frames that took a third longer.)

So a third of the card is only where it begins (`system/aim.rs`). Once a second, while the card has 128 MiB left before it is near its limit (a tenth of
it, 512 MiB at the least; textures that only stay for later count as room) and the PC has 2 GiB of memory left, a category that is at its budget gets a
sixteenth of the way to the console's. When the card is over that line all of them give back twice as much, down to where they began. A figure of the
player's stays as it is. The log's line about streamed memory says what the textures have of their budget and how large the engine makes them.

## Memory goes back

`system/trim.rs`, from Darner's RAM trim. When the PC has less than a tenth of its memory free (3 to 8 GB), what the graphics driver has mapped of its
files with programs leaves the game's working set, 4 MiB at a time. `DARNER_RAM_TRIM`: `driver-cache` (this), `soft` (other files that are only read as
well, and also when the game has two fifths of the PC's memory, 6 to 20 GB), `whole` (everything at once, at most every 30 s), `off`. Nothing goes while a
pipeline is wanted or the driver's threads work, nor for 60 s after that (10 s for other files when memory is short). The log says "memory went back".

For 5.1 the engine asks Windows for loudspeakers at the sides. Where the set's rear pair is at the back (channel mask 0x3F), `darner-sound/src/backs.rs`
hands them over as the back; Windows would spread them over the front as well. `DARNER_SOUND_BACKS=0` leaves them as they are.
`DARNER_SOUND_LAYOUT=stereo` (or `5.1`) says which the engine is to mix, whatever Windows says: for speakers Windows counts that are not there.

`DARNER_AUDIO_HEAP_LOCK=1` holds the block with the sounds' waves in memory (`darner-sound/src/memory.rs`).

## Files

`system/files.rs`, `reads.rs`, `streams.rs`, `store.rs`. The console had a chip that read, unpacked and put in place, and a service to give it orders.
The engine has one object for that (its "device" for the game's files) and calls it through its functions only. Those functions are ours, so the service is
never asked for.

- **Paths** all go through one function of the engine's. The game knows two drives: `g:` is its folder, `t:` the folder for what it needs for a while.
  The player's own drives may have the same letters, and Darner's data may be on one: `storage` (the game's photos and settings) is where the game was
  told, on any drive. The phone's camera lists that folder first and says "Your game hasn't saved properly" if it cannot: it is made when it went, and
  the log says why when that does not help ("the game's own folder ... could not be listed").
- **Files** stay open once opened. Any number of threads read one at once, each at its own place and with a handle of its own that is not opened for
  overlapped reads: the reading thread itself waits for the drive. Windows leaves an overlapped read of bytes it has not got in memory to a few threads
  of its own, and those get no turn while the game keeps the processor busy: a read took 1.1 ms then instead of 0.2 (i5-12400F, NVMe). Every read has
  ended when Windows answers, so a mod can change what was read (`mods/file_reads.rs`); with one there the unpacked textures below are neither kept
  nor used.
- **A packed file** (`RDS5`) is a table and blocks. A word of the table says where a block lies, how it is packed, and which bytes of the
  whole it has: not at all, as zlib, or as a texture packed the console's own way, by format. A packed block can only be had whole, and
  the engine never asks for less.
- **Streams**: the engine puts reads into one, hands them in, and asks now and then whether they are done. Handing in is one list appended to another.
- **Threads**: a quarter of the processor's, 2 to 6. A read has one of three degrees of urgency; the more urgent pays less of what it costs
  (1 : 4 : 16), and whoever has paid least is next. So music does not wait for scenery, and scenery is never forgotten.
  As many helpers join in while four reads or more wait for each of those threads: most of a read's time goes by waiting for the drive, and on a
  processor with few threads all of ours did that while hundreds of reads waited.
  When more reads wait than there are threads, a thread also takes those that lie right behind its own in the file, up to 256 KB, and has all of them with
  one read of the drive: the engine asks for most things in pieces of 64 KB unpacked, one behind the other, and a drive that is behind answers so many reads
  a second, large or small. Eight threads got 412 MB/s from a fast drive piece by piece and 580 with three pieces to a read, two threads 178 and 300. If
  that read fails or a piece is damaged, each is read by itself. (Not where a mod changes what is read, and not the textures kept unpacked.)
  All of them stand beside the game's threads (above normal) while they read, or a full processor would not let them go on when the drive has answered,
  and behind them while they unpack, the helpers behind everybody unless the read is urgent. Helpers take urgent reads too: the engine marks nearly all of its reads so.
  So in play nearly all of them unpack at normal rank. `DARNER_PC_UNPACK_AT_ONCE=<n>` (a test, off) lets only so many unpack at once; one that has waited
  50 ms for its turn goes all the same.
- **What fails** because the file cannot be read just then (a drive wakes up, a cable was touched, Windows has no memory for the read) is tried again
  for two seconds, and for ten if the drive has gone. A handle to a drive that went stays dead though the drive is back, so the file is opened anew
  meanwhile, if it is still the same one. Bytes that make no sense are read once more, and
  then from the drive itself, past Windows' copy in memory, which may be what went bad. Then it is said with file and place, and its bytes are
  nought. Whoever waits goes on. If they make no sense or the file ends before them, and it is one of the game's archives, the player is told once which
  file is damaged (40 seconds over the picture): the engine may wait for what was in it for good, and only show black.
- **A read into a texture** goes to the renderer's memory for it (`render::landing`), which hears when it is there (`render::landed`).

### Textures kept unpacked

Unpacking a texture takes longer than reading it. `<cache>/dstorage/data.bin` and `index.bin` keep them as they are once unpacked, by file (name, size,
time), place and format; both files begin with a sum over the unpacking code, and another sum empties them. The layout is that of the versions
before, so their folders are still good. Data goes first and the entry behind it, each with a sum: a run that ends in the middle costs at most what it
was writing. At most 20 GB (`DARNER_DSTORAGE_CACHE_GB`; 0 = none).

## The window

`system/window.rs`. The engine makes one window and asks for its messages once a frame, on the same thread. The window is made here: over the whole
screen it is on, or an ordinary one with an edge; Alt+Enter changes that, and it follows to another screen, or to another size of its own, also if that
changed while it was minimised. A wish to close it ends the game. Keys and the mouse go to the input side first.

The player's input method (Chinese, Japanese, Korean) is off in it while the game has the keys: with it every letter comes as "in the making" and not as its
key. It is on while a box of the menu takes text (F1's search, a row that needs words), and what it has finished goes there.

Another thread of the engine's ends the game when the first one has not come by for half a minute. Windows holds that thread for as long as a menu of the
window is open or somebody holds its title or an edge. So none of the ways to such a menu opens one, and while the window is moved a timer says for the
thread that it goes on.

Its title bar is as dark as Windows' own, or as `dark_title` says; the screen stays on while the game runs unless `keep_awake` is off (`system/comfort.rs`).
Its icon is made from the pictures in the game's folder (`system/icon.rs`).

Before the game's window there may be a small one, while graphics programs are compiled (PC_RENDER.md, "Pipelines before play"). It stays until the game's
is in front.

## The player's things

`src/player/`, for the menu's rows. **Profiles**: `profiles.txt` in the player's folder lists them; the first has its saves where they always were, each
other one in `profiles/<id>`. `DARNER_PROFILE` names the one that plays; with more than one, `darner.exe` asks before it starts this program and sets it (`profile_pick.rs`). Settings are everybody's. **Saves to share**: a zip in `Saves` beside the game's
program, or one put there; it waits in `import-pending` and is put in place at the next start, before the game asks for saves. What it replaces is zipped
first, nothing that is there is written over, and if a step fails everything is as it was. (Windows gives no folder another name while anybody has a
file in it open, as a virus scanner has new ones for a moment: each step waits up to three seconds for that.) A notice over the picture says how it
went. The game's own settings are in no such zip. A save another player shared can wait for a profile of its own instead, `p999` ("Community"), which is
made for the first one and starts next with the game's settings of who played: the player's own save stays as it is. **Logs**: the
logs, `settings.ini`, `crashes.log` and `bindings.ini` in a new zip in Darner's `logs`, without the player's name in paths, and this PC's own list of pipelines
(`created.bin`: hashes and states of those no list had, no code; what a player waited for in play can be added to the list we carry).

**Bug bundle** (`src/bug_bundle.rs`): Ctrl+F12 or the row under Folders writes `darner-bug-bundle-<date>.zip` beside the log zip: the picture
(`render/bundle.rs`), a summary, a scene that goes back to the spot, and what the log zip takes, with the account and
computer name masked. A thread of its own waits for the card and writes it; the game does not wait. At most 45 MiB. The
upscaler's inputs and output of the same frame lie in a second zip, `…-upscaler.zip`, of up to 160 MiB. Behind the logs, `frame/`
has the list and the contact sheet (`render/listing.rs`, `render/sheet.rs`) of one of the next frames; without them a note says why.

What would replace or delete something says so and does nothing until it is called again with a yes.

## The end

`system/ending.rs`. However the game ends, three things happen in this order: the engine is told that it is put aside (it has a routine for that,
which gets a second), saves on their way go to disk (eight seconds at the most), gamepads stop shaking. Then the process goes at once, with all threads as they
are. Nothing is taken down, for everything runs until the last moment. A game that begins anew starts the same program with the new arguments.
The player can have it begin again as it is, or with another profile (`system::again`).

If the card stops answering, what is known of it is written down and the game ends (`render/crash.rs`). The game's own reporter of crashes would send
them away; it is kept and never called.

A crash is written down first; then the same is done as far as it goes, by a thread of its own that is waited for four seconds: whoever crashed may hold
what the others need. When the game has made no progress for half a minute, a thread of the engine's ends it by a crash on purpose (it writes to address
nought at `+0x23CF683`, or without that routine at `+0x2215C35` or `+0x2215DA9`). Of such a crash the log says how far the card has come with what each
queue was given, and where every thread is, a line to each stack (`darner_loader::dump_stacks`).

A thread that crashes while it sets a pipeline in a list has the log name it: its programs, how long ago it was made, and how long ago some list first had
it (`render::being_set`). NVIDIA's driver has crashed there now and then, with a pipeline that was in use already.

## Threads

`system/threads.rs`. The engine lays its threads out for fourteen processors of the console. Here Windows says where they run; only their importance is
passed on, a little lower where there are few processors, and never below "below normal": what asks for "idle", as the thread that loads the streamed
world does, would wait for seconds behind other programs and the driver's compiler (`DARNER_TITLE_PRIORITIES=0`: as it asks; `=normal`: at normal, a test for a world that comes late with all processors busy). What the engine's arithmetic counts on is kept on every thread: numbers next to nothing are
nothing. The process asks for waits as short as a millisecond, for its own pixels, and for full speed behind other windows. With `record_side` the
engine's threads that record and send the drawing are as important as those of its jobs.

`system/behind.rs`, only with `DARNER_THREAD_WAITS=1` (running, it cost frame generation by our own pacing 6 % on four cores). How long those behind the others wait for a processor: a thread of ours stands as high as they do, wants to run every 20 ms, and the
log's `system:` line says how late it did (`threads behind the others ran ...`) and what the program had of the processors meanwhile. If it is late by
tens of milliseconds while no read is, the world comes late for want of a processor.

`system/cores.rs`. A processor may be made of pieces with a cache each (a Ryzen 9's two chiplets), and Windows spreads the threads over all of them. The
menu's row `cores` (`DARNER_CORES=ccd`; `free`, the default: Windows decides) keeps the process to one piece, that with the largest cache, the first where they are
alike: a wish with `SetProcessDefaultCpuSets`, not a mask, taken back at once when the row is off. The threads that make pipelines and read files are
excepted. It is offered where two pieces have six cores or more. Nothing of the kind happens by itself: on processors of the same kind some players
had fewer long frames with it, others more.

## The network

`system/network.rs`. None. What the game would send are reports about crashes and about how it is played. Sockets, connections and requests answer with an
error; names are answered only as far as this computer knows them by itself.

### Playing together

`online/mod.rs`, `online/menu.rs`, `scripthook.rs`. The one thing of ours that goes out: Darner's multiplayer (`crates/darner-coop`, `darner-mp`,
`darner-mp-relay` of the repository this workspace lies in: Menyoo DX12 v4.3.2's engine by joeplenty, MIT). Its sockets are its own, not the game's.

- Off until the player hosts, joins or asks for something on the Online tab: before that there is no socket and no thread, and nothing of the game is
  touched but one hook on the script update (`+0x4f677a0`), after which a flag is looked at.
- From then on the engine takes its step right after the script update, by its own table of addresses (`rvas-b99f876b.json`). The game runs that
  update on whichever of its worker threads takes it, several a frame: a thread that finds another in the step skips its turn. In a session it puts hooks of its own on functions of the game, comparing the bytes first: 26 places, none of them one this
  port changes, and their bytes are those of this build's file (compared 2026-12-23).
- Its files are in `online\` beside `settings.ini` (`menyooConfig.ini`), the same as Darner's.
- `online::menu` has the rows of F1's Online tab with Darner's names: `rows`, `label`, `value`, `switch`, `about`, `run`, `field`, `commit`, `page`,
  `parent`; each takes `online::settings()`. The words are Darner's own (`darner_core::i18n`, twelve languages).
- In the log: "script update: hooked" at the start, "online: Menyoo DX12's multiplayer attached" with the first session.

## Layouts of textures

`system/layouts.rs`. The textures in the game's files, and those its processor writes, lie in the order they were made in. The engine asks a library
for that order: which one, how large, where each level begins. That is arithmetic about the game's data (`darner_formats::texture`), answered in the form
the engine reads. The card's own textures have nothing to do with it.

It goes both ways: the game lays rows into a texture (`laid_out`), and takes a level out of one (`taken_out`). It does that when the card has worked out
where the water of a river goes, for whatever swims in it: 64 by 64 texels at a time. (Until 12-23 it was told that there was no such function, and what
swims in a river heard of no current.) The four questions it was never seen to ask have no answer yet; the log says which one if it does.

## Films

`system/movies.rs`. A library that comes with the game plays them. It is the processor's code alone. It is mapped beside the program and gets what it
asks for from Windows, its memory from the engine's heap, and its threads from us.

`skip_intro` has the first film of a run, the one before the menu, end as it begins, and with `all` the menu's moving pictures too (`system/skip.rs`). No other: the
televisions of a saved game open theirs before the world is drawn, and stayed green where those were left out. `skip_start` presses A until the world is there.

### Televisions

`src/television`. A game of the player's own on the televisions, chosen with "Select Steam game for TV" in F1; off until one is. Any file of its folder
says which it is: Steam's note beside `steamapps/common` (`appmanifest_*.acf`) has the folder, the number and the name. Its window is that of a program
out of that folder which is not one that only starts it (`copy.rs`, `starts_it`). Nothing of that game comes with Darner, and beyond that note nothing of
it is read or changed: it runs as the program it is. Steam starts it, Windows
gives us its window's picture as it would for a recording, the card's unit for films makes that as large as the television's film and into its kind of
colours, and it is written into the film's planes after the library unpacked a picture and before the engine hears of it. A film counts as a
television's by its shape and by nothing being seen through it, once the world is there.

The menu of a console beside a television is no film: the engine draws it into a square texture of 2048 x 2048 of its own. At the end of the list that
drew it the recorder copies the window's picture over it (`television/console.rs`), out of one of five textures the renderer shares with the device
Windows' pictures come to. They are made once the other game's window is there and that menu is shown.

Ctrl+T, or both sticks held, changes between the two games while a television is on. Sticks held on for three seconds on the way back
close the other game, as its window's cross does. While it starts, Steam's and its launcher's windows are put behind ours for 45 seconds, and it gets the pad by itself
when its own window is there. While the other one's window is in front, the pads are not this
game's, and this game's window stays above it. The other game's sound goes where Windows sends it, not into the room.

That game has to run in a window, 1280x720. It is a whole game beside this one, on the same card and processor: a light one is the choice, and a heavy one can
cost much of the frame rate.

## Input

`crates/darner-input`. Ten functions of the engine's, one level above the console's library, are ours: they give it one pad, which all pads, keys and
the mouse are together, and the keyboard, all read once as a frame begins. Pads come through XInput, Sony's directly (triggers, light bar, touch pad,
feel). A report to one of those that did not go out is sent again: it may be the one that stops the motors. Keys and mouse follow `bindings.ini`; where
the game can take them as they are (the camera, menus, the map, driving), it gets them so.

What the player wrote into `bindings.ini` is theirs. A line that is not understood is left out by itself, and the panel (F1) says which. A file that
cannot be read is played without, never written to, and counts as soon as it can be. Another text takes its place only as a whole and once it is on
disk. "All as it was in the beginning" keeps what was there as `bindings.ini.old`.

### External controls

A mod that brings its own keyboard and mouse is found by itself while the mods are loaded. "Another program" in F1 (Controls, Keyboard and mouse controls; from the next start), or `DARNER_PC_CONTROLS=external` before the start, is for
one that is not: a mod that comes later, or a program beside the game. It wins over `DARNER_MNK` and, as a variable, over the choice in F1, which still shows the kept
one. TrueKeys, Darner's own controls, the keys as a pad, raw mouse input, the mouse's camera and the key pictures stay off then, and Frame Warp has no
turning of the camera to go by. The engine's keyboard, F1 and the other panels, and controllers stay as they are; if F1 keeps controllers off, choose
Auto there first.

It loads nothing. If nobody has the keyboard and the mouse then, take the variable away and start again. The log says `input: external keyboard and
mouse`.

## Sound

`crates/darner-sound`. The engine mixes on the processor and plays through Windows by itself. Three things it had left to hardware are ours, on three
threads at the mixer's importance: its waves (XMA2), its streams (Opus), its reverb. The mixer never waits for a decoder; when a voice is about to fall
silent it decodes a frame itself. Every ten seconds the log says how many voices began, and how often something was late.

The engine plays on the output Windows names, if that has spatial sound (`endpoint.rs`). If it has none, or another program has it for itself, the others
are tried, each also in plain stereo. The engine looks again only when Windows reports another output, so somebody here tells it to, every two seconds
while there is no sound at all, and when the right output can be had again.
How many loudspeakers there are the engine asks Windows itself, and picks its layout by that. The log says both ("Windows mixes for … channels").
On headphones it takes two channels or eight, so an output that says it is headphones and is set to 5.1 (some sound cards) counts as loudspeakers.

## What nobody has

`system/absent.rs`. A few functions the program names and never needs, or only for tools and reports: the console's library for requests over the
network, AMD's for its upscaler on the console, the console's memory by its pages. Each has a stand-in that answers with an error, and the log says
once which was called:

    the game calls <name>, which there is none of

## Memory written after it was given back

`DARNER_PC_HEAP_CHECK=1` (`system/heap_check.rs`) sets a trap for a mistake that shows only much later, elsewhere: blocks the game gives back to its main
heap are filled with a pattern and kept for a while. One that is not as it was filled when its time is over was written to by somebody who had no
business there any more; the log says what was written, when, and who had given the block back. It costs some speed.

`DARNER_PC_HEAP_CHECK=2` (`system/heap_watch.rs`) is the other trap, one that changes nothing of what the game does: it writes down who took each small
block of the heaps and who gave it back, and looks at a block whenever it changes hands. A free block's first word says where the next free one is; a
single write into a block that was given back therefore breaks the list, and what crashes is whoever comes two blocks later. The watch tells a block
that was written to after it had been given back, one that is given back twice and one that is handed out twice, each with everybody who had to do with
it (`+…` in the game, `ours+…` in our library) and with the block before it. (It found what "Memory the card is shown where it lies" tells: a block that two
threads had though nobody had given it back.) It is for the mistakes that need the memory to be used again at once, which the first trap prevents.
When the program crashes, the report shows the words the registers point at (addresses in the program by their place, which names an object's class),
and with this trap whose the memory is.

## What the launcher reads

When a session has ended, the player's launcher goes through its log and shows which version ran, as which console, how fast it was, where it was held up
and whether the card was lost. It looks for the words of the programs it was made for, so some lines are there for it (`src/session.rs`): the console,
the folder of the saves, the sum of the program's file, the settings and the driver's room for programs at the start, each without a time in front; and
every five seconds how long frames took, how many draws they had and how much of the card's memory is in use, under the name `darner_gpu::host`. Their words
have to stay as they are. Everything else in the log says it in its own.

## Checks

| | |
|---|---|
| Unit tests | All: `cargo test --release --locked -p darner-pc --lib -- --test-threads=1` (some measure time or the processor's work, and fail now and then beside others or on a busy PC). Parts: `cargo test -p darner-pc --lib system::`, `settings::`, `engine::`, `start::`; `cargo test -p darner-input -p darner-sound` |
| Input's places against the exe | `HUSTLER_TEST_PROGRAM=<exe>`, `cargo test -p darner-input program_tests -- --ignored` |
| The table against the exe | `HUSTLER_TEST_PROGRAM=<exe>`, `--ignored the_table_is_the_programs` |
| The trainer's places against the exe | the same, `--ignored every_place_is_the_programs` |
| The program made from the exe | the same, `--ignored the_games_exe_becomes` |
| The saves' files | `HUSTLER_TEST_SAVES=<a copy of a configuration's folder>`, `--ignored the_saves_there_are` |
| The imports against the exe | `HUSTLER_TEST_PROGRAM=<exe>`, `--ignored the_program_asks_for` |
| Descriptors against the engine's own function | the same, `--ignored the_engine_reads_a_word` |
| Every file of the game's | `HUSTLER_TEST_GAME=<its folder>`, `--ignored the_games_own_files` |
| Textures kept by earlier versions | also `HUSTLER_TEST_UNPACKED=<cache>/dstorage`, `--ignored earlier_versions_kept` |
| What is in the program | `cargo tree -p darner-native`: no `darner-gpu`, `darner-hle`, `darner-shader` |
| In the game | `build_own.sh <branch> <tag>`, `render_run.ps1 -Own -More 'DARNER_PC_HEAP_CHECK=1'`, on a copy of the saves |

## A build that knows how it is played

The compiler can lay out and inline a program by what really runs often (profile-guided optimization). That takes two builds of `darner_native.dll`:

1. One that counts: `DARNER_PROFILE_TRAIN=1`, `-Cprofile-generate` in `RUSTFLAGS` and `--target x86_64-pc-windows-msvc` (so that build scripts do not
   count). It is slower. Whoever plays it gets `profile/play-<process>.profraw` in Darner's folder, written once a minute and at the end
   (`system/training.rs`).
2. `llvm-profdata merge` makes one `.profdata` of those files (`rustup component add llvm-tools`), and `-Cprofile-use=<file>` builds with it.

What was counted fits the source it was counted with. A function that changed since is built as without it; after larger changes somebody plays again.

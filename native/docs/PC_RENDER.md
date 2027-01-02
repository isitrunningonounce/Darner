# The PC renderer

The game's own renderer decides what to draw; on the console it wrote packets for the console's graphics chip. Here the engine's functions that wrote
those packets are ours, and they make ordinary Direct3D 12 calls on Windows: `crates/darner-pc/src/render`. The device the engine asks for everything,
its queues, lists and fences, the loading of the game's textures and the picture on the screen are ours as well. Nothing stands between the engine and
Direct3D, and nothing is translated while the game runs: its shaders were rebuilt once, as PC programs, and lie finished in a pack.

The rest of the system is in `docs/PC_SYSTEM.md`.

## The engine's functions

`hooks.rs` has the table, with `hooks_rays.rs` for ray tracing: 85 functions. A place is compared with what this build of the game has there before the first one is changed; one
difference and nothing is changed, and the start stops with an error.

* **Ours**: draws (five kinds), dispatches (graphics and compute contexts), clears, copies, queries, barriers, structures for rays and their memory.
  The engine's code does not run.
* **Passed on**: waits for other queues, writes behind the work, segment ends. The engine's code runs and puts them into its own list, which is an
  object of ours; our list ends before them (see "Submission"), but for two the engine itself does not wait for: a list closed for another one of the same segment, and a word that says how far the card came.
* **Listened to**: lists taken, a texture's first use in a segment, the writing of a view's record, entries of its ready tables, the arena, buffers made, unlocked and released, the end
  of a query segment, the end of the frame.

Calls are entered with every argument register and the vector registers kept. Nothing unwinds into the engine: a panic is counted, the call
returns. A hook of a context that comes from inside another of the same context is refused and counted (`busy`).

A yes or no among the engine's arguments is one byte; the rest of its register is whatever was in it (`hooks::yes`).

## The engine's state

`engine.rs` has the places in the engine's context that passes write and the flushes read: targets, viewport, scissor, topology, vertex and
index buffers, root tables and constants, the pipeline or the program, and the mask of what changed. The mask is used for the engine's tables
only; everything else is compared with what our list has.

There is one main graphics context (`+0x75DEFE8` points at it) which other code of the engine borrows, one graphics and one compute context for each
recording thread, and more for async compute: 11 in all, 9 without async compute (with eight recording threads 9, and 17 with the compute beside them, the default on NVIDIA cards of more than 8 GB). A recorder belongs to a context, not to a thread.

Constants with nothing bound have a record of their own at `+0x75E7540` (views at `+0x75E7570` and `+0x75E7598`): an empty slot is named by
these, never by nought.

## The card

`card.rs`. A console has one graphics chip and its game never asks what that can do. A PC has any card, or several, so this is asked first: shader model
6.6, a million views (binding tier 3), memory filled in piece by piece (tiled resources tier 2), mesh shaders and
enhanced barriers. The first card that has all of it, in Windows' order for games, is the one; if there is none, the game does not start
and the message says what each card lacks. Memory of the card's that the processor writes in place (resizable BAR) makes it faster, and is asked for too;
without it what the processor writes goes to the card by copies ("Memory", "Without Resizable BAR"). Ray tracing out of ordinary programs (DXR 1.1) is asked
for as well: without it the game runs with ray tracing off ("Light without rays"). `darner.exe` then makes programs in which every ray hits nothing
(`nvidia-32-without-rays`), as such a card refuses one that traces, whatever else the program does.

Where Windows or the driver has no such heaps, NVIDIA's driver may still make them through NVAPI (`cvv.rs`, setting `nvapi_cvv = on`, `DARNER_CVV=1`; from the
next start). It is asked only if the setting is on, and is good enough if it shows the processor more than 256 MiB, which is what a card without resizable
BAR shows. Those heaps then are what the renderer's memory for the processor is placed in. The log's `space:` line says how much of the
card's memory the driver shows, and how much of that is free: a card can show less than it has.

The device and the queue for graphics are made here, before anything asks for one, with the debug layer (`DARNER_D3D12_DEBUG=1`) or the record of
what the card is at (`DARNER_D3D12_DRED=1`) in front of it if they are wanted.

## The device

`device.rs`. The engine asks one object for everything it draws with, by the places of its methods in the console's table (160 of them). It was found
to call 45 of those; it calls them through twelve copies it keeps of the device's address (`+0x75DEFF8` to `+0x75DF048`, and `+0x8759D00`), so
the object itself is ours and not a few of its methods. Everything else in the table answers "not there" and is said once in the log, with who
called it (`objects::missing`). Methods that give back a structure get the place for it first and the device second.

What it hands out is what the engine's own code goes on with. Nothing on the card is made for it:

| asked for | is |
|---|---|
| a buffer or a texture | an object that says what it was described as and where it lies in the title's memory (`resources.rs`): in memory the engine has, at a handle of our loader's (see "The files' textures"), or in memory of its own from the title's allocator |
| how large something is | the console's answer, by its way to lay out textures (`sizes.rs`): the engine checks its files against it |
| a view's record | ours, see "Records"; a sampler's is a number in 16 bytes (`samplers.rs`), a target's says object and view (`targets.rs`) |
| a pipeline | the description in the words of the list on disk (`created.rs`) |
| a queue, a list, memory for lists, a fence | see "Submission" |
| a root signature, a heap for queries, a signature for indirect commands | an object that is only there: ours do without theirs |
| what it can do, its screens | what the engine's data and programs are made for |
| the beginning of a frame | see "Pace" |

**An object's place is never memory of something else later.** The engine's code (and ours) looks at objects it may have let go of; the places are ours
for good, the first thing in one says whether an object is there, and a place rests until 1,024 others were used. So a texture of ours goes when the
engine lets go of its object (`Hears::gone`), and no thread has to look for those that went.

### Pace

`pace.rs`. The engine tells its device how long a frame is to be and waits for events: the beginning of a frame, which it only looks at, and the
turn of the picture, for which it does wait before each present. One clock stands for both. It ticks once in the length of a frame, counted from
its start, so being late once does not add up; an event happens once a tick; and what has happened since the last wait is not waited for again. The
length is what the limit in the engine's settings says (`frame_rate`, `DARNER_FRAME_RATE`), from the moment they become current, and not what the engine
asks for: that is whole refreshes of a screen of 60, and for the limit before the last change, because it asks before it takes over new settings.

`stay_under_screen` (`frames.rs`) lowers that rate where the finished frames, generated ones too, would be more than the window's screen shows: a little
under its rate (116 for 120 Hz, 138 for 144), divided by how many pictures there are to each of the engine's frames now, and never under 30. The screen's
rate is what Windows says of the one the window is on, asked again when that changes. Off unless the player turns it on.

While the game is paused no generator makes pictures, for a menu has nothing they are made of. So with frame generation on the player's own limit then
allows as many frames as are shown in the world, up to 60 (a limit of 20 with two made to each: 60); the other limits hold as ever. The engine's clock
goes on by at least one frame of the player's limit each time, and with more frames than that the map and the pause menu ran too fast (issue 1416): so its
least step (+0x6849844) is made as small as such a frame first, and is put back when the menu closes (`frames.rs`, `menus`).

`refresh.rs` counts by the screen instead: `sync_interval` has every present wait for so many of its refreshes, and `pace` keeps each frame of the world
for the same number of them. Its `auto` begins near 30 frames a second and goes down by a refresh every 48 frames while nearly all of them have the time
for it; after the first one that does not hold it tries only now and then. Where the screen has a variable rate its next refresh comes only with the
frame that waits for it, or after 20 ms and more (a laptop stood at 21.5 frames a second that way, its card half idle): after a few such waits the
clock says when a frame is due, and `auto` goes on as `even` does: in whole refreshes a frame that takes 4.1 of them would stay for 5 (an RTX 3080 at 144 Hz
went to and fro between 36.4 and 29.1 a second). `even` (`by_clock.rs`, after the frame pacer in Vodka) goes by the clock alone: once the middle one of thirty frames takes 6 %
longer than the limit, each is shown the mean of them and 3 % after the one before, so a slow frame has what a quick one left. Late ones make that time
longer, room to spare shorter; below 20 a second nothing is held. Neither does anything while frames are generated. The wait lies in the present, so the figures (F3) show it as PRESENT with a
card that has little to do. Menus are not paced: frames of fewer than 200 draws, if thirty in a row are, as the open map has about that many. `idle.rs`: with `pause_idle`, a game that is paused and untouched for that long makes five frames a second until somebody
touches something. That is a longer wait in our own clock; the card's clocks and power are not touched.

## Memory

`space.rs`. The engine has one address for processor and card, does arithmetic on it and stores it in views. So the card has the same space:
reserved buffers of 4 GiB, one every 2 GiB; card memory stands behind the 64 KiB granules that hold buffers, from the first buffer there until
six frames after the last one went (frames that count, see below). It is card memory the processor writes in place (`GPU_UPLOAD`, resizable BAR).

* **What the engine only writes lies in the card's memory. What it reads back lies in ordinary memory, with a copy on the card.** The processor
  needs 649 ns to read a word of the card's memory and 10 ns for one of its own; with the whole block of the frames' data (220 MiB: arena, frame
  heaps, the pool of materials' constants) on the card the game ran at 12 frames a second. So the first 120 MiB, which the engine only writes, are
  the card's, mapped, and the last 100 MiB behind them (three frame heaps, pools of transforms, the lasting data of what is placed in the world) are
  ordinary memory: one stretch for the processor, for the engine takes one address from another to get the card's.
  The card never sees the ordinary part, so Windows is asked for it at the very address where the card's ends. (Until 12-26 both were heaps and lay so by
  luck: in 16 of 94 players' logs of v2026.12.26.01 none of thirteen pairs did, and all 220 MiB were ordinary memory. One PC measured 2 to 3 frames a second
  less in such starts.) If something lies there,
  such a stretch is found by making some of both kinds in turn until two of them lie in a row. Windows gives rising addresses, Linux falling ones, where it is
  the *next* memory of the card that lies before the ordinary one: all pairs are looked at. (Until v2026.12.26.01 only the two of one try were. So under
  Wine all 220 MiB were ordinary memory, in every log there was, and the sizes of dispatches with them; an RTX 3080 read some of its pages as they had been
  before, and hung in the first scene, three times with a size from there.) Where none is found and the card is seen to read ordinary memory wrong (`alike.rs`),
  or is an NVIDIA card under Wine (one read none wrong in one start of six), all of it is the card's.
  Windows gives the engine the block anywhere, over the beginning of a window too. Then what lies behind that is shown in both windows, as with buffers.
  (It was refused at first, and one PC, where it lay so in ten starts of twelve, had a sky and no world.)
* **The engine says when the card is to see the copied part** (`cached.rs`). On the console it is memory the processor keeps in its caches, which the
  card does not look into, so the engine has them written back over each stretch it is done with (`+0x4E4B670`, a loop of `clwb`, called from 33
  places: the frame heaps and the lasting data once a frame in a job (`+0x2678250`) the card waits for, single draws as they are described). That is
  where the bytes go to the card's copy: 17 MiB a frame on the street, nothing watched or guessed. Reading them over the bus instead cost the card 1.5 ms
  of a frame at 2560x1440 (lists of culled things, cables).
  The engine forgets one thing: `+0x35A3B80` says a draw's block is done and then writes the draw's record of 92 bytes behind it. The function that puts
  the draw into a batch says so again; the record of a draw that goes into none stays in the caches, from where it reaches the console's memory by itself,
  for the caches are small. We say it at the call (`draw_described`). `DARNER_PC_RENDER_CACHED_CHECK=1` finds such things: it keeps what was said, and
  at each turn of the frame heaps looks whether what was written by the turn before has been said since, by whom how much, and now and then
  at all of the memory. What is left there are the links between the free pieces of the transforms' pools, which are the processor's own.
  Of the lasting data hardly anything changes from one frame to the next (a contributor counted 0.3% on the street). When the ordinary half comes from
  Windows right behind the card's (`ordinary_at`), it is asked for with `MEM_WRITE_WATCH` so Windows notes which 4 KiB pages the processor wrote, and
  `written_back_lasting` resets and copies only those pages (still block by block against concurrent `written_back`, with a full sync on the first call).
  Under Wine, without resizable BAR, or if Windows refuses `MEM_WRITE_WATCH` or the address is busy, it falls back to copying whole without error; one
  line at startup says which path runs. `DARNER_CACHED_LASTING_WATCH=0` turns it off. With `DARNER_CACHED_LASTING_DIFF=1` the
  processor keeps what the card was given last and sends the lines that are others now. A block of 64 KiB that somebody was done with a piece of since then goes whole: his bytes went
  to the card without the processor's note of them. That is off: it sent 73% less, but to
  look for the changes took 0.3 ms a frame longer than to send all of it (the contributor's measurement, 0, 1, 1, 0 in one build). `=2` sends all and counts.
* **The frame heaps' turn does not overtake the copying** (`turns.rs`). With each frame the engine counts on (`+0x302810`), starts that job, and soon
  after turns the heaps (`+0x26784B0`: its variables name the memory of the frame after). The job reads the variables as it comes to each heap, and
  nothing keeps the turn from being first; on the console the job was over in time. Copying takes longer: 0.7 ms a frame, and 34 ms in a build with
  counters in every loop. There a job copied heaps that had just begun anew, the frame's own data never reached the card, and it drew with what two
  or three frames before had left: arms without skin for single frames, and in the strand hair's programs numbers of descriptors that are none, which
  lost the device (an MMU fault, always at the same instruction). So what is to be copied is written down at the count, a job takes the oldest frame
  that is left, the counts reach the card's queue in their order, and a turn that would use a heap again before it was copied waits for that or does
  it. `DARNER_PC_RENDER_LATE_FRAMES=<ms>` has every job come so much later, to see that it does no harm.
* **The newest bytes win.** Of two that write a line back from a cache none can put old bytes over new ones; of two that copy, one can. The job copies the
  lasting data whole while threads go on with it, so it looks behind every 64 KiB whether somebody said meanwhile that a piece there is done, and
  copies those again.
* **Without Resizable BAR** (`carry.rs`): the memory behind the engine's buffers is the card's alone, and what the engine writes for it is copied there by a
  queue of our own. Nearly all of it goes through one function (`Space::write`), when the engine says that it is done with a buffer: some 70 writes with
  10 MiB a frame. Whoever submits lists lets their queue wait for what was written before, and a word the engine's processor says for a queue
  follows the copies too. What the processor writes all the time (the frames' data, tables of views, constants) lies in ordinary memory that the card
  reads over the bus. What it reads of a buffer it reads in the engine's own memory, where the copy came from; the log counts writes that came from
  elsewhere. `DARNER_PC_RENDER_GPU_UPLOAD=0` without `nvapi_cvv` does the same on any card.
* **Crawling** (`crawl.rs`): on a few PCs the card reads what the processor wrote into its memory in place hundreds of times too slowly: half a frame a second,
  1.9 s of the card's time a frame, nearly all of it in programs that read buffers. By copies the same PC had 54 frames a second. Nothing the card, its
  driver or Windows says tells such a PC apart, and why it is so is not known. So where the frames looked at (`clock.rs`) take the card 180 ms or more, and it is not more than a tenth over its memory, a
  note goes into `card-by-copies.txt` beside the settings, the player is asked to restart, and the next starts go by copies. If the card crawls by copies
  too, the note says so and they are not tried again. It counts for this card, driver and Windows; `DARNER_PC_RENDER_GPU_UPLOAD` goes before it.
  A card that went well for minutes first (30 looks) is a full one, and nothing is written down. NVIDIA's cards under Wine never go by copies for a note's
  sake: the frames' data would be ordinary memory, and one PC lost the card at both starts that did so.
* **Under Wine** Direct3D 12 is somebody else's, and tiles of a reserved buffer go another way through the driver than buffers of their own. Whether the
  card reads there what the processor wrote is looked at (`alike.rs`): once as the first frame is over, with memory that nobody else has, by each of a
  tile's 16 pages, through a window and as a buffer of its own ("at the start the card ..."); and later now and then in the memory in use. The log
  has both. (Two players on Linux with NVIDIA cards had broken pictures from the first scene on, and lost the card as the world began; in one the card read
  a size from the frames' data that the engine had never written.)
* **The title's own memory is shown to the card only where somebody needs it** (`Space::show`, `Wants`). Some buffers are the processor's and the
  card's at once, without a word when one of them has written; those lie in the title's own memory, which the card reaches over the bus. So do the rows
  of a texture that the processor reads in place (`InPlace`), for as long as the engine has the texture. (Where the card has memory of its own from a
  buffer that is just gone, the rows wait for a later frame's end, 60 of them at the most: `rows for the processor lie where the card has memory of its
  own` in the log is what never got there.) And so does what is named by an address of
  which nobody said what lies there, or until when: rows for one copy, results of queries and clocks. The piece of 16 MiB around it is opened as a
  whole, but only the granules asked for are shown, and it is kept who needs them and which bytes were named.
* **Streamed memory is not.** Windows opens memory for the card by its address, and then reads the first byte of every page and writes it back (`pieces.rs`):
  what another thread wrote there in between is lost, and the page never goes back to Windows. So only pieces that were opened when they were new are
  shown. In streamed memory lie the dents of cars: the engine makes a mesh's vertices anew, in memory both processors use, when something hits it. They get
  a copy when the engine has filled them, like any other vertices (`Buffers::filled`). And a view of streamed memory that no buffer was announced for yet
  shows the place on the card where that will be. (Until 12-23 each such page was opened by its address. In the log that was "did not go back".)
  What still is says so in the log ("OpenExistingHeapFromAddress1"), with who asked and what came of it; memory that does not go back to
  Windows names those of them that lie over it.
* **A buffer of the card's alone takes their place** (`Space::hold`) unless a buffer that both use, or something named beside its bytes, lies in the same
  64 KiB. What was named within its bytes was this buffer, before the engine said so, or is gone: no two things lie at one address. The engine writes a
  buffer's views before it says that it made it; a view nobody has said anything about for 0.2 ms shows the title's memory until then
  (`Views::settle`), and when a buffer takes the place the views written before are written again (`Views::moved`).
* Until 12-23 the whole piece stayed shown for good: after a few changes of the lighting's settings its work buffers lay behind the bus, or partly nowhere,
  and the picture was blurred, dark, and took up to five times as long. The log's `space:` line counts what is named and which buffers lie with
  others; `DARNER_PC_RENDER_SPACE=1` writes down each (`vtest\named_memory.py` reads that).
* **Memory goes back.** Granules are dealt out of 1 MiB heaps (4 MiB under Wine and on cards that are not NVIDIA's), the first heaps first. Up to 48 MiB of empty heaps stay for reuse. The rest
  go back to the card after 300 empty frames or five seconds, or at once when the card's memory is short. Places in the windows still show a
  heap's tiles after their buffers went, so before a heap goes those are pointed at
  nothing: they read as noughts, and no stray read finds memory that is somebody else's or nobody's. The field that structures for rays lie in
  does the same with blocks of 2 MiB (`field.rs`). (Until 12-22 nothing went back: at 2560x1440 a trip from the street to the beach left 3.5 GB of
  heaps for 1.4 GB of buffers and 1.6 GB for 0.2 GB of structures, the card's 12 GB ran over, and the game went at 3 to 5 frames a second.)
* **A frame counts only when the card is through with the older ones** (`ends.rs`). What lists used goes to others six frames after nobody wants it any
  more: granules, textures, views and their places, structures for rays, memory for the processor's copies. That is long enough while the engine waits
  for the card, which it lets fall two frames behind. But a loading screen goes by at four milliseconds a frame while another thread still fills a
  list; lists there took up to 58 ms, and six such frames are over in 25. So all these counters go on together (`Renderer::frame`), and only when the
  card is through with every list that was begun before the last three frames that counted (`Submission::through`, which pipelines go by as well). Until
  then a frame of the engine's changes nothing. After ten seconds they go on all the same, and the log warns: there is a list that does not
  end. The log's line with the frames says how many did not count.
* **When there is not enough**, Windows puts some of it away into ordinary memory, and what it put away stays there for a while after there is
  room again. It begins with what counts least, and by itself Direct3D counts only textures that are drawn to for more than the rest: structures
  for rays in a heap of ours went first, and the light then read them from there, at 3 frames a second. So those come above everything, the
  engine's buffers beside the drawn textures (`card::stays`), and the textures of the files are the first to go. Every five seconds the
  log says what lies on the card and beside it.
* **The old pictures go before the new ones come.** After a change of some settings the engine gives up 2 GB of pictures and makes as much in one
  frame. A texture that is given up otherwise waits for six frames to pass; both sets were more than the card had, and who went through such
  settings quickly had one more with each, until there was no memory at all. The engine puts the new ones into the memory of the old ones: so when it
  makes their *objects*, neither the card nor anybody who records for it uses the old ones. That is the moment (`Textures::make_room`, from
  `Hears::made`): when 256 MiB are waiting, the renderer sees to it that no list of its own is begun that the card is not through with
  (`Submission::still`; none can be begun meanwhile), takes the old ones out of every view (the engine's tables have records of them for longer) and
  lets them go. It takes a millisecond to come to that. If it does not in 20, the frames pass as before. A texture somebody still holds waits too.
  The log tells of both (`pictures anew: …`). When a list first *uses* a new one it is too late for this: others are begun by then, and may have
  copies of views of the old. Doing it there lost the card after eighteen changes.
* **One change at a time.** The next change of a setting goes to the engine when less than 512 MiB of the pictures before are left to go
  (`settings::asked`).
* **Nobody waits for memory.** Memory of the card that the processor sees takes 0.35 ms for each MiB to make and 0.25 ms to give back, whatever
  the size of the heap (a heap only the card sees: 0.2 ms). So a thread keeps 32 MiB ready and gives back what is not needed (`Space::work`).
  Putting tiles behind addresses is work of a queue, done 0.1 ms later (`mapper.rs`). The processor needs none of it: it writes through the
  heap's own address. The card's queues wait for it before the next list, on the card, if it is not done yet (`Submission::run`).
* **What is to be mapped goes to that queue in one go.** One call and its signal take 40 to 60 us, for one tile or a hundred, and until 12-23 each buffer had
  its own, under the lock all others wait at: when a street came into sight, 283 of them took 12 ms of a frame of 38. Now it is only written down, and a thread
  that does nothing else takes it to the queue a moment later, or whoever submits lists before that. Of a place that was asked for twice the last counts.
* A buffer the processor fills is copied there when it is made and at each unlock (`buffers.rs`).
* Memory both read and write at any time is shown to the card where it lies (a placed cross-adapter buffer over it). That takes whole granules of
  64 KiB that Windows gave in one piece. The title commits its heap for both processors page by page, so for this mode it is laid out larger and
  committed in granules, and those the card sees are not given back (`system/memory.rs`).

**Never ask Windows about memory (`VirtualQuery`) on a path that runs in every frame.** It walks to the end of the region of the same kind: 136 us for
64 MiB, 2.1 ms for the title's gigabyte. One such question for each word a queue waits for, under a lock, brought the game from 50 to 10 frames a
second. `files::word` reads one without asking.

The programs name constants by an address below 2 GiB. Constants above get a second, short address that shows the same memory. The stretch for those is
taken as the program begins (`space::keep_low`): where Windows deals addresses out from the lowest on, a PC on which its randomizing of them is switched
off, the drivers and the engine fill it while the game starts. If there is none, the log says what lies there.

The stretch is 1 GiB, and a granule keeps its second address as long as it has memory, so in a long game all of them are given out (in the logs of 36
players after 2 minutes to 98). Constants that get none are copied (`kept.rs`), once until they are written again. The copies need low addresses too:
64 MiB of the stretch are for memory of ours alone (`ASIDE`). Without that the constants were read back from the card for every draw: in one log 17 MB in
the few seconds in which a frame took 44 ms instead of 33.

The space spans 47 bits; only stretches that hold something are reserved. A view must begin at a multiple of its element, counted from its buffer's
beginning. That is given by where the buffers begin for all elements but one: **texels of 12 bytes** (three floats). For those there are more windows
over the same memory, which begin one and two granules earlier (a granule is 4 more than a multiple of 12), so that one of the three fits any
address (`Space::on_twelve`). They are made on demand; the log counts their granules.

### Constants

A PC card takes constant buffers on multiples of 256 bytes, the console's on 16. So: constant buffers get memory on 256 when they are made
(`hooks.rs::constants_memory`); the pool of materials' constants hands out blocks on 256 (`pool.rs`, and see Sizes); where the engine asks its allocators for room
for constants of a frame, the number in its code that said 16 says 256 (`on256.rs`, 18 places); constants inside the files' memory are copied once and kept until their 64 KiB are written again (`kept.rs`, which tells by
`Space::stamp`). Whatever is left is copied for the list that uses it and counted (`beside`). Copies of constants that the card itself writes would go
stale; no such constants are copied since they lie on 256 from the start.

### One bottle's material

Beside its solid colour a surface has the colour that light from behind has once it is through (0.158 of the programs that light it, one of the pictures
the surfaces are drawn into). The program of glass works it out from what the material takes from light and how thick it is, `exp(-taken * thickness)`.
One model of a beer bottle has nought for both: its glass is brown (50, 20, 0 of 255) and lets all light through, where another model of the same bottle,
which has these numbers, lets next to none through. So `cfa481f13ee33032` puts the light behind it over the brown without a colour, and the bottle is
grey. It flickers too: that light is taken from one probe around the point by chance, and only probes that stand on such a thing have any.

With the row on (`glass.rs`, F1 > Lighting > Brown beer bottles, `DARNER_GLASS_COLOR`) a draw of that material gets a copy with what the other model says of
the light. The material is known by a BLAKE3 of all its 336 bytes, not by the two that are nought: other glass, leaves or paper may well have nought there
and be meant so. It is looked for where one of four programs draws (`a781046295be83b0`, `15af7ff048633380`, `2cc62cb6a1719300`, `c6e6d280e4dffde1`: all have
the material at entry 0 of table 2 and work this out alike), and once a list. The solid colour is not in the material but in a texture, so another thing may
have the very same one. In the copy the glass's own colour therefore counts, four times, and for red, green and blue each by itself: where that colour has a
quarter or more of one (linear; 137 of 255 as pictures count), all of that one comes through from any side. White and light grey stay clear. A light colour
that has little of one is tinted: (240, 240, 128) would let (255, 255, 38) through at 60 degrees. The title's own numbers, its programs and the pack stay as
they are. If an update of the title changes the material, the bottle is grey again and nothing else happens. The light still comes from one probe by chance:
other thin things flicker as before. Off by default; then no material is read.

### Sizes

The engine has fixed sizes for what it keeps constants in, measured with 16 bytes from one to the next. With 256 they fill up faster, and nothing
of the engine's says so. **Whatever has a fixed size and holds constants has to be watched.**

* **The pool of materials' constants** had 18 MiB, of which the old path used 3 to 13. With blocks on 256 it ran full within four minutes, in
  one burst of 18,000 blocks as the camera came close to the player. The engine's own way of taking a block then answers with the address 16
  bytes before the pool and marks everything up to its cursor as taken for good. Now it has 64 MiB: the engine reads how large the parts of
  the frames' data are to be at one place (`+0xA943918`) and how they are shared out from a list of numbers in KiB (the eighth of the first
  argument of `+0xCC8170`); both are raised before it reads them, and the block, the pool, its map and the views of all that come out right by
  themselves. When it is full all the same, everybody gets the same spare piece at its beginning: a wrong colour, not a wrong write.
* **Pages of the frames' memory** (216 of 128 KiB): a thread that finds none sleeps a millisecond at a time until the card is done with the oldest
  one. A street takes 65 a frame. The log says how long threads waited.
* **The frame heaps** (draw records, transforms, lists of instances) stop the game when they run over; they hold no constants. The log has the
  most a frame used of each.
  At the start the thread that draws may ask for room before the first thread has given them a size (nothing of the engine's keeps it from that, and
  two players' games stopped there a second after they began): it waits until they have one, 15 seconds at the most (`heap_room`).
* **Memory for lists**: one object for a page, see Submission.

## Textures

`textures.rs`. A target, a depth texture or one that shaders write is a texture of ours, made from the engine's description in the PC's own layout
**when something is first done with it**: it is bound as a target, copied into, or a barrier of the engine's says that shaders write it next. The
engine makes 1,190 of them while it starts, 4 GB at 2560x1440 (on the console, too, their memory is dealt out up front); a frame works in 380 to 540, about half
of that. Views written before show nothing; `Views` notes them by the object, and `Views::born` writes them anew when the texture is made. A use
that is missed shows as something missing in the picture, never as a card that stops. The log counts the textures nothing was done with yet and
those of them that have a view for shaders to write. One of the game's files that is copied into becomes ours at its first copy, and begins as the
file's: what is not copied over stays.

A depth texture cannot be written by shaders on a PC. One the engine writes so has a twin for each plane (`Tex::twins`) in a plain format; it is copied
there before and back behind. The engine's formats 118, 119 and 120 are depth formats that are read as 32-bit, 16-bit and packed ones.
(The light classes depend on it: a program writes each block's class into a depth texture, and the lighting's draws test for "equal". Without the
twin whole blocks of 128 pixels stayed dark.)

### What the processor reads

The game's code reads a few textures the card draws (the exposure, what lies under the crosshair, a map's tiles). It lays exactly those out in plain rows
(word 11 of the description is `0x100`), one level and one slice; 68 at the beach. At the end of a frame in which the card wrote one, its rows
are copied to where the title expects them, over the bus into its own memory (`Tex::in_place`, `Recorder::rows_in_place`): 9 MB and 0.38 ms a frame. Items
of the engine's that read a level of any other texture are copied into a block of the title's when the engine asks (`copy_item`). The title reads
either a frame or more later, without a fence.

A few of those in plain rows lie in streamed memory. That is not opened for the card (see "Streamed memory is not"): their rows go into a buffer the
processor reads (`rows.rs`), and `Submission::land` carries them over when the card is through with the list, before the title's own word says so.
Until v2026.12.30.01 such a block was opened by its address for good, and `did not go back: 0x80070057` was in the log for whatever part of it the engine
gave back later (631 times in a player's session with 8 such blocks). The log: `lies in streamed memory, and gets its rows by way of a buffer`.

The phone's photo is read by its item's pitch (`read_back.rs`, `photo_rows`): the engine took its rows to
lie as close as their pixels, which slants a photo whose rows do not end on 256 bytes.

### Programs newer than the player's pack

A pack is made once by each player. Where a fix in `shaders/replace` leaves a compute program's bindings as they were, its new code is also in the
program (`shaders/programs`, `render/renewed.rs`) and takes the place of the pack's; the pipelines of just those programs are made anew.

One of them, `0aa7934094794dbf` (animation graphs, worked out in rounds), does so on AMD cards under Wine and Proton alone (`renewed.rs`,
`ROUNDS_ON_RADV`; `card.rs` says which card it is). It is in no pack: a pack knows the card, but not Wine.
`renewed/rounds.rs` runs it on this PC's card and on WARP against the same sums done by the processor.

Another, `ab5455fc6abb804f` (the sun's shadow in the tiles that have casters which let light through in a colour), does so on NVIDIA's cards on Windows
alone (`SUN_ON_NVIDIA`). It does what the translated program does in a third of the card's time: 0.18 ms where that took 0.56, on an RTX 3060 Ti in a frame
of the title's at 1704x960 with 1,731 such tiles. NVIDIA's drivers 616 to 620 are said to make it wrong for Blackwell cards (by Tequila, where the program is
from): `sun_holds` leaves the pack's there. Packs for other cards bind their views otherwise, and keep theirs too. `renewed/sun.rs` runs it on this PC's card
with a made-up shadow map, and, given a player's pack, beside the title's own program: 16 random pictures come out the same.

The sun's ray traced shadows (`RTShadowTrace32*`, twenty programs of `shaders/replace`) cut leaves out of their cards: `sun_uv_alpha.hlsli` tests the
leaf's texture at a hit, as the lamps' pass does. The same test gives the beams of some bridges their shadow, which
are not opaque and of a type the title's walk lets every ray through (issue 1368). They come with the pack, not from here: the lists of lighting tiles they read have another word since
then, and a copy with the old one would undo that. `renewed/leaves.rs` runs the test itself on this PC's card.

### Shade behind leaves

`shade_behind_leaves` (F1 > Shadows, off by default) reduces light leaking from leaves onto distant surfaces in ray-traced shadow. Six alternate programs
share `shaders/replace/same_surface.hlsli`, built with `-D DARNER_SAME_SURFACE`:

1. Accept history within 2 % of camera distance from the surface plane, or within 8 % in any direction for leaves.
2. Beside leaves, count a neighbour's ray as history only for leaves.
3. Give a sample without history 1/64 of the usual weight. When the four closest samples fail the depth test, look up to two texels away inside the
   active half-resolution picture. Keep the centre sample if that search finds none.

An alternate stands beside one code alone, the one its source is without the switch (`renewed/same_surface.rs`); where a pack or a folder has another
program, or a program goes by the alternate's name, the alternate is left out. When the row is first turned on, each dispatch keeps its usual
pipeline until the alternate is ready, or for good if the driver refuses it, so passes may change at different times. Turned off, the usual pipelines
run from the next dispatch on; earlier frames in the shadow's history fade as they always do.

The alternate of `ab5455fc6abb804f` (tiles with casters that let light through in a colour) runs where `SUN_ON_NVIDIA` does. On other cards, and on
RTX 50 cards with drivers 616 to 620, the pack's translation runs there and keeps the old blend. The other five have no gate of that kind, but nobody
has seen them on an AMD card. Past 256 metres a neighbour's ray counts as an earlier frame, as the title has it, so rules 2 and 3 do less there.

### Leaves at night

The program that gathers the indirect light over the frames (`34fb51b8a0312e82`) takes a point's light from the four texels of the frame before that it
came from, by depth, kind and direction. The title's own shows this frame's few rays as they are where none fits, and keeps a light for one frame only where
that of the nearest probe is unsteady: the program that gathers the probes leaves a number from 0 to 15 for it with each point. Leaves in the wind have both
all the time. At night, by the light of a few lamps, they flicker (issue 1216).

Ours (`shaders/replace/light_nearby.hlsli`; after a description of what another port, larp-more-better, does there, written anew) changes the diffuse light, most of all of leaves (the stencil's kind 3):

* leaves keep a light that fits for 8 frames whatever that number says;
* where none of the four fits, leaves take the light of the frame before from a texel or two further on, by the same tests, counting for 8 frames at most (4 where the point
  mirrors: its reflections go by the same number and have no light from nearby). For leaves a direction up to a right angle off will do;
* all else, and leaves for which that finds nothing either, take the mean of this frame's light round the point, of its kind and at its depth.
  What is not leaves does so while its light is of six frames or fewer, less and less in the last two, and takes only what lies in its plane and faces
  as it does: twenty-five points in the first two frames, then nine. A road a moving car uncovers showed the grain of this frame's few rays
  beside the car for that long (issue 1270). An unsteady light that never gets older than that is evened out all the time.

In v2026.12.26.01 the second was for every point. Ground that comes out from behind a wheel finds light within two texels only along the wheel's edge as
it was, so a thin ring stood there. pixzl found the same cause, and saw in the game that
the ring is gone with the light from nearby for leaves alone and the mean for all else.

`renewed/nearby.rs` runs it on this PC's card with a made-up picture, and, given a player's pack, beside the title's own program: where a light is of more than six frames and it is not
on leaves, all eleven things written are the same. At 2560x1440 a run took 0.77 ms where the translated program took 0.85; with a fifth of the points without a
light 1.16, with none at all 1.21, against 0.85 for both. Evening out young light that is not on leaves came later: on a 4070 SUPER a fast turn, a sixth of
the picture new each frame, takes 1.7 ms where it took 1.1, and a picture that is all new 2.0 where it took 1.2 (`what_new_light_takes_of_the_card`). NVIDIA's cards had the translated program in their pack until version 5; it has a form with its views
at registers now (`.compute.tabled`). Nobody has yet looked at leaves with it in the game.

### Textures nobody writes

The engine gives up few of the textures it draws into: what the map, a photograph or a lamp in some room once needed keeps its memory. In long sessions of
players their number grows (1268 MiB after five minutes, 1794 after 95 on a card with 6 GB). The log's line of the textures says how many nobody wrote for
3,600 frames and which sizes have most of it (`stale.rs`), and how much is surely over with: another one was written since in the same memory of the engine's,
or it is as large as the pictures of a frame and none of them. The others may be read without being written, as maps of shadows are.

Some starts keep a second set of the frame's pictures that was drawn into in one frame of loading: 250 MiB at 2560x1440, 500 at 3840x2160 (measured by
Baphomet's agent, six short starts; at 3840x2160 the three starts that had it were the slow ones).

What is surely over with counts least for Windows (`SetResidencyPriority`), so it leaves a full card before the files' textures do; a picture of the frame's
size after 1,200 frames, others after 3,600. (Sizes are compared rounded up to 32: the second set is 3840x2176 beside a frame of 3840x2160.) It counts as before as soon as something is done with it. With room on the card nothing changes. On an
RTX 3060 Ti it made no difference that could be measured: Windows leaves what lies on the card there, whatever it counts, and what is made last lies outside.

So a tight card gets its room another way (`Recorder::move_pictures`). Every 30 frames, when less than 768 MiB is left of what Windows gives us (`limit::SHORT`), what is surely `over_with` and nobody wrote for 3,600 frames is copied into the PC's own memory, 32 MiB at a time, and the card's is given up; when less than 256 MiB is left, any remaining largest textures nobody wrote for 3,600 frames follow after `over_with`. The engine's object, its views and
their slots show the new one from then on, so whoever still reads it finds the same picture, only more slowly. The pictures the pause menu and the map are drawn into
(four of 3840x2160 and one for depth, 190 MiB at any resolution, kept by the engine from the first time one is opened) go 120 frames after the last that wrote them, once the menu is
closed: on a full card with 8 GB a frame took the card 27 ms before the menu and 55 after it, until the 3,600 frames were over (issue 1482). Once something is written into it, or copied out
of it, it lies on the card again at that frame's end, and it stays there twice as long each time. The log's line of the textures says how many lie beside the
card, how many went and came back, and how many were written too late: by a list that still had the one before, whose bytes are lost. That was never seen.

With compute lists on queues of their own (`engine/parallel.rs`, async compute) three things keep that in order (#1455). A picture that goes beside the card
changes its place only once the card has made the copy, and only if nobody wrote into it meanwhile. One that comes back is copied by the graphics queue after
exactly those compute lists that wrote it there (each signals a fence of its own, `BesideWrite`), and compute lists closed from then on wait for that copy
(`Submission::sees_moves`). And none comes back at the end of a frame at which a compute list is still being recorded: it might have been closed with the
number of a copy that a graphics list in front of that copy waits for. The log says for how many frames in a row that was put off at the most; a large number
there means that a picture in use stayed in the PC's memory for so long.

### Steady indirect light

One of the renewed programs the player can turn on: `steady_light` (F1 > Lighting, "Steady indirect light", off by default, at the next start; on NVIDIA's cards under Windows alone). It is the temporal
resolve of the indirect light (`34fb51b8a0312e82`) with the rules of `shaders/replace/gi_steady.hlsli`, after Beer: at least eight frames of history
where the reprojection holds, a fill from like neighbours where there is next to none, and where the view rests a long memory of 96 frames that is
given up when the light changes. While the view moves over a surface at rest, the matte light alone keeps up to 64 frames. A change
counts only if the like pixels up to 48 away share it, and the history is then brought to the new brightness, not started again: beside a lamp single patches change by chance.
A pixel without a whole history in a moving view starts from a light within 1.3 times that of the like pixels further off. Where the like
pixels of a 5 x 5 differ much, their mean is taken for the pixel's own light, but on leaves: beside a lamp each
pixel's is chance. Leaves have the rules of "Leaves at night" here too; what is not leaves does not take light from nearby, for a road just uncovered by a car
would take the shade beside it. Off, the pack's own program runs. Two forms of it are kept, as of the others: with its views at registers for NVIDIA's cards, and
from the lists alone. Ground with something near it that moves by itself keeps three frames, and begins again once that has gone:
a car's shade is less than what counts as a change, and stayed on the road as a dark trail (found by Lustris).
The history's four bits of length now also hold the hold's run of
failing frames; within `shaders/replace` only the resolve itself reads them.
The glossy light of rough surfaces has rules of its own there: the title takes it for each pixel from one probe by chance and keeps few frames of it, which
left dots on far ceilings beside lit windows and made them change as a whole while the view moved. The mean of like neighbours stands in where they
differ, and a whole history is blended over 32 frames, at rest or not, whatever the new light does: beside a lamp a jump is chance. For the same reason the
matte light of a surface too small to ask 48 pixels away does not start over. The price: a real change takes about a second there.

## The files' textures

`files.rs` (the books), `files_card.rs` (memory, textures, the queue that copies), `files_tiles.rs` (how a texture lies in its bytes).

The engine streams a texture's levels by itself: it decides which it wants, asks its storage queue for their bytes, and writes the views. The
functions in which it took, grew and gave back their memory are replaced for good (`engine/textures.rs`), so there is no console memory for
them on the PC: where the engine kept an address it has a **handle** (`handles.rs`), which they put where the engine's own
streaming put an address.

| | |
|---|---|
| whole | all levels from one on, read as one piece; a texture that gets finer gets a new handle |
| in place | grows and shrinks under the same handle, one read for the new levels, or one for each level and slice |
| loaded | came whole with its resource; the title's memory is free as soon as the handle is there |

A handle has a row of **changes**: the levels it is to have next. The way of one:

1. Its reads land in ordinary memory of ours (`Blocks`). Requests come in any order and may overlap; bytes are counted once.
2. The thread that brings a read's last byte finds the levels that lie whole in it and lays their tiles out in rows (`Read::lay`, about 2 GB/s for
   each thread), in buffers the card can read.
3. When all reads of a change are there, and it is the handle's oldest, it is completed: a texture for exactly these levels, filled with the rows
   and with the levels the older texture has. If a read failed, or levels in between never came, the older one stays. What is whole is never given
   up for something that is not.
4. The thread `pc-files` makes the texture and sends the copies to a **copy queue** of its own. When that has passed its fence, the slots that show
   the handle are written anew (`Shows::arrived`). No list of the frame waits for it, and no slot shows a texture that is not finished.

Such a texture is written by nobody once it can be seen. It lies in the layout COMMON for good: no barriers.

**Work that is done only once** must not find a texture that is still on its way. The engine copies tiles of a map out of a texture it has just
loaded, once, and lets go of it; on the console the bytes are there by then. A tile copied from nothing stays empty (a patch of the sea was
missing at the beach, in two visits of ten). So a slot says that something is coming (`Views::is_coming`), and a draw or dispatch that is about to
read it waits (`Views::bring`), up to 50 ms, for one that is on its way; never for one that is not there at all.
`DARNER_PC_RENDER_LATE_FILES=<ms>` makes all of them late, to see what depends on it.

What somebody waits for goes before everything that is not on its way to the card yet (`Card::first`), with what it builds on: whatever comes before it
for the same handle, and whatever fills a texture it takes levels from. A list takes 16 MiB or 256 textures at most, and no textures move together
while somebody waits. A player's log had a frame of 51 ms with 25.7 of them in one such wait, where 432 textures came at once and others moved. In a
test like that (`how_long_one_is_waited_for_in_a_burst`) the last of 430 textures was waited for 8 ms, and 15 to 18 while others moved, 25 at the most;
now 2 and 3.5, 5 at the most. All of them together take no longer.

Those who bring it stand under the engine's threads otherwise (`render/lend.rs`): with every processor busy such a thread may not run for a while, and
whoever waits stands still for it. So he lends them a rank above the engine's as long as he waits. In players' logs of these versions 569 waits ended
at the limit of 50 ms, most of them for a map of 128x72 the title writes anew in every frame.
Such a one is no work that is done only once: when the title has written a texture 16 times since the slot shows it, it is waited for 8 ms
at the most (`BRING_AGAIN`), and the slot shows the one before.

Whole textures nobody shows any more are kept by their name in the files and their first level, for as long as Windows says the card has room (1 GB is left
to everybody else, and with more than 12 GB a third of what is beyond them), the oldest go first. When the engine wants one again nothing is read.

When such a texture is evicted from the card, its detiled rows may be copied to a snapshot in GPU-visible system memory (`CUSTOM / WRITE_BACK / L0`,
one copy queue per texture) and restored by the copy queue without reading the file again, unpacking it, or laying its rows out on the processor.
Snapshots exist only for evicted textures; while a texture lies in VRAM there is no duplicate. A snapshot stays for 30 seconds from its eviction and
is not renewed by restoring the texture into VRAM; evicting the same texture again within that time keeps and renews it. Admission only snapshots
when the card is really short of memory (`room - used < 3/4` of the reserve) or the texture has a live snapshot to renew, so an 11–16 GB card that
fits its working set does not copy cold evictions caused only by the reserve. Captures in flight hold their source VRAM until the copy fence and are
bounded in bytes; failed copies never publish a texture or enter the cache. F1 > Memory > `host_cache` picks `auto` (default, a quarter of the PC's memory at the most, from free RAM and
commit headroom up to 16 GiB), off or a fixed size; F3 shows `RAM CACHE`, `CACHE SAVED` and `CACHE KEPT`.

Memory comes in heaps of 32 MiB, dealt out in steps of 64 KiB; textures whose finest level has at most 64 KiB come from heaps of 4 MiB in steps of 4 KiB. The
first heap with room is taken, so that the last ones run empty and go. When the card is short of memory, and when many heaps have holes, the textures that are
left in the emptiest move together: each is copied into a new place, its slots change over, and the old one goes when the last list that read it
is done. (A trip into the rain went 824 MB over the card's memory before, 52 MB with it.)

On a full card one heap that became empty stays for five seconds, for the next texture that needs one: given back at once it had to be made again a
moment later. A heap is only chosen for that when the others have a stretch for each of its textures, and what moves together never gets a heap made for it. (That much
is free in all of them together was enough before. Where one texture of 5 MiB lay alone in a heap and the others had holes of one or two, it went into a
new heap, which was the emptiest then and the next to go: in the log of a PC with 8 GB up to four times a second, 22,961 heaps and 137 GiB of copies in
one session.) A heap that has to stay is looked at again after 20 seconds. The line of the files' textures counts those ("left as they are for want of room
elsewhere"), and has how many heaps were made and how long that took.

Windows looks for one piece of the card's memory for each heap. Where it finds none that is long enough, the heap lies in the PC's memory, though hundreds
of MiB may be free in all, and the card reads its textures over the bus in every frame. On an RTX 2070 Super (8 GB) that began at 6,272 to 6,432 MiB with
heaps of 32 MiB, at 6,720 with 16 and at 6,952 with 8 (`what_a_full_card_puts_away_and_what_comes_back`). `DARNER_PC_RENDER_TEXTURE_HEAP=8` makes them that
small; as many as make up 32 MiB become empty at a time then. A larger texture has a heap of its own. In the game
small ones were worse: on that card, full, with heaps of 8 MiB in turns with 32, two flights each, 23.7 and 23.4 frames a second against 24.5 and 24.0, and
172 and 303 frames over 50 ms against 55 and 80 (Jesper and Scully). So they stay at 32.

A new heap has no memory at first (`D3D12_HEAP_FLAG_CREATE_NOT_RESIDENT`): Windows is asked for it with `EnqueueMakeResident` and a fence, and the files'
queue waits for that fence before the first list that writes into the heap. On a card that is nearly full Windows puts something away first, and
`CreateHeap` took up to 90 ms for that, with the lock on the heaps held. Now nobody holds that lock meanwhile, and who finds no room either waits for the
heap that is being made. A heap does not go back before its memory was there. Where Windows will not do that, a heap is made as before.

**Nobody hands a slot what it is to show.** A slot hears "look again" and looks itself, under its own lock (`Shows::arrived`, `awaited`: they get a
function to ask, not an answer). Two threads that each carry an answer of their own time to a slot may arrive in the wrong order: the older one stood
there for good, and draws waited 50 ms for something that had come.

Textures of the game's that lie in its own memory at a plain address (about ten in a frame) are read from there by the same books: when the engine makes
an object there, when it closes a lock it wrote through, when its film player has a picture ready, and now and then, for what nobody says.

### What Windows moved out comes back

When the programs of a PC want more of the card for a moment than it has, Windows puts some of it into ordinary memory, and leaves it there when there is room
again. The card reads it there over the bus. `QueryVideoMemoryInfo` goes on counting it as the card's; the counter `GPU Process Memory\Shared Usage`, which
Task Manager shows, grows by it (`strayed.rs`). In a player's session of two and a half hours (12 GB card, 1920x1080 with DLAA) nothing was outside for the
first 45 minutes. Later up to 860 MiB were, with about 2 GB free on the card, and the surfaces of the same place took 12 ms of the card instead of 3.

Windows brings it back by itself once there is more room. In another session of that player (v2026.12.27.01) 64 to 380 MiB were outside for a quarter of an
hour with 10.3 of 11.2 GB in use, up to 2.2 GB of that by textures nobody showed just then; each time the card had 9.5 to 10 GB in use it was gone. So while
64 MiB or more are outside and three quarters of the card are in use, textures nobody shows leave 256 MiB more free every twelve seconds, 1 GiB more at most
(an eighth of a smaller card), and take one such step back after ten minutes without any. The log says so each time. Textures that are shown stay as they
are. `DARNER_MAKE_ROOM=0` turns it off. Seen in logs only so far, not measured in the game.

Which memory is outside counts for more than how much. A player's card of 4 GB was some 430 MiB over what Windows gives in fast runs and in slow ones. A card of
16 GB ran at a steady 30 frames a second for 23 minutes with up to 2.1 GB outside; in the next session 320 to 608 MiB outside took it from 36 to 23 for 12 minutes, until
the player went to another place. In both players' slow times the same kinds of programs took five times as long and more: the clouds' (`a64f464c`: 0.3 ms, then 1.2 to 2.3), some that gather light
(`776d835d`: 0.3 ms, then 3.5 to 10.3), and with the larger card also draws into a depth buffer alone (0.4 ms, then 2.3 to 6.8), which read little but the buffers.

Windows ranks what is drawn into by its size, so small pictures are the first of them to go. `DARNER_KEEP_ON_CARD=1` puts those of up to 16 MiB before all the rest, `2` those of up to 64 MiB
and the memory of the engine's buffers, which then gets its rank before it gets its place: heaps of 1 MiB are given back and made anew by the thousand, and one made while the
card is full may land beside it. On trial, not measured in the game. That the buffers were outside is likely: two players' cards of 16 GB, slow with 256 MiB and more outside, took 2 to 5
times as long for draws and 2 to 6 times for those into a depth buffer alone, while Ray Reconstruction and the programs that only read pictures hardly changed, and the card
used a third less power at 98 % busy. The line of the engine's memory says how many heaps were made with the card all but full.

Graphics inside a processor has no memory but the PC's, and all of it would pass for moved out: nothing of this runs there.

Windows does not say what it took. With `DARNER_FETCH_BACK=1`, when 192 MiB or more are outside, and 384 MiB of what Windows gives us have been free for ten seconds (whatever
limit the player set: what is outside counts as the card's all along), all textures of the
files move into new heaps, one heap of each kind at a time (`Card::fetch_back`). What is outside after that is something else, and only more than that
starts it again, five minutes later at the soonest and after the card was nearly full once more (less than 384 MiB left). The first time takes such a moment too: while a player's game started, 400
to 656 MiB counted as outside with a quarter of the card in use, and hardly any of it came back. The log says when it begins and what is left; the line of the files' textures and those
about the card's memory say how much is outside now, and the F3 panel shows it as MOVED OUT from 64 MiB on. Not under Wine, which has no
such counter.

It is off by itself. The logs of 12 players with v2026.12.27.01, which did it always, have 37 such moves that came to an end. About a third of those in play brought most
of it back, but the frames afterwards were no shorter (many of those players had a limit of 30 fps, where a gain would not show), and some moves came with a pause of half a second or more. One
player's frames went from 33 to 65 to 75 ms within a second of a move's beginning, and stayed long for 45 seconds. Four of 62 runs lost an NVIDIA card, two of them in the middle of a move,
which is about 6 % of the time played. That is no proof that the moves did it, and no fault in them was found.

## A limit for the card's memory

By itself the renderer goes by what Windows gives the game of the card's memory, and keeps a part of that free (`SHORT` in `limit.rs`, `RESERVE` in `files.rs`; `DARNER_CARD_RESERVE_MB` moves both). Where Windows gives more than 9 GiB, up to 768 MiB more than that stay free (`spared`): close to its limit Windows takes long to
give memory, and frames wait for it. `limit.rs` takes
less than that as the whole: `DARNER_CARD_BUDGET_MB`, or the menu's "Video memory limit" while the game runs. Everything that asks how much there is goes
by it: whether a card counts as a small one (at the start only), when textures of the files are taken away, the figures, the log.

Windows usually gives nine tenths of the card. Where it is under six tenths, other programs hold the rest (one that ran a language model kept 9 of a
12 GB card), and the game is slow whatever its settings are: `others.rs` says so once, in the log and over the picture.

`DARNER_RRB=1` (the menu's "Reverse ReBAR") is for a card that is too small for the textures of the files: when there is no more room, further heaps for
them are made in the PC's memory, where the card reads them over the bus, instead of taking textures away. Only these textures go there: the card
only samples them, and they are far more than anything else. As soon as there is room on the card for a heap, and 512 MiB beside it, one of those outside
gives its textures back and they come again into the card. 2 GiB of the PC's memory stay free. The log's line of the files' textures ends with
"N MiB of heaps beside the card".

It can cost more than it saves. On an RTX 3060 Ti (8 GB, 7.1 of them for the game; 32 GB in the PC; 2560x1440, DLSS Quality, frame generation 2x) a car drove itself
through the city for 14 minutes, four times, off, on, on, off: 24.4 and 24.9 frames a second without it, 18.3 and 18.1 with it, and 12 and 14 frames of 100 ms or more
against 55 and 66. With it 1.1 to 1.4 GiB of the textures lay in the PC's memory and the card was never over what Windows gives; without it, about a fifth of the time.

A player's log from an RTX 3050 Laptop (4 GB, 3.3 of them for the game) shows the same: within a minute all 812 MiB of heaps on the card went outside, and 30 frames a
second became 23. Turned off while the game runs, it brings nothing back by force: the textures come as there is room, which on a full card is never. To compare, start anew.

F3 names what nobody shows any more and only stays while there is room "KEPT FOR LATER", beside the files' textures. It fills a card up to 1 GiB below what
Windows gives (one of 24 GB up to 3.3 GiB below), and goes first when anything needs the room; so it does not count where F3 decides whether to write the card's memory in red.

## Views

`views.rs`. The engine names a view by its number in one heap of its own; slot `n` of the card's heap is view `n`, written when the engine writes
the view's record. Programs read a table of words, one for each entry: the slot, or the short address of constants. The words of all persistent
views lie in the engine's order, so its ready tables need no copy at all. A table the engine puts together for a draw is a run of words of ours.

| slots | what |
|---|---|
| 0 .. 606,781 | the engine's persistent views |
| 606,782 | nothing (null) |
| 606,783 | the arena, raw |
| 606,784 .. +3 | tables, shifts, null, strides: the table every root signature has |
| behind | a ring for the views made for one draw |

A raw view on the PC begins at a multiple of 16 bytes; the rest is a shift, which stands in the word of a table and in `t253`.

### Records

The engine keeps a record of 32 bytes for each view and has its device write it (`Writer`). Ours (`records.rs`) are a tag, the kind of view, and all
that a view needs, with nothing to look up elsewhere. Copies of a record are as good as the record. The functions in place of the title's
streaming write views of handles without a device; they come to the same `Writer` (`pc_interop::own_views`).

**A record outlives what it is of.** The engine keeps copies in its ready tables and never says that one is old. On the console such a record shows whatever
is in the memory by then, which does no harm. Ours name the object, whose address is used again, so a record says which of the objects at that address it
means (`resources::Name`: 16 bits that count them). One that is gone shows nothing. (When a setting makes the engine set up its pictures anew, some
2,300 records of that kind are read in a second. Before they had the count, one of a stencil came upon a buffer, and the card's device was gone.)

**No view reaches the card that it could not make**, for it answers with the loss of the device: a texture is asked for its dimensions, levels, slices and
formats first (`Tex::view`, `Tex::target_view`, for the files' textures `files_card.rs`), and the card for the formats it reads buffers in.

**Places of single views go back late** (`given_back.rs`). The engine takes them from a list of free places and gives one back while lists that read it are
still on their way; on the console a counter of the queue holds it. Ours keeps what was given back for as many frames as the card may be behind and
then puts it on the engine's list: 1.3 million in five and a half minutes of driving between two places, at most 38,330 held at a time.

### Copies of records

**A persistent view is always in the slot with its place's number.** Many programs index the heap by such numbers out of the game's data, so nothing may
stand elsewhere, and nothing else may stand there.

The engine fills its ready tables with copies of persistent records. A place of a table need not have a view of its own then: it may **borrow** the slot of
the place it was copied from (`places.rs`). But the engine also makes views in one scratch place, copies them and uses the scratch place again. So a
borrower keeps to the slot only for as long as the view in it is made from the very words the borrower holds; it gets a view of its own before the
lender's slot is written with other words. Nobody borrows from a place that changed within the last 120 frames. (Without this rule a table named
whatever the scratch place held last: the sky's light came out orange.)

## Barriers

`layouts.rs`. Every texture is at home at both ends of every list of ours: in the layout `COMMON`, or in the one below. In a list, three things leave it: what shaders write
(the engine says so by its barriers and by first uses), targets while they are bound, and depth. A barrier of memory waits for everything before it.
A texture's change of layout names exactly what is done in the layout it is written in (`Layout::uses`): with "anything by anybody" on both
sides such a change costs the card 2.6 us, with the use named 0.5 us, whatever else is in the call (`barriers_cost.rs` measures it). With 2,000 to
3,000 changes a frame that was 1 to 1.6 ms.

**Where targets and depth rest.** AMD's cards keep them packed, and unpack the whole of one on its way to `COMMON`, which is a layout for every queue.
On an RX 6600, a target of 2560x1440 that is drawn into and goes home costs 47 us that way, and depth 51 us; by way of `DIRECT_QUEUE_COMMON`, which allows
the same on the graphics queue alone, 1 to 4 us each. So with AMD's cards, where all the title does runs on the graphics queue, that is home for targets and depth (`Tex::near`). (On an NVIDIA card
`barriers_cost.rs` shows no difference, so there it is not done by itself.)
It does with the added recording threads, which switch async compute off (`engine::threads::one_queue`) unless `engine::parallel` keeps it, with NVIDIA's cards alone; with the title's own five threads
(`DARNER_SUBRENDER_WORKERS=5`) home is `COMMON` for all. What only shaders write, the twins of depth and the files' textures rest in `COMMON` always. Lists
of ours that say their own barriers (`Recorder::aside`: the upscalers, Ray Reconstruction, the filters of fog and water) get their textures in
`COMMON`, the one layout the older barriers of AMD's and NVIDIA's libraries can begin with, and give them back in it. Neural rendering and Frame Warp
are given the title's finished picture in the window's list, which has no tracker: `layouts::lay_open` does it there. Streamline and XeSS are given copies of
ours, which rest in `COMMON`. `DARNER_PC_RENDER_NEAR=0` leaves everything in `COMMON`, `=1` does it with any maker's card, to compare the two.

**Depth beside a second queue.** `COMMON` allows no test against depth, so the graphics queue takes depth away and back for each run of draws that only test against it. The engine only
reads there, and lets a program of its compute queue read the same depth meanwhile, without a wait. A texture must not change its layout under a reader, and
an AMD card unpacks depth in blocks of 8x8 on that way. `DARNER_PC_RENDER_NEAR=2` lets depth rest in `DIRECT_QUEUE_GENERIC_READ_COMPUTE_QUEUE_ACCESSIBLE` instead (`Rest::Both`), where
the one tests and both read it: then it only moves when it is written. It is there for the dots in lit water on RX 6000 cards with five recording threads. That
this is their cause is a guess: nobody has tried it yet on such a card, so it is off. The log warns once if a compute queue writes such depth, for which this layout is no good.

## The recorder

`recorder.rs`: one for each context of the engine. It opens a list at the first command, compares the context with what the list has, and sets
what differs. A draw waits for a pipeline that is not made yet, up to five seconds (`DARNER_PC_RENDER_WAIT=0` leaves it out instead): the engine draws
many things once and keeps the result, and a draw that is left out is missing for good. The engine's own small object for a pipeline is made there and
then as well: for nearly all it draws the engine would put that on a list for a thread of its own, and leave the draw out meanwhile. Where the driver has been at one pipeline for more than half a
minute, no draw waits for that one any more: it may never be done with it, and every frame would wait its five seconds. What cannot be drawn is counted
by reason, and the first of each reason is logged.

The recorders of the engine's threads share no counts: each has its own and hands them in when a list ends. Adding to a shared one from eight threads
at each draw cost a third of the frame.

Corner cases that are the console's: rectangles are three corners (`Rectangles`), fans and quads use the engine's own index buffers, a part of
each quad of pixels is drawn by the program's own form for it (stage `Quad`).

## Pipelines before play

The engine creates every pipeline it has while it starts, some 84,000, and never says which it will draw with; it draws with a few thousand. The first
compile of a pipeline takes the driver 100 to 400 ms, and with `DARNER_PC_RENDER_WAIT` a draw stands still that long: the first visit to a place
stuttered for half a minute. So, as other games of the PC do it, everything is compiled before play and kept:

* **`compiled.rs`: what the driver made** (its "cached blob") is kept in `pipelines/pc/` of the cache folder: `pipelines.bin` with the blobs one
  behind the other, `pipelines.list` with a line of 48 bytes for each. Both only grow, a blob first and its line behind it, so breaking off costs one
  pipeline at the most. They begin with the card, the driver's version and the build of Direct3D (the program's own, `D3D12\D3D12Core.dll`; what
  one build kept another refuses, Windows' own too): with another one both begin anew. The name of a blob is made of the
  pipeline's description, its root signature and the digests of both programs, so a changed program makes only its own pipelines compile again.
  A blob the driver refuses is counted and made anew. From disk a pipeline takes about a millisecond, but only if its other half is there, too:
* **The other half is with Windows.** The blob has the first half of the compiler's work, five sixths of it. The code the card runs is the second. The driver
  gives that to Windows, which keeps it in a folder that belongs to the path of the program (`D3DSCache\<number>` in the user's `AppData\Local`), and
  no call says whether it has one. Where it is missing, a pipeline with a blob takes 14 ms in the middle and up to 660, and for each the driver's own threads
  ("D3D Background Thread") go on for 0.28 s behind the game's back. So `finished.rs` writes down the names of those that were made in a program at this
  path (`finished-<number>.bin`, beside the blobs). It begins with the time Windows' file was made: if somebody empties the folder, as Windows
  offers when it tidies up, there is another file afterwards, and nothing counts as finished.
* **And Windows' file is not always at hand.** It is a database that every lookup of the driver's goes through. While the game runs the driver compiles some
  programs again by what it saw of them, and puts them in there; once a minute or so Windows works 4 MB of its journal into the file, which takes 60 to 90 ms on
  this PC's disk, and whoever looks for a program meanwhile waits that long (`D3DSCache.dll` holds a lock; seen in the stacks of the long frames of 12-23). In
  22 minutes of driving this made nearly all of the longest frames. Seven of ten programs made in that time had been drawn with before and were only not
  there. So all of those are made at the start, and stay (below). For one a draw waited 20 ms and more for, the log says how much of that its thread was at
  work: next to nothing means that it stood at that lock.

  What was tried with 568 pipelines that had been drawn with, on one thread, each time in a program at a path the driver had never seen
  (`trial.rs`, 12-23, driver 621.47):

  | | made in | the driver's own threads |
  |---|---|---|
  | with our blobs | 27.5 s | 160 s |
  | the same program started again | 0.9 s | 1.4 s |
  | with blobs taken anew when the driver was through | 26.9 s | 157 s |
  | from a library of Direct3D's (`ID3D12PipelineLibrary`) | 26.9 s | 157 s |
  | started again without the driver's own file (`NVIDIA\DXCache`) | 0.9 s | 1.4 s |
  | started again without Windows' folder | 27.3 s | 158 s |
  | started again without blobs | 118.5 s | 1.3 s |
* **`ahead.rs`: what was drawn with** is written down in `drawn.bin` when a draw first wants it, and every two minutes which of them were drawn with
  since. The next start makes them, three quarters of what may stay (below), 15 of 16 on a PC with 32 GB or more, behind what draws wait for: what was drawn with last first, because that is
  where the player goes on.
  (The lists of the last minutes begin so that a version that does not know them passes over them. When there is too much of them, a start writes the
  file anew in the order they say.)
  What is drawn with for the first time where a player comes into a shop stands together in that list, too. So a draw that has to wait for one of its
  pipelines has the 64 or 128 beside it made as well (`Beside`, at most once a minute for each piece of the list, and only what is on disk). A draw asks
  for its pipeline when it needs it, so without this they come one behind the other: 64 of them from disk took 76 ms in the middle of twelve groups and
  134 at the longest, asked for together 23 and 48 (12-28, the test `what_draws_wait_for_pipelines_that_are_wanted_together`).
* **`usual.rs`: what runs usually draw with.** What a run draws with for the first time comes from disk in the middle of play, and may stand at the lock
  of Windows' file: up to 976 ms for one in a run of 12-24. But other runs were there before. So a build can carry the names of what those drew with whose
  lists were there (`DARNER_NATIVE_USUAL`, sixteen bytes each; the test `the_names_for_a_build` makes the file, what most runs have first), and a
  start makes these, too, behind what this PC drew with and within the same room, as far as they are on disk. Of the last 700 that run met, the
  lists of eight others had 656. To find 5,047 names in the lists takes 0.2 s.
* **Not all stay.** The driver has 0.3 to 0.5 MB of ordinary memory for a state, none of the card's. The engine's 84,000 are out of the question, and all
  that was ever drawn with grows with every hour of play. So 4,096 stay at the most, 8,192 on a PC with 32 GB or with 16 GB of which 10 are free as the game starts (or 7, if Windows has 20 to give with its page file), and 16,384 on one with more
  (`DARNER_PC_RENDER_PIPELINES=<n>`): once a second
  (`Pipelines::turn`, the thread `pc-pipelines`) those nobody wanted for longest go, but none that a draw wanted within the last minute. When a
  draw wants one again it is made from disk, in two thousandths of a second. The driver does not give the memory back to Windows, but takes it for the
  next ones (where 4,096 stay, 1,024 more do after each minute in which 256 went, up to 8,192, while 1 GB is free and Windows has 6 to give; with less than 3 to give it is 4,096
  again): 4,454 pipelines made one after the other took 1.1 GB when 1,000 could stay, and all of them together 2.0 (`ahead.rs` has the test that
  measures it).
  * A draw first notes the turn in the pipeline and then looks for its state; who takes the state away takes it first and looks at the note then. So one
    of the two always sees the other. A draw that finds none asks for it behind the same lock the state is taken away under.
  * A list does not hold on to the states set in it. One that was taken away goes when the card is through with all lists begun before that
    (`Submission::through`).
* **`prepare.rs`: the step before play.** What is kept is of use to one driver only, so a first start and every new driver leave nothing. The start then has
  everything compiled that the engine is known to create, and shows a window (`panels/waiting.rs`): how far it is, how long that takes, and "Play now" for
  whoever does not want to wait. What is done by then stays, and the next start goes on there.
  * Whether something is missing takes two seconds to find out (the lists have 111,000 pipelines, and each asks for its programs in the pack). From a hard
    disk it was 36, so the pack is read ahead there, in order: 6. Once nothing is missing, `ready-<number>.bin` says so (a number for each path the program
    was started from), with a name made of the card, its driver, the build of Direct3D, the pack and the lists, how long the list of what is kept was, and
    which file Windows had its half in. With that a start looks at six files.
  * Another process compiles: this program once more, from the same place, because of Windows' half. So what the compiler takes of memory goes with it. It
    runs below normal priority, on all of the processor's threads but two. The two share a page of memory: how many are done of how many, whether the game
    wants to begin, and at the end which files the driver and Windows have something of it in. If the game goes, the other one does, too, and one that
    gives no sign of life for two minutes before it has said how much there is to do is ended. Its log is a file of its own beside the game's
    (`...-pipelines.log`), and each one that follows a crash has another.
  * **When the driver's compiler crashes** it takes that process with it (`broken.rs`). What is written by then stays. In the shared page each thread also
    notes the name of what it compiles, and that outlives the process; so whoever started it starts another, which first makes what was in hand then,
    one at a time. A pipeline it crashes on alone, too, goes on a list, `broken.txt` beside the blobs, with its name and programs, and the log says so. What is on the list
    is not compiled, here or in play: what draws or computes with it is left out, as with one the driver refuses. The names are those of the
    blobs and the list begins with the same card, driver and build of Direct3D, so with another driver or another program everything is tried again.
    One the driver refuses after more than a minute goes on the list, too: a driver took all of the PC's memory and minutes over a program of ours, at
    every start again. And where it is one of ours that runs in the place of the pack's (`renewed.rs`), the pack's own runs again.
    Some older NVIDIA drivers refuse the 32 forms of one program at once, on RTX 30 and 40 cards, at every start: the pass that gathers the light of lamps. The pack
    has those in a second, plain form (MAKING_THE_PACK.md, form 3). When the driver refuses the usual form, that one goes on the list and the plain one is made in
    its place, in the same start; whoever has a driver that takes the usual form never sees the other.
    For the two isolated grass mesh/pixel pairs, the pack also stores `PACKED` forms (`form = 4`) generated on the player's PC by packing `TEXCOORD1`+`TEXCOORD2` (eight unpacked `f16` halves) into one `i32` constant row and unpacking them in the pixel shader via `attributeAtVertex.i32` + `SV_Barycentrics`. On NVIDIA cards with `BarycentricsSupported` (`DARNER_PACKED_GRASS=0`/`1` overrides), lasting pipelines prefer both `PACKED` halves when both are present and match, and fall back to both `USUAL` halves together if the driver refuses or crashes on the packed pipeline (`broken.txt`).
    So that no PC stands still over such a program even once, the process looks at its own memory ten times a second (`filling.rs`). With 16 GB, or with
    half of the PC's while less than an eighth of that is free (or Windows has less than 2 GB left to give), it ends itself with Windows' error for no memory.
    That counts as a crash: what was in hand is made alone, and what takes as much again alone goes on the list. (4,000 pipelines on 14 threads: 1.2 GB at
    the most, no more at the end than after the first thousand.)
    In play it is another question, for the game has 10 GB and more of its own there. So the game looks once a second at what the driver has been compiling
    for longest. When that is one pipeline for a minute, and since it began 4 GB have come to the process with little left as above (or 16 GB, whatever is
    left), the pipeline goes on the list and the game begins again without it, with its saves on disk. If the list cannot be written, the game only ends.
    (The longest of 1,043 pipelines that players' draws waited for was there after 3.3 seconds.)
    After 30 crashes, or three in a row that brought nothing, it is over, and the next start goes on there. Only an end by an error of
    Windows' (0xc...) is a crash; one that was ended from outside is none.
  * How far it is goes by what is left to do and not by how many: a pipeline whose two programs the driver has just had takes it 3 ms, the first of a pair
    220 on average and one of the large programs of compute 15 seconds. The driver's time goes with the length of a program's code
    (`Pipelines::work`: so many milliseconds for each KiB, by kind), and what is expected this way was within 5 % of what it took.
  * Where there is no list at all (a build of `darner.exe` without one, below), the pipelines of compute are compiled, for each is a program of the pack and nothing else (`alone`): 2,682, the very
    ones the engine creates. By `Pipelines::work` that is 2,909 s of a thread, 860 of them take more than a second each and have 83 % of it; on 14 threads
    some three and a half minutes. In a first session up to the world (12-23) they were 85 % of what was drawn with. What draws has a state besides its
    programs, which only the engine says: that is still compiled when it is first drawn with. Such a step never says that nothing is missing.
  * With less than a minute of one thread's work missing there is no window, unless it takes longer than six seconds. What this PC's own list has (below)
    is compiled beside the game, a few after each run. What no list had when the engine creates it is made at once, behind what draws wait for, the first 256 of
    a run (`met.rs`): in a session one of those held a frame up for 442 ms, compiled only when it was drawn with.
  * The window stays until the game's own is in front: otherwise Windows gives the foreground to another program, and the game begins behind that one.
  * `DARNER_PC_RENDER_COMPILE=<threads>` (1: all of the processor's but two) starts a process that only does this and ends, by hand as well.
    `DARNER_PC_RENDER_PREPARE=0`: the start does not look. `later: <why>` is darner.exe's: it looked just before, so this start and those the menu
    makes after it do not, and the log says why; Preload shaders and Clear shaders do not heed it.

  `render.pipelines` is made on the player's PC at a start (`darner pipeline-list <out>` by hand): from the list `darner.exe` carries and those the runs
  here wrote. The one it carries is handed in when it is built (`DARNER_NATIVE_LIST`) and has the hashes of the programs and the states the engine draws
  with, no program. `darner pipeline-list <out> --carry --from <list>` makes it: each pipeline once, sorted, all padding nought. It has 99,168, and all of
  the 83,498 that the engine created in a run here (12-24). In a build without it the game has to have been in its world once; until then only the
  pipelines of compute are compiled before play. A run lists the shadow maps' pipelines of one map size alone. The
  engine multiplies the clamp and slope of their depth bias, four values each, by 1024 / the size, and the command makes the other sizes' pipelines with
  the values and sizes it reads from the player's `game_scarlett_master.exe` (one known build). Measured on 12-23: one run's list of 83,506 became one with
  98,506 of the ready file's 99,168 (`--against <list>` counts them), and 5,000 for maps of 4096 that the ready file does not have.

  Known is what this PC saw (`created-pipelines.bin`, which grows with every run) and what any run saw (`<name of the pack>.pipelines` beside
  the pack, in the same format). It takes both: the engine makes nearly all of its pipelines while it starts, but some only where it needs
  them. A trip over the whole map met seven that a list of 83,600 did not have; the lists of four caches together have 99,168. In order of how much
  they are wanted: what was drawn with, what shares its programs, the rest, and at last the forms with the quad mask (what fades in or out is drawn with
  those) of every kind that was ever drawn with it, and of the world's passes (`ahead::WORLD`) also when nothing was drawn yet. Among those that are wanted alike, first one of each pair of programs, the largest first, and then all
  the others, which cost next to nothing by then; so no long one is left for the end, when only a few threads would have something to do. All 99,162 took
  8.5 minutes with 14 threads (on a Ryzen 7800X3D, 12-23), 3.2 GB of memory at the most and 2.2 GB on disk; breaking off and beginning again is fine.
  Six cannot be made: a pixel program without a plain form. Where the blobs are there and only Windows' half is missing (the program lies somewhere else
  now, or the folder was emptied), 111,426 took 2.9 minutes and 1.0 GB in Windows' folder.

  Making only what is likely to be drawn with is no way out: of 368 pipelines that a drive through the city met for the first time, 120 stood among the
  first 16,000 of that order and 139 among the first 64,000.

The driver keeps something of its own besides, in files that belong to the path of the program, too (`NVIDIA\DXCache`). Where Windows is
set up for developers a program can switch that off (`ShaderCacheControl`), but with it goes Windows' half, by which a pipeline from disk is fast: v2026.12.23.01
did so, and each took 33 to 72 ms there. So both are switched on (`driver.rs`), and names that version wrote down as finished count only if Windows' file is
large enough for them (`finished.rs`). The driver opens its file at the first pipeline it has
to compile itself, and reads it whole. With one of 4 GB, which is what compiling everything once left, the game stood still for 2.3 seconds in the
middle of play and had 3.6 GB less memory from then on; and it is of no use to us, as the table says. Hence:

* the process that compiles says at its end which files these are, and the game deletes them before the driver has opened them there;
* at every start the driver gets a small program to compile that it cannot know (`driver::wake`), so what it loads and opens, it does then.

`DARNER_PC_RENDER_KEEP=0` does without all of this.

**What a start costs can be tried** (`trial.rs`): with `DARNER_PC_RENDER_TRY=<folder>` the process of `DARNER_PC_RENDER_COMPILE` makes pipelines as a run does
instead, and writes how long each took into `trial.csv` there, and what it could keep of them into `trial.kept`. `_MOST=<n>`: so many of those drawn with
(1,000); `_PART=<from>-<to>`: of the step's whole order, on all threads; `_FROM=<trial.kept>`: with the blobs of another trial (an empty file: with none);
`_LIBRARY=write` or a file: with a library of Direct3D's; `_WAITS=0`: ends without waiting for the driver's own threads. It says nothing true about a first
time in a program at a path that was there before.

### Samplers in programs

Most of the game's programs have samplers of their own ("static" ones, in the root signature). NVIDIA's driver has a table of all different ones, in the
order it hears of them, and what it compiles has their places in that table in it. So has what we keep, and the driver takes it in the next run
whatever the places are then: the pipeline reads through other samplers, and neither an error nor the log says so. (Seen as few colours and
blotches on faces: the table the last pass looks colours up in was read without mixing. The driver's own files do not have this mistake.)

Hence `sampler_places.rs`: the 27 samplers of the game's 27,649 programs are named to the driver before anything else is made with the device, always in
one order, and stay. **The list may only grow at its end.** A pipeline with a sampler that is not in it is not kept. And because somebody else may
have been first, an overlay or a mod, one program is kept with the others (`places.bin`) that reads through all 27 and has to read what it should;
if it does not, the kept pipelines are left alone in this run, and the log says why. That takes 5 ms.

Under Wine what we keep is only a reference into the driver's own files, and there a signature does not name its samplers to the driver where that has
`VK_EXT_descriptor_heap`: vkd3d-proton hands them over with each pipeline. Then the places are given in the order our threads compile, another one in
every run, and every start compiles again. So with NVIDIA under Wine each sampler of the list also gets a small pipeline of its own first (`meet`).
Not tried there by us; `VKD3D_CONFIG=no_descriptor_heap` does the same from outside.

## Structures for rays

On the console the engine builds these with programs of its own, in the console's format. Ours are the card's: `rays.rs` (memory and what is in it),
`structures.rs` (the builds), `hooks_rays.rs` (the engine's fifteen places: memory, sizes, release, files' structures, and the build, copy and unpack
functions of both kinds of contexts), `shaders/rays.hlsl`.

* **Memory.** The engine asks for memory for a structure and gets an address of a reserved buffer of ours (2 GiB, filled as it is dealt out). It is
  the card's own address, so the engine's instance descriptions and views name the right structure without any translation. Sizes come from the
  driver. The same numbers are reserved among the processor's addresses, with nothing behind them (`apart`): the engine names a file's structure by
  where the file lies until there is one of ours, and a file at a structure's number would pass for ours and never be built.
* **The engine's arena.** Structures that change each frame lie in one stretch the engine deals out itself; it gets a stretch of the same buffer.
* **Structures of the game's files** are in the console's format. What we build comes from the geometry the file's record names, at the time the
  engine asks for the copy.
* **They end up as small as they get.** The builder asks for more than twice what such a structure needs in the end, and says so only when it is built. So the
  address the engine gets for one is a name: 512 bytes at the beginning of the buffer, with no memory. The structure is built at its full size at the
  front of the buffer; six frames later its smaller size is known, it is copied to the other end, where those that stay lie together, and six frames after
  that the list of places says so (the entry behind the name's own). The build of a structure of instances, which goes through that list anyway, puts
  the place in for the name. One of instances that was built before still names the old place, and the engine goes on reading some that it
  no longer builds: for hundreds of frames while a world loads, and for the rays of shadows in play. So an old place is kept until each of instances that is
  in use was built again; one of more than 64 instances that was neither built nor read for 600 frames does not count. One of at most 64
  instances that was not built for 60 frames is built again by us once something has moved, out of its descriptions, which are kept: into memory of
  its own, and programs get it when the card is through with it. Else a town that goes by would wait for it. That is so whether it is read or not: after a
  long pause, in which nothing is built, the first frame reads it at once. If more than 256 MiB wait, the oldest go anyway, and what is older than
  that shows nothing until it is built again. The log says how many MiB waited at most, and how many did not. Structures that are brought up to date stay as they are.
  A size, a copy and a new structure of instances count only once their list was handed over (`handed.rs`): of a list that never runs nothing is there,
  so it is asked for or copied again. Frames count only when the card is through with the lists from before (`ends.rs`). Where there is no memory for the
  copy the structure stays as it is, rays hit it there, and it is tried again 60 frames later. That is so on AMD's cards, where it was measured; `DARNER_PC_RENDER_SMALL_FILES=1` does it on others too, `=0` on none.
* **What builds work in** (unpacked triangles, the builder's notes) is one buffer of 64 MiB for all recorders of the graphics queue: their lists run one after
  the other, and each batch of builds waits for all before it. (Until 12-30 each had its own: six, with 192 MiB.) A recorder for a compute queue has its own.
  If a build needs more, a larger one takes its place, and the old one stays until every list that was given it was sent or thrown away (`handed.rs`).
* **Packed geometry.** Triangles packed by the console's tool and positions of 8 bytes are unpacked on the card before the build
  (`triangles`, `corners` of `rays.hlsl`).
* **Corners.** One program (reflections) also looks up where the corners of the triangle lie that a ray hit. Each structure of triangles has them
  in a pool (`u254`), and a top level has a list, one word for each instance, of where (`u248`, `u249`). The word is `all ones` where there is
  none: the program has a path for it.
* **Smaller copies.** A finished size is written into the engine's own buffer for it; nought there means "not yet, ask again". On NVIDIA cards an update
  neither carries the flag for this nor asks for a size: the driver may hang.
* **AMD's cards** (`Rays::may_be_updated`, `at_once`): a structure of instances is always built anew, never brought up to date, and so is one whose
  flag for a smaller copy is another than at its build; both can stop the card for good. On RX 6000 cards at most four builds run beside each other, and
  nothing of ours beside them.
* **What cannot be built** becomes an empty structure and is counted, so that rays come through.
* **An entry's address says nothing about which structure it is.** The engine keeps its entries (one a structure) in two pairs of hash tables and
  carries those in use over from one half to the other each frame, so the place an entry stood in belongs to somebody else soon after. What was not
  carried over goes on a list, and the function that works that list off is the only one that gives a structure of a file back. Ours are given back
  there and nowhere else (`hooks_rays.rs`). (Until 12-22 a structure was also given back when a new one came to the same entry: other builds
  got its memory while instances still named it, and in some runs a piece of far scenery stood over the street and kept the sky's light out.)
* **As many materials as on the larger console.** The engine has a list of the materials of all that rays may hit in a frame: 16384 on the larger
  console, 8192 on the smaller one. What finds no room there is left out of the frame, and its structure is given back; a frame later it may have
  room again, and is built anew. In some places runs with the smaller console's settings built some 7000 structures of files a second for minutes
  (with the other's hardly ever, and then for seconds), while something behind glass came and went from frame to frame. That this list was the
  reason is likely, not proven. One function says how many fit (the tables are made by it as well); it says 16384 for both now. The log's line on
  structures tells how full the lists were (`State::how_full`).
* **As much room for structures as on the larger console.** The engine also counts how much memory the structures of a frame take, and leaves out what goes
  past 250 MiB with the smaller console's settings. In an apartment with a view it asked for about 252: two large structures of files took turns, one
  given back and one built anew nearly every frame, for as long as the player stood there. That took 1.5 ms of the card's time, and 50 MiB more memory
  than with room for both. Now it is 500 MiB, the engine's own number for the larger console. That is a limit, not memory: only what is dealt
  out has some. (On the way to the same room up to 327 MiB were asked for.)
* **Fewer new structures of files in a frame.** The engine lets 256 be new in a frame, and 512 while a place loads. Ours are built at their full size
  and made smaller some frames later, so with a place's 2,000 within a few frames nearly all of them were there at full size together. Now it is 32
  with the smaller console's settings and 64 with the larger one's, and twice as many while a place loads. With 32 structures took 590 MiB at the most
  on the way into an apartment instead of 990 to 1,050, and the last of them was there about 1.3 s later. What finds no turn is asked for again in the
  next frame, in the order the engine comes to things, not the nearest first; until then rays do not hit it, and nothing coarser stands in for it. The
  log's line on structures tells how many were new in a frame and in how many frames there were as many as may be. Where a mod changed the number, it stays.
* **Lists of instances are cleaned** all the same, as a guard: a card's builder may never come back from an instance whose address is no structure.
  The build takes a copy of the list, in which `instances` of `rays.hlsl` has struck out (address 0) every instance whose structure is not a
  built one of ours or that lies nowhere. The list of places tells: `all ones` is "no structure here", one less is "a structure without
  corners". A structure of instances counts as none: one may lie where a structure was given back whose address an instance still has, and with it
  the card's builder made a structure no ray hit anything in. The entry is marked when the memory of a structure that was given back goes, six
  frames later: the engine gives one back a frame or two after its last use, and the card may not have built that frame's list yet. (Until 12-24 it
  was marked at once: what the structure belonged to could be missing from that frame's reflections.) With the crash record on
  (`DARNER_D3D12_DRED=1`) each such instance is counted with its reason: there should be none.
* **Addresses as numbers.** The 13 programs that trace also read their structure's address (they compare it to tell what a hit is in). The word
  comes out of the same view (`Source::Address`).

A program names a structure by a view in a table; it is bound as a root view (`t248` and on). `rt_pack.py` of the notes puts these rows into the
binding data. The setting `ray_tracing` = off (`DARNER_RAY_TRACING`; `DARNER_PC_RENDER_RAYS=0` does the same) builds nothing: every structure is an empty one,
and the engine is told that one of geometry takes no memory, so it keeps none for them. It counts from the start of the program.

**Programs written by hand take a table's word as a view's number** wherever they do not read constants with it. The binding data has to
name those entries (`slot_views`), or the recorder hands out the short address the other programs understand as well, the program looks up
an empty view and reads zeros. Six of the 13 are such programs. (Until render-3.pack those rows were missing: every ray of the reflections and of the shadows that go with
them began at "not a number", which looks like glass that reflects nothing but sky.)
Which entries those are is read out of the compiled program (`table_reads.py` beside the pack's tool): every load from t252 is followed back to the word of `b0` and the entry it belongs to, and
an entry counts as "a number only" when nothing asks for its top bit. All 64 programs of the game that trace rays are written by hand or converted and in the pack since render-4.pack, with them
the six that do not convert at all (their data comes from their `.interface` files), so no program of the game is missing.

What to look at when rays go wrong: `DARNER_PC_RENDER_LOOK=rays` with a `shot` keeps all structures of the frame, each one's life (`-past.txt`), the lists of
instances and the corners.

## Light the player leaves out

`light.rs`. Some of the engine's passes are known by the sums of their programs, and a draw or dispatch with one is not recorded while the player wants it so:
shadows of far lights by rays (`distant_rt_shadows`), the light in the depth of water (`water_light`), and the heap's defragmentation with the shimmering air
(`leave_out`). What they write stays as it was. Without rays the memory of the layer one sees through is left out as well: glasses glow indoors with it.
A left-out draw counts as `left out` in the log's line of counts.

## Light without rays

`estimate.rs`, `shaders/estimate.hlsl` (from Darner's `ambient.rs`, `mirror.rs` and `light_records.rs`). With `ray_tracing` off the engine's rays find
nothing, and its programs leave the sky's light or none where walls, floors and lamps should give some. Programs are known by the sums of their code, and
passes of ours follow right behind them in the same list; with rays on none of this runs.

| Behind the engine's program that | Ours | Setting |
| --- | --- | --- |
| keeps the light surfaces send out | adds it up in 64x36 cells, and their slow mean | |
| resolves the light from others | gathers the cells at 160x90 points and writes the light of each pixel in place of the engine's | `light_estimate` (0.8) |
| the same | writes one grey light everywhere instead | `neutral_probe` (off) |
| lights the air, and the layer one sees through | no brighter than a multiple of the light around | `fog_cap` (1; for the second always 1) |
| gives reflections without a hit the sky | the sky is left out; with the setting, the gathered light along the reflected ray | `reflection_estimate` (off) |
| gives the rays of its probes the sky's light | what was seen where each goes; then nothing is put over the light of surfaces | `light_estimate` (0.8) |
| measures light at places (a phone's screen has its light from there) | no less than three times the light around | |
| makes a mirror's mask, then draws the sky into the mirror's view | the light around on the colours of what the mirror shows | `mirror_light` (1) |

The light of surfaces is the engine's own work: its probes on the screen send out rays, and all it does with what those find (into the probes, over the
picture and the frames, into cloth and what is thin) runs without rays too, where every ray finds the sky. So the pass of ours goes behind the program that
gives those rays the sky's light, and gives each the light of what is where it goes. That is known from 32x32 directions of the world around the
camera, which keep the light that was seen there and how far off it was: a ray goes on until it is behind that. Past all of it is the sky, which stays as
the engine has it. Where nobody has looked yet it is as beside that, but half as bright and no brighter than the light around, as a guess with a window in
it lights a whole room. What stands alone before the camera, as the player does, is left out for what is beside it. When the camera has gone 0.2 metres all
of it is looked at anew from its new place, or the road seen from below would stand before the sky for a camera that went up. A ray that goes behind
something, as behind the wall beside a door, does not end there but gets the light of the room it goes into. Reflections find in the same directions what is
where they go. The camera for this is in the constants of the engine's programs.

Where that program did not run for 60 frames, or something it reads is not what we know, the light is put over the picture instead, as before. `probe_light`
(on) at off does that everywhere, to compare the two. A frame or a few without answers change nothing: the lists are recorded by several threads, so the one
that resolves the light may come first, and what no lamp lights went dark at night for as long as that was so. The line of counts says how often it was.

The gathering is the dear part: each of the 160x90 points goes through all cells, and so do up to three other surfaces beside each. Those three
(`gather_more`) are for the light over the picture alone, so they are only gathered in front of it. The points' own surfaces are always gathered: the air,
what one sees through, reflections and mirrors read them.

The settings count from the next frame on; their variables are `DARNER_AMBIENT`, `DARNER_PROBE_NEUTRAL`, `DARNER_AMBIENT_AIR`, `DARNER_AMBIENT_SPECULAR` and
`DARNER_MIRROR_AMBIENT`, with any number. Water keeps the sky it reflects. The log says once for each program
`light estimate: follows the engine's program that Resolves, 2560x1440, at 0.8`; if a program takes the depth from the heap by its number instead of
at a register, as ours for AMD's cards does, it is looked for among those numbers too; if something is not where it is looked for, the reason is among those
of the line of counts and the engine's light stays.

## Light by paths (VIPT)

`render/vipt.rs`, F1 > Picture > "VIPT — Experimental", off by default. It is a hybrid: the engine draws its surfaces and shades the picture at the end as ever, but the light
that falls on each pixel, what each mirrors, the light of lamps and the sun's shade come from paths of ours. Those go through the structures the engine builds for its own rays
("Structures for rays"), with its materials, textures, lamps, sun and sky. NVIDIA's Ray Reconstruction makes a picture of it, so it runs only with DLSS, Ray Reconstruction and ray tracing on.
It turns Ray Reconstruction on with itself (`rr::need`; the player's choice for it is kept), the other two not.

* **Queues.** The passes share one buffer on the graphics queue. A start with VIPT on leaves asynchronous compute, parallel compute and the split phases off
  (`vipt::begins`). Turned on later, with parallel compute active, or asynchronous compute on the original recording threads,
  VIPT leaves the engine's light in place and gives the reason in F1 before making its pipelines. CPU recording offload is separate. Its queued bindings are
  flushed before VIPT issues direct commands. In comparison the divider is an interface panel, outside the lighting and Ray Reconstruction histories.
* **Where it stands.** `vipt/record.rs` is a part of the recorder. Before some of the engine's dispatches ours take over what was bound for them (materials, lamps, sky, surfaces); at the
  final gather of its light probes the frame's paths are made; behind the passes that hand light on, ours is put where the final shading reads it. `vipt/tracer.rs` has the order.
  The engine's programs are known by the hashes of the pack.
* **Raw mirrors.** With Ray Reconstruction the engine may resolve its mirrors without earlier frames (`rr/filters.rs`), by other programs. Ours stand behind those as behind the usual ones,
  and after what `rr/own.rs` does there; `rr/energy.rs` is left out where ours is. Water's surface and depth are taken where its rays begin, as only that program has them in both.
* **What ours find where.** Such a program runs on the engine's two tables with a root signature of its own. `vipt/places.rs` says for each register which entry of which table it is,
  not how the pack binds the engine's program, and refuses a program that reads what has no place there. Programs that need nothing of the engine's binding index the view heap themselves.
* **What is left out.** In a frame whose light is ours the engine's probes and its rays for mirrors do not run (ten programs, and the one of two for the mirrors that runs). Whether it is ours is known from the last gather
  (`Here::runs`); a frame that stands back leaves nothing out from the next one on.
* **When it stands back.** What lasts is looked at once a frame (`Here::turn`): the programs, the card, Ray Reconstruction, the size of the picture against the card's memory, the pipelines.
  The rest is looked at in the frame (`begins`, `scenes`): that Ray Reconstruction made the last pictures, that the structures were named in these frames and are built. The row in F1 says which.
* **What it holds.** One buffer of 440, 629 or 960 MiB by the size of the picture before DLSS, three small ones, the pipelines, and eight textures for Ray Reconstruction. They are made by a thread when it is turned on
  (a driver takes a minute or more for the programs the first time) and go when it is turned off, once the card is through with the lists that may use them. Turned off by its key they stay for a minute (`COMPARES`), without a dispatch or a barrier of ours:
  whoever presses it wants to see both lights in turn. The note of the key says that it is on when the first frame of ours is made, not before (`Here::news`).
* **Room on the card.** Windows puts memory made on a full card into the machine's and leaves it there, where the passes take thirty times as long. So the large buffer is asked for first
  (`limit::ask`: textures nobody shows make room), made in a heap that is not resident, given the highest priority, and only then made resident (`vipt/world.rs`). It waits
  1.5 seconds for room with 256 MiB to spare, then takes room with 64, and after twelve seconds what there is.
* **Beside the game's own light** (`vipt_split`, Shift + End): the programs leave the left half of the picture alone (word 5 of theirs), so nothing of the engine's light is left out in those
  frames, its haze stays on both sides, and the card makes both lights. What is left out and what the programs are told is looked at once a frame, so the two never disagree.
* **What is kept from frame to frame** is let go when the size, the profile or the light's owner changes. A camera that jumps is seen by the programs themselves.
  So it is, several times over the 22 seconds the sky takes to follow, when the game's clock leaps by more than twenty minutes (a night slept through, a scene's `clock`): the light kept of
  the old hour would stay in the haze for about a minute. Generated pictures take no part.
* **Ray Reconstruction** gets eight guides in place of the engine's (`vipt/guides.rs`), in the same list right before NVIDIA's call. When the light changes hands its history begins anew.
* **What it did** is in the log's line of the recorder ("VIPT: ... frames of ours"), and every ten seconds or so what the programs themselves counted (`vipt/looks.rs`), read without waiting.
* **The cache** has nothing of it: its pipelines are made as those of our other passes are, and no program of the engine's changes.

## Filters of our own

`smooth.rs`, after PengVIn's filters. Two of the engine's steps make a picture of a few rays a frame and lean on the frames before for the rest. Ours run
right behind them, over what they wrote, in a list by itself (`Recorder::aside`). Whatever is not as it has to be (a texture that is not found, another
size or format, a camera that is none) leaves the engine's picture as it is, and the log says once why. Fog and smoke is on by default (F1 or
`DARNER_FOG_FILTER=0` turns it off); what water mirrors is off until the player asks (F1). Both count at once.

* **Fog and smoke** (`smooth/fog.rs`, `fog_even.hlsl`). The engine traces one point in four of them in a frame. Where the light in them moves, new points
  and old ones differ in a pattern that comes again every four points. Five points in a row with the shares 1, 2, 2, 2, 1 of 8 have it no more, along rows
  and then along columns; a neighbour whose depth is more than two hundredths of a point's apart counts for nothing, and less than that for less the
  farther it is, so edges of what stands in the fog (or what hides part of a beam) stay and a beam does not spill onto a person in front of it. Two
  rounds run: the second evens out what the first leaves in the beams of local lights, which one round left as blocks. Only the picture the engine goes
  on with is changed, not the one it keeps for the next frame. The program is found by its hash: `db967f7b25eba39a` and `e1a4af1d3785a7ab` for the
  whole picture, `982f3cccd5c04294` for tiles, which runs behind `d9978c76c746d809` (the tiles where something hides part of the fog). For tiles all
  textures are one entry further in the table.
  On cards of the RX 9000 series one point of each block of 8 by 4 that the engine traces comes out too bright and blue: a grid of dots over the fog,
  the same place of the block on every such card seen. The cause is not known. There the first run holds each point to the least and the most of the
  sixteen around it half the way to the next dots (8 across, 4 down; one is up to 7.5 by about 4, also while the camera stands), which takes the dots out and leaves beams. It hides the fault,
  it does not mend it (`DARNER_PC_RENDER_FOG_DOTS`).
* **What water mirrors** (`smooth/water.rs`, `water_gather.hlsl`). The engine sends one ray for each four points of water and blends the frames before over
  them (`9a33a94e28209a2f`). Ours takes for each point the rays around it that fit the slope of its own wave, and its own light of the frames before from
  where that wave was, held to what the rays around it say. The camera of the frame before stands in the engine's constants (at 0x1a0). Two pictures of 8
  bytes a point are kept for it. Not with Ray Reconstruction, which wants the rays as they are. With a ray for each point the engine uses another step
  (`441c0b3940ddfa2d`); that one is left alone.

What they take of the card at 2560x1440 (`what_the_filters_cost`, a measurement to run by name): 0.04 ms for fog, 0.05 ms for a picture without water, 1.1 ms
where all of it is water. Fog and smoke has been looked at in the game; what water mirrors has not yet.

## Copies

`transfer.rs`: clears with the values the engine keeps for them, copies between textures, buffers and rows of texels in memory, and queries with
heaps of ours whose answers go where the engine reads them.

## Submission

`objects.rs` (what the engine takes for the console's queues, lists and fences) and `submit.rs` (what goes to the card).

The engine's lists are the order. A list of the engine's is an object of ours with a row of orders in it: run this list of ours, wait until a word is at
least so much, write a word, tell when the card is here. Our recorder's lists are filed there as they end; the waits and writes come from the
engine's own code, which calls the list's methods for them. When the engine gives a list to its queue the row is taken out at once: it uses the list
again right after the call.

The queues: one for graphics and four for computing, each a queue of the card's. `Submission::go` works the rows off: what follows one another without a
wait goes to the card in one call (110 calls a frame before, about 5 now).

* **Words.** The engine's waits compare for "at least", and its values only rise; each word is a place in the title's memory. A write behind work of ours
  becomes a signal of the queue's fence, and a wait for that word a wait for the signal, on the card. A wait for a word the processor writes
  (one a frame) holds that queue's row back until the word is there.
* **Whoever sleeps on a word has to be woken.** On the console the engine's threads watch the memory of a word; here they sleep on it (`Word::wait`, in
  place of the engine's `+0x4FB0A90`), so `Word::reached` stores and wakes. Without the call they woke by their time-out: 40 frames a second
  instead of 47. The log says how many waits ended which way; "not woken" has to stay at nought.
* **Allocators.** The engine has an object "memory for lists" for each page of its arena (216 for each kind) and nobody there checks for an empty
  pool. Two noted on one page are one too many when many threads record, so `tokens.rs` gives the older one back. Ours are only there to be asked for: the
  allocators of our lists are the recorders'.

What this brought: the frames of a still camera follow each other within 0.1 ms (2.3 to 2.8 ms before), and computing beside the graphics works
(50 frames a second at the beach against 47 without, with five recording threads instead of eight).

## Present

`present.rs` knows when a frame ends, `screen.rs` shows it. When the engine calls its queue's present, on the thread that feeds the queues, one small list
draws a triangle into the next buffer of the window: the engine's picture, its interface over it, the panels, and for a test scene a copy to read back.
Then the window's present (`screen.rs`; the window itself is `system/window.rs`). The picture's
buffers are ours, three of them. HDR is the player's setting and changes the buffers' format and the last step of the shader (`shaders/screen.hlsl`).

`canvas.rs` says where the picture lies in them. If the window has another shape there is black beside it (`stretch`: it is stretched instead). If
the engine draws a larger picture than the window is for (`supersampling`), or than the screen the window is on, a pixel is the mean of what is under it, as
light: the buffers are never larger than the screen, so that neither Windows nor the display's own hardware has to make them smaller. Beside an interface that
is narrower than the picture all is black while a menu stops the game (`pause_bars`), and the engine's bars of its scenes go on there. A picture of a
size the engine does not have gets into its list of sizes (`engine/shapes.rs`).

### HDR

`render/hdr.rs`. The engine asks once, as it starts, whether its picture goes out in high dynamic range. With the setting `hdr` (`DARNER_HDR`; off by
itself) and HDR on in Windows for the screen the window is on, it is told so, with the screen's darkest and brightest. Then the window's buffers are
HDR10 (ten bits a colour, PQ, BT.2020) until the program ends. Otherwise nothing changes, and the log says why. Windows' own switch is never touched.
`DARNER_HDR_PAPER_WHITE` (80 to 500 nits, 150 by itself; the menu changes it at once) is how bright the interface's white is, `DARNER_HDR_MAX_NITS` stands for the screen's brightest,
`DARNER_HDR_MIN_NITS` (0.0001 to 10) for its darkest.

### Reflex

`render/reflex.rs`. On an NVIDIA card the driver may hold the engine's thread before each tick of the game until the card can take the frame the tick
makes, and it is told where a frame's simulation, its lists and its present begin and end. The frame's number goes from the tick over the turn of the
frame heaps and the thread that draws to the one that feeds the card. The setting `reflex` (off, on, boost; `DARNER_REFLEX`) counts at once. The log says
how often and how long a tick waited, and how many presents had a tick's number.

While we make pictures between the engine's, the driver takes each present of the window for a frame: it reckons with half of one and never holds a tick.
(Telling it of the window's queue, or marking the presents on it, does not help: v2026.12.24.04, driver of an RTX 5070.) How long a tick waits is our own
reckoning then (`render/lead.rs`), and the driver's low latency mode is off for as long, and `boost` with it (a player's RTX 40 held
pictures back at 3x when it was asked for boost alone). A tick begins sooner than the card is through with the frame
before, by a lead that follows how early the lists were and how much that varies; a frame takes no longer than 1.75 times what lies between two frames; and
ticks are kept as far apart as the card works on a frame. A frame the card is through with before it is handed over counts as well: left out, the next
tick waited for one frame too many, and the card stood, again and again. At 2560x1440 (RTX 5070, DLAA, 2x) over the city: 74.0 to 45.7 ms from the tick until the card is
through, for 38.2 to 36.5 frames of the engine's a second. While Streamline makes the pictures its own sleep is asked. On a card that is not NVIDIA's
there is no wait, as before.

With the compute beside the recording threads (`engine::parallel`) the reckoning is ours always: while Streamline makes the pictures, and while nobody does. Streamline still has the mode on, because
it generates nothing without it, and its sleep is still called; but the driver behind it is told to hold nobody, so that sleep ends at once. If the
driver refuses that, the wait stays Streamline's. `boost` rests as long as the wait is ours. At 2560x1440 (RTX 5070, DLSS quality, NVIDIA's 2x) in the city, from the tick until the
card is through: 36.9 ms without either, 40.5 with parallel compute alone, 38.9 with our wait alone, 34.9 with both; a frame: 23.9, 21.5, 22.2 and 21.0 ms.

What the player wants of the finished picture stands in `laid.rs`, and the same draw does it. `exposure` multiplies the light of the engine's picture, on a
screen in HDR in nits, on another one with a gamma of 2.2; the interface and the panels stay as they are. `color_temperature` multiplies
red and blue of the same light, one up and one down, so that grey stays as bright as it was. `hud_scale` and `hud_placement` are for the radar: the
lower left corner of the interface's picture (a fifth of its width, a quarter of its height) is laid down larger, smaller or further left than the rest.
A menu may have something in that corner, so this is done only while the engine draws into the texture its radar has for itself. On a picture wider than
the interface, that lies in the middle in its own shape. At 3840x2160 the interface has no picture of its own, and neither option does anything, unless Frame Warp
or frame generation was on at the start: then it gets one there too, for 64 MiB of the card's memory (`settings::load`), and neither Frame Warp nor the generated pictures move it. Only those two decide that. With both off, everything
else that wants the interface apart from the scene still gets both in one picture at this size: DLSS 5, and `DARNER_HDR_PAPER_WHITE`,
which then does not reach the interface.

On an output wider than 16:9 the interface's picture is as wide as the output (`engine/budget.rs`: 7680x2160 for 5120x1440, 64 MiB more on the card), and
`engine/wide_interface.rs` has the engine use all of it. Until then what stands beside something in the world was too close to the middle: the engine works
out its place for the whole picture, and the interface lay in the middle 16:9. The radar is where the game puts it then, at the left end, and its two
options are left out.

### When generated pictures are shown

`screen.rs` (`Front`), `screen_generated.rs`, `Pace` in `generate.rs`. While we make the pictures ourselves, the window's buffers belong to a queue of their
own with a high priority. On the engine's queue a picture whose time has come would wait for all the engine has sent since, and with a card that has all it
can do, that is a frame or two. A thread of ours shows a frame's pictures at even steps from when the card has made them; the steps are as long as the
card takes for a frame lately. A high priority does not break off what the card is at: a long piece of work (a large effect, neural rendering) keeps a
picture waiting for what is left of it, and at 6x a step is only 7 ms. So each picture is drawn into the window's next buffer as soon as the one before is
shown (`draws_ahead`), and only handed over at its time. If another one is due by then, that one is drawn over it. Up to three frames wait, each with textures of its own. What is not generated (a menu, a film) goes by the same queue, behind
the engine's drawing and before what it draws next. Without generated pictures, and with Streamline, there is no such queue. The buffers are made anew when
that changes, but not for a cutscene.

The test `generated_pictures_come_evenly_on_a_busy_card` measures it: with 26 ms of work a frame and the processor two frames ahead, half of the pictures
came right behind the one before when all went by one queue, and none do now. (Copies are its work, not the game's own drawing.) Half of the work is
programs of 5 ms each, or of `HUSTLER_DLSSG_LONG`. On an NVIDIA card at 6x with 38 ms a frame, the middle eight of ten pictures came so far apart:

| pieces of | drawn at their time | drawn ahead |
|---|---|---|
| 2 ms | 4.2 to 9.1 ms | 6.7 to 7.5 ms |
| 5 ms | 0.0 to 12.3 ms, a fifth right behind the one before | 6.8 to 7.6 ms, none |
| 10 ms | 0.0 to 17.6 ms, a third | 4.7 to 10.0 ms, one in twelve |

The log says it every ten seconds (`even.rs`), and for how many pictures the card was not through when their time came.
Whether what is seen moves evenly from each picture to the next is another matter: some rows of them are compared now and then (`steps.rs`), and the
log says how much of the change comes with each. 33, 33, 34 is even at 3x; 50, 1, 49 are two made pictures that are nearly alike.

From 3x on DLSS makes its pictures on a compute queue of its own (`Beside`), and Frame Warp turns the picture they are made from there too. On the engine's queue the next
frame's drawing waited for both. The engine's queue copies the picture, depth and movements for it and goes on; it waits only where the pictures of the frame
before are not made yet. They are made while the card draws, so they are there later and at less even times: up to four frames wait instead of three, and a frame's
pictures may wait a whole step for the last ones to have had their time, not half a step. The log says "frame generation: DLSS makes its pictures on a queue of its own". If DLSS fails there, that is said, and they are made on the engine's queue until the next start.
FSR's are made there always, and so are DLSS's under Wine, where the other was not tried, and DLSS's at 2x: the queue gave 4.1 % more frames a second at 3x and
nothing that could be measured at 2x (RTX 5070 Ti, 3840x2160). It is made when the player goes to 3x and goes when they go back; the frames that wait are over
first (`the_number_of_generated_pictures_changes_while_some_are_on_their_way`: needs the card and the library).

`a_compute_queue_makes_the_same_generated_pictures` (needs the card and `DARNER_DLSS_PATH`) compares twelve pictures at 3840x2160 from both kinds of queue: the
same to the last bit on an RTX 5070 Ti.

Streamline does not get such a queue. It holds up the queue that presents, which is the engine's, and with one for presents alone the engine's stood 1 ms a
frame less with work there, but 1.8 ms more without: 37.0 frames a second instead of 38.2 (RTX 5070 Ti, 3840x2160, two flights each).

### Frame generation through Streamline

`render/streamline.rs`. DLSS's pictures come from our own path (`dlssg.rs`, shown by a thread of ours: `screen_generated.rs`) or from NVIDIA's Streamline, which
makes them and sees to their times at the window's present. F1's row "Frame generation pacing" (`fg_backend`, `DARNER_FG_BACKEND`) says which, from the next
start on. It is settled once, before the card is opened, because Streamline has to be there by then; never do both make pictures.

* Automatic: Streamline on an RTX 40 or 50, if DLSS frame generation is on and the upscaler is not off at the start, and `sl.interposer.dll`, `sl.common.dll`,
  `sl.dlss_g.dll`, `sl.reflex.dll`, `sl.pcl.dll` and `nvngx_dlssg.dll` are there, Streamline's five signed. They are looked for where `DARNER_STREAMLINE_DIR`
  says or in `streamline` beside `darner.exe`, then where DLSS's libraries are (`nvidia_files.rs`). Else ours. Ours too with the RTX 40's unlocker on (Streamline
  stays at 2x with it), with Frame Warp on, and under Wine.
* `streamline`: tried on any NVIDIA card. `darner`: ours, and nothing of Streamline is loaded.
* An RTX 20 or 30 has it only with the row "MFG Unlocker" on and that mod's own file (`mods.rs`), which is loaded before Streamline.
* Turned on in F1 after a start without it, frame generation is ours until the next start.

When the engine makes its pictures anew (another resolution or quality of the upscaler, and many other settings, in the same size too), it goes off with all it
has and comes when the world has been calm for three seconds, as at the start: NVIDIA wants it off meanwhile, and with it on some players lost the card then.

The queue for graphics is then the one behind Streamline's, and the window has four buffers, made by its factory. Before each present it is told the frame's
constants (camera, jitter, scale of the movements) and given depth, movements and the picture without interface and panels, if there are any over it. Reflex and its
markers go through it, and Reflex is on while it generates, whatever the setting says. It rests while another window is in front, in menus, films and loads.

What fails at the start leaves all of it to ours. A failed present, buffers that are refused, or 60 frames one after the other that should have had pictures and
got none, do so while the game runs: the window's buffers are made anew without it. So does a Streamline that stands still again and again: five times in a minute
it said that it had waited half a second for the card, for which the window shows nothing (`Late`). Not where it was chosen by name, nor with an MFG Unlocker's file. A start that does not come to its 60th present, or to 60 frames with
pictures, is counted in `streamline-tries.txt` beside the pipelines; after two before its first pictures, or one at them, automatic is ours until `streamline` is chosen by name and goes well (the player's own end is none).
Frame Warp turns the picture first and names its field (a tag as well) where Streamline was chosen by name; with automatic, Frame Warp has ours. With black beside the picture in the window (1440 lines on
a screen of 1600) the window's buffer has a tag of its own that names the picture's part: pictures are made of that part, and the rest is copied as it is. With
Frame Warp on as well it gives up as above, because the field is for a picture that fills the window. "Out of VRAM" is a warning of its own that comes with every
answer while Windows gives this program no more of the card's memory than it has: its pictures go on, and the log says it once. The log says `Streamline:` for
all of this, and has a line with the other figures. `files of others in the game` (`strangers.rs`) names every
library that is neither Windows' nor NVIDIA's own as it signed it: overlays, and mods that make the pictures in Streamline's place.

### Neural rendering

`render/neural.rs`, the options `neural_rendering` and `neural_rendering_scale` (off unless chosen, changed while the game runs). NVIDIA's model works on
the engine's picture before the interface and the panels are laid over it; its answer lies in a texture of ours, which the present draws in the picture's
place. It needs the frame's depth and movements: they are copied where the engine calls its upscaler (`neural::copied`, `neural::recorded`), so there is
nothing for it while the engine's own upscaler makes the picture. NVIDIA's `nvngx_dlssnr.dll` is the player's: it is looked for (`render/nvidia_files.rs`)
where `DARNER_DLSS_PATH` says, in `dlss` beside the program, beside the program, and in the folder `darner get-dlss` fills; a signed one goes first.
With frame generation on, it comes first: the pictures between are made of its answer (`screen_generated.rs`), and both use one copy of depth and movements.
If the card's device is lost after the model has worked, the next start turns the option off and says so in the log and the settings' menu. (Not if the report of the lost card names a program that another option brings: then that option goes back to its default instead. So far that is `rt_local_shadows`, whose two programs for the shadows of hair the card was lost at.)
If file, card or driver will not do, the log has one line that says which, and the picture stays as it is.
The file of the same name that Darner's releases come with is refused by NGX, so it is called past NGX (`render/neural_direct.rs`), as Darner does. It is
looked for in the folders above, then in the game's folder beside `darner.exe` and in `dlss5-compat` there. The calls go through `darner_nvngx.dll`, which
the program has in it and writes beside itself. `DARNER_DLSS5_DIRECT=0` leaves that file out.

### Panels

`src/panels/`: how the game runs, in a corner of the picture (F9: how fast, what one looks at most, all of it, off), what limits it and what helps (F2), and the player's settings (F1, or F10). Nothing of a panel is
`src/panels/`: how the game runs, in a corner of the picture (F3: all of it or nothing; F9: one line, what one looks at most, all of it, off), and the player's settings (F1, or F10). Nothing of a panel is
drawn by the card but the panel itself: a thread of ours works out what it says (`page.rs`), Windows' own drawing makes a picture of it in ordinary
memory (`paint.rs`), and the present lays that over the frame, texel for texel, from memory the card reads directly. A panel is painted anew when
something on it changes, the figures twice a second at most. While none is open, that is a look at one number a frame, and the thread sleeps.

Every size of the figures, and the frame rate at the top (F4), is drawn with the canvas, letters and colours of the menu (`panels/overlay/draw.rs` on
`f1/overlay/dfont.rs`), on a ground one sees through. They come from the frames' times, from `render/figures.rs` (what the renderer counts, the card's
memory by what it is for, what the picture is made with) and from Windows. The bar "Held up" is what `render/slow.rs` notes, for each frame and all threads
together, so it is no part of the frame's time as Darner's bar of phases is. Not shown, since nothing here knows it: the milliseconds the card was busy,
what a frame copied, the card's temperature. `DARNER_PANEL_CORNER` (`top-left`, `top-center`, `top-right`, `bottom-left`, `bottom-center`, `bottom-right`; else `panel_side`),
`DARNER_PANEL_OPACITY` and `DARNER_PANEL_COLOR` (the ground), `DARNER_PANEL_SMALL_DETAIL=0` (only how fast), `DARNER_PANEL_SEE` (percent one sees through
the whole one's ground, if not as much as through the others), `DARNER_UI_PCT` (its scale), and `DARNER_PANEL_<part>=0` for `FPS`, `GAME`, `PICTURE`, `GPU`, `MEMORY`, `CPU`, `SPECS`, `GRAPHS`
(`COST=1`: what the panel costs) are Darner's options; `overlay::set` changes them while the game runs, by the names in Darner's menu.

The keys come from the window (`panels::message`, before the input side sees them), pads are read by the thread while the menu is open, and the game
hears of neither then.

Pixels are drawn four at a time, and at a panel's edge some of the four lie outside of it. Nobody sees what comes of those, but they read too, and
memory given by its address alone has no length the card could hold them to: the first version lost the device. The shader keeps them inside.

## Very many dispatches

A frame has two to three thousand dispatches. In a few places, most of all where many people stand together, it has ten to seventeen thousand, and then the
card takes a third longer. After a frame with 6,000 and more the next one is looked at (`many.rs`), at most once in 1,800 frames and 40 times in a run: "very
many dispatches: 16715 in a frame, of 212 programs: 8210x cs=<program> (4 groups each), ..." with the forty programs that have the most.

## Long frames

`render/slow.rs`. A player feels the few long frames. Whatever of ours can hold one up adds how long it did to a sum of its kind: a draw that waits for its
graphics program or for a texture, a texture that is made, memory that is mapped or comes from Windows, lists and pictures handed over, a thread that
sleeps until the card is so far. When the window shows a frame that took half as long again as they did before (and 6 ms more), the sums' growth since the
last frame is kept; with the rate, every five seconds, the log has the four longest: their number, how long they took, when they were over, and what there
was of each kind. All threads count together, so it can be more than the frame took. What is usual is the middle one of the last ninety.

A frame of the world over 50 ms has a line at once, `long frame <n>`: the longest wait of each kind and how many there were, what is left unexplained
when the usual time and the longest of all are taken away, the card's memory against its budget, and how much the driver's own threads work (they compile
again what it learnt). Then what the PC did meanwhile: the longest of the engine's last ticks and how much of it its thread was
at work (`tick.rs`), and (`meanwhile.rs`) how many processors this program and all others had, the pages Windows put in place for it and what it read. Many
pages at once mean memory that was taken away or is new; a tick mostly not at work waited for somebody. `compiling programs`: a pipeline that was not on disk; `programs from disk that stood still`: Windows'
lock; `lines for the log`: the many lines every 300 frames, if there is no thread for them; `waiting for the textures' books`: a thread had to wait for another one that had them, for
example while textures nobody shows were let go (`files.rs`, `trim`).

The session in a few lines (`render/sum_up.rs`) is in a file beside the log, `x-summary.txt` for `x.log`: minutes in the world, frames a second, the slowest
hundredth, how many stutters (50 ms) and freezes (0.4 s) and what they were mostly from, the least memory that was free, and what had errors. A thread writes it
anew every minute, and once more when the game ends itself.

If next to nothing is there, the engine itself was slow. `DARNER_PC_RENDER_LOOKS=1` shows with what (`render/looks.rs`): a thread waits for the next picture,
and when that is late it looks at the stacks of all threads, every eight milliseconds until the picture is there. Each is stopped for some microseconds
then; in usual frames nobody is, but for one look every three seconds to compare with. The log has the stacks by numbers.

A stall needs no switch (`render/still.rs`): when the window has shown no new picture for 0.4 s, and again after 4 s, the log gets the stacks of all threads
at once, how many pipelines are asked for, the card's memory and the PC's, how far the card's queues are, and when the picture goes on, how long it stood. At most six short
ones a run, a minute apart, and three long ones. `DARNER_STILL=0` leaves it out.
While the game ends only the second one comes: it shows no more pictures then.
A shorter one has a line: when a frame takes 80 ms and twice the usual time, the thread that ticks and the one that ends the frame are looked at up to three
times, 20 ms apart, and `a frame came late` says where they were. At most 60 a run, 5 s apart.
No more threads are stopped once that has taken 0.25 s, or 2 s for the second report: with no memory left on the PC all of them took up to 11 s.

With the same switch as above the calls into the driver are timed (`slow::begins`): one that takes a millisecond or more has a line of its own, with the programs,
how long ago their state was made and how often a list had it set. (The first dispatch or draw with a program costs no more than the others, a microsecond,
measured with 300 of the game's programs that came from disk. What takes long now and then is the driver putting another version of a program in place, one it
compiled behind our back while the game ran.)

Nothing slow happens under a lock that every draw needs: textures of the engine's are made outside the book's lock and only entered under it (two threads
may make the same one at once; the first in stays), and each of the engine's shared tables has a lock of its own while it is written (`engine/tables.rs`).

### Too many groups

Direct3D promises 65,535 groups an axis for one dispatch. The program that prepares the particles of a view (`186de5778eb555c8`) has numbers nobody read a bound for, and
in another port two cards were lost in it during explosions; whether the numbers were at fault there is a guess. The seven that trace the sorted rays of reflections
can come to more at large sizes. With `DARNER_PC_RENDER_GROUPS=1` the numbers of all their dispatches are read back (`groups.rs`). One of more than 65,535 groups on an
axis, or of more than 2^20 together, is a line of its own, "too many groups", with the three numbers (the first 64 of a program), and the regular lines say how
many there were and which was the largest. The picture and the numbers stay as they are. The card copies the numbers in front of the dispatch, and what it wrote is read too when it
was lost, so the log can still name them then.

## Looking at it

* A bug bundle (Ctrl+F12, `bundle.rs`) takes one frame without waiting for the card. The next call of DLSS or FSR copies colour, depth and motion vectors before
  it and the output behind it, into memory the processor reads, in the same list. The first present after that list has gone to the card copies the engine's
  picture before the panels are drawn on it (with generated pictures: the picture the generator is given). After 8 presents it goes without the upscaler. The
  bundle's thread polls the fences, then maps and converts. A list that never goes to the card, or a lost device, is a note in the bundle. With nothing asked
  for, a present and a submission each read one flag.

* Every `DARNER_PC_RENDER_EVERY` frames (300, and then no sooner than 5 s after the last) each part writes a line of counts, on a thread of its own (`pc-lines`). What was refused, and why, is in the first and the last line.
* F2, F9 and the menu say how busy the card is: the driver's word, or how much of a usual frame the graphics queue worked on our lists (`work.rs`),
  whichever is more. A pause makes the driver's far too little. Lists have that clock only while one of these is open.
* `DARNER_PC_RENDER_TIMES=1`: the card's own time for each program, target and kind of work (`clock.rs`); `=2` names more. Without it eight frames of every
  3,600 are looked at, and the log says "the card's time per frame over 8 frames": a session that gets slower can be held against its own beginning.
  Eight are looked at as well once 20 in a row took 150 ms or more (or five a second or more), at most every five minutes: at half a frame a second the
  3,600th never came.
  `=0`: never.
* "the card worked 28.3 ms for a frame" in the regular lines (`work.rs`): with a limit of the frame rate, a card that needs longer and longer shows in nothing else.
* "between lists it stood 5.1 ms (38.2 at once) ..." behind that: how long the graphics queue stood for a frame, and the longest at once. "with no list there": it was given its work late. "behind a word of the engine's", "behind memory": it had to wait for the processor's word, or for memory and what was written there. "with a list there and nothing of ours to wait for": something else had the card (pictures Streamline or FSR generates, the driver, Windows, other programs).
* `shot` also writes `<shot>-list.txt`: each draw and dispatch with its programs and what was bound, the order the lists ran in (`RAN`) and what was
  left out (`LEFT OUT`). `t2.5=` is entry 5 of the table in slot 2; `n2.5=` one a program takes by its number alone.
* `DARNER_PC_RENDER_LOOK=<hash>+<hash>` with a `shot`: `<shot>-look.txt` says from where in the engine such a program was called (`called from`), and has
  the buffers it read, word by word; `<shot>-tex<n>.bin` is each
  of our textures it named, whole: `HTEX`, then width, height, depth, format, bytes of a row and rows as words, then the rows.
  Its buffers are there as they were right behind the call, in `<shot>-<program>-<entry>.buf`.
  The word `rays` among the hashes keeps all that rays can hit: each list of instances (`-top-<address>.bin`, 64 bytes an instance), every
  structure's line (`-structures.txt`), what became of each since the start (`-past.txt`), the corners of every triangle (`-corners.bin`) and
  where each structure's are (`-places.bin`).
* When the card is lost, the failure line always says what the card had begun and not finished ("by the card's marks ...", `trail.rs`): the card writes two
  numbers into memory of the process for each list and for the large steps inside of one. The libraries' own lists have no marks.
  The report of a game that stood still for half a minute has the same, for a card that hangs and is not lost.
  Behind that stands for how long the card finished nothing, and what the player had on, as it was noted within the last second.
  `DARNER_CARD_MARKS=0`: none.
* `DARNER_D3D12_DRED=1` (by itself in the one start after a lost card, where a frame takes the card about a fifth longer, without the slow look at ray lists, not under Wine, where the record stays empty and each draw takes four times as long; `0`: never): when the card is lost, the host's failure line says which command of which of our lists it was at, by name (an indirect one with the size the card read for it), and what other list (the window's, Streamline's) it stopped in (`crash.rs`:
  a marker in front of every draw, dispatch and build), and the address it could not read, if it kept one, with what lies there (or, where that is nothing known, the addresses of all there is: the title's own memory, the windows, and the heaps behind them) and what went
  lately. (Windows' system log has the driver's own record beside it, source `nvlddmkm`: the same `ESR` address in two losses is the same
  instruction. Each start writes what is there of the last three days into the log, "Windows' list of events: ...", so the start after a lost card
  has it. The times are UTC.) With it the lists of instances are also gone through on the processor, slowly, and the first bad instance of each kind is
  written down.
* The scene runner's `shot` also asks for a contact sheet (`sheet.rs`): `<shot>-targets1.bmp` and on, every texture we draw into in a tile of 320 x
  180 with its number, and `<shot>-targets.txt` with size, format, least, greatest and mean value and texels that are no numbers. The first
  tile that is wrong names the pass to look at.

* Scenes (`docs/scenes/test-spot.txt`): `camera X Y Z PITCH HEADING` takes the picture from a camera of the scene's own, so that two builds or
  this renderer and the old path can be compared texel by texel; `ready S` waits until every pipeline asked for is made. The title's idle camera is
  kept away while a scene runs (the player takes a step too small to see now and then), and time is not stopped while the title saves. Without a
  scene the same step runs for whoever asks for it with `DARNER_IDLE_CAMERA=1` (off by default: the idle camera is the title's own behaviour for an
  idle player). The keeper holds back while the player is in a menu, a cutscene, without a ped, or while a scene runs.
* **Pads, keys and mouse always reach the title, in a test too.** Whoever sits there can take over: from the first touch to ten seconds after the
  last the scene lets go of its camera, of time and of the player, and the title does not end before a minute without a touch. The log has `the
  player takes the controls` and `has left the controls`; what is measured or pictured in between is not compared.
  Ten seconds after the last touch the scene goes back to its place, its time of day and the title's camera (`scene: back to`), and goes on from there;
  a wait begins again.

## Switches

| switch | |
|---|---|
| `DARNER_PC_RENDER_PACK=<file>` | the finished programs, with the list of the engine's pipelines beside them (`.pipelines`); without it `render.pack` beside the program |
| `DARNER_PC_RENDER_COMPILE=<threads>` | compiles every pipeline that is not kept yet, and ends; the title does not run |
| `DARNER_PC_RENDER_START_MOST=0` | a start makes three quarters of the pipelines that may stay on a PC with 32 GB or more too, not 15 of 16 |
| `DARNER_PC_RENDER_MET_AHEAD=0` | a pipeline that no list has is compiled when a draw wants it, not when the engine creates it |
| `DARNER_PC_RENDER_PREPARE=0` | the start does not look whether pipelines are missing, and compiles none before play |
| `DARNER_PC_RENDER_KEEP=0` | compiled pipelines are neither kept nor used from disk |
| `DARNER_PC_RENDER_PIPELINES=<n>` | so many pipeline states stay at the most, whatever memory the PC has (few of them: a test of taking away and making again) |
| `DARNER_CARD_RESERVE_MB=<n>` | so much of what Windows gives the game of the card stays free before its memory counts as short (768 to 4096; without it 768 up to 9 GiB, growing to 1536 at 9.75 GiB and more), and textures nobody shows leave as much more |
| `DARNER_CARD_BUDGET_MB=<n>` | the game takes no more of the card's memory than this (4096 to 22528; F1 has a step about 1 GB below what a card of 6, 8, 10, 12, 16, 20 or 24 GB has) |
| `DARNER_RRB=1` | textures of the files that the card has no room for lie in the PC's memory |
| `DARNER_PIPELINE_RELEASE=0` | no pipeline state is taken away while the game runs, however many there are |
| `DARNER_FOG_FILTER=0` | the pattern in fog and smoke is left as the engine makes it (`smooth/fog.rs`; on by default) |
| `DARNER_WATER_FILTER=1` | what water mirrors is gathered from its rays (`smooth/water.rs`) |
| `DARNER_GLASS_COLOR=1` | the beer bottles whose material lacks what its glass takes from light get those numbers and are brown (`glass.rs`) |
| `DARNER_WHAT_LIMITS_FPS=1` | the panel that says what limits the frames (F2) is there from the start |
| `DARNER_PC_RENDER_DRAIN=<programs>[:n]` | mesh draws of these programs (16 digits each, commas between them, or `all`) go one after another, or `n` at once: for a card that hangs in a long run of them (`drain.rs`) |
| `DARNER_PC_RENDER_FOG_DOTS=1`, `=0` | with the fog and smoke filter on: lone dots in the fog are taken out on every card, or on none. Without it: on cards of the RX 9000 series only |
| `DARNER_PC_RENDER_RAW_KEEPS=screen,earlier,bright,glass` | with Ray Reconstruction: which of these stay as the engine has them, one or more, to find where a fault comes from: rays of screen space, earlier frames, samples as they are, without our work on how bright they are, and how many rays glass gets (`rr/filters.rs`, `rr/energy.rs`) |
| `DARNER_SUN_SHADOWS_FAR=1` | the sun's shadows from the shadow maps reach about 160 metres with ray tracing on, too, and not 40. Without ray tracing they do anyway, and 0 has them end at 40 there, too (to see whether far sunlight that comes and goes is theirs) |
| `DARNER_PC_RENDER_LEARN=0` | tells the driver every second that what it learnt about the programs is of no use any more. It does not stop the driver's own threads: on an RTX 2070 Super they worked as much as before (`driver.rs`) |
| `DARNER_PC_RENDER_BEHIND=2` | in play the driver's own background threads get a rank just below the game's and are kept to a few processors; `1`: only the processors. Without it they are left alone (being measured: `driver.rs`) |
| `DARNER_PC_SCALE=<0.2 to 1>` | how much of the output's width and height the title draws itself under its own upscaler (`scale.rs`). Its own is two thirds: 1706x960 for 2560x1440. 1 draws every pixel |
| `DARNER_PC_RENDER_GROUPS=1` | the log says how many groups the particles and the sorted rays of reflections ask for ("Too many groups") |
| `DARNER_PC_RENDER_GPU_UPLOAD=0` | Windows is taken not to have heaps of the card's that the processor writes, to try those of NVIDIA's driver (`DARNER_CVV=1`), or copies in their place |
| `DARNER_PC_RENDER_GPU_UPLOAD=buffers` | only buffers are written into the card's memory in place, the frames' data lies beside it: tells which of the two a wrong picture comes from |
| `DARNER_VSYNC=1` | every present waits for the screen's refresh (as `sync_interval`) |
| `DARNER_NO_TEARING=1` | presents are left to the desktop, which shows them with the refresh; pictures of Streamline's frame generation wait for the refresh, where it says that they can |
| `DARNER_PERF_OVERLAY=simple`, `=full` | the figures (F3, F9) are there from the start |
| `DARNER_ANISO=<0 to 16>`, `DARNER_ANISO_ALL=0` | samples for surfaces seen at a slant (16); only where the engine's sampler asks for several itself. The paint of cars with a pattern never takes more than the engine asks for (`samplers.rs`, `DESCRIBED`) |
| `DARNER_PC_RENDER_WAIT=0` | a draw whose pipeline is not made yet is left out instead of waiting up to 5 s |
| `DARNER_PC_RENDER_RAYS=0` | no structures for rays are built: all are empty |
| `DARNER_PC_RENDER_HAIR=softer`, `=game` | F1's row "Hair": strands a pixel and a half wide at least with DLSS, or two pixels wide and blurred, as the title has them. Without it (`fine`): one pixel where DLSS makes the picture, and no blur close by (`render/hair.rs`) |
| `DARNER_PC_RENDER_SMALL_FILES=1`, `=0` | structures for rays of the game's files are copied to a place of their real size also on cards that are not AMD's, or on none. Without it: on AMD's |
| `DARNER_PC_RENDER_NEAR=0`, `=1` | targets and depth rest in `COMMON` also with AMD's cards, or in the graphics queue's own layout with any card ("Where targets and depth rest"), to compare; `=2`: beside a second queue, depth rests where both queues read it ("Depth beside a second queue") |
| `DARNER_VRS=1`, `=gbuffer` | turns on the engine's per-draw variable rate shading (`vrs_enabled`) and forwards `[ctx + 0x12380]` to D3D12 `RSSetShadingRate` on cards with VRS Tier 1 or higher (`=gbuffer`: multi-target passes only; off by default, `render/vrs.rs`) |
| `DARNER_PC_RENDER_TIMES=1`, `=2`, `=0` | the card's clock for all frames, or for none (else a few of every 3,600) |
| `DARNER_PC_RENDER_TIMES_NAMED=<n>` | how many kinds of work it names (36, and 14 kinds of draws) |
| `DARNER_PC_RENDER_TOP_BUILD=1` | a trial: structures of instances are built as the engine asks (fast to build), not to be traced fast |
| `DARNER_PC_RENDER_RAYS_ANEW=1` | a trial: structures of geometry are built anew where the engine has them brought up to date, but for those made smaller. An update brings back no triangle that had no place when its structure was built; costs time on the card |
| `DARNER_CACHED_LASTING_WATCH=0` | the lasting data is copied whole every frame instead of sending only the 4 KiB pages Windows' `MEM_WRITE_WATCH` saw written. Under Wine that is the usual way; `=1` turns the watch on there, for a test: not shown yet to miss no write |
| `DARNER_CACHED_LASTING_DIFF=1` | the lasting data is sent to the card only where it changed, not whole every frame (to compare) |
| `DARNER_PC_RENDER_CACHED_CHECK=1` | looks for what the engine wrote into memory it shares with the card and never said it is done with (slow) |
| `DARNER_PC_RENDER_LOOK=<hash>+<hash>+rays` | with a `shot`: what these programs were given, word by word, what they wrote, and all that rays can hit |
| `DARNER_D3D12_DEBUG=1` | the debug layer of Direct3D (very slow) |
| `DARNER_D3D12_DRED=1` | when the card is lost: which command of which list it was at, by name, and of what size an indirect draw or dispatch was; every instance of a ray list is looked at (slow) |
| `DARNER_PC_RENDER_SWAP=<folder>` | `<hash>.<stage>.dxil` in it run in the place of the pack's |
| `DARNER_PC_RENDER_EVERY=<frames>` | how often the counts are logged, however short the frames are |
| `DARNER_PC_RENDER_LATE_FILES=<ms>` | every texture of the files comes so much later (to find work that does not wait for one) |
| `DARNER_PC_RENDER_LATE_FRAMES=<ms>` | the data of every frame is copied so much later (to find work that does not wait for it) |
| `DARNER_PC_RENDER_LOOKS=1` | while a long frame goes on, the log gets the stacks of all threads ("Long frames") |
| `DARNER_STILL=0` | the log does not get the stacks of all threads when the picture stands still ("Long frames") |
| `DARNER_PC_RENDER_KEEP_HEAPS=0` (or `1`) | heaps of the files' textures are emptied and given back under Wine too, as in Windows (`1`: they stay in Windows as well). For a full card on Linux; a card was lost there after it once, so it is for tests |
| `DARNER_PC_RENDER_BUFFER_HEAP=4` (or `1`) | the buffers' memory comes in heaps of that many MiB, not 1 (4 under Wine and on cards that are not NVIDIA's). For a card that is slow with many small ones |
| `DARNER_PC_RENDER_WINE_LIMIT=1` | under Wine, vkd3d-proton keeps its limit for the card's memory the processor writes to (a sixteenth of all); without it Darner adds `no_upload_hvv` to `VKD3D_CONFIG` before the first device (`wine.rs`) |
| `DARNER_PC_RENDER_WINE_SYNC=0` | under Wine, the card's queues do not wait for texture copies that are done, as Vulkan asks for (`wine.rs`, `queues_in_step`), and a texture is seen at once, also by lists that are under way, in the place of only when lists go out (`views.rs`, `later`); `1`: on Windows too |
| `DARNER_PC_RENDER_TEXTURE_HEAP=8` (or `16`) | the files' larger textures lie in heaps of that many MiB, not 32 ("The files' textures") |
| `DARNER_PC_RENDER_WATCH=<width>x<height>x<format>` | logs every call, in every frame, that writes a texture of this size and format of the card's |

## Its neighbours

| | |
|---|---|
| `system/window.rs` | the window; it hears how large the pictures are |
| `system/memory.rs`, `streamed.rs` | the game's memory; the renderer hears of memory before it goes back (`memory_goes`), and lends the engine's own allocator for the device's few structures |
| `system/files.rs`, `reads.rs` | reads into textures (`landing`, `landed`) |
| `system/ending.rs` | the end when the card is lost, with what is known of it (`crash.rs`) |
| `engine/textures.rs` | the engine's streaming of textures, which names them by handles (`handles.rs`) |
| `streamline.rs` | the same pictures by NVIDIA's Streamline; its functions' shapes are Darner's own file (`crates/darner-gpu/src/slfg/abi.rs`) |
| `generate.rs`, `dlssg.rs`, `fsr_generated.rs`, `screen_generated.rs` | `frame_generation`: pictures between the engine's frames, by DLSS or FSR ("Generated pictures") |
| `frames.rs` | which frame it is, how long one takes at least, what the log says about them |
| `pictures.rs` | pictures of the window for whoever asks |
| `libraries.rs` | what the game asks of the console's graphics libraries: the device, sizes of structures, the few that have a meaning here |
| `driver_profile.rs` | NVIDIA's profile for the program: room for all of its shaders; how busy the card is |
| `driver_room.rs` | the start's question for that room, as only an administrator may change it: once (`nv-heap-declined` in Darner's folder; again if nobody answered), and the game begins again after a yes; `DARNER_NV_HEAP_OFFER=0`: never. A smaller size the player chose in F1 (`nv-heap-chosen`) is left alone |
| `src/panels/` | what of ours lies over a picture |

## Upscalers

`upscaler.rs` has the player's choice and the engine's questions about it, `dlss.rs` the engine's calls to its upscaler, which are answered in a
list of ours where they stand.

| Setting | Environment | What it does |
|---|---|---|
| `upscaler` | `DARNER_UPSCALER` | `dlss`, `fsr`, `xess`, or `off` for the engine's own (then `DARNER_PC_SCALE` says how large it draws). Not set: DLSS where the card has it, else FSR where its library is there, else the engine's own. `DARNER_UPSCALER=off` loads nothing of NVIDIA's, AMD's or Intel's at all |
| `upscaler_mode` | `DARNER_UPSCALER_SCALE` | how much of the output's width and height is drawn: if not set `native` (all of it, DLAA) with DLSS and `quality` (two thirds) with FSR and XeSS |
| `ray_reconstruction` | `DARNER_RR` | DLSS takes the noise out of traced light too (`rr.rs`): `off` if not set |
| `rr_preset` | `DARNER_RR_PRESET` | the model for that, a letter: the library's own choice if not set |
| `rr_raw` | `DARNER_RR_RAW` | from the next start, with that: the four programs behind the reflections in their raw forms (`render.raw.pack`: random numbers of its own for every pixel and frame, no ray left out), and the picture cleaned for the library (`rr/light.rs`): `off` if not set |
| `dlss_preset` | `DARNER_DLSS_PRESET` | DLSS's model, a letter: M if not set, and K at the full size |
| `fsr4_int8` | `DARNER_FSR4_INT8` | from the next start: FSR with the player's `amd_fidelityfx_upscaler_dx12.dll` in `fsr4-int8` in the Darner folder (`DARNER_HOME`, else `%LOCALAPPDATA%\darner`), in a copy of AMD's folder, whichever of those below that is |
| `upscaler_sharpening` | `DARNER_SHARPENING` | how much the picture is sharpened after it (`sharpen.rs`), 0 to 1: 0.2 if not set. Nothing with the engine's own |
| `upscaler_sharpener` | `DARNER_SHARPENER` | with what after DLSS: `rcas` or `cas` |

The first two count while the game runs: once a choice has stood for 1.2 s and the world is there, the engine is asked for its frame reset, which makes its
targets anew; the log says `upscaler: from now on ...` when it did. `DARNER_DLSS_PATH`, or the folder `dlss` beside the program, has `nvngx_dlss.dll`. AMD's `amd_fidelityfx_loader_dx12.dll` and
`amd_fidelityfx_upscaler_dx12.dll` are taken from the first folder with both (`fsr_files.rs`): the one `DARNER_FSR_PATH` names, `fsr` beside the program, `fsr` beside
`darner.exe` (one folder above `native`), and what `darner get-fsr` fetches, `amd-fidelityfx` in the Darner folder, once all three of its files are there. The log names
the folders it passed by, or, where there is none, all it looked in. AMD's library records with the older kind of barriers, so what it reads leaves home for
`SHADER_RESOURCE` and what it writes for `UNORDERED_ACCESS`, and all of it is at home again behind it. (With `DARNER_FSR_PATH` and `HUSTLER_D3D_DEBUG=1` a test has AMD's library do that
under Direct3D's debug layer: no complaint on an NVIDIA card. FSR 4, which wants a card of AMD's, was not tested so.) FSR sharpens by itself, with the same strength.

`upscaler = xess` (`xess_scaled.rs`) has Intel's `libxess.dll` do it, from the first folder with it: the one `DARNER_XESS_PATH` names, `xess` beside the program or
`darner.exe`, and the one `darner get-xess` fills. It is never taken unasked, and not loaded before it is chosen. A context is made at the first picture for its size and for
what the engine gives (exposure, a mask); the setting is that whose range holds the size and lies nearest. XeSS takes nothing under a third of the output, so for it sizes are
rounded up to whole tiles of 16 pixels (for the others to the nearest; all of the output is all of it). Is it refused, DLSS or the engine's own does it until the next start. With `DARNER_XESS_PATH` tests have Intel's library take every size F1
offers and make a picture larger: on an NVIDIA card a square lies where it was, and is softer with the jitter turned round.

Ray Reconstruction wants `nvngx_dlssd.dll` beside `nvngx_dlss.dll`. Older fetches of `darner get-dlss` lack it; the driver may have models of its own instead. If the
library has none and no folder has the file, the log and F1 say that it is missing. It needs the surfaces' colours, normals and roughness, how far mirrored light
went, and the camera; all of those are the engine's, found by the formats of its targets and by a few of its programs. What is not found is said once
(`Ray Reconstruction: a picture without it`). Up to eight such pictures in a row are the engine's own, stretched (`stretch.rs`); from the ninth on DLSS
makes them alone. That takes memory of its own, up to half a gigabyte at 3840x2160, which goes back once Ray Reconstruction has made every
picture for five seconds (or 300 pictures, if those are over sooner). It can be switched while the game runs, but the engine's own two
filters of mirrored light can only be left off if it is on at the start. With them goes what else keeps
the model from seeing the rays themselves (`raw_reflections` in `darner-game`): light of earlier frames, rays of screen space, and one ray for four points. The
engine's own budget still says how many of the points get a ray, but its passes for reflections work on four times as many, and up to four times the rays
are traced where the budget allows it. The last of the engine's four presets has that grid by itself. What it costs is not measured.
Once Ray Reconstruction is off, given up, DLSS is not the upscaler, or it made no picture for 300 frames, the filters and all of that are back from the next
frame on (`rr/filters.rs`; the log: `the engine's own filters of reflections are back`), but for the finer grid, which stays until the game ends: F1 says so.
What it does now stands beside its row in F1, with the reason if it does nothing (`rr::state`), and short behind the upscaler's name in F3: `+ RR`,
`+ RR (RESTART)` (switched on during play, so the engine's filters run too), `NO RR`.

What the model gets besides, each found by a program of the engine's and each by itself: what one of them lacks is said once, and the picture is made without it.

* **As much mirrored light as there is** (`rr/energy.rs`, `rr_energy.hlsl`): the engine presses bright samples together before it takes their mean. Its resolve
  without its filters writes them as they are, and their plain mean is brighter than the engine's picture. So right behind it each traced point's own sample is
  scaled by its weight in that mean. Only with the engine's filters off. The log: `mirrored light is as bright as the engine makes it`, or `may be too bright`
  and why.
* **Each point's own ray in glass and water** (`rr/own.rs`, `rr_own.hlsl`): the engine's resolves of those take bits of the ray's word for which of four points
  it went from. With a ray for each point they are 0, and three of four points get a neighbour's sample, so that what a window mirrors is blurred before the
  model sees it. Right behind them each point with a ray gets its own sample. Only with the engine's filters off. The log: `glass and water mirror by each
  point's own ray`, or `stays blurred` and why.
* **Glass** (`rr/glass.rs`, `rr_glass.hlsl`): where the engine lays glass over the picture, the guides say how the glass mirrors, how it is turned, how rough it
  is and how far its mirrored light went, in place of what lies behind it. The log: `knows of glass`. `DARNER_RR_GLASS_GUIDES=0` leaves them out.
  Open: ribbed glass flickers at the edges of its ribs with Ray Reconstruction. In a player's clip with the camera still 2.3 % of a door's panes change by more
  than two steps of 255 a picture, against 0.02 % without it; raw reflections make no difference. That these guides do it, as the way ribs face changes from
  point to point, is a guess: the switch is there to find out.
* **All rays of glass** (`rr/filters.rs`): the engine's step that leaves rays out (`03e3e26783a5799b`) keeps between one and four of each four rays of glass, by the
  angle it is seen at, the fewest straight on, and others in each frame. Its own filters fill in the rest; without them a pane holds together only
  while it stands still in the picture. In a player's clip up to a third of the points of a door's pane were dark while the camera turned, and none with raw
  reflections, which keep every ray of everything. The numbers it goes by for glass are read from memory of ours, so that it keeps all of those; surfaces and
  water stay as they were. The log: `no ray of glass is left out`. `DARNER_PC_RENDER_RAW_KEEPS=glass` leaves it to the engine. More rays where there is much
  glass: what that costs is not measured, and nobody has yet seen the game run with it.
* **How far mirrored light went** (`guides.hlsl`): with a ray for each pixel, one that left the scene counts as far away, and a point the engine left out for its
  budget takes the distance of a neighbour on the same surface. Without that both would move as the mirror itself does, and be smeared as the camera turns.
* **How mirrored light moves** (`rr/motion.rs`, `rr_motion.hlsl`): where the mirrored thing was in the picture before, from how far the light went and both
  cameras. DLSS gets that in place of the distance. Only with a camera that fits the picture exactly, and a picture of Ray Reconstruction right before.
* **How mirrored things move by themselves** (`rr/objects.rs`, `rr_objects.hlsl`): the ray's hit names an instance of the scene it was traced in; where that
  instance stood in the scene before is added to the above. The last four scenes are kept for it, on the card.
* **Water** (`rr/water.rs`, `rr_water.hlsl`): the same guides as for glass, for its surface. Glass before water goes over it. The log: `knows of water`.
* **Light under skin** (`rr/skin.rs`, `rr_skin.hlsl`): the engine lays its scattering over the lit picture in draws of their own. How bright the picture is
  is measured before the first and behind the last of them, and the difference goes to DLSS. `DARNER_RR_SSS_GUIDE=0` leaves it out. The log: `knows of skin`.
  Nobody has yet seen the game run with it.
  With a mirror in view its picture gets the same draws in every frame. Each picture has its own guide, which goes once it was not written for five seconds.
* **Raw reflections** (`rr_raw`, "Beer RR", off by default; from larp-more-better and VODKA). Four programs run in another form while the engine's filters are off
  (`rr::raw`): the three that begin rays take their two random numbers from a hash of the pixel and the frame in place of a table of 128 by 128 that repeats
  (`darner-shader`, `emit/lower/raw_rays.rs`), and the one that leaves rays out for the budget keeps all of them. The one that says which points take the light probes in place of a ray (`f0c91b4d2578f5bf`)
  stays as it is: its moving pattern keeps worn wood, leather and metal from breaking into flakes with a hard edge. The four bind what the usual ones bind. `darner.exe` makes them into
  `render.raw.pack` at the first start with both rows on, within seconds; `render.pack` stays. With them go twenty-one programs of the light
  (`emit/lower/raw_light.rs`). The engine's filters average its random places over many frames; without them the darkest corners and small shadows move by themselves,
  because a pixel draws from the same few places again and again. In the raw form the light's probes look at the 64 places of their tile one after another, sixteen
  in a round, and the table of random numbers moves on by some texels every eight frames, once each of its eight layers was read: nineteen programs get the count of
  the frames for that (`Source::Frames`), beside what the usual ones bind. For the same reason a corner is shaded by four cones a quarter of a turn apart where the
  engine traces one, and glossy light comes from the four probes around the pixel by their weights where it draws one of them. Without that file, or until the
  card's driver has made them, the usual
  ones run. Two of the twenty-one take their places in order in `render.pack` too, for the picture without Ray Reconstruction: those that choose the point a probe of
  the light stands for and the rays it sends (`b538852f58c99307`, `39f0e9aeb156a61c`). They trace no ray more for it and bind nothing more. The picture goes to DLSS without values no light has, and with a mask of lone bright points, or the engine's own mask, whose earlier frames count for
  little (`rr/light.rs`, `rr_light.hlsl`). The log: `knows of a clean picture`. More rays cost time; how much, and how it looks, is not measured here.

Not here, though Classic has it: the smudges of glass, and how many rays a point gets by how far away or rough it is.
Classic changes the engine's own programs for those as it translates them with Ray Reconstruction on. The pack is made without that, once for every player. For
the smudges the same converter would do it here too: with `DARNER_RR=1` 151 pixel programs come out otherwise (all pass the validator), and three replacements
of ours do not fit any more. So it takes a second, small pack for Ray Reconstruction, or every player's pack made anew; and the renderer would have to give
those programs a place to write to, which is nought now, and hand it to DLSS.

## Generated pictures

`frame_generation` (`DARNER_FRAME_GENERATION`) says how many there are to each of the engine's frames, `frame_generator` (`DARNER_FRAME_GENERATOR`) who makes
them. Both count while the game runs.

| | `dlss` | `fsr` | `xess` |
|---|---|---|---|
| Made by | `nvngx_dlssg.dll`, looked for where DLSS's libraries are (`dlssg.rs`) | `amd_fidelityfx_framegeneration_dx12.dll` beside AMD's other two, in the folder those are taken from (`fsr_generated.rs`) | `libxess_fg.dll` with `libxell.dll`: `DARNER_XESS_PATH`, `xess` beside the program or `darner.exe`, or what `darner get-xess` fetches (`xess.rs`) |
| Cards | those the driver offers it for | those AMD's library has a version for: the log's line `FSR: ready` names them | any the library takes; on those that are not Intel's it makes one picture |
| To a frame | as many as the driver says, at most 5 | 1 | as many as its swap chain says, at most 3 |

Not set, it is DLSS where that is offered, else FSR where its library is there. If one fails eight times in a row it is given up until the next start, with
the reason in the log; the other goes on only if none was named. A size a library refuses to begin with is not tried again, and the menu says so.

* Depth, movements and camera are gathered where the engine calls DLSS or FSR to make its picture as large as the screen; it does not matter which of the two. With
  `upscaler = off` the engine calls neither, so there is nothing to make pictures of: none are made, and the menu says why.
* The interface is laid over each picture afterwards and does not go through a generator. Its signs that go with the world (waypoints, what the map knows around the player)
  would jump with the engine's own frames, so they are drawn on their way in the pictures between (`markers.rs`, `shaders/markers.hlsl`): the interface's parts are found on the
  card, each is looked for in the one of the frame before by its size, its colours and where the camera's turn, its own way so far or nothing at all would have it, and half way back (at 2x)
  is where it is drawn. What is not found again, stands still or is larger than 512 texels (the radar, a menu) lies where the engine drew it, and so does everything if more than 64 parts
  move. So does what leaves a doubt: what has another like it nearby (unless the camera's turn says which is which, or it goes on as it did), what has a side that stands still or whose sides went differently (a number, a bar that fills), what moves for the
  first time or turns back without the camera's turn saying so, and what goes up or down with another above it where the camera does not (a list). The log says now and then how many there were, moved and
  were left. It rests in HDR (not tried), with Frame Warp (which turns the pictures under it) and with `DARNER_FG_SIGNS=0`, without work on the card then. Not
  for pictures made at the present (XeSS, Streamline). 0.36 ms on an RX 6600 for an interface of 3840x2160, and 11 MB. At 3840x2160 the engine draws it into the picture unless frame generation (or Frame Warp) was on at the
  start; turned on while the game runs, it takes the interface along until the next start, and its row in F1 says that a restart is due.
* The window shows them at even steps by a thread of ours, for both alike, unless Streamline makes DLSS's (`streamline.rs`). AMD's own swap chain and its pacing are not used.
* With `frame_generator = fsr` at the start Streamline is not begun: the window would be its own. Changed to that while Streamline runs, it counts from the next start.
* On a screen in HDR FSR is told that the picture is in PQ, up to 10000 nits.
* Intel's is another kind: a swap chain of its own that stands in place of the window's and makes the pictures at the present, and shows them at their times itself. So the
  window's buffers are made anew when it is chosen or left, which it can be at any time. It needs Intel's library for low latency (XeLL), and NVIDIA's Reflex rests as long. That
  library is told of the frames in Reflex's place, and holds a tick of the game back before it reads the pads: the line "XeLL: N sleeps before a tick" says for how long. It is
  only taken by name. Frame Warp stands aside and `sync_interval` does not count. With black
  beside the picture in the window it is told where the picture lies, and leaves the rest as it is.
* `DARNER_FG_RECT=<top>,<bottom>` (pixels, or `%` of the height) has FSR make only what is between those rows, for a picture with bars.
* FSR gets each frame's depth as the camera of the frame before saw it (`shaders/earlier_depth.hlsl`). It takes a place to have been as far away in the last frame as
  in this one. The road that comes out from under a car driving on is nearer than the car by then, so for FSR it had been before the car, and the car's back was drawn on
  it a second time. What stands still was where the two cameras say; what moved otherwise by its movement keeps its depth. Without a camera before it, it is the frame's own.
  A shadow under a car lies on the road, whose movement it has, but goes with the car: FSR drew it again behind the car, with the exhausts over it. So where the picture
  before does not fit a standing place by its movement, and does by the movement of what drives above it or above and beside it (up to a fifth of the picture), the place
  gets that one. Only on the ground (its distance grows downwards alone, a guard rail's does not), near what drives, and where one of the two pictures has less than
  0.7 of the other's light: stains on a road are not shadows, nor is the edge of a lamp's light, which was not at the same place of the picture before. A stripe of
  paint is as light and dark as a shadow's edge, but keeps its light where the road goes, each place by its own movement. For this the last picture is kept (8 MB at 1920x1080).
* FSR gets the picture without the engine's vignette, which stays with the screen while the street goes by. At the sides FSR has the older of two pictures alone, in which a place was
  nearer to the middle and lighter, so a frame of light stood around the picture. How dark the rim is, is measured (`shaders/rim_measure.hlsl`, `rim_solve.hlsl`): what stands still
  is in two pictures at two distances from the middle. What all of the picture got lighter or darker by is left out, so a fade is no rim. Where most places do not agree on one, or
  nothing moves, it is given up within a few frames, and after a cut at once. `rim_lay.hlsl` takes it out of FSR's picture and lays it over the one FSR makes, by the middle of
  the two curves it was taken out of the two pictures with. It rests with `DARNER_FG_EDGE_FIX=1` or `DARNER_FG_CAR_FIX=1`, which are for passes that see to the same. The engine's own pictures stay as they are. Not
  for HDR. It takes two more pictures of ten bits (16 MB at 1920x1080).
* Frame Warp stands aside while FSR makes them.

Tested for FSR: what the library is given, and, where `DARNER_FSR_PATH` names a folder with it, that AMD's library puts a square that moves in the middle of its way and draws no
second car on the road under one, leaves no trail of its shadow, drags no paint or guard rail beside it along, and leaves no frame of light at the sides, and (`HUSTLER_DLSSG=fsr`) that a window nobody sees gets its pictures between ours. That was on an NVIDIA card, not in HDR.

Tested for XeSS, with Intel's files of SDK 3.0.2 (`HUSTLER_DLSSG=xess`, `DARNER_XESS_PATH`), on an NVIDIA card: that a window nobody sees gets a picture to each of ours but the
first after a pause, with black beside it too, that it can be chosen and left, and that Windows' debug layer has nothing to say. Not in HDR, and not on Intel's or AMD's cards.

## Frame Warp

`warp.rs`, for `frame_warp = on` (`DARNER_FRAME_WARP=1`), on cards that have DLSS. Right before a picture is shown it is turned to where the camera looks by
then. The player's own `nvngx_latewarp.dll`, version 310, does it; it is looked for where DLSS's libraries are.

* Whether the player looks through the camera is known from the game's own look function, whoever turns it: `mouselook.rs` watches it, or TrueKeys tells. While
  nobody looks nothing is turned.
* What the mouse and the right stick said after the engine read its camera comes from `darner-input`'s `aim.rs`; `warp/foretell.rs` makes an angle of it. By
  how much a count of the mouse turns the camera is checked against the camera itself, and until that is known nothing is turned. The stick is read once a
  frame, while a frame's camera is noted as its lists are written, so between two cameras there are none, one or two readings: the stick's mean is over the
  time that was read. (Taken over the time between cameras, the turn jumped between nothing and all of it from picture to picture: up to a degree.)
* `frame_warp_reach` (`DARNER_FRAME_WARP_MAX_DEG`) is the most a picture is turned, 1.9 degrees if not set: from 2 on NVIDIA's library works another way, which can
  leave holes.
* `warp_edges.hlsl` lays 96 mirrored pixels around the picture, so that the strip a turn brings into view shows something.
* The interface and the panels are laid over it afterwards and stay where they are. At 3840x2160 the engine draws its interface into the picture, unless Frame Warp or frame generation was on at the
  start; turned on while the game runs, it turns the interface too until the next start, and its row in F1 says that a restart is due.
* With DLSS frame generation the engine's picture is turned before the others are made from it, only about the eye, and `warp_field.hlsl` writes for DLSS where
  everything went. If DLSS refuses that, pictures of that size are not turned any more. Streamline is told the same. With FSR's nothing is turned.
  On an RTX 20 or 30 an add-on makes DLSS's pictures: it is not told (with one of them the pictures were full of squares), and with Streamline nothing is turned there.

`DARNER_FRAME_WARP_...`, for trying: `WITH_FG=0` (not with generated pictures), `FG_FIELD=0` (DLSS is not told; `1`: on an RTX 20 or 30 too), `EDGE_PAD=<0 to 256>`, `ORBIT` and `PITCH` (the
camera behind a person moves as it turns), `INPUT_DELAY_MS`, `TRACE=1` (every turn in the log). The log says `Frame Warp: turns the pictures now` at the
first one, and with the figures how many there were and how it stands. Nobody has yet seen the game run with it.

## Not done yet

* XeSS: neither the upscaler nor frame generation on a card of AMD's or Intel's. The upscaler was not tried in the game. Its frame generation: in the game it has been tried on one NVIDIA card (2x, no HDR), and on none of AMD's or Intel's.
* Frame generation through Streamline has not been seen in the game yet.
* HDR and Reflex are there, but only their parts are tested: nobody has yet seen the game run with them.
* What Darner tells Ray Reconstruction besides: smudges of glass, colours before what is seen through.
* HDR on a screen that has it: only the shader is tested, and the engine is told that there is none.

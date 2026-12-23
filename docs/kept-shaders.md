# Kept shaders

Darner converts each of the title's shaders once and keeps the result on the player's PC. An
update keeps them all, except those it names. This page is for whoever changes the converter
(`crates/darner-shader`).

What decides whether a kept shader is made again:

| | Made again |
|---|---|
| `CONVERTER` in `crates/darner-shader/src/revision.rs` raised | every shader |
| a program named in `crates/darner-shader/kept/programs.txt`, or its number raised | that one |
| a rule by hash added, changed or removed (`emit/by_hash`) | the programs it applies to |
| our own code for a program changed (`shaders/replace`) | none; the pipelines that use it are |
| a translation switch, or a card that needs other code | the set made for it, kept beside the others |

A pipeline is made again when one of its shaders came out different, and all of them with a new
graphics driver or card.

## Starting after an update

The game does not wait for what an update has made again. A finished preload names its translations
in `shaders/settled-<id>.bin`. When the new set is not whole, the start runs with that older one,
whose pipelines are still on the disk, and `darner preload --beside` makes the new set while the
game is played: on one to three threads at idle priority, ended with the game, carried on at the
next start (`logs/preload-beside.log`). The first start after it is whole uses it.

The list of what is ready (`warm-manifest-<id>.bin` beside the pipelines) goes by the set of
shaders too, so that start does not look through every pipeline again; the preload writes the new
set's.

Pipelines that use a program of ours that changed (`shaders/replace`) are made at that start all the
same.

The start preloads first when no older set fits: a first install, another card, driver or D3D12
runtime, a changed translation switch (not F1's screen effects: the few programs that have them are
made at the start), `PIPELINES` raised, or `OLDEST` in `revision.rs` raised.

- `OLDEST`: raise it to `CONVERTER` when older translations no longer fit the layer (what they expect
  bound changed), or have a fault no run should have. Every player then waits once.
- `NOT_OLDER`: name a program whose older translation ends the game; it alone is made at the start.

## After a change of the converter

The test `kept` in `crates/darner-shader` fails, because players would go on using what the old
converter made. Before the change, once:

```
darner shader-prints <pipelines folder>/created-shaders.bin before.txt
```

After it:

```
darner shader-prints <pipelines folder>/created-shaders.bin after.txt --against before.txt --kept crates/darner-shader/kept
```

It converts every collected shader for four kinds of card, names those that come out different in
`programs.txt`, and settles the test. If most changed, it asks for `CONVERTER` to be raised.

Only shaders in the collected list can be named. If a change mends a fault that shaders outside
it may have too, raise `CONVERTER`.

## After a change of how pipelines are described

`PIPELINES` in `crates/darner-gpu/src/pipeline/preload.rs`: raise it when a change alters what most
pipelines are created with (the root signature, the graphics state). A start then preloads once.

The entries' own form has a tag, `MAGIC` in `crates/darner-gpu/src/shader_cache.rs`.

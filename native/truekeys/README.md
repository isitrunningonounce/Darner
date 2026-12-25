# TrueKeys in Darner

TrueKeys by FiveNine (<https://github.com/FiveNine/truekeys>, version 0.6.2, commit `4393c80`), under the GNU GPL version 3 only
([LICENSE](LICENSE)). What it carries from others is in [THIRD-PARTY.md](THIRD-PARTY.md).

It is what the keyboard and the mouse do in the native program unless the player chooses Darner's own controls (F1, Controls, "Keyboard and mouse
controls"). The player's file is `truekeys.ini` in Darner's folder (`%LOCALAPPDATA%\darner`). The first start takes over one that lies beside the game,
or makes the usual one, with the mouse as fast as it was where a `bindings.ini` was used before.

The sources are TrueKeys' own but for these changes, each marked with "Darner" where it is:

- It is linked into the program instead of being a library beside the game: no memory functions, allocator, panic handler or stand-in library of its
  own. Windows' functions come from Windows, as the game's imports are answered by Darner.
- `crates/host/src/darner.rs`: its files are in Darner's folder, what it says goes into Darner's log too, and while a panel of Darner's is open it
  leaves the mouse, the wheel and the pointer alone.
- The game's function that reads the pads is Darner's (`darner-input`, `engine.rs`), which calls TrueKeys' writers for buttons, triggers and sticks.
- `hooks.rs`, `lib.rs`: where Darner presses a button for the player (the start screen's A), the controller becomes the device in use, since no
  action is on a controller's button while the keys are.
- `device.rs`: a mouse that lies still and gives a count now and then no longer keeps a controller waiting.
- `lib.rs`: which device is in use, where the player is and what hidden mappings were put on goes into Darner's log with `log = off` too (the first
  160 such lines).
- Its library of icons is part of the program: `assets/input_icons_truekeys.gfx`, made by
  `python tools/build_icon_library.py --keycaps assets/keycaps --kenney assets/kenney --out <folder>`.
- The keys F8 and F11, which write files for its development, do nothing, and the status file is written only when `truekeys.ini` was read.

For a newer version: copy its `crates`, `config`, `data` and `assets` over these and make the changes again. The test
`truekeys_finds_its_places_in_the_program` of `darner-input` (with `HUSTLER_TEST_PROGRAM`) then says whether every place in the game is found.

# Achievements

Darner keeps the title's 54 achievements (1000 gamerscore) on your PC. It shows
them on a page of their own, which you open from the title's pause menu.

## How they unlock

The title reports its achievement progress the way it does on the console, as
a progress update sent to its online service. Darner reads those updates on
their way to the title's HTTP library. It reads nothing from the title's memory
for this, and it changes nothing in what the title sends.

A first unlock shows a notice at the top of the screen for five seconds. The
notice has the achievement's name and gamerscore. Progress on locked ones (when
the title reports a percentage) is kept as well.

Progress is saved to `Achievements\progress.txt` in the Darner folder
(`DARNER_HOME`, else `%LOCALAPPDATA%\darner`), one line per achievement:
`id percent unlock-time` (Unix seconds, 0 while locked). Delete the file to start
again. A damaged line is skipped, not the whole file.

Up to v2026.12.28.01 it was always in `%LOCALAPPDATA%\darner`. With another Darner
folder, what lies there is taken over at each start and left where it is, so to
start again delete that file too.

## The pause menu

On build b99f876b the title's pause menu gets three more entries, next to its own
Settings entry:

- **Achievements** opens the achievements page.
- **Darner menu** opens Darner's F1 menu over the pause menu; the game stays paused.
- **Quit game** closes the pause menu and opens the F1 menu with **Save and close game**
  chosen: one more press closes the game. Progress since your last game save is lost. It works with a gamepad.

All three are copies of the title's own Settings entry, made with the title's
own menu code. Darner checks the code bytes at each address it uses before it
adds them. On any other build, or if a check fails, the pause menu is left as it
is. The log then says why (`pause menu entries: not added`), and when another mod
changed that code first, so does F1 > Display and info > Pause menu entries. Achievements
still unlock and show their notice either way.

## The achievements page

The page covers the whole screen:

- Filter tabs at the top: **All**, **Unlocked**, **Locked**, **Pinned** and
  **Rare** (fewer than 10% of players have it).
- A list on the left, eight a page. Under each one's gamerscore stands the share
  of players who have it, rare ones in pink.
- The selected achievement on the right: its name, what to do, its gamerscore,
  the share of players who have it, and the unlock date or the percent reached.
- Under it: overall progress, your gamerscore and how many are unlocked.

| Action | Controller | Keyboard |
|---|---|---|
| Move | D-pad or left stick | Up / Down |
| Page | D-pad left / right | Left / Right |
| Filter tab | LB / RB | Q / E |
| Order: the title's, rarest first, most common first | X (Square) | Space |
| Pin or unpin | A | Enter |
| Back to the pause menu | B | Esc or Backspace |

The shares are fixed numbers in `crates/darner-hle/src/achievements/rarity.rs`: the
mean of two public figures, for Xbox and PS5, read on 2026-12-18. Nothing is looked
up online, so they drift with time.

While the page is open, the title gets no input. Pins are kept in
`Achievements\pinned-achievements.txt` in the Darner folder.

The prompts show the pad's buttons once a pad is used on the page: PlayStation
symbols where the game shows them (or after a DualSense or DualShock 4 is used),
otherwise Xbox buttons. After a key, they show key caps.

Its background is the source's picture (`background.png`, below), or a plain
gradient in the pause menu's colours without it.

## Turning them off

F1 > Display and info > Achievements (`DARNER_ACHIEVEMENTS=0`) turns the whole
feature off from the next start: the game's updates are not read, nothing is
kept or shown, and the pause menu has no Achievements entry (its Darner menu
entry stays). What was kept before stays in the progress file.

## Pictures

Each achievement shows its picture, greyed while locked. The pictures are not in
this repository (it holds no binary files): `NOTICE.md` (Achievements) links to
where to get them, `1.png` to `55.png`. Darner finds them:

- **Built into the program:** put the files in a folder and name it in
  `DARNER_EMBED_ACH_ICONS_DIR` when building, or put them in
  `achievement-icons` inside `DARNER_EMBED_DLSS_DIR` (by default
  `target\CompatInputs\achievement-icons`). The same names as `.jpg` work too and
  make a smaller exe. Release builds carry them this way.
- **Beside the progress:** a program built without them reads
  `Achievements\icons\1.png` to `55.png` in the Darner folder.

A missing picture is drawn as a simple mark.

The page's background, `background.png` (1920 x 1080, the source's
`pause-hub-background.rgb` saved as a PNG), is found the same way: in that
folder when building, or `Achievements\background.png` in the Darner folder.

## Translations

Names and descriptions are in all of Darner's languages (`achievements.NN.name`
and `achievements.NN.desc` in `locales/*.json`). The page follows Darner's
language setting.

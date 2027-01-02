# Controls, Mouse & Keyboard, DualSense & Trainer Guide

---

## 1. Mouse & Keyboard (`DARNER_CONTROLS=auto|mnk|pad`)

Turn on **Mouse & keyboard** in **F1 → Controls** or use a KBM launcher. Fresh configurations start with the **Darner** layout. Existing `controls.ini` files keep their layout.

### Native: TrueKeys

Started as Native (the default), the keyboard and mouse are played with **TrueKeys** by FiveNine: each key does the game's own action for what you are doing, prompts show your keys, and the mouse turns the camera directly. The keys and options are in `%LOCALAPPDATA%\darner\truekeys.ini`; a saved change counts within a second, only lines under `[native]` need a new start. A file made by a version up to v2026.12.24.04 gets one line at the next start, without which its nitro key did nothing, and one made up to v2026.12.25.01 gets I J K L as the pad's right stick in stores and on screens, if those keys are free. In the games on arcade machines and consoles they are that stick too (aiming, turning); a file whose I J K L lines are unchanged gets that by itself. A `truekeys.ini` beside the game is taken over the first time. Mouse sensitivity, up and down swapped and the camera in vehicles are also in **F1 → Controls**.

A drone has keys of its own there (`[drone]`): `W` `A` `S` `D` fly it, `Space` and the left `Shift` are up and down, and the mouse or `J` and `L` turn it. A file whose helicopter keys were changed keeps those for drones too.

On foot `E` tapped picks up a weapon first, and `E` held lifts a body. `Y` loots, talks and uses, as the button of that name on a controller, and never picks up a weapon: next to a body with a weapon beside it, tap `Y`. Prompts for these show `Y`; `E` goes on doing them too. Darner puts the key into an older `truekeys.ini` at the start, unless `E` was changed there, `Y` has something to do on foot, or another key has `key:F22`. An empty line `Y =` under `[foot]` takes it out.

**F1 → Keyboard/Mouse** shows TrueKeys' keys on a keyboard and a mouse (native program only). **F1 → Controls → Key bindings** beside it has only what is on no key yet, and **Reset keys and mouse**; the search finds the row of every key:

- Keys that do something and can be changed are cyan, keys that do something and stay as they are (the left and right mouse button, the wheel, `Esc`, `F7`) are grey, and free keys are dark. The letters are those of your keyboard's layout.
- Point at a key to see what it does on foot, driving, flying and in menus. Actions of small games and of the pages inside the weapon wheel are not listed.
- Click a key, then press the new one, press a side button of the mouse, or click a key in the picture. The two keys trade places in all of `truekeys.ini`, as with the rows of the list; doing it again undoes it. `Esc` cancels. The arrow keys with `Enter`, or a controller's D-pad with `A`, work too.
- Darner's own hotkeys (menu, panels, screenshot) are in the picture as well and stay in `controls.ini`. They can only go to a key the game does not use, and the game's keys not to one of theirs.
- With Darner's own controls the picture shows the rows of its list, and the two keys trade places in all of them.
- Keys with a [trainer hotkey](#trainer-hotkeys) are pink. The trainer takes such a key from the game, which the picture says where the game has something on it as well. A hotkey with Ctrl, Shift or Alt leaves the key to the game: it keeps its colour and has a pink dot.
- A click moves a trainer hotkey like any other key, in `trainer.ini`, and two hotkeys trade places. Where a key has both, clicking it a second time changes the other of the two. A hotkey without Ctrl, Shift or Alt can only go to a key the game does not use, and the game's keys not to one of the trainer's. New hotkeys are set on the **Trainer** tab.

**F1 → Controls → Keyboard and mouse controls** set to **Darner** brings back Darner's own controls with their key bindings page, from the next start. What follows is about those, and about Classic.

**A mod that brings its own keyboard and mouse** (in the `mods` folder) has them instead: once it has taken the game's camera and input, TrueKeys and Darner's own controls stay off, and the button pictures are the mod's. Nothing has to be set for it. Controllers go through the mod too, and Frame Warp has no camera to turn. Keys the mod has for its own menu may be Darner's as well (F2 opens Darner's limits): change one of the two. The log says `a mod brings its own keyboard and mouse`. Mods that only read the controller, for a menu of theirs, get the pad and the keyboard from Darner's stand-in for the console's controller library.

### Capturing & Releasing the Mouse
- In `auto`, an active physical controller takes priority. Keyboard/mouse mapping returns after the last active pad has been idle for 300 ms, or immediately when it disconnects. `mnk` keeps the configured bindings available regardless of past controller input.
- While captured, a sampled short button/trigger press remains available to the next current pad reading for up to 100 ms. This does not change key bindings, extend mouse movement or generate repeated presses.
- **Capture and release:** Click inside the game window to capture. With Darner’s native mouse aim, returning focus can also restore capture. Press **F1** (or **F10**) or **Alt+Tab** to release; closing the menu captures again. **F6** toggles capture by hand in any layout, and so does **F9** in the Darner layout (with mouse and keyboard on, F9 then no longer cycles the performance panel). **[** and **]** adjust sensitivity while captured.
- **F5** switches keyboard driving off and back on for the moment: at the wheel the keys act as on foot (for vehicle seats where the game expects on-foot controls).
- **F12** takes a screenshot (or the key `controls.ini` names for it). **Ctrl+F12** writes a bug bundle for a picture defect: see [Troubleshooting](troubleshooting-and-crashes.md#a-picture-defect-the-bug-bundle).

### Darner layout

| Xbox control | Shipped binding |
|---|---|
| Move / steer | `W`, `A`, `S`, `D` |
| Camera / radial wheel selection | Mouse movement |
| RT / LT | Left / right mouse button |
| A / B / X / Y | `Shift` or `Enter` / `R` or `Backspace` / `Space` / `F` |
| LB / RB | `Tab` / `Q` |
| L3 / R3 | `Ctrl` / middle mouse button |
| View / Menu / D-pad | `V` / `Esc` (in the game's menus and screens: back) / arrow keys |

- At the wheel, `W` and `S` control throttle and brake, `Shift` and `Ctrl` lean, and `Space` acts as the handbrake. With the radial wheel closed, right and left click send LB and RB. F8 toggles vehicle camera auto-center.
- While a radial wheel is open, the mouse selects a sector and the scroll wheel steps through items. In game menus, hover selects an item, left and right click confirm and go back, and the wheel navigates up and down. On the world map, drag with the left or middle button to pan and scroll to zoom around the cursor.
- Under **F1 → Controls → Key bindings**, select a row and press Enter, then press a key or mouse button. In the Darner layout you can also turn the wheel to bind `WheelUp` or `WheelDown`. Delete or Backspace clears the assignment. With **Use assigned bindings only** off, unclaimed stock keys such as `I`, `J`, `K`, and `L` can still drive the pad.

### Controls profiles

On first use without a `controls.ini`, or when switching to the Darner layout, darner-next reads `bindings.ini` from `DARNER_MNK_BINDINGS` or `%LOCALAPPDATA%\darner\bindings.ini` if present. Edits are saved to `controls.ini`. Darner keeps its name when edited, so its native mouse and driving behavior stay active.

**Classic PC** binds Space, Shift and Ctrl to X, A and L3 on foot, with Space as the driving handbrake. With the controller scheme used for this layout, these are jump, run and crouch. The Classic PC sample also sets unarmed left click to B. **Modern PC** retains its prior bindings. Selecting either replaces the bindings and keeps the mouse options. Editing either makes it **Custom**. Use `profile = darner`, `classic`, `modern`, or `custom` in `controls.ini`.

### Sharing `F10` settings (export / import)
`F1` → **SETTINGS** (on the action bar under the list) → **Export settings** writes every `F10` setting to `darner-settings-export.ini` beside `settings.ini` and shows it in Explorer; **Import settings…** (same menu) reads such a file chosen in the Windows file dialog and applies it through the menu's own save. What the settings were before is kept in `darner-settings-before-import.ini` beside it: import that to go back. The file has `[darner-settings]` (`format`, `version = 1`), `[settings]` (the `settings.ini` options), `[menu]` (the menu's own options and start options) and `[controls]` (profile, mouse options, keyboard driving and, for a Darner or Custom profile, every binding). Unknown keys are ignored; invalid values are skipped, and the result line says how many were applied, skipped and ignored and whether some wait for the next start. Never exported or imported: folders and paths (`pipeline_cache_dir`, anything `*_dir` / path / DLL / device-like), and the memory budgets (`stream_budget`, `card_budget`), which depend on the machine. An option fixed by an environment variable or the command line is skipped.

### Keybind presets (save, share, import)
`F1` → **Controls** → **Key bindings** → **Keybind presets** keeps your mouse & keyboard bindings under a name. **Save current keys as a new preset** writes them as `My keys 1`, `My keys 2`… (rename the file to rename the preset). Pick a preset to **Load** it (press twice: it replaces your bindings at once, saved to `controls.ini` like a rebind), **Share** it (the note shows the file's path to send) or **Delete** it (press twice: the file moves to `keybinds\deleted`, it is never erased).

Presets live in `<Darner folder>\keybinds\<name>.ini` (default `%LOCALAPPDATA%\darner\keybinds`). To import one, put the `.ini` someone shared into that folder: it shows up in the list. A preset holds only the bindings and the layout, not sensitivity or the mouse switches (they depend on your mouse):

```ini
; Darner keybind preset (mouse & keyboard)
; name: My keys 1
; author: -
; darner: v2026.12.15.01

[preset]
format = darner-keybinds
version = 1
name = My keys 1
author =
darner = v2026.12.15.01

[bindings]
profile = custom
move_up = W
jump = SPACE
sprint = LSHIFT, MOUSE4
walk = none
```

`profile` is the layout (`darner`, `classic`, `modern`, `custom`); loading a preset whose keys match its layout gives that layout again, otherwise Custom (Darner stays Darner). Shared files are read strictly: at most 64 KB and 512 characters a line, text only, only the control names of `controls.ini` and key names the key parser knows (at most 8 keys a control). Unknown sections, keys and lines are ignored and counted in the note; a file that is not a preset, is too big, has no layout or no usable keys is refused and changes nothing. Names are cleaned before they become file names (no paths, no reserved names).

### Classic PC vehicle controls
- **Keyboard driving** (on by default in Classic PC, configurable with `keyboard_driving` in `controls.ini`). At the wheel, `W` / `S` are gas / brake, `A` / `D` steer, `Space` is the handbrake, and `Shift` / `Ctrl` lean.
- **No vehicle camera auto-center** (`vehicle_auto_center = 0`, or `DARNER_VEHICLE_AUTO_CENTER=0`): in a vehicle the camera stays where you left it. With TrueKeys that is for the mouse; `always_off` (F1: off, controller too) is for a controller as well.

- **Horn / radio / headlights** (Classic PC binds `G`, `Q` and `H`). With keyboard driving enabled, these keys sound the horn, open the radio / vehicle menu, and toggle headlights.

- **Keys work actions, not pad buttons** (Classic PC and Custom, build b99f876b; in the Darner layout keys press their pad buttons). A row named after a pad button works that button's action for where you are (on foot, in a vehicle, flying) and its menu actions; Confirm and Cancel only work menus. On foot, Jump (A), Crouch (B), Enter vehicle (Y), Cover (RB), Interact and D-pad Right, D-pad Up, Look behind (RS), and the Jump / Crouch / Take cover (on foot) rows press the pad button itself, so the game's prompts that read those buttons answer; at the wheel the handbrake key presses A, Cancel leaves the Crouch / Back (B) key to B and D-pad Up presses D-pad Up. The sticks, triggers, weapon wheel, radio wheel, melee, D-pad Down / Left, and every key under the game's menus, the map, the weapon wheel and the phone stay on the pad button. On the phone, left click selects and right click goes back. Details in [controls-actions.md](controls-actions.md).
- **One key per game action** (build b99f876b). Where one pad button does several things, Key bindings has a key for each: Horn, Nitrous, Headlights, Headlights: next mode, Duck, Auto drive, Cinematic camera, indicators, radio stations and radio on / off, Exit vehicle, Holster / draw weapon, Sprint / Jump / Crouch / Take cover / Phone / Switch character / Character wheel / Special ability on foot, Map and Skip cutscene. These keys work the game's own action through the script hook, not a pad button, and only in their context (a vehicle key keeps its on-foot binding on foot). All are unbound by default except Classic PC's horn (`G`) and headlights (`H`). Without the script hook, Horn, Nitrous and Headlights press LS, LS with full throttle, and X at the wheel as before; the others do nothing. The full list is in [controls-actions.md](controls-actions.md).

- **Pilot-seat flight keys** (Classic PC, configurable with the flight bindings in `controls.ini`). Hold `W` to accelerate or climb in a helicopter and `S` to brake or descend. `A` / `D` work the rudder. To take off in a plane, build speed with `W` and keep it held while pulling the nose up with `Num5` or `K`. `Num8` / `I` lower the nose. `Num4` / `J` and `Num6` / `L` roll left and right. `Num+` / `Num-` are alternate throttle keys and `Num7` / `Num9` are alternate rudder keys. `Space` / `Num0` fire and `G` toggles the landing gear. Turn NumLock on to use the numpad. Mouse buttons keep their trigger inputs unless a flight binding claims them. Set `flight_mouse = 1` (or `DARNER_FLIGHT_MOUSE=1`) to control pitch and roll with the mouse in the pilot seat.

These need build b99f876b (checked at start) and change nothing when left off.

### Classic PC puzzle drag
When a puzzle shows the **R** stick icon, hold **R** or **Mouse5** and move the mouse in the indicated direction. You can keep the mouse still to hold the angle, or trace a circle to turn the stick. Release the button to center it.

Classic PC uses **Mouse4** for left-stick puzzles. Both drag bindings are editable in F10 or with `left_stick_drag` and `right_stick_drag`. The camera pauses during a drag. `stick_drag_range` (default 400 mouse counts) sets how far you move the mouse to reach the edge of the stick's range.

### Customizing Keybinds & Sensitivity (`controls.ini`)
`controls.ini` is **optional** (defaults work automatically without creating it). To customize bindings or sensitivity:
1. Copy [`docs/controls.example.ini`](controls.example.ini) into your main **`Darner\`** folder and rename it to **`controls.ini`** (next to `options.ini`).
2. Edit any key or sensitivity value and restart the game.

### The menu of a car's trunk
With TrueKeys, a plane or helicopter is flown with `W` / `S` for the engine, `A` / `D` for the rudder, and the number pad (Num Lock on): `Num8` lowers the nose, `Num5` pulls it up, `Num4` and `Num6` roll left and right. On the ground, `Num4` and `Num6` also steer a plane.

With TrueKeys the trunk's menu is on `U`: a tap stores the long guns, holding it clears the trunk. A bag goes into a trunk that has something in it with `U` too. `R` keeps its punches and kicks. To change the key, move `ID_2A7` and `ID_2B7` to another one under `[native]` in `truekeys.ini`.

Some lines of `truekeys.ini` press a key no keyboard has (`F13` to `F24`), and `[native]` says what the game does on it: `E` on foot presses `F21`, which picks a weapon up. Where your file has such a line but nothing for that key in `[native]`, Darner puts the usual line back at the start. A line you emptied (`F21 =`), took out with a `#` or replaced with a key of your own stays as you have it.

### Gradual gas on the keyboard (`F1 → Controls → Gradual gas on keyboard`)
The gas key gives full gas at once by default. With this row the gas rises over the time you choose while the key is held, so a car pulls away with less wheelspin. It works at once and with both keyboard layouts, and is kept in `truekeys.ini` (`gas_rise_ms`) or `bindings.ini` (`GasRiseMs`), in thousandths of a second: `0` is off. Controllers are not changed.

### Key press strength (`F1 → Controls → Key press strength`)
Keys and mouse buttons press a trigger fully by default. To press it less, set **Left trigger key strength** (aim, brake, aircraft throttle down) or **Right trigger key strength** (shoot, gas, aircraft throttle up) to any whole percentage from 1% to 100%. For example, at LT 60% holding the right mouse button holds the left trigger at 60%. Controllers are not changed, and neither are the world map's clicks.

To change it while playing, bind **Trigger strength up** and **Trigger strength down** under **Key bindings** (both are unbound by default). Each press moves both triggers by the **Key strength step** (5% by default; 1%, 2%, 10%, 20% or 25%), between 1% and 100%. The file also takes tenths (`62.5`). A short note at the top of the screen shows the new values. They are kept in `controls.ini`: **LT strength up / down** and **RT strength up / down** (also unbound by default) move one trigger alone, for a minigame that wants each trigger at its own level.

```ini
lt_strength = 60
rt_strength = 87.5
strength_step = 12.5
trigger_strength_up = PAGEUP
trigger_strength_down = PAGEDOWN
```

**Minigames that want a half-pressed trigger** (the safe drill, for one) cannot be passed with a full press: set the trigger the minigame uses to about 50-60% (or bind **Trigger strength up/down** and step it there during the minigame), then put it back to 100% afterwards.

With mouse and keyboard and Darner's own controls, Native does this by itself: at the drill a held mouse button pulls its trigger slowly (about 1.25 s from nothing to full) and lets go of it slowly. Everything else that asks for both triggers, such as exercises and meditating, takes a click as a full press at once.

### Vibration (`F1 → Controls → Vibration`)
Every row applies at once and is kept in `controls.ini`; the defaults (100%, all on) leave vibration as before.

- **Vibration strength** (0% to 100% in 1% steps): how strongly the grips vibrate — the game's rumble on any controller (Xbox, DualShock 4, DualSense) and the haptics of a DualSense (USB / Bluetooth) and a Steam Controller of 2026. 0% turns the grips off.
- **Trigger vibration strength** (0% to 100%): the trigger motors — an Xbox One / Series controller's impulse triggers (the game's trigger rumble and the vehicle feedback) and the trigger rumble a DualSense gets from the game. The triggers have their own row because they are felt under the fingers, apart from the grips. DualSense trigger resistance (adaptive triggers) is not vibration and keeps **DualSense trigger intensity**.
- **Game rumble** (on / off): everything the game itself asks for, grips and triggers, and a DualSense's haptics. Off leaves only the vehicle feedback.
- **Vehicle feedback** switches, one per case Darner's impulse triggers tell apart (Xbox One / Series controllers, build b99f876b; see `DARNER_IMPULSE_TRIGGERS`):
  - **Braking**: the left trigger's light hum while braking and its ABS pulses under hard braking.
  - **Wheel spin and drifts**: the right trigger's rumble when the wheels spin at launch and while sliding sideways.
  - **Gear shifts**: a short right-trigger pulse at each upshift (guessed from the speed).
  - **Engine damage**: the right trigger shakes under gas with a badly damaged engine.
  - **Crashes**: a pulse on both triggers when the vehicle suddenly loses speed.
  - **Landings**: a pulse on both triggers when the vehicle lands after a jump.

  In Native a passenger (in a taxi, say) feels only crashes and landings. A bicycle, a boat and an aircraft have no gear shifts there, and a speed that sways a little is no new shift.

A controller lies still while the keyboard and mouse are in use, from a second after its own last press, and vibrates again at its next one.

The game's own rumble cannot be split by situation: it reaches Darner only as motor levels, with nothing saying what caused them. `DARNER_IMPULSE_TRIGGERS=0` still turns the impulse triggers off entirely.

```ini
vibration_strength = 40
trigger_vibration_strength = 0
vibration_game = 1
vibration_braking = 1
vibration_traction = 0
vibration_shifts = 0
vibration_damage = 1
vibration_crashes = 1
vibration_landings = 1
```

### Showing PC Key-Cap Button Prompts In-Game
Aiming with the mouse and using a controller for the rest? **`F1 → Controls → Button prompts → Auto, mouse ignored`** (`DARNER_PROMPTS=nomouse`, from the next start) keeps the controller's buttons on screen until a key is pressed; moving or clicking the mouse no longer changes them. It works with Darner's own controls, not with TrueKeys.

With `DARNER_PROMPTS=auto` (the default) and `DARNER_CONTROLS=auto`, prompts follow the last device you used: key caps after a key, a mouse click or a deliberate mouse movement; PlayStation symbols after a DualSense/DS4; Nintendo labels after a Switch Pro Controller or a paired Joy-Con; Xbox prompts after another pad. Prompts already on screen (doors, vehicle and quick-time prompts) switch as soon as you change device. A controller picked in F1 > Controls always shows its own prompts, whatever is connected: Mouse and keyboard (`mnk`) key caps, Gamepad (`pad`) Xbox prompts, DualSense (`dualsense`) PlayStation symbols. To force key caps always, pick them in **`F1 → Controls → Button prompts`**, or set the variable in PowerShell before starting `darner.exe` from the same window:
```powershell
$env:DARNER_PROMPTS = 'keys'
```

Original exported icon classes follow the live style too, including hint UI that caches a class instead of looking it up again. Consumers that do not execute the UI scripts retain stock Xbox artwork rather than a keyboard-styled snapshot.

---

## 2. PlayStation DualSense / DualSense Edge / DualShock 4

Enhanced `darner.exe` includes **native HID support** over **both USB and Bluetooth** — no third-party remappers needed!

1. **Close DS4Windows and Steam completely** before launching! Both tools intercept or create virtual Xbox controllers that conflict with native HID polling.
2. Connect your DualSense or DualShock 4 via USB or Bluetooth and launch `series-s.cmd` or `series-x.cmd`.
3. **PlayStation Prompts** (`Cross`, `Circle`, `Square`, `Triangle`, `L1`–`R2`, `Touchpad`) activate **automatically** when `DARNER_PROMPTS=auto` detects a PlayStation controller.
4. **Full PS5 DualSense Features** activate **automatically** whenever a PlayStation pad is connected — including pads woken from sleep or plugged in **after** `darner` starts (build `b99f876b`; Xbox controllers keep stock Xbox rumble and trigger behavior while no PlayStation pad is connected, and with `DARNER_CONTROLS=auto`, `DARNER_PROMPTS=auto` switches to PlayStation prompts once the pad is used):
   - **Adaptive Triggers** (`DARNER_DS_TRIGGERS=1`, default auto): byte-accurate PS5 trigger effects (`Weapon`, `Feedback`, `MultiFeedback`, `Slope`, `Vibration`, `MultiVibration`) on L2 & R2 over USB and Bluetooth. Active triggers are automatically released (`0x05`) and rumble motors stopped when the game exits so triggers do not stay stiff.
   - **R2 Vehicle Throttle Notch** & **PS5 Rumble Curve**: authentic PS5 70% R2 car throttle bump and PS5 dual-motor rumble split.
   - **Dynamic Light Bar**: follows the title's live PS5 light bar effects (e.g. flashing red/blue police lights) unless overridden via `DARNER_DS_LIGHTBAR`.
   - **USB Audio Haptics (`PadHaptics`)** (`DARNER_DS_HAPTICS=1`, default auto): streams the title's `PadHaptics` submix to channels 3–4 (the actuators) of the 4-channel USB DualSense audio endpoint when connected over USB. Channels 1–2 are zeroed, so the **DualSense built-in speaker stays silent**.
   - **In the native version** the haptics play over USB and Bluetooth, and the phone, calls, the GPS and the police radio come from the controller's own speaker, as on a PlayStation 5.
   - **Capacitive Touchpad** (`DARNER_DS_TOUCHPAD`, default `auto`/`on`, USB and Bluetooth): on the world map (build `b99f876b`), **1-finger drag** pans the map and **2-finger pinch** zooms smoothly around the center reticle; during gameplay, deliberate **4-direction 1-finger swipes** emit D-pad taps (up/down/left/right) with deadzone and duration filtering to ignore accidental thumb brushes. Set `DARNER_DS_TOUCHPAD=map` for map pan/pinch only, `split` to also split right-half clicks to `Menu` (left half stays `View`), or `0`/`off` to disable capacitive gestures (physical click stays `View`).
   - **With `SDL3.dll`** beside `darner.exe` (section 3): Darner's own reader still reads the DualSense and DualShock 4, with their trigger effects, light bar and haptics; SDL leaves them out (`host pads: 054C:... left out (read by Darner's own PlayStation reader)` in `play.log`) and reads the other pads. With `DARNER_DUALSENSE=0` SDL reads them too, without those.
5. **Optional Customization** (live in **`F1 → Controls → Controller`**, or by setting the variable in PowerShell before starting `darner.exe` from the same window):
   - **DualSense trigger intensity** (`DARNER_DS_TRIGGER_STRENGTH`): scale adaptive trigger strength live between `Strong` (default), `Medium`, `Weak`, or `Off`
   - **DualSense light bar** (`DARNER_DS_LIGHTBAR`): switch live between `Dynamic (game)`, `Off`, `Blue`, `Red`, `Amber`, `Magenta`, `White` (or set any `#RRGGBB` hex color in env)
   - **DualSense haptics** (`DARNER_DS_HAPTICS`): on, off or automatic. Classic has a gain (`DARNER_HAPTICS_GAIN_DB`, `0` to `+14 dB`, default `+8 dB`); the native version has **Haptics boost**, off as on a PlayStation 5.
   - **Native version only**, all of it live in **`F1 → Controls`** (the finer rows in Expert):
     - **Controller speaker** (`DARNER_DS_SPEAKER`, `DARNER_DS_SPEAKER_VOLUME`): the controller alone (default), the controller and the main output, or the main output alone; the phone and the police radio can each be left out. With headphones in the controller, two wired DualSense controllers, or the keyboard and mouse or another pad in use, they stay on the main output. **Mute button** moves them there and back.
     - **Trigger strength** `0` to `20` (`10` as on a PlayStation 5), one for each trigger on foot and at the wheel, and **Steady trigger resistance**.
     - **Light bar**: also green and purple, a color for each of the two people played, police lights on or off; **wanted stars** on the five player lights.
     - **Touchpad**: map, swipes, both or neither; its speed; the map's direction; what each swipe presses, and what it holds while the finger stays.
     - **Controller connection** (`DARNER_DS_LINK`): the cable first, always Bluetooth, or the cable alone.
   - `$env:DARNER_DS_TRIGGER_RUMBLE = 'wall'` (Classic: use rigid wall instead of 28–80 Hz vibration for scalar trigger rumble fallback)
   - `$env:DARNER_PROMPTS = 'xbox'` (if you prefer Xbox ABXY icons on a PlayStation pad)
6. **Create and the touchpad**: on PlayStation pads the **touchpad click is Select** (the console's View). **Create** (DualShock 4: Share) no longer acts as Select; it is a modifier for hotkeys. `$env:DARNER_PS_CREATE_SELECT = '1'` brings back Create as Select.
   - **Create + Options** (or touchpad + Options) opens and closes the F1 menu, as does **Create + L1 + R1**. On an Xbox pad the same combinations are **View + Menu** and **View + LB + RB**. View or Menu pressed alone reaches the game about a tenth of a second late, so starting a combination never opens the map or the pause menu behind F1.
   - **Create + touchpad click** switches first / third person (as F7; the default controller hotkey below).
   - Xbox pads have no Create button: a Create combination (here, in `DARNER_PAD_HOTKEYS` or on the Trainer tab) does nothing on them. Use View as the modifier there.
7. **Controller hotkeys** (`DARNER_PAD_HOTKEYS`): **hold Create and click the touchpad** to switch first-person view (as F7). The buttons of a hotkey are kept from the game while held, so the touchpad click does not also act as Select. Set your own as `action=button+button`, several split by `,` or `;`:
   - actions: `first_person` (F7), `settings` (F10)
   - buttons: `a`/`cross`, `b`/`circle`, `x`/`square`, `y`/`triangle`, `lb`/`l1`, `rb`/`r1`, `lt`/`l2`, `rt`/`r2`, `ls`/`l3`, `rs`/`r3`, `view`/`select`, `menu`/`options`, `up`, `down`, `left`, `right`, `create`, `touchpad`, and where the pad's input path sees them (section 5) `guide`, `misc`, `paddle_r1`/`p1`, `paddle_l1`/`p3`, `paddle_r2`/`p2`, `paddle_l2`/`p4`
   - For one button alone, or for macros, use controller bindings instead (section 5).
   - Xbox example: `$env:DARNER_PAD_HOTKEYS = 'first_person=view+rs'` (on Xbox, View stays Select; its press reaches the game before the combination completes)
   - `none` turns all hotkeys off; a list replaces the default.

---

## 3. Other Controllers via SDL3 (Switch Pro, 8BitDo, Generic Bluetooth/USB Pads)

Without extra files, `darner.exe` reads pads through **XInput**, which only sees Xbox controllers (and pads that pretend to be one). A Nintendo Switch Pro Controller, 8BitDo pads in Switch/Android mode, or a generic Bluetooth gamepad can work everywhere else in Windows and still do nothing in the game.

Without SDL3, Darner's own generic reader picks up many such pads, but with no rumble and only the buttons it knows. With `SDL3.dll` the same pad gets rumble and, where SDL knows them, its extra back buttons: a player's 8BitDo Ultimate 2C got both over Bluetooth, and over its 2.4 GHz dongle when started in D-input mode (hold B while powering on). Pads in X-input mode have rumble without SDL3 but no extra buttons, since XInput has no place for them.

PlayStation pads (DualSense, DualShock 4) stay with Darner's own reader, triggers and light bar included (see section 2).

`darner.exe` can read those through **SDL3**'s gamepad API. It loads `SDL3.dll` at startup if the file is there; releases are `darner.exe` alone, so `darner.exe setup` fetches it for you, or you add it yourself:

1. Download the official Windows build from the [SDL releases](https://github.com/libsdl-org/SDL/releases): `SDL3-<version>-win32-x64.zip` (darner is built against SDL 3.4's headers; take a 3.4.x or newer release; only some wired Switch Pro controllers that speak a protocol of their own need SDL 3.5.0 or newer).
2. Extract **`SDL3.dll`** only into the same folder as `darner.exe`. To keep it somewhere else, set `$env:DARNER_SDL_PATH` to that folder in PowerShell before starting `darner.exe` from the same window.
3. Start the game as usual. `Darner\logs\play.log` says which reader is in use:
   - without the DLL: `host pads: from XInput, which sees no DualShock 4 or DualSense: SDL3.dll not loaded from …`
   - with it, when a pad connects: `host pads: connected: <pad name>`
4. As with the DualSense, close Steam (Steam Input) and remappers such as DS4Windows / BetterJoy, so the pad isn't seen twice.

Notes:
- **Button prompts follow the last device used** with `DARNER_CONTROLS=auto`. SDL identifies a **Nintendo Switch Pro Controller** and a **combined pair of Joy-Con**, and these get Nintendo labels (`B`/`A`/`Y`/`X`, `L`/`R`, `ZL`/`ZR`, `+`/`−`) in the title's own button frames. Individual Joy-Cons, GameCube and generic pads keep Xbox prompts. A PlayStation pad read through SDL gets Xbox prompts unless a PlayStation pad was seen over HID at start; force any style with `$env:DARNER_PROMPTS = 'xbox'`, `'playstation'`, `'nintendo'` (also `switch` or `switch-pro`), or `'keys'` (for controllers whose receiver hides their identity; keys works with Darner's own controls). With `DARNER_CONTROLS=mnk`, `pad` or `dualsense`, prompts stay those of the chosen device (key caps, Xbox, PlayStation).
- **Input starts once pipeline compilation reaches 100 %**, the same as for any pad.
- **A DualSense read by SDL gets no adaptive triggers or light bar effects** (see section 2). Leave `SDL3.dll` out if you only play with a PlayStation pad.

### Steam Controller (2026)

On its wireless dongle, read through `SDL3.dll`, with Steam closed. F1 > Controls > Controller, both at once and without an effect on any other pad:

- **Steam Controller haptics** (`sc_haptics`, on): the grips play what a DualSense's actuators would, the two motors of ordinary rumble included, and the touchpads play the vibration of the adaptive triggers (their resistance is nothing a touchpad can do; **Adaptive triggers** off ends it as well). Off: SDL's ordinary rumble. **Vibration strength** and **Game rumble** count here too. (With **DualSense haptics** off at the start, `DARNER_DS_HAPTICS=0`, the engine's haptics are not taken for any pad.) While a DualSense beside it is the controller used last, the grips do not play the engine's haptics.
- **Gyro aiming on a PlayStation pad** (`ds_gyro`, off): the same for a DualSense or DualShock 4 that Darner reads itself, by cable or Bluetooth (F1 > DualSense).
- **Gyro aiming** (`sc_gyro`, 100 %): on foot or as a passenger, while the left trigger is held, the camera turns as far as the controller does, sideways and up and down. 25 to 300 %, or off, which also switches the controller's sensors off. The sticks and the mouse work beside it.

By cable or over Bluetooth it is a pad like any other through SDL: neither has been tried there. The log names it (`grips: the Steam Controller's grips play the engine's haptics`, and once a minute how the stream went).

### Nintendo Layout: Buttons by Printed Letter Instead of Position

SDL reports face buttons **by position**: the bottom button is Xbox **A**, which on a Nintendo pad is printed **B**. So when the game shows "A", you press the button labelled B (and X/Y are swapped the same way). The shoulders, triggers, `+`/`−` and stick clicks already line up (L/R = LB/RB, ZL/ZR = LT/RT, `+` = Menu, `−` = View). With the Nintendo prompt style the pictures are labelled by the Nintendo pad's printed buttons in those same positions: the bottom icon reads **B**, the right **A**, the left **Y** and the top **X**; the shoulders read **L**/**R**, the triggers **ZL**/**ZR**, and Menu/View **+**/**−**. The input itself is unchanged.

To have the printed letters match the on-screen Xbox letters instead, give SDL a mapping with A↔B and X↔Y swapped. SDL reads `SDL_GAMECONTROLLERCONFIG` from the environment when it starts, so run this line in PowerShell and then start `darner.exe` from the same window. (To change only the letters shown, **`F1 → Controls → Button prompts → Nintendo`** is enough.) The line covers the **Nintendo Switch Pro Controller** over Bluetooth (`0500…`) and USB (`0300…`):

```powershell
$env:SDL_GAMECONTROLLERCONFIG = "0500b7e67e0500000920000000006803,Nintendo Switch Pro Controller,a:b1,b:b0,back:b4,dpdown:h0.4,dpleft:h0.8,dpright:h0.2,dpup:h0.1,guide:b5,leftshoulder:b9,leftstick:b7,lefttrigger:a4,leftx:a0,lefty:a1,rightshoulder:b10,rightstick:b8,righttrigger:a5,rightx:a2,righty:a3,start:b6,x:b3,y:b2,misc1:b11,`n0300b7e67e0500000920000000006803,Nintendo Switch Pro Controller,a:b1,b:b0,back:b4,dpdown:h0.4,dpleft:h0.8,dpright:h0.2,dpup:h0.1,guide:b5,leftshoulder:b9,leftstick:b7,lefttrigger:a4,leftx:a0,lefty:a1,rightshoulder:b10,rightstick:b8,righttrigger:a5,rightx:a2,righty:a3,start:b6,x:b3,y:b2,misc1:b11,"
```

- The mapping is SDL's own default for this pad with only `a`/`b` and `x`/`y` exchanged; `` `n `` separates the two lines.
- Other pads have their own GUID (the first field). Take that pad's default SDL mapping and swap the same four entries.
- It is read only at startup and counts for that PowerShell window alone: start `darner.exe` another way to go back to positional buttons. To have it at every start, keep the line in a `.ps1` file of your own with `& .\darner.exe` below it.

---

## 4. Native `mods\` Loader & Trainers

In Native mode, `Darner\darner.exe` is the launcher. It starts a separate game process, `Darner\native\darner.exe`. The game loads ordinary `.dll` and `.asi` plugins from the mods folders at startup. They need no proxy DLL.

1. Create a **`mods`** folder inside your `Darner\` folder (`Darner\mods\`).
2. Drop your trainer `.dll` or `.asi` (e.g., `trainer.dll`) into `Darner\mods\`.
   - **ViceHook plugins:** a mods folder with `ViceHook.dll` in it is a ViceHook plugin folder. ViceHook loads **every** `.asi` beside it itself (its plugins), from a copy in `%TEMP%` so that Insert can reload them. ViceHook hooks `GetModuleFileName` so that each copy still reports its path in the mods folder, and a plugin finds the files beside its `.asi` there. If that hook cannot be enabled, ViceHook loads the plugins in place instead. So once ViceHook has loaded, darner leaves those `.asi` files to it instead of loading them a second time. If `ViceHook.dll` fails to load, darner loads them itself, as without ViceHook. To have a standalone `.asi` trainer loaded by darner alone, put it in another mods folder, such as `%LOCALAPPDATA%\darner\mods`.
3. **Z-ROX Controller Hold (`DARNER_TRAINER=1`):** When `DARNER_TRAINER=1` is set, `darner.exe` maps the shared Z-ROX memory page (`0x5A52_4F58_0000`) so navigating the Z-ROX menu on a gamepad pauses D-Pad / A / B / LB / RB inputs in-game automatically.
4. Set `$env:DARNER_NO_MODS = '1'` to skip the mods folders.

**Proxy DLLs** depend on which process loads them. `winmm.dll` and `xinput1_4.dll` beside the launcher are loaded into the game by their full path, before the mods and also with `DARNER_NO_MODS=1`; one beside the game (in `native\`) takes their place.

`dxgi.dll` (ReShade) and `version.dll` are not loaded from beside the launcher: their place is the folder `native\`, beside the game. At startup the log names those that lie beside the launcher only. That a file is in `native\` does not prove that it loaded or that it works with the game.

---

## 5. Controller Bindings (`F1 → Controls → Controller bindings`)

Any controller button, the extra ones too (back paddles, Guide / PS, Share / mute), can do something else than it does now: open the F1 menu, show the F3 panel, switch first / third person, play a macro of pad inputs, act as another of the game's buttons, or nothing.

**In F1:** open `Controls`, scroll to `CONTROLLER BINDINGS`. Each button has a row; left and right (or Enter for the list) pick what it does, X / Space puts it back to `Default`. Not sure which row a paddle is? Pick `FIND A BUTTON`, press Enter, then press the button: the list jumps to its row. A change takes effect at once and is saved to `settings.ini`.

**What a button can do:**

| In F1 | In `settings.ini` | What it does |
|---|---|---|
| Default | `default` | What the button did before (an unbound button is left exactly as it was). |
| Nothing | `none` | Turns the button off. |
| F1 menu | `menu` | Opens or closes the F1 menu. |
| F3 panel | `stats_panel` | Shows or hides the F3 stats panel. |
| First / third person | `first_person` | As F7. |
| Macro 1 to 4 | `macro_1` … `macro_4` | Plays that macro once per press. |
| Acts as A, B, … | `pad:a`, `pad:lt`, … | Holds that game button while held (a trigger is pulled fully). |
| Trainer: … | `trainer:heal`, `trainer:invincible`, … | Runs that Trainer tab option once per press (a switch flips on or off). Set from the Trainer tab (see Trainer hotkeys); not in this list. |

A bound button never reaches the game while it is held (a bound trigger's pull neither), so the press that opens F1 does not also act in the game. While F1 is open only `menu` bindings act: the menu always keeps its own buttons, whatever you bound.

**In `settings.ini`** (beside your saves; the F1 rows write the same lines):

```ini
[controller]
bind_paddle_r1 = menu
bind_paddle_l1 = stats_panel
bind_paddle_r2 = macro_1
bind_paddle_l2 = pad:a
bind_misc = none
macro_1 = lb+rs_right 400, lb 100, wait 50, a
```

Button keys: `a`, `b`, `x`, `y`, `lb`, `rb`, `lt`, `rt`, `ls`, `rs`, `view`, `menu`, `up`, `down`, `left`, `right`, `create`, `touchpad`, `guide`, `misc`, `paddle_r1`, `paddle_l1`, `paddle_r2`, `paddle_l2` (also `cross`, `circle`, `square`, `triangle`, `l1`…`r3`, `options`, `share`, `ps`, `mute`, `p1`…`p4`).

A combination is written `bind_<modifier>_<button>`, the modifier being `create` (PlayStation pads only), `view`, `ls` or `rs` held while the button is pressed: `bind_view_y = macro_2`. It takes any of the values above; the Trainer tab writes these lines for its hotkeys. Create or View + `menu` (the F1 menu), any modifier + `touchpad` and Create or View + `create` / `view` (first / third person) are Darner's own, and two modifiers cannot be combined: such lines are left out, with a line in `play.log`.

### Trainer hotkeys

Trainer options get their hotkeys on the **Trainer** tab, not here. It shows a card per section (Player, Weapons, Vehicle, Police, World, Teleport, Spawn, Money, Character, Camera & HUD, Story, and Bound hotkeys), each saying how many options it has and how many are on (Spawn: how many vehicles; Bound hotkeys: how many options have one); the arrows move between the cards, Enter opens a section's page, and back returns to the cards. Spawn's page has a row per class of vehicle: left and right pick one by its name, Enter (or a click) spawns it, and the row says how it is going (waiting, loading, placing). The new vehicle is put on the ground and is yours, not stolen, with its tracker taken off (Vehicle's **Remove tracker** does that for any vehicle you're in; its first use looks for the title's trackers in its memory, a few seconds). **Don't tempt me**, under the cards, asks first, then takes the Trainer tab away and stops every trainer option and hotkey until `dont_tempt_me = off` is set again in `trainer.ini` (beside `settings.ini`). Pick an option and press **Triangle** (PlayStation), **Y** (Xbox), or **F** / **H** on the keyboard: **Set hotkey**. The footer shows it on this tab; Reset all stays on the bar under the list and on the other tabs.

Then press what you want:

- **Controller:** hold a modifier, then press a button. The modifiers are **Create** (PlayStation pads), **View** (Xbox; on PlayStation pads that is the touchpad's click), **L3** and **R3**. A paddle, Guide or Share / mute works on its own.
- **Keyboard:** a key, with Ctrl, Shift or Alt held if you like (`Ctrl+H`).
- **Circle / B** or **Esc** cancels; **Square / X**, **Delete** or **Backspace** clears the option's hotkeys. After 15 seconds without a press, nothing changes.

The hotkey shows on the option's row, beside its value (`CREATE + SQUARE  /  CTRL+H`). Each option has one controller combination and one key; setting a new one replaces the old one. A combination another option already has is named (`… is used by Heal`): press it again to move it to this option. Some combinations are refused: Create or View + Options (the F1 menu), Create or View + touchpad (first / third person), two modifiers together, and Darner's keys Esc, F1, F3, F7, F10 and F11.

Nothing is bound by default. While a combination is held, neither its button nor its modifier reaches the game. A modifier pressed on its own still does: View alone still acts in the game until the second button goes down. Create + LB + RB also opens F1, so binding Create + LB or Create + RB removes that route. Create + Options still works.

Where they are kept:

```ini
; settings.ini
[controller]
bind_create_x = trainer:heal      ; Create + Square
bind_view_y = trainer:waypoint    ; View + Y
bind_paddle_r1 = trainer:flip     ; a paddle alone

; trainer.ini
[keys]
heal = Ctrl+H
```

Lines saved by earlier builds' CREATE COMBINATIONS list (`bind_create_<button> = trainer:…`) keep working as they are, and show up on the Trainer tab.

### Macros

A macro is written in `settings.ini` as steps split by commas, played on the controller whose button started it:

- `a` — a tap: down 80 ms, then up 40 ms.
- `lb 400` — held for 400 ms (`400ms` and `0.4s` work too), then the next step follows at once: `lb 400, lb+a 100` keeps LB down while A is added.
- `lb+rs_right 300` — buttons joined with `+`. `lt` and `rt` pull a trigger fully; `ls_up`, `ls_down`, `ls_left`, `ls_right`, `rs_up` … push a stick fully.
- `wait 150` — nothing pressed for 150 ms.
- `lb hold` — held until you let go of the bound button, then the macro goes on.

At most 64 steps (a tap counts as two), 10 s a step and 30 s in all. Pressing the button again while its macro plays does nothing. A macro presses the game's own buttons, so write it for the game's controls as you have them set (for a quick item use: the buttons and stick moves you would make by hand, with short waits where the game needs to catch up). A line with a mistake is left out and `play.log` says where (`settings: [controller] macro_1: ...`); its button stays bound and does nothing.

### Which buttons each input path sees

Darner reads controllers one of two ways, and `play.log` says which (`host pads: from SDL ...`, or `PlayStation pad connected` for the PlayStation reader):

| Button | XInput (no `SDL3.dll`) | PlayStation reader (no `SDL3.dll`) | SDL3 (`SDL3.dll` present) |
|---|---|---|---|
| Console buttons, triggers, sticks | yes | yes | yes |
| Create / Share, touchpad click | — | yes | yes (PlayStation pads) |
| Guide / PS button | no (Windows keeps it) | yes (PS button) | yes |
| Share (Xbox Series) / mute (DualSense) | no | mute: DualSense yes | yes, where SDL's driver for the pad gives it (`misc`) |
| Xbox Elite paddles P1–P4 | no | — | yes, where SDL's driver for the pad gives them |
| DualSense Edge back buttons | — | yes (`paddle_l1`, `paddle_r1`) | yes, where SDL's driver for the pad gives them |
| DualSense Edge Fn buttons | — | yes (`paddle_l2`, `paddle_r2`) | yes, where SDL's driver for the pad gives them |
| Other pads' extra buttons (generic HID, Stadia) | — | — | only what SDL maps to guide, misc or a paddle |
| 8BitDo Ultimate 2 L4 / R4 / PL / PR | XInput mode: no | generic HID reader: with `DARNER_PAD_BUTTONS` (below) | yes, in a mode where it shows as an 8BitDo pad (below) |

- **XInput** reports only the console pad's buttons: an Xbox Elite's paddles reach Darner only as the buttons the Xbox Accessories app maps them to. Bind those buttons, or install `SDL3.dll` (section 3).
- **Windows.Gaming.Input** and Microsoft's **GameInput** would report the Elite's paddles, but Darner does not read controllers through either (Windows.Gaming.Input is used only for the impulse triggers' output).
- With **Guide** bound, Windows (Game Bar) may also act on the Xbox button; turn that off in Windows' Game Bar settings if it gets in the way.
- **On PlayStation pads** the touchpad click also counts as `view` (it is the game's Select): binding `view` binds the touchpad click too. Bind `touchpad` to change only the click.
- **8BitDo Ultimate 2 (L4, R4 and the PL / PR back buttons):**
  - In **XInput mode** (X on the mode switch, dongle or cable) Windows sees an Xbox 360 pad: the four extra buttons never arrive, on any path, unless you map them on the pad (or in 8BitDo's Ultimate Software) to a regular button, which you can then bind here.
  - In **Switch mode** it is a Switch Pro Controller, which has no extra buttons: the same applies.
  - In a mode where Windows shows it as an **8BitDo pad** (vendor 2DC8, for example product 6012 or 6011), with `SDL3.dll` present SDL's 8BitDo driver reads them: **R4 = `paddle_r1`, L4 = `paddle_l1`, PR = `paddle_r2`, PL = `paddle_l2`**. Update the pad's firmware first. FIND A BUTTON shows which row each one lands on.
  - Without `SDL3.dll`, the same pad is read by Darner's generic HID reader (OTHER CONTROLLERS on). Open Windows' `joy.cpl` → the pad → Properties, press each button and note its number, then set all twenty numbers: `$env:DARNER_PAD_BUTTONS = 'A,B,X,Y,LB,RB,LT,RT,View,Menu,LS,RS,0,0,0,0,R4,L4,PR,PL'` (each name replaced by its number, `0` for none). The four last numbers become `paddle_r1`, `paddle_l1`, `paddle_r2` and `paddle_l2`.
- A combination in `DARNER_PAD_HOTKEYS` (section 2) is checked before the bindings; a bound button acts on its own press, so avoid binding a button that is part of a hotkey combination.

---

## 6. F-keys and the F1 menu

| Key | What it does |
|---|---|
| **F1** or **F10** | Opens and closes the F1 menu (it releases the mouse while open). On a pad: Create / View + Options / Menu, or Create / View + LB + RB (section 2). |
| **F2** | Shows or hides the box that says what limits the frame rate (F1 > Display and info > What limits FPS). It is at the top in the middle, or in a corner if the stats are in its way. |
| **F3** | Shows or hides the stats panel (F1 > Stats panel). |
| **F4** | Shows or hides the FPS line at the top (FPS and, with frame generation, FG), until the next start; F1 > Display and info > FPS at the top sets whether it shows at start. |
| **F5** | With mouse and keyboard: keys act as on foot at the wheel, until pressed again (section 1). |
| **F6** | With mouse and keyboard: captures or releases the mouse. |
| **F7** | First / third person (also Create + touchpad click). F1 > Controls > `F7 changes the view` Off leaves the key alone. Game build b99f876b only. |
| **F8** | With mouse and keyboard: vehicle camera auto-center on or off. |
| **F9** | Cycles the performance panel: small, medium, large, off. In the Darner layout with mouse and keyboard on, F9 captures or releases the mouse instead. |

**Your own keys.** The menu, the box that says what limits the frame rate, the stats panel, the FPS line and the performance panel have their keys on the **F1 > Keyboard/Mouse** tab, like **Screenshot**; the search finds their rows, and with Darner's own controls they are under **F1 > Controls > Key bindings**. Their `controls.ini` lines are `show_menu` (**F1, F10**), `show_limits` (**F2**), `show_stats` (**F3**), `show_fps` (**F4**) and `show_panels` (**F9**); `none` leaves one with no key, except that an empty `show_menu` falls back to F10 so the menu cannot be lost. F10 itself stays with Darner while `F1 to F4 for Darner` is on: when `show_menu` names keys, F10 opens the menu only if it is one of them and `F10 opens this menu` is on; otherwise it does nothing (so Windows does not open the window's own menu).

**F1 > Controls > `F1 to F4 for Darner`** Off leaves the four physical keys F1, F2, F3 and F4 to mods, whatever they are bound to. F10 still opens the menu, and everything those keys do can be switched in it.

**F1 > Controls > `F10 opens this menu`** Off, F10 does nothing in Darner, for other programs that use it. The menu's own key opens it then. While `F1 to F4 for Darner` is off, F10 opens it all the same.

Esc, F1, F3, F7, F10 and F11 are Darner's own: they cannot be given to a trainer option.

**In the F1 menu:** the arrows (or the D-pad and left stick) move, **Enter** / **A** changes or opens, **Esc** / **B** goes back or closes, **Tab**, **Page Up** / **Page Down**, **Q** / **E** or **LB** / **RB** change the tab, **Space** / **X** puts the row back to its default, and **F** / **Y** resets everything (on the Trainer tab, F, H and Y set a hotkey instead). **/** opens a search over every row; Esc closes it. **T** opens and closes Tools; on a pad, tap **View** (Create on a PlayStation pad) on its own. **Ctrl + arrows** (on a pad, hold **View** and press the D-pad) move the menu around the screen, and **Ctrl + Home** puts it back in the middle. Where it sits is saved in `settings.ini` (`menu_position`).

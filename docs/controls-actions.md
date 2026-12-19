# Game actions and their keys

The game is made for a controller, so one pad button does several actions,
told apart by context, hold time or combination. Darner gives each action that
shares a button its own key under **F1 → Controls → Key bindings**.

## How a separate key works

Keys that work a **game action** (column *How Darner does it*: `control`) do not
press a pad button. While such a key is held in its context, Darner holds the
game's own control for that action at 1.0 every script update
(`SetControlValueNextFrame`, through the trainer's script hook,
`trainer::hold_controls`), and the key is taken away from every pad binding in
that context, so its other action does not happen too. Out of its context the
key keeps its other bindings (Classic PC's `G` walks on foot and honks in a
vehicle). This needs build 1.0.2.1 (the script hook). Without the hook these
keys are free again; only Horn, Nitrous and Headlights then fall back to their
pad buttons (LS, LS with full throttle, X at the wheel, as before).

## Keyboard rows work actions, not pad buttons

In the Classic PC and Custom layouts, the rows named after a pad button
(`Jump (A)`, `Crouch (B)`, `Enter vehicle (Y)`, …) also work
the game's own action, not the button (`mouse::direct`). While the key is held,
Darner holds the row's action for where the player is (A: the pad's A on foot (it jumps, and greeting a character reads it; `JUMP` alone jumped instead);
B: `DUCK` on foot; Y: the pad's Y on foot and at the wheel (the trunk and other Y prompts read it; `ENTER` alone left the trunk shut, and `VEH_EXIT` alone left a rideshare ride unskippable) / `VEH_EXIT` piloting; LS: `SPRINT` on foot; RB: `COVER`; RS: `LOOK_BEHIND`; LS+RS: `SPECIAL_ABILITY`;
View: `NEXT_CAMERA`; Menu: `FRONTEND_PAUSE`; Map: `MAP`; D-pad Up: `PHONE`;
D-pad Right and Interact: `CONTEXT`; the handbrake row `VEH_HANDBRAKE`; the
pilot's yaw and fire `VEH_FLY_YAW_*` / `VEH_FLY_ATTACK`) together with its
button's menu actions (`FRONTEND_*` and `SCRIPT_*`, which prompts, minigames and
scripted screens read). Jump and Crouch hold no menu action and press nothing in menus;
**Confirm** and **Cancel** accept and back out, and never jump or crouch. In
the weapon and radio wheels the mouse picks a slot and holds it, and the
scroll wheel steps through them, in every layout.

Still on the pad button: the sticks and triggers (movement, look, aim, shoot,
throttle), the weapon wheel (LB), the radio wheel, melee (X, its control is not
verified), D-pad Down and Left (tap and hold differ), a row where it has no
action (B in a vehicle), and every key while the game's pause or other menus,
the map, the weapon wheel or the phone are up. On the phone the left mouse
button selects (A) and the right one goes back (B). The Darner layout's keys press
their pad buttons, its stand-in keys for unbound pad buttons (Q, E, Tab, F, H,
…) too (v2026.12.16.02 had them work actions there as well: Shift forced a jump
and the stand-in keys did nothing in play); its Confirm and Cancel are Enter
and Backspace. At the wheel A and LS keep the driving keys'
handling (lean, handbrake and horn rows). Without the script hook every row
presses its pad button as before.

Contexts: **on foot** (no seat), **vehicle** (driver or passenger of a car, bike
or boat), **pilot** (aircraft pilot's seat), **anywhere**.

All new keys are unbound in every layout. Classic PC keeps `G` (horn) and `H`
(headlights).

## Control ids

A control id is the joaat hash of its name (`INPUT_<NAME>`). The title's own
control table (build 1.0.2.1, `.rdata` 0x6190040..0x6190da8, 858 ids, 4 bytes
each) was searched for candidate names: **verified** means the hash is in that
table. The table holds no names, so ids whose names were not guessed stay
unknown (about 530 of 858).

## Inventory

| Action | Context | Pad input | How the game tells it apart | Darner key (Darner / Classic PC / Modern PC) | Control | Status |
|---|---|---|---|---|---|---|
| Sprint | on foot | LS | context (LS is horn / nitrous in a vehicle) | Ctrl / Ctrl / Ctrl (LS); **Sprint (on foot)**: none | `SPRINT` | made separate here |
| Horn | vehicle | LS | context, throttle let go | — / G / none (**Horn**) | `VEH_HORN` | made separate here (control; pad fallback) |
| Nitrous | vehicle | LS while accelerating | combination with throttle | none (**Nitrous**) | `VEH_CAR_BOOST` | made separate here (control; pad fallback). Meaning read from the name; check in game |
| Landing gear | pilot | LS | context | none / G / none (**Aircraft: landing gear**) | `VEH_FLY_UNDERCARRIAGE` unverified | separate already (pad L3) |
| Jump | on foot | A | context | Shift / Shift / Shift (A); **Jump (on foot)**: none | `JUMP` | made separate here |
| Handbrake | vehicle | A | context | Space (**Driving handbrake**) | `VEH_HANDBRAKE` | separate already (pad A) |
| Confirm | menus | A | context | Enter / Enter / Enter | `FRONTEND_ACCEPT` | separate already (Confirm key) |
| Skip cutscene | cutscene | A (hold) | context, hold | **Skip cutscene**: none | `SKIP_CUTSCENE` | made separate here |
| Crouch | on foot | B | context | R / Backspace / R (B); **Crouch (on foot)**: none | `DUCK` | made separate here |
| Back | menus | B | context | Backspace / Backspace / Backspace | `FRONTEND_CANCEL` | separate already (Cancel key) |
| Melee | on foot | X | context | Space / Space, B / Space (X) | `MELEE_ATTACK` (meaning unverified) | not separated: which melee control the pad press maps to is not known |
| Headlights | vehicle | X (tap) | context, tap | — / H / none (**Headlights**) | `VEH_HEADLIGHT` | made separate here (control; pad fallback) |
| Duck in vehicle | vehicle | X (hold) | context, hold | **Duck (in vehicle)**: none | `VEH_DUCK` | made separate here |
| Headlight mode (full beam) | vehicle | X (guessed: double tap / hold) | unknown | **Headlights: next mode**: none | `VEH_HEADLIGHT_NEXT` | made separate here; meaning read from the name |
| Auto drive | vehicle, cinematic camera | X (hold) in cinematic camera | context (cinematic camera), hold | Space yields to X in cinematic camera; **Auto drive on / off**: none | `VEH_AUTODRIVE_TOGGLE` | made separate here |
| Cinematic camera | vehicle | B (hold, guessed) | hold | **Cinematic camera**: none | `CINEMATIC_CAM` (also `CINEMATIC_CAM_HOLD`) | made separate here; pad input guessed |
| Enter / hijack | on foot | Y | context | F / F, E / F (Y) | `ENTER` | separate already |
| Exit vehicle | vehicle | Y | context | **Exit vehicle**: none | `VEH_EXIT` | made separate here |
| Weapon wheel | on foot, vehicle | LB (hold) | hold | Tab (LB) | `OPEN_WHEEL_MENU` / `SELECT_ITEM_WHEEL` (meaning read from the names) | separate already (LB) |
| Holster / draw | on foot, vehicle | LB (tap) | tap vs hold | **Holster / draw weapon**: none | `TOGGLE_HOLSTER` / `VEH_TOGGLE_HOLSTER` | made separate here |
| Take cover | on foot | RB | context | Q / Q, Mouse3 / Q (RB); **Take cover (on foot)**: none | `COVER` | made separate here |
| Next wheel panel | weapon wheel open | RB | context (wheel open) | Q (RB) while the wheel is open | `SELECT_NEXT_WHEEL` | separate already (Cover key resumes RB in the wheel) |
| Vehicle fire | vehicle | RB | context | Mouse1 (RB at the wheel) | `VEH_ATTACK` | separate already |
| Aircraft fire | pilot | RB | context | none / Space, Num0 / none | `VEH_FLY_ATTACK` | separate already |
| Look behind | on foot, vehicle | RS | — | Mouse3 / C / C (RS) | `LOOK_BEHIND` (`VEH_LOOK_BEHIND` unverified) | not shared |
| Special ability / focus | on foot | LS + RS | chord | none / CapsLock / CapsLock (**Focus / Special**); **Special ability (on foot)**: none | `SPECIAL_ABILITY` (`FOCUS_CAM`, `FOCUS_CAM_HOLD` also exist) | separate already (chord key) and made separate here (control) |
| Camera view | anywhere | View | tap | V / V, M / V (View) | `NEXT_CAMERA` | not shared |
| Pause | anywhere | Menu | — | Esc / Esc, P / Esc, P | `FRONTEND_PAUSE` | not shared |
| Map | anywhere | Menu, then the map tab | menu | M → Menu (Modern / Classic `map`); **Map**: none | `MAP` | made separate here |
| Phone | on foot | D-pad Up | context (menus: up) | Up / Up, T / Up; **Phone (on foot)**: none | `PHONE` | made separate here |
| Switch character | on foot | D-pad Down (tap) | tap vs hold | Down; **Switch character (on foot)**: none | `SWITCH_CHARACTER` | made separate here |
| Character wheel | on foot | D-pad Down (hold) | hold | **Character wheel (on foot)**: none | `CHARACTER_WHEEL` | made separate here |
| Radio | on foot | D-pad Left | context | Left | `VEH_RADIO_WHEEL` unverified | not separated: no verified radio wheel id |
| Vehicle menu / radio wheel | vehicle | D-pad Left | context | — / Q / none (**Radio / vehicle menu**) | unverified | separate already (pad D-pad Left) |
| Indicator left / right | vehicle | D-pad Left menu | menu item | **Indicator left / right**: none | `VEH_INDICATOR_LEFT` / `VEH_INDICATOR_RIGHT` | made separate here |
| Next / previous station | vehicle | D-pad Left wheel | wheel | **Next / Previous radio station**: none | `VEH_NEXT_RADIO` / `VEH_PREV_RADIO` | made separate here |
| Radio on / off | vehicle | D-pad Left wheel | wheel | **Radio on / off**: none | `VEH_RADIO_ON_OFF` | made separate here |
| Interact | on foot | D-pad Right | context | Right (E in Modern) | `CONTEXT` / `CONTEXT_ACTION` | not shared |
| Aim / brake / aircraft throttle down | on foot / vehicle / pilot | LT | context | Mouse2, S at the wheel | `AIM` / `VEH_BRAKE` / `VEH_FLY_THROTTLE_DOWN` | separate already (move / flight keys) |
| Shoot / gas / throttle up | on foot / vehicle / pilot | RT | context | Mouse1, W at the wheel | `ATTACK` / `VEH_ACCELERATE` / `VEH_FLY_THROTTLE_UP` | separate already |
| Yaw left / right | pilot | X / B | context | none / A, D / none | `VEH_FLY_YAW_LEFT` / `VEH_FLY_YAW_RIGHT` | separate already |
| Lean forward / back | vehicle (bikes) | left stick | context | Shift / Ctrl at the wheel | `VEH_MOVE_UD` | separate already |

Counts: 43 actions inventoried; 20 separate already or not shared; 21 made
separate here (plus Horn, Nitrous and Headlights moved from pad presses to the
game's controls); 2 not separated (melee on foot, radio on foot: no verified
control for them).

## Other verified ids (not bound yet)

`PREV_CAMERA`, `SWITCH_CAMERA`, `SWITCH_CHARACTER_ALT`, `PHONE_CAMERA_TAP`,
`SPECIAL_ABILITY_ACTION`, `QUICK_THROW`, `THROW_CANCEL`, `COVER_AIM`,
`INSPECT_LR` / `_UD`, `PLAYER_MENU`, `CINEMATIC_CAM_EXIT`,
`CINEMATIC_CAM_HOLD`, `VEH_RELOAD`, `VEH_HANDBRAKE_ALT`,
`VEH_QUICK_ABILITY_TAP` / `_HOLD`, `VEH_DETACH`, `VEH_RAPPEL`, `VEH_ROOF`,
`VEH_JUMP`, `VEH_SHUFFLE`, `VEH_PUSHBIKE_JUMP`, `VEH_BOAT_*`,
`MELEE_ATTACK`, `MELEE_FIRE`, `MELEE_GRAPPLE`, `MELEE_GRAPPLE_RELEASE`,
`MELEE_COUNTER`, `SHOVE`, `PARACHUTE_ATTACK`, `EMOTE_TAUNT`, `EMOTE_GREET`,
`EMOTE_DANCE`, `EMOTE_ACTION`, `DANCE`, `LOOT`, `LOOT2`, `DROP`,
`DIVE_ASCEND`, `RADIAL_MENU_SPECIAL`, `SELECT_NEXT_WHEEL`,
`SELECT_ITEM_WHEEL`, `OPEN_WHEEL_MENU`, `CONTEXT_ACTION_ALT`,
`FRONTEND_PHOTO_MODE`, `FRONTEND_MAP_ZOOM`, `MAP_MENU_*`, and the older
on-foot, vehicle, aircraft, parachute, frontend, cursor and replay ids.

## Unverified names

Searched and **not** in the table: `VEH_NITRO`, `VEH_NITROUS`, `VEH_BOOST`,
`VEH_SPECIAL`, `VEH_CIN_CAM`, `VEH_RADIO_WHEEL`, `RADIO_WHEEL_UD` / `_LR`,
`VEH_LOOK_BEHIND`, `VEH_FLY_UNDERCARRIAGE`, `VEH_FLY_DUCK`, `VEH_ATTACK2`,
`VEH_HOTWIRE_LEFT` / `_RIGHT`, `VEH_HYDRAULICS_CONTROL_*`, `VEH_CAR_JUMP`,
`VEH_ROCKET_BOOST`, `VEH_HAZARD*`, `VEH_SIREN`, `SELECT_WEAPON`,
`WEAPON_WHEEL_UD` / `_LR` / `_NEXT` / `_PREV`, `THROW_GRENADE`,
`CELLPHONE_UP` / `_DOWN` / `_LEFT` / `_RIGHT` / `_SELECT` / `_OPTION`,
`INTERACTION_MENU`, `MELEE_ATTACK_ALTERNATE`, `SWITCH_SHOULDER` (its hash
only appears outside the table), `HOLSTER`, `WALK`, `CROUCH`, `FOCUS`.

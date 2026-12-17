//! The trainer's second set of options: noclip, the player's vehicle's
//! controls, suspect stars, the screen, the character and the story. Like
//! the first set (`super`), each one only calls the title's own script
//! functions, matched by hash in 1.0.2.1.

use std::time::{Duration, Instant};

use super::{Ctx, N, Thread, call, ent, f, idx, is_on, joaat, law, probe, put, set_on, to_v3, truthy, v3};

/// What the second set keeps between script updates.
#[derive(Default)]
pub(super) struct State {
    last_frame: Option<Instant>,
    /// The last melee target seen, and its health then.
    struck: ([u64; 2], u32),
    /// The free camera: its handle, where it is, the entity frozen under it
    /// and the control request that keeps the player still.
    cam: Option<FreeCam>,
    night_vision: Option<u32>,
    look: usize,
    look_index: Option<u32>,
    look_check: Option<Instant>,
    hidden_car: Option<[u64; 2]>,
    /// The vehicle Freeze vehicle holds still.
    frozen_car: Option<[u64; 2]>,
    /// Auto-flip: whether the vehicle was found on its roof or side at the last check.
    tipped: bool,
    hide_player: u64,
    lights: usize,
    hazards: bool,
    suspect: usize,
    cutscene_since: Option<Instant>,
    fail: Option<(Instant, bool)>,
    saved: Option<[f32; 3]>,
    reveal_asked: Option<Instant>,
    reveal_next: Option<usize>,
    /// Jason's and Lucia's criminal profiles held (0: the game's own).
    temper: [usize; 2],
    temper_was: [Option<(f32, i32)>; 2],
    temper_target: [f32; 4],
    temper_check: Option<Instant>,
}

impl State {
    /// Nothing held that needs a script update.
    pub(super) fn idle(&self) -> bool {
        self.look == 0 && self.temper == [0, 0] && self.reveal_next.is_none() && self.cam.is_none()
    }
}

struct FreeCam {
    /// The title's debug camera, shown from `at`.
    dev: darner_gpu::DevCamera,
    at: [f32; 3],
    frozen: [u64; 2],
}

// --- Values used by the options ---

const FLY_SPEED: f32 = 12.0;
const FAST: f32 = 3.0;
const CAM_SPEED: f32 = 0.33;
const PUSH: f32 = 18.0;
const LIFT: f32 = 7.0;
const MORE_DAMAGE: f32 = 3.0;
const UNARMED: u32 = 0x5595_784f;
const SEATBELT_FLAG: u64 = 6;
const HIDDEN_STATE: u64 = 3;
const NIGHT_VISION: u64 = 0x8655_eac1;
const SKIP_CUTSCENE: u64 = 0xcdc4_e4e9;
const MENU_OPTION: u64 = 0xfbd7_b3e6;
const SKIP_WINDOW: Duration = Duration::from_secs(30);
/// Suspect-star tiers of the law's standing (0: none).
const CRIME_TIERS: [u32; 7] = [0, 0xdce6_e966, 0xb846_a9f9, 0x7989_9614, 0x622e_eb4e, 0x5d81_effb, 0x9326_a70c];
/// Car lights: the title's own, on, off.
const LIGHTS: [u64; 3] = [0, 2, 1];
/// Screen looks: the title's timecycle modifiers (0: none).
const LOOKS: [u32; 15] = [
    0, 0x35e3_b679, 0x00ab_9944, 0x3975_0ada, 0x654f_85d1, 0xdc7b_d633, 0x4de3_5220, 0xd554_bce7, 0x41fe_5d25,
    0xd447_9d4c, 0x4f59_e1c7, 0xbc20_db97, 0x5010_ebce, 0xdcc2_cd8f, 0xb10b_8920,
];
const NUKE_KIND: u64 = 55;
const NUKE_SCALE: f32 = 10.0;
const NUKE_NEAREST: f32 = 150.0;
const MISSION_GPS_SLOTS: [u64; 3] = [1, 2, 3];
const ROAD_REACH: f32 = 300.0;
const FOG_MAP: u64 = 0x3654_8962;
const FOG_STEP: f32 = 25.0;
const FOG_AREA: (f32, f32, f32, f32) = (-10_500.0, 3_800.0, -8_700.0, 9_600.0);
const FOG_BUDGET: Duration = Duration::from_millis(3);
/// Jason's and Lucia's temper hashes.
const LEADS: [u32; 2] = [0x257e_5bac, 0x2fe5_af54];
/// The temper level each profile has: Psycho, Violent, Hardened, Professional.
const TEMPER_LEVELS: [i32; 4] = [2, 4, 5, 7];
const TEMPER_TARGETS: [f32; 4] = [-86.0, -56.0, -26.0, 4.0];

fn yes(n: N, args: &[u64]) -> bool {
    truthy(call(n, args))
}

fn f32_of(r: Option<[u64; 4]>) -> f32 {
    r.map_or(0.0, |r| f32::from_bits(r[0] as u32))
}

/// Movement asked for by the flying switches: forward, right, up and fast,
/// from W A S D / Space / Ctrl / Shift while the title's window is in front,
/// and the first pad's left stick and triggers. Nothing while F1 is open.
fn steering() -> [f32; 4] {
    if crate::settings::menu_open() {
        return [0.0; 4];
    }
    let mut m = [0.0f32; 4];
    if in_front() {
        let k = |vk: i32| {
            // SAFETY: a plain key-state read.
            if unsafe { windows_sys::Win32::UI::Input::KeyboardAndMouse::GetAsyncKeyState(vk) } < 0 { 1.0 } else { 0.0 }
        };
        m = [k(0x57) - k(0x53), k(0x44) - k(0x41), k(0x20) - k(0x11), k(0x10)];
    }
    let [x, y, right, left] = crate::modules::gameinput::bindings::flight_axes();
    let dead = |v: f32| if v.abs() < 0.2 { 0.0 } else { v };
    m[0] += dead(y);
    m[1] += dead(x);
    m[2] += dead(right) - dead(left);
    [m[0].clamp(-1.0, 1.0), m[1].clamp(-1.0, 1.0), m[2].clamp(-1.0, 1.0), m[3]]
}

fn in_front() -> bool {
    use windows_sys::Win32::UI::WindowsAndMessaging::{GetForegroundWindow, GetWindowThreadProcessId};
    // SAFETY: plain window queries.
    unsafe {
        let w = GetForegroundWindow();
        let mut pid = 0u32;
        !w.is_null() && GetWindowThreadProcessId(w, &mut pid) != 0 && pid == std::process::id()
    }
}

/// A step of `speed` m/s for `dt` along the camera: (pitch, yaw) in degrees.
/// `rot`: the camera's pitch, roll and yaw in radians, as the title gives them (a yaw of
/// -1.61 faces east, not 1.6 degrees off north).
fn step(rot: [f32; 3], m: [f32; 4], dist: f32) -> [f32; 3] {
    let (pitch, yaw) = (rot[0], rot[2]);
    let fwd = [-yaw.sin() * pitch.cos(), yaw.cos() * pitch.cos(), pitch.sin()];
    let right = [yaw.cos(), yaw.sin(), 0.0];
    let d = dist * if m[3] > 0.0 { FAST } else { 1.0 };
    std::array::from_fn(|i| d * (fwd[i] * m[0] + right[i] * m[1] + if i == 2 { m[2] } else { 0.0 }))
}

fn cam_rot() -> Option<[f32; 3]> {
    call(N::GetGameplayCamRot, &[2]).map(|r| to_v3(&r))
}

pub(super) fn coords(e: [u64; 2]) -> Option<[f32; 3]> {
    ent(N::GetEntityCoords, e, &[0]).map(|r| to_v3(&r))
}

/// A switch of the second set, on; false when `key` isn't one of them.
pub(super) fn apply(s: &mut State, key: &str, c: &Ctx, first: bool, slow: bool) -> bool {
    let sticky = first || slow;
    match key {
        "more_damage" if sticky && !is_on(idx("one_hit_kill")) => super::damage(c.ped, MORE_DAMAGE),
        "no_weapon_wear" if sticky => drop(ent(N::SetWeaponNeverDegrade, c.ped, &[1])),
        "seatbelt" if sticky => drop(ent(N::SetPedConfigFlag, c.ped, &[SEATBELT_FLAG, 1])),
        "tyres_never_burst" if sticky => {
            if let Some(v) = c.veh {
                ent(N::SetVehicleTyresCanBurst, v, &[0]);
            }
        }
        "no_dents" if sticky => {
            if let Some(v) = c.veh {
                dents(v, true);
            }
        }
        "neon" if sticky => {
            if let Some(v) = c.veh {
                ent(N::SetVehicleNeonSides, v, &[1, 1, 1, 1]);
            }
        }
        "invisible_vehicle" if sticky => {
            if s.hidden_car != c.veh {
                if let Some(old) = s.hidden_car.take().filter(|o| yes(N::DoesEntityExist, o)) {
                    ent(N::SetEntityVisible, old, &[1]);
                }
                s.hidden_car = c.veh;
            }
            if let Some(v) = c.veh {
                ent(N::SetEntityVisible, v, &[0]);
            }
        }
        "freeze_vehicle" if sticky => {
            if s.frozen_car != c.veh {
                if let Some(old) = s.frozen_car.take().filter(|o| yes(N::DoesEntityExist, o)) {
                    ent(N::FreezeEntityPosition, old, &[0]);
                }
                s.frozen_car = c.veh;
            }
            if let Some(v) = c.veh {
                ent(N::FreezeEntityPosition, v, &[1]);
            }
        }
        // Checked every two seconds: a vehicle found tipped at two checks running is put back
        // on its wheels, so a roll that rights itself is left alone.
        "auto_flip" if slow => {
            let rot = c.veh.and_then(|v| ent(N::GetEntityRotation, v, &[2]));
            let tipped = rot.is_some_and(|r| is_tipped(to_v3(&r)));
            if tipped
                && s.tipped
                && let (Some(v), Some(r)) = (c.veh, rot)
            {
                ent(N::SetEntityRotation, v, &[0, r[1] & 0xffff_ffff, 2, 1]);
                ent(N::SetVehicleOnGroundProperly, v, &[0, 0, 0]);
                s.tipped = false;
            } else {
                s.tipped = tipped;
            }
        }
        "lock_suspect_stars" if sticky => {
            if first {
                s.suspect = suspect_tier(c.ped);
            } else if suspect_tier(c.ped) != s.suspect {
                set_suspect_tier(c.ped, s.suspect);
            }
        }
        "night_vision" if sticky => {
            if call(N::GetTimecycleModifierIndex, &[]).is_none_or(|r| (r[0] as u32 as i32) < 0) {
                call(N::SetTimecycleModifier, &[NIGHT_VISION]);
                s.night_vision = call(N::GetTimecycleModifierIndex, &[]).map(|r| r[0] as u32);
            }
        }
        "hide_me" if first => {
            if let Some(p) = call(N::GetCurrentPlayerId, &[]).map(|r| r[0] & 0xffff_ffff).filter(|&p| p != 0) {
                call(N::AddStateRequest, &[p, HIDDEN_STATE, u64::from(joaat("darner_hide"))]);
                s.hide_player = p;
            }
        }
        "super_strength" | "noclip" | "fly" | "free_camera" | "hide_hud" | "skip_cutscenes" | "auto_skip_fail" => {}
        "more_damage" | "no_weapon_wear" | "seatbelt" | "tyres_never_burst" | "no_dents" | "neon" | "invisible_vehicle"
        | "lock_suspect_stars" | "night_vision" | "hide_me" | "freeze_vehicle" | "auto_flip" => {}
        _ => return false,
    }
    true
}

/// A switch of the second set, turned off; false when `key` isn't one of them.
pub(super) fn restore(s: &mut State, key: &str, c: &Ctx) -> bool {
    match key {
        "more_damage" => super::damage(c.ped, if is_on(idx("one_hit_kill")) { super::ONE_HIT_DAMAGE } else { 1.0 }),
        "no_weapon_wear" => drop(ent(N::SetWeaponNeverDegrade, c.ped, &[0])),
        "seatbelt" => drop(ent(N::SetPedConfigFlag, c.ped, &[SEATBELT_FLAG, 0])),
        "tyres_never_burst" => {
            if let Some(v) = c.veh {
                ent(N::SetVehicleTyresCanBurst, v, &[1]);
            }
        }
        "no_dents" => {
            if let Some(v) = c.veh {
                dents(v, false);
            }
        }
        "neon" => {
            if let Some(v) = c.veh {
                ent(N::SetVehicleNeonSides, v, &[0, 0, 0, 0]);
            }
        }
        "invisible_vehicle" => {
            if let Some(v) = s.hidden_car.take().filter(|v| yes(N::DoesEntityExist, v)) {
                ent(N::SetEntityVisible, v, &[1]);
            }
        }
        "night_vision" => {
            if let Some(ours) = s.night_vision.take()
                && call(N::GetTimecycleModifierIndex, &[]).is_some_and(|r| r[0] as u32 == ours)
            {
                call(N::ClearTimecycleModifier, &[]);
            }
        }
        "hide_me" => {
            if s.hide_player != 0 {
                call(N::ClearStateRequest, &[s.hide_player, HIDDEN_STATE, u64::from(joaat("darner_hide"))]);
                s.hide_player = 0;
            }
        }
        "freeze_vehicle" => {
            if let Some(v) = s.frozen_car.take().filter(|v| yes(N::DoesEntityExist, v)) {
                ent(N::FreezeEntityPosition, v, &[0]);
            }
        }
        "auto_flip" => s.tipped = false,
        "noclip" => land(s),
        "fly" => cam_off(s),
        "free_camera" => cam_off(s),
        "super_strength" | "hide_hud" | "skip_cutscenes" | "auto_skip_fail" | "lock_suspect_stars" => {}
        _ => return false,
    }
    true
}

/// Whether a vehicle at rotation `r` (pitch, roll, yaw in degrees) is on its roof or side.
fn is_tipped(r: [f32; 3]) -> bool {
    r[0].abs() > TIPPED || r[1].abs() > TIPPED
}

/// Past this pitch or roll, in degrees, a vehicle is on its side or roof.
const TIPPED: f32 = 70.0;

fn dents(v: [u64; 2], on: bool) {
    ent(N::SetVehicleStrong, v, &[u64::from(on)]);
    ent(N::SetVehicleCanBeVisiblyDamaged, v, &[u64::from(!on)]);
    ent(N::SetVehicleHasUnbreakableLights, v, &[u64::from(on)]);
    ent(N::SetDisableVehicleEngineFires, v, &[u64::from(on)]);
    ent(N::SetDisableVehiclePetrolTankFires, v, &[u64::from(on)]);
}

/// Every script update, for the switches that act each frame.
pub(super) fn frame(s: &mut State, c: &Ctx, on: u128, now: Instant) {
    let dt = s.last_frame.replace(now).map_or(0.0, |t| now.duration_since(t).as_secs_f32()).min(0.1);
    let want = |k: &str| on >> idx(k) & 1 == 1;
    // Noclip flies the free camera (the character held where it is) and puts the character
    // there when it is turned off.
    // Fly is the same camera at noclip's speed; turned off, the view goes back to the
    // character where it was.
    if want("noclip") {
        free_cam(s, c, dt, "noclip");
    } else if want("fly") {
        free_cam(s, c, dt, "fly");
    } else if want("free_camera") {
        free_cam(s, c, dt, "free_camera");
    }
    if want("super_strength") {
        strength(s, c);
    }
    // Hide HUD: the title's interface composite is left out of the frame (`darner_gpu`).
    darner_gpu::set_interface_hidden(want("hide_hud"));
    if want("skip_cutscenes") {
        skip_cutscene(s, now);
    }
    if want("auto_skip_fail") {
        skip_on_fail(s, c, now);
    }
    hold_look(s, now);
    hold_temper(s, now);
    reveal_step(s);
}

/// How far noclip moves in `dt` seconds by the steering `m`, along the camera `rot`. Each
/// axis is squared (its sign kept), so a stick just past its dead zone creeps and only a full
/// push goes at full speed; keys, all or nothing, are unchanged.
fn noclip_step(rot: [f32; 3], m: [f32; 4], dt: f32) -> [f32; 3] {
    let gradual = |v: f32| v * v.abs();
    step(rot, [gradual(m[0]), gradual(m[1]), gradual(m[2]), m[3]], FLY_SPEED * dt)
}

/// Noclip off: the camera put away and the character (or its vehicle) put where it was, on
/// the ground below it when there is ground. Placing the character every update instead was
/// followed by crashes after a minute or two.
fn land(s: &mut State) {
    let Some((at, e)) = s.cam.as_ref().map(|cam| (cam.at, cam.frozen)) else { return };
    cam_off(s);
    let z = probe(at[0], at[1]).filter(|z| *z <= at[2]).map_or(at[2], |z| z + 1.0);
    put(e, [at[0], at[1], z]);
    ent(N::SetVehicleOnGroundProperly, e, &[0, 0, 0]);
}

/// The free camera, for the switch `key` (`free_camera`, or `noclip` / `fly` (Free look) at noclip's speed).
fn free_cam(s: &mut State, c: &Ctx, dt: f32, key: &str) {
    // The F1 benchmark flies the same camera: it has it while it runs (the switch stays on,
    // and the camera comes back from the gameplay camera afterwards).
    if darner_gpu::route::camera_busy() {
        cam_off(s);
        return;
    }
    if s.cam.is_none() {
        // The title's own debug camera: a camera made by a script function is refused
        // outside the title's photo modes.
        let dev = Some(crate::scripthook::base()).filter(|b| *b != 0).and_then(|b| darner_gpu::DevCamera::take(b as u64));
        let Some(dev) = dev else {
            tracing::warn!("trainer: no free camera (the title's debug camera was not found)");
            set_on(idx(key), false);
            return;
        };
        let Some(at) = call(N::GetGameplayCamCoord, &[]).map(|r| to_v3(&r)) else { return };
        let frozen = c.carried();
        ent(N::FreezeEntityPosition, frozen, &[1]);
        crate::modules::gameinput::bindings::hold_flight(true);
        s.cam = Some(FreeCam { dev, at, frozen });
    }
    let Some(cam) = s.cam.as_mut() else { return };
    let Some(rot) = cam_rot() else { return };
    let d = if at_noclip_speed(key) { noclip_step(rot, steering(), dt) } else { step(rot, steering(), FLY_SPEED * CAM_SPEED * dt) };
    for i in 0..3 {
        cam.at[i] += d[i];
    }
    let (heading, pitch) = dev_angles(rot);
    cam.dev.put(cam.at.map(f64::from), heading, pitch);
    // The title loads the world around the camera, not the character held where it was.
    let p = v3(cam.at);
    call(N::SetFocusPosAndVel, &[p[0], p[1], 0, 0]);
}

/// Noclip and Free look fly at noclip's gradual speed; the free camera at its own.
fn at_noclip_speed(key: &str) -> bool {
    key != "free_camera"
}

/// The debug camera's heading (degrees from +x towards +y) and pitch (degrees up) for the
/// gameplay camera's rotation `rot` (radians; a yaw of 0 faces +y).
fn dev_angles(rot: [f32; 3]) -> (f64, f64) {
    (f64::from(rot[2]).to_degrees() + 90.0, f64::from(rot[0]).to_degrees())
}

fn cam_off(s: &mut State) {
    let Some(cam) = s.cam.take() else { return };
    cam.dev.release();
    call(N::ClearFocus, &[]);
    ent(N::FreezeEntityPosition, cam.frozen, &[0]);
    crate::modules::gameinput::bindings::hold_flight(false);
}

/// Super strength: a melee hit that took health throws the one hit.
fn strength(s: &mut State, c: &Ctx) {
    let Some(t) = ent(N::GetMeleeTargetForPed, c.ped, &[]).map(|r| [r[0], r[1]]).filter(|t| t[0] != 0) else { return };
    let hp = ent(N::GetEntityHealth, t, &[]).map_or(0, |r| r[0] as u32);
    let hit = s.struck.0 == t && hp < s.struck.1;
    s.struck = (t, hp);
    if !hit || !yes(N::HasEntityBeenDamagedByEntity, &[t[0], t[1], c.ped[0], c.ped[1], 1, 1]) {
        return;
    }
    let (Some(a), Some(b)) = (coords(c.ped), coords(t)) else { return };
    let (dx, dy) = (b[0] - a[0], b[1] - a[1]);
    let n = dx.hypot(dy).max(0.01);
    let v = v3([dx / n * PUSH, dy / n * PUSH, LIFT]);
    ent(N::SetPedCanRagdoll, t, &[1]);
    ent(N::SetEntityVelocity, t, &v);
    ent(N::ApplyForceToEntityCenterOfMass, t, &[1, v[0], v[1], 0, 0, 1, 0]);
}

/// Skip cutscenes: the skip input held while a cutscene plays (2 s of every 2.5).
fn skip_cutscene(s: &mut State, now: Instant) {
    if !yes(N::IsCutscenePlaying, &[]) {
        s.cutscene_since = None;
        return;
    }
    let since = *s.cutscene_since.get_or_insert(now);
    if now.duration_since(since).as_millis() % 2500 < 2000 {
        call(N::SetControlValueNextFrame, &[0, SKIP_CUTSCENE, f(1.0)]);
    }
}

/// Auto-skip on fail: after dying or an arrest, once the screen fades out,
/// the menu option that skips to the checkpoint is pressed for 30 s.
fn skip_on_fail(s: &mut State, c: &Ctx, now: Instant) {
    let failing = yes(N::IsPedDeadOrDying, &[c.ped[0], c.ped[1], 1]) || yes(N::IsPlayerBeingArrested, &[c.ped[0], c.ped[1], 1]);
    if s.fail.is_some_and(|(at, _)| now.duration_since(at) > SKIP_WINDOW) {
        s.fail = None;
    }
    match s.fail {
        None if failing => s.fail = Some((now, false)),
        Some((at, false)) if yes(N::IsScreenFadedOut, &[]) => s.fail = Some((at, true)),
        _ => {}
    }
    let Some((at, true)) = s.fail else { return };
    let t = now.duration_since(at).as_millis() % 1000;
    if t % 500 < 200 {
        call(N::SetControlValueNextFrame, &[if t < 500 { 0 } else { 2 }, MENU_OPTION, f(1.0)]);
    }
}

fn hold_look(s: &mut State, now: Instant) {
    if s.look == 0 || s.look_check.is_some_and(|at| now.duration_since(at) < Duration::from_secs(1)) {
        return;
    }
    s.look_check = Some(now);
    if call(N::GetTimecycleModifierIndex, &[]).is_none_or(|r| (r[0] as u32 as i32) < 0) {
        call(N::SetTimecycleModifier, &[u64::from(LOOKS[s.look])]);
        s.look_index = call(N::GetTimecycleModifierIndex, &[]).map(|r| r[0] as u32);
    }
}

fn clear_look(s: &mut State) {
    if let Some(ours) = s.look_index.take()
        && call(N::GetTimecycleModifierIndex, &[]).is_some_and(|r| r[0] as u32 == ours)
    {
        call(N::ClearTimecycleModifier, &[]);
    }
}

fn suspect_tier(p: [u64; 2]) -> usize {
    let h = ent(N::GetFactionStandingForEntity, p, &[law(), p[0], p[1], 1]).map_or(0, |r| r[0] as u32);
    CRIME_TIERS.iter().position(|&t| t == h).unwrap_or(0)
}

fn set_suspect_tier(p: [u64; 2], n: usize) {
    ent(N::ClearPedCrimesForFaction, p, &[law(), 0, 0]);
    if n > 0 {
        ent(N::SetFactionStandingForEntity, p, &[law(), p[0], p[1], u64::from(CRIME_TIERS[n % CRIME_TIERS.len()]), 1, 1, f(-1.0), 0]);
    }
}

fn temper_level(ch: u64) -> i32 {
    call(N::GetTemperLevel, &[ch]).map_or(6, |r| r[0] as u32 as i32)
}

fn temper_condition(ch: u64) -> i32 {
    call(N::GetTemperCondition, &[ch]).map_or(0, |r| r[0] as u32 as i32)
}

/// Moves a character's temper value until its level is profile `k`'s.
fn force_temper(s: &mut State, who: usize, k: usize) {
    let ch = u64::from(LEADS[who]);
    if temper_condition(ch) != 0 {
        call(N::SetTemperCondition, &[ch, 0]);
    }
    if s.temper_target == [0.0; 4] {
        s.temper_target = TEMPER_TARGETS;
    }
    let mut v = s.temper_target[k];
    for _ in 0..60 {
        call(N::SetTemperValue, &[ch, f(v)]);
        // Compare levels, not places in the list: the title has levels
        // between the profiles' (3, 6), and stopping there left the value
        // stuck short of the profile asked for.
        match temper_step(temper_level(ch), TEMPER_LEVELS[k]) {
            0 => {
                s.temper_target[k] = v;
                break;
            }
            d => v += d as f32 * 10.0,
        }
    }
}

/// Which way to move the temper value to go from `level` to `want`: the
/// level rises as the value does.
fn temper_step(level: i32, want: i32) -> i32 {
    (want - level).signum()
}

fn hold_temper(s: &mut State, now: Instant) {
    if s.temper == [0, 0] || s.temper_check.is_some_and(|at| now.duration_since(at) < Duration::from_millis(500)) {
        return;
    }
    s.temper_check = Some(now);
    for who in 0..2 {
        let k = s.temper[who];
        let ch = u64::from(LEADS[who]);
        if k > 0 && (temper_level(ch) != TEMPER_LEVELS[k - 1] || temper_condition(ch) != 0) {
            force_temper(s, who, k - 1);
        }
    }
}

fn reveal_step(s: &mut State) {
    let Some(mut k) = s.reveal_next else { return };
    let (x0, x1, y0, y1) = FOG_AREA;
    let nx = ((x1 - x0) / FOG_STEP) as usize + 1;
    let total = nx * (((y1 - y0) / FOG_STEP) as usize + 1);
    let start = Instant::now();
    while k < total && !(k % 64 == 0 && start.elapsed() >= FOG_BUDGET) {
        let p = v3([x0 + (k % nx) as f32 * FOG_STEP, y0 + (k / nx) as f32 * FOG_STEP, 0.0]);
        call(N::SetMinimapFowRevealCoordinate, &[p[0], p[1], FOG_MAP]);
        k += 1;
    }
    if k >= total {
        call(N::SetMinimapFowShouldUpdate, &[1, FOG_MAP]);
        s.reveal_next = None;
        super::note("trainer.done.map_revealed".to_owned());
    } else {
        s.reveal_next = Some(k);
    }
}

/// An action of the second set; `None` when `key` isn't one of them.
pub(super) fn run(t: &mut Thread, c: &Ctx, key: &str) -> Option<&'static str> {
    let s = &mut t.more;
    let car = c.veh;
    Some(match key {
        "clean_weapon" => {
            let mut w = [0u64; 4];
            if !truthy(ent(N::GetCurrentPedWeapon, c.ped, &[w.as_mut_ptr() as u64, 0, 0])) || w[0] as u32 == 0 || w[0] as u32 == UNARMED {
                return Some("trainer.done.no_weapon");
            }
            for n in [N::SetWeaponSoot, N::SetWeaponDirt, N::SetWeaponRust] {
                ent(n, c.ped, &[f(0.0)]);
            }
            "trainer.done.weapon_cleaned"
        }
        "engine" | "lights" | "doors" | "hazards" | "sirens" | "stop_vehicle" | "lock_vehicle" => {
            let Some(v) = car else { return Some("trainer.done.no_vehicle") };
            match key {
                "engine" => {
                    let on = yes(N::IsVehicleEngineOn, &v);
                    ent(N::SetVehicleEngineOn, v, &[u64::from(!on), 1, u64::from(on)]);
                }
                "lights" => {
                    s.lights = (s.lights + 1) % LIGHTS.len();
                    ent(N::SetVehicleLights, v, &[LIGHTS[s.lights]]);
                }
                "doors" => {
                    if (0..6).any(|d| f32_of(ent(N::GetVehicleDoorAngleRatio, v, &[d])) > 0.1) {
                        ent(N::SetVehicleDoorsShut, v, &[0]);
                    } else {
                        for d in 0..6 {
                            ent(N::SetVehicleDoorOpen, v, &[d, 0, 0]);
                        }
                    }
                }
                "hazards" => {
                    s.hazards = !s.hazards;
                    for side in 0..2 {
                        ent(N::SetVehicleIndicatorLights, v, &[side, u64::from(s.hazards)]);
                    }
                }
                "sirens" => {
                    let on = yes(N::IsVehicleSirenOn, &v);
                    ent(N::SetVehicleSiren, v, &[u64::from(!on)]);
                    ent(N::SetEmergencyVehicleSirenState, v, &[u64::from(!on), 0, 0]);
                }
                "stop_vehicle" => {
                    ent(N::SetVehicleForwardSpeed, v, &[f(0.0), 0]);
                    let zero = v3([0.0; 3]);
                    ent(N::SetEntityVelocity, v, &zero);
                }
                _ => {
                    let locked = ent(N::GetVehicleDoorLockStatus, v, &[]).is_some_and(|r| r[0] as u32 > 1);
                    ent(N::DoorsLocked, v, &[if locked { 1 } else { 2 }]);
                    return Some(if locked { "trainer.done.unlocked" } else { "trainer.done.locked" });
                }
            }
            "trainer.done.vehicle"
        }
        "radio_next" => {
            let st = call(N::GetPlayerRadioStationHash, &[]).map_or(0, |r| r[0] & 0xffff_ffff);
            if st == 0 {
                return Some("trainer.done.no_radio");
            }
            let left = f32_of(call(N::GetCurrentTrackTimeRemaining, &[st]));
            call(N::SkipRadioStationForward, &[st, f(left.max(0.0) + 1.0)]);
            "trainer.done.radio"
        }
        "suspect_up" | "suspect_down" => {
            let d = if key == "suspect_up" { 1 } else { CRIME_TIERS.len() - 1 };
            let n = (suspect_tier(c.ped) + d) % CRIME_TIERS.len();
            set_suspect_tier(c.ped, n);
            s.suspect = n;
            "trainer.done.suspect_stars"
        }
        "screen_look_next" => {
            clear_look(s);
            s.look = (s.look + 1) % LOOKS.len();
            s.look_check = None;
            "trainer.done.screen_look"
        }
        "nuke_waypoint" => {
            if !truthy(call(N::IsWaypointActive, &[])) {
                return Some("trainer.done.no_waypoint");
            }
            let Some(w) = call(N::GetWaypointCoords, &[]).map(|r| to_v3(&r)) else { return Some("trainer.done.no_waypoint") };
            let here = coords(c.ped).unwrap_or(w);
            if (w[0] - here[0]).hypot(w[1] - here[1]) < NUKE_NEAREST {
                return Some("trainer.done.too_close");
            }
            let z = probe(w[0], w[1]).unwrap_or(here[2]);
            let ring = (0..8).map(|k| (k as f32 * std::f32::consts::FRAC_PI_4).sin_cos()).map(|(sn, cs)| [w[0] + 15.0 * cs, w[1] + 15.0 * sn, z]);
            for at in std::iter::once([w[0], w[1], z]).chain(ring) {
                let p = v3(at);
                call(N::AddExplosion, &[p[0], p[1], NUKE_KIND, f(NUKE_SCALE), 1, 0, f(1.0)]);
            }
            "trainer.done.nuked"
        }
        "objective" => {
            let Some(at) = route_end() else { return Some("trainer.done.no_objective") };
            return Some(super::start_landing(t, c, at[0], at[1]));
        }
        "nearest_road" => {
            let e = c.carried();
            let Some(home) = coords(e) else { return Some("trainer.done.not_done") };
            let Some(n) = road_node(home) else { return Some("trainer.done.no_road") };
            t.back = Some(home);
            put(e, [n[0], n[1], n[2] + 1.0]);
            if c.veh.is_some() {
                ent(N::SetVehicleOnGroundProperly, e, &[0, 0, 0]);
            }
            "trainer.done.teleported"
        }
        "save_position" => {
            let Some(here) = coords(c.carried()) else { return Some("trainer.done.not_done") };
            s.saved = Some(here);
            "trainer.done.position_saved"
        }
        "load_position" => {
            let Some(to) = s.saved else { return Some("trainer.done.no_saved_position") };
            let e = c.carried();
            t.back = coords(e);
            put(e, [to[0], to[1], to[2] + 0.3]);
            "trainer.done.teleported"
        }
        "reveal_map" => {
            if s.reveal_next.is_some() {
                return Some("trainer.done.revealing");
            }
            if s.reveal_asked.take().is_none_or(|at| at.elapsed() > Duration::from_secs(4)) {
                s.reveal_asked = Some(Instant::now());
                return Some("trainer.done.press_again");
            }
            s.reveal_next = Some(0);
            "trainer.done.revealing"
        }
        "switch_character" => switch_character(c),
        "wet_all" | "wet_skin" | "wet_hair" | "wet_clothes" | "dry_off" => {
            let (skin, hair, clothes) = match key {
                "wet_all" => (true, true, true),
                "wet_skin" => (true, false, false),
                "wet_hair" => (false, true, false),
                "wet_clothes" => (false, false, true),
                _ => (false, false, false),
            };
            wet(c.ped, skin, hair, clothes);
            if key == "dry_off" { "trainer.done.dry" } else { "trainer.done.wet" }
        }
        "jason_profile" | "lucia_profile" => {
            let who = usize::from(key == "lucia_profile");
            let ch = u64::from(LEADS[who]);
            // The level picked on the row (left and right), 0 the title's own.
            let k = super::profile_pick(who);
            if k == 0 {
                if let Some((v, cond)) = s.temper_was[who].take() {
                    call(N::SetTemperValue, &[ch, f(v)]);
                    call(N::SetTemperCondition, &[ch, cond as u32 as u64]);
                }
            } else {
                s.temper_was[who].get_or_insert_with(|| (f32_of(call(N::GetTemperValue, &[ch])), temper_condition(ch)));
                force_temper(s, who, k - 1);
            }
            s.temper[who] = k;
            "trainer.done.profile"
        }
        _ => return None,
    })
}

fn wet(p: [u64; 2], skin: bool, hair: bool, clothes: bool) {
    let b = |on: bool| f(if on { 1.0 } else { 0.0 });
    ent(N::SetMeshWetnessLocked, p, &[0]);
    if skin {
        ent(N::SetPedWetnessHeight, p, &[b(true)]);
    } else {
        ent(N::ClearPedWetness, p, &[]);
    }
    ent(N::SetPedWetnessFadeTarget, p, &[b(skin)]);
    ent(N::SetPedWetnessAmount, p, &[b(skin)]);
    ent(N::SetPedHairWetness, p, &[b(hair)]);
    ent(N::SetOutfitWetnessLevel, p, &[b(clothes)]);
    if skin || hair || clothes {
        ent(N::SetMeshWetnessLocked, p, &[1]);
    }
}

fn route_end() -> Option<[f32; 3]> {
    let slot = *MISSION_GPS_SLOTS.iter().find(|&&s| yes(N::HasRouteInGpsSlot, &[s]))?;
    let (mut dist, mut at, mut dir) = (u64::from((-0.001f32).to_bits()), [0u64; 4], [0u64; 4]);
    call(N::GetLastEndPointOfRouteInGpsSlot, &[slot, &raw mut dist as u64, at.as_mut_ptr() as u64, dir.as_mut_ptr() as u64, 1])?;
    let v = to_v3(&at);
    (v.iter().all(|c| c.is_finite()) && v != [0.0; 3]).then_some(v)
}

/// The road node nearest `p` (within [`ROAD_REACH`]).
pub(super) fn road_node(p: [f32; 3]) -> Option<[f32; 3]> {
    #[repr(C, align(16))]
    struct Query([u8; 0x50]);
    #[repr(C, align(16))]
    struct Pos([f32; 4]);
    let at = v3(p);
    let mut q = Query([0; 0x50]);
    q.0[..8].copy_from_slice(&at[0].to_le_bytes());
    q.0[8..16].copy_from_slice(&at[1].to_le_bytes());
    q.0[0x10..0x14].copy_from_slice(&ROAD_REACH.to_le_bytes());
    q.0[0x38..0x3c].copy_from_slice(&(!0x2000u32).to_le_bytes());
    q.0[0x40..0x44].copy_from_slice(&3.0f32.to_le_bytes());
    q.0[0x44..0x48].copy_from_slice(&2.0f32.to_le_bytes());
    let id = call(N::FindClosestVehicleNode, &[q.0.as_mut_ptr() as u64])?[0] as u32;
    if id == u32::MAX {
        return None;
    }
    let mut pos = Pos([0.0; 4]);
    call(N::GetVehicleNodePosition, &[u64::from(id), pos.0.as_mut_ptr() as u64])?;
    let n = [pos.0[0], pos.0[1], pos.0[2]];
    (n.iter().all(|v| v.is_finite()) && n != [0.0; 3]).then_some(n)
}

/// Switches to the story's other lead, next to the player.
fn switch_character(c: &Ctx) -> &'static str {
    if yes(N::IsPlayerSwitchInProgress, &[]) || yes(N::CharacterIsSwitching, &[]) {
        return "trainer.done.switching";
    }
    if yes(N::IsCutscenePlaying, &[]) || yes(N::IsScreenFadedOut, &[]) || MISSION_GPS_SLOTS.iter().any(|&s| yes(N::HasRouteInGpsSlot, &[s])) {
        return "trainer.done.not_now";
    }
    if c.veh.is_some() {
        return "trainer.done.on_foot";
    }
    let Some(partner) = call(N::GetPartnerCharacterHash, &[]).map(|r| u64::from(r[0] as u32)) else { return "trainer.done.no_partner" };
    let Some(e) = call(N::QueryPerscharIndexFromHash, &[partner]).filter(|r| r[0] != 0) else { return "trainer.done.no_partner" };
    let Some(p) = call(N::GetPerscharPedIndex, &[e[0], e[1]]).map(|r| [r[0], r[1]]).filter(|p| p[0] != 0 && yes(N::DoesEntityExist, p)) else {
        return "trainer.done.no_partner";
    };
    let side = v3([1.5, 0.0, 0.0]);
    if let Some(w) = ent(N::GetOffsetFromEntityInWorldCoords, c.ped, &side).map(|r| to_v3(&r)) {
        put(p, w);
    }
    call(N::ChangePlayerToPed, &[c.player, p[0], p[1], 0, 0, 0]);
    if call(N::PlayerPedId, &[]).is_some_and(|r| [r[0], r[1]] == p) { "trainer.done.switched" } else { "trainer.done.refused" }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Noclip's stick is gradual: just past the dead zone (0.2) it creeps, half a push is a
    /// quarter of full speed, and a full push (or a key) is full speed.
    #[test]
    fn noclip_creeps_on_a_light_stick_and_goes_full_speed_at_full_push() {
        let speed = |forward: f32| {
            let d = noclip_step([0.0, 0.0, 0.0], [forward, 0.0, 0.0, 0.0], 1.0);
            (d[0] * d[0] + d[1] * d[1] + d[2] * d[2]).sqrt()
        };
        assert!(speed(0.25) < 1.0, "a light touch moves {} m/s", speed(0.25));
        assert!((speed(0.5) - FLY_SPEED / 4.0).abs() < 1e-4, "half a push moves {} m/s", speed(0.5));
        assert!((speed(1.0) - FLY_SPEED).abs() < 1e-4);
        // Backwards and down keep their direction.
        let d = noclip_step([0.0, 0.0, 0.0], [-0.5, 0.0, -0.5, 0.0], 1.0);
        assert!(d[1] < 0.0 && d[2] < 0.0);
    }

    #[test]
    fn a_step_follows_the_camera() {
        // Facing north, level: forward is +y.
        let d = step([0.0, 0.0, 0.0], [1.0, 0.0, 0.0, 0.0], 2.0);
        assert!(d[0].abs() < 1e-5 && (d[1] - 2.0).abs() < 1e-5 && d[2].abs() < 1e-5);
        // Facing east (yaw -pi/2, in radians as the title gives it): forward is +x; fast
        // triples it.
        let d = step([0.0, 0.0, -std::f32::consts::FRAC_PI_2], [1.0, 0.0, 0.0, 1.0], 1.0);
        assert!((d[0] - 3.0).abs() < 1e-4 && d[1].abs() < 1e-4);
        // Up goes straight up.
        let d = step([std::f32::consts::FRAC_PI_4, 0.0, 0.0], [0.0, 0.0, 1.0, 0.0], 1.0);
        assert!(d[0].abs() < 1e-5 && d[1].abs() < 1e-5 && (d[2] - 1.0).abs() < 1e-5);
    }

    /// Free look (the `fly` switch) flies the camera as noclip does; only the free camera
    /// keeps its slower speed.
    #[test]
    fn free_look_flies_at_noclip_speed() {
        assert!(at_noclip_speed("fly") && at_noclip_speed("noclip"));
        assert!(!at_noclip_speed("free_camera"));
    }

    /// The debug camera faces where the gameplay camera does: north (yaw 0) is 90 degrees
    /// from +x, east (yaw -pi/2) is 0, and pitch is the same angle in degrees.
    #[test]
    fn the_debug_camera_faces_where_the_gameplay_camera_does() {
        let (h, p) = dev_angles([0.0, 0.0, 0.0]);
        assert!((h - 90.0).abs() < 1e-4 && p.abs() < 1e-6);
        let (h, p) = dev_angles([std::f32::consts::FRAC_PI_4, 0.0, -std::f32::consts::FRAC_PI_2]);
        assert!(h.abs() < 1e-4 && (p - 45.0).abs() < 1e-4);
    }

    #[test]
    fn the_cycles_start_at_the_titles_own() {
        assert_eq!((LIGHTS[0], LOOKS[0], CRIME_TIERS[0]), (0, 0, 0));
    }
}

#[cfg(test)]
mod temper_tests {
    use super::{TEMPER_LEVELS, temper_step};

    #[test]
    fn a_level_between_two_profiles_still_moves_toward_the_one_asked_for() {
        // Violent (4) to Hardened (5) passing a level the list lacks.
        assert_eq!(temper_step(3, TEMPER_LEVELS[2]), 1);
        assert_eq!(temper_step(6, TEMPER_LEVELS[2]), -1);
        assert_eq!(temper_step(5, TEMPER_LEVELS[2]), 0);
    }
}

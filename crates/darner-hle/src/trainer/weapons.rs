//! The title's weapons by class: each one's name as the title shows it, and its weapon id.
//! The ids and names are from Menyoo DX12's `names.json` (see NOTICE.md), the classes from its
//! weapon cards; animal attacks, vehicle weapons, the people's own versions and the five the
//! title refuses to add (Hammer, Flashlight, Proximity Mine and both putters) are left out.

pub(crate) struct WeaponClass {
    /// Its locale key's last part (`trainer.weapons.<key>`).
    pub key: &'static str,
    /// Name shown and weapon id; by name.
    pub weapons: &'static [(&'static str, u32)],
}

pub(crate) const CLASSES: &[WeaponClass] = &[
    WeaponClass {
        key: "handguns",
        weapons: &[
            ("Coil Shocker", 0xf591e1d5),
            ("Duke 1922", 0x63701876),
            ("Duke Mustang .357", 0x63900e61),
            ("Fairview Kalinga .50", 0x29eb8ae0),
            ("Girardi ES18", 0xb46f4efe),
            ("Girardi ES9", 0x362c337e),
            ("Hawk & Little .38", 0xb0942fb7),
            ("Hawk & Little Morgan", 0x796a1f2a),
            ("Klose K17", 0x5875b5dc),
            ("Klose K17 MCD", 0x58a6daa2),
            ("Schlamm DRX", 0x9fcad864),
            ("Scorpio Akulus", 0xa96d4140),
            ("Scorpio Nipper .38", 0xa0f6d6a7),
            ("Wortham WCR1", 0x40c2bfb8),
        ],
    },
    WeaponClass {
        key: "smgs",
        weapons: &[
            ("AdB PD-90", 0x78f78bad),
            ("BZI Vatra", 0x5ea6e528),
            ("Deever Tech DSG", 0x3b209582),
            ("Schlamm DW-9", 0x42a2194a),
            ("Vom Feuer VF5", 0x9b877501),
            ("Vom Feuer VF5C", 0xedda1bf8),
            ("Wortham W-10", 0x241c85a2),
            ("Zhang Wu Type 9", 0x817f229b),
        ],
    },
    WeaponClass {
        key: "shotguns",
        weapons: &[
            ("Fortune & Son Gorse 425", 0x73c0e6bd),
            ("Fortune & Son Moreland 850", 0xf238661c),
            ("Girardi AZ1200", 0x2e40179c),
            ("Girardi Super400", 0xa4c51aae),
            ("Girardi Verro", 0x218cbd7d),
            ("Goodwin Comshot 12", 0x8a47693c),
            ("Kozlov KVGA-12", 0x62315124),
            ("Mason & Keen Longshot", 0x6ee185ac),
            ("Mason & Keen Shortstraw", 0xdd26fa33),
            ("Shrewsbury Drifter", 0x3a7f4de1),
            ("Shrewsbury Hobo", 0xf6a49c8c),
        ],
    },
    WeaponClass {
        key: "assault_rifles",
        weapons: &[
            ("AdB FRA", 0xd20c3144),
            ("Duke 556", 0x298d4e30),
            ("Hillinger Heathen", 0x1cdd313e),
            ("Kozlov Hind", 0x01b42dd9),
            ("Kozlov KZ-59", 0x5dd5e66d),
            ("Vom Feuer VF-G1", 0xb371b958),
        ],
    },
    WeaponClass {
        key: "tactical_rifles",
        weapons: &[
            ("Hillinger M306", 0xacbf3e81),
            ("Hillinger M306 TMR", 0xcf339c0d),
            ("Wortham W-14", 0x77080f3e),
        ],
    },
    WeaponClass {
        key: "sniper_rifles",
        weapons: &[
            ("Fairview FF-50", 0xf6f083a9),
            ("Fairview FF-SR", 0x2f824957),
            ("Fortune & Son Laird 350", 0x13a8dc79),
            ("Hawk & Little Mediator", 0xe685e32f),
            ("Shrewsbury SM-69", 0x3db03763),
            ("Shrewsbury SMS-01", 0xc4e9d4ed),
            ("Wortham W-22", 0x5694b416),
        ],
    },
    WeaponClass {
        key: "lmgs",
        weapons: &[
            ("AdB M350", 0xd1882243),
            ("Goodwin LMG 6", 0xf2fb85f4),
        ],
    },
    WeaponClass {
        key: "launchers",
        weapons: &[
            ("Deever Tech GLR40", 0x7115d13a),
            ("Hauners H-AT", 0x1fef3cbd),
            ("Hillinger Boomer", 0x9a605b86),
        ],
    },
    WeaponClass {
        key: "throwables",
        weapons: &[
            ("Basketball", 0x665a20b5),
            ("Flash Grenade", 0x82ace2d4),
            ("Football", 0x300aea9f),
            ("Frag Grenade", 0xc24e18bf),
            ("Mini Football", 0x9bfbea47),
            ("Molotov", 0x517ab3f0),
            ("Sticky Bomb", 0x25eae03c),
            ("Volleyball", 0xc35c9bf1),
            ("Wheee Disc", 0x48281305),
        ],
    },
    WeaponClass {
        key: "melee",
        weapons: &[
            ("Aluminum Bat", 0xa856495a),
            ("Baseball Bat", 0x29e48687),
            ("Baton", 0x304358ed),
            ("Brass Knuckles", 0xe9578d10),
            ("Bushcraft Knife", 0x8d6185fc),
            ("Chef's Knife", 0x98e79c22),
            ("Claw Hammer", 0x3bb4edf6),
            ("Cleaver", 0xd5b28de0),
            ("Club Hammer", 0x92b24a47),
            ("Combat Knife", 0x4969611c),
            ("Crowbar", 0xd39bacd9),
            ("Diving Knife", 0xec26da4a),
            ("EDC Knife", 0xbb98e9a9),
            ("Fillet Knife", 0x1f1a340c),
            ("Golf Club (Classic)", 0x74fbf8d2),
            ("Golf Club (Driver)", 0x0208ac5f),
            ("Golf Club (Iron)", 0x1d1eabbb),
            ("Golf Club (Wedge)", 0x2b14d923),
            ("Hunting Knife", 0x6b992eee),
            ("Machete", 0xed6e6008),
            ("Mallet", 0x72e7b75c),
            ("Pipe", 0x2edafb4b),
            ("Pipe Wrench", 0x2ada4ba0),
            ("Pool Cue", 0x25dcbacc),
            ("Shovel", 0xfb1f3128),
            ("Sledgehammer", 0x027df103),
            ("Spade", 0x44b3e022),
            ("Survival Knife", 0xa17b7528),
            ("Switchblade", 0x3def9f33),
            ("Tennis Racket", 0x7b806ace),
            ("Torque Wrench", 0xc64cc482),
            ("Vegetable Knife", 0x8a545ec9),
            ("Wrench", 0x535741a4),
        ],
    },
    WeaponClass {
        key: "tools",
        weapons: &[
            ("Binoculars", 0x9b1c613c),
            ("Camera", 0xa6023444),
            ("Fishing Rod", 0xccca787d),
            ("Gas Can", 0xa2fb1cae),
            ("Metal Detector", 0xd17e2826),
        ],
    },
];

/// Sets of weapons given together (F1 > Trainer > Weapons > Loadouts), each weapon from
/// [`CLASSES`].
pub(crate) struct Loadout {
    /// Its locale key's last part (`trainer.loadouts.<key>`).
    pub key: &'static str,
    pub weapons: &'static [u32],
}

pub(crate) const LOADOUTS: &[Loadout] = &[
    Loadout {
        key: "basic",
        weapons: &[
            0x362c337e, // Girardi ES9
            0x73c0e6bd, // Fortune & Son Gorse 425
            0x29e48687, // Baseball Bat
            0x517ab3f0, // Molotov
        ],
    },
    Loadout {
        key: "police",
        weapons: &[
            0x5875b5dc, // Klose K17
            0x8a47693c, // Goodwin Comshot 12
            0x298d4e30, // Duke 556
            0x304358ed, // Baton
            0x82ace2d4, // Flash Grenade
        ],
    },
    Loadout {
        key: "swat",
        weapons: &[
            0x58a6daa2, // Klose K17 MCD
            0x9b877501, // Vom Feuer VF5
            0xacbf3e81, // Hillinger M306
            0x4969611c, // Combat Knife
            0x82ace2d4, // Flash Grenade
            0xc24e18bf, // Frag Grenade
        ],
    },
    Loadout {
        key: "heavy",
        weapons: &[
            0x29eb8ae0, // Fairview Kalinga .50
            0x62315124, // Kozlov KVGA-12
            0xd1882243, // AdB M350
            0xf6f083a9, // Fairview FF-50
            0x1fef3cbd, // Hauners H-AT
            0x25eae03c, // Sticky Bomb
            0x027df103, // Sledgehammer
        ],
    },
];

#[cfg(test)]
mod tests {
    use super::{CLASSES, LOADOUTS};

    #[test]
    fn every_loadout_weapon_is_one_of_the_list_and_every_set_has_its_name() {
        for l in LOADOUTS {
            assert!(!l.weapons.is_empty(), "{} is empty", l.key);
            for id in l.weapons {
                assert!(CLASSES.iter().any(|c| c.weapons.iter().any(|w| w.1 == *id)), "{} gives {id:#x}, not in the list", l.key);
            }
            let key = format!("trainer.loadouts.{}", l.key);
            assert!(darner_core::i18n::lookup(&key).is_some(), "{key} has no text");
        }
    }
}

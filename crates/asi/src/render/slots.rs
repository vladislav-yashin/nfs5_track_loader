//! The renderer plug-in's dispatch table.
//!
//! `Porsche.exe` never talks to a graphics device itself. `THRASH_opendll`
//! (`0x00574FA0`) loads the renderer plug-in, resolves one `_THRASH_*@n` export
//! per name and stores the result, in FIFO order, into the dwords at
//! `0x006BD910..=0x006BD9B8`. Every renderer call in the game is
//! `call dword ptr [0x006BD9XX]`, so the table - not the code - is the
//! interception point.
//!
//! The table is not contiguous: the engine keeps unrelated data in the gaps at
//! `0x006BD918`, `0x006BD980`, `0x006BD998`, `0x006BD9A0` and `0x006BD9A4`. Slots
//! are therefore named explicitly, never derived from an index, and nothing
//! outside the table is written.
//!
//! Before anything is overwritten the current contents are compared against the
//! exports of the plug-in that was actually loaded. A table that does not
//! reproduce the expected map means this build of the driver resolves a
//! different interface, and acceleration is refused rather than guessed at.

/// One entry of the plug-in dispatch table.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Slot {
    /// Address of the dword the engine stores the resolved export in.
    pub address: usize,
    /// Export name as the engine resolves it, without the `_THRASH_` prefix.
    pub name: &'static str,
}

impl Slot {
    /// Export name exactly as the plug-in exports it.
    #[must_use]
    pub fn export(&self) -> String {
        format!("_THRASH_{}", self.name)
    }
}

const fn slot(address: usize, name: &'static str) -> Slot {
    Slot { address, name }
}

/// First dword of the table.
pub const BASE: usize = 0x006B_D910;
/// Last dword of the table.
pub const END: usize = 0x006B_D9B8;

/// The 36 entries `THRASH_opendll` fills, in the order it fills them.
pub const SLOTS: [Slot; 36] = [
    slot(0x006B_D910, "drawspritemesh@12"),
    slot(0x006B_D91C, "clearwindow@0"),
    slot(0x006B_D924, "drawpoint@4"),
    slot(0x006B_D928, "drawtri@12"),
    slot(0x006B_D92C, "unlockwindow@4"),
    slot(0x006B_D930, "writerect@20"),
    slot(0x006B_D934, "about@0"),
    slot(0x006B_D938, "restore@0"),
    slot(0x006B_D93C, "drawlinemesh@12"),
    slot(0x006B_D940, "tupdate@12"),
    slot(0x006B_D944, "drawquadmesh@12"),
    slot(0x006B_D948, "pageflip@0"),
    slot(0x006B_D94C, "tfree@4"),
    slot(0x006B_D950, "drawline@8"),
    slot(0x006B_D954, "settexture@4"),
    slot(0x006B_D958, "setvideomode@12"),
    slot(0x006B_D95C, "init@0"),
    slot(0x006B_D960, "drawpointmesh@12"),
    slot(0x006B_D964, "lockwindow@0"),
    slot(0x006B_D968, "talloc@20"),
    slot(0x006B_D96C, "readrect@20"),
    slot(0x006B_D970, "flushwindow@0"),
    slot(0x006B_D974, "drawsprite@8"),
    slot(0x006B_D978, "sync@4"),
    slot(0x006B_D97C, "setstate@8"),
    slot(0x006B_D984, "getstate@4"),
    slot(0x006B_D988, "treset@0"),
    slot(0x006B_D98C, "drawtrifan@12"),
    slot(0x006B_D990, "is@0"),
    slot(0x006B_D994, "drawlinestrip@12"),
    slot(0x006B_D99C, "drawtristrip@12"),
    slot(0x006B_D9A8, "drawquad@16"),
    slot(0x006B_D9AC, "drawtrimesh@12"),
    slot(0x006B_D9B0, "window@4"),
    slot(0x006B_D9B4, "clip@16"),
    slot(0x006B_D9B8, "selectdisplay@4"),
];

/// Address of `settexture@4`.
pub const SET_TEXTURE: usize = 0x006B_D954;
/// Address of `setstate@8`.
pub const SET_STATE: usize = 0x006B_D97C;
/// Address of `getstate@4`.
pub const GET_STATE: usize = 0x006B_D984;
/// Address of `drawtristrip@12`.
pub const DRAW_TRISTRIP: usize = 0x006B_D99C;
/// Address of `drawtrimesh@12`.
pub const DRAW_TRIMESH: usize = 0x006B_D9AC;
/// Address of `drawtri@12`.
pub const DRAW_TRI: usize = 0x006B_D928;
/// Address of `drawtrifan@12`.
pub const DRAW_TRI_FAN: usize = 0x006B_D98C;
/// Address of `drawquadmesh@12`.
pub const DRAW_QUAD_MESH: usize = 0x006B_D944;
/// Address of `drawspritemesh@12`.
pub const DRAW_SPRITE_MESH: usize = 0x006B_D910;
/// Address of `drawquad@16`.
pub const DRAW_QUAD: usize = 0x006B_D9A8;
/// Address of `drawlinemesh@12`.
pub const DRAW_LINE_MESH: usize = 0x006B_D93C;
/// Address of `setvideomode@12`.
pub const SET_VIDEO_MODE: usize = 0x006B_D958;
/// Address of `window@4`.
pub const WINDOW: usize = 0x006B_D9B0;
/// Address of `clip@16`.
pub const CLIP: usize = 0x006B_D9B4;
/// Address of `talloc@20`.
pub const TALLOC: usize = 0x006B_D968;
/// Address of `tupdate@12`.
pub const TUPDATE: usize = 0x006B_D940;
/// Address of `tfree@4`.
pub const TFREE: usize = 0x006B_D94C;
/// Address of `pageflip@0`.
pub const PAGE_FLIP: usize = 0x006B_D948;
/// Address of `clearwindow@0`.
pub const CLEAR_WINDOW: usize = 0x006B_D91C;
/// Address of `init@0`.
///
/// Not shimmed: the engine's only call of it is the gate this build arms the
/// takeover from, because it runs after the table is filled and before the
/// plug-in creates its device.
pub const INIT: usize = 0x006B_D95C;

/// The entries this build overwrites, and therefore the ones that must verify
/// before any of them is replaced.
pub const REQUIRED: [usize; 13] = [
    SET_STATE,
    GET_STATE,
    SET_TEXTURE,
    DRAW_TRISTRIP,
    DRAW_TRIMESH,
    SET_VIDEO_MODE,
    WINDOW,
    CLIP,
    TALLOC,
    TUPDATE,
    TFREE,
    PAGE_FLIP,
    CLEAR_WINDOW,
];

/// How one slot's content relates to the module that owns the table.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum State {
    /// The dword is the owner module's export for that name.
    Export,
    /// The dword is a pointer inside another loaded module - a middleware's
    /// wrapper on the same call. It is acceptable, and the shim has to forward
    /// through it so the wrapper stays in the chain.
    Foreign { module: usize },
    /// The dword is empty, unreadable, or points into no loaded module.
    Unresolved,
}

/// One slot, its expected export and what it actually holds.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Entry {
    pub name: &'static str,
    pub address: usize,
    /// Address the owner module exports, or `None` when it has no such export.
    pub expected: Option<u32>,
    /// Value currently in the table, or `None` when the slot is unreadable.
    pub found: Option<u32>,
    pub state: State,
}

impl Entry {
    /// `true` when this is an entry the build replaces.
    #[must_use]
    pub fn is_required(&self) -> bool {
        REQUIRED.contains(&self.address)
    }
}

/// How many of the 36 slots must reproduce the plug-in's exports before the
/// table is accepted as that plug-in's.
///
/// The identity is confirmed by a majority, not by unanimity, because a
/// middleware legitimately wraps some entries: on the reference installation 31
/// of 36 match `dx11z.dll` and five hold thunks elsewhere.
pub const MAJORITY: usize = 24;

/// Result of comparing the table against the loaded plug-in.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Inventory {
    /// Every slot, in table order.
    pub entries: Vec<Entry>,
    /// Slots that hold the owner's export.
    pub matched: usize,
}

impl Inventory {
    /// `true` when every slot reproduces the plug-in's exports.
    #[must_use]
    pub fn is_complete(&self) -> bool {
        self.matched == SLOTS.len()
    }

    /// `true` when enough slots reproduce the plug-in's exports for the table to
    /// be that plug-in's.
    #[must_use]
    pub fn identity_confirmed(&self) -> bool {
        self.matched >= MAJORITY
    }

    /// The slots that hold a pointer into another loaded module.
    pub fn foreign(&self) -> impl Iterator<Item = &Entry> {
        self.entries
            .iter()
            .filter(|entry| matches!(entry.state, State::Foreign { .. }))
    }

    /// The entries this build may not replace: a required slot whose content is
    /// not the owner's export and not a pointer inside any loaded module.
    pub fn refusals(&self) -> impl Iterator<Item = &Entry> {
        self.entries
            .iter()
            .filter(|entry| entry.is_required() && entry.state == State::Unresolved)
    }

    /// `true` when the table is this build's plug-in and every entry it replaces
    /// is either the plug-in's export or a wrapper to forward through.
    #[must_use]
    pub fn is_patchable(&self) -> bool {
        self.identity_confirmed() && self.refusals().next().is_none()
    }

    /// One clause per disagreement, naming the slot that caused it.
    #[must_use]
    pub fn report(&self) -> String {
        let mut text = format!(
            "{} of {} slot(s) match the loaded plug-in",
            self.matched,
            SLOTS.len()
        );
        for entry in self
            .entries
            .iter()
            .filter(|entry| entry.state == State::Unresolved)
        {
            let expected = entry.expected.map_or_else(
                || "no such export".to_owned(),
                |value| format!("{value:#010X}"),
            );
            let found = entry
                .found
                .map_or_else(|| "unreadable".to_owned(), |value| format!("{value:#010X}"));
            text.push_str(&format!(
                "; {} at {:#010X} holds {found}, export is {expected}",
                entry.name, entry.address
            ));
        }
        for entry in self.foreign() {
            if let State::Foreign { module } = entry.state {
                text.push_str(&format!(
                    "; {} at {:#010X} holds a thunk in the module at {module:#010X}",
                    entry.name, entry.address
                ));
            }
        }
        text
    }
}

/// Compares every table slot against the loaded plug-in.
///
/// `read` returns the dword currently stored at an address, `resolve` returns
/// the address the plug-in exports for a name, and `module_of` names the module a
/// pointer belongs to. All three are injected so the check can be exercised
/// without a live game process.
pub fn verify(
    read: impl Fn(usize) -> Option<u32>,
    resolve: impl Fn(&str) -> Option<u32>,
    module_of: impl Fn(u32) -> Option<usize>,
) -> Inventory {
    let mut inventory = Inventory::default();
    for slot in SLOTS {
        let expected = resolve(&slot.export());
        let found = read(slot.address);
        let state = match (expected, found) {
            (Some(expected), Some(found)) if expected == found => State::Export,
            (_, Some(found)) => match module_of(found) {
                Some(module) if module != 0 => State::Foreign { module },
                _ => State::Unresolved,
            },
            _ => State::Unresolved,
        };
        if state == State::Export {
            inventory.matched += 1;
        }
        inventory.entries.push(Entry {
            name: slot.name,
            address: slot.address,
            expected,
            found,
            state,
        });
    }
    inventory
}

/// Reads one slot of the live table.
///
/// # Safety
///
/// Only valid in the game's own process, after the executable guard verified the
/// image the table lives in.
#[cfg(target_arch = "x86")]
pub unsafe fn read(address: usize) -> Option<u32> {
    Some(unsafe { crate::patch::read_u32(address) })
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::HashMap;

    /// A synthetic plug-in whose exports sit at made-up addresses inside the
    /// module at `0x736B_0000` - the base the owner's session recorded.
    const DRIVER: u32 = 0x736B_0000;
    /// The middleware's module, as the owner's session recorded it.
    const ENHANCED: usize = 0x720E_0000;

    fn plugin() -> HashMap<String, u32> {
        SLOTS
            .iter()
            .enumerate()
            .map(|(index, slot)| (slot.export(), DRIVER + index as u32 * 0x40))
            .collect()
    }

    fn table(plugin: &HashMap<String, u32>) -> HashMap<usize, u32> {
        SLOTS
            .iter()
            .filter_map(|slot| {
                plugin
                    .get(&slot.export())
                    .map(|value| (slot.address, *value))
            })
            .collect()
    }

    /// The modules a pointer may land in: the plug-in's and the middleware's.
    fn modules() -> HashMap<u32, usize> {
        let mut modules = HashMap::new();
        for index in 0..SLOTS.len() as u32 {
            modules.insert(DRIVER + index * 0x40, DRIVER as usize);
        }
        modules.insert(0x720E_D5D5, ENHANCED);
        modules.insert(0x720F_3E58, ENHANCED);
        modules.insert(0x720E_A849, ENHANCED);
        modules.insert(0x720F_3EB1, ENHANCED);
        // `window@4` holds code in the game image itself.
        modules.insert(0x0057_5980, 0x0040_0000);
        modules
    }

    fn check(
        plugin: &HashMap<String, u32>,
        table: &HashMap<usize, u32>,
        modules: &HashMap<u32, usize>,
    ) -> Inventory {
        verify(
            |address| table.get(&address).copied(),
            |name| plugin.get(name).copied(),
            |value| modules.get(&value).copied(),
        )
    }

    fn checked(plugin: &HashMap<String, u32>, table: &HashMap<usize, u32>) -> Inventory {
        check(plugin, table, &modules())
    }

    #[test]
    fn the_map_covers_the_documented_range_and_nothing_else() {
        assert_eq!(SLOTS.len(), 36);
        assert_eq!(SLOTS[0].address, 0x006B_D910);
        assert_eq!(SLOTS[35].address, 0x006B_D9B8);
        // Gaps and the `drawquad` outlier are named, never assumed.
        for absent in [
            0x006B_D918,
            0x006B_D980,
            0x006B_D998,
            0x006B_D9A0,
            0x006B_D9A4,
        ] {
            assert!(
                SLOTS.iter().all(|slot| slot.address != absent),
                "{absent:#010X} is not a dispatch slot"
            );
        }
        assert!(
            SLOTS
                .iter()
                .all(|slot| slot.address >= BASE && slot.address <= END)
        );
        let mut addresses: Vec<usize> = SLOTS.iter().map(|slot| slot.address).collect();
        addresses.sort_unstable();
        addresses.dedup();
        assert_eq!(addresses.len(), SLOTS.len(), "two slots share an address");
    }

    #[test]
    fn the_submission_entries_are_where_the_plan_expects_them() {
        for (address, name) in [
            (SET_TEXTURE, "settexture@4"),
            (SET_STATE, "setstate@8"),
            (GET_STATE, "getstate@4"),
            (DRAW_TRISTRIP, "drawtristrip@12"),
            (DRAW_TRIMESH, "drawtrimesh@12"),
        ] {
            let slot = SLOTS
                .iter()
                .find(|slot| slot.address == address)
                .expect("documented slot");
            assert_eq!(slot.name, name);
        }
    }

    #[test]
    fn a_matching_plug_in_verifies_completely_and_is_patchable() {
        let plugin = plugin();
        let inventory = checked(&plugin, &table(&plugin));
        assert!(inventory.is_complete(), "{}", inventory.report());
        assert!(inventory.identity_confirmed());
        assert!(inventory.is_patchable());
        assert_eq!(inventory.matched, SLOTS.len());
        assert!(inventory.foreign().next().is_none());
        assert!(inventory.refusals().next().is_none());
    }

    #[test]
    fn the_reference_configuration_is_patchable_through_its_five_wrapped_slots() {
        // The owner's session: five slots do not hold `dx11z.dll` exports.
        // `pageflip@0`, `setvideomode@12`, `readrect@20` and `treset@0` hold
        // thunks in `nfs5_enhanced.asi`; `window@4` holds game-image code.
        const READRECT: usize = 0x006B_D96C;
        const TRESET: usize = 0x006B_D988;
        let plugin = plugin();
        let mut table = table(&plugin);
        table.insert(PAGE_FLIP, 0x720E_D5D5);
        table.insert(SET_VIDEO_MODE, 0x720F_3E58);
        table.insert(READRECT, 0x720E_A849);
        table.insert(TRESET, 0x720F_3EB1);
        table.insert(WINDOW, 0x0057_5980);
        let inventory = checked(&plugin, &table);
        assert_eq!(inventory.matched, 31, "{}", inventory.report());
        assert!(!inventory.is_complete());
        assert_eq!(inventory.foreign().count(), 5);
        assert!(inventory.identity_confirmed());
        assert!(
            inventory.is_patchable(),
            "wrapped slots are forwarded through, not refused: {}",
            inventory.report()
        );
        // Every wrapped slot the build replaces is accepted, and its state names
        // the module it must forward into.
        for address in [PAGE_FLIP, SET_VIDEO_MODE, WINDOW] {
            let entry = inventory
                .entries
                .iter()
                .find(|entry| entry.address == address)
                .expect("documented slot");
            assert!(entry.is_required());
            assert!(
                matches!(entry.state, State::Foreign { .. }),
                "{} should be foreign",
                entry.name
            );
        }
        assert!(
            inventory
                .report()
                .contains("holds a thunk in the module at")
        );
    }

    #[test]
    fn a_required_slot_that_points_into_no_module_is_refused() {
        let plugin = plugin();
        let mut table = table(&plugin);
        table.insert(DRAW_TRIMESH, 0xDEAD_BEEF);
        let inventory = checked(&plugin, &table);
        assert!(!inventory.is_patchable());
        let refusal = inventory.refusals().next().expect("one refusal");
        assert_eq!(refusal.name, "drawtrimesh@12");
        assert_eq!(refusal.state, State::Unresolved);
        assert_eq!(refusal.found, Some(0xDEAD_BEEF));
        assert!(inventory.report().contains("drawtrimesh@12"));
    }

    #[test]
    fn a_table_without_a_majority_of_exports_is_refused() {
        let plugin = plugin();
        // Every slot holds a pointer inside a loaded module, but only 23 are this
        // plug-in's exports: the table is somebody else's.
        let mut table = table(&plugin);
        for slot in SLOTS.iter().take(SLOTS.len() - 23) {
            table.insert(slot.address, 0x720E_D5D5);
        }
        let inventory = checked(&plugin, &table);
        assert_eq!(inventory.matched, 23);
        assert!(!inventory.identity_confirmed());
        assert!(!inventory.is_patchable());
    }

    #[test]
    fn the_majority_threshold_is_the_documented_one() {
        assert_eq!(MAJORITY, 24);
        let plugin = plugin();
        // Exactly at the threshold: 24 exports, the rest wrapped thunks.
        let mut table = table(&plugin);
        for slot in SLOTS.iter().skip(MAJORITY) {
            table.insert(slot.address, 0x720E_D5D5);
        }
        let inventory = checked(&plugin, &table);
        assert_eq!(inventory.matched, MAJORITY);
        assert!(inventory.identity_confirmed());
        assert!(inventory.is_patchable(), "{}", inventory.report());
    }

    #[test]
    fn an_unresolved_slot_outside_the_entries_we_replace_does_not_block() {
        let plugin = plugin();
        let mut table = table(&plugin);
        table.insert(0x006B_D910, 0x1111_1111);
        let inventory = checked(&plugin, &table);
        assert!(!inventory.is_complete());
        assert_eq!(inventory.matched, SLOTS.len() - 1);
        assert!(
            inventory.is_patchable(),
            "only the replaced slots gate the patch: {}",
            inventory.report()
        );
        assert!(inventory.report().contains("drawspritemesh@12"));
    }

    #[test]
    fn a_missing_export_is_reported_as_such() {
        let mut plugin = plugin();
        plugin.remove(&SLOTS[3].export());
        let inventory = checked(&plugin, &table(&plugin));
        assert!(!inventory.is_complete());
        let entry = inventory
            .entries
            .iter()
            .find(|entry| entry.address == SLOTS[3].address)
            .expect("the slot without an export is reported");
        assert_eq!(entry.expected, None);
        assert!(inventory.report().contains("no such export"));
    }

    #[test]
    fn an_empty_table_verifies_nothing_and_is_not_patchable() {
        let plugin = plugin();
        let inventory = checked(&plugin, &HashMap::new());
        assert_eq!(inventory.matched, 0);
        assert!(!inventory.is_complete());
        assert!(!inventory.identity_confirmed());
        assert!(!inventory.is_patchable(), "an unfilled table must refuse");
        assert!(
            inventory
                .entries
                .iter()
                .all(|entry| entry.found.is_none() && entry.state == State::Unresolved)
        );
        assert!(inventory.report().contains("unreadable"));
    }

    #[test]
    fn a_plug_in_that_exports_nothing_is_refused() {
        let inventory = checked(&HashMap::new(), &HashMap::new());
        assert!(!inventory.is_complete());
        assert!(!inventory.identity_confirmed());
        assert!(!inventory.is_patchable());
    }
}

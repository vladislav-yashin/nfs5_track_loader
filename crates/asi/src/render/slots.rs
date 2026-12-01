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

/// One slot whose stored pointer is not the plug-in's export.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Mismatch {
    pub name: &'static str,
    pub address: usize,
    /// Address the plug-in exports, or `None` when it has no such export.
    pub expected: Option<u32>,
    /// Value currently in the table, or `None` when the slot is unreadable.
    pub found: Option<u32>,
}

/// Result of comparing the table against the loaded plug-in.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Inventory {
    /// Slots whose stored pointer is the plug-in's export.
    pub matched: usize,
    pub mismatches: Vec<Mismatch>,
}

impl Inventory {
    /// `true` when every slot reproduces the plug-in's exports.
    #[must_use]
    pub fn is_complete(&self) -> bool {
        self.mismatches.is_empty() && self.matched == SLOTS.len()
    }

    /// `true` when every slot this build overwrites verifies, which is the
    /// condition for patching even if some unrelated slot disagrees.
    #[must_use]
    pub fn is_patchable(&self) -> bool {
        !self
            .mismatches
            .iter()
            .any(|mismatch| REQUIRED.contains(&mismatch.address))
    }

    /// One clause per disagreement, naming the slot that caused it.
    #[must_use]
    pub fn report(&self) -> String {
        let mut text = format!(
            "{} of {} slot(s) match the loaded plug-in",
            self.matched,
            SLOTS.len()
        );
        for mismatch in &self.mismatches {
            let expected = mismatch.expected.map_or_else(
                || "no such export".to_owned(),
                |value| format!("{value:#010X}"),
            );
            let found = mismatch
                .found
                .map_or_else(|| "unreadable".to_owned(), |value| format!("{value:#010X}"));
            text.push_str(&format!(
                "; {} at {:#010X} holds {found}, export is {expected}",
                mismatch.name, mismatch.address
            ));
        }
        text
    }
}

/// Compares every table slot against the loaded plug-in.
///
/// `read` returns the dword currently stored at an address, `resolve` returns
/// the address the plug-in exports for a name. Both are injected so the check
/// can be exercised without a live game process.
pub fn verify(
    read: impl Fn(usize) -> Option<u32>,
    resolve: impl Fn(&str) -> Option<u32>,
) -> Inventory {
    let mut inventory = Inventory::default();
    for entry in SLOTS {
        let expected = resolve(&entry.export());
        let found = read(entry.address);
        match (expected, found) {
            (Some(expected), Some(found)) if expected == found => inventory.matched += 1,
            _ => inventory.mismatches.push(Mismatch {
                name: entry.name,
                address: entry.address,
                expected,
                found,
            }),
        }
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

    /// A synthetic plug-in whose exports sit at made-up addresses.
    fn plugin() -> HashMap<String, u32> {
        SLOTS
            .iter()
            .enumerate()
            .map(|(index, slot)| (slot.export(), 0x1000_0000 + index as u32 * 0x40))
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

    fn check(plugin: &HashMap<String, u32>, table: &HashMap<usize, u32>) -> Inventory {
        verify(
            |address| table.get(&address).copied(),
            |name| plugin.get(name).copied(),
        )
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
        let inventory = check(&plugin, &table(&plugin));
        assert!(inventory.is_complete(), "{}", inventory.report());
        assert!(inventory.is_patchable());
        assert_eq!(inventory.matched, SLOTS.len());
        assert!(inventory.mismatches.is_empty());
    }

    #[test]
    fn a_wrong_pointer_refuses_patching_when_it_is_a_required_slot() {
        let plugin = plugin();
        let mut table = table(&plugin);
        table.insert(DRAW_TRIMESH, 0xDEAD_BEEF);
        let inventory = check(&plugin, &table);
        assert!(!inventory.is_complete());
        assert!(!inventory.is_patchable());
        assert_eq!(inventory.mismatches.len(), 1);
        assert_eq!(inventory.mismatches[0].name, "drawtrimesh@12");
        assert_eq!(inventory.mismatches[0].found, Some(0xDEAD_BEEF));
        assert!(inventory.report().contains("drawtrimesh@12"));
    }

    #[test]
    fn an_unrelated_wrong_pointer_is_reported_without_blocking_patching() {
        let plugin = plugin();
        let mut table = table(&plugin);
        table.insert(0x006B_D910, 0x1111_1111);
        let inventory = check(&plugin, &table);
        assert!(!inventory.is_complete());
        assert!(
            inventory.is_patchable(),
            "only the overwritten slots gate the patch: {}",
            inventory.report()
        );
        assert_eq!(inventory.mismatches[0].name, "drawspritemesh@12");
    }

    #[test]
    fn a_missing_export_is_reported_as_such() {
        let mut plugin = plugin();
        plugin.remove(&SLOTS[3].export());
        let inventory = check(&plugin, &table(&plugin));
        assert!(!inventory.is_complete());
        let mismatch = inventory
            .mismatches
            .iter()
            .find(|mismatch| mismatch.address == SLOTS[3].address)
            .expect("the slot without an export is reported");
        assert_eq!(mismatch.expected, None);
        assert!(inventory.report().contains("no such export"));
    }

    #[test]
    fn an_empty_table_verifies_nothing_and_is_not_patchable() {
        let plugin = plugin();
        let inventory = check(&plugin, &HashMap::new());
        assert_eq!(inventory.matched, 0);
        assert!(!inventory.is_complete());
        assert!(!inventory.is_patchable(), "an unfilled table must refuse");
        assert!(
            inventory
                .mismatches
                .iter()
                .all(|mismatch| mismatch.found.is_none())
        );
        assert!(inventory.report().contains("unreadable"));
    }

    #[test]
    fn a_plug_in_that_exports_nothing_is_refused() {
        let inventory = check(&HashMap::new(), &HashMap::new());
        assert!(!inventory.is_complete());
        assert!(!inventory.is_patchable());
    }
}

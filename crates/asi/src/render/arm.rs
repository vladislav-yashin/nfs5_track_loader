//! Arming the takeover without watching the plug-in load.
//!
//! In a NFS5 Enhanced installation the renderer plug-in is not loaded by the
//! executable's own `THRASH_opendll` body: Enhanced hooks `0x00574FA0` and loads
//! `drivers\dx11z.dll` itself, from its own module's imports. The executable's
//! import thunks for `LoadLibraryA` and `GetProcAddress` are therefore never
//! called, so [`super::driver`]'s watch observes nothing, and observing the load
//! cannot be the condition acceleration waits for.
//!
//! What *is* independent of whoever performs the load is the table itself: once
//! the engine calls a renderer entry, the dwords at `0x006BD910..=0x006BD9B8`
//! hold that module's addresses. So this module rewrites two of the engine's own
//! call sites - the only call of `_THRASH_init@0` (`0x005758C3`) and the
//! end-of-frame `_THRASH_pageflip@0` (`0x004A53AF`) - to reach the gate first,
//! which names the module that owns the table by address, verifies the table
//! against that module's export directory, and only then replaces the entries:
//!
//! - `init@0` is the gate that matters: the engine opens the renderer, calls
//!   `init@0` immediately afterwards, and the plug-in creates its device inside
//!   it, so the device capture is attached to the right module in time;
//! - `pageflip@0` keeps the gate reachable when a session reaches rendering
//!   without the open sequence, and it is the site that runs again after a
//!   video-mode change.
//!
//! Both gates forward to the entry the table holds now, so the engine's own path
//! is unchanged whether the table verified or not. Nothing is undone: the stub is
//! what forwards, and a restored six-byte indirect call cannot be written safely
//! while a thread runs it.
//!
//! The decision itself ([`judge`], [`candidates`]) is a pure function of the
//! table's contents and a resolution closure, so the arming logic is exercised
//! offline against synthetic tables.

#![cfg(all(windows, any(target_arch = "x86", test)))]

use crate::render::slots;

/// The engine's only `call dword ptr [0x006BD95C]` (`_THRASH_init@0`), inside the
/// function that opens the renderer, after the three material states and
/// immediately before the plug-in is told to initialise.
const INIT_SITE: usize = 0x0057_58C3;

/// The end-of-frame `call dword ptr [0x006BD948]` (`_THRASH_pageflip@0`) in the
/// frame function `FUN_004A4A70`.
const FLIP_SITE: usize = 0x004A_53AF;

/// What one look at the table concluded.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Verdict {
    /// The entries this build draws through reproduce the owner's exports, so
    /// they may be replaced.
    Verified {
        /// Slots whose pointer is the owner's export for that name.
        matched: usize,
        /// `true` when *every* slot matches, not only the replaced ones.
        complete: bool,
        /// Slots that hold a pointer into another loaded module and are
        /// forwarded through.
        foreign: usize,
    },
    /// Nothing may be replaced, and the reason names why.
    Refused {
        /// One clause, written for the log.
        reason: String,
    },
}

/// The six bytes of `call dword ptr [slot]`.
///
/// Checked against the recorded disassembly by the tests: the loader only ever
/// redirects a site whose bytes it recognises.
#[must_use]
pub fn slot_call(slot: usize) -> [u8; 6] {
    let [a, b, c, d] = (slot as u32).to_le_bytes();
    [0xFF, 0x15, a, b, c, d]
}

/// Decides whether the table may be taken over, from its contents and a
/// resolution closure.
///
/// `owner` is the module the table is expected to belong to, or `None` when no
/// module could be named for the pointers in it. All three closures are injected
/// so this runs in a plain test: `read` returns the dword stored in a slot,
/// `resolve` returns the address the owner module exports for a slot's export
/// name, and `module_of` names the module a pointer belongs to.
///
/// Acceptance is a majority, not unanimity, and a slot this build replaces may
/// hold a foreign thunk instead of the plug-in's export: a middleware on the same
/// path legitimately wraps some entries, and the shim then forwards through the
/// wrapper rather than around it.
#[must_use]
pub fn judge(
    owner: Option<&str>,
    read: impl Fn(usize) -> Option<u32>,
    resolve: impl Fn(&str) -> Option<u32>,
    module_of: impl Fn(u32) -> Option<usize>,
) -> Verdict {
    let Some(owner) = owner else {
        return Verdict::Refused {
            reason: "the module that owns the dispatch table could not be identified".to_owned(),
        };
    };
    let inventory = slots::verify(read, resolve, module_of);
    if !inventory.identity_confirmed() {
        return Verdict::Refused {
            reason: format!(
                "'{owner}' holds fewer than {} of the {} slots, so the table is not its own: {}",
                slots::MAJORITY,
                slots::SLOTS.len(),
                inventory.report()
            ),
        };
    }
    if let Some(refusal) = inventory.refusals().next() {
        return Verdict::Refused {
            reason: format!(
                "'{owner}' does not own the entry this build replaces at {:#010X} ({}): {}",
                refusal.address,
                refusal.name,
                inventory.report()
            ),
        };
    }
    Verdict::Verified {
        matched: inventory.matched,
        complete: inventory.is_complete(),
        foreign: inventory.foreign().count(),
    }
}

/// The modules that own at least one non-empty table entry, in slot order.
///
/// A table filled by one plug-in names one module. A table with entries from
/// more than one module - a middleware wrapping a single call, for instance -
/// names several, and each is a candidate to verify against: the build only
/// replaces the entries that reproduce the candidate's own exports.
#[must_use]
pub fn candidates(
    read: impl Fn(usize) -> Option<u32>,
    module_of: impl Fn(u32) -> Option<usize>,
) -> Vec<usize> {
    let mut found: Vec<usize> = Vec::new();
    for slot in slots::SLOTS {
        let Some(value) = read(slot.address) else {
            continue;
        };
        if value == 0 {
            continue;
        }
        let Some(module) = module_of(value) else {
            continue;
        };
        if module != 0 && !found.contains(&module) {
            found.push(module);
        }
    }
    found
}

/// The file name of a module path, as the log names a module.
fn file_name(path: &str) -> String {
    path.rsplit(['\\', '/'])
        .next()
        .unwrap_or(path)
        .to_ascii_lowercase()
}

#[cfg(target_arch = "x86")]
pub use gates::{install_gates, note_armed};

/// The live half: rewriting the engine's call sites and acting on the table.
#[cfg(target_arch = "x86")]
mod gates {
    use core::ffi::c_void;
    use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
    use std::sync::{Mutex, PoisonError};

    use crate::iat;
    use crate::log;
    use crate::patch;
    use crate::render::{capture, driver, shims, slots};

    use super::{FLIP_SITE, INIT_SITE, Verdict, candidates, file_name, judge, slot_call};
    use crate::render::slots::State;

    /// Set once the table has been rewritten by this module.
    static ARMED: AtomicBool = AtomicBool::new(false);
    /// The module the table was verified against.
    static OWNER: AtomicUsize = AtomicUsize::new(0);
    /// Held for the duration of one attempt, so two render threads cannot arm twice.
    static ATTEMPT: Mutex<()> = Mutex::new(());
    /// The last refusal written to the log, so a gate that fires per frame does
    /// not repeat it.
    static LAST_REFUSAL: Mutex<Option<String>> = Mutex::new(None);

    /// Installs the arm gates, and reports how many of them took.
    ///
    /// # Safety
    ///
    /// Must be called from `InitializeASI`, on the game's own process, after the
    /// executable guard accepted the image and before the engine opens a renderer.
    pub unsafe fn install_gates() -> usize {
        let plan = [
            (
                INIT_SITE,
                slots::INIT,
                init_gate as *const () as usize,
                "init@0",
            ),
            (
                FLIP_SITE,
                slots::PAGE_FLIP,
                flip_gate as *const () as usize,
                "pageflip@0",
            ),
        ];
        let mut installed = 0;
        for (site, slot, target, name) in plan {
            match unsafe { patch::redirect_slot_call(site, slot_call(slot), target) } {
                Ok(()) => {
                    installed += 1;
                    log::info(format!(
                        "arm gate installed at {site:#010X}: the engine's {name} call now reaches \
                         this build first"
                    ));
                }
                Err(reason) => log::warn(format!(
                    "the arm gate at {site:#010X} ({name}) is unavailable: {reason}"
                )),
            }
        }
        installed
    }

    /// Records that the table was handled, from whichever path handled it.
    pub fn note_armed() {
        ARMED.store(true, Ordering::SeqCst);
    }

    type TableFn = unsafe extern "system" fn() -> u32;

    /// The gate on `_THRASH_init@0`.
    ///
    /// # Safety
    ///
    /// Reached only from the engine's rewritten call site.
    unsafe extern "system" fn init_gate() -> u32 {
        unsafe { gate(slots::INIT) }
    }

    /// The gate on `_THRASH_pageflip@0`.
    ///
    /// # Safety
    ///
    /// Reached only from the engine's rewritten call site.
    unsafe extern "system" fn flip_gate() -> u32 {
        unsafe { gate(slots::PAGE_FLIP) }
    }

    /// Arms if it can, then calls whatever the table holds for `slot` now.
    ///
    /// # Safety
    ///
    /// Reached only from a rewritten engine call site, with the engine's stack.
    unsafe fn gate(slot: usize) -> u32 {
        unsafe { try_arm() };
        let entry = unsafe { core::ptr::read_volatile(slot as *const u32) };
        if entry == 0 {
            return 0;
        }
        let call: TableFn = unsafe { core::mem::transmute(entry) };
        unsafe { call() }
    }

    /// Verifies the table against the module that owns it and replaces the
    /// entries this build draws through, once.
    ///
    /// Cheap when there is nothing to do: one atomic load, or one more when the
    /// takeover was installed by the import watch.
    ///
    /// # Safety
    ///
    /// Called on the render thread, from a gate the engine itself calls.
    pub unsafe fn try_arm() {
        if ARMED.load(Ordering::SeqCst) {
            return;
        }
        if shims::is_installed() {
            // The import watch armed first; the table is already ours.
            ARMED.store(true, Ordering::SeqCst);
            return;
        }
        let Ok(_guard) = ATTEMPT.try_lock() else {
            return;
        };
        if ARMED.load(Ordering::SeqCst) || shims::is_installed() {
            return;
        }

        let modules = candidates(
            |address| unsafe { slots::read(address) },
            |value| unsafe { iat::module_of(value as usize) }.map(|module| module as usize),
        );
        if modules.is_empty() {
            refuse("the dispatch table holds no resolved entry yet".to_owned());
            return;
        }

        let mut refusal: Option<String> = None;
        for module in modules {
            let base = module as *mut c_void;
            let path =
                unsafe { iat::module_path(base) }.unwrap_or_else(|| format!("{module:#010X}"));
            let name = file_name(&path);
            let resolve = |export: &str| unsafe { iat::export_address(module, export) };
            let owner_of =
                |value: u32| unsafe { iat::module_of(value as usize) }.map(|found| found as usize);
            match judge(
                Some(&name),
                |address| unsafe { slots::read(address) },
                resolve,
                owner_of,
            ) {
                Verdict::Refused { reason } => {
                    if log::trace_enabled() {
                        log::trace(format!("arm attempt against '{path}' refused: {reason}"));
                    }
                    refusal = Some(reason);
                }
                Verdict::Verified {
                    matched,
                    complete,
                    foreign,
                } => {
                    unsafe { arm(base, &path, &name, matched, complete, foreign, resolve) };
                    return;
                }
            }
        }
        if let Some(reason) = refusal {
            refuse(reason);
        }
    }

    /// Takes the table over once it has verified against `base`.
    ///
    /// # Safety
    ///
    /// `base` must be the module whose exports the table reproduces.
    unsafe fn arm(
        base: *mut c_void,
        path: &str,
        name: &str,
        matched: usize,
        complete: bool,
        foreign: usize,
        resolve: impl Fn(&str) -> Option<u32>,
    ) {
        let base_address = base as usize;
        if OWNER.load(Ordering::SeqCst) != base_address {
            // A different module means the engine opened a renderer again: the
            // device and everything built on it belong to the previous load.
            if OWNER.swap(base_address, Ordering::SeqCst) != 0 {
                unsafe { shims::reset() };
            }
        }
        let attached = unsafe { capture::attach(base) };
        if !attached {
            log::warn(format!(
                "device capture did not attach to '{path}'; acceleration stays in compatibility mode"
            ));
        }
        // A slot that holds somebody else's thunk is forwarded to, so the wrapper
        // stays in the chain. Say which, once each: a session that loses the
        // takeover to a wrapper should be readable from these lines alone.
        let owner_of =
            |value: u32| unsafe { iat::module_of(value as usize) }.map(|found| found as usize);
        let inventory = slots::verify(
            |address| unsafe { slots::read(address) },
            &resolve,
            owner_of,
        );
        for entry in inventory.foreign() {
            let State::Foreign { module } = entry.state else {
                continue;
            };
            let holder = unsafe { iat::module_path(module as *mut c_void) }
                .unwrap_or_else(|| format!("{module:#010X}"));
            log::info(format!(
                "slot {} at {:#010X} holds a foreign thunk at {:#010X} ({holder}); forwarding \
                 through it",
                entry.name,
                entry.address,
                entry.found.unwrap_or(0)
            ));
        }
        let in_module = |value: u32| unsafe { iat::module_of(value as usize) }.is_some();
        let replaced = unsafe { shims::install(resolve, in_module) };
        if !replaced {
            refuse(format!(
                "'{path}' verified but no dispatch entry could be replaced"
            ));
            return;
        }
        ARMED.store(true, Ordering::SeqCst);
        driver::note_table_handled(base);
        let scope = if complete {
            "every slot"
        } else {
            "every entry this build replaces"
        };
        log::info(format!(
            "dispatch table rewritten for '{name}' at {base_address:#010X}: {scope} reproduces that \
             module's exports ({matched} of {} slot(s) matched, {foreign} forwarded through another \
             module), {} entry(ies) replaced",
            slots::SLOTS.len(),
            shims::replaced()
        ));
        if !attached {
            log::info(
                "acceleration is waiting for a device: geometry is forwarded until one is captured",
            );
        }
    }

    /// Writes a refusal once per distinct reason.
    fn refuse(reason: String) {
        let mut last = LAST_REFUSAL.lock().unwrap_or_else(PoisonError::into_inner);
        if last.as_deref() == Some(reason.as_str()) {
            return;
        }
        log::error(format!("acceleration is not armed: {reason}"));
        *last = Some(reason);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::HashMap;

    /// The plug-in the owner's session recorded, and where it was loaded.
    const DRIVER: u32 = 0x736B_0000;
    /// `nfs5_enhanced.asi`, which wraps five of the entries.
    const ENHANCED: usize = 0x720E_0000;
    /// The slot of `_THRASH_readrect@20`, which this build never replaces.
    const READRECT: usize = 0x006B_D96C;
    /// The slot of `_THRASH_treset@0`, which this build never replaces.
    const TRESET: usize = 0x006B_D988;

    /// A synthetic plug-in whose exports sit at made-up addresses inside the
    /// module at `DRIVER`.
    fn plugin() -> HashMap<String, u32> {
        slots::SLOTS
            .iter()
            .enumerate()
            .map(|(index, slot)| (slot.export(), DRIVER + index as u32 * 0x40))
            .collect()
    }

    /// The table the engine fills from such a plug-in.
    fn table(plugin: &HashMap<String, u32>) -> HashMap<usize, u32> {
        slots::SLOTS
            .iter()
            .filter_map(|slot| {
                plugin
                    .get(&slot.export())
                    .map(|value| (slot.address, *value))
            })
            .collect()
    }

    /// The modules a pointer may land in.
    fn modules() -> HashMap<u32, usize> {
        let mut modules = HashMap::new();
        for index in 0..slots::SLOTS.len() as u32 {
            modules.insert(DRIVER + index * 0x40, DRIVER as usize);
        }
        modules
    }

    fn check(
        owner: Option<&str>,
        plugin: &HashMap<String, u32>,
        table: &HashMap<usize, u32>,
        modules: &HashMap<u32, usize>,
    ) -> Verdict {
        judge(
            owner,
            |address| table.get(&address).copied(),
            |export| plugin.get(export).copied(),
            |value| modules.get(&value).copied(),
        )
    }

    fn checked(
        owner: Option<&str>,
        plugin: &HashMap<String, u32>,
        table: &HashMap<usize, u32>,
    ) -> Verdict {
        check(owner, plugin, table, &modules())
    }

    /// The table the owner's session recorded: five slots hold thunks that are
    /// not `dx11z.dll` exports.
    fn reference_table(plugin: &HashMap<String, u32>) -> HashMap<usize, u32> {
        let mut table = table(plugin);
        table.insert(slots::PAGE_FLIP, 0x720E_D5D5);
        table.insert(slots::SET_VIDEO_MODE, 0x720F_3E58);
        table.insert(READRECT, 0x720E_A849);
        table.insert(TRESET, 0x720F_3EB1);
        table.insert(slots::WINDOW, 0x0057_5980);
        table
    }

    fn reference_modules() -> HashMap<u32, usize> {
        let mut modules = modules();
        for value in [0x720E_D5D5, 0x720F_3E58, 0x720E_A849, 0x720F_3EB1] {
            modules.insert(value, ENHANCED);
        }
        // `window@4` holds code in the game image itself.
        modules.insert(0x0057_5980, 0x0040_0000);
        modules
    }

    #[test]
    fn the_gate_sites_encode_the_calls_the_disassembly_records() {
        // The bytes the loader expects at each site, from the recorded
        // disassembly of the image the executable guard accepts.
        assert_eq!(INIT_SITE, 0x0057_58C3);
        assert_eq!(FLIP_SITE, 0x004A_53AF);
        // `0x005758C3  FF 15 5C D9 6B 00  CALL dword ptr [0x006BD95C]`
        assert_eq!(
            slot_call(0x006B_D95C),
            [0xFF, 0x15, 0x5C, 0xD9, 0x6B, 0x00],
            "init@0"
        );
        // `0x004A53AF  FF 15 48 D9 6B 00  CALL dword ptr [0x006BD948]`
        assert_eq!(
            slot_call(0x006B_D948),
            [0xFF, 0x15, 0x48, 0xD9, 0x6B, 0x00],
            "pageflip@0"
        );
        assert_eq!(slot_call(slots::INIT), slot_call(0x006B_D95C));
        assert_eq!(slot_call(slots::PAGE_FLIP), slot_call(0x006B_D948));
    }

    #[test]
    fn a_filled_table_arms_on_the_first_attempt() {
        let plugin = plugin();
        let table = table(&plugin);
        let verdict = checked(Some("dx11z.dll"), &plugin, &table);
        assert_eq!(
            verdict,
            Verdict::Verified {
                matched: slots::SLOTS.len(),
                complete: true,
                foreign: 0,
            }
        );
    }

    #[test]
    fn a_refilled_table_arms_again() {
        // The engine refills the table with the raw exports after a second
        // renderer open; the same judgement has to accept it again.
        let plugin = plugin();
        let table = table(&plugin);
        assert!(matches!(
            checked(Some("dx11z.dll"), &plugin, &table),
            Verdict::Verified { .. }
        ));
        assert!(matches!(
            checked(Some("dx11z.dll"), &plugin, &table),
            Verdict::Verified { .. }
        ));
    }

    #[test]
    fn the_reference_configuration_arms_through_its_five_wrapped_slots() {
        // The session that blocked M2: 31 of 36 slots hold `dx11z.dll` exports,
        // four hold thunks in `nfs5_enhanced.asi` and one holds game-image code.
        // Unanimity would refuse it; a majority accepts it, and every wrapped
        // slot this build replaces is forwarded through instead.
        let plugin = plugin();
        let table = reference_table(&plugin);
        let verdict = check(Some("dx11z.dll"), &plugin, &table, &reference_modules());
        assert_eq!(
            verdict,
            Verdict::Verified {
                matched: 31,
                complete: false,
                foreign: 5,
            }
        );
    }

    #[test]
    fn a_required_slot_pointing_into_unmapped_memory_is_refused() {
        // A pointer in no module is not a wrapper: there is nothing to forward
        // through, so the arm is refused and the entry is named.
        let plugin = plugin();
        let mut table = table(&plugin);
        table.insert(slots::DRAW_TRIMESH, 0xDEAD_BEEF);
        let verdict = checked(Some("dx11z.dll"), &plugin, &table);
        let Verdict::Refused { reason } = verdict else {
            panic!("an unmapped required slot must refuse");
        };
        assert!(reason.contains("drawtrimesh@12"), "{reason}");
    }

    #[test]
    fn a_table_that_matches_nothing_is_refused_by_its_majority() {
        let plugin = plugin();
        // Every slot holds a pointer inside a loaded module - so nothing is
        // suspicious locally - but none is this module's export.
        let foreign: HashMap<usize, u32> = slots::SLOTS
            .iter()
            .map(|slot| (slot.address, 0x720E_D5D5))
            .collect();
        let mut modules = HashMap::new();
        modules.insert(0x720E_D5D5, ENHANCED);
        let verdict = check(Some("dx11z.dll"), &plugin, &foreign, &modules);
        let Verdict::Refused { reason } = verdict else {
            panic!("a foreign table must refuse");
        };
        assert!(reason.contains("fewer than 24 of the 36 slots"), "{reason}");
    }

    #[test]
    fn an_unidentified_owner_is_refused_by_name() {
        let plugin = plugin();
        let verdict = checked(None, &plugin, &table(&plugin));
        let Verdict::Refused { reason } = verdict else {
            panic!("an unknown module must refuse");
        };
        assert!(reason.contains("could not be identified"), "{reason}");
    }

    #[test]
    fn an_empty_table_is_refused() {
        let plugin = plugin();
        let verdict = checked(Some("dx11z.dll"), &plugin, &HashMap::new());
        assert!(matches!(verdict, Verdict::Refused { .. }));
    }

    #[test]
    fn a_table_just_below_the_majority_is_refused() {
        let plugin = plugin();
        let mut table = table(&plugin);
        // 23 exports, the remaining 13 wrapped: one short of the threshold.
        for slot in slots::SLOTS.iter().skip(slots::MAJORITY - 1) {
            table.insert(slot.address, 0x720E_D5D5);
        }
        let mut modules = modules();
        modules.insert(0x720E_D5D5, ENHANCED);
        let verdict = check(Some("dx11z.dll"), &plugin, &table, &modules);
        assert!(
            matches!(verdict, Verdict::Refused { .. }),
            "23 of 36 is not the plug-in's table"
        );
    }

    #[test]
    fn candidates_name_each_module_once_in_slot_order() {
        let driver = DRIVER as usize;
        let middleware = ENHANCED;
        let mut values: HashMap<usize, u32> = HashMap::new();
        for slot in slots::SLOTS {
            values.insert(slot.address, driver as u32);
        }
        // One entry belongs to another module, and one is still empty.
        values.insert(slots::SLOTS[0].address, middleware as u32);
        values.insert(0x006B_D91C, 0);

        let found = candidates(
            |address| values.get(&address).copied(),
            |value| {
                let value = value as usize;
                if value == driver || value == middleware {
                    Some(value)
                } else {
                    None
                }
            },
        );
        assert_eq!(found, vec![middleware, driver]);
    }

    #[test]
    fn an_unresolved_table_has_no_candidates() {
        let found = candidates(|_| Some(0), |_| Some(0x736B_0000));
        assert!(found.is_empty());
    }

    #[test]
    fn a_file_name_is_what_the_log_names() {
        assert_eq!(file_name("C:\\games\\drivers\\dx11z.dll"), "dx11z.dll");
        assert_eq!(file_name("dx11z.dll"), "dx11z.dll");
    }
}

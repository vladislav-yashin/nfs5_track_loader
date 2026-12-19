//! Opt-in expansion of the native track arena, before the stock allocator runs.

// The game's original slot-0 initializer pushes 24 MiB, initializes a global
// callback and calls the arena setup. Match the surrounding instructions too.
const ORIGINAL: [u8; 20] = [
    0x68, 0x00, 0x00, 0x80, 0x01, 0xC7, 0x05, 0xF0, 0xEB, 0x5D, 0x00, 0xC0, 0xFB, 0x59, 0x00, 0xE8,
    0x9D, 0x95, 0x0F, 0x00,
];
const SIZE_BYTE: usize = 3;

fn check(slot: [u8; 4], code: &[u8]) -> Result<(), &'static str> {
    if slot != [0; 4] {
        return Err("slot 0 has already been initialized");
    }
    if code != ORIGINAL {
        return Err("initializer signature differs from the verified stock build");
    }
    Ok(())
}

#[cfg(target_arch = "x86")]
pub(crate) fn expand(base: usize) -> Result<(), &'static str> {
    const IMAGE_BASE: usize = 0x0040_0000;
    const INIT_RVA: usize = 0x000A_541F;
    const SLOT_RVA: usize = 0x002A_F3B4;
    if base != IMAGE_BASE {
        return Err("unexpected game image base");
    }

    let mut slot = [0; 4];
    let mut code = [0; ORIGINAL.len()];
    let site = base + INIT_RVA;
    if !crate::patch::read_bytes(base + SLOT_RVA, &mut slot)
        || !crate::patch::read_bytes(site, &mut code)
    {
        return Err("cannot read the native initializer and slot");
    }
    check(slot, &code)?;

    // InitializeASI runs synchronously on the game's startup path. Change
    // just the single immediate byte; the stock allocator and its ABI remain.
    unsafe { crate::patch::replace_byte(site + SIZE_BYTE, ORIGINAL[SIZE_BYTE], 0xC0) }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn changes_only_the_size_operand_from_24_to_28_mib() {
        assert_eq!(check([0; 4], &ORIGINAL), Ok(()));
        assert_eq!(
            u32::from_le_bytes(ORIGINAL[1..5].try_into().unwrap()),
            24 << 20
        );
        let mut candidate = ORIGINAL;
        candidate[SIZE_BYTE] = 0xC0;
        assert_eq!(
            u32::from_le_bytes(candidate[1..5].try_into().unwrap()),
            28 << 20
        );
        assert!(check([0; 4], &candidate).is_err());
    }

    #[test]
    fn rejects_late_initialization_and_any_foreign_instruction() {
        assert!(check([0, 0, 1, 0], &ORIGINAL).is_err());
        assert!(check([0; 4], &ORIGINAL[..5]).is_err());
        for index in 0..ORIGINAL.len() {
            let mut foreign = ORIGINAL;
            foreign[index] ^= 1;
            assert!(check([0; 4], &foreign).is_err(), "byte {index}");
        }
    }
}

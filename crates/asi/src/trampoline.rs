//! Pure parts of the redirect layer.
//!
//! The displacement arithmetic and the prologue comparison live here so they can
//! be exercised on the host triple; the patch functions that write into the game
//! image stay behind `target_arch = "x86"`.

/// Relative displacement of a `jmp rel32`/`call rel32` at `site` that ends at
/// `target`, which is `target - (site + 5)`.
pub fn displacement(site: usize, target: usize) -> Result<i32, String> {
    let distance = i128::from(target as u64) - (i128::from(site as u64) + 5);
    i32::try_from(distance)
        .map_err(|_| format!("target {target:#010X} is out of reach from {site:#010X}"))
}

/// Checks that `current` still holds the five bytes the redirect displaces.
pub fn verify_prologue(address: usize, current: &[u8], expected: &[u8; 5]) -> Result<(), String> {
    if current != expected.as_slice() {
        return Err(format!(
            "entry {address:#010X} starts with {current:02X?}, expected {expected:02X?}"
        ));
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn targets_the_instruction_that_follows_the_jump() {
        assert_eq!(displacement(0x0040_1000, 0x0040_1005), Ok(0));
        assert_eq!(displacement(0x0040_1000, 0x0040_1006), Ok(1));
        assert_eq!(displacement(0x0040_1000, 0x0040_1000), Ok(-5));
    }

    #[test]
    fn accepts_the_ends_of_the_relative_range() {
        assert_eq!(
            displacement(0x0040_0000, 0x0040_0005 + i32::MAX as usize),
            Ok(i32::MAX)
        );
        // `i32::MIN` is reached when the site sits 2 147 483 648 bytes above the
        // target, counting the five-byte instruction.
        assert_eq!(displacement(2_147_483_643, 0), Ok(i32::MIN));
        assert_eq!(displacement(2_147_483_642, 0), Ok(i32::MIN + 1));
    }

    #[test]
    fn rejects_a_target_outside_the_relative_range() {
        let beyond = 0x0040_0005usize + i32::MAX as usize + 1;
        assert!(displacement(0x0040_0000, beyond).is_err());
        assert!(displacement(2_147_483_644, 0).is_err());
    }

    #[test]
    fn accepts_the_verified_prologue_and_reports_any_other_bytes() {
        let expected = [0x53, 0x8B, 0x5C, 0x24, 0x08];
        assert_eq!(verify_prologue(0x004E_06D0, &expected, &expected), Ok(()));

        let mut moved = expected;
        moved[0] = 0xA1;
        let error = verify_prologue(0x004E_06D0, &moved, &expected)
            .expect_err("a different prologue must be reported");
        assert!(error.contains("0x004E06D0"), "{error}");
        assert!(error.contains("expected [53, 8B, 5C, 24, 08]"), "{error}");

        assert!(verify_prologue(0x004E_06D0, &expected[..4], &expected).is_err());
    }
}

//! Executable identity guard.
//!
//! Every hook address in this project belongs to one build of `Porsche.exe`. The
//! loader refuses to run when the running image does not match the verified
//! timestamp and image size, so a different edition fails loudly in the log
//! instead of patching unrelated code.

use std::path::Path;

/// Verified `TimeDateStamp` of USA PC v3.5.
pub const EXPECTED_TIMESTAMP: u32 = 0x393C_2E8F;
/// Verified `SizeOfImage`, which changes with any code or data edit.
pub const EXPECTED_IMAGE_SIZE: u32 = 0x002E_3000;

/// Identifies a PE32 executable.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Identity {
    pub timestamp: u32,
    pub image_size: u32,
}

impl Identity {
    /// `true` when the image matches the verified build.
    #[must_use]
    pub fn is_supported(&self) -> bool {
        self.timestamp == EXPECTED_TIMESTAMP && self.image_size == EXPECTED_IMAGE_SIZE
    }
}

/// Parses the headers of a PE32 image.
pub fn from_bytes(bytes: &[u8]) -> Result<Identity, String> {
    if bytes.get(0..2) != Some(b"MZ") {
        return Err("not a DOS executable".into());
    }
    let lfanew = u32::from_le_bytes(
        bytes
            .get(0x3C..0x40)
            .ok_or("truncated DOS header")?
            .try_into()
            .map_err(|_| "truncated DOS header")?,
    ) as usize;
    if bytes.get(lfanew..lfanew + 4) != Some(b"PE\0\0") {
        return Err("missing PE signature".into());
    }
    let coff = bytes
        .get(lfanew + 4..lfanew + 24)
        .ok_or("truncated COFF header")?;
    let timestamp = u32::from_le_bytes(coff[4..8].try_into().map_err(|_| "truncated COFF header")?);
    let optional = bytes
        .get(lfanew + 24..)
        .ok_or("truncated optional header")?;
    let magic = u16::from_le_bytes(
        optional
            .get(0..2)
            .ok_or("truncated optional header")?
            .try_into()
            .map_err(|_| "truncated optional header")?,
    );
    if magic != 0x010B {
        return Err(format!(
            "not a PE32 image (optional header magic {magic:#06X})"
        ));
    }
    let image_size = u32::from_le_bytes(
        optional
            .get(56..60)
            .ok_or("truncated optional header")?
            .try_into()
            .map_err(|_| "truncated optional header")?,
    );
    Ok(Identity {
        timestamp,
        image_size,
    })
}

/// Reads and parses the headers of an executable file.
pub fn read_file(path: &Path) -> Result<Identity, String> {
    let bytes =
        std::fs::read(path).map_err(|error| format!("cannot read {}: {error}", path.display()))?;
    from_bytes(&bytes)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn image(timestamp: u32, image_size: u32) -> Vec<u8> {
        let mut bytes = vec![0_u8; 0x200];
        bytes[0..2].copy_from_slice(b"MZ");
        bytes[0x3C..0x40].copy_from_slice(&0x80_u32.to_le_bytes());
        bytes[0x80..0x84].copy_from_slice(b"PE\0\0");
        bytes[0x84..0x88].copy_from_slice(&0x14C_u32.to_le_bytes());
        bytes[0x88..0x8C].copy_from_slice(&timestamp.to_le_bytes());
        bytes[0x98..0x9A].copy_from_slice(&0x010B_u16.to_le_bytes());
        bytes[0x98 + 56..0x98 + 60].copy_from_slice(&image_size.to_le_bytes());
        bytes
    }

    #[test]
    fn accepts_the_verified_build() {
        let identity = from_bytes(&image(EXPECTED_TIMESTAMP, EXPECTED_IMAGE_SIZE)).unwrap();
        assert!(identity.is_supported());
    }

    #[test]
    fn rejects_other_builds() {
        let identity = from_bytes(&image(EXPECTED_TIMESTAMP, 0x0030_0000)).unwrap();
        assert!(!identity.is_supported());
    }

    #[test]
    fn rejects_a_foreign_file() {
        assert!(from_bytes(b"not an executable").is_err());
    }
}

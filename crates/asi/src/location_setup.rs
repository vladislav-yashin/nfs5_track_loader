//! Keep the Location Setup controls usable when its artwork is absent.

use core::ffi::c_void;
use std::sync::atomic::{AtomicUsize, Ordering};

use crate::patch;

const IMAGE_BASE: usize = 0x0040_0000;
const PREVIEW_SITE: usize = 0x004E_AD0C;
const NEXT_PREVIEW: usize = 0x004E_AC82;
const PREVIEW_SETUP: [u8; 5] = [0xBB, 0x01, 0x00, 0x00, 0x00];

static DRAW_PREVIEW: AtomicUsize = AtomicUsize::new(0);
static SKIP_PREVIEW: AtomicUsize = AtomicUsize::new(0);

// EDI holds the result of the native FSH load. If it is null, skip the
// entire drawing and release block. Finish the caller's stack cleanup and
// restore the carousel's loop bound from the same slot as its native back edge.
core::arch::global_asm!(
    ".text",
    ".globl _nfs5_location_preview",
    "_nfs5_location_preview:",
    "mov ebx, 1",
    "test edi, edi",
    "jz 1f",
    "jmp dword ptr [{draw}]",
    "1:",
    "add esp, 0x18",
    "mov ecx, dword ptr [esp + 0x24]",
    "jmp dword ptr [{skip}]",
    draw = sym DRAW_PREVIEW,
    skip = sym SKIP_PREVIEW,
);

unsafe extern "C" {
    fn nfs5_location_preview();
}

/// Installs the guard during startup in the verified USA v3.5 executable.
///
/// # Safety
/// `module` must be the base of the verified executable in the current process.
pub unsafe fn install(module: *mut c_void) -> Result<(), String> {
    let address = |va| module as usize + (va - IMAGE_BASE);
    let site = address(PREVIEW_SITE);
    let resume = site + PREVIEW_SETUP.len();
    // Verify the caller's stack adjustment and both continuation anchors before splicing.
    let mut draw = [0; 7];
    let mut skip = [0; 8];
    if !patch::read_bytes(resume, &mut draw)
        || draw != [0x83, 0xC4, 0x18, 0x8B, 0x6C, 0xC7, 0x14]
        || !patch::read_bytes(address(NEXT_PREVIEW), &mut skip)
        || skip != [0x8B, 0x86, 0xF4, 0x02, 0x00, 0x00, 0x3B, 0xC1]
    {
        return Err("Location Setup preview continuations do not verify".into());
    }
    DRAW_PREVIEW.store(resume, Ordering::SeqCst);
    SKIP_PREVIEW.store(address(NEXT_PREVIEW), Ordering::SeqCst);
    unsafe {
        patch::redirect_entry(
            site,
            &PREVIEW_SETUP,
            nfs5_location_preview as *const () as usize,
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    core::arch::global_asm!(
        ".text",
        ".globl _nfs5_test_location_preview",
        "_nfs5_test_location_preview:",
        "push ebx",
        "push edi",
        "mov edi, [esp + 12]",
        "sub esp, 0x40",
        "mov dword ptr [esp + 0x3c], 7",
        "jmp _nfs5_location_preview",
        ".globl _nfs5_test_preview_draw",
        "_nfs5_test_preview_draw:",
        "add esp, 0x18",
        "mov eax, ebx",
        "jmp 1f",
        ".globl _nfs5_test_preview_skip",
        "_nfs5_test_preview_skip:",
        "mov eax, ecx",
        "1:",
        "add esp, 0x28",
        "pop edi",
        "pop ebx",
        "ret",
    );

    unsafe extern "C" {
        fn nfs5_test_location_preview(preview: usize) -> u32;
        fn nfs5_test_preview_draw();
        fn nfs5_test_preview_skip();
    }

    #[test]
    fn preserves_the_native_preview_path_and_skips_a_missing_preview() {
        DRAW_PREVIEW.store(
            nfs5_test_preview_draw as *const () as usize,
            Ordering::SeqCst,
        );
        SKIP_PREVIEW.store(
            nfs5_test_preview_skip as *const () as usize,
            Ordering::SeqCst,
        );
        assert_eq!(unsafe { nfs5_test_location_preview(1) }, 1);
        assert_eq!(unsafe { nfs5_test_location_preview(0) }, 7);
    }
}

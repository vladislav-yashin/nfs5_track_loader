//! Passive smoke test for the loader ASI.
//!
//! Loads the DLL in a normal 32-bit process, calls `InitializeASI` and then uses
//! the file layer the way the game does: it asks for `GameData\Track\<stem>.<ext>`
//! and expects the package file. It never starts the game and never touches a game
//! installation, which keeps the check safe to run in CI.

use std::ffi::CString;
use std::os::raw::{c_char, c_void};
use std::path::{Path, PathBuf};

const INVALID_HANDLE_VALUE: *mut c_void = -1isize as *mut c_void;
const GENERIC_READ: u32 = 0x8000_0000;
const FILE_SHARE_READ: u32 = 0x0000_0001;
const OPEN_EXISTING: u32 = 3;
const ERROR_SHARING_VIOLATION: u32 = 32;

#[link(name = "kernel32")]
unsafe extern "system" {
    fn LoadLibraryA(name: *const c_char) -> *mut c_void;
    fn GetProcAddress(module: *mut c_void, name: *const c_char) -> *mut c_void;
    fn FreeLibrary(module: *mut c_void) -> i32;
    fn GetLastError() -> u32;
    fn CreateFileA(
        name: *const u8,
        access: u32,
        share: u32,
        security: *mut c_void,
        disposition: u32,
        attributes: u32,
        template: *mut c_void,
    ) -> *mut c_void;
    fn ReadFile(
        handle: *mut c_void,
        buffer: *mut u8,
        to_read: u32,
        read: *mut u32,
        overlapped: *mut c_void,
    ) -> i32;
    fn CloseHandle(handle: *mut c_void) -> i32;
    fn FindFirstFileA(pattern: *const u8, data: *mut c_void) -> *mut c_void;
    fn FindNextFileA(handle: *mut c_void, data: *mut c_void) -> i32;
    fn FindClose(handle: *mut c_void) -> i32;
}

fn fail(message: &str) -> ! {
    eprintln!("smoke: {message}");
    std::process::exit(1);
}

fn main() {
    let mut arguments = std::env::args().skip(1);
    let dll = arguments
        .next()
        .map(PathBuf::from)
        .unwrap_or_else(|| fail("usage: nfs5-asi-smoke <asi> [root]"));
    let root = arguments.next().map(PathBuf::from);

    if !dll.is_file() {
        fail(&format!("'{}' is not a file", dll.display()));
    }

    if let Some(root) = &root {
        std::env::set_current_dir(root)
            .unwrap_or_else(|error| fail(&format!("cannot enter '{}': {error}", root.display())));
        // The loader reads this only when it is set; the game path never sets it.
        unsafe { std::env::set_var("NFS5_CUSTOM_TRACKS_ROOT", root) };
    }

    let name = CString::new(dll.to_string_lossy().as_bytes()).expect("dll path");
    let module = unsafe { LoadLibraryA(name.as_ptr()) };
    if module.is_null() {
        fail(&format!("LoadLibraryA failed for '{}'", dll.display()));
    }

    let export = CString::new("InitializeASI").expect("export name");
    let entry = unsafe { GetProcAddress(module, export.as_ptr()) };
    if entry.is_null() {
        unsafe { FreeLibrary(module) };
        fail("InitializeASI export is missing");
    }

    let initialize: extern "C" fn() = unsafe { std::mem::transmute(entry) };
    initialize();
    println!("smoke: InitializeASI returned");

    if let Some(root) = &root {
        let log_path = root.join("nfs5_custom_tracks.log");
        let log = std::fs::read_to_string(&log_path).unwrap_or_else(|error| {
            fail(&format!(
                "log '{}' is unreadable: {error}",
                log_path.display()
            ))
        });
        report(&log_path, &log);

        if !log.contains("CreateFileA=true") {
            unsafe { FreeLibrary(module) };
            fail("the CreateFileA hook was not installed");
        }

        check_redirect(root);
        check_enumeration();
    }

    unsafe { FreeLibrary(module) };
    println!("smoke: ok");
}

/// Asks for a package resource through the name the engine uses and compares the
/// bytes with the package file.
fn check_redirect(root: &Path) {
    let package = root.join("CustomTracks").join("brands_hatch_indy");
    let expected = match std::fs::read(package.join("brands_hatch_indy.crp")) {
        Ok(bytes) => bytes,
        Err(error) => fail(&format!("cannot read the example package: {error}")),
    };

    let requested = b"GameData\\Track\\brands_hatch_indy.crp\0";
    let handle = unsafe {
        CreateFileA(
            requested.as_ptr(),
            GENERIC_READ,
            FILE_SHARE_READ,
            std::ptr::null_mut(),
            OPEN_EXISTING,
            0,
            std::ptr::null_mut(),
        )
    };
    if handle == INVALID_HANDLE_VALUE {
        fail("the layer did not serve GameData\\Track\\brands_hatch_indy.crp");
    }

    // The second open denies sharing with the existing reader. This exercises
    // the redirected failure path without changing or removing package files.
    let conflicting = unsafe {
        CreateFileA(
            requested.as_ptr(),
            GENERIC_READ,
            0,
            std::ptr::null_mut(),
            OPEN_EXISTING,
            0,
            std::ptr::null_mut(),
        )
    };
    let error = unsafe { GetLastError() };
    if conflicting != INVALID_HANDLE_VALUE || error != ERROR_SHARING_VIOLATION {
        fail(&format!(
            "expected a sharing violation (32), got handle {conflicting:p} and error {error}"
        ));
    }

    let mut buffer = [0_u8; 32];
    let mut read = 0_u32;
    let ok = unsafe {
        ReadFile(
            handle,
            buffer.as_mut_ptr(),
            buffer.len() as u32,
            &mut read,
            std::ptr::null_mut(),
        )
    };
    unsafe { CloseHandle(handle) };
    if ok == 0 {
        fail("the served handle is not readable");
    }
    let expected_len = expected.len().min(buffer.len());
    if read as usize != expected_len || buffer[..expected_len] != expected[..expected_len] {
        fail("the served bytes do not match the package file");
    }
    println!("smoke: package resource served through the file layer");

    let missing = b"GameData\\Track\\absent_circuit.crp\0";
    let handle = unsafe {
        CreateFileA(
            missing.as_ptr(),
            GENERIC_READ,
            FILE_SHARE_READ,
            std::ptr::null_mut(),
            OPEN_EXISTING,
            0,
            std::ptr::null_mut(),
        )
    };
    if handle != INVALID_HANDLE_VALUE {
        unsafe { CloseHandle(handle) };
        fail("an unknown circuit resource must not be served");
    }
    println!("smoke: unknown resource passes through to the installation");
}

/// Enumerates `GameData\Track\*.crp` the way the engine does and expects the
/// package circuit in the listing.
fn check_enumeration() {
    const FIND_DATA_SIZE: usize = 320;
    const NAME_OFFSET: usize = 44;

    let mut data = [0_u8; FIND_DATA_SIZE];
    let pattern = b"GameData\\Track\\*.crp\0";
    let handle = unsafe { FindFirstFileA(pattern.as_ptr(), data.as_mut_ptr().cast::<c_void>()) };
    if handle == INVALID_HANDLE_VALUE {
        fail("the track scan did not start");
    }

    let mut names: Vec<String> = Vec::new();
    loop {
        let name = &data[NAME_OFFSET..NAME_OFFSET + 260];
        let end = name
            .iter()
            .position(|byte| *byte == 0)
            .unwrap_or(name.len());
        if end > 0 {
            names.push(String::from_utf8_lossy(&name[..end]).into_owned());
        }
        data = [0_u8; FIND_DATA_SIZE];
        let more = unsafe { FindNextFileA(handle, data.as_mut_ptr().cast::<c_void>()) };
        if more == 0 {
            break;
        }
    }
    if unsafe { FindClose(handle) } == 0 {
        fail("FindClose failed for the track scan");
    }

    if !names.iter().any(|name| name == "brands_hatch_indy.crp") {
        fail(&format!(
            "the track scan did not list the package circuit: {names:?}"
        ));
    }
    println!("smoke: track scan lists {names:?}");

    let scn = b"GameData\\Track\\*.scn\0";
    let mut data = [0_u8; FIND_DATA_SIZE];
    let handle = unsafe { FindFirstFileA(scn.as_ptr(), data.as_mut_ptr().cast::<c_void>()) };
    if handle != INVALID_HANDLE_VALUE {
        unsafe { FindClose(handle) };
        fail("a scene scan must not be served from the package");
    }
    println!("smoke: scene scan is untouched");
}

fn report(log_path: &Path, log: &str) {
    println!("smoke: log '{}' ({} bytes)", log_path.display(), log.len());
    for line in log.lines().take(24) {
        println!("  {line}");
    }
    if !log.contains("discovery complete") {
        fail("the log has no discovery summary");
    }
}

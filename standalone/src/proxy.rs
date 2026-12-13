//! Forwards Windows power APIs directly to the system library.
use std::sync::atomic::{AtomicUsize, Ordering};
use windows_sys::Win32::System::LibraryLoader::{
    GetProcAddress, GetSystemDirectoryW, LoadLibraryW,
};
include!(concat!(env!("OUT_DIR"), "/proxy.rs"));
static FORWARDS: [AtomicUsize; EXPORTS.len()] = [const { AtomicUsize::new(0) }; EXPORTS.len()];
unsafe extern "system" fn unavailable() -> u32 {
    50
}
pub fn install() -> bool {
    // A system DLL initializer can re-enter an export during LoadLibraryW.
    for slot in &FORWARDS {
        slot.store(unavailable as *const () as usize, Ordering::Release);
    }
    let mut path = [0u16; 512];
    let n = unsafe { GetSystemDirectoryW(path.as_mut_ptr(), path.len() as u32) } as usize;
    let suffix: Vec<u16> = "\\powrprof.dll".encode_utf16().chain([0]).collect();
    if n == 0 || n + suffix.len() > path.len() {
        return false;
    }
    path[n..n + suffix.len()].copy_from_slice(&suffix);
    let library = unsafe { LoadLibraryW(path.as_ptr()) };
    if library.is_null() {
        return false;
    }
    for (slot, name) in FORWARDS.iter().zip(EXPORTS) {
        let function = unsafe { GetProcAddress(library, name.as_ptr()) };
        slot.store(
            function.map_or(unavailable as *const () as usize, |p| {
                p as *const () as usize
            }),
            Ordering::Release,
        );
    }
    true
}

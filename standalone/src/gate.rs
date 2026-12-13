//! Hold only a dedicated server imported entry point during initialization.
use core::ffi::c_void;
use std::sync::{
    OnceLock,
    atomic::{AtomicPtr, AtomicUsize, Ordering},
};
use windows_sys::Win32::{
    Foundation::WAIT_OBJECT_0,
    System::{
        Diagnostics::Debug::FlushInstructionCache,
        LibraryLoader::GetModuleHandleW,
        Memory::{PAGE_EXECUTE_READWRITE, VirtualProtect},
        Threading::{
            CreateEventW, ExitProcess, GetCurrentProcess, SetEvent, TerminateProcess,
            WaitForSingleObject,
        },
    },
};
static ENTRY: AtomicUsize = AtomicUsize::new(0);
static EVENT: AtomicPtr<c_void> = AtomicPtr::new(core::ptr::null_mut());
static SAVED: OnceLock<[u8; 14]> = OnceLock::new();
pub unsafe fn write(at: usize, bytes: &[u8]) -> bool {
    let mut old = 0;
    if unsafe {
        VirtualProtect(
            at as *const c_void,
            bytes.len(),
            PAGE_EXECUTE_READWRITE,
            &mut old,
        )
    } == 0
    {
        return false;
    }
    unsafe { std::ptr::copy_nonoverlapping(bytes.as_ptr(), at as *mut u8, bytes.len()) };
    let mut ignored = 0;
    let restored =
        unsafe { VirtualProtect(at as *const c_void, bytes.len(), old, &mut ignored) } != 0;
    restored
        && unsafe { FlushInstructionCache(GetCurrentProcess(), at as *const c_void, bytes.len()) }
            != 0
}
pub fn jump(target: usize) -> [u8; 14] {
    let mut bytes = [0; 14];
    bytes[..6].copy_from_slice(&[0xff, 0x25, 0, 0, 0, 0]);
    bytes[6..].copy_from_slice(&target.to_le_bytes());
    bytes
}
pub fn hold() -> bool {
    if !std::env::current_exe().is_ok_and(|p| {
        p.file_name()
            .is_some_and(|n| n.eq_ignore_ascii_case("enshrouded_server.exe"))
    }) {
        return false;
    }
    let base = unsafe { GetModuleHandleW(core::ptr::null()) } as usize;
    if base == 0 {
        return false;
    }
    let nt = unsafe { std::ptr::read_unaligned((base + 0x3c) as *const u32) } as usize;
    let rva = unsafe { std::ptr::read_unaligned((base + nt + 0x28) as *const u32) } as usize;
    let entry = base + rva;
    if rva == 0 {
        return false;
    }
    let event = unsafe { CreateEventW(core::ptr::null(), 1, 0, core::ptr::null()) };
    if event.is_null() {
        return false;
    }
    let original = unsafe { std::ptr::read_unaligned(entry as *const [u8; 14]) };
    let _ = SAVED.set(original);
    ENTRY.store(entry, Ordering::Release);
    EVENT.store(event, Ordering::Release);
    unsafe { write(entry, &jump(held as *const () as usize)) }
}
pub fn release() {
    let event = EVENT.load(Ordering::Acquire);
    if !event.is_null() {
        unsafe { SetEvent(event) };
    }
}
unsafe extern "system" fn held(peb: *mut c_void) -> u32 {
    let event = EVENT.load(Ordering::Acquire);
    if unsafe { WaitForSingleObject(event, 30_000) } != WAIT_OBJECT_0 {
        // Never let an initialization thread patch running game code.
        unsafe {
            TerminateProcess(GetCurrentProcess(), 1);
            ExitProcess(1)
        };
    }
    let entry = ENTRY.load(Ordering::Acquire);
    if !SAVED.get().is_some_and(|s| unsafe { write(entry, s) }) {
        unsafe {
            TerminateProcess(GetCurrentProcess(), 1);
            ExitProcess(1)
        };
    }
    let original: unsafe extern "system" fn(*mut c_void) -> u32 =
        unsafe { std::mem::transmute(entry) };
    unsafe { original(peb) }
}

//! Minimal Windows declarations; links only the operating system's Kernel32.
#![allow(non_snake_case, non_camel_case_types)]
pub mod Foundation {
    pub const WAIT_OBJECT_0: u32 = 0;
}
pub mod System {
    pub mod SystemServices {
        pub const DLL_PROCESS_ATTACH: u32 = 1;
    }
    pub mod LibraryLoader {
        use core::ffi::c_void;
        #[link(name = "kernel32")]
        unsafe extern "system" {
            pub fn GetSystemDirectoryW(buffer: *mut u16, length: u32) -> u32;
            pub fn LoadLibraryW(path: *const u16) -> *mut c_void;
            pub fn GetProcAddress(
                module: *mut c_void,
                name: *const u8,
            ) -> Option<unsafe extern "system" fn() -> isize>;
            pub fn GetModuleHandleW(name: *const u16) -> *mut c_void;
        }
    }
    pub mod Memory {
        use core::ffi::c_void;
        pub const MEM_COMMIT: u32 = 0x1000;
        pub const MEM_RESERVE: u32 = 0x2000;
        pub const PAGE_READWRITE: u32 = 4;
        pub const PAGE_EXECUTE_READ: u32 = 0x20;
        pub const PAGE_EXECUTE_READWRITE: u32 = 0x40;
        pub const PAGE_GUARD: u32 = 0x100;
        pub const PAGE_NOACCESS: u32 = 1;
        #[repr(C)]
        pub struct MEMORY_BASIC_INFORMATION {
            pub BaseAddress: *mut c_void,
            pub AllocationBase: *mut c_void,
            pub AllocationProtect: u32,
            pub PartitionId: u16,
            pub _padding: u16,
            pub RegionSize: usize,
            pub State: u32,
            pub Protect: u32,
            pub Type: u32,
            pub _padding2: u32,
        }
        #[link(name = "kernel32")]
        unsafe extern "system" {
            pub fn VirtualAlloc(
                address: *const c_void,
                size: usize,
                kind: u32,
                protection: u32,
            ) -> *mut c_void;
            pub fn VirtualProtect(
                address: *const c_void,
                size: usize,
                new_protection: u32,
                old_protection: *mut u32,
            ) -> i32;
            pub fn VirtualQuery(
                address: *const c_void,
                info: *mut MEMORY_BASIC_INFORMATION,
                length: usize,
            ) -> usize;
        }
    }
    pub mod Diagnostics {
        pub mod Debug {
            use core::ffi::c_void;
            #[link(name = "kernel32")]
            unsafe extern "system" {
                pub fn FlushInstructionCache(
                    process: *mut c_void,
                    address: *const c_void,
                    size: usize,
                ) -> i32;
            }
        }
    }
    pub mod Threading {
        use core::ffi::c_void;
        #[link(name = "kernel32")]
        unsafe extern "system" {
            pub fn GetCurrentProcess() -> *mut c_void;
            pub fn CreateEventW(
                attributes: *const c_void,
                manual: i32,
                initial: i32,
                name: *const u16,
            ) -> *mut c_void;
            pub fn SetEvent(event: *mut c_void) -> i32;
            pub fn WaitForSingleObject(object: *mut c_void, milliseconds: u32) -> u32;
            pub fn TerminateProcess(process: *mut c_void, code: u32) -> i32;
            pub fn ExitProcess(code: u32) -> !;
        }
    }
}

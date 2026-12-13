//! Small native adapter: executable signatures and startup-only inline hooks.
use crate::{gate, pattern::Pattern};
use core::ffi::c_void;
use iced_x86::{
    BlockEncoder, BlockEncoderOptions, Decoder, DecoderOptions, FlowControl, InstructionBlock,
};
use windows_sys::Win32::System::{
    LibraryLoader::GetModuleHandleW,
    Memory::{
        MEM_COMMIT, MEM_RESERVE, MEMORY_BASIC_INFORMATION, PAGE_EXECUTE_READ, PAGE_GUARD,
        PAGE_NOACCESS, PAGE_READWRITE, VirtualAlloc, VirtualProtect, VirtualQuery,
    },
};

pub struct Image {
    pub base: usize,
    pub text: &'static [u8],
    pub text_address: usize,
}
impl Image {
    pub fn current() -> Result<Self, String> {
        let base = unsafe { GetModuleHandleW(core::ptr::null()) } as usize;
        if base == 0 {
            return Err("executable is not mapped".into());
        }
        let dos = unsafe { std::slice::from_raw_parts(base as *const u8, 64) };
        if &dos[..2] != b"MZ" {
            return Err("invalid DOS header".into());
        }
        let nt = u32::from_le_bytes(dos[60..64].try_into().unwrap()) as usize;
        if nt > 1024 * 1024 {
            return Err("invalid executable header location".into());
        }
        let header = unsafe { std::slice::from_raw_parts((base + nt) as *const u8, 264) };
        if &header[..4] != b"PE\0\0"
            || u16::from_le_bytes(header[4..6].try_into().unwrap()) != 0x8664
        {
            return Err("only x64 PE executables supported".into());
        }
        let count = u16::from_le_bytes(header[6..8].try_into().unwrap()) as usize;
        let optional = u16::from_le_bytes(header[20..22].try_into().unwrap()) as usize;
        let image_size = u32::from_le_bytes(header[80..84].try_into().unwrap()) as usize;
        if count > 96 || image_size == 0 || image_size > 1024 * 1024 * 1024 {
            return Err("invalid executable bounds".into());
        }
        for n in 0..count {
            let section = unsafe {
                std::slice::from_raw_parts((base + nt + 24 + optional + 40 * n) as *const u8, 40)
            };
            if &section[..5] == b".text" {
                let len = u32::from_le_bytes(section[8..12].try_into().unwrap()) as usize;
                let rva = u32::from_le_bytes(section[12..16].try_into().unwrap()) as usize;
                if rva.checked_add(len).is_none_or(|end| end > image_size) {
                    return Err("code section outside image".into());
                }
                return Ok(Self {
                    base,
                    text: unsafe { std::slice::from_raw_parts((base + rva) as *const u8, len) },
                    text_address: base + rva,
                });
            }
        }
        Err("executable code section missing".into())
    }
    pub fn find(&self, signature: &str) -> Result<usize, String> {
        Ok(self.text_address + Pattern::parse(signature)?.unique(self.text)?)
    }
}
/// Query before dereferencing external state; invalid/unloaded state is deferred.
pub fn readable(at: usize, len: usize) -> bool {
    if at == 0 || len == 0 {
        return false;
    }
    let Some(end) = at.checked_add(len) else {
        return false;
    };
    let mut cursor = at;
    while cursor < end {
        let mut info: MEMORY_BASIC_INFORMATION = unsafe { core::mem::zeroed() };
        if unsafe {
            VirtualQuery(
                cursor as *const c_void,
                &mut info,
                core::mem::size_of_val(&info),
            )
        } == 0
            || info.State != MEM_COMMIT
            || info.Protect & (PAGE_GUARD | PAGE_NOACCESS) != 0
        {
            return false;
        }
        let Some(next) = (info.BaseAddress as usize).checked_add(info.RegionSize) else {
            return false;
        };
        if next <= cursor {
            return false;
        }
        cursor = next;
    }
    true
}
pub fn read<T: Copy>(at: usize) -> Option<T> {
    readable(at, core::mem::size_of::<T>())
        .then(|| unsafe { core::ptr::read_unaligned(at as *const T) })
}

pub struct Hook {
    pub target: usize,
    pub original: usize,
    bytes: Vec<u8>,
    patch: Vec<u8>,
}
impl Hook {
    /// Only prepare/enable before releasing the server's imported entry point.
    pub fn prepare(target: usize, replacement: usize) -> Result<Self, String> {
        let input = unsafe { core::slice::from_raw_parts(target as *const u8, 96) };
        let mut decoder = Decoder::with_ip(64, input, target as u64, DecoderOptions::NONE);
        let mut instructions = Vec::new();
        while decoder.position() < 14 {
            let i = decoder.decode();
            if i.is_invalid() || i.flow_control() != FlowControl::Next {
                return Err("unsupported hook prologue; refused".into());
            }
            instructions.push(i);
        }
        let length = decoder.position();
        let memory = unsafe {
            VirtualAlloc(
                core::ptr::null(),
                4096,
                MEM_COMMIT | MEM_RESERVE,
                PAGE_READWRITE,
            )
        } as usize;
        if memory == 0 {
            return Err("trampoline allocation failed".into());
        }
        let block = BlockEncoder::encode(
            64,
            InstructionBlock::new(&instructions, memory as u64),
            BlockEncoderOptions::NONE,
        )
        .map_err(|e| e.to_string())?;
        let mut code = block.code_buffer;
        code.extend_from_slice(&gate::jump(target + length));
        if code.len() > 4096 {
            return Err("trampoline exceeds allocation".into());
        }
        unsafe { core::ptr::copy_nonoverlapping(code.as_ptr(), memory as *mut u8, code.len()) };
        let mut old = 0;
        if unsafe { VirtualProtect(memory as *const c_void, 4096, PAGE_EXECUTE_READ, &mut old) }
            == 0
        {
            return Err("cannot seal trampoline".into());
        }
        if unsafe {
            crate::Win32::System::Diagnostics::Debug::FlushInstructionCache(
                crate::Win32::System::Threading::GetCurrentProcess(),
                memory as *const c_void,
                code.len(),
            )
        } == 0
        {
            return Err("cannot flush trampoline instructions".into());
        }
        let mut patch = vec![0x90; length];
        patch[..14].copy_from_slice(&gate::jump(replacement));
        Ok(Self {
            target,
            original: memory,
            bytes: input[..length].to_vec(),
            patch,
        })
    }
    pub fn enable(&self) -> Result<(), String> {
        let current =
            unsafe { core::slice::from_raw_parts(self.target as *const u8, self.bytes.len()) };
        if current != self.bytes {
            return Err("hook target changed since validation".into());
        }
        if !unsafe { gate::write(self.target, &self.patch) } {
            return Err("cannot write native hook".into());
        }
        Ok(())
    }
    pub fn disable(&self) -> bool {
        unsafe { gate::write(self.target, &self.bytes) }
    }
}

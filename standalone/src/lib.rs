//! Standalone terrain persistence. No loader SDK or external mod framework.
extern crate self as windows_sys;
#[cfg(windows)]
#[allow(non_snake_case)]
pub mod Win32;
pub mod hooks {
    pub type Brick = [u32; 3];
    pub type Image = [u16; 512];
}
pub mod storage;
pub use storage::{codec, journal, legacy, store};
pub mod ore_timers;
pub use ore_timers as ores;
#[cfg(windows)]
mod chest_reset;
#[cfg(windows)]
mod claims;
pub mod content;
#[cfg(windows)]
mod ecs;
#[cfg(windows)]
mod engine;
#[cfg(windows)]
mod entity_ops;
#[cfg(windows)]
mod game_events;
#[cfg(windows)]
mod gate;
#[cfg(windows)]
mod loot_adapter;
#[cfg(windows)]
mod native;
pub mod pattern;
#[cfg(windows)]
mod proxy;
#[cfg(windows)]
mod reflection;
mod routes;
pub mod settings;
mod spatial;
pub mod world_loot;

#[cfg(windows)]
#[unsafe(no_mangle)]
pub unsafe extern "system" fn DllMain(
    _module: *mut core::ffi::c_void,
    reason: u32,
    reserved: *mut core::ffi::c_void,
) -> i32 {
    if reason == windows_sys::Win32::System::SystemServices::DLL_PROCESS_ATTACH {
        if !proxy::install() {
            return 0;
        }
        // Install before the dedicated server starts. This proxy never loads a
        // framework or discovers/runs unrelated mods.
        if !reserved.is_null() && gate::hold() {
            let spawned = std::thread::Builder::new()
                .name("terrain-persistence".into())
                .spawn(|| {
                    let result = std::panic::catch_unwind(engine::start);
                    if result.is_err() {
                        engine::log("Initialization panicked; standalone persistence disabled");
                    }
                    gate::release();
                });
            if spawned.is_err() {
                gate::release();
            }
        } else {
            // Also release a partially installed entry gate if protection or
            // instruction-cache restoration failed during hold().
            gate::release();
        }
    }
    1
}

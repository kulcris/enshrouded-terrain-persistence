//! Read the game's own Flame Altar intersection test at a quiet server step.
use crate::{
    ecs::Ecs,
    entity_ops::Ops,
    native::{self, Image},
    pattern::Pattern,
    reflection::Reflection,
};
type Touches = unsafe extern "system" fn(*const u8, *const [f32; 8]) -> u8;
const TOUCHES: &str = "48 8B C4 48 89 58 08 48 89 68 10 48 89 70 18 48 89 78 20 41 56 48 81 EC C0 00 00 00 0F 29 70 E8 33 FF 4C 8B F2 0F 29 78 D8 48 8B E9 44 0F 29 40";
const ZONES: &str = "48 89 85 B8 00 00 00 48 8B 87 ?? ?? ?? ??";
// The callback registration independently identifies the caller by its game ID.
const WITNESS: &str = "4C 8D 05 ?? ?? ?? ?? BA 23 86 6E BB";
pub struct Claims {
    touches: Touches,
    zones: usize,
}
impl Claims {
    pub fn resolve(image: &Image, _: &Reflection) -> Result<Self, String> {
        let target = image.find(TOUCHES)?;
        let witness = image.find(WITNESS)?;
        let displacement = native::read::<i32>(witness + 3).ok_or("claim witness unreadable")?;
        let caller = (witness + 7)
            .checked_add_signed(displacement as isize)
            .ok_or("claim witness overflow")?;
        if caller < image.text_address || caller + 4096 > image.text_address + image.text.len() {
            return Err("claim caller outside code".into());
        }
        let bytes = unsafe { core::slice::from_raw_parts(caller as *const u8, 4096) };
        let mut decoder =
            iced_x86::Decoder::with_ip(64, bytes, caller as u64, iced_x86::DecoderOptions::NONE);
        let mut linked = false;
        while decoder.can_decode() {
            let i = decoder.decode();
            if i.is_invalid() {
                continue;
            }
            if i.is_call_near() && i.near_branch_target() == target as u64 {
                linked = true;
                break;
            }
        }
        if !linked {
            return Err("claim function is not called by its native witness".into());
        }
        let at = Pattern::parse(ZONES)?.unique(image.text)? + 10;
        let zones = u32::from_le_bytes(image.text[at..at + 4].try_into().unwrap()) as usize;
        if !(0x100..=0x10000).contains(&zones) {
            return Err("invalid server claim field".into());
        }
        Ok(Self {
            touches: unsafe { core::mem::transmute::<usize, Touches>(target) },
            zones,
        })
    }
    pub fn contains(
        &self,
        _: &Ecs,
        _: &Ops,
        server: usize,
        _: usize,
        position: [f64; 3],
    ) -> Option<bool> {
        if !position
            .iter()
            .all(|p| p.is_finite() && p.abs() < 1_000_000.0)
        {
            return None;
        }
        let zones = native::read::<usize>(server.checked_add(self.zones)?)?;
        if !native::readable(zones, 32) {
            return None;
        }
        #[repr(align(16))]
        struct Bounds([f32; 8]);
        let bounds = Bounds([
            (position[0] - 0.25) as f32,
            (position[1] - 0.25) as f32,
            (position[2] - 0.25) as f32,
            0.,
            (position[0] + 0.25) as f32,
            (position[1] + 0.25) as f32,
            (position[2] + 0.25) as f32,
            0.,
        ]);
        match unsafe { (self.touches)(zones as *const u8, &bounds.0) } {
            0 => Some(false),
            1 => Some(true),
            _ => None,
        }
    }
}

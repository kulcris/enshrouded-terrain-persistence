//! Copy watched native event streams before event_merge consumes them.
//! Caller must be on the captured server world's quiet thread.
use crate::{
    native::{self, Image},
    reflection::Reflection,
    routes as r,
};
use std::collections::BTreeMap;
const NAMES: [&str; 4] = [
    "keen::ecs::PickupEvent",
    "keen::ecs::AcceptOfferedInteractionEvent",
    "keen::ecs::LootInteractionEvent",
    "keen::ecs::EntityDiedEvent",
];
pub struct Events {
    streams: usize,
    count: usize,
    stride: usize,
    used: usize,
    size: usize,
    header: usize,
    align: usize,
    watched: BTreeMap<u32, usize>,
    fields: BTreeMap<(String, String), usize>,
    hashes: BTreeMap<String, u32>,
}
impl Events {
    pub fn resolve(image: &Image, refl: &Reflection) -> Result<Self, String> {
        let mut watched = BTreeMap::new();
        let mut fields = BTreeMap::new();
        let mut hashes = BTreeMap::new();
        for name in NAMES {
            let hash = refl
                .type_hash(name)
                .ok_or_else(|| format!("event descriptor missing: {name}"))?;
            let size = refl.type_size(name).ok_or("event size missing")?;
            if size > 255 {
                return Err("event exceeds native size byte".into());
            }
            if watched.insert(hash, size).is_some() {
                return Err("event hash collision".into());
            }
            hashes.insert(name.to_owned(), hash);
            for field in refl.members(name).ok_or("event members unavailable")? {
                fields.insert((name.to_owned(), field.name.clone()), field.offset);
            }
        }
        let e = Self {
            streams: r::ECS_EVENT_STREAMS.resolve(image.text)?,
            count: r::ECS_EVENT_STREAM_COUNT.resolve(image.text)?,
            stride: r::ECS_EVENT_STREAM_SIZE.resolve(image.text)?,
            used: r::ECS_EVENT_STREAM_USED.resolve(image.text)?,
            size: r::ECS_EVENT_RECORD_SIZE.resolve(image.text)?,
            header: r::ECS_EVENT_RECORD_HEADER.resolve(image.text)?,
            align: r::ECS_EVENT_RECORD_ALIGN.resolve(image.text)?,
            watched,
            fields,
            hashes,
        };
        if e.stride < 8
            || e.stride > 4096
            || e.used.checked_add(4).is_none_or(|n| n > e.stride)
            || e.header < 4
            || e.header > 256
            || e.size >= e.header
            || e.align == 0
            || e.align > 256
            || !e.align.is_power_of_two()
        {
            return Err("invalid event stream layout".into());
        }
        Ok(e)
    }
    pub fn hash(&self, name: &str) -> Option<u32> {
        self.hashes.get(name).copied()
    }
    pub fn field_offset(&self, name: &str, field: &str) -> Option<usize> {
        self.fields
            .get(&(name.to_owned(), field.to_owned()))
            .copied()
    }
    pub fn collect(&self, world: usize) -> Result<Vec<(u32, Vec<u8>)>, String> {
        let streams = native::read::<usize>(
            world
                .checked_add(self.streams)
                .ok_or("event pointer overflow")?,
        )
        .ok_or("event streams unreadable")?;
        let count = native::read::<usize>(
            world
                .checked_add(self.count)
                .ok_or("event count overflow")?,
        )
        .ok_or("event count unreadable")?;
        if count > 64 {
            return Err("event stream count exceeds bound".into());
        }
        if count == 0 {
            return Ok(Vec::new());
        }
        if streams == 0 {
            return Err("event streams unavailable".into());
        }
        let mut result = Vec::new();
        let mut records = 0usize;
        let mut bytes_copied = 0usize;
        let mut bytes_seen = 0usize;
        for i in 0..count {
            let stream = streams
                .checked_add(i.checked_mul(self.stride).ok_or("stream stride overflow")?)
                .ok_or("stream pointer overflow")?;
            let base = native::read::<usize>(stream).ok_or("stream buffer unreadable")?;
            let used = native::read::<u32>(
                stream
                    .checked_add(self.used)
                    .ok_or("stream used overflow")?,
            )
            .ok_or("stream size unreadable")? as usize;
            bytes_seen = bytes_seen.checked_add(used).ok_or("event bytes overflow")?;
            if used > 16 * 1024 * 1024 || bytes_seen > 64 * 1024 * 1024 {
                return Err("event bytes exceed bound".into());
            }
            if used == 0 {
                continue;
            }
            if base == 0 || !native::readable(base, used) {
                return Err("stream payload unreadable".into());
            }
            let buffer = unsafe { core::slice::from_raw_parts(base as *const u8, used) };
            let mut at = 0usize;
            while at < used {
                records += 1;
                if records > 65536 {
                    return Err("event record bound exceeded".into());
                }
                let header_end = at.checked_add(self.header).ok_or("event header overflow")?;
                if header_end > used {
                    return Err("truncated event header".into());
                }
                let hash = u32::from_le_bytes(buffer[at..at + 4].try_into().unwrap());
                let size = buffer[at + self.size] as usize;
                let end = header_end.checked_add(size).ok_or("event size overflow")?;
                if end > used {
                    return Err("truncated event payload".into());
                }
                if let Some(&expected) = self.watched.get(&hash) {
                    if size != expected {
                        return Err(format!("watched event size mismatch: {hash:#x}"));
                    }
                    bytes_copied += size;
                    if result.len() >= 4096 || bytes_copied > 1024 * 1024 {
                        return Err("watched event bound exceeded".into());
                    }
                    result.push((hash, buffer[header_end..end].to_vec()));
                }
                let padded = size
                    .checked_add(self.align - 1)
                    .ok_or("event alignment overflow")?
                    & !(self.align - 1);
                at = header_end
                    .checked_add(padded)
                    .ok_or("event advance overflow")?;
                if at > used {
                    return Err("truncated event alignment".into());
                }
            }
        }
        Ok(result)
    }
}

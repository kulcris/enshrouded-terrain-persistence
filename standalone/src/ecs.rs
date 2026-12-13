//! Game-thread ECS reads through uniquely resolved native routes.
use crate::{
    native::{self, Image},
    routes,
};
type TypeIndex = unsafe extern "system" fn(*const u8, *const u32) -> *const u16;
type ReadComponent = unsafe extern "system" fn(*mut [usize; 2], *const u8, *const u16, u32);
type ReadStatic = unsafe extern "system" fn(*const u8, *const u16, u32) -> *const u8;
type EntitySlot = unsafe extern "system" fn(*const u8, *const u32) -> u32;
pub struct Ecs {
    entity_slot: EntitySlot,
    entity_map: usize,
    entity_capacity: usize,
    entity_records: usize,
    record_template: usize,
    read_static: ReadStatic,
    registry_records: usize,
    registry_count: usize,
    registry_stride: usize,
    record_static: usize,
    info_hash: usize,
    type_index: TypeIndex,
    read_component: ReadComponent,
    maps: [usize; 2],
    pub server_world: usize,
    pub entities: usize,
    slots: usize,
    stride: usize,
    count: usize,
    state: usize,
    entity: usize,
}
/// Engine descriptor hashes are FNV-1a32 of the full canonical type name.
pub fn type_hash(name: &str) -> u32 {
    name.bytes().fold(0x811c9dc5u32, |h, b| {
        (h ^ u32::from(b)).wrapping_mul(0x01000193)
    })
}
impl Ecs {
    pub fn resolve(image: &Image) -> Result<Self, String> {
        let site = image.find(routes::ECS_TYPE_INDEX_CALL)?;
        let displacement =
            native::read::<i32>(site + 16).ok_or("cannot read native type-index call")?;
        let target = (site + 20)
            .checked_add_signed(displacement as isize)
            .ok_or("type-index target overflow")?;
        if target < image.text_address || target >= image.text_address + image.text.len() {
            return Err("type-index outside code".into());
        }
        let read = image.find(routes::ECS_COMPONENT_READ_RAW)?;
        let slot_site = image.find(routes::ECS_ENTITY_SLOT_CALL)?;
        let slot_displacement =
            native::read::<i32>(slot_site + 9).ok_or("entity-slot displacement unreadable")?;
        let slot_target = (slot_site + 13)
            .checked_add_signed(slot_displacement as isize)
            .ok_or("entity-slot target overflow")?;
        if slot_target < image.text_address || slot_target >= image.text_address + image.text.len()
        {
            return Err("entity-slot target outside code".into());
        }
        let s = Self {
            entity_slot: unsafe { core::mem::transmute::<usize, EntitySlot>(slot_target) },
            entity_map: routes::ECS_ENTITY_MAP.resolve(image.text)?,
            entity_capacity: routes::ECS_ENTITY_MAP_CAPACITY.resolve(image.text)?,
            entity_records: routes::ECS_ENTITY_RECORDS.resolve(image.text)?,
            record_template: routes::ECS_RECORD_TEMPLATE.resolve(image.text)?,
            read_static: unsafe {
                core::mem::transmute::<usize, ReadStatic>(
                    image.find(routes::ECS_COMPONENT_READ_STATIC)?,
                )
            },
            registry_records: routes::ECS_REGISTRY_TYPE_RECORDS.resolve(image.text)?,
            registry_count: routes::ECS_REGISTRY_TYPE_COUNT.resolve(image.text)?,
            registry_stride: routes::ECS_REGISTRY_TYPE_RECORD_SIZE.resolve(image.text)?,
            record_static: routes::ECS_TYPE_RECORD_STATIC.resolve(image.text)?,
            info_hash: routes::ECS_TYPE_INFO_HASH.resolve(image.text)?,
            type_index: unsafe { core::mem::transmute::<usize, TypeIndex>(target) },
            read_component: unsafe { core::mem::transmute::<usize, ReadComponent>(read) },
            maps: [
                routes::ECS_REGISTRY_TYPE_MAP.resolve(image.text)?,
                routes::ECS_REGISTRY_TYPE_MAP_FALLBACK.resolve(image.text)?,
            ],
            server_world: routes::SERVER_WORLD.resolve(image.text)?,
            entities: routes::WORLD_ENTITIES.resolve(image.text)?,
            slots: routes::SERVER_PLAYER_SLOTS.resolve(image.text)?,
            stride: routes::SERVER_PLAYER_SLOT_SIZE.resolve(image.text)?,
            count: routes::SERVER_PLAYER_SLOT_COUNT.resolve(image.text)?,
            state: routes::SERVER_PLAYER_SLOT_STATE.resolve(image.text)?,
            entity: routes::SERVER_PLAYER_SLOT_ENTITY.resolve(image.text)?,
        };
        if s.count > 64
            || s.stride > 4096
            || s.stride < 4
            || s.state >= s.stride
            || s.entity.checked_add(4).is_none_or(|n| n > s.stride)
        {
            return Err("invalid player slot layout".into());
        }
        Ok(s)
    }
    /// Resolve an entity's immutable template GUID on its quiet game thread.
    pub fn template(&self, world: usize, entity: u32) -> Option<[u8; 16]> {
        if world == 0 || entity == 0 {
            return None;
        }
        let map = world.checked_add(self.entity_map)?;
        if !native::readable(map, 24) {
            return None;
        }
        let capacity = native::read::<u32>(world.checked_add(self.entity_capacity)?)?;
        if capacity == 0 || capacity > 16 * 1024 * 1024 {
            return None;
        }
        let slot = unsafe { (self.entity_slot)(map as *const u8, &entity) };
        if slot >= capacity {
            return None;
        }
        let records = native::read::<usize>(world.checked_add(self.entity_records)?)?;
        if records == 0 {
            return None;
        }
        let record = native::read::<usize>(
            records.checked_add((slot as usize).checked_mul(core::mem::size_of::<usize>())?)?,
        )?;
        if record == 0 {
            return None;
        }
        let guid = native::read::<usize>(record.checked_add(self.record_template)?)?;
        if guid == 0 {
            return None;
        }
        native::read::<[u8; 16]>(guid).filter(|v| *v != [0; 16])
    }
    pub fn world(&self, server: usize) -> Option<usize> {
        let world = native::read::<usize>(server.checked_add(self.server_world)?)?;
        if world == 0 {
            return None;
        };
        let at = world.checked_add(self.entities)?;
        native::readable(at, 8).then_some(at)
    }
    /// `world` is the entity-world address, on its quiet game thread.
    /// Registry type metadata selects static template halves or dynamic row data.
    pub fn component(&self, world: usize, entity: u32, name: &str) -> Option<usize> {
        if entity == 0 || name.is_empty() {
            return None;
        }
        let registry = native::read::<usize>(world)?;
        if registry == 0 {
            return None;
        }
        let hash = type_hash(name);
        for map in self.maps {
            let at = registry.checked_add(map)?;
            if !native::readable(at, 24) {
                return None;
            }
            let index = unsafe { (self.type_index)(at as *const u8, &hash) };
            if index.is_null() {
                continue;
            }
            if !native::readable(index as usize, 2) {
                return None;
            }
            let number = native::read::<u16>(index as usize)? as usize;
            let count = native::read::<usize>(registry.checked_add(self.registry_count)?)?;
            if number >= count || count > 65536 {
                return None;
            }
            let records = native::read::<usize>(registry.checked_add(self.registry_records)?)?;
            if records == 0 {
                return None;
            }
            let record = records.checked_add(number.checked_mul(self.registry_stride)?)?;
            let info = native::read::<usize>(record.checked_add(self.record_static)?)?;
            if info != 0 && native::read::<u32>(info.checked_add(self.info_hash)?)? == hash {
                let data = unsafe { (self.read_static)(world as *const u8, index, entity) };
                return (!data.is_null() && native::readable(data as usize, 1))
                    .then_some(data as usize);
            }
            let mut out = [0usize; 2];
            unsafe { (self.read_component)(&mut out, world as *const u8, index, entity) };
            return (out[0] != 0 && native::readable(out[0], 1)).then_some(out[0]);
        }
        None
    }
    /// None means unknown/unreadable; callers must defer protected edits.
    pub fn players(&self, server: usize) -> Option<Vec<[f64; 3]>> {
        let world = self.world(server)?;
        let mut result = Vec::new();
        for i in 0..self.count {
            let slot = server
                .checked_add(self.slots)?
                .checked_add(i.checked_mul(self.stride)?)?;
            let handle = native::read::<u32>(slot)?;
            let entity = native::read::<u32>(slot.checked_add(self.entity)?)?;
            if handle == 0 || entity == 0 {
                continue;
            }
            // Include characters during loading/leaving as well as state 3.
            let _state = native::read::<u8>(slot.checked_add(self.state)?)?;
            let transform = self.component(world, entity, "keen::ecs::CurrentTransform")?;
            let raw = native::read::<[i64; 3]>(transform)?;
            result.push(raw.map(|v| v as f64 / 4294967296.0));
        }
        Some(result)
    }
}

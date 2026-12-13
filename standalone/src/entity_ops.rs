//! Native entity requests. Call only on the captured server thread after its step.
use crate::{
    native::{self, Image},
    reflection::Reflection,
    routes as r,
};
#[repr(C)]
struct Found {
    data: *mut u8,
    count: u64,
    capacity: u64,
    grow: usize,
}
type Query = unsafe extern "system" fn(*mut Found, *mut u8, u32) -> u8;
type Append = unsafe extern "system" fn(*mut u8, *mut u8, u8, u32, u32) -> *mut u8;
type Spawn = unsafe extern "system" fn(*mut u8, *mut u32, u32, *const u64) -> *mut u32;
type Time = unsafe extern "system" fn(*const u8) -> i64;
fn put(out: &mut [u8], at: usize, data: &[u8]) -> Result<(), String> {
    out.get_mut(at..at.checked_add(data.len()).ok_or("record overflow")?)
        .ok_or("field outside record")?
        .copy_from_slice(data);
    Ok(())
}
fn words(data: &[u8]) -> Vec<u64> {
    data.chunks(8)
        .map(|s| {
            let mut w = [0; 8];
            w[..s.len()].copy_from_slice(s);
            u64::from_le_bytes(w)
        })
        .collect()
}
pub struct Ops {
    query: Query,
    append: Append,
    spawn_fn: Spawn,
    time: Time,
    entry: usize,
    entry_transform: usize,
    buffers: usize,
    records: usize,
    add_kind: u8,
    remove_kind: u8,
    remove_size: usize,
    remove_hash: usize,
    set_hash: usize,
    set_size: usize,
    set_data: usize,
    request_size: usize,
    request_template: usize,
    initial: usize,
    initial_count: usize,
    component_size: usize,
    component_data: usize,
    component_bytes: usize,
    entities: usize,
    transform_hash: u32,
    transform_size: usize,
    orientation: usize,
    scale: usize,
    spawn_time_hash: u32,
    spawn_time_size: usize,
}
impl Ops {
    pub fn resolve(image: &Image, refl: &Reflection) -> Result<Self, String> {
        image.find(r::ECS_SPAWN_REQUESTER)?;
        image.find(r::ECS_SPAWN_COMPONENT_HASH)?; // current instruction shapes establish offset zero
        let o = Self {
            query: unsafe {
                core::mem::transmute::<usize, Query>(image.find(r::ECS_ENTITIES_WITH)?)
            },
            append: unsafe {
                core::mem::transmute::<usize, Append>(image.find(r::ECS_COMMAND_APPEND)?)
            },
            spawn_fn: unsafe {
                core::mem::transmute::<usize, Spawn>(image.find(r::ECS_SPAWN_REQUEST)?)
            },
            time: unsafe { core::mem::transmute::<usize, Time>(image.find(r::WORLD_TIME)?) },
            entry: 1usize
                .checked_shl(r::ECS_ENTITIES_ENTRY_SIZE_SHIFT.resolve(image.text)? as u32)
                .ok_or("query stride overflow")?,
            entry_transform: r::ECS_ENTITIES_ENTRY_TRANSFORM.resolve(image.text)?,
            buffers: r::ECS_COMMAND_BUFFERS.resolve(image.text)?,
            records: r::ECS_COMMAND_RECORDS.resolve(image.text)?,
            add_kind: u8::try_from(r::ECS_ADD_COMPONENTS.resolve(image.text)?)
                .map_err(|_| "invalid add kind")?,
            remove_kind: u8::try_from(r::ECS_REMOVE_COMPONENTS.resolve(image.text)?)
                .map_err(|_| "invalid remove kind")?,
            remove_size: r::ECS_REMOVE_COMPONENTS_SIZE.resolve(image.text)?,
            remove_hash: r::ECS_REMOVE_COMPONENTS_HASHES.resolve(image.text)?,
            set_hash: r::ECS_COMMAND_SET_HASH.resolve(image.text)?,
            set_size: r::ECS_COMMAND_SET_SIZE.resolve(image.text)?,
            set_data: r::ECS_COMMAND_SET_DATA.resolve(image.text)?,
            request_size: r::ECS_SPAWN_REQUEST_SIZE.resolve(image.text)?,
            request_template: r::ECS_SPAWN_TEMPLATE.resolve(image.text)?,
            initial: r::ECS_SPAWN_INITIAL.resolve(image.text)?,
            initial_count: r::ECS_SPAWN_INITIAL_COUNT.resolve(image.text)?,
            component_size: r::ECS_SPAWN_COMPONENT_SIZE.resolve(image.text)?,
            component_data: r::ECS_SPAWN_COMPONENT_DATA.resolve(image.text)?,
            component_bytes: r::ECS_SPAWN_COMPONENT_BYTES.resolve(image.text)?,
            entities: r::WORLD_ENTITIES.resolve(image.text)?,
            transform_hash: refl
                .type_hash("keen::ecs::CurrentTransform")
                .ok_or("CurrentTransform missing")?,
            transform_size: refl
                .type_size("keen::ecs::CurrentTransform")
                .ok_or("transform size missing")?,
            orientation: refl
                .field_offset("keen::ecs::CurrentTransform", "transform")
                .ok_or("transform missing")?
                + refl
                    .field_offset("keen::WorldTransform", "orientation")
                    .ok_or("orientation missing")?,
            scale: refl
                .field_offset("keen::ecs::CurrentTransform", "transform")
                .ok_or("transform missing")?
                + refl
                    .field_offset("keen::WorldTransform", "scale")
                    .ok_or("scale missing")?,
            spawn_time_hash: refl
                .type_hash("keen::ecs::SpawnTime")
                .ok_or("SpawnTime missing")?,
            spawn_time_size: refl
                .type_size("keen::ecs::SpawnTime")
                .ok_or("SpawnTime size missing")?,
        };
        if !(4..=4096).contains(&o.entry)
            || o.entry % 8 != 0
            || o.request_size > 1024
            || o.component_size > 1024
            || o.transform_size > 4096
            || o.spawn_time_size > 4096
            || o.remove_size > 4096
            || o.set_data > 4096
            || o.set_hash + 4 > o.set_data
            || o.set_size + 2 > o.set_data
            || o.remove_hash + 4 > o.remove_size
        {
            return Err("unsupported native record layout".into());
        }
        Ok(o)
    }
    fn rows(&self, world: usize, hash: u32) -> Result<(Vec<u64>, usize), String> {
        if !native::readable(world, 8) {
            return Err("world unavailable".into());
        }
        let mut capacity = 1024usize;
        loop {
            let mut data = vec![
                0u64;
                capacity
                    .checked_mul(self.entry)
                    .ok_or("query allocation overflow")?
                    / 8
            ];
            let mut out = Found {
                data: data.as_mut_ptr().cast(),
                count: 0,
                capacity: capacity as u64,
                grow: 0,
            };
            let complete = unsafe { (self.query)(&mut out, world as *mut u8, hash) };
            if out.count > capacity as u64 || out.data != data.as_mut_ptr().cast() {
                return Err("native query returned invalid array".into());
            }
            if complete != 0 {
                return Ok((data, out.count as usize));
            }
            if capacity >= 1 << 19 {
                return Err("entity query exceeds bounded capacity".into());
            }
            capacity = (capacity * 4).min(1 << 19);
        }
    }
    pub fn enumerate(&self, world: usize, hash: u32) -> Result<Vec<u32>, String> {
        let (data, count) = self.rows(world, hash)?;
        let bytes =
            unsafe { core::slice::from_raw_parts(data.as_ptr().cast::<u8>(), data.len() * 8) };
        Ok(bytes
            .chunks_exact(self.entry)
            .take(count)
            .map(|e| u32::from_le_bytes(e[..4].try_into().unwrap()))
            .filter(|e| *e != 0)
            .collect())
    }
    pub fn placements(&self, world: usize) -> Result<Vec<(u32, [i64; 3])>, String> {
        if self
            .entry_transform
            .checked_add(24)
            .is_none_or(|n| n > self.entry)
        {
            return Err("invalid returned transform layout".into());
        }
        let (data, count) = self.rows(world, self.transform_hash)?;
        let bytes =
            unsafe { core::slice::from_raw_parts(data.as_ptr().cast::<u8>(), data.len() * 8) };
        Ok(bytes
            .chunks_exact(self.entry)
            .take(count)
            .filter_map(|e| {
                let id = u32::from_le_bytes(e[..4].try_into().unwrap());
                let p = [0, 1, 2].map(|a| {
                    i64::from_le_bytes(
                        e[self.entry_transform + a * 8..self.entry_transform + a * 8 + 8]
                            .try_into()
                            .unwrap(),
                    )
                });
                (id != 0).then_some((id, p))
            })
            .collect())
    }
    fn buffer(&self, world: usize) -> Result<usize, String> {
        let b = native::read::<usize>(world.checked_add(self.buffers).ok_or("buffer overflow")?)
            .filter(|&p| p != 0)
            .ok_or("command buffer unavailable")?;
        if !native::readable(b, self.records + 24) {
            return Err("command buffer unreadable".into());
        }
        Ok(b)
    }
    fn command(&self, world: usize, entity: u32, kind: u8, size: usize) -> Result<*mut u8, String> {
        if entity == 0 || size > 32767 {
            return Err("invalid entity command".into());
        }
        let b = self.buffer(world)?;
        let p = unsafe {
            (self.append)(
                b as *mut u8,
                (b + self.records) as *mut u8,
                kind,
                size as u32,
                entity,
            )
        };
        if p.is_null() {
            return Err("engine refused command".into());
        }
        if !native::readable(p as usize, size) {
            return Err("engine command unreadable".into());
        }
        Ok(p)
    }
    pub fn add(&self, world: usize, entity: u32, hash: u32, data: &[u8]) -> Result<(), String> {
        let component = u16::try_from(data.len()).map_err(|_| "component too large")?;
        let size = self
            .set_data
            .checked_add(data.len())
            .ok_or("command overflow")?;
        let command = self.command(world, entity, self.add_kind, size)?;
        unsafe {
            core::ptr::write_unaligned(command.add(self.set_hash).cast::<u32>(), hash);
            core::ptr::write_unaligned(command.add(self.set_size).cast::<u16>(), component);
            core::ptr::copy_nonoverlapping(data.as_ptr(), command.add(self.set_data), data.len());
        }
        Ok(())
    }
    pub fn remove(&self, world: usize, entity: u32, hash: u32) -> Result<(), String> {
        let p = self.command(world, entity, self.remove_kind, self.remove_size)?;
        unsafe { core::ptr::write_unaligned(p.add(self.remove_hash).cast::<u32>(), hash) };
        Ok(())
    }
    pub fn spawn_with(
        &self,
        world: usize,
        template: [u8; 16],
        position: [f64; 3],
        orientation: [f32; 4],
        extra: Vec<(u32, Vec<u8>)>,
    ) -> Result<u32, String> {
        if extra.len() > 32
            || extra.iter().any(|(hash, data)| {
                *hash == 0
                    || *hash == self.transform_hash
                    || *hash == self.spawn_time_hash
                    || data.len() > 16384
            })
        {
            return Err("invalid initial components".into());
        }
        if template == [0; 16] || !orientation.iter().all(|v| v.is_finite()) {
            return Err("invalid spawn".into());
        }
        let mut transform = vec![0; self.transform_size];
        for (i, v) in position.into_iter().enumerate() {
            let scaled = v * 4294967296.0;
            if !scaled.is_finite() || scaled < i64::MIN as f64 || scaled >= 9223372036854775808.0 {
                return Err("spawn position outside fixed range".into());
            }
            put(&mut transform, i * 8, &(scaled as i64).to_le_bytes())?;
        }
        for (i, v) in orientation.into_iter().enumerate() {
            put(&mut transform, self.orientation + i * 4, &v.to_le_bytes())?;
        }
        for i in 0..3 {
            put(&mut transform, self.scale + i * 4, &1f32.to_le_bytes())?;
        }
        let world_base = world
            .checked_sub(self.entities)
            .ok_or("invalid entity world")?;
        if !native::readable(world_base, 8) {
            return Err("world unavailable".into());
        }
        let now = unsafe { (self.time)(world_base as *const u8) };
        let mut time = vec![0; self.spawn_time_size];
        put(&mut time, 0, &now.to_le_bytes())?;
        let mut components = vec![
            (self.transform_hash, transform),
            (self.spawn_time_hash, time),
        ];
        components.extend(extra);
        let mut starts = vec![0; self.component_size * components.len()];
        for (i, (hash, data)) in components.iter().enumerate() {
            let entry = &mut starts[i * self.component_size..(i + 1) * self.component_size];
            put(entry, 0, &hash.to_le_bytes())?;
            put(
                entry,
                self.component_data,
                &(data.as_ptr() as u64).to_le_bytes(),
            )?;
            put(
                entry,
                self.component_bytes,
                &(data.len() as u64).to_le_bytes(),
            )?;
        }
        let starts = words(&starts);
        let mut request = vec![0; self.request_size];
        put(&mut request, 0, &0u32.to_le_bytes())?;
        put(&mut request, self.request_template, &template)?;
        put(
            &mut request,
            self.initial,
            &(starts.as_ptr() as u64).to_le_bytes(),
        )?;
        put(
            &mut request,
            self.initial_count,
            &(components.len() as u64).to_le_bytes(),
        )?;
        let request = words(&request);
        let buffer = self.buffer(world)?;
        let mut entity = 0;
        unsafe { (self.spawn_fn)(buffer as *mut u8, &mut entity, 0, request.as_ptr()) };
        if entity == 0 {
            return Err("engine refused spawn".into());
        }
        Ok(entity)
    }
}

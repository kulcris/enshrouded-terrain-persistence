//! In-place chest refill requests; callers must confirm their effect on a later tick.
use crate::{content::Catalog, ecs::Ecs, entity_ops::Ops, native, reflection::Reflection};
use std::collections::BTreeSet;
const TYPES: [&str; 5] = [
    "keen::ecs::DefaultInventory",
    "keen::ecs::InventorySetup",
    "keen::ecs::InventorySetupInit",
    "keen::ecs::InventoryEmptyState",
    "keen::ecs::InteractionOfferRuntime",
];
struct Component {
    name: &'static str,
    hash: u32,
    size: usize,
}
pub struct Reset {
    components: Vec<Component>,
    template_components: usize,
    inventory_size: usize,
    slots: usize,
    slot_count: usize,
    stack_size: usize,
    id: usize,
    data: usize,
    links: usize,
    link_count: usize,
    setup_size: usize,
    child: usize,
    lock_empty: usize,
    loot_version: Option<(u32, usize, usize)>,
}
fn offset(r: &Reflection, t: &str, f: &str) -> Result<usize, String> {
    r.field_offset(t, f)
        .ok_or_else(|| format!("missing {t}.{f}"))
}
fn size(r: &Reflection, t: &str) -> Result<usize, String> {
    r.type_size(t).ok_or_else(|| format!("missing size {t}"))
}
fn array(name: &str) -> Option<(&str, usize)> {
    let s = name.strip_prefix("keen::StaticArray<")?.strip_suffix('>')?;
    let (ty, n) = s.rsplit_once(',')?;
    Some((ty.trim(), n.trim().parse().ok()?))
}
/// Only explicitly scalar leaves and recursively reflected fixed records qualify.
fn fixed(r: &Reflection, name: &str, depth: usize) -> Result<usize, String> {
    if depth > 24 {
        return Err("fixed component nesting too deep".into());
    }
    if let Some((ty, n)) = array(name) {
        if n > 4096 {
            return Err("static array too large".into());
        }
        return fixed(r, ty, depth + 1)?
            .checked_mul(n)
            .ok_or("array overflow".into());
    }
    let leaf = match name {
        "keen::bool"
        | "keen::uint8"
        | "keen::int8"
        | "keen::InventoryCategory"
        | "keen::ecs::InventorySetupMask"
        | "keen::ecs::Component"
        | "keen::ecs::InventorySetupInit" => Some(1),
        "keen::uint16" | "keen::int16" => Some(2),
        "keen::uint32"
        | "keen::int32"
        | "keen::float32"
        | "keen::ecs::EntityId"
        | "keen::actor::SequenceResourceId"
        | "keen::LocaTagId" => Some(4),
        "keen::uint64"
        | "keen::int64"
        | "keen::float64"
        | "keen::Time"
        | "keen::InventorySlotId" => Some(8),
        "keen::Guid" | "keen::ecs::DefaultInventoryReference" => Some(16),
        _ => None,
    };
    if let Some(n) = leaf {
        if r.type_size(name).is_some_and(|s| s != n) {
            return Err(format!("scalar size changed {name}"));
        }
        return Ok(n);
    }
    if name.contains('*') || name.contains('&') || name.contains('<') {
        return Err(format!("non-fixed type {name}"));
    }
    let t = r
        .type_info(name)
        .ok_or_else(|| format!("unknown fixed type {name}"))?;
    if t.size > 16384 {
        return Err("oversized fixed component".into());
    }
    if t.fields.is_empty() && t.size != 0 {
        return Err(format!("unverified opaque type {name}"));
    }
    if let Some(base) = &t.base {
        if fixed(r, base, depth + 1)? > t.size {
            return Err("base exceeds record".into());
        }
    }
    for f in &t.fields {
        let n = fixed(
            r,
            f.type_name.as_deref().ok_or("unknown field type")?,
            depth + 1,
        )?;
        if f.offset.checked_add(n).is_none_or(|e| e > t.size) {
            return Err("field exceeds fixed record".into());
        }
    }
    Ok(t.size)
}
fn array_field(r: &Reflection, t: &str, f: &str, expected: &str) -> Result<(usize, usize), String> {
    let field = r
        .members(t)
        .and_then(|m| m.iter().find(|v| v.name == f))
        .ok_or_else(|| format!("missing {t}.{f}"))?;
    let (ty, n) = array(
        field
            .type_name
            .as_deref()
            .ok_or("array field type missing")?,
    )
    .ok_or("expected fixed array")?;
    if ty != expected || n > 4096 {
        return Err("unexpected fixed array element type/count".into());
    }
    Ok((field.offset, n))
}
fn word(b: &[u8], at: usize) -> Result<u32, String> {
    Ok(u32::from_le_bytes(
        b.get(at..at.checked_add(4).ok_or("offset overflow")?)
            .ok_or("blob word out of range")?
            .try_into()
            .unwrap(),
    ))
}
fn read_u32(at: usize) -> Result<u32, String> {
    native::read::<u32>(at).ok_or("unreadable inventory field".into())
}
fn read_bytes(at: usize, len: usize) -> Option<Vec<u8>> {
    native::readable(at, len)
        .then(|| unsafe { core::slice::from_raw_parts(at as *const u8, len).to_vec() })
}
impl Reset {
    pub fn resolve(r: &Reflection) -> Result<Self, String> {
        let mut components = Vec::new();
        for name in TYPES {
            components.push(Component {
                name,
                hash: r.type_hash(name).ok_or_else(|| format!("missing {name}"))?,
                size: fixed(r, name, 0)?,
            });
        }
        let (slots, slot_count) =
            array_field(r, "keen::ecs::Inventory", "slots", "keen::ItemStack")?;
        let (links, link_count) = array_field(
            r,
            "keen::ecs::InventorySetup",
            "linksEntities",
            "keen::ecs::EntityId",
        )?;
        let loot_version = r.type_hash("keen::ecs::RandomLootContainer").and_then(|h| {
            Some((
                h,
                offset(r, "keen::ecs::RandomLootContainer", "spawnedLootVersion").ok()?,
                size(r, "keen::ecs::RandomLootContainer").ok()?,
            ))
        });
        let o = Self {
            components,
            template_components: offset(r, "keen::ecs::TemplateResource", "components")?,
            inventory_size: size(r, "keen::ecs::Inventory")?,
            slots,
            slot_count,
            stack_size: size(r, "keen::ItemStack")?,
            id: offset(r, "keen::ItemStack", "id")?,
            data: offset(r, "keen::ItemStack", "data")?,
            links,
            link_count,
            setup_size: size(r, "keen::ecs::InventorySetup")?,
            child: offset(r, "keen::ecs::RandomLootEntitySpawner", "spawnedEntityId")?,
            lock_empty: offset(r, "keen::ecs::RandomLootLock", "isEmpty")?,
            loot_version,
        };
        if o.stack_size > 1024
            || o.id + 4 > o.stack_size
            || o.data + 8 > o.stack_size
            || o.slots
                .checked_add(
                    o.slot_count
                        .checked_mul(o.stack_size)
                        .ok_or("slot overflow")?,
                )
                .is_none_or(|v| v > o.inventory_size)
            || o.links + o.link_count * 4 > o.setup_size
        {
            return Err("unsupported inventory layout".into());
        }
        Ok(o)
    }
    /// Inspect every reachable inventory without changing item state. An absent
    /// inventory is accepted only for a natively marked spent loot container.
    pub fn inventory_empty(&self, ecs: &Ecs, world: usize, root: u32) -> Result<bool, String> {
        if root == 0 {
            return Err("invalid inventory root".into());
        }
        let spent = match ecs.component(world, root, "keen::ecs::RandomLootLock") {
            Some(p) => match native::read::<u8>(
                p.checked_add(self.lock_empty).ok_or("loot lock overflow")?,
            ) {
                Some(0) => false,
                Some(1) => true,
                _ => return Err("loot lock empty flag unreadable or invalid".into()),
            },
            None => false,
        };
        let mut seen = BTreeSet::new();
        let mut pending = vec![root];
        let mut inventories = 0;
        while let Some(entity) = pending.pop() {
            if !seen.insert(entity) {
                continue;
            }
            if seen.len() > 256 {
                return Err("linked inventory graph too large".into());
            }
            let mut observed = false;
            if let Some(p) = ecs.component(world, entity, "keen::ecs::Inventory") {
                observed = true;
                inventories += 1;
                if !native::readable(p, self.inventory_size) {
                    return Err("inventory unreadable".into());
                }
                for i in 0..self.slot_count {
                    let at = p + self.slots + i * self.stack_size;
                    if read_bytes(at, self.stack_size).is_none_or(|b| b.iter().any(|v| *v != 0)) {
                        return Ok(false);
                    }
                }
            }
            if let Some(p) = ecs.component(world, entity, "keen::ecs::InventorySetup") {
                observed = true;
                if !native::readable(p, self.setup_size) {
                    return Err("inventory links unreadable".into());
                }
                for i in 0..self.link_count {
                    let id = read_u32(p + self.links + i * 4)?;
                    if id != 0 {
                        pending.push(id);
                    }
                }
            }
            if let Some(p) = ecs.component(world, entity, "keen::ecs::RandomLootEntitySpawner") {
                observed = true;
                let child = read_u32(p.checked_add(self.child).ok_or("child address overflow")?)?;
                if child != 0 {
                    pending.push(child);
                }
            }
            if !observed && !(entity == root && spent) {
                return Err("linked inventory entity unavailable".into());
            }
        }
        if inventories == 0 && !spent {
            return Err("no readable inventory or native spent marker found".into());
        }
        Ok(true)
    }
    /// True means commands queued, never that loot actually appeared.
    pub fn reset(
        &self,
        ecs: &Ecs,
        ops: &Ops,
        world: usize,
        entity: u32,
        guid: [u8; 16],
        catalog: &Catalog,
    ) -> Result<bool, String> {
        if entity == 0 {
            return Err("invalid chest entity".into());
        }
        for excluded in [
            "keen::ecs::UsedItem",
            "keen::ecs::PlayerInput",
            "keen::ecs::ActiveNpcState",
            "keen::ecs::Animal",
            "keen::ecs::LifeTime",
        ] {
            if ecs.component(world, entity, excluded).is_some() {
                return Err("player storage, corpse or transient entity excluded".into());
            }
        }
        let template = catalog.template(guid).ok_or("chest template unavailable")?;
        if !template.name.starts_with("LootChest_") {
            return Err("not a world chest template".into());
        }
        let raw = &template.raw;
        let at = self.template_components;
        let start = at
            .checked_add(word(raw, at)? as usize)
            .ok_or("component array overflow")?;
        let count = word(raw, at + 4)? as usize;
        if count > 4096
            || start
                .checked_add(count.checked_mul(12).ok_or("component count overflow")?)
                .is_none_or(|v| v > raw.len())
        {
            return Err("invalid template component array".into());
        }
        let mut prepared = Vec::new();
        let mut hashes = BTreeSet::new();
        for i in 0..count {
            let at = start + i * 12;
            let hash = word(raw, at)?;
            let Some(c) = self.components.iter().find(|c| c.hash == hash) else {
                continue;
            };
            if !hashes.insert(hash) {
                return Err("duplicate template component".into());
            }
            let begin = (at + 4)
                .checked_add(word(raw, at + 4)? as usize)
                .ok_or("component data overflow")?;
            let len = word(raw, at + 8)? as usize;
            if len != c.size {
                return Err(format!("serialized/native size mismatch {}", c.name));
            }
            let data = raw
                .get(begin..begin.checked_add(len).ok_or("component end overflow")?)
                .ok_or("template component outside blob")?;
            prepared.push((c, data.to_vec()));
        }
        for required in [
            "keen::ecs::InventorySetup",
            "keen::ecs::InventorySetupInit",
            "keen::ecs::InteractionOfferRuntime",
        ] {
            if !prepared.iter().any(|(c, _)| c.name == required) {
                return Err(format!("missing chest reset component {required}"));
            }
        }
        if !self.inventory_empty(ecs, world, entity)? {
            return Ok(false);
        }
        // All parsing, eligibility and item checks complete before the first request.
        for name in [
            "keen::ecs::RandomLootInventory",
            "keen::ecs::RandomLootLock",
        ] {
            if ecs.component(world, entity, name).is_some() {
                ops.remove(world, entity, crate::ecs::type_hash(name))?;
            }
        }
        if let Some((hash, version, size)) = self.loot_version {
            if let Some(p) = ecs.component(world, entity, "keen::ecs::RandomLootContainer") {
                let mut data = read_bytes(p, size).ok_or("loot container unreadable")?;
                if version + 4 > size {
                    return Err("loot version outside container".into());
                }
                data[version..version + 4].fill(0);
                ops.remove(world, entity, hash)?;
                ops.add(world, entity, hash, &data)?;
            }
        }
        for (c, data) in prepared {
            if ecs.component(world, entity, c.name).is_some() {
                ops.remove(world, entity, c.hash)?;
            }
            ops.add(world, entity, c.hash, &data)?;
        }
        Ok(true)
    }
}
#[cfg(test)]
mod tests {
    #[test]
    fn fixed_array_parser_handles_nested_type_names() {
        assert_eq!(
            super::array("keen::StaticArray<keen::ItemStack,8>"),
            Some(("keen::ItemStack", 8))
        );
        assert!(super::array("keen::BlobArray<keen::ItemStack>").is_none());
    }
    #[test]
    fn blob_words_reject_truncation() {
        assert!(super::word(&[0; 3], 0).is_err());
        assert!(super::word(&[0; 4], usize::MAX).is_err());
    }
}

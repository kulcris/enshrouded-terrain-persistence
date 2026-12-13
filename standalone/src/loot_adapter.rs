//! Narrow native world-loot adapter. All mutation requests stay on the server thread.
use crate::{
    chest_reset::Reset,
    content::Catalog,
    ecs::Ecs,
    entity_ops::Ops,
    game_events::Events,
    native::{self, Image},
    reflection::Reflection,
    world_loot::{Depletion, Key, NativeWorld, Origin, Record, State},
};
use std::{
    collections::BTreeMap,
    io,
    sync::{Arc, Mutex},
};
pub struct Loot {
    pub events: Events,
    pub ops: Ops,
    reset: Reset,
    claims: crate::claims::Claims,
    fields: BTreeMap<(&'static str, &'static str), usize>,
    reflection: Reflection,
    catalog: Catalog,
    pending: Mutex<BTreeMap<Key, (u32, u64)>>,
    templates: Mutex<BTreeMap<[u8; 16], Arc<crate::content::Template>>>,
}
pub struct Adapter<'a> {
    pub loot: &'a Loot,
    pub ecs: &'a Ecs,
    pub world: usize,
    pub server: usize,
    pub players: Vec<[f64; 3]>,
    pub entities: Vec<u32>,
    pub complete: bool,
    index: crate::spatial::Spatial,
}
fn error(s: impl Into<String>) -> io::Error {
    io::Error::other(s.into())
}
const PREFIX: &str = "keen::ecs::";
impl Loot {
    pub fn resolve(
        image: &Image,
        reflection: Reflection,
        mut catalog: Catalog,
    ) -> Result<Self, String> {
        catalog.set_template_name_offset(
            reflection
                .field_offset("keen::ecs::TemplateResource", "name")
                .ok_or("template name missing")?,
        );
        let events = Events::resolve(image, &reflection)?;
        let ops = Ops::resolve(image, &reflection)?;
        let reset = Reset::resolve(&reflection)?;
        let claims = crate::claims::Claims::resolve(image, &reflection)?;
        let mut fields = BTreeMap::new();
        for (ty, field) in [
            ("CurrentTransform", "transform"),
            ("WorldTransform", "orientation"),
            ("AreaLootOverride", "exclude"),
            ("RandomLootLock", "isEmpty"),
            ("InventoryEmptyState", "isEmpty"),
            ("RandomLootEntitySpawner", "spawnedEntityId"),
            ("DefaultInventory", "defaultInventory"),
        ] {
            let full = if ty == "WorldTransform" {
                format!("keen::{ty}")
            } else {
                format!("{PREFIX}{ty}")
            };
            fields.insert(
                (ty, field),
                reflection
                    .field_offset(&full, field)
                    .ok_or_else(|| format!("missing native loot field {full}.{field}"))?,
            );
        }
        Ok(Self {
            events,
            ops,
            reset,
            claims,
            fields,
            reflection,
            catalog,
            pending: Mutex::new(BTreeMap::new()),
            templates: Mutex::new(BTreeMap::new()),
        })
    }
    fn field(&self, ty: &'static str, field: &'static str) -> usize {
        self.fields[&(ty, field)]
    }
    fn template(&self, guid: [u8; 16]) -> Option<Arc<crate::content::Template>> {
        if let Some(found) = self.templates.lock().ok()?.get(&guid).cloned() {
            return Some(found);
        }
        let template = Arc::new(self.catalog.template(guid)?);
        let mut cache = self.templates.lock().ok()?;
        if cache.len() >= 4096 {
            cache.pop_first();
        }
        cache.insert(guid, template.clone());
        Some(template)
    }
    fn component(&self, ecs: &Ecs, world: usize, entity: u32, ty: &str) -> Option<usize> {
        ecs.component(world, entity, &format!("{PREFIX}{ty}"))
    }
    fn template_has(&self, raw: &[u8], name: &str) -> bool {
        let Some(at) = self
            .reflection
            .field_offset("keen::ecs::TemplateResource", "components")
        else {
            return false;
        };
        let word = |at: usize| {
            raw.get(at..at.checked_add(4)?)
                .map(|b| u32::from_le_bytes(b.try_into().unwrap()) as usize)
        };
        let Some(start) = word(at).and_then(|v| at.checked_add(v)) else {
            return false;
        };
        let Some(count) = word(at + 4).filter(|n| *n <= 4096) else {
            return false;
        };
        let hash = crate::ecs::type_hash(name) as usize;
        (0..count).any(|i| word(start + i * 12) == Some(hash))
    }
    fn pickup_initial(&self, r: &Record) -> Result<Vec<(u32, Vec<u8>)>, String> {
        let tag = self
            .reflection
            .type_info("keen::ecs::DoNotSave")
            .ok_or("DoNotSave type missing")?;
        if tag.size > 1 {
            return Err("unsupported DoNotSave layout".into());
        }
        let mut extra = vec![(tag.hash, vec![0; tag.size])];
        if r.fill_table != [0; 16] {
            let default = self
                .reflection
                .type_info("keen::ecs::DefaultInventory")
                .ok_or("DefaultInventory missing")?;
            let field = self.field("DefaultInventory", "defaultInventory");
            let applied = self
                .reflection
                .field_offset("keen::ecs::DefaultInventory", "applied")
                .ok_or("DefaultInventory.applied missing")?;
            if field.checked_add(16).is_none_or(|end| end > default.size) || applied >= default.size
            {
                return Err("invalid pickup inventory layout".into());
            }
            let mut data = vec![0; default.size];
            data[field..field + 16].copy_from_slice(&r.fill_table);
            data[applied] = 0;
            extra.push((default.hash, data));
        }
        Ok(extra)
    }
    fn position(&self, ecs: &Ecs, world: usize, entity: u32) -> Option<[i64; 3]> {
        native::read(
            self.component(ecs, world, entity, "CurrentTransform")?
                + self.field("CurrentTransform", "transform"),
        )
    }
    fn excluded(&self, ecs: &Ecs, world: usize, entity: u32) -> bool {
        [
            "UsedItem",
            "LifeTime",
            "PlayerInput",
            "ActiveNpcState",
            "Animal",
            "PlayerDropped",
            "Corpse",
        ]
        .iter()
        .any(|ty| self.component(ecs, world, entity, ty).is_some())
            || self
                .component(ecs, world, entity, "AreaLootOverride")
                .and_then(|p| native::read::<u8>(p + self.field("AreaLootOverride", "exclude")))
                == Some(1)
    }
    fn kind(&self, template: [u8; 16]) -> Option<u8> {
        let template = self.template(template)?;
        let name = &template.name;
        if name.starts_with("LootPickup_Gravity_")
            || name.split('_').any(|p| p.eq_ignore_ascii_case("quest"))
        {
            return None;
        }
        if name.starts_with("LootChest_") {
            Some(1)
        } else if name.starts_with("LootPickup_")
            || self.template_has(&template.raw, "keen::ecs::MiningNode")
            || self.template_has(&template.raw, "keen::ecs::ResourceNodePickupDrops")
            || (self.template_has(&template.raw, "keen::ecs::PickupItem")
                && self.template_has(&template.raw, "keen::ecs::DefaultInventory"))
        {
            Some(2)
        } else {
            None
        }
    }
    pub fn record(&self, ecs: &Ecs, world: usize, entity: u32) -> Option<Record> {
        if entity == 0 || self.excluded(ecs, world, entity) {
            return None;
        }
        let template = ecs.template(world, entity)?;
        let kind = self.kind(template)?;
        // Fixed scene-authored inventory pickup defaults distinguish placed loot
        // from transient stacks thrown by players or by object breakage.
        if kind == 2
            && self
                .component(ecs, world, entity, "DefaultInventory")
                .is_none()
            && self.component(ecs, world, entity, "MiningNode").is_none()
            && self
                .component(ecs, world, entity, "ResourceNodePickupDrops")
                .is_none()
        {
            return None;
        }
        let position = self.position(ecs, world, entity)?;
        let transform = self.component(ecs, world, entity, "CurrentTransform")?;
        let orientation = native::read::<[f32; 4]>(
            transform
                + self.field("CurrentTransform", "transform")
                + self.field("WorldTransform", "orientation"),
        )?;
        if !orientation.iter().all(|v| v.is_finite()) {
            return None;
        }
        let fill_table = self
            .component(ecs, world, entity, "DefaultInventory")
            .and_then(|p| {
                native::read::<[u8; 16]>(p + self.field("DefaultInventory", "defaultInventory"))
            })
            .unwrap_or([0; 16]);
        Some(Record {
            key: Key {
                kind,
                template,
                position,
            },
            due: 0,
            orientation,
            fill_table,
        })
    }
    pub fn spent(&self, ecs: &Ecs, world: usize, entity: u32) -> bool {
        if self.excluded(ecs, world, entity) {
            return false;
        }
        let native_empty = self
            .component(ecs, world, entity, "RandomLootLock")
            .and_then(|p| native::read::<u8>(p + self.field("RandomLootLock", "isEmpty")));
        if native_empty != Some(1) {
            return false;
        }
        self.reset.inventory_empty(ecs, world, entity) == Ok(true)
    }
    pub fn sources(
        &self,
        ecs: &Ecs,
        world: usize,
        events: Vec<(u32, Vec<u8>)>,
    ) -> Vec<(Record, u32, bool, bool)> {
        let mut out = Vec::new();
        for (hash, data) in events {
            let (name, field, confirmed) =
                if hash == self.events.hash("keen::ecs::PickupEvent").unwrap_or(0) {
                    ("keen::ecs::PickupEvent", "pickedUpFromEntityId", true)
                } else if hash
                    == self
                        .events
                        .hash("keen::ecs::AcceptOfferedInteractionEvent")
                        .unwrap_or(0)
                {
                    (
                        "keen::ecs::AcceptOfferedInteractionEvent",
                        "hostEntityId",
                        false,
                    )
                } else if hash
                    == self
                        .events
                        .hash("keen::ecs::LootInteractionEvent")
                        .unwrap_or(0)
                {
                    ("keen::ecs::LootInteractionEvent", "hostEntityId", false)
                } else if hash == self.events.hash("keen::ecs::EntityDiedEvent").unwrap_or(0) {
                    ("keen::ecs::EntityDiedEvent", "deadEntityId", true)
                } else {
                    continue;
                };
            let Some(at) = self.events.field_offset(name, field) else {
                continue;
            };
            if name == "keen::ecs::PickupEvent" {
                let count = self
                    .events
                    .field_offset(name, "itemCount")
                    .and_then(|at| data.get(at..at + 4))
                    .map(|b| u32::from_le_bytes(b.try_into().unwrap()));
                if !count.is_some_and(|n| n > 0) {
                    continue;
                }
            }
            let Some(raw) = data.get(at..at + 4) else {
                continue;
            };
            let mut entity = u32::from_le_bytes(raw.try_into().unwrap());
            if entity == 0 {
                continue;
            }
            // Random loot spawners can put the pickup inventory on a linked child.
            if let Ok(parents) = self.ops.enumerate(
                world,
                crate::ecs::type_hash("keen::ecs::RandomLootEntitySpawner"),
            ) {
                for p in parents {
                    if self
                        .component(ecs, world, p, "RandomLootEntitySpawner")
                        .and_then(|p| {
                            native::read::<u32>(
                                p + self.field("RandomLootEntitySpawner", "spawnedEntityId"),
                            )
                        })
                        == Some(entity)
                    {
                        entity = p;
                        break;
                    }
                }
            }
            if let Some(record) = self.record(ecs, world, entity) {
                if name == "keen::ecs::EntityDiedEvent" && record.key.kind == 1 {
                    continue;
                }
                if confirmed {
                    if let Ok(mut pending) = self.pending.lock() {
                        if pending
                            .get(&record.key)
                            .is_some_and(|(id, _)| *id == entity)
                        {
                            pending.remove(&record.key);
                        }
                    }
                }
                // Chest item transfers are real collections, but the timer
                // starts only after the chest and all linked inventories empty.
                out.push((
                    record.clone(),
                    entity,
                    confirmed && record.key.kind == 2,
                    confirmed,
                ));
            }
        }
        out
    }
}
impl<'a> Adapter<'a> {
    pub fn new(
        loot: &'a Loot,
        ecs: &'a Ecs,
        world: usize,
        server: usize,
        players: Vec<[f64; 3]>,
    ) -> Self {
        let snapshot = loot.ops.placements(world);
        let mut complete = snapshot.is_ok();
        let places = snapshot.unwrap_or_default();
        // Validate the native bulk layout against a few ordinary component
        // reads, instead of performing those reads for every loaded entity.
        if places
            .iter()
            .take(3)
            .any(|(e, p)| loot.position(ecs, world, *e) != Some(*p))
        {
            complete = false;
            crate::engine::log("World loot deferred: bulk position layout did not validate");
        }
        Self {
            loot,
            ecs,
            world,
            server,
            players,
            entities: places.iter().map(|(id, _)| *id).collect(),
            complete,
            index: crate::spatial::Spatial::new(places),
        }
    }
    pub fn capture(
        loot: &'a Loot,
        ecs: &'a Ecs,
        world: usize,
        server: usize,
        players: Vec<[f64; 3]>,
    ) -> Self {
        Self {
            loot,
            ecs,
            world,
            server,
            players,
            entities: Vec::new(),
            complete: false,
            index: crate::spatial::Spatial::default(),
        }
    }
    pub fn matching(&self, record: &Record) -> Option<u32> {
        self.index
            .nearby(record.key.position)
            .into_iter()
            .find(|&e| self.ecs.template(self.world, e) == Some(record.key.template))
    }
    pub fn depletion(&self, record: Record) -> Depletion {
        let claimed = record.key.kind == 2
            && self.loot.claims.contains(
                self.ecs,
                &self.loot.ops,
                self.server,
                self.world,
                record.key.position.map(|v| v as f64 / 4294967296.0),
            ) != Some(false);
        Depletion {
            record,
            origin: Origin::ScenePlaced,
            claimed,
            player_storage_or_corpse: false,
            fresh_collection: false,
        }
    }
}
impl NativeWorld for Adapter<'_> {
    fn eligible(&self, r: &Record) -> bool {
        self.loot.kind(r.key.template) == Some(r.key.kind)
    }
    fn ready(&self, r: &Record) -> bool {
        if !self.complete {
            return false;
        }
        let at = r.key.position.map(|v| v as f64 / 4294967296.0);
        if r.key.kind == 2
            && self
                .loot
                .claims
                .contains(self.ecs, &self.loot.ops, self.server, self.world, at)
                != Some(false)
        {
            return false;
        }
        self.players
            .iter()
            .any(|p| p.iter().zip(at).map(|(a, b)| (a - b).powi(2)).sum::<f64>() <= 32.0 * 32.0)
            && crate::engine::loot_area_ready(at)
    }
    fn state(&self, r: &Record) -> io::Result<State> {
        if !self.ready(r) {
            return Ok(State::Unknown);
        }
        if let Some(entity) = self.matching(r) {
            if self.loot.excluded(self.ecs, self.world, entity) {
                return Ok(State::Unknown);
            }
            self.loot
                .pending
                .lock()
                .map_err(|_| error("loot pending lock poisoned"))?
                .remove(&r.key);
            if r.key.kind == 1 && self.loot.spent(self.ecs, self.world, entity) {
                return Ok(State::EmptyChest);
            }
            return Ok(State::Present);
        }
        if self
            .loot
            .pending
            .lock()
            .map_err(|_| error("loot pending lock poisoned"))?
            .contains_key(&r.key)
        {
            return Ok(State::Unknown);
        }
        if self.index.nearby(r.key.position).into_iter().any(|e| {
            self.loot
                .component(self.ecs, self.world, e, "UsedItem")
                .is_some()
        }) {
            return Ok(State::Unknown);
        }
        if r.key.kind == 1 {
            Ok(State::Unknown)
        } else {
            Ok(State::Missing)
        }
    }
    fn refill_chest(&mut self, r: &Record) -> io::Result<bool> {
        let Some(entity) = self.matching(r) else {
            return Ok(false);
        };
        if !self.loot.spent(self.ecs, self.world, entity) {
            return Ok(false);
        }
        self.loot
            .reset
            .reset(
                self.ecs,
                &self.loot.ops,
                self.world,
                entity,
                r.key.template,
                &self.loot.catalog,
            )
            .map_err(error)?;
        // Completion is checked from the native state on the next timer pass.
        Ok(false)
    }
    fn restore_pickup(&mut self, r: &Record) -> io::Result<bool> {
        if self.matching(r).is_some() {
            return Ok(false);
        }
        let mut pending = self
            .loot
            .pending
            .lock()
            .map_err(|_| error("loot pending lock poisoned"))?;
        if pending.contains_key(&r.key) {
            return Ok(false);
        }
        let entity = self
            .loot
            .ops
            .spawn_with(
                self.world,
                r.key.template,
                r.key.position.map(|v| v as f64 / 4294967296.0),
                r.orientation,
                self.loot.pickup_initial(r).map_err(error)?,
            )
            .map_err(error)?;
        pending.insert(r.key, (entity, crate::ores::now()));
        Ok(false)
    }
}

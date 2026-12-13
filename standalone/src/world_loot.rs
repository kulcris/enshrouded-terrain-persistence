//! Durable world-loot timers. Native access is supplied by the dedicated-server
//! adapter; this module contains no loader SDK or guessed memory offsets.
#[path = "storage/loot_store.rs"]
pub mod loot_store;
use crate::{settings::Settings, store::Store};
pub use loot_store::{Key, Record};
use std::{collections::BTreeMap, io};

/// The adapter must prove origin, not infer it from an item's name or a missing
/// entity. ScenePlaced includes every supported world-placed pickup template.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Origin {
    ScenePlaced,
    PlayerPlaced,
    PlayerDrop,
    GeneratedDrop,
    Unknown,
}

/// Capture before a confirmed collection/harvest destroys the source entity.
/// For chests, emit only after native empty state AND linked inventory agree.
pub struct Depletion {
    pub record: Record,
    pub origin: Origin,
    pub claimed: bool,
    pub player_storage_or_corpse: bool,
    /// A real pickup/harvest, rather than another observation of an empty chest.
    pub fresh_collection: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum State {
    /// Loaded, searched completely, and absent. Never use for unloaded pages.
    Missing,
    /// Matching placed object already exists (including natural regrowth).
    Present,
    /// Matching original scene chest is empty; its inventories were checked.
    EmptyChest,
    /// Unloaded, ambiguous, player object occupies the spot, or unknown.
    Unknown,
}

/// All methods run on the server thread between simulation steps. An adapter
/// must fail closed if any required symbol, type layout or source is unknown.
pub trait NativeWorld {
    /// Validates a persisted template/position against scene-source metadata.
    /// Reject quest-only objects, player sources, and generated physics drops,
    /// including legacy timers written by older experimental versions.
    fn eligible(&self, record: &Record) -> bool;
    /// True only with a nearby player AND a fully loaded searchable area.
    fn ready(&self, record: &Record) -> bool;
    /// Match GUID and position (native signed 32.32 units, /4294967296 m).
    /// Must include spawned children and linked inventories for scene chests.
    fn state(&self, record: &Record) -> io::Result<State>;
    /// Restore original scene chest's template inventory/interaction state,
    /// preserving its scene instance. Never manufacture a generic chest.
    /// Return true only once the native operation has actually completed.
    fn refill_chest(&mut self, record: &Record) -> io::Result<bool>;
    /// Restore the scene pickup/node from its own GUID, orientation and fill
    /// table, never captured player items. Queue at most one operation per key.
    /// The adapter must deduplicate pending operations and recheck occupancy
    /// immediately before mutation. Return true only on observed completion.
    fn restore_pickup(&mut self, record: &Record) -> io::Result<bool>;
}

pub struct Runtime {
    timers: loot_store::Timers,
    settings: Settings,
    cursor: Option<(u64, Key)>,
    nearby_since: BTreeMap<Key, u64>,
    checking: BTreeMap<Key, Record>,
}
impl Runtime {
    pub fn open(store: Store, settings: Settings) -> io::Result<Self> {
        settings.validate()?;
        Ok(Self {
            timers: loot_store::Timers::open_store(store)?,
            settings,
            cursor: None,
            nearby_since: BTreeMap::new(),
            checking: BTreeMap::new(),
        })
    }
    fn enabled(&self, kind: u8) -> bool {
        match kind {
            1 => self.settings.respawn_chests,
            2 => self.settings.respawn_lootables,
            _ => false,
        }
    }
    /// Repeated observations cannot postpone an existing timer. The adapter
    /// emits collection/harvest confirmations, never page-unload disappearances.
    pub fn depleted(
        &mut self,
        world: &impl NativeWorld,
        event: Depletion,
        now: u64,
    ) -> io::Result<bool> {
        let mut record = event.record;
        if !self.enabled(record.key.kind)
            || event.origin != Origin::ScenePlaced
            || event.claimed
            || event.player_storage_or_corpse
            || !world.eligible(&record)
        {
            return Ok(false);
        }
        let recollected = event.fresh_collection && self.checking.contains_key(&record.key);
        if self.timers.get(&record.key)?.is_some() && !recollected {
            return Ok(false);
        }
        let delay = if record.key.kind == 1 {
            self.settings.chest_respawn_seconds
        } else {
            self.settings.lootable_respawn_seconds
        };
        record.due = now.saturating_add(delay);
        self.timers.schedule(&record)?;
        if recollected {
            self.checking.remove(&record.key);
            self.nearby_since.remove(&record.key);
        }
        Ok(true)
    }
    /// Rotate 128-record windows so distant/disabled timers cannot starve others.
    /// A retry deadline is committed before native mutation, preserving a timer
    /// through crashes; occupancy must still prevent duplicates on restart.
    pub fn tick(&mut self, world: &mut impl NativeWorld, now: u64) -> io::Result<usize> {
        // A queued native operation may complete before its durable retry
        // deadline. Reconcile those keys first so the stale retry cannot keep
        // the timer alive for another 30 seconds.
        let checking: Vec<_> = self.checking.values().cloned().collect();
        for record in checking {
            if !world.ready(&record) || world.state(&record)? != State::Present {
                continue;
            }
            self.timers.remove(&record.key)?;
            self.nearby_since.remove(&record.key);
            self.checking.remove(&record.key);
        }
        self.nearby_since.retain(|key, _| {
            world.ready(&Record {
                key: *key,
                due: 0,
                orientation: [0., 0., 0., 1.],
                fill_table: [0; 16],
            })
        });
        let due = self.timers.due_after(now, 128, self.cursor)?;
        self.cursor = due.last().map(|r| (r.due, r.key));
        let mut completed = 0;
        let mut attempts = 0;
        for record in due {
            if !self.enabled(record.key.kind) {
                continue;
            }
            if !world.eligible(&record) {
                // Preserve unrecognized historical data rather than deleting
                // it when source metadata is temporarily unavailable.
                continue;
            }
            if !world.ready(&record) {
                self.nearby_since.remove(&record.key);
                continue;
            }
            let since = self.nearby_since.entry(record.key).or_insert(now);
            if now.saturating_sub(*since) < 15 {
                continue;
            }
            let state = world.state(&record)?;
            if state == State::Present {
                self.timers.remove(&record.key)?;
                self.nearby_since.remove(&record.key);
                continue;
            }
            if !matches!(
                (record.key.kind, state),
                (1, State::EmptyChest) | (2, State::Missing)
            ) {
                continue;
            }
            if attempts == 8 {
                break;
            }
            attempts += 1;
            let mut retry = record.clone();
            retry.due = now.saturating_add(30);
            self.timers.schedule(&retry)?;
            let done = if record.key.kind == 1 {
                world.refill_chest(&record)?
            } else {
                world.restore_pickup(&record)?
            };
            if done {
                self.timers.remove(&record.key)?;
                self.nearby_since.remove(&record.key);
                completed += 1;
            } else if self.checking.len() < 1024 {
                self.checking.insert(record.key, record);
            }
        }
        Ok(completed)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    struct Fake {
        state: State,
        ready: bool,
        calls: usize,
        fail: bool,
        queued: bool,
    }
    impl NativeWorld for Fake {
        fn eligible(&self, _: &Record) -> bool {
            true
        }
        fn ready(&self, _: &Record) -> bool {
            self.ready
        }
        fn state(&self, _: &Record) -> io::Result<State> {
            Ok(self.state)
        }
        fn refill_chest(&mut self, _: &Record) -> io::Result<bool> {
            self.calls += 1;
            if self.fail {
                Err(io::Error::other("native refused"))
            } else if self.queued {
                self.queued = false;
                Ok(false)
            } else {
                Ok(true)
            }
        }
        fn restore_pickup(&mut self, r: &Record) -> io::Result<bool> {
            self.refill_chest(r)
        }
    }
    fn record(kind: u8) -> Record {
        Record {
            key: Key {
                kind,
                template: [1; 16],
                position: [0; 3],
            },
            due: 0,
            orientation: [0., 0., 0., 1.],
            fill_table: [0; 16],
        }
    }
    fn event(kind: u8, origin: Origin) -> Depletion {
        Depletion {
            record: record(kind),
            origin,
            fresh_collection: matches!(origin, Origin::ScenePlaced),
            claimed: false,
            player_storage_or_corpse: false,
        }
    }
    fn setup() -> (Runtime, Fake, std::path::PathBuf) {
        let path = std::env::temp_dir().join(format!(
            "world-loot-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        std::fs::create_dir_all(&path).unwrap();
        let store = Store::open(path.join("records.redb")).unwrap();
        let settings = Settings {
            respawn_chests: true,
            respawn_lootables: true,
            chest_respawn_seconds: 1,
            lootable_respawn_seconds: 1,
            ..Settings::default()
        };
        (
            Runtime::open(store, settings).unwrap(),
            Fake {
                state: State::Missing,
                ready: true,
                calls: 0,
                fail: false,
                queued: false,
            },
            path,
        )
    }
    #[test]
    fn rejects_player_and_generated_sources_and_waits_for_loaded_area() {
        let (mut rt, mut world, path) = setup();
        for origin in [
            Origin::PlayerDrop,
            Origin::GeneratedDrop,
            Origin::PlayerPlaced,
            Origin::Unknown,
        ] {
            assert!(!rt.depleted(&world, event(2, origin), 0).unwrap());
        }
        assert!(
            rt.depleted(&world, event(2, Origin::ScenePlaced), 0)
                .unwrap()
        );
        assert!(
            !rt.depleted(&world, event(2, Origin::ScenePlaced), 1)
                .unwrap()
        );
        world.ready = false;
        rt.tick(&mut world, 2).unwrap();
        rt.tick(&mut world, 20).unwrap();
        assert_eq!(world.calls, 0);
        world.ready = true;
        rt.tick(&mut world, 21).unwrap();
        rt.tick(&mut world, 22).unwrap();
        rt.tick(&mut world, 40).unwrap();
        assert_eq!(world.calls, 1);
        drop(rt);
        std::fs::remove_dir_all(path).unwrap();
    }
    #[test]
    fn missing_chests_never_spawn_and_native_failures_preserve_retry() {
        let (mut rt, mut world, path) = setup();
        rt.depleted(&world, event(1, Origin::ScenePlaced), 0)
            .unwrap();
        rt.tick(&mut world, 2).unwrap();
        rt.tick(&mut world, 3).unwrap();
        rt.tick(&mut world, 20).unwrap();
        assert_eq!(world.calls, 0);
        world.state = State::EmptyChest;
        world.fail = true;
        rt.tick(&mut world, 21).unwrap();
        assert!(rt.tick(&mut world, 22).is_err());
        assert_eq!(rt.timers.get(&record(1).key).unwrap().unwrap().due, 52);
        drop(rt);
        std::fs::remove_dir_all(path).unwrap();
    }

    #[test]
    fn queued_native_operation_is_reconciled_before_retry_deadline() {
        let (mut rt, mut world, path) = setup();
        world.queued = true;
        let mut queued = event(2, Origin::ScenePlaced);
        queued.fresh_collection = false;
        rt.depleted(&world, queued, 0).unwrap();
        rt.tick(&mut world, 2).unwrap();
        rt.tick(&mut world, 3).unwrap();
        rt.tick(&mut world, 20).unwrap();
        assert_eq!(rt.timers.get(&record(2).key).unwrap().unwrap().due, 50);
        world.state = State::Present;
        rt.tick(&mut world, 21).unwrap();
        assert!(rt.timers.get(&record(2).key).unwrap().is_none());
        drop(rt);
        std::fs::remove_dir_all(path).unwrap();
    }

    #[test]
    fn fresh_recollection_reschedules_and_duplicate_empty_does_not() {
        let (mut rt, mut world, path) = setup();
        world.queued = true;
        let mut queued = event(2, Origin::ScenePlaced);
        queued.fresh_collection = false;
        rt.depleted(&world, queued, 0).unwrap();
        rt.tick(&mut world, 2).unwrap();
        rt.tick(&mut world, 3).unwrap();
        rt.tick(&mut world, 20).unwrap();
        let mut fresh = event(2, Origin::ScenePlaced);
        fresh.fresh_collection = true;
        assert!(rt.depleted(&world, fresh, 21).unwrap());
        assert_eq!(rt.timers.get(&record(2).key).unwrap().unwrap().due, 22);
        let mut duplicate = event(2, Origin::ScenePlaced);
        duplicate.fresh_collection = false;
        assert!(!rt.depleted(&world, duplicate, 22).unwrap());
        assert_eq!(rt.timers.get(&record(2).key).unwrap().unwrap().due, 22);
        drop(rt);
        std::fs::remove_dir_all(path).unwrap();
    }
}

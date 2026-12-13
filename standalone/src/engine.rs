//! Dedicated-server core. Native writes only occur after the game's own step.
use crate::{
    hooks::{Brick, Image as BrickImage},
    journal::Journal,
    native::{self, Hook, Image},
    ores::Ores,
    routes,
    settings::{Paths, Settings},
};
use std::{
    cell::Cell,
    collections::{BTreeSet, VecDeque},
    fs::{self, OpenOptions},
    io::Write,
    sync::{
        Mutex, OnceLock,
        atomic::{AtomicBool, AtomicUsize, Ordering},
    },
    time::{Duration, Instant},
};
static API: OnceLock<Api> = OnceLock::new();
static CORE: OnceLock<Mutex<Core>> = OnceLock::new();
static EDITOR: AtomicUsize = AtomicUsize::new(0);
static SERVER: AtomicUsize = AtomicUsize::new(0);
static ENABLED: AtomicBool = AtomicBool::new(false);
static LOOT_ACTIVE: AtomicBool = AtomicBool::new(false);
thread_local! {static REPLAY:Cell<bool>=const{Cell::new(false)};}
type Commit =
    unsafe extern "system" fn(*mut u8, *const Words, *const [u32; 3], *const [u32; 3]) -> usize;
type PostStep = unsafe extern "system" fn(*mut u8);
type ReadBox =
    unsafe extern "system" fn(*mut Words, *const [u32; 3], *mut u8, u32, *const [u32; 3]) -> u8;
type Undo = unsafe extern "system" fn(*mut u8, *const UndoRecord, *mut u8) -> u8;
#[repr(C)]
struct Words {
    data: *mut u16,
    count: u64,
}
#[repr(C)]
struct UndoRecord {
    min: Brick,
    size: Brick,
    data: *const u16,
    count: u64,
    spare: [u8; 40],
}
struct Api {
    read: ReadBox,
    undo: Undo,
    commit: usize,
    post_step: usize,
    editor_offset: usize,
    voxel_offset: usize,
    ecs: Option<crate::ecs::Ecs>,
    loot: Option<crate::loot_adapter::Loot>,
    merge: usize,
}
struct Core {
    journal: Journal,
    ores: Option<Ores>,
    settings: Settings,
    keys: BTreeSet<Brick>,
    queue: VecDeque<Brick>,
    tick: Instant,
    editor: usize,
    captures: u64,
    replays: u64,
    material_ids: BTreeSet<u8>,
    material_wait: BTreeSet<Brick>,
    loot: Option<crate::world_loot::Runtime>,
    interactions: Vec<(crate::world_loot::Record, u32, u64, bool)>,
    loot_tick: Instant,
    chest_scan: Instant,
    chest_queue: VecDeque<u32>,
}
pub fn log(message: &str) {
    let path = std::env::current_exe()
        .ok()
        .and_then(|p| p.parent().map(|p| p.join("terrain-persistence.log")));
    if let Some(path) = path {
        if let Ok(mut f) = OpenOptions::new().create(true).append(true).open(path) {
            let _ = writeln!(f, "{} {message}", crate::ores::now());
        }
    }
}
pub fn start() {
    match initialize() {
        Ok(()) => log("Standalone hooks installed; awaiting dedicated-server terrain"),
        Err(e) => log(&format!(
            "Standalone persistence OFF: {e}; game runs vanilla"
        )),
    }
}
fn initialize() -> Result<(), String> {
    let executable = std::env::current_exe().map_err(|e| e.to_string())?;
    let folder = executable.parent().ok_or("executable folder missing")?;
    let config: serde_json::Value = serde_json::from_slice(
        &fs::read(folder.join("enshrouded_server.json")).map_err(|e| e.to_string())?,
    )
    .map_err(|e| e.to_string())?;
    let save = config
        .get("saveDirectory")
        .and_then(|v| v.as_str())
        .unwrap_or("./savegame");
    let paths = Paths::for_world(folder.join(save), "world0").map_err(|e| e.to_string())?;
    let settings = paths.load_settings().map_err(|e| e.to_string())?;
    // Independent settings use the same world-local paths as older versions.
    if !paths.settings.exists() {
        fs::create_dir_all(paths.settings.parent().unwrap()).map_err(|e| e.to_string())?;
        let text = toml::to_string_pretty(&settings).map_err(|e| e.to_string())?;
        fs::write(&paths.settings, text).map_err(|e| e.to_string())?;
    }
    let image = Image::current()?;
    let read = image.find(routes::VOXEL_READ_BOX)?;
    let undo = image.find(routes::VOXEL_UNDO_APPLY)?;
    if routes::VOXEL_UNDO_EXTENT.resolve(image.text)? != 40 {
        return Err("unsupported native undo descriptor layout".into());
    }
    let editor_offset = routes::TERRAIN_EDITOR.resolve(image.text)?;
    let voxel_offset = routes::TERRAIN_VOXEL_WORLD.resolve(image.text)?;
    let wants_timers =
        settings.respawn_ores || settings.respawn_chests || settings.respawn_lootables;
    let ecs = if wants_timers {
        match crate::ecs::Ecs::resolve(&image) {
            Ok(ecs) => Some(ecs),
            Err(e) => {
                log(&format!(
                    "Respawn adapters OFF: {e}; terrain persistence remains active"
                ));
                None
            }
        }
    } else {
        None
    };
    let commit = Hook::prepare(
        image.find(routes::VOXEL_COMMIT)?,
        capture as *const () as usize,
    )?;
    let step = Hook::prepare(
        image.find(routes::SERVER_POST_STEP)?,
        post_step as *const () as usize,
    )?;
    let journal = Journal::open(&paths.terrain).map_err(|e| e.to_string())?;
    let keys: BTreeSet<_> = journal
        .keys()
        .map_err(|e| e.to_string())?
        .into_iter()
        .collect();
    let mut ores = if settings.respawn_ores {
        match Ores::open_shared(&paths.ores, journal.store()) {
            Ok(ores) => Some(ores),
            Err(e) => {
                log(&format!("Resource timer store OFF: {e}"));
                None
            }
        }
    } else {
        None
    };
    let assets = if wants_timers && ecs.is_some() {
        match (|| {
            let reflection = crate::reflection::Reflection::from_image(&image)?;
            let mut catalog = crate::content::Catalog::open(folder).map_err(|e| e.to_string())?;
            catalog.set_template_name_offset(
                reflection
                    .field_offset("keen::ecs::TemplateResource", "name")
                    .ok_or("template name field missing")?,
            );
            Ok::<_, String>((reflection, catalog))
        })() {
            Ok(assets) => Some(assets),
            Err(e) => {
                log(&format!(
                    "Respawn content OFF: {e}; terrain persistence remains active"
                ));
                None
            }
        }
    } else {
        None
    };
    let material_ids = match assets.as_ref() {
        Some((reflection, catalog)) => select_materials(catalog, reflection, &settings, &paths)
            .unwrap_or_else(|e| {
                log(&format!("Resource respawns OFF: {e}"));
                BTreeSet::new()
            }),
        None => BTreeSet::new(),
    };
    if material_ids.is_empty() {
        ores = None;
    }
    let mut loot = if let Some((reflection, catalog)) =
        assets.filter(|_| settings.respawn_chests || settings.respawn_lootables)
    {
        match crate::loot_adapter::Loot::resolve(&image, reflection, catalog) {
            Ok(loot) => Some(loot),
            Err(e) => {
                log(&format!("Optional world loot OFF: {e}"));
                None
            }
        }
    } else {
        None
    };
    let mut merge = if loot.is_some() {
        match image
            .find(routes::ECS_EVENT_MERGE)
            .and_then(|at| Hook::prepare(at, event_merge as *const () as usize))
        {
            Ok(hook) => Some(hook),
            Err(e) => {
                log(&format!("Optional world loot hook OFF: {e}"));
                loot = None;
                None
            }
        }
    } else {
        None
    };
    let loot_runtime = if loot.is_some() {
        match crate::world_loot::Runtime::open(journal.store(), settings.clone()) {
            Ok(runtime) => Some(runtime),
            Err(e) => {
                log(&format!("Optional world loot store OFF: {e}"));
                loot = None;
                merge = None;
                None
            }
        }
    } else {
        None
    };
    log(&format!(
        "Standalone 0.7.0; {} saved bricks; material delay {}s, exclusion {}m; chests={}, world pickups={}",
        keys.len(),
        settings.ore_respawn_seconds,
        settings.ore_player_exclusion_radius,
        settings.respawn_chests,
        settings.respawn_lootables
    ));

    CORE.set(Mutex::new(Core {
        queue: keys.iter().copied().collect(),
        keys,
        journal,
        ores,
        settings,
        tick: Instant::now(),
        editor: 0,
        captures: 0,
        replays: 0,
        material_ids,
        material_wait: BTreeSet::new(),
        loot: loot_runtime,
        interactions: Vec::new(),
        loot_tick: Instant::now(),
        chest_scan: Instant::now() - Duration::from_secs(30),
        chest_queue: VecDeque::new(),
    }))
    .map_err(|_| "core already initialized")?;
    API.set(Api {
        read: unsafe { std::mem::transmute::<usize, ReadBox>(read) },
        undo: unsafe { std::mem::transmute::<usize, Undo>(undo) },
        commit: commit.original,
        post_step: step.original,
        editor_offset,
        voxel_offset,
        ecs,
        loot,
        merge: merge.as_ref().map_or(0, |m| m.original),
    })
    .map_err(|_| "native adapter already initialized")?;
    commit.enable()?;
    if let Err(e) = step.enable() {
        commit.disable();
        return Err(e);
    }
    if let Some(merge) = merge {
        if let Err(e) = merge.enable() {
            merge.disable();
            log(&format!("Optional world loot hook OFF: {e}"));
        } else {
            LOOT_ACTIVE.store(true, Ordering::Release);
        }
    }
    ENABLED.store(true, Ordering::Release);
    Ok(())
}
fn is_resource(name: &str) -> bool {
    let tokens: Vec<_> = name.split('_').collect();
    let has = |word: &str| tokens.iter().any(|t| t.eq_ignore_ascii_case(word));
    if ["Dirt", "Farmsoil", "fertile"].iter().any(|s| has(s)) {
        return false;
    }
    if has("Flint") {
        return true;
    }
    ![
        "Stone",
        "FieldStoneWall",
        "Rubble",
        "Sandstone",
        "Limestone",
        "Granite",
        "Marble",
    ]
    .iter()
    .any(|s| has(s))
}
unsafe extern "system" fn post_step(server: *mut u8) {
    let Some(api) = API.get() else { return };
    let original: PostStep = unsafe { std::mem::transmute(api.post_step) };
    unsafe { original(server) };
    if ENABLED.load(Ordering::Acquire) {
        if std::panic::catch_unwind(|| {
            tick(server as usize);
        })
        .is_err()
        {
            ENABLED.store(false, Ordering::Release);
            log("Native tick panicked; persistence disabled for this run");
        }
    }
}
fn tick(server: usize) {
    SERVER.store(server, Ordering::Release);
    let Some(api) = API.get() else { return };
    let Some(editor) = native::read::<usize>(server + api.editor_offset).filter(|p| *p != 0) else {
        return;
    };
    let Some(voxelworld) = native::read::<usize>(server + api.voxel_offset).filter(|p| *p != 0)
    else {
        return;
    };
    let Some(allocator) = native::read::<usize>(voxelworld).filter(|p| *p != 0) else {
        return;
    };
    let Some(core) = CORE.get() else { return };
    let Ok(mut core) = core.lock() else { return };
    if core.editor == 0 {
        core.editor = editor;
        EDITOR.store(editor, Ordering::Release);
        log(&format!(
            "Terrain editor bound; standalone capture active; {} queued bricks",
            core.keys.len()
        ));
    } else if core.editor != editor {
        ENABLED.store(false, Ordering::Release);
        log("Terrain editor changed during run; refusing to apply one world's journal to another");
        return;
    }
    if core.tick.elapsed() < Duration::from_millis(100) {
        return;
    }
    core.tick = Instant::now();
    let now = crate::ores::now();
    scan_chests(api, &mut core, server, now);
    loot_tick(api, &mut core, server, now);
    let players = api.ecs.as_ref().and_then(|ecs| ecs.players(server));
    let due = match (&core.ores, players.as_ref()) {
        (Some(ores), Some(players)) => {
            match ores.due_away_radius(now, 8, players, core.settings.ore_player_exclusion_radius) {
                Ok(v) => v,
                Err(e) => {
                    log(&format!("Material timer read failed: {e}"));
                    return;
                }
            }
        }
        _ => Vec::new(),
    };
    for (k, original) in due {
        // Keep original timer until the area and its complete replay halo load.
        if !halo_ready(api, editor, k) {
            continue;
        }
        if let Err(e) = core.journal.record_delta(k, &original) {
            log(&format!("Material journal write failed: {e}"));
            continue;
        }
        core.keys.insert(k);
        core.material_wait.insert(k);
        if !core.queue.contains(&k) {
            core.queue.push_front(k);
        }
        if let Some(ores) = core.ores.as_mut() {
            if let Err(e) = ores.remove(k) {
                log(&format!("Material timer removal failed: {e}"));
            }
        }
    }
    // Circular batches also discover an area that unloads and loads again.
    let n = core.queue.len().min(8);
    for _ in 0..n {
        let k = core.queue.pop_front().unwrap();
        core.queue.push_back(k);
        if core.material_wait.contains(&k)
            && players.as_ref().is_none_or(|players| {
                players
                    .iter()
                    .any(|p| near_material(k, *p, core.settings.ore_player_exclusion_radius))
            })
        {
            continue;
        }
        if !halo_ready(api, editor, k) {
            continue;
        }
        let Some(current) = brick(api, editor, k) else {
            continue;
        };
        let merged = match core.journal.merge(k, &current) {
            Ok(Some(v)) => v,
            Ok(None) => continue,
            Err(e) => {
                log(&format!("Terrain journal read failed: {e}"));
                ENABLED.store(false, Ordering::Release);
                return;
            }
        };
        if merged == current {
            core.material_wait.remove(&k);
            continue;
        }
        let record = UndoRecord {
            min: k,
            size: [8; 3],
            data: merged.as_ptr(),
            count: 512,
            spare: [0; 40],
        };
        struct Guard(bool);
        impl Drop for Guard {
            fn drop(&mut self) {
                REPLAY.with(|v| v.set(self.0));
            }
        }
        let previous = REPLAY.with(|v| v.replace(true));
        let _guard = Guard(previous);
        let success = unsafe { (api.undo)(editor as *mut u8, &record, allocator as *mut u8) };
        if success == 0 || brick(api, editor, k) != Some(merged) {
            log(&format!(
                "Native replay not confirmed for {k:?}; retained for retry"
            ));
        } else {
            core.material_wait.remove(&k);
            core.replays += 1;
            if core.replays <= 4 {
                log(&format!("Replayed terrain brick {k:?}"));
            }
        }
    }
}
fn brick(api: &Api, editor: usize, k: Brick) -> Option<BrickImage> {
    if k.into_iter()
        .zip([20480, 2048, 20480])
        .any(|(v, end)| v % 8 != 0 || v.checked_add(8).is_none_or(|v| v > end))
    {
        return None;
    }
    let mut data = [0u16; 512];
    let mut out = Words {
        data: data.as_mut_ptr(),
        count: 512,
    };
    (unsafe { (api.read)(&mut out, &[8; 3], editor as *mut u8, 6, &k) } != 0).then_some(data)
}
fn replay_halo(k: Brick) -> Option<(Brick, Brick)> {
    if k.into_iter()
        .zip([20480, 2048, 20480])
        .any(|(v, end)| v % 8 != 0 || v.checked_add(8).is_none_or(|v| v > end))
    {
        return None;
    }
    let limits = [20480, 2048, 20480];
    let min = k.map(|v| v.saturating_sub(8));
    let size = [0, 1, 2].map(|a| (limits[a] - min[a]).min(24));
    Some((min, size))
}
fn halo_ready(api: &Api, editor: usize, k: Brick) -> bool {
    let Some((min, size)) = replay_halo(k) else {
        return false;
    };
    let mut ready = true;
    for level in 0..=6 {
        let scale = 1u32 << (6 - level);
        let lo = min.map(|v| v / scale);
        let extent = [0, 1, 2].map(|a| (min[a] + size[a]).div_ceil(scale) - lo[a]);
        let count = extent.iter().map(|v| *v as usize).product::<usize>();
        let mut data = vec![0u16; count];
        let mut out = Words {
            data: data.as_mut_ptr(),
            count: count as u64,
        };
        ready &= unsafe { (api.read)(&mut out, &extent, editor as *mut u8, level, &lo) } != 0;
    }
    ready
}

pub(crate) fn loot_area_ready(position: [f64; 3]) -> bool {
    if !position
        .into_iter()
        .zip([10240.0, 1024.0, 10240.0])
        .all(|(p, end)| p.is_finite() && p >= 0.0 && p < end)
    {
        return false;
    }
    let Some(api) = API.get() else { return false };
    let editor = EDITOR.load(Ordering::Acquire);
    if editor == 0 {
        return false;
    }
    halo_ready(
        api,
        editor,
        position.map(|p| ((p * 2.0).floor() as u32) & !7),
    )
}
unsafe extern "system" fn capture(
    editor: *mut u8,
    words: *const Words,
    size: *const Brick,
    min: *const Brick,
) -> usize {
    let Some(api) = API.get() else { return 0 };
    let original: Commit = unsafe { std::mem::transmute(api.commit) };
    if !ENABLED.load(Ordering::Acquire)
        || REPLAY.with(Cell::get)
        || editor as usize != EDITOR.load(Ordering::Acquire)
    {
        return unsafe { original(editor, words, size, min) };
    }
    let mut before = Vec::new();
    if let (Some(w), Some(size), Some(min)) = (
        native::read::<WordsCopy>(words as usize),
        native::read::<Brick>(size as usize),
        native::read::<Brick>(min as usize),
    ) {
        let count = size
            .into_iter()
            .try_fold(1u64, |n, v| n.checked_mul(v as u64));
        if w.data != 0
            && size.iter().all(|v| *v > 0 && v % 8 == 0)
            && min.iter().all(|v| v % 8 == 0)
            && count.is_some_and(|n| n <= w.count && n <= 20480 * 2048 * 20480u64)
        {
            for z in (0..size[2]).step_by(8) {
                for y in (0..size[1]).step_by(8) {
                    for x in (0..size[0]).step_by(8) {
                        let Some(k) = min[0]
                            .checked_add(x)
                            .zip(min[1].checked_add(y))
                            .zip(min[2].checked_add(z))
                            .map(|((a, b), c)| [a, b, c])
                        else {
                            continue;
                        };
                        if let Some(image) = brick(api, editor as usize, k) {
                            before.push((k, image));
                        }
                    }
                }
            }
        }
    }
    let result = unsafe { original(editor, words, size, min) };
    let outcome = std::panic::catch_unwind(|| {
        let Some(core) = CORE.get() else { return };
        let Ok(mut core) = core.lock() else { return };
        let mut deltas = Vec::new();
        let mut originals = Vec::new();
        for (k, old) in before {
            if let Some(new) = brick(api, editor as usize, k) {
                if old == new {
                    continue;
                }
                let mut delta = [0xffff; 512];
                let mut source = [0xffff; 512];
                for i in 0..512 {
                    if old[i] != new[i] && old[i] & 255 < 128 && new[i] & 255 < 128 {
                        delta[i] = new[i];
                        if core.material_ids.contains(&((old[i] & 255) as u8)) {
                            source[i] = old[i];
                        }
                    }
                }
                if delta.iter().any(|v| *v != 0xffff) {
                    deltas.push((k, delta));
                    core.keys.insert(k);
                    if !core.queue.contains(&k) {
                        core.queue.push_back(k);
                    }
                }
                if source.iter().any(|v| *v != 0xffff) {
                    originals.push((k, source));
                }
            }
        }
        if !deltas.is_empty() {
            if let Err(e) = core.journal.record_deltas(&deltas) {
                log(&format!("Terrain capture write failed: {e}"));
                ENABLED.store(false, Ordering::Release);
                return;
            }
            core.captures += deltas.len() as u64;
            if core.captures <= 4 {
                log(&format!("Captured {} terrain bricks", deltas.len()));
            }
        }
        let deadline = crate::ores::now().saturating_add(core.settings.ore_respawn_seconds);
        if let Some(ores) = core.ores.as_mut() {
            if let Err(e) = ores.schedule_many(&originals, deadline) {
                log(&format!("Material timer write failed: {e}"));
            }
        }
    });
    if outcome.is_err() {
        ENABLED.store(false, Ordering::Release);
        log("Terrain capture panicked; persistence disabled for this run");
    }
    result
}
#[repr(C)]
#[derive(Clone, Copy)]
struct WordsCopy {
    data: usize,
    count: u64,
}

fn select_materials(
    catalog: &crate::content::Catalog,
    reflection: &crate::reflection::Reflection,
    settings: &Settings,
    paths: &Paths,
) -> Result<BTreeSet<u8>, String> {
    if !settings.respawn_ores {
        return Ok(BTreeSet::new());
    }
    let field = |ty, name| {
        reflection
            .field_offset(ty, name)
            .ok_or_else(|| format!("missing material field {ty}.{name}"))
    };
    let mut items = std::collections::BTreeMap::new();
    for (guid, part) in catalog.keys_of(crate::content::hash(b"keen::ItemRegistryResource")) {
        if part == 0 {
            let rows = catalog
                .registry_items(
                    guid,
                    field("keen::ItemRegistryResource", "itemRefs")?,
                    field("keen::ItemRegistryResource", "dbgNames")?,
                )
                .map_err(|e| e.to_string())?;
            items.extend(rows.into_iter().map(|i| (i.guid, i.name)));
        }
    }
    let layout = crate::content::TerrainLayout {
        configs: field(
            "keen::TerraformingEfficiencyRegistryResource",
            "terrainConfigs",
        )?,
        config_size: reflection
            .type_size("keen::TerrainTerraformingConfig")
            .ok_or("terrain config size missing")?,
        material_id: field("keen::TerrainTerraformingConfig", "terrainMaterial")?,
        item_guid: field("keen::TerrainTerraformingConfig", "terrainItem")?,
    };
    let mut ids = BTreeSet::new();
    let mut names = String::new();
    for (guid, part) in catalog.keys_of(crate::content::hash(
        b"keen::TerraformingEfficiencyRegistryResource",
    )) {
        if part == 0 {
            for material in catalog
                .terrain_materials(guid, layout)
                .map_err(|e| e.to_string())?
            {
                if let Some(name) = items.get(&material.item_guid) {
                    names.push_str(&format!("{}: {name}\n", material.id));
                    if is_resource(name) {
                        ids.insert(material.id);
                    }
                }
            }
        }
    }
    if ids.is_empty() {
        return Err("no validated terrain resource materials found".into());
    }
    ids.extend(settings.extra_ore_materials.iter().copied());
    fs::create_dir_all(&paths.data).map_err(|e| e.to_string())?;
    fs::write(paths.data.join("ore-materials.txt"), names).map_err(|e| e.to_string())?;
    log(&format!(
        "Archive {}; selected {} non-dirt/stone materials",
        catalog.version.as_deref().unwrap_or("unknown"),
        ids.len()
    ));
    Ok(ids)
}
unsafe extern "system" fn event_merge(world: *mut u8) {
    let Some(api) = API.get() else { return };
    if ENABLED.load(Ordering::Acquire)
        && LOOT_ACTIVE.load(Ordering::Acquire)
        && api
            .ecs
            .as_ref()
            .and_then(|ecs| ecs.world(SERVER.load(Ordering::Acquire)))
            == Some(world as usize)
    {
        let result = std::panic::catch_unwind(|| {
            let Some(ecs) = api.ecs.as_ref() else { return };
            let Some(loot) = api.loot.as_ref() else {
                return;
            };
            let events = match loot.events.collect(world as usize) {
                Ok(v) => v,
                Err(e) => {
                    log(&format!("World loot event capture refused: {e}"));
                    return;
                }
            };
            let sources = loot.sources(ecs, world as usize, events);
            if sources.is_empty() {
                return;
            }
            let Some(core) = CORE.get() else { return };
            let Ok(mut core) = core.lock() else { return };
            let now = crate::ores::now();
            for (record, entity, confirmed, fresh) in sources {
                if confirmed {
                    let players = ecs
                        .players(SERVER.load(Ordering::Acquire))
                        .unwrap_or_default();
                    let adapter = crate::loot_adapter::Adapter::capture(
                        loot,
                        ecs,
                        world as usize,
                        SERVER.load(Ordering::Acquire),
                        players,
                    );
                    let mut event = adapter.depletion(record);
                    event.fresh_collection = fresh;
                    if let Some(runtime) = core.loot.as_mut() {
                        schedule_loot(runtime, &adapter, event, now);
                    }
                } else if let Some((_, _, _, was_fresh)) = core
                    .interactions
                    .iter_mut()
                    .find(|(r, e, _, _)| r.key == record.key && *e == entity)
                {
                    *was_fresh |= fresh;
                } else if core.interactions.len() < 1024 {
                    core.interactions.push((record, entity, now, fresh));
                }
            }
        });
        if result.is_err() {
            log("World loot event capture panicked; no event mutations applied");
        }
    }
    let original: unsafe extern "system" fn(*mut u8) = unsafe { std::mem::transmute(api.merge) };
    unsafe { original(world) };
}
// Bound discovery work instead of scanning every loaded chest in a single frame.
fn scan_chests(api: &Api, core: &mut Core, server: usize, now: u64) {
    if !LOOT_ACTIVE.load(Ordering::Acquire) || !core.settings.respawn_chests {
        return;
    }
    let (Some(loot), Some(ecs)) = (api.loot.as_ref(), api.ecs.as_ref()) else {
        return;
    };
    let Some(world) = ecs.world(server) else {
        return;
    };
    let Some(players) = ecs.players(server) else {
        return;
    };
    if core.chest_queue.is_empty() && core.chest_scan.elapsed() >= Duration::from_secs(30) {
        core.chest_queue = loot
            .ops
            .enumerate(
                world,
                crate::ecs::type_hash("keen::ecs::RandomLootContainer"),
            )
            .unwrap_or_default()
            .into();
        core.chest_scan = Instant::now();
    }
    let started = Instant::now();
    let adapter = crate::loot_adapter::Adapter::capture(loot, ecs, world, server, players);
    while let Some(entity) = core.chest_queue.pop_front() {
        if loot.spent(ecs, world, entity) {
            if let Some(record) = loot.record(ecs, world, entity) {
                if record.key.kind == 1 {
                    let event = adapter.depletion(record);
                    if let Some(runtime) = core.loot.as_mut() {
                        schedule_loot(runtime, &adapter, event, now);
                    }
                }
            }
        }
        if started.elapsed() >= Duration::from_millis(2) {
            break;
        }
    }
    if started.elapsed() > Duration::from_millis(25) {
        log(&format!(
            "Slow chest discovery: {}ms remaining={}",
            started.elapsed().as_millis(),
            core.chest_queue.len()
        ));
    }
}
fn loot_tick(api: &Api, core: &mut Core, server: usize, now: u64) {
    if !LOOT_ACTIVE.load(Ordering::Acquire) {
        return;
    }
    if core.loot_tick.elapsed() < Duration::from_secs(5) {
        return;
    }
    core.loot_tick = Instant::now();
    let Some(loot) = api.loot.as_ref() else {
        return;
    };
    let Some(ecs) = api.ecs.as_ref() else { return };
    let Some(world) = ecs.world(server) else {
        return;
    };
    let Some(players) = ecs.players(server) else {
        return;
    };
    let performance = Instant::now();
    let mut adapter = crate::loot_adapter::Adapter::new(loot, ecs, world, server, players);
    let snapshot_ms = performance.elapsed().as_millis();
    for (record, entity, started, fresh) in std::mem::take(&mut core.interactions) {
        let missing = ecs.template(world, entity).is_none();
        let spent = record.key.kind == 1 && loot.spent(ecs, world, entity);
        if now.saturating_sub(started) >= 2
            && (missing || spent)
            && crate::world_loot::NativeWorld::ready(&adapter, &record)
        {
            let mut event = adapter.depletion(record);
            event.fresh_collection = fresh;
            if let Some(runtime) = core.loot.as_mut() {
                schedule_loot(runtime, &adapter, event, now);
            }
        } else if record.key.kind == 1 || now.saturating_sub(started) < 10 {
            core.interactions.push((record, entity, started, fresh));
        }
    }
    let timer_start = Instant::now();
    if let Some(runtime) = core.loot.as_mut() {
        match runtime.tick(&mut adapter, now) {
            Ok(n) if n > 0 => log(&format!("Confirmed {n} world loot respawns")),
            Err(e) => log(&format!("World loot timer pass refused: {e}")),
            _ => {}
        }
    }
    if performance.elapsed() > Duration::from_millis(25) {
        log(&format!(
            "Slow loot pass: total={}ms snapshot={}ms timers={}ms entities={}",
            performance.elapsed().as_millis(),
            snapshot_ms,
            timer_start.elapsed().as_millis(),
            adapter.entities.len()
        ));
    }
}

fn near_material(k: Brick, p: [f64; 3], radius: f64) -> bool {
    if !p.iter().all(|v| v.is_finite()) {
        return true;
    }
    let min = k.map(|v| v as f64 * 0.5);
    p.into_iter()
        .enumerate()
        .map(|(a, v)| (v - v.clamp(min[a], min[a] + 4.0)).powi(2))
        .sum::<f64>()
        <= radius * radius
}

fn schedule_loot(
    runtime: &mut crate::world_loot::Runtime,
    world: &impl crate::world_loot::NativeWorld,
    event: crate::world_loot::Depletion,
    now: u64,
) {
    let key = event.record.key;
    match runtime.depleted(world, event, now) {
        Ok(true) => log(&format!(
            "Scheduled {} respawn at {:?}",
            if key.kind == 1 {
                "chest"
            } else {
                "world item/node"
            },
            key.position.map(|v| v as f64 / 4294967296.0)
        )),
        Err(e) => log(&format!("World loot timer capture failed: {e}")),
        _ => {}
    }
}

#[cfg(test)]
mod terrain_boundary_tests {
    #[test]
    fn replay_loads_the_neighbour_across_a_streaming_boundary() {
        assert_eq!(
            super::replay_halo([7424, 1680, 2864]),
            Some(([7416, 1672, 2856], [24; 3]))
        );
    }
    #[test]
    fn replay_halo_stays_in_world_and_rejects_invalid_saved_coordinates() {
        assert_eq!(super::replay_halo([0; 3]), Some(([0; 3], [24; 3])));
        assert_eq!(
            super::replay_halo([20472, 2040, 20472]),
            Some(([20464, 2032, 20464], [16; 3]))
        );
        assert!(super::replay_halo([20480, 0, 0]).is_none());
        assert!(super::replay_halo([8, u32::MAX - 7, 8]).is_none());
    }
}

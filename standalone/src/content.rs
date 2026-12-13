//! Minimal KFC4 resource reader, independent of a mod framework.
//! Format research adapted from Enshwick (MIT), Copyright (c) 2026 Kyrylo
//! Lytvynov: crates/enshwick-gamedata/src/archive.rs. See third-party notices.
//! Archive blobs retain relative references; they are NOT native components.
use std::{
    collections::BTreeMap,
    fs::{self, File},
    io::{self, Read, Seek, SeekFrom},
    path::{Path, PathBuf},
    sync::{Arc, Mutex},
};

pub type Guid = [u8; 16];
pub fn hash(name: &[u8]) -> u32 {
    name.iter().fold(0x811c9dc5u32, |h, b| {
        (h ^ u32::from(*b)).wrapping_mul(0x1000193)
    })
}
#[derive(Clone, Debug)]
pub struct Template {
    pub guid: Guid,
    pub name: String,
    /// Serialized resource, including relative-reference component variants.
    /// Requires reflection decoding/relocation before writing native memory.
    pub raw: Vec<u8>,
}
#[derive(Clone, Debug)]
pub struct Item {
    pub guid: Guid,
    pub id: u32,
    pub name: String,
}
#[derive(Clone, Copy, Debug)]
pub struct TerrainLayout {
    pub configs: usize,
    pub config_size: usize,
    pub material_id: usize,
    pub item_guid: usize,
}
#[derive(Clone, Debug)]
pub struct TerrainMaterial {
    pub id: u8,
    pub item_guid: Guid,
    pub item_id: u32,
}
#[derive(Clone, Copy)]
struct Place {
    at: u32,
    len: u32,
}
#[derive(Clone, Copy)]
struct Chunk {
    packed: u32,
    packed_len: u32,
    at: u32,
    len: u32,
}
pub struct Catalog {
    resources_path: PathBuf,
    resources: BTreeMap<(Guid, u32, u32), Place>,
    chunks: Vec<Chunk>,
    cache: Mutex<Vec<(usize, Arc<[u8]>)>>,
    name_offset: Option<usize>,
    pub version: Option<String>,
}
fn invalid(s: &str) -> io::Error {
    io::Error::new(io::ErrorKind::InvalidData, s)
}
fn word(b: &[u8], at: usize) -> Option<u32> {
    Some(u32::from_le_bytes(
        b.get(at..at.checked_add(4)?)?.try_into().ok()?,
    ))
}
fn array(b: &[u8], at: usize, stride: usize) -> Option<(usize, usize)> {
    let start = at.checked_add(word(b, at)? as usize)?;
    let count = word(b, at.checked_add(4)?)? as usize;
    let end = start.checked_add(count.checked_mul(stride)?)?;
    (end <= b.len()).then_some((start, count))
}
impl Catalog {
    pub fn open(game_directory: impl AsRef<Path>) -> io::Result<Self> {
        let dir = game_directory.as_ref();
        let header_path = dir.join("enshrouded_server.kfc");
        let metadata = fs::metadata(&header_path)?;
        if metadata.len() > 256 * 1024 * 1024 {
            return Err(invalid("oversized KFC header"));
        }
        let bytes = fs::read(header_path)?;
        Self::parse(&bytes, dir.join("enshrouded_server.kfc_resources"))
    }
    fn parse(b: &[u8], resources_path: PathBuf) -> io::Result<Self> {
        if word(b, 0) != Some(0x3443464b) {
            return Err(invalid("not a KFC4 archive"));
        }
        let (keys, count) = array(b, 0x60, 32).ok_or_else(|| invalid("resource keys"))?;
        let (values, n) = array(b, 0x68, 8).ok_or_else(|| invalid("resource values"))?;
        if n != count {
            return Err(invalid("resource count mismatch"));
        }
        let (start, n) = array(b, 0x88, 20).ok_or_else(|| invalid("chunk map"))?;
        let mut chunks = Vec::with_capacity(n);
        let file_len = fs::metadata(&resources_path)?.len();
        for i in 0..n {
            let a = start + i * 20;
            let c = Chunk {
                packed: word(b, a).unwrap(),
                packed_len: word(b, a + 8).unwrap(),
                at: word(b, a + 12).unwrap(),
                len: word(b, a + 16).unwrap(),
            };
            if c.at.checked_add(c.len).is_none()
                || u64::from(c.packed) + u64::from(c.packed_len) > file_len
                || c.len > 256 * 1024 * 1024
                || c.packed_len > 256 * 1024 * 1024
            {
                return Err(invalid("invalid or oversized resource chunk"));
            }
            chunks.push(c);
        }
        chunks.sort_unstable_by_key(|c| c.at);
        if chunks.windows(2).any(|w| w[0].at + w[0].len > w[1].at) {
            return Err(invalid("overlapping resource chunks"));
        }
        let mut resources = BTreeMap::new();
        for i in 0..count {
            let k = keys + i * 32;
            let v = values + i * 8;
            let key = (
                b[k..k + 16].try_into().unwrap(),
                word(b, k + 16).unwrap(),
                word(b, k + 20).unwrap(),
            );
            let place = Place {
                at: word(b, v).unwrap(),
                len: word(b, v + 4).unwrap(),
            };
            if resources.insert(key, place).is_some() {
                return Err(invalid("duplicate resource key"));
            }
        }
        // The on-disk length loses multiples of 2^24; recover only when the
        // gap to the next resource is below the archive's 16-byte alignment.
        let end = chunks.last().map_or(0, |c| c.at + c.len);
        let mut starts: Vec<_> = resources.values().map(|p| p.at).collect();
        starts.sort_unstable();
        starts.dedup();
        for p in resources.values_mut() {
            let next = starts
                .get(starts.partition_point(|&v| v <= p.at))
                .copied()
                .unwrap_or(end);
            if let Some(lost) = next.saturating_sub(p.at).checked_sub(p.len) {
                if p.len < (1 << 24) && lost % (1 << 24) < 16 {
                    p.len += lost / (1 << 24) * (1 << 24);
                }
            }
        }
        let version = array(b, 0x10, 1)
            .and_then(|(a, n)| std::str::from_utf8(&b[a..a + n]).ok())
            .map(str::to_owned);
        Ok(Self {
            resources_path,
            resources,
            chunks,
            cache: Mutex::new(Vec::new()),
            name_offset: None,
            version,
        })
    }
    /// Supply the running executable's reflected TemplateResource.name offset.
    /// No historical build offset or string-scanning heuristic is assumed.
    pub fn set_template_name_offset(&mut self, offset: usize) {
        self.name_offset = Some(offset);
    }
    pub fn template(&self, guid: Guid) -> Option<Template> {
        self.template_at(guid, self.name_offset?)
    }
    pub fn template_at(&self, guid: Guid, name_offset: usize) -> Option<Template> {
        let raw = self.resource(guid, hash(b"keen::ecs::TemplateResource"), 0)?;
        let name = Self::blob_string(&raw, name_offset)?
            .trim_end_matches('\0')
            .to_owned();
        if name.is_empty() {
            return None;
        }
        Some(Template { guid, name, raw })
    }
    pub fn blob_string(bytes: &[u8], field: usize) -> Option<&str> {
        let (at, len) = array(bytes, field, 1)?;
        std::str::from_utf8(&bytes[at..at + len]).ok()
    }
    /// Enumerate keys by reflected resource type hash, including materials,
    /// item registries and templates. Call resource() to decode their own layout.
    pub fn keys_of(&self, type_hash: u32) -> Vec<(Guid, u32)> {
        // Physical order keeps sequential catalog scans within the four-chunk
        // cache instead of repeatedly decompressing chunks in GUID order.
        let mut keys: Vec<_> = self
            .resources
            .iter()
            .filter(|((_, t, _), _)| *t == type_hash)
            .collect();
        keys.sort_unstable_by_key(|(key, place)| (place.at, **key));
        keys.into_iter().map(|((g, _, p), _)| (*g, *p)).collect()
    }
    pub fn resource(&self, guid: Guid, type_hash: u32, part: u32) -> Option<Vec<u8>> {
        self.read_resource(guid, type_hash, part).ok().flatten()
    }
    pub fn raw_resource(&self, guid: Guid, type_hash: u32) -> Option<Vec<u8>> {
        self.resource(guid, type_hash, 0)
    }
    /// Read parallel ItemRegistryResource.itemRefs/dbgNames arrays using the
    /// running reflection's field offsets. IDs are the game's FNV1a32 of GUID
    /// bytes; these are item IDs, NOT terrain material IDs.
    pub fn registry_items(
        &self,
        guid: Guid,
        refs_offset: usize,
        names_offset: usize,
    ) -> io::Result<Vec<Item>> {
        let raw = self
            .read_resource(guid, hash(b"keen::ItemRegistryResource"), 0)?
            .ok_or_else(|| invalid("item registry missing"))?;
        Self::decode_registry_items(&raw, refs_offset, names_offset)
    }
    fn decode_registry_items(
        raw: &[u8],
        refs_offset: usize,
        names_offset: usize,
    ) -> io::Result<Vec<Item>> {
        let (refs, count) =
            array(raw, refs_offset, 16).ok_or_else(|| invalid("invalid item refs"))?;
        let (names, name_count) =
            array(raw, names_offset, 8).ok_or_else(|| invalid("invalid item names"))?;
        if count != name_count {
            return Err(invalid("item registry name/ref count mismatch"));
        }
        let mut items = Vec::with_capacity(count);
        for i in 0..count {
            let guid: Guid = raw[refs + i * 16..refs + i * 16 + 16].try_into().unwrap();
            let name = Self::blob_string(raw, names + i * 8)
                .ok_or_else(|| invalid("invalid item debug name"))?
                .trim_end_matches('\0')
                .to_owned();
            items.push(Item {
                guid,
                id: hash(&guid),
                name,
            });
        }
        Ok(items)
    }
    /// Vanilla archive mapping only. A runtime which patches material palettes
    /// must provide its running mapping instead of treating this as authoritative.
    pub fn terrain_materials(
        &self,
        guid: Guid,
        layout: TerrainLayout,
    ) -> io::Result<Vec<TerrainMaterial>> {
        let raw = self
            .read_resource(
                guid,
                hash(b"keen::TerraformingEfficiencyRegistryResource"),
                0,
            )?
            .ok_or_else(|| invalid("terraforming registry missing"))?;
        Self::decode_terrain(&raw, layout)
    }
    fn decode_terrain(raw: &[u8], layout: TerrainLayout) -> io::Result<Vec<TerrainMaterial>> {
        if layout.config_size == 0
            || layout.material_id >= layout.config_size
            || layout
                .item_guid
                .checked_add(16)
                .is_none_or(|end| end > layout.config_size)
        {
            return Err(invalid("invalid reflected terrain layout"));
        }
        let (start, count) = array(raw, layout.configs, layout.config_size)
            .ok_or_else(|| invalid("terrain configs array"))?;
        let mut out = Vec::with_capacity(count);
        let mut seen = [false; 128];
        for i in 0..count {
            let at = start + i * layout.config_size;
            let id = raw[at + layout.material_id];
            if id >= 128 || seen[id as usize] {
                return Err(invalid("duplicate or non-terrain material id"));
            }
            seen[id as usize] = true;
            let item_guid: Guid = raw[at + layout.item_guid..at + layout.item_guid + 16]
                .try_into()
                .unwrap();
            out.push(TerrainMaterial {
                id,
                item_guid,
                item_id: hash(&item_guid),
            });
        }
        Ok(out)
    }
    /// Error-preserving form for diagnostics: corruption is distinct from a
    /// missing GUID. Resource allocation is capped at 64 MiB per call.
    pub fn read_resource(
        &self,
        guid: Guid,
        type_hash: u32,
        part: u32,
    ) -> io::Result<Option<Vec<u8>>> {
        let Some(p) = self.resources.get(&(guid, type_hash, part)) else {
            return Ok(None);
        };
        if p.len > 64 * 1024 * 1024 {
            return Err(invalid("resource exceeds reader limit"));
        }
        let end =
            p.at.checked_add(p.len)
                .ok_or_else(|| invalid("resource overflow"))?;
        let mut out = Vec::new();
        let mut cursor = p.at;
        for (i, c) in self.chunks.iter().enumerate() {
            if c.at >= end {
                break;
            }
            if c.at + c.len <= cursor {
                continue;
            }
            if c.at > cursor {
                return Err(invalid("resource chunk coverage gap"));
            }
            let bytes = self.chunk(i)?;
            let to = end.min(c.at + c.len);
            out.extend_from_slice(&bytes[(cursor - c.at) as usize..(to - c.at) as usize]);
            cursor = to;
        }
        if cursor != end {
            return Err(invalid("resource not covered"));
        }
        Ok(Some(out))
    }
    fn chunk(&self, index: usize) -> io::Result<Arc<[u8]>> {
        let mut cache = self
            .cache
            .lock()
            .map_err(|_| invalid("archive cache poisoned"))?;
        if let Some((_, b)) = cache.iter().find(|(i, _)| *i == index) {
            return Ok(Arc::clone(b));
        }
        let c = self.chunks[index];
        let mut file = File::open(&self.resources_path)?;
        file.seek(SeekFrom::Start(u64::from(c.packed)))?;
        let mut packed = vec![0; c.packed_len as usize];
        file.read_exact(&mut packed)?;
        let unpacked = if packed.starts_with(&[0x28, 0xb5, 0x2f, 0xfd]) {
            let decoder = ruzstd::decoding::StreamingDecoder::new(packed.as_slice())
                .map_err(io::Error::other)?;
            let mut bytes = Vec::new();
            decoder.take(u64::from(c.len) + 1).read_to_end(&mut bytes)?;
            bytes
        } else {
            packed
        };
        if unpacked.len() != c.len as usize {
            return Err(invalid("resource chunk decoded length mismatch"));
        }
        let bytes: Arc<[u8]> = unpacked.into();
        if cache.len() >= 4 {
            cache.remove(0);
        }
        cache.push((index, Arc::clone(&bytes)));
        Ok(bytes)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    fn put(b: &mut [u8], at: usize, n: u32) {
        b[at..at + 4].copy_from_slice(&n.to_le_bytes());
    }
    fn fixture(resources: &[u8], decoded_len: u32) -> (Catalog, PathBuf) {
        static NEXT: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
        let dir = std::env::temp_dir().join(format!(
            "kfc-test-{}-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos(),
            NEXT.fetch_add(1, std::sync::atomic::Ordering::Relaxed)
        ));
        fs::create_dir_all(&dir).unwrap();
        let path = dir.join("test.resources");
        fs::write(&path, resources).unwrap();
        let mut b = vec![0; 0xe0];
        put(&mut b, 0, 0x3443464b);
        put(&mut b, 0x60, 0x40);
        put(&mut b, 0x64, 1);
        put(&mut b, 0x68, 0x58);
        put(&mut b, 0x6c, 1);
        put(&mut b, 0x88, 0x40);
        put(&mut b, 0x8c, 1);
        b[0xa0..0xb0].copy_from_slice(&[1; 16]);
        put(&mut b, 0xb0, hash(b"keen::ecs::TemplateResource"));
        put(&mut b, 0xc4, decoded_len);
        put(&mut b, 0xd0, resources.len() as u32);
        put(&mut b, 0xd8, decoded_len);
        (Catalog::parse(&b, path).unwrap(), dir)
    }
    #[test]
    fn reads_real_relative_blob_and_requires_reflected_name_offset() {
        let mut blob = vec![0; 8];
        put(&mut blob, 0, 8);
        put(&mut blob, 4, 21);
        blob.extend_from_slice(b"LootPickup_Apple_Food\0");
        let (mut c, dir) = fixture(&blob, blob.len() as u32);
        assert!(c.template([1; 16]).is_none());
        c.set_template_name_offset(0);
        assert_eq!(c.template([1; 16]).unwrap().name, "LootPickup_Apple_Food");
        assert!(c.template([2; 16]).is_none());
        drop(c);
        fs::remove_dir_all(dir).unwrap();
    }
    #[test]
    fn rejects_invalid_blob_ranges_and_chunk_lengths() {
        assert!(Catalog::blob_string(&[255; 8], 0).is_none());
        let (c, dir) = fixture(&[0; 8], 9);
        assert!(
            c.read_resource([1; 16], hash(b"keen::ecs::TemplateResource"), 0)
                .is_err()
        );
        drop(c);
        fs::remove_dir_all(dir).unwrap();
    }
    #[test]
    fn item_names_remain_paired_with_guids_and_reject_bad_counts() {
        let mut raw = vec![0; 40];
        put(&mut raw, 0, 16);
        put(&mut raw, 4, 1);
        put(&mut raw, 8, 24);
        put(&mut raw, 12, 1);
        raw[16..32].copy_from_slice(&[5; 16]);
        put(&mut raw, 32, 8);
        put(&mut raw, 36, 8);
        raw.extend_from_slice(b"Ore_Iron");
        let items = Catalog::decode_registry_items(&raw, 0, 8).unwrap();
        assert_eq!(items[0].name, "Ore_Iron");
        assert_eq!(items[0].id, hash(&[5; 16]));
        put(&mut raw, 12, 0);
        assert!(Catalog::decode_registry_items(&raw, 0, 8).is_err());
    }
    #[test]
    fn terrain_ids_are_read_from_configs_not_item_hashes() {
        let layout = TerrainLayout {
            configs: 0,
            config_size: 24,
            material_id: 0,
            item_guid: 8,
        };
        let mut raw = vec![0; 32];
        put(&mut raw, 0, 8);
        put(&mut raw, 4, 1);
        raw[8] = 37;
        raw[16..32].copy_from_slice(&[4; 16]);
        let entries = Catalog::decode_terrain(&raw, layout).unwrap();
        assert_eq!(entries[0].id, 37);
        assert_eq!(entries[0].item_id, hash(&[4; 16]));
        raw[8] = 128;
        assert!(Catalog::decode_terrain(&raw, layout).is_err());
    }
}

//! Read-only native reflection. Every descriptor validates its canonical name hash.
use crate::native::{self, Image};
use std::{collections::BTreeMap, ops::Range};
#[derive(Clone, Debug)]
pub struct Field {
    pub name: String,
    pub offset: usize,
    pub type_name: Option<String>,
}
#[derive(Clone, Debug)]
pub struct Type {
    pub hash: u32,
    pub size: usize,
    pub fields: Vec<Field>,
    pub base: Option<String>,
}
pub struct Reflection {
    types: BTreeMap<String, Vec<Type>>,
}
fn hash(name: &str) -> u32 {
    name.bytes()
        .fold(2166136261, |h, b| (h ^ u32::from(b)).wrapping_mul(16777619))
}
fn bytes<'a>(data: &'a [u8], range: &Range<usize>, at: usize, len: usize) -> Option<&'a [u8]> {
    let end = at.checked_add(len)?;
    if at < range.start || end > range.end {
        return None;
    }
    data.get(at - range.start..end - range.start)
}
fn word(data: &[u8], range: &Range<usize>, at: usize) -> Option<usize> {
    Some(u64::from_le_bytes(bytes(data, range, at, 8)?.try_into().ok()?) as usize)
}
fn name(data: &[u8], range: &Range<usize>, slot: usize) -> Option<String> {
    let ptr = word(data, range, slot)?;
    let len = word(data, range, slot.checked_add(8)?)?;
    if len == 0 || len > 1024 {
        return None;
    }
    let text = bytes(data, range, ptr, len.checked_add(1)?)?;
    if text[len] != 0 || !text[..len].is_ascii() || text[..len].contains(&0) {
        return None;
    }
    Some(std::str::from_utf8(&text[..len]).ok()?.to_owned())
}
impl Reflection {
    pub fn from_image(image: &Image) -> Result<Self, String> {
        let nt = native::read::<u32>(image.base + 60).ok_or("missing PE offset")? as usize;
        if nt > 1024 * 1024 {
            return Err("invalid PE offset".into());
        }
        let count = native::read::<u16>(image.base + nt + 6).ok_or("missing PE sections")? as usize;
        let optional =
            native::read::<u16>(image.base + nt + 20).ok_or("missing optional header")? as usize;
        let image_size =
            native::read::<u32>(image.base + nt + 80).ok_or("missing image size")? as usize;
        if count > 96 || image_size > 1024 * 1024 * 1024 {
            return Err("invalid PE bounds".into());
        }
        let mut section = None;
        for i in 0..count {
            let at = image.base + nt + 24 + optional + 40 * i;
            let tag = native::read::<[u8; 8]>(at).ok_or("unreadable PE section")?;
            if &tag[..6] == b".rdata" {
                let size = native::read::<u32>(at + 8).ok_or("missing rdata size")? as usize;
                let rva = native::read::<u32>(at + 12).ok_or("missing rdata RVA")? as usize;
                if rva.checked_add(size).is_none_or(|n| n > image_size) {
                    return Err("rdata outside image".into());
                }
                section = Some(image.base + rva..image.base + rva + size);
                break;
            }
        }
        let range = section.ok_or("reflection rdata missing")?;
        if !native::readable(range.start, range.len()) {
            return Err("reflection rdata unreadable".into());
        }
        let data = unsafe { core::slice::from_raw_parts(range.start as *const u8, range.len()) };
        let mut types: BTreeMap<String, Vec<Type>> = BTreeMap::new();
        for slot in (range.start..range.end.saturating_sub(16)).step_by(8) {
            if name(data, &range, slot).is_none() {
                continue;
            }
            let Some(desc) = slot.checked_sub(0x40) else {
                continue;
            };
            let Some(full) = name(data, &range, desc + 0x60) else {
                continue;
            };
            let Some(raw) = bytes(data, &range, desc + 0x80, 32) else {
                continue;
            };
            let stored = u32::from_le_bytes(raw[16..20].try_into().unwrap());
            if stored != hash(&full) {
                continue;
            }
            let size = u32::from_le_bytes(raw[..4].try_into().unwrap()) as usize;
            let align = u16::from_le_bytes(raw[4..6].try_into().unwrap());
            if size > 16 * 1024 * 1024 || align == 0 || !align.is_power_of_two() {
                continue;
            }
            let count = u32::from_le_bytes(raw[8..12].try_into().unwrap()) as usize;
            let mut fields = Vec::new();
            if count <= 4096 {
                if let Some(table) = word(data, &range, desc + 0x98) {
                    for j in 0..count {
                        let Some(at) = j.checked_mul(48).and_then(|n| table.checked_add(n)) else {
                            continue;
                        };
                        let Some(n) = name(data, &range, at) else {
                            continue;
                        };
                        let Some(offset) = word(data, &range, at + 24) else {
                            continue;
                        };
                        if offset >= size && size != 0 {
                            continue;
                        }
                        let ty = word(data, &range, at + 16)
                            .and_then(|ptr| ptr.checked_sub(0x40))
                            .and_then(|d| name(data, &range, d + 0x60));
                        fields.push(Field {
                            name: n,
                            offset,
                            type_name: ty,
                        });
                    }
                }
            }
            let base = word(data, &range, desc + 0x78)
                .and_then(|p| p.checked_sub(0x40))
                .and_then(|d| name(data, &range, d + 0x60));
            types.entry(full).or_default().push(Type {
                hash: stored,
                size,
                fields,
                base,
            });
        }
        if types.is_empty() {
            return Err("no validated reflection descriptors".into());
        }
        Ok(Self { types })
    }
    pub fn type_info(&self, name: &str) -> Option<&Type> {
        let entries = self.types.get(name)?;
        (entries.len() == 1).then(|| &entries[0])
    }
    pub fn type_hash(&self, name: &str) -> Option<u32> {
        Some(self.type_info(name)?.hash)
    }
    pub fn type_size(&self, name: &str) -> Option<usize> {
        Some(self.type_info(name)?.size)
    }
    pub fn members(&self, name: &str) -> Option<&[Field]> {
        Some(&self.type_info(name)?.fields)
    }
    pub fn field_offset(&self, ty: &str, field: &str) -> Option<usize> {
        let mut current = ty;
        for _ in 0..32 {
            let info = self.type_info(current)?;
            let mut found = info.fields.iter().filter(|f| f.name == field);
            if let Some(f) = found.next() {
                return found.next().is_none().then_some(f.offset);
            }
            current = info.base.as_deref()?;
        }
        None
    }
}

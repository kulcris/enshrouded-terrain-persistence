//! Native patterns independently rescanned uniquely on server build 27235125.
use crate::pattern::Pattern;
pub struct Offset {
    pub pattern: &'static str,
    pub at: usize,
    pub size: usize,
    pub plus: usize,
}
impl Offset {
    pub fn resolve(&self, text: &[u8]) -> Result<usize, String> {
        let start = Pattern::parse(self.pattern)?.unique(text)? + self.at;
        let value = match self.size {
            1 => *text.get(start).ok_or("offset out of bounds")? as usize,
            4 => u32::from_le_bytes(
                text.get(start..start + 4)
                    .ok_or("offset out of bounds")?
                    .try_into()
                    .unwrap(),
            ) as usize,
            _ => return Err("unsupported operand width".into()),
        };
        value.checked_add(self.plus).ok_or("offset overflow".into())
    }
}
pub const SERVER_POST_STEP: &str =
    "48 8B C4 55 53 41 54 41 55 41 57 48 8D A8 ?? ?? ?? ?? 48 81 EC 50 02 00 00";
pub const ECS_EVENT_MERGE: &str = "40 56 41 55 41 56 48 83 EC 40 48 8B 31 45 33 ED";
pub const VOXEL_READ_BOX: &str = "44 89 4C 24 ?? 4C 89 44 24 ?? 48 89 4C 24 ?? 55 53 56 57 41 54 41 55 41 56 48 8D AC 24 ?? ?? ?? ?? 48 81 EC C0 05 00 00";
pub const VOXEL_UNDO_APPLY: &str = "48 8B C4 48 81 EC A8 00 00 00 44 8B 4A 08 4C 8B D1 F2 0F 10 02 8B 4A 0C 0F 10 4A 10 66 C7 40 ?? 00 00 F2 0F 11 40 ?? 03";
pub const SERVER_PLAYER_SLOTS: Offset = Offset {
    pattern: "48 83 EC 40 8B C2 48 8D B1 ?? ?? ?? ?? 83 E0 3F 4D 8B F9 48 69 C0 48 01 00 00",
    at: 9,
    size: 4,
    plus: 0,
};
pub const SERVER_PLAYER_SLOT_SIZE: Offset = Offset {
    pattern: "83 E0 3F 4D 8B F9 48 69 C0 ?? ?? ?? ?? 41 8B D8 4C 8B F1 48 03 F0",
    at: 9,
    size: 4,
    plus: 0,
};
pub const SERVER_PLAYER_SLOT_COUNT: Offset = Offset {
    pattern: "49 FF C7 4C 89 7D ?? 49 83 FF ?? 73 10 0F B6 9D ?? ?? ?? ?? 48 8B 7D ??",
    at: 10,
    size: 1,
    plus: 0,
};
pub const SERVER_PLAYER_SLOT_STATE: Offset = Offset {
    pattern: "E8 ?? ?? ?? ?? 48 8D 8F ?? ?? ?? ?? 89 1F 88 5F ?? E8 ?? ?? ?? ?? 48 8D 8F ?? ?? ?? ?? E8 ?? ?? ?? ?? 48 8B 9C 24 ?? ?? ?? ??",
    at: 16,
    size: 1,
    plus: 0,
};
pub const SERVER_PLAYER_SLOT_ENTITY: Offset = Offset {
    pattern: "F2 0F 10 44 24 ?? F2 0F 11 47 ?? 8B 57 ?? 85 D2 74 12 48 8B 8E ?? ?? ?? ??",
    at: 13,
    size: 1,
    plus: 0,
};
pub const SERVER_WORLD: Offset = Offset {
    pattern: "48 8D 4D ?? 44 8B 05 ?? ?? ?? ?? 49 8B 95 ?? ?? ?? ?? E8 ?? ?? ?? ?? 48 8B 18 48 85 DB",
    at: 14,
    size: 4,
    plus: 0,
};
pub const WORLD_ENTITIES: Offset = Offset {
    pattern: "48 83 EC 38 41 0F 10 01 48 81 C1 ?? ?? ?? ?? 4C 8D 4C 24 ?? 0F 29 44 24 ??",
    at: 11,
    size: 4,
    plus: 0,
};
pub const TERRAIN_VOXEL_WORLD: Offset = Offset {
    pattern: "48 83 EC 70 48 8B F9 48 8B DA 48 8B 8A ?? ?? ?? ?? E8 ?? ?? ?? ?? 84 C0 0F 84 ?? ?? ?? ??",
    at: 13,
    size: 4,
    plus: 0,
};
pub const TERRAIN_EDITOR: Offset = Offset {
    pattern: "48 89 44 24 ?? E8 ?? ?? ?? ?? 48 8B 8F ?? ?? ?? ?? 0F 57 C0 48 89 4D ?? 48 8B C8",
    at: 13,
    size: 4,
    plus: 0,
};
pub const VOXEL_UNDO_EXTENT: Offset = Offset {
    pattern: "41 03 C9 F2 0F 10 42 ?? F2 0F 11 40",
    at: 7,
    size: 1,
    plus: 8,
};
pub const VOXEL_COMMIT: &str = "4C 8B DC 4D 89 4B 20 4D 89 43 18 49 89 53 10 49 89 4B 08 41 54 48 81 EC C0 04 00 00 45 33 E4 49 8B C1 45 39 60 08 0F 86";

// The match is a call site: resolve signed rel32 at +16, target=site+20+disp.
pub const ECS_TYPE_INDEX_CALL: &str = "48 8D 94 24 ?? ?? ?? ?? 89 AC 24 ?? ?? ?? ?? E8 ?? ?? ?? ?? 48 85 C0 75 14 49 8D 8F ?? ?? ?? ??";
pub const ECS_COMPONENT_READ_RAW: &str =
    "48 89 5C 24 ?? 48 89 74 24 ?? 44 89 4C 24 ?? 57 48 83 EC 20 48 8D BA ?? ?? ?? ??";
pub const ECS_REGISTRY_TYPE_MAP: Offset = Offset {
    pattern: "45 85 F6 75 61 8B 6E ?? 49 8D 4F ?? 48 8D 94 24 ?? ?? ?? ?? 89 AC 24 ?? ?? ?? ?? E8 ?? ?? ?? ??",
    at: 11,
    size: 1,
    plus: 0,
};
pub const ECS_REGISTRY_TYPE_MAP_FALLBACK: Offset = Offset {
    pattern: "48 85 C0 75 14 49 8D 8F ?? ?? ?? ?? 48 8D 94 24 ?? ?? ?? ?? E8 ?? ?? ?? ?? 0F B7 08",
    at: 8,
    size: 4,
    plus: 0,
};
pub const ECS_COMPONENT_READ_STATIC: &str = "48 89 5C 24 08 44 89 44 24 18 57 48 83 EC 20 48 8B FA 48 85 D2 74 76 48 8D 99 48 01 00 00 48 8B";
pub const ECS_ENTITIES_WITH: &str = "40 56 57 41 54 41 55 48 83 EC 38 4C 8B 2A 4C 8B E2";
pub const ECS_COMMAND_APPEND: &str = "48 89 74 24 ?? 57 48 83 EC 20 44 8B 52 ?? 48 8B FA 41 8B C2";
pub const WORLD_TIME: &str =
    "8B 91 ?? ?? ?? ?? 48 8B 81 ?? ?? ?? ?? 48 85 D2 75 03 33 C0 C3 48 B9 FF FF FF FF FF FF FF 7F";
pub const ECS_SPAWN_REQUEST: &str =
    "40 53 48 83 EC 30 4C 89 4C 24 ?? 48 8B DA 44 8B 0D ?? ?? ?? ??";
pub const ECS_REGISTRY_TYPE_RECORDS: Offset = Offset {
    pattern: "49 8B 47 08 4A 83 7C 10 30 00 74 07 66 45 89 01 44 03 C3 66 45 03 DC 74",
    at: 3,
    size: 1,
    plus: 0,
};
pub const ECS_REGISTRY_TYPE_RECORD_SIZE: Offset = Offset {
    pattern: "66 45 03 DC 74 14 48 FF C7 49 83 C1 02 49 81 C2 00 01 00 00 49 3B 7F 10 72 BC 66 41",
    at: 16,
    size: 4,
    plus: 0,
};
pub const ECS_REGISTRY_TYPE_COUNT: Offset = Offset {
    pattern: "66 45 03 DC 74 14 48 FF C7 49 83 C1 02 49 81 C2 00 01 00 00 49 3B 7F 10 72 BC 66 41",
    at: 23,
    size: 1,
    plus: 0,
};
pub const ECS_TYPE_RECORD_STATIC: Offset = Offset {
    pattern: "49 8B 47 08 4A 83 7C 10 30 00 74 07 66 45 89 01 44 03 C3 66 45 03 DC 74",
    at: 8,
    size: 1,
    plus: 0,
};
pub const ECS_TYPE_INFO_HASH: Offset = Offset {
    pattern: "49 8B 47 08 49 8B 4C 01 30 8B 41 50 89 42 04 66 C7 42 0A 00 00 49 FF C0",
    at: 11,
    size: 1,
    plus: 0,
};
pub const ECS_ENTITIES_ENTRY_SIZE_SHIFT: Offset = Offset {
    pattern: "4C 8B 4F ?? 4C 8B 07 49 C1 E1 ?? 4F 89 54 01 ?? 4F 89 54 01 ??",
    at: 10,
    size: 1,
    plus: 0,
};
pub const ECS_COMMAND_BUFFERS: Offset = Offset {
    pattern: "49 FF C2 4A 89 B4 02 ?? ?? ?? ?? 48 8B 8E ?? ?? ?? ?? 4A 89 BC 02 ?? ?? ?? ?? 48 03 CB",
    at: 14,
    size: 4,
    plus: 0,
};
pub const ECS_SPAWN_REQUESTER: &str =
    "89 5D ?? 48 8D 7D ?? 41 8B 06 89 45 ?? 41 0F 10 46 ?? 0F 11 45 ??";
pub const ECS_SPAWN_TEMPLATE: Offset = Offset {
    pattern: "41 8B 06 89 45 ?? 41 0F 10 46 ?? 0F 11 45 ?? 41 0F B6 46 ??",
    at: 10,
    size: 1,
    plus: 0,
};
pub const ECS_SPAWN_INITIAL: Offset = Offset {
    pattern: "4C 89 64 24 ?? 4C 8B E6 49 8B 56 ?? 49 03 D4 8B 02 89 07",
    at: 11,
    size: 1,
    plus: 0,
};
pub const ECS_SPAWN_INITIAL_COUNT: Offset = Offset {
    pattern: "41 0F B6 46 ?? 88 45 ?? 49 39 76 ?? 76 47 4C 89 64 24 ?? 4C 8B E6",
    at: 11,
    size: 1,
    plus: 0,
};
pub const ECS_SPAWN_REQUEST_SIZE: Offset = Offset {
    pattern: "41 0F 10 46 ?? 0F 11 45 ?? 41 0F B6 46 ?? 88 45 ?? 41 0F B7 46 ??",
    at: 13,
    size: 1,
    plus: 4,
};
pub const ECS_SPAWN_COMPONENT_HASH: &str =
    "49 8B 56 ?? 49 03 D4 8B 02 89 07 0F B7 42 ?? 66 89 47 ??";
pub const ECS_SPAWN_COMPONENT_DATA: Offset = Offset {
    pattern: "48 8B 5A ?? 48 8B CF 48 8B 52 ?? 4C 8B C3 E8 ?? ?? ?? ?? 48 03 FB",
    at: 10,
    size: 1,
    plus: 0,
};
pub const ECS_SPAWN_COMPONENT_BYTES: Offset = Offset {
    pattern: "66 89 47 ?? 48 83 C7 06 48 8B 5A ?? 48 8B CF 48 8B 52 ??",
    at: 11,
    size: 1,
    plus: 0,
};
pub const ECS_SPAWN_COMPONENT_SIZE: Offset = Offset {
    pattern: "48 03 FB 48 FF C6 49 83 C4 ?? 49 3B 76 ?? 72 C6 4C 8B 64 24 ??",
    at: 9,
    size: 1,
    plus: 0,
};
pub const ECS_COMMAND_RECORDS: Offset = Offset {
    pattern: "89 4C 24 ?? 41 B0 03 48 8B C8 48 8D 50 ?? E8 ?? ?? ?? ?? 48 85 C0 74 40 48 8B 8D ?? ?? ?? ??",
    at: 13,
    size: 1,
    plus: 0,
};
pub const ECS_COMMAND_SET_HASH: Offset = Offset {
    pattern: "48 8B 8D ?? ?? ?? ?? C7 40 ?? 8F 12 10 7A 66 C7 40 ?? 08 00 48 89 48 ??",
    at: 9,
    size: 1,
    plus: 0,
};
pub const ECS_COMMAND_SET_SIZE: Offset = Offset {
    pattern: "C7 40 ?? 8F 12 10 7A 66 C7 40 ?? 08 00 48 89 48 ?? EB 26",
    at: 10,
    size: 1,
    plus: 0,
};
pub const ECS_COMMAND_SET_DATA: Offset = Offset {
    pattern: "C7 40 ?? 8F 12 10 7A 66 C7 40 ?? 08 00 48 89 48 ?? EB 26 80 BD ?? ?? ?? ?? 00",
    at: 16,
    size: 1,
    plus: 0,
};
pub const ECS_ADD_COMPONENTS: Offset = Offset {
    pattern: "89 4C 24 ?? 41 B0 ?? 48 8B C8 48 8D 50 ?? E8 ?? ?? ?? ?? 48 85 C0 74 40 48 8B 8D ?? ?? ?? ??",
    at: 6,
    size: 1,
    plus: 0,
};
pub const ECS_REMOVE_COMPONENTS: Offset = Offset {
    pattern: "41 B0 ?? 41 B9 ?? ?? ?? ?? E8 ?? ?? ?? ?? 4C 8B C0",
    at: 2,
    size: 1,
    plus: 0,
};
pub const ECS_REMOVE_COMPONENTS_SIZE: Offset = Offset {
    pattern: "41 B0 ?? 41 B9 ?? ?? ?? ?? E8 ?? ?? ?? ?? 4C 8B C0",
    at: 5,
    size: 4,
    plus: 0,
};
pub const ECS_REMOVE_COMPONENTS_HASHES: Offset = Offset {
    pattern: "48 8B 0B 8B 14 81 41 89 54 80 ?? 48 FF C0",
    at: 10,
    size: 1,
    plus: 0,
};
pub const ECS_EVENT_STREAMS: Offset = Offset {
    pattern: "4C 89 7C 24 ?? 48 89 4C 24 ?? 4D 8B BE ?? ?? ?? ?? 33 ED 4C 03 F9",
    at: 13,
    size: 4,
    plus: 0,
};
pub const ECS_EVENT_STREAM_COUNT: Offset = Offset {
    pattern: "45 33 ED 4C 8B F1 4C 39 A9 ?? ?? ?? ?? 0F 86 ?? ?? ?? ?? 48 89 5C 24 ?? 33 C9",
    at: 9,
    size: 4,
    plus: 0,
};
pub const ECS_EVENT_STREAM_SIZE: Offset = Offset {
    pattern: "48 8B 4C 24 ?? 48 83 C1 ?? 41 C7 47 ?? 00 00 00 00 49 FF C5",
    at: 8,
    size: 1,
    plus: 0,
};
pub const ECS_EVENT_STREAM_USED: Offset = Offset {
    pattern: "33 ED 4C 03 F9 41 39 6F ?? 0F 86 ?? ?? ?? ?? 66 66 0F 1F 84 00 ?? ?? ?? ??",
    at: 8,
    size: 1,
    plus: 0,
};
pub const ECS_EVENT_RECORD_SIZE: Offset = Offset {
    pattern: "49 03 3F 83 BE ?? ?? ?? ?? 00 44 0F B6 67 ?? 44 8B 0F 74 61 48 8B 9E ?? ?? ?? ??",
    at: 14,
    size: 1,
    plus: 0,
};
pub const ECS_EVENT_RECORD_HEADER: Offset = Offset {
    pattern: "33 D2 44 0F B7 02 48 8D 47 ?? 49 8B 1E 41 8B C8 48 C1 E1 05",
    at: 9,
    size: 1,
    plus: 0,
};
pub const ECS_EVENT_RECORD_ALIGN: Offset = Offset {
    pattern: "83 E1 07 74 05 2B C1 83 C0 ?? 83 C5 08 03 E8 41 3B 6F ??",
    at: 9,
    size: 1,
    plus: 0,
};
pub const ECS_ENTITY_SLOT_CALL: &str =
    "48 8D 54 24 ?? 49 8B F0 E8 ?? ?? ?? ?? 48 3B 47 ?? 0F 83 ?? ?? ?? ?? 48 8B 57 ??";
pub const ECS_ENTITY_MAP: Offset = Offset {
    pattern: "44 89 44 24 ?? 48 8B 78 ?? 48 8D 8F ?? ?? ?? ?? E8 ?? ?? ?? ?? 48 3B 87 ?? ?? ?? ?? 73 30",
    at: 12,
    size: 4,
    plus: 0,
};
pub const ECS_ENTITY_MAP_CAPACITY: Offset = Offset {
    pattern: "48 8B 78 ?? 48 8D 8F ?? ?? ?? ?? E8 ?? ?? ?? ?? 48 3B 87 ?? ?? ?? ?? 73 30 48 8B 8F ?? ?? ?? ?? 48 8D 04 C1",
    at: 19,
    size: 4,
    plus: 0,
};
pub const ECS_ENTITY_RECORDS: Offset = Offset {
    pattern: "48 8B 78 ?? 48 8D 8F ?? ?? ?? ?? E8 ?? ?? ?? ?? 48 3B 87 ?? ?? ?? ?? 73 30 48 8B 8F ?? ?? ?? ?? 48 8D 04 C1 48 85 C0 74 20 48 8B 00 48 85 C0",
    at: 28,
    size: 4,
    plus: 0,
};
pub const ECS_RECORD_TEMPLATE: Offset = Offset {
    pattern: "48 8B 78 ?? 48 8D 8F ?? ?? ?? ?? E8 ?? ?? ?? ?? 48 3B 87 ?? ?? ?? ?? 73 30 48 8B 8F ?? ?? ?? ?? 48 8D 04 C1 48 85 C0 74 20 48 8B 00 48 85 C0 74 18 48 8B 40 ?? 0F 10 00 48 8B C3 0F 11 03 48 8B 5C 24 ?? 48 83 C4 20 5F C3 33 C0 48 89 03 48 89 43 ?? 48 8B C3 48 8B 5C 24 ??",
    at: 52,
    size: 1,
    plus: 0,
};

pub const ECS_ENTITIES_ENTRY_TRANSFORM: Offset = Offset {
    pattern: "0F 10 04 02 43 0F 11 44 01 ?? 0F 10 4C 02 ?? 43 0F 11 4C 01 ??",
    at: 9,
    size: 1,
    plus: 0,
};

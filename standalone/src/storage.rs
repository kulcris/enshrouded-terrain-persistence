//! Reuse the versioned database and migration code without a game-loader dependency.
//! The crate root reexports these modules because the shared sources use crate paths.
#[path = "storage/codec.rs"]
pub mod codec;
#[path = "storage/journal.rs"]
pub mod journal;
#[path = "storage/legacy.rs"]
pub mod legacy;
#[path = "storage/store.rs"]
pub mod store;

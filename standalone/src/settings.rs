//! Standalone configuration. Loading never modifies settings or game save files.
use serde::{Deserialize, Serialize};
use std::{
    fs, io,
    path::{Path, PathBuf},
};

pub const MOD_ID: &str = "kulcr.terrain-persistence";

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Settings {
    pub respawn_ores: bool,
    pub ore_respawn_seconds: u64,
    pub extra_ore_materials: Vec<u8>,
    /// All players must be farther than this distance in world metres.
    pub ore_player_exclusion_radius: f64,
    pub respawn_chests: bool,
    pub chest_respawn_seconds: u64,
    /// All world-placed pickups; never player drops or generated breakage drops.
    pub respawn_lootables: bool,
    pub lootable_respawn_seconds: u64,
}
impl Default for Settings {
    fn default() -> Self {
        Self {
            respawn_ores: true,
            ore_respawn_seconds: 1800,
            extra_ore_materials: Vec::new(),
            ore_player_exclusion_radius: 32.0,
            respawn_chests: false,
            chest_respawn_seconds: 1800,
            respawn_lootables: false,
            lootable_respawn_seconds: 1800,
        }
    }
}
impl Settings {
    pub fn load(path: impl AsRef<Path>) -> io::Result<Self> {
        let settings = match fs::read_to_string(path) {
            Ok(text) => toml::from_str::<Self>(&text).map_err(io::Error::other)?,
            Err(e) if e.kind() == io::ErrorKind::NotFound => Self::default(),
            Err(e) => return Err(e),
        };
        settings.validate()?;
        Ok(settings)
    }
    pub fn validate(&self) -> io::Result<()> {
        if [
            self.ore_respawn_seconds,
            self.chest_respawn_seconds,
            self.lootable_respawn_seconds,
        ]
        .iter()
        .any(|&v| !(1..=31_536_000).contains(&v))
        {
            return Err(invalid(
                "respawn delays must be between 1 and 31536000 seconds",
            ));
        }
        if self
            .extra_ore_materials
            .iter()
            .any(|&v| !(1..=127).contains(&v))
        {
            return Err(invalid("extra ore material IDs must be between 1 and 127"));
        }
        if !self.ore_player_exclusion_radius.is_finite() || self.ore_player_exclusion_radius < 0.0 {
            return Err(invalid(
                "ore player exclusion radius must be finite and nonnegative",
            ));
        }
        Ok(())
    }
}
fn invalid(message: &str) -> io::Error {
    io::Error::new(io::ErrorKind::InvalidData, message)
}

/// Existing world-scoped mod paths, independent of the old loader.
#[derive(Clone, Debug)]
pub struct Paths {
    pub data: PathBuf,
    pub settings: PathBuf,
    pub terrain: PathBuf,
    pub ores: PathBuf,
    pub world_key: String,
}
impl Paths {
    pub fn for_world(save_directory: impl AsRef<Path>, world_key: &str) -> io::Result<Self> {
        if world_key.is_empty()
            || world_key == "."
            || world_key == ".."
            || world_key.chars().any(|c| {
                c.is_control() || matches!(c, '/' | '\\' | ':' | '*' | '?' | '"' | '<' | '>' | '|')
            })
        {
            return Err(invalid(
                "world key must be a single safe filename component",
            ));
        }
        let parent = save_directory.as_ref();
        let data = parent.join(format!("{world_key}-mod-data")).join(MOD_ID);
        Ok(Self {
            settings: parent
                .join(format!("{world_key}-mod-settings"))
                .join(MOD_ID)
                .join("settings.toml"),
            terrain: data.join("terrain-delta"),
            ores: data.join("ore-respawn"),
            data,
            world_key: world_key.to_owned(),
        })
    }
    /// World configuration takes precedence. Legacy global configuration is a
    /// read-only fallback, retained untouched for rollback.
    pub fn load_settings(&self) -> io::Result<Settings> {
        self.load_settings_with_legacy(
            &std::env::current_dir()?
                .join("mod-configs")
                .join(format!("{MOD_ID}.toml")),
        )
    }
    pub fn load_settings_with_legacy(&self, legacy: &Path) -> io::Result<Settings> {
        match fs::metadata(&self.settings) {
            Ok(_) => Settings::load(&self.settings),
            Err(e) if e.kind() == io::ErrorKind::NotFound => Settings::load(legacy),
            Err(e) => Err(e),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn old_partial_configuration_keeps_safe_defaults() {
        let s: Settings = toml::from_str(
            "respawn_ores = false\nore_respawn_seconds = 90\nextra_ore_materials = [25]\n",
        )
        .unwrap();
        s.validate().unwrap();
        assert!(!s.respawn_ores);
        assert_eq!(s.ore_respawn_seconds, 90);
        assert!(!s.respawn_chests && !s.respawn_lootables);
        assert_eq!(s.ore_player_exclusion_radius, 32.0);
    }
    #[test]
    fn unsafe_paths_and_invalid_timers_are_rejected() {
        for key in ["", "..", "../world", "world\\file", "C:world"] {
            assert!(Paths::for_world("saves", key).is_err());
        }
        let mut s = Settings::default();
        s.ore_respawn_seconds = 0;
        assert!(s.validate().is_err());
        s.ore_respawn_seconds = 1800;
        s.ore_player_exclusion_radius = f64::NAN;
        assert!(s.validate().is_err());
    }
    #[test]
    fn world_settings_override_legacy_without_writing_files() {
        let root = std::env::temp_dir().join(format!(
            "standalone-settings-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        fs::create_dir_all(&root).unwrap();
        let paths = Paths::for_world(&root, "world0").unwrap();
        let legacy = root.join("legacy.toml");
        fs::write(&legacy, "ore_respawn_seconds = 75\n").unwrap();
        assert_eq!(
            paths
                .load_settings_with_legacy(&legacy)
                .unwrap()
                .ore_respawn_seconds,
            75
        );
        assert!(!paths.data.exists());
        assert!(!paths.settings.exists());
        fs::create_dir_all(paths.settings.parent().unwrap()).unwrap();
        fs::write(&paths.settings, "ore_respawn_seconds = 45\n").unwrap();
        assert_eq!(
            paths
                .load_settings_with_legacy(&legacy)
                .unwrap()
                .ore_respawn_seconds,
            45
        );
        fs::write(&paths.settings, "ore_respawn_seconds = 0\n").unwrap();
        assert!(paths.load_settings_with_legacy(&legacy).is_err());
        assert_eq!(
            fs::read_to_string(&legacy).unwrap(),
            "ore_respawn_seconds = 75\n"
        );
        fs::remove_dir_all(root).unwrap();
    }
}

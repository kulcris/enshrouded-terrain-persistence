# Enshrouded Terrain Persistence (standalone)

Keep terrain edits across server restarts, including outside Flame Altar claims.

Standalone Windows dedicated-server mod. It does not require Enshwick or another mod loader. No client installation is needed.

**Experimental — expect bugs.** This mod is vibe-coded with AI assistance. Back up your world before using it. Terrain persistence, material regeneration, chest refills, and world-item respawns have been tested on a local dedicated server. Testing has been limited: extensive terrain changes, large servers, and heavily modified worlds have not been tested.

The standalone release uses runtime signatures rather than fixed executable addresses. Game updates can still break compatibility; this is not a guarantee of support for every game version.

## Install or update

1. Stop the server and back up the save folder and existing mod data/settings.
2. Extract the release ZIP beside `enshrouded_server.exe`.
3. Replace the old `powrprof.dll`, then start the server.

The package contains only `powrprof.dll`, `README.md`, `LICENSE`, and third-party notices. It cannot coexist with another mod using `powrprof.dll`. This DLL does not load Enshwick; older Enshwick files are not needed or automatically removed. Mods that depend on Enshwick will not be loaded by this package.

## Terrain and optional timers

Mined materials other than dirt and ordinary stone—including flint, coal, salt, ores, and clay—return after **30 minutes** by default. Dirt, ordinary stone, and player building blocks remain saved.

Chest and world-placed pickup/node timers are optional and **off by default**. World-placed pickups are not limited to bandages. Player drops, tree/object-generated physics drops, storage, corpses, enemies, and nodes inside Flame Altar claims are excluded. Timers do not copy inventories or delay vanilla resets.

Create or edit this file under the server's configured `saveDirectory` (usually `savegame`). Create the folders if they do not exist:

```text
savegame/world0-mod-settings/kulcr.terrain-persistence/settings.toml
```

```toml
respawn_ores = true
ore_respawn_seconds = 1800
extra_ore_materials = []
ore_player_exclusion_radius = 32.0
respawn_chests = false
chest_respawn_seconds = 1800
respawn_lootables = false
lootable_respawn_seconds = 1800
```

Set `respawn_ores = false` to preserve mined resource cuts instead of regenerating them. To enable either optional feature, set `respawn_chests` or `respawn_lootables` to `true`. Each timer is configured independently in seconds. Existing settings are retained when updating; the values above are the defaults for a new installation.

Timers survive restarts and include offline time. Expired material timers wait until every player is more than 32 metres from the deposit; `ore_player_exclusion_radius` controls this distance. Chest and world-item respawns require the area to be loaded, so an expired timer may complete shortly after a player returns. Restart the server after changing settings.

Terrain data is stored at `savegame/world0-mod-data/kulcr.terrain-persistence/terrain-delta/records.redb`, relative to your configured save directory. This release targets the dedicated server's `world0` slot.

## Troubleshooting

Check `terrain-persistence.log` beside the server executable to confirm the mod started and review any compatibility errors. If respawns seem delayed, check the configured timer, whether the area is loaded, and—for materials—whether every player has moved beyond the exclusion radius.

## Migration and backups

Stop the server before replacing the DLL. Keep matching `world0-mod-data` and `world0-mod-settings` backups. Existing journals are imported when supported and retained as rollback copies. Old Enshwick runtime files are not required.

## Removing the mod

Stop the server and remove the standalone `powrprof.dll`. Without it, terrain outside claims follows normal game behavior.

MIT. See [LICENSE](LICENSE) and [THIRD-PARTY-NOTICES.txt](THIRD-PARTY-NOTICES.txt).

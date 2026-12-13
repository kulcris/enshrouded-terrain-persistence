# Terrain Persistence 0.7.0

This release is a standalone `powrprof.dll`; it has no Enshwick runtime or loader dependency. Chest and world-placed pickup/node timers remain optional and disabled by default. World-placed pickups are broader than bandages, while player drops and tree/object-generated drops are excluded.

The package contains only the DLL, README, LICENSE, and third-party notices. Terrain persistence, material regeneration, chest refills, and world-item respawns were tested on a local dedicated server. Respawn searches use nearby-object lookups, and empty-chest discovery runs incrementally to reduce server stalls.

Material regeneration is enabled by default with a 30-minute timer and a 32-metre player exclusion radius. Flint, clay, and other mined materials are included; dirt and ordinary stone are excluded. Existing configuration is retained.

**Experimental — expect bugs.** This mod is vibe-coded with AI assistance. Testing has not covered extensive terrain changes, large servers, or heavily modified worlds. Runtime signatures reduce reliance on fixed addresses, but game updates can still break compatibility.

Back up the save and settings folders, stop the server, replace the old `powrprof.dll`, and restart. Do not run alongside another `powrprof.dll` proxy. Existing Enshwick files are not required or loaded, but are not automatically deleted.

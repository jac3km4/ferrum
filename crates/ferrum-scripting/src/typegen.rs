//! Single-source-of-truth `scripts/types/engine.d.luau` static type generator.

use std::fmt::Write;

/// Named parameter in a registered engine ABI function signature.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct AbiParam {
    pub name: &'static str,
    pub luau_type: &'static str,
}

/// Metadata descriptor registered alongside every Rust->Luau `engine.*` ABI method.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct AbiSignature {
    pub namespace: &'static str,
    pub name: &'static str,
    pub doc: &'static str,
    pub params: &'static [AbiParam],
    pub returns: &'static str,
}

/// Declarative registration macro for one Rust->Luau `engine.*` ABI method.
macro_rules! engine_abi {
    ($namespace:expr, $name:expr, $doc:expr, [$(($param:expr, $ty:expr)),* $(,)?], $returns:expr $(,)?) => {
        AbiSignature {
            namespace: $namespace,
            name: $name,
            doc: $doc,
            params: &[$(AbiParam { name: $param, luau_type: $ty }),*],
            returns: $returns,
        }
    };
}

/// Canonical list of all Rust-exported `engine.*` ABI methods.
pub const ENGINE_ABI_SIGNATURES: &[AbiSignature] = &[
    // Top-level engine queries
    engine_abi!(
        "",
        "game_version",
        "Returns active Gothic ruleset identifier (\"g1\" or \"g2\").",
        [],
        "\"g1\" | \"g2\"",
    ),
    // Clock
    engine_abi!(
        "clock",
        "day",
        "Zero-based in-game day counter.",
        [],
        "number",
    ),
    engine_abi!(
        "clock",
        "hour",
        "Current hour of day (0..23).",
        [],
        "number",
    ),
    engine_abi!(
        "clock",
        "minute",
        "Current minute of the current hour (0..59).",
        [],
        "number",
    ),
    // World spatial queries
    engine_abi!(
        "world",
        "find_waypoint",
        "Looks up a WayNet waypoint by name; returns (id, position, direction) or nil.",
        [("name", "string")],
        "(WaypointId?, vector?, vector?)",
    ),
    engine_abi!(
        "world",
        "waypoint_pos",
        "Returns (position, direction) for a WaypointId, or nil.",
        [("id", "WaypointId")],
        "(vector?, vector?)",
    ),
    engine_abi!(
        "world",
        "waypoint_name",
        "Returns the WayNet waypoint name for a WaypointId, or nil.",
        [("id", "WaypointId")],
        "string?",
    ),
    engine_abi!(
        "world",
        "nearest_waypoint",
        "Finds the nearest WayNet waypoint to `pos`; returns (id, position) or nil.",
        [("pos", "vector")],
        "(WaypointId?, vector?)",
    ),
    engine_abi!(
        "world",
        "find_path",
        "Runs A* pathfinding on WayNet between `from_wp` and `to_wp`; returns ordered WaypointIds.",
        [("from_wp", "WaypointId"), ("to_wp", "WaypointId")],
        "{ WaypointId }",
    ),
    engine_abi!(
        "world",
        "find_free_point",
        "Finds nearest unlocked FreePoint matching `prefix` within `max_dist` meters.",
        [
            ("origin", "vector"),
            ("prefix", "string"),
            ("max_dist", "number"),
            ("requester", "EntityId"),
            ("exclude", "number?")
        ],
        "(number?, vector?, vector?)",
    ),
    engine_abi!(
        "world",
        "acquire_free_point",
        "Exclusively locks FreePoint `id` for `requester`; returns true on success.",
        [("id", "number"), ("requester", "EntityId")],
        "boolean",
    ),
    engine_abi!(
        "world",
        "release_free_point",
        "Releases FreePoint `id` if currently held by `requester`.",
        [("id", "number"), ("requester", "EntityId")],
        "boolean",
    ),
    engine_abi!(
        "world",
        "waypoint_neighbors",
        "Returns names of WayNet waypoints directly connected to `id`.",
        [("id", "WaypointId")],
        "{ string }",
    ),
    engine_abi!(
        "world",
        "find_vob",
        "Finds the first matching interactive VOB by scheme/tag name; optionally skips locked VOBs.",
        [("name", "string"), ("unlocked_only", "boolean?")],
        "VobId?",
    ),
    engine_abi!(
        "world",
        "inventory",
        "Returns live inventory/item slots for an actor instance or container VobId.",
        [("actor", "InstanceId?"), ("vob_id", "VobId?")],
        "{ { item: EntityId, name: string, visual: string, stack_count: number, equipped: boolean, symbol: number, item_type: number, mainflag: number, equip_slot: string } }",
    ),
    engine_abi!(
        "world",
        "vob_inventory",
        "Returns live inventory/item rows stored inside a container VobId.",
        [("vob_id", "VobId")],
        "{ { item: EntityId, name: string, symbol: number, stack_count: number } }",
    ),
    engine_abi!(
        "world",
        "music_zone",
        "Returns (active_prefix, default_prefix) for the audio zone at pos.",
        [("pos", "vector")],
        "(string?, string?)",
    ),
    engine_abi!(
        "world",
        "has_los",
        "Returns true if no solid geometry blocks line of sight between `from` and `to`.",
        [("from", "vector"), ("to", "vector")],
        "boolean",
    ),
    // Authoritative ECS relationship queries
    engine_abi!(
        "rel",
        "item_count",
        "Returns total stack count of item symbol owned by actor instance.",
        [("owner", "InstanceId"), ("symbol", "number")],
        "number",
    ),
    engine_abi!(
        "rel",
        "has_item",
        "Returns true when actor instance owns at least one of item symbol.",
        [("owner", "InstanceId"), ("symbol", "number")],
        "boolean",
    ),
    engine_abi!(
        "rel",
        "vob_item_count",
        "Returns total stack count of item symbol stored in a container VobId.",
        [("vob_id", "VobId"), ("symbol", "number")],
        "number",
    ),
    // Daedalus VM bridge
    engine_abi!(
        "vm",
        "call",
        "Calls a Daedalus function by name inside `slot` (e.g. \"gothic\").",
        [
            ("slot", "string"),
            ("fn_name", "string"),
            ("args", "{ any }?")
        ],
        "any",
    ),
    engine_abi!(
        "vm",
        "call_by_id",
        "Calls a Daedalus function by numeric SymbolId inside `slot`.",
        [
            ("slot", "string"),
            ("symbol_id", "number"),
            ("args", "{ any }?")
        ],
        "any",
    ),
    engine_abi!(
        "vm",
        "call_scoped",
        "Calls a Daedalus function by numeric SymbolId with temporary SELF/OTHER/VICTIM scope overrides.",
        [
            ("slot", "string"),
            ("symbol_id", "number"),
            ("args", "{ any }?"),
            ("self_inst", "InstanceId?"),
            ("other_inst", "InstanceId?"),
            ("victim_inst", "InstanceId?")
        ],
        "any",
    ),
    engine_abi!(
        "vm",
        "find_symbol",
        "Resolves a Daedalus symbol name to its numeric SymbolId, or nil.",
        [("slot", "string"), ("name", "string")],
        "number?",
    ),
    engine_abi!(
        "vm",
        "instantiate",
        "Allocates and constructs a Daedalus INSTANCE by symbol name.",
        [("slot", "string"), ("symbol_name", "string")],
        "InstanceId?",
    ),
    engine_abi!(
        "vm",
        "instantiate_by_id",
        "Allocates and constructs a Daedalus INSTANCE by numeric SymbolId.",
        [("slot", "string"), ("symbol_id", "number")],
        "InstanceId?",
    ),
    engine_abi!(
        "vm",
        "symbol_name",
        "Returns the uppercase name of a Daedalus SymbolId, or nil.",
        [("slot", "string"), ("symbol_id", "number")],
        "string?",
    ),
    engine_abi!(
        "vm",
        "instance_symbol",
        "Returns the numeric SymbolId of a live InstanceId, or nil.",
        [("slot", "string"), ("inst", "InstanceId")],
        "number?",
    ),
    engine_abi!(
        "vm",
        "get_int",
        "Reads an integer member field element on `inst`.",
        [
            ("slot", "string"),
            ("inst", "InstanceId"),
            ("member", "string"),
            ("index", "number?")
        ],
        "number?",
    ),
    engine_abi!(
        "vm",
        "set_int",
        "Writes an integer member field element on `inst`.",
        [
            ("slot", "string"),
            ("inst", "InstanceId"),
            ("member", "string"),
            ("value", "number"),
            ("index", "number?")
        ],
        "boolean",
    ),
    engine_abi!(
        "vm",
        "get_string",
        "Reads a string member field element on `inst`.",
        [
            ("slot", "string"),
            ("inst", "InstanceId"),
            ("member", "string"),
            ("index", "number?")
        ],
        "string?",
    ),
    engine_abi!(
        "vm",
        "set_string",
        "Writes a string member field element on `inst`.",
        [
            ("slot", "string"),
            ("inst", "InstanceId"),
            ("member", "string"),
            ("value", "string"),
            ("index", "number?")
        ],
        "boolean",
    ),
    engine_abi!(
        "vm",
        "get_global_instance",
        "Reads a global Daedalus INSTANCE variable (e.g. \"SELF\", \"HERO\").",
        [("slot", "string"), ("name", "string")],
        "InstanceId?",
    ),
    engine_abi!(
        "vm",
        "get_global_int_array",
        "Reads a global Daedalus INT array symbol (e.g. \"GIL_ATTITUDES\") as a 1-based table.",
        [("slot", "string"), ("name", "string")],
        "{ number }?",
    ),
    engine_abi!(
        "vm",
        "set_global_instance",
        "Writes a global Daedalus INSTANCE variable (e.g. \"HERO\").",
        [
            ("slot", "string"),
            ("name", "string"),
            ("inst", "InstanceId?")
        ],
        "boolean",
    ),
    engine_abi!(
        "vm",
        "get_npc_infos",
        "Returns indexed C_INFO entries for NPC symbol `npc_sym`.",
        [("slot", "string"), ("npc_sym", "number")],
        "{ { symbol: number, npc_symbol: number, instance: InstanceId, nr: number, important: boolean, permanent: boolean, condition: number, information: number, description: string } }",
    ),
    // Deferred EngineCommands
    engine_abi!(
        "cmd",
        "spawn_actor",
        "Enqueues spawning an ECS actor for Daedalus `inst` at world `pos` (meters) and `yaw`.",
        [
            ("inst", "InstanceId"),
            ("pos", "vector"),
            ("yaw", "number"),
            ("waypoint", "WaypointId?"),
            ("guild", "number?"),
            ("is_human", "boolean?")
        ],
        "()",
    ),
    engine_abi!(
        "cmd",
        "spawn_item",
        "Enqueues spawning a world item for Daedalus `inst` at `pos` (meters).",
        [
            ("inst", "InstanceId"),
            ("pos", "vector"),
            ("count", "number?")
        ],
        "()",
    ),
    engine_abi!(
        "cmd",
        "set_instance_visual",
        "Records the `.MDS`/`.MSB` model script visual for Daedalus `inst`.",
        [("inst", "InstanceId"), ("mds", "string")],
        "()",
    ),
    engine_abi!(
        "cmd",
        "set_instance_body_visual",
        "Records body/head meshes and body/head/teeth texture indices for Daedalus `inst`.",
        [
            ("inst", "InstanceId"),
            ("body", "string"),
            ("head", "string"),
            ("body_tex", "number"),
            ("body_color", "number"),
            ("head_tex", "number"),
            ("teeth_tex", "number")
        ],
        "()",
    ),
    engine_abi!(
        "cmd",
        "set_instance_scale",
        "Records non-uniform model scale vector for Daedalus `inst`.",
        [("inst", "InstanceId"), ("scale", "vector")],
        "()",
    ),
    engine_abi!(
        "cmd",
        "give_instance_item",
        "Adds `count` copies of item `item_symbol` to `owner`'s inventory.",
        [
            ("owner", "InstanceId"),
            ("item_symbol", "number"),
            ("count", "number")
        ],
        "()",
    ),
    engine_abi!(
        "cmd",
        "equip_instance_item",
        "Equips item `item_symbol` on `owner`.",
        [("owner", "InstanceId"), ("item_symbol", "number")],
        "()",
    ),
    engine_abi!(
        "cmd",
        "print",
        "Emits a gameplay message to the HUD/log.",
        [("text", "string")],
        "()",
    ),
    engine_abi!(
        "cmd",
        "play_sfx",
        "Plays a 2D or 3D spatial sound effect by SFX.DAT name.",
        [("name", "string"), ("pos", "vector?"), ("range", "number?")],
        "()",
    ),
    engine_abi!(
        "cmd",
        "play_voice",
        "Starts a dialogue voice clip for `speaker`.",
        [("speaker", "EntityId"), ("wav", "string")],
        "()",
    ),
    engine_abi!(
        "cmd",
        "show_subtitle",
        "Displays or clears the dialogue subtitle banner.",
        [
            ("speaker", "string?"),
            ("text", "string?"),
            ("is_hero", "boolean?")
        ],
        "()",
    ),
    engine_abi!(
        "cmd",
        "set_dialog_choices",
        "Updates the active dialogue choice list.",
        [(
            "choices",
            "{ { index: number, label: string, important: boolean } }"
        )],
        "()",
    ),
    engine_abi!(
        "cmd",
        "set_active_panel",
        "Switches the active modal UI panel (\"none\", \"dialog\", \"inventory\", ...).",
        [("panel", "string")],
        "()",
    ),
    engine_abi!(
        "cmd",
        "play_anim",
        "Starts a skeletal animation clip on `entity`.",
        [
            ("entity", "EntityId"),
            ("name", "string"),
            ("layer", "number?"),
            ("force", "boolean?")
        ],
        "()",
    ),
    engine_abi!(
        "cmd",
        "stop_anim",
        "Stops the animation layer on `entity` (all layers when omitted).",
        [("entity", "EntityId"), ("layer", "number?")],
        "()",
    ),
    engine_abi!(
        "cmd",
        "start_morph",
        "Starts a facial/lip-sync morph animation on `entity`.",
        [
            ("entity", "EntityId"),
            ("anim", "string"),
            ("duration_ms", "number?")
        ],
        "()",
    ),
    engine_abi!(
        "cmd",
        "teleport",
        "Teleports `entity` immediately to `pos` (meters) and `yaw` (radians).",
        [("entity", "EntityId"), ("pos", "vector"), ("yaw", "number")],
        "()",
    ),
    engine_abi!(
        "cmd",
        "set_move_intent",
        "Sets locomotion velocity direction, speed (m/s), and facing yaw for `entity`.",
        [
            ("entity", "EntityId"),
            ("dir", "vector"),
            ("speed", "number"),
            ("turn_yaw", "number")
        ],
        "()",
    ),
    engine_abi!(
        "cmd",
        "set_focus",
        "Sets or clears the active focus target for `actor`.",
        [("actor", "EntityId"), ("target", "EntityId?")],
        "()",
    ),
    engine_abi!(
        "cmd",
        "trigger_vob",
        "Fires a named VOB trigger in the world trigger graph.",
        [
            ("target_name", "string"),
            ("sender", "EntityId?"),
            ("kind", "string?")
        ],
        "()",
    ),
    engine_abi!(
        "cmd",
        "push_overlay",
        "Pushes a temporary `.MDS` overlay animation on `entity`.",
        [
            ("entity", "EntityId"),
            ("mds", "string"),
            ("duration_ms", "number?")
        ],
        "()",
    ),
    engine_abi!(
        "cmd",
        "pop_overlay",
        "Removes a named `.MDS` overlay animation from `entity`.",
        [("entity", "EntityId"), ("mds", "string")],
        "()",
    ),
    engine_abi!(
        "cmd",
        "launch_projectile",
        "Launches a swept projectile (`arrow`, `bolt`, or `spell`) with initial velocity.",
        [
            ("owner", "EntityId"),
            ("origin", "vector"),
            ("velocity", "vector"),
            ("kind", "string")
        ],
        "()",
    ),
    engine_abi!(
        "cmd",
        "spawn_pfx",
        "Spawns a `ParticleFx.dat` emitter at a world position or attached to an entity.",
        [
            ("name", "string"),
            ("pos", "vector"),
            ("entity", "EntityId?")
        ],
        "()",
    ),
    engine_abi!(
        "cmd",
        "spawn_vfx",
        "Spawns a multi-stage `VisualFx.dat` effect between caster and optional target.",
        [
            ("name", "string"),
            ("caster", "EntityId"),
            ("target", "EntityId?")
        ],
        "()",
    ),
    engine_abi!(
        "cmd",
        "advance_time",
        "Advances the in-game world clock by `seconds` (e.g. sleeping in a bed).",
        [("seconds", "number")],
        "()",
    ),
    engine_abi!(
        "cmd",
        "set_occupying",
        "Sets or clears the interactive object occupied by `actor`.",
        [("actor", "EntityId"), ("target", "EntityId?")],
        "()",
    ),
    engine_abi!(
        "cmd",
        "despawn",
        "Despawns the instance-backed ECS entity.",
        [("entity", "EntityId")],
        "()",
    ),
    engine_abi!(
        "cmd",
        "transfer_inventory",
        "Moves an item entity into another actor's inventory.",
        [("item", "EntityId"), ("new_owner", "EntityId")],
        "()",
    ),
    engine_abi!(
        "cmd",
        "drop_item",
        "Removes an item from inventory and places it at world `pos`.",
        [("item", "EntityId"), ("pos", "vector")],
        "()",
    ),
    engine_abi!(
        "cmd",
        "equip_item",
        "Equips an existing item entity on `actor` in `slot`.",
        [
            ("actor", "EntityId"),
            ("item", "EntityId"),
            ("slot", "string")
        ],
        "()",
    ),
    engine_abi!(
        "cmd",
        "unequip_item",
        "Unequips an item entity from `actor`.",
        [("actor", "EntityId"), ("item", "EntityId")],
        "()",
    ),
    engine_abi!(
        "cmd",
        "set_camera_mode",
        "Switches the active `Camera.dat` camera mode.",
        [("mode", "string")],
        "()",
    ),
    engine_abi!(
        "cmd",
        "set_music_theme",
        "Forces a music theme by name with optional transition timing.",
        [("theme", "string"), ("transition", "string?")],
        "()",
    ),
    // World read-on-demand queries
    engine_abi!(
        "world",
        "hero_pose",
        "Returns (inst?, pos, forward, motor_state, yaw) for the live Hero entity.",
        [],
        "(InstanceId?, vector?, vector?, string?, number?)",
    ),
    engine_abi!(
        "world",
        "actor_pose",
        "Returns (pos, yaw, velocity, motor_state, occupying_vob?) for an actor instance.",
        [("inst", "InstanceId")],
        "(vector?, number?, vector?, string?, number?)",
    ),
    engine_abi!(
        "world",
        "query_sphere",
        "Queries actors/VOBs/items inside a world-space sphere using the ECS BVH snapshot.",
        [
            ("center", "vector"),
            ("radius", "number"),
            ("mask", "string | number?")
        ],
        "{ { kind: string, id: number, pos: vector, dist: number, name: string?, is_human: boolean?, hp: number?, max_hp: number?, scheme: string? } }",
    ),
    engine_abi!(
        "world",
        "query_weapon_arc",
        "Returns actors inside a horizontal weapon arc sorted by distance.",
        [
            ("origin", "vector"),
            ("fwd", "vector"),
            ("range", "number"),
            ("arc_deg", "number"),
            ("exclude", "number?")
        ],
        "{ { inst: InstanceId, id: number, dist: number, angle: number } }",
    ),
    engine_abi!(
        "world",
        "vob_info",
        "Reads scheme/class/focus/bounds/state/lock/trigger metadata for a VobId.",
        [("vob_id", "number")],
        "(string?, string?, string?, vector?, number?, number?, number?, number?, boolean?, string?, string?, string?, string?)",
    ),
    engine_abi!(
        "world",
        "sector_at",
        "Returns the BSP SectorId containing world-space pos, or nil outdoors.",
        [("pos", "vector")],
        "SectorId?",
    ),
    engine_abi!(
        "world",
        "sector_name",
        "Returns the BSP sector name for a SectorId, or nil.",
        [("id", "SectorId")],
        "string?",
    ),
    // Cutscene subtitle lookup
    engine_abi!(
        "cutscene",
        "lookup",
        "Resolves an OU.BIN dialogue key to (text, wav_name) or nil.",
        [("key", "string")],
        "(string?, string?)",
    ),
    // Cached/fast Daedalus VM helpers
    engine_abi!(
        "vm",
        "resolve_member",
        "Resolves (class, member) to a reusable MemberId for get_int_fast.",
        [
            ("slot", "string"),
            ("class_name", "string"),
            ("member", "string")
        ],
        "MemberId?",
    ),
    engine_abi!(
        "vm",
        "get_int_fast",
        "Reads an INT/function field element using a pre-resolved MemberId.",
        [
            ("slot", "string"),
            ("inst", "InstanceId"),
            ("member_id", "MemberId"),
            ("idx", "number?")
        ],
        "number?",
    ),
    engine_abi!(
        "vm",
        "get_actor_combat_stats",
        "Reads HP/mana/attributes/protections/guild/level in one crossing.",
        [("inst", "InstanceId")],
        "{ [string]: number }",
    ),
    engine_abi!(
        "vm",
        "call_item_use",
        "Calls C_ITEM.on_state[state] with SELF=item and OTHER=actor.",
        [
            ("actor", "InstanceId"),
            ("item", "InstanceId"),
            ("state", "number")
        ],
        "any",
    ),
    // Thin declarative UI wrapper over UiPatch
    engine_abi!(
        "ui",
        "set_panel",
        "Sets the active modal panel and optional generic PanelContent table.",
        [
            ("panel", "string"),
            (
                "content",
                "{ title: string?, background_key: string?, rows: { { label: string, style: string? } }? }?"
            )
        ],
        "()",
    ),
    engine_abi!(
        "ui",
        "set_subtitle",
        "Shows or clears the dialogue subtitle banner.",
        [
            ("speaker", "string?"),
            ("text", "string?"),
            ("is_hero", "boolean?")
        ],
        "()",
    ),
    engine_abi!(
        "ui",
        "set_focus_prompt",
        "Shows or clears the focus prompt with optional hint and HP fraction.",
        [
            ("label", "string?"),
            ("hint", "string?"),
            ("hp_frac", "number?")
        ],
        "()",
    ),
    engine_abi!(
        "ui",
        "set_dialog_choices",
        "Replaces the active dialogue choice rows.",
        [(
            "rows",
            "{ { index: number, label: string, important: boolean? } }"
        )],
        "()",
    ),
    engine_abi!(
        "ui",
        "set_stat_bar",
        "Updates a HUD stat bar (id, current, max, visible?).",
        [
            ("id", "string"),
            ("cur", "number"),
            ("max", "number"),
            ("visible", "boolean?")
        ],
        "()",
    ),
    engine_abi!(
        "ui",
        "set_quest_log",
        "Replaces quest log entries.",
        [(
            "entries",
            "{ { topic: string, status: string, notes: { string } } }"
        )],
        "()",
    ),
    engine_abi!(
        "ui",
        "set_character_stats",
        "Replaces character sheet stat key/value pairs.",
        [(
            "pairs",
            "{ { key: string, value: string } } | { [string]: any }"
        )],
        "()",
    ),
    engine_abi!(
        "ui",
        "set_inventory",
        "Replaces inventory slots and optionally selects a slot index.",
        [
            (
                "slots",
                "{ { item: number?, name: string, visual: string?, stack_count: number, equipped: boolean } }"
            ),
            ("selected", "number?")
        ],
        "()",
    ),
    engine_abi!(
        "ui",
        "set_trade_offer",
        "Replaces the container/trade offer slots.",
        [(
            "slots",
            "{ { item: number?, name: string, visual: string?, stack_count: number, equipped: boolean } }"
        )],
        "()",
    ),
    engine_abi!(
        "ui",
        "set_menu_items",
        "Replaces pause-menu entries.",
        [(
            "items",
            "{ { id: string, label: string, enabled: boolean } }"
        )],
        "()",
    ),
    engine_abi!(
        "ui",
        "menu_items",
        "Returns the active menu entries loaded from MENU.DAT.",
        [],
        "{ { id: string, label: string, enabled: boolean } }",
    ),
    engine_abi!(
        "ui",
        "toast",
        "Pushes a transient HUD toast message.",
        [("text", "string")],
        "()",
    ),
    // Additional mechanical ECS/audio/camera commands
    engine_abi!(
        "cmd",
        "set_health_bar",
        "Updates an actor's health bar/HP state without owning damage rules.",
        [
            ("entity", "EntityId"),
            ("hp", "number"),
            ("max_hp", "number?"),
            ("unconscious", "boolean?")
        ],
        "()",
    ),
    engine_abi!(
        "cmd",
        "set_vob_state",
        "Sets an interactive VOB's state and optional lock flag by VobId.",
        [
            ("vob_id", "number"),
            ("state", "number"),
            ("locked", "boolean?")
        ],
        "()",
    ),
    engine_abi!(
        "cmd",
        "set_lockpick_active",
        "Notifies the game that lockpicking input capture is active.",
        [("active", "boolean")],
        "()",
    ),
    engine_abi!(
        "cmd",
        "consume_item",
        "Consumes one stack from an owned item entity (despawning the last unit).",
        [("entity", "EntityId")],
        "()",
    ),
    engine_abi!(
        "cmd",
        "remove_inventory_item",
        "Removes up to count copies of item symbol from an actor's ECS inventory.",
        [
            ("owner", "EntityId"),
            ("symbol", "number"),
            ("count", "number")
        ],
        "()",
    ),
    engine_abi!(
        "cmd",
        "give_vob_item",
        "Adds item symbol copies into a container VOB's ECS inventory.",
        [
            ("vob_id", "VobId"),
            ("item_symbol", "number"),
            ("count", "number")
        ],
        "()",
    ),
    engine_abi!(
        "cmd",
        "transfer_item_to_vob",
        "Moves an item entity into a container VOB inventory.",
        [("item", "EntityId"), ("vob_id", "number")],
        "()",
    ),
    engine_abi!(
        "cmd",
        "enter_ladder",
        "Attaches actor to a ladder VOB by VobId.",
        [("actor", "EntityId"), ("vob_id", "number")],
        "()",
    ),
    engine_abi!(
        "cmd",
        "exit_ladder",
        "Detaches actor from its current ladder.",
        [("actor", "EntityId")],
        "()",
    ),
    engine_abi!(
        "cmd",
        "stop_voice",
        "Stops any dialogue voice playing for speaker, including queued clips.",
        [("speaker", "EntityId")],
        "()",
    ),
    engine_abi!(
        "cmd",
        "set_weapon_drawn",
        "Sets weapon draw/sheath state and optional combat slot.",
        [
            ("actor", "EntityId"),
            ("drawn", "boolean"),
            ("slot", "string?")
        ],
        "()",
    ),
    engine_abi!(
        "cmd",
        "set_camera_rig",
        "Applies a camera mode/rig policy table from Luau.",
        [(
            "spec",
            "{ mode: string?, min_distance: number?, max_distance: number?, desired_distance: number?, target_offset: vector?, pitch: number?, yaw_offset: number?, collision: boolean? }"
        )],
        "()",
    ),
    engine_abi!(
        "cmd",
        "set_music_directive",
        "Requests a DirectMusic segment/volume/timing/embellishment transition.",
        [
            ("file", "string?"),
            ("volume", "number?"),
            ("timing", "string?"),
            ("embellishment", "string?")
        ],
        "()",
    ),
    engine_abi!(
        "cmd",
        "set_music_policy",
        "Sets structured adaptive music zone/default/urgency/volume policy.",
        [
            ("zone_prefix", "string?"),
            ("default_prefix", "string?"),
            ("urgency", "string"),
            ("volume", "number?")
        ],
        "()",
    ),
    engine_abi!(
        "cmd",
        "console_output",
        "Appends a line to the developer console output buffer.",
        [("text", "string")],
        "()",
    ),
    engine_abi!(
        "cmd",
        "eval_script",
        "Evaluates a sandboxed Luau console REPL line in the active script context.",
        [("code", "string")],
        "()",
    ),
    engine_abi!(
        "cmd",
        "open_menu_screen",
        "Opens a named MENU.DAT screen and publishes its selectable items.",
        [("name", "string")],
        "()",
    ),
    engine_abi!(
        "cmd",
        "set_engine_setting",
        "Applies a console/menu engine setting (clock, weather, gizmos, render_preset, app_exit).",
        [("setting", "string"), ("value", "any?")],
        "()",
    ),
];

/// Emits canonical `--!strict` Luau declaration source for `scripts/types/engine.d.luau`.
pub fn emit_definitions(signatures: &[AbiSignature]) -> String {
    let mut out = String::new();
    let _ = writeln!(out, "--!strict");
    let _ = writeln!(
        out,
        "-- Auto-generated by ferrum-scripting::typegen::emit_definitions(). Do not edit manually."
    );
    let _ = writeln!(out);
    let _ = writeln!(out, "export type EntityId = number");
    let _ = writeln!(out, "export type InstanceId = number");
    let _ = writeln!(out, "export type WaypointId = number");
    let _ = writeln!(out, "export type SectorId = number");
    let _ = writeln!(out, "export type VobId = number");
    let _ = writeln!(out, "export type MemberId = number");
    let _ = writeln!(out);
    let _ = writeln!(out, "export type EngineApi = {{");

    // Collect distinct namespaces in order of first appearance.
    let mut namespaces: Vec<&'static str> = Vec::new();
    for sig in signatures {
        if !namespaces.contains(&sig.namespace) {
            namespaces.push(sig.namespace);
        }
    }

    for &ns in &namespaces {
        if ns.is_empty() {
            for sig in signatures.iter().filter(|s| s.namespace.is_empty()) {
                write_sig(&mut out, "    ", sig);
            }
        } else {
            let _ = writeln!(out, "    {ns}: {{");
            for sig in signatures.iter().filter(|s| s.namespace == ns) {
                write_sig(&mut out, "        ", sig);
            }
            let _ = writeln!(out, "    }},");
        }
    }

    let _ = writeln!(out, "}}");
    let _ = writeln!(out);
    let _ = writeln!(out, "declare engine: EngineApi");
    let _ = writeln!(out);
    out
}

/// Emits the generated global gameplay-state declarations (`scripts/types/state.d.luau`),
/// keeping `scripts/types/engine.d.luau` strictly limited to the Rust engine ABI.
pub fn emit_state_definitions() -> String {
    let mut out = String::from("--!strict\n");
    let _ = writeln!(
        out,
        "-- Auto-generated by ferrum-scripting::typegen::emit_state_definitions(). Do not edit manually."
    );
    out.push('\n');
    out.push_str(STATE_DECLARATIONS.trim_start_matches('\n'));
    out.push_str(RUNTIME_DECLARATIONS);
    out
}

/// Emits the closed gameplay-state type module (`scripts/types/state.luau`) that
/// Luau modules and pure unit tests can import without depending on editor defs.
pub fn emit_state_module() -> String {
    let mut out = String::from(
        "--!strict\n-- Closed gameplay-state record types shared by Luau modules and pure unit tests.\n-- The global `State` declaration lives in scripts/types/state.d.luau.\n\n",
    );
    let declarations = STATE_DECLARATIONS.trim_start_matches('\n');
    let types = declarations
        .rsplit_once("\ndeclare State: ScriptState")
        .map_or(declarations, |(types, _)| types);
    out.push_str(types);
    out.push_str("\n\nreturn {}\n");
    out
}

/// Runtime host globals exposed to the Luau entrypoint and configured by the engine.
const RUNTIME_DECLARATIONS: &str = r"
declare on_world_startup: (world_name: string) -> ()
declare on_tick: (events: { { [string]: any } }) -> ()
declare __ferrum_dispatch_external: (name: string, args: { any }) -> any
declare __ferrum_verbose_externals: boolean

export type ModArgs = { raw: string, words: { string } }
export type ModApi = {
    on_world_startup: (fn: (world_name: string) -> ()) -> (),
    on_tick: (fn: (dt: number, sim_time: number) -> ()) -> (),
    on_event: (event_kind: string, fn: (ev: any) -> boolean?) -> (),
    wrap_external: (name: string, fn: (args: { any }, next_fn: (args: { any }) -> any) -> any) -> (),
    register_command: (name: string, fn: (args: ModArgs) -> string?) -> (),
    extend_rules: (fn: (rules: any) -> any) -> (),
    state: () -> { [string]: any },
}
declare mod_api: ModApi
declare __ferrum_create_mod_api: (mod_id: string) -> ModApi
";

/// Runtime-owned global state declarations shared by the Luau gameplay scripts.
const STATE_DECLARATIONS: &str = r"
export type ScriptRoutineEntry = {
    start_h: number,
    start_m: number,
    stop_h: number,
    stop_m: number,
    state_fn: number,
    waypoint: string,
}

export type ScriptActorRecord = {
    instance: number,
    symbol_id: number,
    name: string,
    waypoint: string,
    skin: number,
    face: number,
    routines: { ScriptRoutineEntry },
    pos: vector?,
    yaw: number?,
    mds: string?,
    body_mesh: string?,
    head_mesh: string?,
    body_tex: number?,
    body_color: number?,
    head_tex: number?,
    teeth_tex: number?,
    armor: number?,
    actor: any?,
    hp: number?,
    max_hp: number?,
    lockpick_talent: number?,
    state: number?,
    prev_state: number?,
    active_routine_idx: number?,
    routine_state_idx: number?,
    last_lod_tick: number?,
    fight_mode: number?,
    drawing_weapon: boolean?,
    ready_weapon: boolean?,
    drawing_spell: boolean?,
    attack_serial: number?,
    last_action: string?,
    target: number?,
    focus: number?,
    active_spell: number?,
    active_spell_level: number?,
    active_spell_cat: number?,
    active_spell_is_scroll: boolean?,
    last_spell: number?,
    last_spell_cat: number?,
    spells: { [number]: number }?,
    mana: number?,
    readied_weapon: number?,
    melee_weapon: number?,
    ranged_weapon: number?,
    walk_mode: number?,
    lod: string?,
    body_state: number?,
    attitude: number?,
    temp_attitude: number?,
    current_fp: number?,
    item_names: { [number]: string }?,
    item_visuals: { [number]: string }?,
    last_far_minute: number?,
    last_state_completed_at: number?,
    next_attack_at: number?,
    object_routine: string?,
    overlay_mds: string?,
    prev_sector: number?,
    protection_blunt: number?,
    protection_edge: number?,
    protection_fire: number?,
    protection_magic: number?,
    protection_point: number?,
    random_ani: any?,
    random_ani_index: number?,
    sector: number?,
    start_aistate: number?,
    strength: number?,
    dexterity: number?,
    talents: { [number | string]: number }?,
    target_prehit: boolean?,
    voice: number?,
    weapon_damage: number?,
    weapon_state: string?,
    is_human: boolean?,
    is_monster: boolean?,
    dead: boolean?,
    unconscious: boolean?,
    notes: { string }?,
    status: string?,
    ta_cs: any?,
}

export type ScriptInfoEntry = {
    symbol: number,
    npc_symbol: number,
    instance: number,
    nr: number,
    important: boolean,
    permanent: boolean,
    condition: number,
    information: number,
    description: string,
    link: number?,
    subchoice: number?,
}

export type ScriptDialogSession = {
    active: boolean,
    npc: number,
    hero: number?,
    subchoice_info: number?,
    info_options: { ScriptInfoEntry },
    waiting_lines: boolean,
    pending_subchoice_info: number?,
    executed_important: { [number]: boolean }?,
    transcript: { any }?,
}

export type ScriptPerceptionRecord = {
    handlers: { [number]: number },
    interval: number,
    last_fired: number,
    last_fired_by: { [number]: number }?,
}

export type ScriptSpellDef = {
    name: string,
    mana_cost: number,
    damage: number,
    damage_type: string,
    projectile: boolean,
    projectile_speed: number,
    gravity: number,
    visual_fx: string,
    stages: { string },
    target_collect: number,
    sfx: string?,
}

export type ScriptState = {
    actors: { [number]: ScriptActorRecord },
    actors_by_symbol: { [number]: number },
    items: { [number]: any },
    item_names: { [number]: string }?,
    c_info_by_npc: { [number]: { any } },
    known_infos: { [string]: boolean },
    dialog_choices: { [number]: { any } },
    dialog_choices_version: number,
    dialog_ui_quiet: boolean,
    last_choice_info_id: number?,
    dialog: ScriptDialogSession?,
    dialog_order_seq: number,
    dialog_transcript: { any },
    active_subtitle: { actor: number, expires_at: number }?,
    svm_instances: { [number]: number },
    ai_queues: { [number]: any },
    ai_barriers: { [number]: number },
    ai_states: { [number]: any },
    last_dialog_poll: number,
    perceptions: { [number]: ScriptPerceptionRecord },
    perc_ranges: { [number]: number },
    perc_events: { any },
    perc_tick_cursor: number?,
    perceptions_revision: number?,
    hero_instance: number?,
    hero_pos: vector?,
    hero_fwd: vector?,
    combat_hits: { any },
    spell_casts: { any },
    spell_defs: { [string]: ScriptSpellDef },
    ruleset: string,
    sim_time: number,
    ticks: number,
    world_name: string,
    actors_revision: number,
    active_queue_actors: { [number]: boolean },
    focus_target: any?,
    hero_melee: any?,
    hero_weapon_drawn: boolean?,
    fight_tactics: { [number]: any }?,
    last_sector_change: any?,
    mob_routines: { [string]: { hour: number, minute: number, state: number } },
    room_guilds: { [string]: number },
    guild_attitudes: { [string]: number },
    quest_log: { [string]: { status: string, notes: { string } } },
    player_portal_guild: number,
    former_player_portal_guild: number,
    lockpick: any?,
    open_container_vob: number?,
    active_panel: string?,
    ui_selected_inventory: number?,
    ui_selected_container: number?,
    ui_selected_menu: number?,
    dialog_camera_active: boolean?,
    ui_dirty: boolean?,
    ui_dirty_next: boolean?,
    pending_anim_exit: any?,
    mods: { [string]: any }?,
    last_trespass: any?,
    sector: number?,
}

declare State: ScriptState
";

fn write_sig(out: &mut String, indent: &str, sig: &AbiSignature) {
    if !sig.doc.is_empty() {
        let _ = writeln!(out, "{indent}--- {}", sig.doc);
    }
    let _ = write!(out, "{indent}{}: (", sig.name);
    for (i, p) in sig.params.iter().enumerate() {
        if i > 0 {
            let _ = write!(out, ", ");
        }
        let _ = write!(out, "{}: {}", p.name, p.luau_type);
    }
    let _ = writeln!(out, ") -> {},", sig.returns);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn abi_param_names_are_valid_luau_identifiers() {
        for sig in ENGINE_ABI_SIGNATURES {
            assert!(
                !sig.name.is_empty()
                    && sig
                        .name
                        .chars()
                        .all(|c| c.is_ascii_alphanumeric() || c == '_'),
                "invalid ABI method name {}",
                sig.name
            );
            for param in sig.params {
                assert!(
                    !param.name.is_empty()
                        && param
                            .name
                            .chars()
                            .all(|c| c.is_ascii_alphanumeric() || c == '_'),
                    "invalid ABI param {} for {}",
                    param.name,
                    sig.name
                );
            }
        }
    }
}

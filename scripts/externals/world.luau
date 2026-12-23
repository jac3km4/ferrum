--!strict

local WorldExternals = {}
local Actors = require("@core/actors")
local Routine = require("@ai/routine")
local Combat = require("@combat/combat")

local function ensure_state()
    Actors.ensure_state()
    if State.items == nil then
        State.items = {}
    end
    if State.room_guilds == nil then
        State.room_guilds = {}
    end
    if State.guild_attitudes == nil then
        State.guild_attitudes = {}
    end
end

function WorldExternals.WLD_INSERTNPC(args: { any }): number
    ensure_state()
    local sym_id = args[1]
    local wp_name = args[2]
    if type(sym_id) ~= "number" or type(wp_name) ~= "string" then
        return 0
    end

    local inst = engine.vm.instantiate_by_id("gothic", sym_id)
    if inst == nil then
        return 0
    end

    local wp_id, pos, dir = engine.world.find_waypoint(wp_name)
    local spawn_pos = pos or vector.create(0, 0, 0)

    local npc_name = engine.vm.get_string("gothic", inst, "name", 0) or ""
    local rec = Actors.get_or_create(inst)
    rec.symbol_id = sym_id
    rec.name = npc_name
    rec.waypoint = wp_name
    rec.voice = engine.vm.get_int("gothic", inst, "voice", 0) or 0
    rec.start_aistate = engine.vm.get_int("gothic", inst, "start_aistate", 0) or 0

    -- Project the NPC's daily routine to the active time window at insertion, matching
    -- vanilla's routine-aware initial placement.
    if rec.routines ~= nil and #rec.routines > 0 then
        local h = engine.clock.hour()
        local m = engine.clock.minute()
        local idx, entry = Routine.find_active_entry(rec.routines, h, m)
        if idx ~= nil and entry ~= nil then
            rec.active_routine_idx = idx
            if type(entry.waypoint) == "string" and entry.waypoint ~= "" then
                local r_wp_id, r_pos, r_dir = engine.world.find_waypoint(entry.waypoint)
                if r_pos ~= nil then
                    wp_id = r_wp_id
                    dir = r_dir
                    spawn_pos = r_pos
                    rec.waypoint = entry.waypoint
                end
            end
        end
    end
    if type(rec.waypoint) ~= "string" or rec.waypoint == "" then
        rec.waypoint = wp_name
    end
    engine.vm.set_string("gothic", inst, "wp", rec.waypoint, 0)
    local yaw = 0
    if dir ~= nil then
        yaw = math.atan2(-dir.x, -dir.z)
    end
    local function attr(idx: number, fallback: number): number
        local v = engine.vm.get_int("gothic", inst, "attribute", idx)
        if v == nil or v <= 0 then
            return fallback
        end
        return v
    end
    local hp = attr(0, 50)
    local max_hp = math.max(hp, attr(1, hp))
    local mana = attr(2, 0)
    local max_mana = math.max(mana, attr(3, mana))
    local guild = engine.vm.get_int("gothic", inst, "guild", 0) or 0
    local rules = Actors.active_rules()
    local threshold = if type(rules.human_guild_threshold) == "number"
        then rules.human_guild_threshold
        else 16
    local is_human = guild < threshold
    rec.is_human = is_human
    if rec.actor == nil then
        local function protection(idx: number): number
            return engine.vm.get_int("gothic", inst, "protection", idx) or 0
        end
        rec.actor = {
            strength = attr(4, 10),
            dexterity = attr(5, 10),
            hp = hp,
            max_hp = max_hp,
            mana = mana,
            max_mana = max_mana,
            protection_edge = protection(2),
            protection_blunt = protection(1),
            protection_point = protection(6),
            protection_fire = protection(3),
            protection_magic = protection(5),
            lockpick_talent = 0,
            guild = guild,
            is_human = is_human,
            is_monster = not is_human,
        }
    else
        rec.actor.guild = guild
        rec.actor.is_human = is_human
        rec.actor.is_monster = not is_human
    end
    State.actors_by_symbol[sym_id] = inst

    engine.cmd.spawn_actor(inst, spawn_pos, yaw, wp_id, guild, is_human)
    return 0
end

function WorldExternals.WLD_INSERTITEM(args: { any }): number
    ensure_state()
    local sym_id = args[1]
    local wp_name = args[2]
    if type(sym_id) ~= "number" or type(wp_name) ~= "string" then
        return 0
    end

    local inst = engine.vm.instantiate_by_id("gothic", sym_id)
    if inst == nil then
        return 0
    end

    local _wp_id, pos, _dir = engine.world.find_waypoint(wp_name)
    local spawn_pos = pos or vector.create(0, 0, 0)
    local item_name = engine.vm.get_string("gothic", inst, "name", 0) or ""

    State.items[inst] = {
        instance = inst,
        symbol_id = sym_id,
        name = item_name,
        waypoint = wp_name,
    }
    engine.cmd.spawn_item(inst, spawn_pos, 1)
    return 0
end

function WorldExternals.WLD_ISTIME(args: { any }): number
    local h1 = if type(args[1]) == "number" then args[1] else 0
    local m1 = if type(args[2]) == "number" then args[2] else 0
    local h2 = if type(args[3]) == "number" then args[3] else 0
    local m2 = if type(args[4]) == "number" then args[4] else 0
    local now = engine.clock.hour() * 60 + engine.clock.minute()
    local t1 = h1 * 60 + m1
    local t2 = h2 * 60 + m2
    if t1 <= t2 then
        return if now >= t1 and now < t2 then 1 else 0
    else
        return if now >= t1 or now < t2 then 1 else 0
    end
end

function WorldExternals.WLD_GETDAY(_args: { any }): number
    return engine.clock.day()
end

function WorldExternals.WLD_ASSIGNROOMTOGUILD(args: { any }): number
    ensure_state()
    local room = args[1]
    local guild = args[2]
    if type(room) == "string" and type(guild) == "number" then
        State.room_guilds[string.upper(room)] = guild
    end
    return 0
end

function WorldExternals.WLD_SETGUILDATTITUDE(args: { any }): number
    ensure_state()
    local g1 = args[1]
    local att = args[2]
    local g2 = args[3]
    if type(g1) == "number" and type(att) == "number" and type(g2) == "number" then
        State.guild_attitudes[string.format("%d:%d", g1, g2)] = att
    end
    return 0
end

function WorldExternals.WLD_GETGUILDATTITUDE(args: { any }): number
    ensure_state()
    local g1 = args[1]
    local g2 = args[2]
    if type(g1) == "number" and type(g2) == "number" then
        return State.guild_attitudes[string.format("%d:%d", g1, g2)] or 0
    end
    return 0
end

function WorldExternals.WLD_EXCHANGEGUILDATTITUDES(args: { any }): number
    ensure_state()
    local requested = if type(args[1]) == "string" and args[1] ~= "" then args[1] else nil
    local names = { "GIL_ATTITUDES", "GUILD_ATTITUDES", "GIL_ATTITUDE" }
    if requested ~= nil then
        table.insert(names, 1, requested)
    end
    local values: { number }? = nil
    for _, name in ipairs(names) do
        local arr = engine.vm.get_global_int_array("gothic", name)
        if type(arr) == "table" and #arr > 0 then
            values = arr
            break
        end
    end
    if values == nil then
        return 0
    end
    local size = 16
    if #values >= 256 then
        size = 16
    else
        local n = math.floor(math.sqrt(#values))
        if n > 0 then
            size = n
        end
    end
    for a = 0, size - 1 do
        for b = 0, size - 1 do
            local value = values[a * size + b + 1]
            if type(value) == "number" then
                State.guild_attitudes[string.format("%d:%d", a, b)] = math.floor(value)
            end
        end
    end
    return 0
end

function WorldExternals.WLD_SENDTRIGGER(args: { any }): number
    local target = args[1]
    local sender = if type(args[2]) == "number" then args[2] else nil
    if type(target) == "string" then
        engine.cmd.trigger_vob(target, sender)
    end
    return 0
end

function WorldExternals.WLD_SENDUNTRIGGER(args: { any }): number
    local target = args[1]
    local sender = if type(args[2]) == "number" then args[2] else nil
    if type(target) == "string" then
        engine.cmd.trigger_vob(target, sender, "OnUntrigger")
    end
    return 0
end

function WorldExternals.WLD_PLAYEFFECT(args: { any }): number
    local effect = args[1]
    local source = args[2]
    local target = args[3]
    local level = if type(args[4]) == "number" then args[4] else 0
    local damage = if type(args[8]) == "number" then args[8] else 0
    if type(effect) ~= "string" then
        return 0
    end
    local source_id = if type(source) == "number" then source else nil
    local target_id = if type(target) == "number" and target > 0 then target else nil
    engine.cmd.spawn_vfx(effect, source_id or 0, target_id)
    local target_pos = vector.create(0, 0, 0)
    if target_id ~= nil then
        target_pos = Actors.pos(target_id)
    elseif source_id ~= nil then
        target_pos = Actors.pos(source_id)
    end
    engine.cmd.spawn_pfx(effect .. "_" .. tostring(level), target_pos, target_id)
    if damage > 0 and target_id ~= nil then
        local rules = Actors.active_rules()
        Combat.apply_damage(source_id or target_id, target_id, damage, rules, State.sim_time or 0)
    end
    return 0
end

function WorldExternals.WLD_STOPEFFECT(_args: { any }): number
    return 0
end

function WorldExternals.WLD_ISMOBAVAILABLE(args: { any }): number
    ensure_state()
    local name = args[2]
    if type(name) ~= "string" then
        return 0
    end
    local found = engine.world.find_vob(name, true)
    return if found ~= nil then 1 else 0
end

function WorldExternals.WLD_ISFPAVAILABLE(args: { any }): number
    ensure_state()
    local inst = args[1]
    local prefix = args[2]
    if type(inst) ~= "number" or type(prefix) ~= "string" then
        return 0
    end
    local fp_id = engine.world.find_free_point(Actors.pos(inst), prefix, 60.0, inst)
    return if fp_id ~= nil then 1 else 0
end

function WorldExternals.WLD_ISNEXTFPAVAILABLE(args: { any }): number
    ensure_state()
    local inst = args[1]
    local prefix = args[2]
    if type(inst) ~= "number" or type(prefix) ~= "string" then
        return 0
    end
    local fp_id = engine.world.find_free_point(Actors.pos(inst), prefix, 120.0, inst)
    return if fp_id ~= nil then 1 else 0
end

local function actor_guild(id: number): number
    if State.actors ~= nil and State.actors[id] ~= nil then
        local rec = State.actors[id]
        if rec.actor ~= nil and type(rec.actor.guild) == "number" then
            return rec.actor.guild
        end
    end
    return engine.vm.get_int("gothic", id, "guild", 0) or 0
end

local function actor_in_state(id: number, ai_state_sym: number): boolean
    local rec = if State.actors ~= nil then State.actors[id] else nil
    if rec == nil then
        return false
    end
    if ai_state_sym == nil or ai_state_sym < 0 then
        return true
    end
    local state = rec.state
    if type(state) == "number" and state == ai_state_sym then
        return true
    end
    if State.ai_states ~= nil and State.ai_states[id] ~= nil then
        return State.ai_states[id].state_sym == ai_state_sym
    end
    return false
end

local function detect_npc(args: { any }, include_player_default: boolean): number
    ensure_state()
    local self_id = args[1]
    local instance_sym = if type(args[2]) == "number" then args[2] else -1
    local ai_state_sym = if type(args[3]) == "number" then args[3] else -1
    local guild = if type(args[4]) == "number" then args[4] else -1
    local detect_player = if include_player_default then true
        else args[5] == true or (type(args[5]) == "number" and args[5] ~= 0)
    if type(self_id) ~= "number" then
        return 0
    end
    local origin = Actors.pos(self_id)
    local range_m = 35.0
    local range_sq = range_m * range_m
    for _, id in ipairs(Actors.sorted_ids()) do
        if id == self_id then
            continue
        end
        local rec = State.actors[id]
        if rec ~= nil then
            local alive = not (rec.dead == true)
            if rec.actor ~= nil and rec.actor.hp ~= nil and rec.actor.hp <= 0 then
                alive = false
            end
            local is_player = id == State.hero_instance
            if alive and (detect_player or not is_player) then
                local other_pos = Actors.pos(id)
                local dx = origin.x - other_pos.x
                local dy = origin.y - other_pos.y
                local dz = origin.z - other_pos.z
                local in_range = (dx * dx + dy * dy + dz * dz) <= range_sq
                local symbol = if type(rec.symbol_id) == "number" and rec.symbol_id > 0
                    then rec.symbol_id
                    else engine.vm.instance_symbol("gothic", id) or -1
                local symbol_ok = instance_sym < 0 or symbol == instance_sym
                local guild_ok = guild < 0 or actor_guild(id) == guild
                if in_range and symbol_ok and guild_ok and actor_in_state(id, ai_state_sym) then
                    engine.vm.set_global_instance("gothic", "OTHER", id)
                    return 1
                end
            end
        end
    end
    return 0
end

function WorldExternals.WLD_DETECTNPC(args: { any }): number
    return detect_npc(args, true)
end

function WorldExternals.WLD_DETECTNPCEX(args: { any }): number
    return detect_npc(args, false)
end

function WorldExternals.WLD_SETMOBROUTINE(args: { any }): number
    ensure_state()
    local name = args[3]
    if type(name) == "string" then
        if State.mob_routines == nil then
            State.mob_routines = {}
        end
        State.mob_routines[string.upper(name)] = {
            hour = if type(args[1]) == "number" then args[1] else 0,
            minute = if type(args[2]) == "number" then args[2] else 0,
            state = if type(args[4]) == "number" then args[4] else 0,
        }
    end
    return 0
end

function WorldExternals.WLD_SETOBJECTROUTINE(args: { any }): number
    ensure_state()
    -- Native order is (routineName, objectInstance); accept legacy reversed calls too.
    local routine = args[1]
    local inst = args[2]
    if type(routine) == "number" and type(inst) == "string" then
        routine, inst = inst, routine
    end
    if type(inst) == "number" and type(routine) == "string" then
        local rec = State.actors[inst]
        if rec ~= nil then
            rec.object_routine = routine
        end
    end
    return 0
end

function WorldExternals.PLAYVIDEO(_args: { any }): number
    return 0
end

function WorldExternals.WLD_GETMOBSTATE(args: { any }): number
    ensure_state()
    local name = args[2]
    if type(name) == "string" and State.mob_routines ~= nil then
        local entry = State.mob_routines[string.upper(name)]
        if entry ~= nil then
            return entry.state
        end
    end
    return -1
end

function WorldExternals.WLD_GETPLAYERPORTALGUILD(_args: { any }): number
    ensure_state()
    return State.player_portal_guild or 0
end

function WorldExternals.WLD_GETFORMERPLAYERPORTALGUILD(_args: { any }): number
    ensure_state()
    return State.former_player_portal_guild or 0
end

function WorldExternals.WLD_SETTIME(_args: { any }): number
    return 0
end

return WorldExternals

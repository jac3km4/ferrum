--!strict
local Actors = require("@core/actors")
-- `Npc_*` Daedalus externals: immediate queries & mutations (meters <-> cm at boundary).

local Dialog = require("@ai/dialog")
local Perception = require("@ai/perception")
local StateMachine = require("@ai/state")
local AiQueue = require("@ai/queue")

local M_TO_CM = 100.0

local NpcExternals = {}

local function actor_rec(inst: number): ScriptActorRecord?
    if State.actors ~= nil and State.actors[inst] ~= nil then
        return State.actors[inst]
    end
    return nil
end

local function dist_cm(a: vector, b: vector): number
    local dx = a.x - b.x
    local dy = a.y - b.y
    local dz = a.z - b.z
    return math.floor(math.sqrt(dx * dx + dy * dy + dz * dz) * M_TO_CM)
end

function NpcExternals.NPC_GETSTATETIME(args: { any }): number
    local inst = args[1]
    if type(inst) ~= "number" then
        return 0
    end
    local now = State.sim_time or 0
    return math.floor(StateMachine.state_time(inst, now))
end

function NpcExternals.NPC_SETSTATETIME(args: { any }): number
    local inst = args[1]
    local secs = args[2]
    if type(inst) == "number" and type(secs) == "number" then
        StateMachine.set_state_time(inst, secs, State.sim_time or 0)
    end
    return 0
end

function NpcExternals.NPC_CLEARAIQUEUE(args: { any }): number
    local inst = args[1]
    if type(inst) == "number" then
        AiQueue.clear(inst)
    end
    return 0
end

function NpcExternals.NPC_SETTALENTVALUE(args: { any }): number
    local inst = args[1]
    local talent = args[2]
    local value = args[3]
    if type(inst) == "number" and type(talent) == "number" and type(value) == "number" then
        local rec = actor_rec(inst)
        if rec ~= nil then
            local talents: { [number | string]: number } = rec.talents or {}
            rec.talents = talents
            talents[talent] = math.floor(value)
        end
    end
    return 0
end

function NpcExternals.NPC_SETTALENTSKILL(args: { any }): number
    return NpcExternals.NPC_SETTALENTVALUE(args)
end

function NpcExternals.NPC_GETNEARESTWP(args: { any }): string
    local npc = args[1]
    if type(npc) ~= "number" then
        return ""
    end
    local wp_id = engine.world.nearest_waypoint(Actors.pos(npc))
    if wp_id == nil then
        return ""
    end
    return engine.world.waypoint_name(wp_id) or ""
end

function NpcExternals.NPC_GETNEXTWP(args: { any }): string
    local npc = args[1]
    if type(npc) ~= "number" then
        return ""
    end
    local rec = actor_rec(npc)
    local current = ""
    if rec ~= nil and type(rec.waypoint) == "string" then
        current = rec.waypoint
    end
    if current == "" then
        current = engine.vm.get_string("gothic", npc, "wp", 0) or ""
    end
    local current_id = engine.world.find_waypoint(current)
    if current_id ~= nil then
        local neighbors = engine.world.waypoint_neighbors(current_id)
        if type(neighbors) == "table" then
            for _, name in ipairs(neighbors) do
                if type(name) == "string" and name ~= "" and string.upper(name) ~= string.upper(current) then
                    return name
                end
            end
            if neighbors[1] ~= nil then
                return neighbors[1]
            end
        end
    end
    return current
end

function NpcExternals.NPC_ISONFP(args: { any }): number
    local inst = args[1]
    local name = args[2]
    if type(inst) ~= "number" or type(name) ~= "string" then
        return 0
    end
    local fp_id = engine.world.find_free_point(Actors.pos(inst), name, 2.5, inst)
    return if fp_id ~= nil then 1 else 0
end

function NpcExternals.NPC_GETBODYSTATE(args: { any }): number
    local inst = args[1]
    if type(inst) == "number" then
        local rec = actor_rec(inst)
        if rec ~= nil and type(rec.body_state) == "number" then
            return math.floor(rec.body_state)
        end
    end
    return 0
end

function NpcExternals.NPC_SETBODYSTATE(args: { any }): number
    local inst = args[1]
    local state = args[2]
    if type(inst) == "number" and type(state) == "number" then
        local rec = actor_rec(inst)
        if rec ~= nil then
            rec.body_state = math.floor(state)
        end
    end
    return 0
end

local ATT_NEUTRAL = 2

local function default_attitude(a: number, b: number?): number
    local rec = actor_rec(a)
    if rec == nil then
        return ATT_NEUTRAL
    end
    local actor_view: any = rec.actor
    local guild_a = if actor_view ~= nil and type(actor_view.guild) == "number" then actor_view.guild else 0
    local guild_b = 0
    if type(b) == "number" then
        local other = actor_rec(b)
        local other_view: any = if other ~= nil then other.actor else nil
        if other_view ~= nil and type(other_view.guild) == "number" then
            guild_b = other_view.guild
        else
            guild_b = engine.vm.get_int("gothic", b, "guild", 0) or 0
        end
    end
    local key = string.format("%d:%d", guild_a, guild_b)
    if State.guild_attitudes ~= nil and type(State.guild_attitudes[key]) == "number" then
        return State.guild_attitudes[key]
    end
    return ATT_NEUTRAL
end

local function attitude_between(a: number, b: number?): number
    local rec = actor_rec(a)
    if rec ~= nil then
        if type(rec.temp_attitude) == "number" then
            return math.floor(rec.temp_attitude)
        end
        if b == State.hero_instance and type(rec.attitude) == "number" then
            return math.floor(rec.attitude)
        end
    end
    return default_attitude(a, b)
end

local function is_hostile_to(a: number, b: number): boolean
    if attitude_between(a, b) == 0 then
        return true
    end
    local rec = actor_rec(a)
    if rec ~= nil and rec.temp_attitude == 0 then
        return true
    end
    return false
end

local function is_alive(rec: ScriptActorRecord?): boolean
    if rec == nil then
        return false
    end
    if rec.dead == true then
        return false
    end
    local actor_view: any = rec.actor
    if actor_view ~= nil and type(actor_view.hp) == "number" and actor_view.hp <= 0 then
        return false
    end
    return true
end

function NpcExternals.NPC_GETATTITUDE(args: { any }): number
    local a = args[1]
    local b = if type(args[2]) == "number" then args[2] else nil
    if type(a) ~= "number" then
        return ATT_NEUTRAL
    end
    return attitude_between(a, b)
end

local function guild_id_of_actor_or_value(value: number): number
    if State.actors ~= nil and State.actors[value] ~= nil then
        local rec = State.actors[value]
        if rec.actor ~= nil and type(rec.actor.guild) == "number" then
            return math.floor(rec.actor.guild)
        end
        return engine.vm.get_int("gothic", value, "guild", 0) or value
    end
    return math.floor(value)
end

function NpcExternals.NPC_GETGUILDATTITUDE(args: { any }): number
    local a = args[1]
    local b = args[2]
    if type(a) ~= "number" or type(b) ~= "number" then
        return 0
    end
    local g1 = guild_id_of_actor_or_value(a)
    local g2 = guild_id_of_actor_or_value(b)
    if State.guild_attitudes ~= nil then
        return State.guild_attitudes[string.format("%d:%d", g1, g2)] or 0
    end
    return 0
end

function NpcExternals.NPC_GETPERMATTITUDE(args: { any }): number
    local a = args[1]
    local b = if type(args[2]) == "number" then args[2] else nil
    if type(a) ~= "number" then
        return ATT_NEUTRAL
    end
    local rec = actor_rec(a)
    if rec ~= nil and type(rec.attitude) == "number" then
        return math.floor(rec.attitude)
    end
    return default_attitude(a, b)
end

function NpcExternals.NPC_SETATTITUDE(args: { any }): number
    local inst = args[1]
    local attitude = args[2]
    if type(inst) == "number" and type(attitude) == "number" then
        local rec = actor_rec(inst)
        if rec ~= nil then
            rec.attitude = math.floor(attitude)
        end
    end
    return 0
end

function NpcExternals.NPC_SETTEMPATTITUDE(args: { any }): number
    local inst = args[1]
    local attitude = args[2]
    if type(inst) == "number" and type(attitude) == "number" then
        local rec = actor_rec(inst)
        if rec ~= nil then
            rec.temp_attitude = math.floor(attitude)
        end
    end
    return 0
end

function NpcExternals.NPC_GETDISTTONPC(args: { any }): number
    local a = args[1]
    local b = args[2]
    if type(a) ~= "number" or type(b) ~= "number" then
        return 100000
    end
    return dist_cm(Actors.pos(a), Actors.pos(b))
end

function NpcExternals.NPC_GETDISTTOWP(args: { any }): number
    local a = args[1]
    local wp_name = args[2]
    if type(a) ~= "number" or type(wp_name) ~= "string" then
        return 100000
    end
    local _id, wp_pos, _dir = engine.world.find_waypoint(wp_name)
    if wp_pos == nil then
        return 100000
    end
    return dist_cm(Actors.pos(a), wp_pos)
end

function NpcExternals.NPC_GETDISTTOPLAYER(args: { any }): number
    local a = args[1]
    local hero = engine.vm.get_global_instance("gothic", "HERO")
    if type(a) ~= "number" or hero == nil then
        return 100000
    end
    return dist_cm(Actors.pos(a), Actors.pos(hero))
end

function NpcExternals.NPC_CANSEENPC(args: { any }): number
    local a = args[1]
    local b = args[2]
    if type(a) ~= "number" or type(b) ~= "number" then
        return 0
    end
    local pa = Actors.pos(a) + vector.create(0, 1.5, 0)
    local pb = Actors.pos(b) + vector.create(0, 1.5, 0)
    return if engine.world.has_los(pa, pb) then 1 else 0
end

function NpcExternals.NPC_CANSEENPCFREELOS(args: { any }): number
    return NpcExternals.NPC_CANSEENPC(args)
end

function NpcExternals.NPC_ISPLAYER(args: { any }): number
    local inst = args[1]
    local hero = engine.vm.get_global_instance("gothic", "HERO")
    return if type(inst) == "number" and hero ~= nil and inst == hero then 1 else 0
end

function NpcExternals.NPC_ISDEAD(args: { any }): number
    local inst = args[1]
    if type(inst) ~= "number" then
        return 1
    end
    local hp = engine.vm.get_int("gothic", inst, "attribute", 0) or 1
    return if hp <= 0 then 1 else 0
end

function NpcExternals.NPC_ISINSTATE(args: { any }): number
    local inst = args[1]
    local state_fn = args[2]
    if type(inst) == "number" and State.actors ~= nil and State.actors[inst] ~= nil then
        return if State.actors[inst].state == state_fn then 1 else 0
    end
    return 0
end

function NpcExternals.NPC_WASINSTATE(args: { any }): number
    local inst = args[1]
    local state_fn = args[2]
    if type(inst) == "number" and State.actors ~= nil and State.actors[inst] ~= nil then
        return if State.actors[inst].prev_state == state_fn then 1 else 0
    end
    return 0
end

function NpcExternals.NPC_HASITEMS(args: { any }): number
    local inst = args[1]
    local item_sym = args[2]
    if type(inst) == "number" and type(item_sym) == "number" then
        return engine.rel.item_count(inst, item_sym)
    end
    return 0
end

function NpcExternals.NPC_REMOVEINVITEMS(args: { any }): number
    local inst = args[1]
    local item_sym = args[2]
    local count = if type(args[3]) == "number" then math.max(1, math.floor(args[3])) else 1
    if type(inst) == "number" and type(item_sym) == "number" then
        engine.cmd.remove_inventory_item(inst, item_sym, count)
    end
    return 0
end

function NpcExternals.NPC_REMOVEINVITEM(args: { any }): number
    return NpcExternals.NPC_REMOVEINVITEMS({ args[1], args[2], 1 })
end

function NpcExternals.NPC_GETTRUEGUILD(args: { any }): number
    local inst = args[1]
    if type(inst) ~= "number" then
        return 0
    end
    return engine.vm.get_int("gothic", inst, "guild", 0) or 0
end

function NpcExternals.NPC_SETTRUEGUILD(args: { any }): number
    local inst = args[1]
    local guild = args[2]
    if type(inst) == "number" and type(guild) == "number" then
        engine.vm.set_int("gothic", inst, "guild", guild, 0)
    end
    return 0
end

function NpcExternals.NPC_CHANGEATTRIBUTE(args: { any }): number
    local inst = args[1]
    local attr = args[2]
    local delta = args[3]
    if type(inst) == "number" and type(attr) == "number" and type(delta) == "number" then
        local cur = engine.vm.get_int("gothic", inst, "attribute", attr) or 0
        engine.vm.set_int("gothic", inst, "attribute", math.max(0, cur + delta), attr)
    end
    return 0
end

function NpcExternals.NPC_PERCENABLE(args: { any }): number
    local inst = args[1]
    local perc_id = args[2]
    local handler_fn = args[3]
    if type(inst) == "number" and type(perc_id) == "number" and type(handler_fn) == "number" then
        Perception.enable(inst, perc_id, handler_fn)
    end
    return 0
end

function NpcExternals.NPC_PERCDISABLE(args: { any }): number
    local inst = args[1]
    local perc_id = args[2]
    if type(inst) == "number" and type(perc_id) == "number" then
        Perception.disable(inst, perc_id)
    end
    return 0
end

function NpcExternals.NPC_SETPERCTIME(args: { any }): number
    local inst = args[1]
    local secs = args[2]
    if type(inst) == "number" and type(secs) == "number" then
        Perception.set_time(inst, secs)
    end
    return 0
end

function NpcExternals.NPC_SENDPASSIVEPERC(args: { any }): number
    local sender = args[1]
    local perc_id = args[2]
    local victim = if type(args[3]) == "number" then args[3] else nil
    local other = if type(args[4]) == "number" then args[4] else nil
    if type(sender) == "number" and type(perc_id) == "number" then
        local now_secs = State.sim_time or 0
        Perception.broadcast(sender, perc_id, Actors.pos(sender), now_secs, victim, other)
    end
    return 0
end

function NpcExternals.NPC_PERCEIVEALL(args: { any }): number
    local inst = args[1]
    if type(inst) == "number" then
        local _hero_inst, hero_pos = engine.world.hero_pose()
        if hero_pos == nil then
            hero_pos = vector.create(0, 0, 0)
        end
        Perception.perceive(inst, State.sim_time or 0, hero_pos, State.hero_instance)
    end
    return 0
end

function NpcExternals.NPC_KNOWSINFO(args: { any }): number
    local npc = args[1]
    local info_sym = args[2]
    if type(npc) == "number" and type(info_sym) == "number" then
        local npc_sym = engine.vm.instance_symbol("gothic", npc) or npc
        return if Dialog.knows_info(npc_sym, info_sym) then 1 else 0
    end
    return 0
end

function NpcExternals.NPC_SETKNOWSINFO(args: { any }): number
    local npc = args[1]
    local info_sym = args[2]
    if type(npc) == "number" and type(info_sym) == "number" then
        local npc_sym = engine.vm.instance_symbol("gothic", npc) or npc
        Dialog.mark_known(npc_sym, info_sym)
    end
    return 0
end

function NpcExternals.NPC_EXCHANGEROUTINE(args: { any }): number
    local inst = args[1]
    local routine_name = args[2]
    if type(inst) == "number" and type(routine_name) == "string" then
        if State.actors ~= nil and State.actors[inst] ~= nil then
            State.actors[inst].routines = {}
            State.actors[inst].active_routine_idx = nil
        end
        local npc_id = engine.vm.get_int("gothic", inst, "id", 0) or 0
        local fn_name = "Rtn_" .. routine_name .. "_" .. tostring(npc_id)
        local fn_sym = engine.vm.find_symbol("gothic", fn_name)
        if fn_sym ~= nil then
            engine.vm.call_scoped("gothic", fn_sym, {}, inst, nil, nil)
        end
    end
    return 0
end

-- Combat mode, target, weapon/spell readiness, mana, and spellbook queries.

function NpcExternals.NPC_SETTOFIGHTMODE(args: { any }): number
    local inst = args[1]
    local mode = args[2]
    if type(inst) == "number" and type(mode) == "number" then
        local rec = actor_rec(inst)
        if rec ~= nil then
            rec.fight_mode = mode
            rec.drawing_weapon = false
            rec.ready_weapon = mode ~= 0 and mode ~= 1
            rec.readied_weapon = if mode == 0 or mode == 1 then nil else (rec.readied_weapon or rec.melee_weapon or rec.ranged_weapon)
        end
        engine.cmd.play_anim(inst, if mode == 7 then "T_RUN_2_Mag" else "T_RUN_2_1H", 0, true)
    end
    return 0
end

function NpcExternals.NPC_SETTOFISTMODE(args: { any }): number
    return NpcExternals.NPC_SETTOFIGHTMODE({ args[1], 1 })
end

function NpcExternals.NPC_ISINFIGHTMODE(args: { any }): number
    local inst = args[1]
    local want = if type(args[2]) == "number" then math.floor(args[2]) else 0
    if type(inst) == "number" then
        local rec = actor_rec(inst)
        if rec ~= nil then
            local weapon_state = rec.weapon_state
            if weapon_state == nil then
                local fm = rec.fight_mode or 0
                weapon_state = if fm == 0 or fm == 1 then "fist"
                    elseif fm == 2 then "w1h"
                    elseif fm == 3 then "bow"
                    elseif fm == 4 then "mage"
                    else "none"
            end
            if want == 0 then
                return if weapon_state == "none" or weapon_state == "fist" and (rec.fight_mode or 0) == 0 then 1 else 0
            elseif want == 1 then
                return if weapon_state == "fist" then 1 else 0
            elseif want == 2 then
                return if weapon_state == "w1h" or weapon_state == "w2h" then 1 else 0
            elseif want == 3 then
                return if weapon_state == "bow" or weapon_state == "cbow" then 1 else 0
            elseif want == 4 then
                return if weapon_state == "mage" then 1 else 0
            end
        end
    end
    return 0
end

function NpcExternals.NPC_ISFIGHTMODE(args: { any }): number
    return NpcExternals.NPC_ISINFIGHTMODE(args)
end

function NpcExternals.NPC_SETTARGET(args: { any }): number
    local inst = args[1]
    local target = args[2]
    if type(inst) == "number" and type(target) == "number" then
        local rec = actor_rec(inst)
        if rec ~= nil then
            rec.target = target
            rec.focus = target
        end
        engine.cmd.set_focus(inst, target)
    end
    return 0
end

local function find_visible_enemy(inst: number): number?
    local rec = actor_rec(inst)
    if rec == nil then
        return nil
    end
    local origin = Actors.pos(inst)
    local range_m = Perception.get_range(Perception.PERC_ASSESSENEMY or 2)
    local range_sq = range_m * range_m
    local eye_a = vector.create(origin.x, origin.y + 1.5, origin.z)
    local best_id: number? = nil
    local best_dist = range_sq
    local ids: { number } = {}
    if State.actors ~= nil then
        for id in pairs(State.actors) do
            if type(id) == "number" and id ~= inst then
                table.insert(ids, id)
            end
        end
    end
    table.sort(ids)
    for _, id in ipairs(ids) do
        local other = actor_rec(id)
        if other ~= nil and is_alive(other) and is_hostile_to(inst, id) then
            local other_pos = other.pos
            if other_pos == nil then
                continue
            end
            local dx = other_pos.x - origin.x
            local dy = other_pos.y - origin.y
            local dz = other_pos.z - origin.z
            local dist_sq = dx * dx + dy * dy + dz * dz
            if dist_sq <= best_dist then
                local eye_b = vector.create(other_pos.x, other_pos.y + 1.5, other_pos.z)
                if engine.world.has_los(eye_a, eye_b) then
                    best_dist = dist_sq
                    best_id = id
                end
            end
        end
    end
    return best_id
end

function NpcExternals.NPC_GETTARGET(args: { any }): number
    local inst = args[1]
    if type(inst) ~= "number" then
        return 0
    end
    local rec = actor_rec(inst)
    if rec == nil then
        return 0
    end
    local target = rec.target
    if type(target) ~= "number" or target <= 0 then
        return 0
    end
    if not is_alive(actor_rec(target)) then
        rec.target = nil
        rec.focus = nil
        return 0
    end
    engine.vm.set_global_instance("gothic", "OTHER", target)
    return 1
end

function NpcExternals.NPC_ISNEXTTARGETAVAILABLE(args: { any }): number
    local inst = args[1]
    if type(inst) ~= "number" then
        return 0
    end
    return if find_visible_enemy(inst) ~= nil then 1 else 0
end

function NpcExternals.NPC_GETNEXTTARGET(args: { any }): number
    local inst = args[1]
    if type(inst) ~= "number" then
        return 0
    end
    local rec = actor_rec(inst)
    local enemy = find_visible_enemy(inst)
    if rec == nil or enemy == nil then
        return 0
    end
    rec.target = enemy
    rec.focus = enemy
    engine.vm.set_global_instance("gothic", "OTHER", enemy)
    engine.cmd.set_focus(inst, enemy)
    return 1
end

function NpcExternals.NPC_SETACTIVESPELLINFO(args: { any }): number
    local inst = args[1]
    local spell_id = args[2]
    local level = args[3]
    local cat = args[4]
    if type(inst) == "number" and type(spell_id) == "number" then
        local rec = actor_rec(inst)
        if rec ~= nil then
            rec.active_spell = spell_id
            rec.active_spell_level = if type(level) == "number" then level else 0
            rec.active_spell_cat = if type(cat) == "number" then cat else 0
        end
    end
    return 0
end

function NpcExternals.NPC_GETACTIVESPELL(args: { any }): number
    local inst = args[1]
    if type(inst) == "number" then
        local rec = actor_rec(inst)
        if rec ~= nil then
            return rec.active_spell or 0
        end
    end
    return 0
end

function NpcExternals.NPC_GETACTIVESPELLLEVEL(args: { any }): number
    local inst = args[1]
    if type(inst) == "number" then
        local rec = actor_rec(inst)
        if rec ~= nil then
            return rec.active_spell_level or 0
        end
    end
    return 0
end

function NpcExternals.NPC_GETACTIVESPELLCAT(args: { any }): number
    local inst = args[1]
    if type(inst) == "number" then
        local rec = actor_rec(inst)
        if rec ~= nil then
            return rec.active_spell_cat or 0
        end
    end
    return 0
end

function NpcExternals.NPC_GETACTIVESPELLISSCROLL(args: { any }): number
    local inst = args[1]
    if type(inst) == "number" then
        local rec = actor_rec(inst)
        if rec ~= nil then
            return if rec.active_spell_is_scroll == true then 1 else 0
        end
    end
    return 0
end

function NpcExternals.NPC_GETLASTHITSPELLID(args: { any }): number
    local inst = args[1]
    if type(inst) == "number" then
        local rec = actor_rec(inst)
        if rec ~= nil then
            return rec.last_spell or 0
        end
    end
    return 0
end

function NpcExternals.NPC_GETLASTHITSPELLCAT(args: { any }): number
    local inst = args[1]
    if type(inst) == "number" then
        local rec = actor_rec(inst)
        if rec ~= nil then
            return rec.last_spell_cat or 0
        end
    end
    return 0
end

function NpcExternals.NPC_HASSPELL(args: { any }): number
    local inst = args[1]
    local spell = args[2]
    if type(inst) == "number" and type(spell) == "number" then
        local rec = actor_rec(inst)
        local spells = if rec ~= nil then rec.spells else nil
        if spells ~= nil then
            return if (spells[spell] or 0) > 0 then 1 else 0
        end
    end
    return 0
end

function NpcExternals.NPC_GETMANA(args: { any }): number
    local inst = args[1]
    if type(inst) == "number" then
        local rec = actor_rec(inst)
        if rec ~= nil then
            if rec.actor ~= nil then
                return math.floor(rec.actor.mana or 0)
            end
            return math.floor(rec.mana or 0)
        end
    end
    return 0
end

function NpcExternals.NPC_CHANGEMANA(args: { any }): number
    local inst = args[1]
    local delta = args[2]
    if type(inst) == "number" and type(delta) == "number" then
        local rec = actor_rec(inst)
        if rec ~= nil then
            if rec.actor ~= nil then
                rec.actor.mana = math.max(0, (rec.actor.mana or 0) + delta)
                rec.mana = rec.actor.mana
            else
                rec.mana = math.max(0, (rec.mana or 0) + delta)
            end
        end
    end
    return 0
end

function NpcExternals.NPC_ISDRAWINGSPELL(args: { any }): number
    local inst = args[1]
    if type(inst) == "number" then
        local rec = actor_rec(inst)
        if rec ~= nil then
            return if rec.drawing_spell == true then 1 else 0
        end
    end
    return 0
end

function NpcExternals.NPC_ISDRAWINGWEAPON(args: { any }): number
    local inst = args[1]
    if type(inst) == "number" then
        local rec = actor_rec(inst)
        if rec ~= nil then
            return if rec.drawing_weapon == true then 1 else 0
        end
    end
    return 0
end

function NpcExternals.NPC_GETREADIEDWEAPON(args: { any }): number
    local inst = args[1]
    if type(inst) == "number" then
        local rec = actor_rec(inst)
        if rec ~= nil and type(rec.readied_weapon) == "number" then
            return rec.readied_weapon
        end
    end
    return 0
end

function NpcExternals.NPC_HASREADIEDWEAPON(args: { any }): number
    return if NpcExternals.NPC_GETREADIEDWEAPON(args) ~= 0 then 1 else 0
end

function NpcExternals.NPC_GETEQUIPPEDMELEEWEAPON(args: { any }): number
    local inst = args[1]
    if type(inst) == "number" then
        local rec = actor_rec(inst)
        if rec ~= nil then
            return rec.melee_weapon or 0
        end
    end
    return 0
end

function NpcExternals.NPC_GETEQUIPPEDRANGEDWEAPON(args: { any }): number
    local inst = args[1]
    if type(inst) == "number" then
        local rec = actor_rec(inst)
        if rec ~= nil then
            return rec.ranged_weapon or 0
        end
    end
    return 0
end

function NpcExternals.NPC_GETEQUIPPEDARMOR(args: { any }): number
    local inst = args[1]
    if type(inst) == "number" then
        local rec = actor_rec(inst)
        if rec ~= nil then
            return rec.armor or 0
        end
    end
    return 0
end

function NpcExternals.NPC_HASEQUIPPEDMELEEWEAPON(args: { any }): number
    return if NpcExternals.NPC_GETEQUIPPEDMELEEWEAPON(args) ~= 0 then 1 else 0
end

function NpcExternals.NPC_HASEQUIPPEDRANGEDWEAPON(args: { any }): number
    return if NpcExternals.NPC_GETEQUIPPEDRANGEDWEAPON(args) ~= 0 then 1 else 0
end

return NpcExternals

--!strict
--!nolint BuiltinGlobalWrite

local ExternalRegistry = require("@externals/registry")
local Actors = require("@core/actors")
local AiQueue = require("@ai/queue")
local Routine = require("@ai/routine")
local Dialog = require("@ai/dialog")
local Perception = require("@ai/perception")
local StateMachine = require("@ai/state")
local Focus = require("@ai/focus")
local Action = require("@interactions/action")
local Console = require("@ui/console")
local Menu = require("@ui/menu")
local Panels = require("@ui/panels")
local Melee = require("@combat/melee")
local Combat = require("@combat/combat")
local Inventory = require("@ui/inventory")
local Hud = require("@ui/hud")
local Music = require("@audio/music")
local G1Rules = require("@rules/g1")
local G2Rules = require("@rules/g2")
local Mods = require("@core/mods")

local Rules: any = nil

__ferrum_dispatch_external = function(name: string, args: { any }): any
    return ExternalRegistry.dispatch(name, args)
end

local function ensure_rules()
    local version = if engine.game_version() == "g2" then "g2" else "g1"
    if Rules ~= nil and Rules.version == version then
        return
    end
    Rules = if version == "g2" then G2Rules else G1Rules
    Rules = Mods.apply_rule_extenders(Rules)
    State.ruleset = Rules.version
end

local function weapon_transition_clip(drawn: boolean, moving: boolean): string
    if drawn then
        return if moving then "T_MOVE_2_1HMOVE" else "T_RUN_2_1H"
    end
    return if moving then "T_1HMOVE_2_MOVE" else "T_1H_2_RUN"
end

local function ensure_hero(world_stem: string): number?
    State.actors = State.actors or {}
    State.actors_by_symbol = State.actors_by_symbol or {}
    local hero_sym = engine.vm.find_symbol("gothic", "PC_HERO")
    if hero_sym == nil then
        return nil
    end
    local hero_inst = engine.vm.get_global_instance("gothic", "HERO")
    if hero_inst == nil then
        hero_inst = engine.vm.instantiate_by_id("gothic", hero_sym)
        if hero_inst ~= nil then
            engine.vm.set_global_instance("gothic", "HERO", hero_inst)
        end
    end
    if hero_inst ~= nil then
        State.hero_instance = hero_inst
        State.actors_by_symbol[hero_sym] = hero_inst
        if State.actors[hero_inst] == nil then
            local name = engine.vm.get_string("gothic", hero_inst, "name", 0) or "Hero"
            local hp = engine.vm.get_int("gothic", hero_inst, "attribute", 0) or 100
            local max_hp = engine.vm.get_int("gothic", hero_inst, "attribute", 1) or 100
            local mana = engine.vm.get_int("gothic", hero_inst, "attribute", 2) or 0
            local max_mana = engine.vm.get_int("gothic", hero_inst, "attribute", 3) or 0
            State.actors[hero_inst] = {
                instance = hero_inst,
                symbol_id = hero_sym,
                name = name,
                waypoint = "",
                skin = 0,
                face = 0,
                routines = {},
                hp = math.max(1, hp),
                max_hp = math.max(1, max_hp),
                mana = mana,
                max_mana = max_mana,
                actor = {
                    strength = 10,
                    dexterity = 10,
                    hp = math.max(1, hp),
                    max_hp = math.max(1, max_hp),
                    mana = mana,
                    max_mana = max_mana,
                    protection_edge = 0,
                    protection_blunt = 0,
                    protection_point = 0,
                    protection_fire = 0,
                    protection_magic = 0,
                    lockpick_talent = 0,
                },
            }
            State.actors_revision = (State.actors_revision or 0) + 1
        end
    end
    local _ = world_stem
    return hero_inst
end

local function handle_events(events: { any })
    if type(events) ~= "table" then
        return
    end
    for _, ev in ipairs(events) do
        if type(ev) == "table" then
            if Mods.dispatch_event(ev) then
                continue
            end
            if ev.kind == "Ui" then
                if ev.ui_kind == "DialogChoose" and type(ev.index) == "number" then
                    Dialog.on_choice(ev.index)
                elseif ev.ui_kind == "DialogSkip" then
                    Dialog.skip_line(State.sim_time or 0)
                elseif ev.ui_kind == "PanelChanged" and type(ev.panel) == "string" then
                    Panels.on_panel_changed(ev.panel)
                elseif ev.ui_kind == "TogglePanel" and type(ev.panel) == "string" then
                    Panels.toggle(ev.panel)
                elseif ev.ui_kind == "MenuBack" then
                    Panels.back()
                elseif ev.ui_kind == "SelectionChanged" and type(ev.panel) == "string" then
                    Panels.on_selection_changed(ev.panel, ev.index)
                elseif ev.ui_kind == "MenuSelect" and type(ev.id) == "string" then
                    Menu.select(ev.id)
                    State.ui_dirty_next = true
                elseif ev.ui_kind == "ConsoleCommand" and type(ev.command) == "string" then
                    Console.handle(ev.command)
                else
                    Inventory.handle_ui(ev)
                end

            elseif ev.kind == "Damage" and type(ev.victim) == "number" then
                local attacker = if type(ev.attacker) == "number" then ev.attacker else nil
                local amount = if type(ev.amount) == "number" then ev.amount else 0
                Perception.on_damage(ev.victim, attacker, amount, State.sim_time or 0)

            elseif ev.kind == "InputAction" and type(ev.action) == "string" then
                local now = State.sim_time or 0
                if ev.action == "interact" then
                    Action.interact()
                elseif ev.action == "lockpick_left" or ev.action == "lockpick_right"
                    or ev.action == "lockpick_up" or ev.action == "lockpick_cancel"
                then
                    Action.lockpick(ev.action)
                elseif ev.action == "attack" then
                    local hero_inst, pos, fwd = engine.world.hero_pose()
                    if hero_inst ~= nil and pos ~= nil and fwd ~= nil then
                        local st = State.hero_melee or Melee.new(0.8)
                        if not (Melee.can_chain(st, now) and Melee.request_combo(st, now)) then
                            State.hero_melee = Melee.start(st, now)
                            local drawn = State.hero_weapon_drawn == true
                            engine.cmd.play_anim(
                                hero_inst,
                                if drawn then "S_1HATTACK" else "S_FISTATTACK",
                                2,
                                true
                            )
                            local hits = engine.world.query_weapon_arc(pos, fwd, 2.2, 95.0, hero_inst)
                            if hits[1] ~= nil then
                                Melee.on_hero_attack(hero_inst, hits[1].inst, drawn, now)
                            end
                        else
                            State.hero_melee = st
                        end
                    end
                elseif ev.action == "toggle_weapon" then
                    local drawn = not (State.hero_weapon_drawn == true)
                    State.hero_weapon_drawn = drawn
                    local actor = if type(ev.actor) == "number" then ev.actor else State.hero_instance
                    if type(actor) == "number" then
                        local _p, _y, vel = engine.world.actor_pose(actor)
                        local moving = vel ~= nil and (vel.x * vel.x + vel.z * vel.z) > 0.04
                        engine.cmd.set_weapon_drawn(actor, drawn, "melee")
                        engine.cmd.play_anim(
                            actor,
                            weapon_transition_clip(drawn, moving),
                            if moving then 2 else 1,
                            true
                        )
                    end
                end
            elseif ev.kind == "AnimTag" and type(ev.actor) == "number" and type(ev.tag) == "string" then
                if ev.actor == State.hero_instance and State.hero_melee ~= nil then
                    local st = State.hero_melee
                    local outcome = Melee.on_tag(st, ev.tag, State.sim_time or 0)
                    State.hero_melee = st
                    if outcome == "hit_end" then
                        engine.cmd.stop_anim(ev.actor, 2)
                    end
                end
            elseif ev.kind == "ProjectileHit" and type(ev.target) == "number" then
                local attacker = if type(ev.owner) == "number" then ev.owner else State.hero_instance
                if type(attacker) == "number" then
                    local rules = Actors.active_rules()
                    Combat.ranged_hit(attacker, ev.target, { damage = 10, is_blunt = false }, 10.0, rules, State.sim_time or 0)
                end
            elseif ev.kind == "SectorChanged" and type(ev.actor) == "number" then
                local rec = Actors.get(ev.actor)
                if rec ~= nil then
                    rec.sector = ev.to
                    rec.prev_sector = ev.from
                end
                State.last_sector_change = { actor = ev.actor, from = ev.from, to = ev.to, time = State.sim_time or 0 }
                if State.room_guilds ~= nil and ev.to ~= nil then
                    local sector_name = engine.world.sector_name(ev.to) or ""
                    local upper = string.upper(sector_name)
                    local room_guild = State.room_guilds[upper]
                    if room_guild == nil then
                        local tail = string.match(upper, "[^:]+$") or upper
                        local token = string.match(tail, "^[^_]+") or tail
                        room_guild = State.room_guilds[token]
                    end
                    if type(room_guild) == "number" and room_guild ~= 15 then
                        local actor_guild = engine.vm.get_int("gothic", ev.actor, "guild", 0) or 0
                        if room_guild ~= actor_guild then
                            State.last_trespass = {
                                actor = ev.actor,
                                sector = ev.to,
                                name = sector_name,
                                room_guild = room_guild,
                                actor_guild = actor_guild,
                                time = State.sim_time or 0,
                            }
                        end
                    end
                end
            elseif ev.kind == "TriggerScript" and type(ev.fn_name) == "string" then
                if engine.vm.find_symbol("gothic", ev.fn_name) ~= nil then
                    engine.vm.call("gothic", ev.fn_name, {})
                end
            elseif ev.kind == "LandingImpact" and type(ev.actor) == "number" then
                local rec = Actors.get(ev.actor)
                if rec ~= nil and rec.actor ~= nil then
                    local fall_height = if type(ev.fall_height) == "number" then ev.fall_height else 0.0
                    local threshold = rec.actor.fall_height_threshold or 2.5
                    local per_meter = rec.actor.fall_damage_per_meter or 5.0
                    if fall_height > threshold then
                        local rules = Actors.active_rules()
                        Combat.apply_damage(ev.actor, ev.actor, math.floor((fall_height - threshold) * per_meter), rules, State.sim_time or 0)
                    end
                end
            end
        end
    end
end

on_world_startup = function(world_name: string)
    ensure_rules()
    local stem = string.upper(world_name):gsub("%.ZEN$", "")
    local startup_fn = "STARTUP_" .. stem
    local init_fn = "INIT_" .. stem
    State.world_name = stem
    State.sim_time = 0
    State.mods = State.mods or {}
    State.open_container_vob = nil
    State.active_panel = "none"
    State.ui_selected_inventory = nil
    State.ui_selected_container = nil
    State.ui_selected_menu = 0
    State.dialog_camera_active = false
    State.ui_dirty = false
    State.ui_dirty_next = false
    State.pending_anim_exit = nil
    State.lockpick = nil
    State.last_trespass = nil
    State.focus_target = nil
    State.hero_melee = nil
    State.hero_weapon_drawn = false
    State.last_sector_change = nil
    State.combat_hits = State.combat_hits or {}
    State.spell_casts = State.spell_casts or {}
    State.dialog = nil
    State.known_infos = {}
    State.dialog_choices = {}
    State.c_info_by_npc = {}
    State.perceptions = {}
    State.ai_queues = {}
    State.active_queue_actors = {}
    State.ai_barriers = {}
    State.ai_states = {}
    State.active_subtitle = nil
    State.svm_instances = {}
    State.actors = {}
    -- Monotonic: cached AI/perception helpers must observe a revision change after load.
    State.actors_revision = (State.actors_revision or 0) + 1
    State.actors_by_symbol = {}

    local hero_inst = ensure_hero(stem)
    State.hero_instance = hero_inst

    -- Gothic startup ordering: global perception setup -> global startup -> world startup
    -- -> global init -> world init.
    local function call_if_present(name: string)
        if engine.vm.find_symbol("gothic", name) ~= nil then
            engine.vm.call("gothic", name, {})
        end
    end
    call_if_present("INITPERCEPTIONS")
    call_if_present("STARTUP_GLOBAL")
    call_if_present(startup_fn)
    call_if_present("INIT_GLOBAL")
    call_if_present(init_fn)
    Mods.on_world_startup(world_name)
end

on_tick = function(events: { any })
    ensure_rules()
    local dt = 1.0 / 60.0
    State.ticks = (State.ticks or 0) + 1
    State.sim_time = (State.sim_time or 0) + dt

    if State.ui_dirty_next == true then
        State.ui_dirty_next = false
        State.ui_dirty = true
    end
    handle_events(events)
    if State.ui_dirty == true then
        State.ui_dirty = false
        Panels.sync_active()
    end
    local pending_exit = State.pending_anim_exit
    if pending_exit ~= nil then
        local now = State.sim_time or 0
        if pending_exit.phase == 1 and now >= pending_exit.at then
            engine.cmd.play_anim(
                pending_exit.actor,
                pending_exit.clip,
                pending_exit.layer,
                true
            )
            pending_exit.phase = 2
        elseif pending_exit.phase == 2 and now >= pending_exit.stop_at then
            engine.cmd.stop_anim(pending_exit.actor, pending_exit.layer)
            State.pending_anim_exit = nil
        end
    end

    AiQueue.tick_all(State.sim_time, dt)

    local hero_pos = Actors.hero_pos()
    Routine.tick_all(hero_pos, State.sim_time)
    local hero_inst = State.hero_instance or engine.vm.get_global_instance("gothic", "HERO")
    Dialog.tick(State.sim_time, hero_pos, hero_inst)
    Perception.tick_all(State.sim_time, dt, hero_pos, hero_inst)
    if type(hero_inst) == "number" and engine ~= nil and engine.world ~= nil then
        if State.ticks % 4 == 0 then
            local _pos, _yaw, _vel, motor_state = engine.world.actor_pose(hero_inst)
            Hud.sync(hero_inst, motor_state, State.active_panel)
        end
        if State.ticks % 15 == 0 then
            Music.update(hero_inst, hero_pos)
        end
    end
    if State.ticks % 4 == 0 then
        Focus.tick()
    end
    Mods.on_tick(dt, State.sim_time)
end

AiQueue.set_dialog_stop_handler(Dialog.on_ai_stop)
AiQueue.set_state_start_handler(StateMachine.start)
__ferrum_create_mod_api = Mods.create_api
Combat.set_death_cleanup(function(victim: number, unconscious: boolean)
    AiQueue.clear(victim)
    StateMachine.stop(victim, true)
    local state_name = if unconscious then "ZS_UNCONSCIOUS" else "ZS_DEAD"
    local sym = engine.vm.find_symbol("gothic", state_name)
    if sym ~= nil and sym > 0 then
        StateMachine.start(victim, sym)
    end
end)

return {
    get_rules = function()
        return Rules
    end,
}

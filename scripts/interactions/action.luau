--!strict
-- Event-driven hero interaction, container/lockpick state machine, and ladder entry.

local Actors = require("@core/actors")
local Dialog = require("@ai/dialog")
local Focus = require("@ai/focus")
local Inventory = require("@ui/inventory")
local Mobsi = require("@interactions/mobsi")
local Stations = require("@interactions/stations")

local Action = {}

local function dist3(a: vector, b: vector): number
    local dx = a.x - b.x
    local dy = a.y - b.y
    local dz = a.z - b.z
    return math.sqrt(dx * dx + dy * dy + dz * dz)
end

local function symbol_named(name: string): number?
    if name == "" then
        return nil
    end
    local sym = engine.vm.find_symbol("gothic", name)
    if sym == nil or sym <= 0 then
        return nil
    end
    return sym
end

local function has_item(hero: number, name: string): boolean
    local sym = symbol_named(name)
    if sym == nil then
        return false
    end
    return Inventory.count(hero, sym) > 0
end

local function remove_item(hero: number, name: string, count: number)
    local sym = symbol_named(name)
    if sym ~= nil then
        Inventory.remove(hero, sym, count)
    end
end

function Action.action_hint(scheme: string): string
    return Focus.action_hint(scheme)
end

--- Returns the authored chest visual scheme (CHESTBIG or CHESTSMALL).
function Action.close_station_pose(hero_id: number, scheme: string)
    if Stations.classify(scheme) ~= "chest" then
        return
    end
    local base = Stations.chest_scheme(scheme)
    local now = State.sim_time or 0
    engine.cmd.play_anim(hero_id, "T_" .. base .. "_S1_2_S0", 2, true)
    State.pending_anim_exit = {
        actor = hero_id,
        clip = "T_" .. base .. "_S0_2_STAND",
        layer = 2,
        phase = 1,
        at = now + 0.6,
        stop_at = now + 1.2,
    }
end

local function open_station_result(hero_id: number, vob_id: number, mob: Mobsi.MobsiRecord)
    Mobsi.sync_rust(mob)
    local kind = Stations.classify(mob.scheme)
    if kind == "chest" then
        if mob.state > 0 then
            State.open_container_vob = vob_id
            State.pending_anim_exit = nil
            engine.ui.set_panel("container", nil)
            local base = Stations.chest_scheme(mob.scheme)
            engine.cmd.play_anim(hero_id, "T_" .. base .. "_STAND_2_S0", 2, true)
        else
            State.open_container_vob = nil
            engine.ui.set_panel("none", nil)
            Action.close_station_pose(hero_id, mob.scheme)
        end
    elseif kind ~= "generic" and kind ~= "door" and kind ~= "ladder" then
        local clip = if mob.state > 0 then Stations.enter_clip(mob.scheme)
            else Stations.leave_clip(mob.scheme)
        if clip ~= nil then
            engine.cmd.play_anim(hero_id, clip, 2, true)
            if mob.state == 0 then
                local now = State.sim_time or 0
                State.pending_anim_exit = {
                    actor = hero_id,
                    layer = 2,
                    phase = 2,
                    at = now + 0.8,
                    stop_at = now + 0.8,
                }
            end
        end
    end
    if mob.trigger_target ~= "" then
        engine.cmd.trigger_vob(mob.trigger_target, hero_id, "ontrigger")
    end
end

local function apply_mobsi_use(hero_id: number, vob_id: number, mob: Mobsi.MobsiRecord, key_ok: boolean, item_name: string?)
    local updated, message, ok = Mobsi.use(mob, key_ok, item_name)
    updated.id = vob_id
    if message ~= nil then
        engine.ui.toast(message)
    end
    if ok then
        open_station_result(hero_id, vob_id, updated)
    end
    return updated, ok
end

local function request_use(hero_id: number, hero_pos: vector, best: Focus.FocusResult)
    local scheme_raw, _class, _focus_name, _pos, _bottom, _top, state_raw, state_count_raw,
        locked_raw, key_inst_raw, pick_seq_raw, use_item_raw, trigger_target_raw =
        engine.world.vob_info(best.id)
    local scheme = scheme_raw or ""
    local state = state_raw or 0
    local state_count = state_count_raw or 1
    local locked = locked_raw == true
    local key_inst = key_inst_raw or ""
    local pick_seq = pick_seq_raw or ""
    local use_item = use_item_raw or ""
    local trigger_target = trigger_target_raw or ""
    if Stations.classify(scheme) == "ladder" then
        engine.cmd.enter_ladder(hero_id, best.id)
        return
    end
    local mob = Mobsi.create(
        scheme,
        state,
        state_count,
        locked,
        key_inst,
        pick_seq,
        use_item,
        trigger_target,
        ""
    )
    mob.id = best.id
    local key_ok = locked and has_item(hero_id, key_inst)
    if locked and not key_ok then
        if has_item(hero_id, "ITKE_LOCKPICK") and pick_seq ~= "" then
            State.lockpick = {
                mob_id = best.id,
                mob = mob,
                progress = { sequence = pick_seq, cursor = 0, broken = false },
                attempts = 0,
            }
            engine.cmd.set_lockpick_active(true)
            engine.ui.toast("Pick the lock with A/D/W, Esc to cancel.")
            return
        end
        local message = if key_inst == "" and pick_seq == ""
            then "It's locked."
            else "I need a key or lockpick."
        engine.ui.toast(message)
        return
    end
    local item_name: string? = if use_item ~= "" and has_item(hero_id, use_item) then use_item else nil
    if use_item ~= "" and item_name == nil then
        engine.ui.toast("You need a suitable tool for this.")
        return
    end
    local _ = hero_pos
    apply_mobsi_use(hero_id, best.id, mob, key_ok, item_name)
end

--- Handles the interact input action against the current focus target.
function Action.interact()
    local hero_id, hero_pos_raw = engine.world.hero_pose()
    if hero_id == nil or hero_pos_raw == nil then
        return
    end
    local hero_pos = hero_pos_raw
    local _pos, _yaw, _vel, _motor, occupying = engine.world.actor_pose(hero_id)
    if occupying ~= nil then
        engine.cmd.exit_ladder(hero_id)
        engine.cmd.set_occupying(hero_id, nil)
        return
    end
    local best = Focus.tick()
    if best == nil then
        return
    end
    local dist = dist3(hero_pos, best.pos)
    if best.kind == "item" then
        if dist > Focus.INTERACT_RANGE_ITEM then
            return
        end
        engine.cmd.transfer_inventory(best.id, hero_id)
        local sym = engine.vm.instance_symbol("gothic", best.id)
        if sym ~= nil and sym > 0 then
            Inventory.add(hero_id, sym, 1)
        end
        engine.cmd.play_anim(hero_id, "T_PLUNDER", 2, true)
        engine.cmd.play_sfx("ITEMPICKUP", best.pos, 25.0)
        engine.ui.toast("+1 " .. best.label)
        State.ui_dirty_next = true
    elseif best.kind == "actor" then
        if dist > Focus.INTERACT_RANGE_NPC then
            return
        end
        if best.hp_fraction ~= nil and best.hp_fraction <= 0.0 then
            engine.ui.toast(best.label .. ": ...")
            return
        end
        Dialog.start(best.id, hero_id)
    elseif best.kind == "vob" then
        if dist > Focus.INTERACT_RANGE_MOB then
            return
        end
        request_use(hero_id, hero_pos, best)
    end
end

local function clear_lockpick()
    State.lockpick = nil
    engine.cmd.set_lockpick_active(false)
end

--- Handles one lockpicking input action (`lockpick_left`, `lockpick_right`, `lockpick_up`, `lockpick_cancel`).
function Action.lockpick(action: string)
    local session = State.lockpick
    if session == nil then
        return
    end
    local hero_id = State.hero_instance
    if action == "lockpick_cancel" then
        clear_lockpick()
        engine.ui.toast("Lockpicking cancelled.")
        return
    end
    local input = if action == "lockpick_left" then "L"
        elseif action == "lockpick_right" then "R"
        else "U"
    local rules = Actors.active_rules()
    local hero_rec = Actors.get(hero_id or 0)
    local actor_view: any = if hero_rec ~= nil and hero_rec.actor ~= nil
        then hero_rec.actor
        else { dexterity = 10, lockpick_talent = 0 }
    local chance = rules.calc_lockpick_break_chance(actor_view)
    local roll = ((session.attempts * 37 + 41) % 100) / 100.0
    session.attempts += 1
    local res = Mobsi.lockpick(session.mob, session.progress, input, chance, roll)
    if res.message ~= nil then
        engine.ui.toast(res.message)
    end
    if res.opened then
        clear_lockpick()
        local mob = session.mob :: Mobsi.MobsiRecord
        mob.id = session.mob_id
        mob.locked = false
        local updated, message = Mobsi.use(mob, true, nil)
        updated.id = session.mob_id
        if message ~= nil then
            engine.ui.toast(message)
        end
        open_station_result(hero_id or 0, session.mob_id, updated)
    elseif res.broke then
        clear_lockpick()
        if hero_id ~= nil then
            remove_item(hero_id, "ITKE_LOCKPICK", 1)
        end
    end
end

return Action

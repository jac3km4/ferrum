--!strict
-- `Mob_*` Daedalus externals: read VOB state on demand via `engine.world.vob_info`.

local MobExternals = {}

local function resolve_vob(mob_id: number | string): number?
    if type(mob_id) == "number" then
        return mob_id
    end
    return engine.world.find_vob(mob_id)
end

local function vob_state(vob_id: number): (number, boolean, string)
    local _scheme, _class, _focus, _pos, _bottom, _top, state, _count, locked, _key, _pick,
        _use, trigger = engine.world.vob_info(vob_id)
    return state or 0, locked == true, trigger or ""
end

local function read_state(vob_id: number): (number, number, boolean, string)
    local _scheme, _class, _focus, _pos, _bottom, _top, state, state_count, locked, _key, _pick,
        _use, trigger = engine.world.vob_info(vob_id)
    return state or 0, state_count or 1, locked == true, trigger or ""
end

function MobExternals.MOB_GETSTATE(args: { any }): number
    local vob_id = resolve_vob(args[1])
    if vob_id ~= nil then
        local state = vob_state(vob_id)
        return state
    end
    return 0
end

function MobExternals.MOB_SETSTATE(args: { any }): number
    local vob_id = resolve_vob(args[1])
    local state = args[2]
    if vob_id ~= nil and type(state) == "number" then
        local current, state_count, locked = read_state(vob_id)
        local _ = current
        local next_state = math.max(0, math.min(math.floor(state), state_count))
        engine.cmd.set_vob_state(vob_id, next_state, locked)
    end
    return 0
end

function MobExternals.MOB_GETLOCKED(args: { any }): number
    local vob_id = resolve_vob(args[1])
    if vob_id ~= nil then
        local _state, locked = vob_state(vob_id)
        return if locked then 1 else 0
    end
    return 0
end

function MobExternals.MOB_SETLOCKED(args: { any }): number
    local vob_id = resolve_vob(args[1])
    local locked = args[2]
    if vob_id ~= nil and type(locked) == "number" then
        local state = vob_state(vob_id)
        engine.cmd.set_vob_state(vob_id, state, locked ~= 0)
    end
    return 0
end

function MobExternals.MOB_HASITEMS(args: { any }): number
    local vob_id = resolve_vob(args[1])
    local item_sym = args[2]
    if vob_id ~= nil then
        if type(item_sym) == "number" and item_sym > 0 then
            return if engine.rel.vob_item_count(vob_id, item_sym) > 0 then 1 else 0
        end
        local rows = engine.world.vob_inventory(vob_id)
        return if #rows > 0 then 1 else 0
    end
    return 0
end

function MobExternals.MOB_CREATEITEMS(args: { any }): number
    local vob_id = resolve_vob(args[1])
    local item_sym = args[2]
    local count_arg = args[3]
    if vob_id ~= nil and type(item_sym) == "number" and item_sym > 0 then
        local count = if type(count_arg) == "number" then math.max(1, math.floor(count_arg)) else 1
        engine.cmd.give_vob_item(vob_id, item_sym, count)
    end
    return 0
end

function MobExternals.MOB_TRIGGER(args: { any }): number
    local vob_id = resolve_vob(args[1])
    if vob_id ~= nil then
        local _state, _locked, trigger = vob_state(vob_id)
        if trigger ~= "" then
            engine.cmd.trigger_vob(trigger, args[2])
        end
    end
    return 0
end

function MobExternals.MOB_ISLOCKED(args: { any }): number
    return MobExternals.MOB_GETLOCKED(args)
end

function MobExternals.MOB_UNLOCK(args: { any }): number
    local vob_id = resolve_vob(args[1])
    if vob_id ~= nil then
        local state = vob_state(vob_id)
        engine.cmd.set_vob_state(vob_id, state, false)
    end
    return 0
end

return MobExternals

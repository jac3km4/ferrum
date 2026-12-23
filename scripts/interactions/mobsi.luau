--!strict
-- Generic interactive-object (`Mobsi`) state machines, lockpicking, and `Mob_*` records.

local Stations = require("@interactions/stations")
type StationKind = Stations.StationKind

export type MobsiRecord = {
    id: number?,
    tag: string?,
    scheme: string,
    kind: StationKind,
    state: number,
    state_count: number,
    locked: boolean,
    key_instance: string,
    pick_sequence: string,
    use_with_item: string,
    trigger_target: string,
}

export type LockpickResult = {
    ok: boolean,
    opened: boolean,
    broke: boolean,
    cursor: number,
    total: number,
    message: string?,
}

local Mobsi = {}

--- Creates a normalized Mobsi record from decoded VOB fields.
function Mobsi.create(
    scheme: string,
    state: number?,
    state_count: number?,
    locked: boolean?,
    key_instance: string?,
    pick_sequence: string?,
    use_with_item: string?,
    trigger_target: string?,
    tag: string?
): MobsiRecord
    return {
        id = nil,
        tag = tag or "",
        scheme = scheme or "",
        kind = Stations.classify(scheme or ""),
        state = state or 0,
        state_count = state_count or 1,
        locked = locked == true,
        key_instance = key_instance or "",
        pick_sequence = string.upper(pick_sequence or ""),
        use_with_item = use_with_item or "",
        trigger_target = trigger_target or "",
    }
end

--- Applies one interaction to a Mobsi record, returning updated record + feedback message.
function Mobsi.use(
    mob: MobsiRecord,
    key_available: boolean?,
    item_name: string?
): (MobsiRecord, string?, boolean)
    if mob.use_with_item ~= ""
        and (item_name == nil or string.upper(item_name) ~= string.upper(mob.use_with_item))
    then
        return mob, "You need a suitable tool for this.", false
    end
    if mob.locked then
        if key_available == true and mob.key_instance ~= "" then
            mob.locked = false
        elseif item_name ~= nil and mob.key_instance ~= ""
            and string.upper(item_name) == string.upper(mob.key_instance)
        then
            mob.locked = false
        else
            if mob.key_instance ~= "" then
                return mob, "You need the right key.", false
            end
            if mob.pick_sequence ~= "" then
                return mob, "You need lockpicks.", false
            end
            return mob, "Locked.", false
        end
    end
    local count = math.max(1, mob.state_count)
    local message: string? = nil
    if mob.kind == "bed" then
        mob.state = if mob.state == 0 then 1 else 0
        message = if mob.state == 1 then "Sleep" else "Leave bed"
    elseif mob.kind == "bench" then
        mob.state = if mob.state == 0 then 1 else 0
        message = if mob.state == 1 then "Sit" else "Stand"
    elseif mob.kind == "chest" then
        mob.state = if mob.state == 0 then 1 else 0
        message = if mob.state == 1 then "Container opened" else "Container closed"
    elseif mob.kind == "door" then
        mob.state = if mob.state == 0 then count else 0
        message = if mob.state > 0 then "Door opened" else "Door closed"
    elseif mob.kind == "ladder" then
        mob.state = if mob.state >= count then 0 else mob.state + 1
    else
        local active = mob.state == 0
        mob.state = if active then 1 else 0
        message = if mob.kind == "campfire" or mob.kind == "alchemy"
            or mob.kind == "smithing" or mob.kind == "lever"
            then (if active then "Activated" else "Deactivated")
            else nil
    end
    return mob, message, true
end

--- Applies one hidden lockpick input (`L`, `R`, or `U`) with a deterministic break roll.
function Mobsi.lockpick(
    mob: MobsiRecord,
    progress: { sequence: string?, cursor: number?, broken: boolean? },
    input: string,
    break_chance: number,
    roll: number
): LockpickResult
    if mob.locked == false then
        return {
            ok = true,
            opened = true,
            broke = false,
            cursor = progress.cursor or 0,
            total = #(progress.sequence or mob.pick_sequence),
            message = nil,
        }
    end
    if progress.broken == true then
        return {
            ok = false,
            opened = false,
            broke = true,
            cursor = progress.cursor or 0,
            total = #(progress.sequence or mob.pick_sequence),
            message = "The lockpick broke.",
        }
    end
    local sequence = progress.sequence or mob.pick_sequence
    if sequence == nil or sequence == "" then
        return {
            ok = false,
            opened = false,
            broke = false,
            cursor = 0,
            total = 0,
            message = "The lock cannot be picked.",
        }
    end
    local cursor = progress.cursor or 0
    local total = #sequence
    local expected = string.upper(string.sub(sequence, cursor + 1, cursor + 1))
    local got = string.upper(string.sub(input, 1, 1))
    if got == expected then
        cursor += 1
        progress.sequence = sequence
        progress.cursor = cursor
        if cursor >= total then
            progress.broken = false
            mob.locked = false
            return {
                ok = true,
                opened = true,
                broke = false,
                cursor = cursor,
                total = total,
                message = "Lock opened.",
            }
        end
        return {
            ok = true,
            opened = false,
            broke = false,
            cursor = cursor,
            total = total,
            message = nil,
        }
    end
    if roll < math.max(0.0, math.min(1.0, break_chance)) then
        progress.broken = true
        return {
            ok = false,
            opened = false,
            broke = true,
            cursor = cursor,
            total = total,
            message = "The lockpick broke.",
        }
    end
    return {
        ok = true,
        opened = false,
        broke = false,
        cursor = cursor,
        total = total,
        message = "Wrong pick direction.",
    }
end

--- Syncs a mutated Mobsi record back into the ECS interactive entity.
function Mobsi.sync_rust(mob: MobsiRecord)
    if mob.id ~= nil then
        engine.cmd.set_vob_state(mob.id, mob.state, mob.locked)
    end
end

return Mobsi

--!strict

local Dialog = require("@ai/dialog")
local Perception = require("@ai/perception")

local Actors = require("@core/actors")

local HelperExternals = {}

function HelperExternals.CREATEINVITEM(args: { any }): number
    local owner = args[1]
    local item_sym = args[2]
    if type(owner) == "number" and type(item_sym) == "number" then
        engine.cmd.give_instance_item(owner, item_sym, 1)
    end
    return 0
end

function HelperExternals.CREATEINVITEMS(args: { any }): number
    local owner = args[1]
    local item_sym = args[2]
    local count = if type(args[3]) == "number" then math.max(1, math.floor(args[3])) else 1
    if type(owner) == "number" and type(item_sym) == "number" then
        engine.cmd.give_instance_item(owner, item_sym, count)
    end
    return 0
end

function HelperExternals.EQUIPITEM(args: { any }): number
    local owner = args[1]
    local item_sym = args[2]
    if type(owner) == "number" and type(item_sym) == "number" then
        engine.cmd.give_instance_item(owner, item_sym, 1)
        engine.cmd.equip_instance_item(owner, item_sym)
    end
    return 0
end

function HelperExternals.HLP_GETNPC(args: { any }): number?
    local sym_id = args[1]
    if type(sym_id) == "number" and State.actors_by_symbol ~= nil then
        return State.actors_by_symbol[sym_id]
    end
    return nil
end

function HelperExternals.HLP_ISVALIDNPC(args: { any }): number
    local inst = args[1]
    if type(inst) ~= "number" or inst <= 0 then
        return 0
    end
    if State.actors ~= nil and State.actors[inst] ~= nil then
        return 1
    end
    return if engine.vm.instance_symbol("gothic", inst) ~= nil then 1 else 0
end

function HelperExternals.HLP_ISVALIDITEM(args: { any }): number
    local inst = args[1]
    if type(inst) ~= "number" or inst <= 0 then
        return 0
    end
    if State.items ~= nil and State.items[inst] ~= nil then
        return 1
    end
    return if engine.vm.instance_symbol("gothic", inst) ~= nil then 1 else 0
end

function HelperExternals.HLP_GETINSTANCEID(args: { any }): number
    local inst = args[1]
    if type(inst) == "number" then
        return engine.vm.instance_symbol("gothic", inst) or -1
    end
    return -1
end

function HelperExternals.PRINT(args: { any }): number
    local text = args[1]
    if type(text) == "string" then
        engine.cmd.print(text)
    end
    return 0
end

function HelperExternals.PRINTSCREEN(args: { any }): number
    local text = args[1]
    if type(text) == "string" then
        engine.cmd.print(text)
    end
    return 0
end

function HelperExternals.TA_MIN(args: { any }): number
    local inst = args[1]
    if type(inst) == "number" then
        local rec = Actors.get_or_create(inst)
        table.insert(rec.routines, {
            start_h = if type(args[2]) == "number" then args[2] else 0,
            start_m = if type(args[3]) == "number" then args[3] else 0,
            stop_h = if type(args[4]) == "number" then args[4] else 0,
            stop_m = if type(args[5]) == "number" then args[5] else 0,
            state_fn = if type(args[6]) == "number" then args[6] else 0,
            waypoint = if type(args[7]) == "string" then args[7] else "",
        })
    end
    return 0
end

function HelperExternals.INFO_ADDCHOICE(args: { any }): number
    local info_id = args[1]
    local label = args[2]
    local fn_sym = args[3]
    if type(info_id) == "number" and type(label) == "string" and type(fn_sym) == "number" then
        Dialog.add_choice(info_id, label, fn_sym, false)
    end
    return 0
end

function HelperExternals.INFO_CLEARCHOICES(args: { any }): number
    local info_id = args[1]
    if type(info_id) == "number" then
        Dialog.clear_choices(info_id)
    end
    return 0
end

function HelperExternals.LOG_CREATETOPIC(args: { any }): number
    local name = args[1]
    if type(name) == "string" then
        if State.quest_log == nil then
            State.quest_log = {}
        end
        if State.quest_log[name] == nil then
            State.quest_log[name] = { status = "RUNNING", notes = {} }
        end
    end
    return 0
end

function HelperExternals.LOG_SETTOPICSTATUS(args: { any }): number
    local name = args[1]
    local status = args[2]
    if type(name) == "string" then
        if State.quest_log == nil then
            State.quest_log = {}
        end
        local entry = State.quest_log[name]
        if entry == nil then
            entry = { status = "RUNNING", notes = {} }
            State.quest_log[name] = entry
        end
        entry.status = tostring(status or "RUNNING")
    end
    return 0
end

function HelperExternals.LOG_ADDENTRY(args: { any }): number
    local topic = args[1]
    local note = args[2]
    if type(topic) == "string" and type(note) == "string" then
        if State.quest_log == nil then
            State.quest_log = {}
        end
        local entry = State.quest_log[topic]
        if entry == nil then
            entry = { status = "RUNNING", notes = {} }
            State.quest_log[topic] = entry
        end
        table.insert(entry.notes, note)
    end
    return 0
end

function HelperExternals.SND_PLAY(args: { any }): number
    local sfx_name = args[1]
    if type(sfx_name) == "string" then
        engine.cmd.play_sfx(sfx_name, nil, nil)
    end
    return 0
end

function HelperExternals.SND_PLAY3D(args: { any }): number
    local npc = args[1]
    local sfx_name = args[2]
    if type(sfx_name) == "string" then
        local pos = vector.create(0, 0, 0)
        if type(npc) == "number" then
            local actor_pos = engine.world.actor_pose(npc)
            if actor_pos ~= nil then
                pos = actor_pos
            elseif State.actors ~= nil and State.actors[npc] ~= nil then
                local rec = State.actors[npc]
                if type(rec.waypoint) == "string" and rec.waypoint ~= "" then
                    local _id, wp_pos = engine.world.find_waypoint(rec.waypoint)
                    if wp_pos ~= nil then
                        pos = wp_pos
                    end
                end
            end
        end
        engine.cmd.play_sfx(sfx_name, pos, 25.0)
    end
    return 0
end

function HelperExternals.PERC_SETRANGE(args: { any }): number
    local perc_id = args[1]
    local range_cm = args[2]
    if type(perc_id) == "number" and type(range_cm) == "number" then
        Perception.set_range(perc_id, range_cm * 0.01)
    end
    return 0
end

--- Records custom schedule strings supplied by `TA_CS` scripts.
function HelperExternals.TA_CS(args: { any }): number
    local inst = args[1]
    if type(inst) == "number" then
        local rec = Actors.get_or_create(inst)
        rec.ta_cs = {
            script = if type(args[2]) == "string" then args[2] else "",
            routine = if type(args[3]) == "string" then args[3] else "",
        }
    end
    return 0
end

return HelperExternals

--!strict

local Actors = require("@core/actors")

local ModelExternals = {}

function ModelExternals.MDL_SETVISUAL(args: { any }): number
    local inst = args[1]
    local mds = args[2]
    if type(inst) == "number" and type(mds) == "string" then
        local rec = Actors.get_or_create(inst)
        rec.mds = mds
        engine.cmd.set_instance_visual(inst, mds)
    end
    return 0
end

function ModelExternals.MDL_SETVISUALBODY(args: { any }): number
    local inst = args[1]
    local body = args[2]
    local body_tex = if type(args[3]) == "number" then args[3] else 0
    local body_color = if type(args[4]) == "number" then args[4] else 0
    local head = if type(args[5]) == "string" then args[5] else ""
    local head_tex = if type(args[6]) == "number" then args[6] else 0
    local teeth_tex = if type(args[7]) == "number" then args[7] else 0
    local armor = if type(args[8]) == "number" then args[8] else -1
    if type(inst) == "number" and type(body) == "string" then
        local rec = Actors.get_or_create(inst)
        rec.body_mesh = body
        rec.head_mesh = head
        rec.body_tex = body_tex
        rec.body_color = body_color
        rec.head_tex = head_tex
        rec.teeth_tex = teeth_tex
        engine.cmd.set_instance_body_visual(inst, body, head, body_tex, body_color, head_tex, teeth_tex)
        if armor > 0 then
            rec.armor = armor
            engine.cmd.equip_instance_item(inst, armor)
        end
    end
    return 0
end

function ModelExternals.MDL_SETMODELSCALE(args: { any }): number
    local inst = args[1]
    local sx = if type(args[2]) == "number" then args[2] else 1
    local sy = if type(args[3]) == "number" then args[3] else 1
    local sz = if type(args[4]) == "number" then args[4] else 1
    if type(inst) == "number" then
        engine.cmd.set_instance_scale(inst, vector.create(sx, sy, sz))
    end
    return 0
end

function ModelExternals.MDL_SETMODELFATNESS(_args: { any }): number
    return 0
end

function ModelExternals.MDL_APPLYOVERLAYMDS(args: { any }): number
    local inst = args[1]
    local mds = args[2]
    if type(inst) == "number" and type(mds) == "string" then
        local rec = Actors.get_or_create(inst)
        rec.overlay_mds = mds
        engine.cmd.push_overlay(inst, mds)
    end
    return 0
end

function ModelExternals.MDL_REMOVEOVERLAYMDS(args: { any }): number
    local inst = args[1]
    local mds = args[2]
    if type(inst) == "number" and type(mds) == "string" then
        engine.cmd.pop_overlay(inst, mds)
    end
    return 0
end

function ModelExternals.MDL_APPLYRANDOMANI(args: { any }): number
    local inst = args[1]
    if type(inst) ~= "number" then
        return 0
    end
    local rec = Actors.get_or_create(inst)
    local raw = if type(args[2]) == "string" then args[2] else ""
    local third = args[3]
    local count = if type(third) == "number" then math.max(0, math.floor(third)) else 0
    local labels: { string } = {}
    if string.find(raw, ",", 1, true) ~= nil then
        for part in string.gmatch(raw, "[^,]+") do
            local trimmed = string.gsub(part, "^%s*(.-)%s*$", "%1")
            if trimmed ~= "" then
                table.insert(labels, trimmed)
            end
        end
    end
    -- Vanilla script signature supplies a second string (animation name/pattern), not a count.
    if type(third) == "string" and third ~= "" then
        if string.find(third, ",", 1, true) ~= nil then
            for part in string.gmatch(third, "[^,]+") do
                local trimmed = string.gsub(part, "^%s*(.-)%s*$", "%1")
                if trimmed ~= "" then
                    table.insert(labels, trimmed)
                end
            end
        else
            table.insert(labels, third)
        end
        count = math.max(count, #labels)
    end
    local now = State.sim_time or 0
    rec.random_ani = {
        base = raw,
        count = count,
        labels = labels,
        freq = 4.0,
        next_at = now + 2.0,
    }
    rec.random_ani_index = 0
    return 0
end

function ModelExternals.MDL_APPLYRANDOMANIFREQ(args: { any }): number
    local inst = args[1]
    if type(inst) ~= "number" then
        return 0
    end
    local rec = Actors.get_or_create(inst)
    local raw = if type(args[2]) == "string" then args[2] else ""
    local freq = if type(args[3]) == "number" then math.max(0.25, args[3]) else 4.0
    local existing = rec.random_ani
    if existing ~= nil and existing.base == raw then
        existing.freq = freq
    else
        local now = State.sim_time or 0
        rec.random_ani = {
            base = raw,
            count = 0,
            labels = {},
            freq = freq,
            next_at = now + freq,
        }
        rec.random_ani_index = 0
    end
    return 0
end

return ModelExternals

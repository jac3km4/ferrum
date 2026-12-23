--!strict
-- Shared actor-record access, revision-cached sorting, and rules lookup helpers.

local Domain = require("@types/domain")
local G1Rules = require("@rules/g1")
local G2Rules = require("@rules/g2")
type GameRules = Domain.GameRules

local Actors = {}

local cached_ids: { number } = {}
local cached_revision = -1

function Actors.ensure_state()
    if State.actors == nil then
        State.actors = {}
    end
    if State.actors_by_symbol == nil then
        State.actors_by_symbol = {}
    end
    if State.actors_revision == nil then
        State.actors_revision = 0
    end
end

function Actors.bump_revision()
    Actors.ensure_state()
    State.actors_revision = (State.actors_revision or 0) + 1
end

function Actors.get_or_create(inst: number): ScriptActorRecord
    Actors.ensure_state()
    local rec: ScriptActorRecord? = State.actors[inst]
    if rec == nil then
        local symbol = engine.vm.instance_symbol("gothic", inst) or 0
        rec = {
            instance = inst,
            symbol_id = symbol,
            name = engine.vm.get_string("gothic", inst, "name", 0) or "",
            waypoint = "",
            skin = 0,
            face = 0,
            routines = {},
        }
        State.actors[inst] = rec :: ScriptActorRecord
        if type(symbol) == "number" and symbol > 0 then
            State.actors_by_symbol[symbol] = inst
        end
        Actors.bump_revision()
    end
    return rec :: ScriptActorRecord
end

function Actors.get(inst: number): ScriptActorRecord?
    if State.actors == nil then
        return nil
    end
    return State.actors[inst]
end

function Actors.live_pos(inst: number): vector?
    if engine ~= nil and engine.world ~= nil then
        local pos = engine.world.actor_pose(inst)
        if pos ~= nil then
            return pos
        end
    end
    local rec = Actors.get(inst)
    if rec ~= nil and rec.pos ~= nil then
        return rec.pos
    end
    return nil
end

function Actors.pos(inst: number): vector
    if engine ~= nil and engine.world ~= nil then
        local pos = engine.world.actor_pose(inst)
        if pos ~= nil then
            return pos
        end
    end
    local rec = Actors.get(inst)
    if rec ~= nil and rec.pos ~= nil then
        return rec.pos
    end
    if rec ~= nil and type(rec.waypoint) == "string" and rec.waypoint ~= "" then
        local _id, pos = engine.world.find_waypoint(rec.waypoint)
        if pos ~= nil then
            return pos
        end
    end
    return vector.create(0, 0, 0)
end

function Actors.hero_pos(): vector
    if engine ~= nil and engine.world ~= nil then
        local _inst, pos = engine.world.hero_pose()
        if pos ~= nil then
            return pos
        end
    end
    if State.hero_pos ~= nil then
        return State.hero_pos
    end
    return Actors.pos(State.hero_instance or 0)
end

function Actors.hero_fwd(): vector
    if engine ~= nil and engine.world ~= nil then
        local _inst, _pos, fwd = engine.world.hero_pose()
        if fwd ~= nil then
            return fwd
        end
    end
    if State.hero_fwd ~= nil then
        return State.hero_fwd
    end
    return vector.create(0, 0, -1)
end

function Actors.active_rules(): GameRules
    if State.ruleset == "g2" then
        return G2Rules
    end
    return G1Rules
end

function Actors.sorted_ids(): { number }
    Actors.ensure_state()
    local revision = State.actors_revision or 0
    if revision ~= cached_revision then
        cached_revision = revision
        table.clear(cached_ids)
        for id in pairs(State.actors or {}) do
            if type(id) == "number" then
                table.insert(cached_ids, id)
            end
        end
        table.sort(cached_ids)
    end
    return cached_ids
end

function Actors.is_alive(inst: number): boolean
    local rec = Actors.get(inst)
    if rec == nil or rec.dead == true then
        return false
    end
    return true
end

return Actors

--!strict
-- Shared pure-Luau test fixtures for actor tables and deterministic scenario setup.

local Fixtures = {}

--- Returns the live global `State` table as an unrestricted test view.
function Fixtures.frame(): any
    return State
end

--- Builds a plain actor record with common defaults.
function Fixtures.actor(instance: number, name: string, overrides: { [string]: any }?): any
    local actor: any = {
        instance = instance,
        name = name,
        routines = {},
        pos = vector.create(0, 0, 0),
    }
    if overrides ~= nil then
        for key, value in pairs(overrides) do
            actor[key] = value
        end
    end
    return actor
end

--- Installs an actor table into `State`.
function Fixtures.set_actors(actors: { [number]: any })
    local state: any = State
    state.actors = actors
end

return Fixtures

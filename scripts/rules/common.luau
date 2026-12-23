--!strict
-- Shared pure Gothic RPG formulas used by both G1 and G2 rulesets.

local Domain = require("@types/domain")
type ActorView = Domain.ActorView

local Common = {}

--- Returns true for humanoid NPCs/heroes (monsters and undead are excluded by default).
function Common.is_human(actor: ActorView): boolean
    if actor.is_monster == true or actor.is_undead == true then
        return false
    end
    if actor.is_human ~= nil then
        return actor.is_human == true
    end
    return true
end

--- Returns true when a Daedalus guild id is below `GIL_SEPERATOR_HUM`.
function Common.is_human_guild(guild: number, threshold: number?): boolean
    return guild < (threshold or 16)
end

--- Gothic fall damage given impact speed in m/s.
function Common.fall_damage(actor: ActorView, speed: number): number
    local g = 9.81
    local t = speed / g
    local height_m = 0.5 * g * t * t
    local threshold = actor.fall_height_threshold or 0.0
    local per_meter = actor.fall_damage_per_meter or 0.0
    local prot = actor.protection_fall or 0.0
    if height_m <= threshold then
        return 0
    end
    local raw = math.floor(per_meter * (height_m - threshold) - prot)
    return math.max(0, raw)
end

return Common

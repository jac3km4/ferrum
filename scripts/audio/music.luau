--!strict
-- Adaptive music policy: zone/hour/combat urgency to DirectMusic transition directives.

export type MusicUrgency = "standard" | "threat" | "fight"

local Music = {}

function Music.is_night(hour: number): boolean
    return hour >= 22 or hour < 6
end

function Music.apply(zone_prefix: string?, default_prefix: string?, _hour: number, urgency: string)
    engine.cmd.set_music_policy(zone_prefix, default_prefix, urgency, 0.8)
end

--- Evaluates live zone/combat context and emits the adaptive music directive.
function Music.update(hero_instance: number, hero_pos: vector)
    local active_zone, default_zone = engine.world.music_zone(hero_pos)
    local urgency = "standard"
    local rows = engine.world.query_sphere(hero_pos, 28.0, "actor")
    for _, row in ipairs(rows) do
        if row.id ~= hero_instance
            and type(row.hp) == "number"
            and type(row.max_hp) == "number"
            and row.hp > 0.0
            and row.hp < row.max_hp - 0.5
        then
            urgency = "threat"
            break
        end
    end
    Music.apply(active_zone, default_zone, engine.clock.hour(), urgency)
end

return Music

--!strict
-- Event-driven HUD stat-bar synchronization from authoritative Daedalus/state vitals.

local Hud = {}

function Hud.visible_mana(panel: string?): boolean
    return panel == "dialog"
        or panel == "inventory"
        or panel == "container"
        or panel == "trade"
        or panel == "character"
        or panel == "quest_log"
end

--- Publishes HP/mana/breath bars for the live Hero.
function Hud.sync(hero_instance: number?, motor_state: string?, panel: string?)
    local hero = hero_instance or (State.hero_instance or 0)
    if hero <= 0 then
        return
    end
    local stats = engine.vm.get_actor_combat_stats(hero)
    local hp = if type(stats) == "table" and type(stats.hp) == "number" then stats.hp else 100.0
    local max_hp = if type(stats) == "table" and type(stats.max_hp) == "number" and stats.max_hp > 0
        then stats.max_hp
        else 100.0
    local mana = if type(stats) == "table" and type(stats.mana) == "number" then stats.mana else 0.0
    local max_mana = if type(stats) == "table" and type(stats.max_mana) == "number" and stats.max_mana > 0
        then stats.max_mana
        else 100.0
    engine.ui.set_stat_bar("hp", hp, max_hp, true)
    engine.ui.set_stat_bar("mana", mana, max_mana, Hud.visible_mana(panel))
    local diving = motor_state == "diving"
    engine.ui.set_stat_bar("breath", if diving then 100.0 else 0.0, 100.0, diving)
end


return Hud

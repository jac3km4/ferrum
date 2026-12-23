--!strict
-- Character sheet stat rows derived from Daedalus C_NPC attributes/protections.

export type CharacterStat = { key: string, value: string }

local Character = {}

function Character.stats(hero_instance: number?): { CharacterStat }
    local hero = hero_instance or (State.hero_instance or 0)
    if hero <= 0 then
        return {}
    end
    local stats = engine.vm.get_actor_combat_stats(hero)
    if type(stats) ~= "table" then
        return {}
    end
    local name = engine.vm.get_string("gothic", hero, "name", 0) or "Hero"
    return {
        { key = "Name", value = name },
        { key = "Level", value = tostring(stats.level or 0) },
        { key = "Guild", value = tostring(stats.guild or 0) },
        { key = "HP", value = tostring(stats.hp or 0) },
        { key = "Mana", value = tostring(stats.mana or 0) },
        { key = "Strength", value = tostring(stats.strength or 0) },
        { key = "Dexterity", value = tostring(stats.dexterity or 0) },
        { key = "Protection Edge", value = tostring(stats.protection_edge or 0) },
        { key = "Protection Blunt", value = tostring(stats.protection_blunt or 0) },
        { key = "Protection Point", value = tostring(stats.protection_point or 0) },
        { key = "Protection Fire", value = tostring(stats.protection_fire or 0) },
        { key = "Protection Magic", value = tostring(stats.protection_magic or 0) },
    }
end

function Character.sync(hero_instance: number?)
    local stats = Character.stats(hero_instance)
    local rows = {}
    for _, stat in ipairs(stats) do
        table.insert(rows, { label = stat.key .. ": " .. stat.value, style = "normal" })
    end
    engine.ui.set_character_stats(stats)
    engine.ui.set_panel("character", {
        title = "CHARACTER",
        background_key = "STATUS_BACK",
        rows = rows,
    })
end

return Character

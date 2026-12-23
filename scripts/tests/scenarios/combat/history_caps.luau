--!strict

return function(): (number, number)
    local Combat = require("@combat/combat")
    local Magic = require("@combat/magic")
    local g1 = require("@rules/g1")
    local S = require("@tests/fixtures").frame()
    S.actors = {
        [1] = {
            instance = 1,
            actor = {
                strength = 20,
                dexterity = 20,
                hp = 100,
                max_hp = 100,
                protection_edge = 0,
                protection_blunt = 0,
                protection_point = 0,
                protection_fire = 0,
                protection_magic = 0,
                lockpick_talent = 1,
                mana = 100,
                max_mana = 100,
                is_human = true,
            },
        },
    }
    local hits: { any } = {}
    for i = 1, 300 do
        table.insert(hits, { attacker = 1, victim = 1, damage = i })
    end
    S.combat_hits = hits
    Combat.apply_damage(1, 1, 1, g1, 0.0)

    local casts: { any } = {}
    for i = 1, 300 do
        table.insert(casts, { caster = 1, target = 1, spell = "LIGHT", mana_cost = 0, time = i })
    end
    S.spell_casts = casts
    Magic.cast(1, S.actors[1].actor, 1, vector.create(1, 0, 0), "LIGHT", g1, 1.0)
    return #Combat.snapshot(), #Magic.snapshot()
end

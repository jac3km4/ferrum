--!strict

return function(): (number, number, boolean, boolean, boolean, boolean, number)
    local Combat = require("@combat/combat")
    local g1 = require("@rules/g1")
    local g2 = require("@rules/g2")
    local S = require("@tests/fixtures").frame()
    S.actors = {
        [1] = {
            instance = 1,
            actor = {
                strength = 30,
                dexterity = 10,
                hp = 50,
                max_hp = 50,
                protection_edge = 0,
                protection_blunt = 0,
                protection_point = 0,
                protection_fire = 0,
                protection_magic = 0,
                lockpick_talent = 0,
                is_human = true,
            },
        },
        [2] = {
            instance = 2,
            actor = {
                strength = 10,
                dexterity = 10,
                hp = 30,
                max_hp = 30,
                protection_edge = 5,
                protection_blunt = 5,
                protection_point = 5,
                protection_fire = 0,
                protection_magic = 0,
                lockpick_talent = 0,
                is_human = true,
            },
        },
        [3] = {
            instance = 3,
            actor = {
                strength = 30,
                dexterity = 10,
                hp = 20,
                max_hp = 20,
                protection_edge = 0,
                protection_blunt = 0,
                protection_point = 0,
                protection_fire = 0,
                protection_magic = 0,
                lockpick_talent = 0,
                is_monster = true,
            },
        },
    }
    local r1 = Combat.melee_hit(1, 2, { damage = 15, is_blunt = false }, false, g1, 0.0)
    local r2 = Combat.apply_damage(1, 2, 100, g1, 0.1)
    local r3 = Combat.melee_hit(1, 3, { damage = 30, is_blunt = false }, true, g2, 0.2)
    return r1.damage, r1.hp_after, r2.unconscious, r2.dead, r3.dead, r3.unconscious, #Combat.snapshot()
end

--!strict

local A = require("@tests/assert")
local Domain = require("@types/domain")
local g1 = require("@rules/g1")
local g2 = require("@rules/g2")

local function actor(overrides: { [string]: any }): any
    local base: { [string]: any } = {
        strength = 10, dexterity = 10, hp = 50, max_hp = 50,
        protection_edge = 0, protection_blunt = 0, protection_point = 0,
        protection_fire = 0, protection_magic = 0, lockpick_talent = 0,
        is_human = true,
    }
    for key, value in pairs(overrides) do
        base[key] = value
    end
    return base
end

return {
    name = "rules",
    run = function()
        local atk = actor({ strength = 40, dexterity = 35, lockpick_talent = 2 })
        local soft = actor({ protection_edge = 10, protection_blunt = 10, protection_point = 10 })
        local weapon: Domain.WeaponView = { damage = 20, is_blunt = false }
        local blunt: Domain.WeaponView = { damage = 20, is_blunt = true }
        local blunt_target = actor({ protection_edge = 50, protection_blunt = 5 })
        A.equal(g1.min_damage, 0)
        A.equal(g2.min_damage, 5)
        A.equal(g1.aivar.party_member, 36)
        A.equal(g2.aivar.party_member, 15)
        local heavy = actor({ protection_edge = 50, protection_blunt = 50, protection_point = 50 })
        local small = actor({})
        local light: Domain.WeaponView = { damage = 15, is_blunt = false }
        A.equal(g1.calc_melee_damage(small, heavy, light, false), 0)
        A.equal(g2.calc_melee_damage(small, heavy, light, false), 5)
        A.equal(g1.calc_melee_damage(atk, soft, weapon, false), 50)
        A.equal(g1.calc_melee_damage(atk, soft, weapon, true), 70)
        A.equal(g1.calc_melee_damage(atk, blunt_target, blunt, false), 55)
        A.equal(g2.calc_melee_damage(atk, soft, weapon, true), 50)
        A.equal(g1.calc_ranged_damage(atk, soft, weapon), 10)
        A.near(g1.calc_lockpick_break_chance(atk), 0.25, 1e-6)
        A.near(g2.calc_lockpick_break_chance(atk), 0.65, 1e-6)
        local armored30 = actor({ protection_edge = 30, protection_blunt = 30, protection_point = 30 })
        local weak = actor({ protection_edge = 10, protection_blunt = 10, protection_point = 10 })
        local monster = actor({ is_human = false, is_monster = true })
        local undead = actor({ is_undead = true })
        local naked = actor({ strength = 0, dexterity = 0, hp = 1, max_hp = 1 })
        local immune = actor({ spell_immune = true })
        A.equal(g1.calc_melee_damage(atk, armored30, weapon, true), 50)
        A.equal(g1.calc_ranged_damage(atk, soft, weapon, 10, true), 30)
        A.equal(g2.calc_melee_damage(atk, weak, weapon, false), 5)
        A.equal(g2.calc_melee_damage(atk, weak, weapon, true), 50)
        A.equal(g2.calc_melee_damage(atk, armored30, weapon, false), 5)
        A.equal(g2.calc_ranged_damage(atk, soft, weapon, 15), 45)
        A.falsy(g1.should_drop_unconscious(monster, atk))
        A.truthy(g1.should_drop_unconscious(soft, atk))
        A.truthy(g2.should_drop_unconscious(soft, atk))
        A.falsy(g2.should_drop_unconscious(undead, atk))
        A.near(g1.calc_lockpick_break_chance(naked), 1.0, 1e-6)
        A.equal(g1.can_collide_with_spell(soft, { target_collect = 1 }), true)
        A.equal(g2.can_collide_with_spell(immune, { target_collect = 1 }), false)
    end,
}

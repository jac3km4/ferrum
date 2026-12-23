--!strict

return function(): (boolean, boolean, boolean, number, number, boolean)
    local Magic = require("@combat/magic")
    local Ranged = require("@combat/ranged")
    local g1 = require("@rules/g1")
    local S = require("@tests/fixtures").frame()
    S.actors = {
        [100] = {
            instance = 100,
            actor = {
                strength = 20,
                dexterity = 30,
                hp = 80,
                max_hp = 80,
                protection_edge = 0,
                protection_blunt = 0,
                protection_point = 0,
                protection_fire = 0,
                protection_magic = 0,
                lockpick_talent = 1,
                mana = 25,
                max_mana = 25,
                is_human = true,
            },
        },
        [200] = {
            instance = 200,
            actor = {
                strength = 10,
                dexterity = 10,
                hp = 60,
                max_hp = 60,
                protection_edge = 10,
                protection_blunt = 10,
                protection_point = 10,
                protection_fire = 0,
                protection_magic = 0,
                lockpick_talent = 0,
                is_human = true,
            },
        },
    }
    local vel = Ranged.ballistic_velocity(
        vector.create(0, 1.5, 0),
        vector.create(10, 0.5, 0),
        30,
        9.81
    )
    local launched = Ranged.launch(100, vector.create(0, 1.5, 0), vector.create(10, 0.5, 0), "arrow")
    local cast_res = Magic.cast(
        100,
        S.actors[100].actor,
        200,
        vector.create(8, 0, -4),
        "FIREBOLT",
        g1,
        1.0
    )
    local ok = pcall(function()
        __ferrum_dispatch_external("WLD_ASSIGNROOMTOGUILD", { "OC_HUT", 5 })
        __ferrum_dispatch_external("AI_ATTACK", { 100 })
        __ferrum_dispatch_external("MOB_GETSTATE", { 1 })
        __ferrum_dispatch_external("NPC_SETTARGET", { 100, 200 })
    end)
    return vel == nil, launched, cast_res.ok, cast_res.mana_left, S.actors[100].actor.mana, ok
end

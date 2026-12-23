--!strict

local A = require("@tests/assert")
local Focus = require("@ai/focus")
local Mobsi = require("@interactions/mobsi")

return {
    name = "focus_mobsi",
    run = function()
        local hero = vector.create(0, 0, 0)
        local fwd = vector.create(0, 0, -1)
        local target = vector.create(0, 0, -3)
        local score = Focus.score(hero, fwd, target, 1.0, 10.0)
        A.truthy(score ~= nil)
        A.near(score :: number, 1.0 * (0.65 * 0.7 + 0.35 * 1.0), 1e-5)
        A.equal(Focus.score(hero, fwd, vector.create(0, 0, 3), 1.0, 10.0), nil)
        local best = Focus.select({
            { kind = "item", id = 1, label = "Apple", priority = 0.7, max_dist = 5.0, pos = vector.create(0, 0, -2) },
            { kind = "actor", id = 2, label = "Diego", priority = 1.0, max_dist = 10.0, pos = vector.create(0, 0, -3) },
        }, hero, fwd)
        A.truthy(best ~= nil)
        A.equal((best :: any).kind, "actor")
        A.equal(Focus.action_hint("CHESTBIG_OC_01"), "[F] Open")
        A.equal(Focus.action_hint("BED_1"), "[F] Sleep")

        local mob = Mobsi.create("CHESTBIG_OC_01", 0, 1, true, "ITKEY_CHEST", "LRRL", "", "CHEST_01_TRIG", "CHEST_01")
        local progress: { sequence: string?, cursor: number?, broken: boolean? } = { cursor = 0, broken = false }
        local r1 = Mobsi.lockpick(mob, progress, "L", 0.0, 0.5)
        A.truthy(r1.ok)
        A.equal(r1.cursor, 1)
        local r2 = Mobsi.lockpick(mob, progress, "R", 0.0, 0.5)
        A.equal(r2.cursor, 2)
        A.falsy(mob.locked == false)
        Mobsi.lockpick(mob, progress, "R", 0.0, 0.5)
        Mobsi.lockpick(mob, progress, "L", 0.0, 0.5)
        local r5 = Mobsi.lockpick(mob, progress, "L", 0.0, 0.5)
        A.truthy(r5.opened)
        A.falsy(mob.locked)
    end,
}

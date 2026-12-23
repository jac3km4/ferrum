--!strict
--!nolint BuiltinGlobalWrite

return function(): ()
    local Probe = require("@tests/test_probe")
    __ferrum_dispatch_external = function(name, args)
        if string.upper(name) == "TESTMARK" and type(args[1]) == "number" then
            table.insert(Probe.marks, args[1])
        end
        return 0
    end
    table.clear(Probe.marks)
    local S = require("@tests/fixtures").frame()
    S.actors = {
        [10] = {
            instance = 10,
            name = "Monster",
            routines = {},
            pos = vector.create(0, 0, 5),
            actor = { hp = 10, max_hp = 10, is_human = false, is_monster = true },
            is_human = false,
        },
        [20] = {
            instance = 20,
            name = "Hero",
            routines = {},
            pos = vector.create(0, 0, 0),
        },
    }
    local Perception = require("@ai/perception")
    local perc = engine.vm.find_symbol("gothic", "ZS_PERCEIVE")
    local dmg = engine.vm.find_symbol("gothic", "ZS_DAMAGED")
    Perception.set_range(Perception.PERC_ASSESSPLAYER, 10.0)
    Perception.enable(10, Perception.PERC_ASSESSPLAYER, perc or 0)
    Perception.set_range(Perception.PERC_ASSESSDAMAGE, 10.0)
    Perception.enable(10, Perception.PERC_ASSESSDAMAGE, dmg or 0)
    Perception.tick_all(1.0, 0.5, vector.create(0, 0, 0), 20)
    Perception.on_damage(10, 20, 5, 2.0)
end

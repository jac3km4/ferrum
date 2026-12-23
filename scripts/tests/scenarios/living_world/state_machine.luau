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
    S.sim_time = 0
    local sym = engine.vm.find_symbol("gothic", "ZS_TEST")
    S.actors = {
        [10] = {
            instance = 10,
            name = "TestMonster",
            routines = {},
            pos = vector.create(0, 0, 0),
            start_aistate = sym or 0,
            is_human = false,
        },
    }
    S.hero_pos = vector.create(0, 0, 0)
end

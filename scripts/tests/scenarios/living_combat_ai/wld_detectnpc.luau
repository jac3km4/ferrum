--!strict

return function(): (number, number?, number)
    local World = require("@externals/world")
    local S = require("@tests/fixtures").frame()
    S.hero_instance = 20
    S.actors = {
        [10] = { instance = 10, pos = vector.create(0, 0, 0), symbol_id = 100, routines = {} },
        [20] = {
            instance = 20,
            pos = vector.create(3, 0, 0),
            symbol_id = 200,
            state = 77,
            actor = { hp = 10, max_hp = 10, guild = 5 },
        },
        [30] = {
            instance = 30,
            pos = vector.create(4, 0, 0),
            symbol_id = 300,
            state = 77,
            actor = { hp = 10, max_hp = 10, guild = 2 },
        },
    }
    local ret = World.WLD_DETECTNPC({ 10, 200, 77, 5, true })
    local other = engine.vm.get_global_instance("gothic", "OTHER")
    local miss = World.WLD_DETECTNPC({ 10, 200, 77, 99, false })
    return ret, other, miss
end

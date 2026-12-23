--!strict
--!nolint BuiltinGlobalWrite

return function(): (number, number?, number)
    local S = require("@tests/fixtures").frame()
    __ferrum_dispatch_external = function(name, args)
        S.externals = S.externals or {}
        S.externals[name] = args
        return 0
    end
    S.actors = {
        [10] = { instance = 10, target = 20, pos = vector.create(0, 0, 0) },
        [20] = { instance = 20, pos = vector.create(1, 0, 0), actor = { hp = 10, max_hp = 10 } },
    }
    local Npc = require("@externals/npc")
    local out_ret = Npc.NPC_GETTARGET({ 10 })
    local out_other = engine.vm.get_global_instance("gothic", "OTHER")
    S.actors[20].actor.hp = 0
    local out_dead_ret = Npc.NPC_GETTARGET({ 10 })
    return out_ret, out_other, out_dead_ret
end

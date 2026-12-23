--!strict
--!nolint BuiltinGlobalWrite

return function(): (number, boolean, number)
    local S = require("@tests/fixtures").frame()
    local AiQueue = require("@ai/queue")
    __ferrum_dispatch_external = function(_name, _args)
        return 0
    end
    S.sim_time = 1.0
    S.actors = {
        [10] = {
            instance = 10,
            pos = vector.create(0, 0, 0),
            yaw = 0,
            routines = {},
            actor = { hp = 20, max_hp = 20, is_monster = true, is_human = false },
        },
    }
    local first = engine.world.find_free_point(vector.create(0, 0, 0), "FP_ROAM", 60.0, 10)
    local acquired = if first ~= nil then engine.world.acquire_free_point(first, 10) else false
    S.actors[10].current_fp = first
    local second = engine.world.find_free_point(vector.create(0, 0, 0), "FP_ROAM", 60.0, 10, first)
    local Ai = require("@externals/ai")
    Ai.AI_GOTONEXTFP({ 10, "FP_ROAM" })
    AiQueue.tick_actor(10, 1.0, 0.016)
    return first or 0, acquired, second or -1
end

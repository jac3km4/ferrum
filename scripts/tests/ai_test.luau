--!strict

local A = require("@tests/assert")
local Routine = require("@ai/routine")
local AiQueue = require("@ai/queue")

return {
    name = "ai",
    run = function()
        A.truthy(Routine.is_time_in_range(23, 0, 22, 0, 6, 0), "midnight wrap inside")
        A.truthy(Routine.is_time_in_range(5, 59, 22, 0, 6, 0), "midnight wrap before end")
        A.falsy(Routine.is_time_in_range(12, 0, 22, 0, 6, 0), "midnight wrap outside")
        A.falsy(Routine.is_time_in_range(6, 0, 22, 0, 6, 0), "end is exclusive")
        local hero = vector.create(0, 0, 0)
        A.equal(Routine.classify_lod(hero, vector.create(10, 0, 0)), "near")
        A.equal(Routine.classify_lod(hero, vector.create(60, 0, 0)), "mid")
        A.equal(Routine.classify_lod(hero, vector.create(200, 0, 0)), "far")
        State.ai_queues = {}
        State.active_queue_actors = {}
        State.ai_barriers = {}
        State.dialog_order_seq = 0
        State.dialog_transcript = {}
        AiQueue.begin_dialog()
        A.equal(AiQueue.next_order_id(), 0)
        A.equal(AiQueue.next_order_id(), 1)
        AiQueue.enqueue(1, { kind = "Wait", duration = 0.0 })
        A.truthy(AiQueue.has_pending(1))
        AiQueue.tick_actor(1, 0.0, 0.016)
        A.falsy(AiQueue.has_pending(1))
    end,
}

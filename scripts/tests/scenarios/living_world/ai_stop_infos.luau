--!strict

return function(): ()
    local S = require("@tests/fixtures").frame()
    S.actors = {
        [10] = { instance = 10, name = "Diego", routines = {} },
        [20] = { instance = 20, name = "Hero", routines = {} },
    }
    S.dialog = {
        active = true,
        npc = 10,
        hero = 20,
        info_options = {},
        waiting_lines = false,
    }
    local AiQueue = require("@ai/queue")
    AiQueue.begin_dialog()
    AiQueue.enqueue_output(20, 10, "HERO_LAST_LINE", 1.0, "Output")
    __ferrum_dispatch_external("AI_StopProcessInfos", { 10 })
end

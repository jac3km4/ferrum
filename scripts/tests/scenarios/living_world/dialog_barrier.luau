--!strict

return function(): ()
    local S = require("@tests/fixtures").frame()
    local AiQueue = require("@ai/queue")
    S.actors = {
        [10] = { instance = 10, name = "Diego", routines = {} },
        [20] = { instance = 20, name = "Hero", routines = {} },
    }
    AiQueue.begin_dialog()
    AiQueue.enqueue_output(10, 20, "DIA_DIEGO_HELLO_11_00", 1.0, "Output")
    AiQueue.enqueue_output(20, 10, "DIA_HERO_REPLY_15_01", 1.0, "Output")
    AiQueue.enqueue_output(10, 20, "DIA_DIEGO_WELCOME_11_02", 1.0, "Output")
    AiQueue.enqueue_stop_dialog(10, 20)
end

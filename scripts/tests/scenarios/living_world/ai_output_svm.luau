--!strict

return function(speaker: number): ()
    local S = require("@tests/fixtures").frame()
    S.sim_time = S.sim_time or 0
    S.actors = {
        [speaker] = { instance = speaker, name = "Diego", routines = {} },
    }
    __ferrum_dispatch_external("AI_OutputSVM", { speaker, speaker, "$DIRTYTHIEF" })
    require("@ai/queue").tick_all(S.sim_time, 1.0 / 60.0)
end

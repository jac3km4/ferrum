--!strict

return function(): ()
    local S = require("@tests/fixtures").frame()
    S.hero_pos = vector.create(0, 0, 0)
    S.actors = {
        [50] = {
            instance = 50,
            name = "Guard",
            pos = vector.create(100, 0, 0),
            routines = {
                {
                    start_h = 8,
                    start_m = 0,
                    stop_h = 22,
                    stop_m = 0,
                    state_fn = 0,
                    waypoint = "WP_WORK",
                },
                {
                    start_h = 22,
                    start_m = 0,
                    stop_h = 8,
                    stop_m = 0,
                    state_fn = 0,
                    waypoint = "WP_SLEEP",
                },
            },
        },
    }
end

--!strict

return function(): (boolean, string)
    local FightAi = require("@combat/fight_ai")
    local tables = FightAi.load_tables(1)
    local has_key = tables["my_w_focus"] ~= nil
    local state_view: FightAi.FightAiState = {
        distance_m = 1.0,
        weapon_range_m = 1.8,
        guard_range_m = 2.5,
        far_range_m = 15.0,
        weapon_state = "w1h",
        in_focus_angle = true,
        target_prehit = false,
        target_running = false,
        hit_flag = false,
    }
    local chosen = FightAi.choose_move(state_view, tables, 0.1)
    return has_key, chosen
end

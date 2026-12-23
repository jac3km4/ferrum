--!strict

local A = require("@tests/assert")
local Melee = require("@combat/melee")
local FightAi = require("@combat/fight_ai")

return {
    name = "combat",
    run = function()
        local state = Melee.new(0.8)
        Melee.start(state, 10.0)
        A.equal(Melee.on_tag(state, "DEF_OPT_FRAME", 10.1), "optimal_frame")
        A.equal(Melee.on_tag(state, "DEF_WINDOW", 10.2, 0.4), "combo_window")
        A.truthy(Melee.request_combo(state, 10.3))
        A.equal(Melee.on_tag(state, "DEF_HIT_END", 10.5), "combo_chain")
        A.equal(state.combo_stage, 1)
        A.equal(Melee.on_tag(state, "DEF_PAR_FRAME", 11.0, 0.3), "parry_window")
        A.truthy(Melee.can_parry(state, 11.1))
        A.truthy(Melee.try_parry(state, 11.1))
        A.falsy(Melee.can_parry(state, 11.2))
        A.equal(FightAi.action_from_move("ATTACK"), "attack")
        A.equal(FightAi.action_from_move("PARRY"), "parry")
        A.equal(FightAi.action_from_move("JUMP_BACK"), "dodge")
        A.equal(FightAi.action_from_move("RUN_BACK"), "move")
        A.equal(FightAi.action_from_move("TURN"), "turn")
        A.equal(FightAi.action_from_move("WAIT"), "wait")
        local moves = { enemy_prehit = { "ATTACK" }, my_w_focus = { "ATTACK", "PARRY" } }
        local state_view: FightAi.FightAiState = {
            distance_m = 1.5, weapon_range_m = 2.0, guard_range_m = 5.0, far_range_m = 30.0,
            weapon_state = "w1h", in_focus_angle = true, target_prehit = true,
            target_running = false, hit_flag = false,
        }
        A.equal(FightAi.choose_move(state_view, moves, 0.0), "ATTACK")
        A.equal(FightAi.action_from_move("ATTACK_SIDE"), "attack")
        local defensive: FightAi.FightAiState = {
            distance_m = 1.5, weapon_range_m = 2.0, guard_range_m = 5.0, far_range_m = 30.0,
            weapon_state = "w1h", in_focus_angle = true, target_prehit = false,
            target_running = false, hit_flag = false,
        }
        A.equal(FightAi.choose_move(defensive, moves, 0.75), "PARRY")
    end,
}

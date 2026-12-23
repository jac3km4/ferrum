--!strict
-- `Fight.dat` decision table interpreter reproducing Gothic fight queue
-- range-band and enemy-action priorities.

export type WeaponState = "none" | "fist" | "w1h" | "w2h" | "bow" | "cbow" | "mage"

export type FightAiState = {
    distance_m: number,
    weapon_range_m: number,
    guard_range_m: number,
    far_range_m: number,
    mage_range_m: number?,
    weapon_state: WeaponState,
    in_focus_angle: boolean,
    target_prehit: boolean,
    target_running: boolean,
    hit_flag: boolean,
    body_running: boolean?,
}

export type FightAiTable = {
    [string]: { string },
}

export type FightAiAction =
    | "NONE"
    | "TURN"
    | "RUN"
    | "STRAFE"
    | "ATTACK"
    | "PARRY"
    | "WAIT"
    | "JUMP_BACK"
    | "TURN_TO_HIT"
    | "STAND_UP"

local FightAi = {}

local function normalize_table(source: FightAiTable?): FightAiTable
    local out: FightAiTable = {}
    if source == nil then
        return out
    end
    for key, moves in pairs(source) do
        if type(moves) == "table" then
            local copy: { string } = {}
            for i, move in ipairs(moves) do
                if type(move) == "string" then
                    local upper = string.upper(move)
                    if upper == "NOP" then
                        break
                    end
                    copy[i] = upper
                end
            end
            if #copy > 0 then
                out[string.lower(key)] = copy
            end
        end
    end
    return out
end

--- Loads a `Fight.dat` `C_FIGHTAI` instance's move table via the fight VM slot.
function FightAi.load_move_table(symbol_name: string, max_moves: number?): { string }
    local limit = max_moves or 8
    local moves: { string } = {}
    local sym = engine.vm.find_symbol("fight", string.upper(symbol_name))
    if sym == nil then
        return moves
    end
    local inst = engine.vm.instantiate_by_id("fight", sym)
    if inst == nil then
        return moves
    end
    -- Exact FightAiMove enum values from FIGHT.DAT (not sequential 1..17).
    local move_names: { [number]: string } = {
        [0] = "NOP",
        [1] = "RUN",
        [2] = "RUN_BACK",
        [3] = "JUMP_BACK",
        [4] = "TURN",
        [5] = "STRAFE",
        [6] = "ATTACK",
        [7] = "ATTACK_SIDE",
        [8] = "ATTACK_FRONT",
        [9] = "ATTACK_TRIPLE",
        [10] = "ATTACK_WHIRL",
        [11] = "ATTACK_MASTER",
        [15] = "TURN_TO_HIT",
        [17] = "PARRY",
        [18] = "STAND_UP",
        [19] = "WAIT",
        [23] = "WAIT_LONGER",
        [24] = "WAIT_EXT",
    }
    for i = 0, limit - 1 do
        local raw = engine.vm.get_int("fight", inst, "move", i)
        if raw == nil or raw == 0 then
            break
        end
        table.insert(moves, move_names[raw] or "NOP")
    end
    return moves
end

--- Loads all 17 `FA_*` decision tables for a fight tactic id (e.g. `1`).
function FightAi.load_tables(tactic_id: number): FightAiTable
    local suffixes: { string } = {
        "ENEMY_PREHIT_",
        "ENEMY_STORMPREHIT_",
        "MY_W_COMBO_",
        "MY_W_RUNTO_",
        "MY_W_STRAFE_",
        "MY_W_FOCUS_",
        "MY_W_NOFOCUS_",
        "MY_G_COMBO_",
        "MY_G_RUNTO_",
        "MY_G_STRAFE_",
        "MY_G_FOCUS_",
        "MY_G_NOFOCUS_",
        "MY_G_FK_NOFOCUS_",
        "MY_FK_FOCUS_",
        "MY_FK_NOFOCUS_",
        "MY_FK_FOCUS_FAR_",
        "MY_FK_NOFOCUS_FAR_",
        "MY_FK_FOCUS_MAG_",
        "MY_FK_NOFOCUS_MAG_",
    }
    if State.fight_tactics == nil then
        State.fight_tactics = {}
    end
    local tactics = State.fight_tactics :: { [number]: FightAiTable }
    local cached = tactics[tactic_id]
    if cached ~= nil then
        return cached
    end
    local tables: { [string]: { string } } = {}
    for _, suffix in ipairs(suffixes) do
        local key = string.lower(suffix):gsub("_$", "")
        local symbol = "FA_" .. suffix .. tostring(tactic_id)
        local moves = FightAi.load_move_table(symbol)
        if #moves > 0 then
            tables[key] = moves
        end
    end
    local normalized = normalize_table(tables)
    tactics[tactic_id] = normalized
    return normalized
end

local function pick_move(moves: { string }?, roll: number): string?
    if moves == nil or #moves == 0 then
        return nil
    end
    local clamped = math.clamp(roll, 0.0, 0.999999)
    local idx = math.floor(clamped * #moves) + 1
    local move = moves[idx]
    if move == nil or move == "" or move == "NOP" then
        return nil
    end
    return move
end

--- Chooses the next fight move using the exact Gothic priority order.
--- `roll` is deterministic in [0, 1) and selects from the chosen table.
function FightAi.choose_move(state: FightAiState, raw_table: FightAiTable?, roll: number?): string
    local table_: FightAiTable = raw_table or {}
    local r = roll or 0.0

    if state.hit_flag then
        local m = pick_move(table_["my_w_strafe"], r) or pick_move(table_["my_g_strafe"], r)
        if m ~= nil then
            return m
        end
    end

    local focus = state.in_focus_angle
    local running = state.target_running or state.body_running == true
    local in_w = state.distance_m <= state.weapon_range_m
    local in_g = state.distance_m <= state.guard_range_m

    if state.target_prehit and in_w and focus then
        local pre = if running then table_["enemy_stormprehit"] else nil
        local m = pick_move(pre, r) or pick_move(table_["enemy_prehit"], r)
        if m ~= nil then
            return m
        end
    end

    if state.weapon_state == "fist" or state.weapon_state == "w1h" or state.weapon_state == "w2h" then
        if in_w then
            if focus and running then
                local m = pick_move(table_["my_w_runto"], r)
                if m ~= nil then
                    return m
                end
            end
            if focus and not running then
                local m = pick_move(table_["my_w_focus"], r)
                if m ~= nil then
                    return m
                end
            end
            local m = pick_move(table_["my_w_nofocus"], r) or pick_move(table_["my_w_combo"], r)
            if m ~= nil then
                return m
            end
        end
        if in_g then
            if focus and running then
                local m = pick_move(table_["my_g_runto"], r)
                if m ~= nil then
                    return m
                end
            end
            if focus and not running then
                local m = pick_move(table_["my_g_focus"], r)
                if m ~= nil then
                    return m
                end
            end
            local m = pick_move(table_["my_g_strafe"], r) or pick_move(table_["my_g_nofocus"], r)
            if m ~= nil then
                return m
            end
        end
    end

    if state.weapon_state == "mage" then
        local mage_range = state.mage_range_m or 30.0
        if state.distance_m <= mage_range then
            local m = pick_move(table_["my_fk_focus_mag"], r) or pick_move(table_["my_fk_nofocus_mag"], r)
            if m ~= nil then
                return m
            end
        end
    end

    if state.distance_m <= state.far_range_m and focus then
        local m = pick_move(table_["my_fk_focus_far"], r)
        if m ~= nil then
            return m
        end
    end
    local far = pick_move(table_["my_fk_nofocus_far"], r)
        or pick_move(table_["my_w_nofocus"], r)
        or pick_move(table_["my_fk_nofocus"], r)
    if far ~= nil then
        return far
    end
    return "NONE"
end

--- Maps Daedalus `Fight.dat` AI moves to an executable action category.
function FightAi.action_from_move(move: string): string
    local upper = string.upper(move)
    if upper == "ATTACK" or upper == "ATTACK_SIDE" or upper == "ATTACK_FRONT"
        or upper == "ATTACK_TRIPLE" or upper == "ATTACK_WHIRL" or upper == "ATTACK_MASTER"
        or upper == "TURN_TO_HIT"
    then
        return "attack"
    elseif upper == "PARRY" then
        return "parry"
    elseif upper == "STRAFE" then
        return "strafe"
    elseif upper == "RUN" or upper == "RUN_BACK" then
        return "move"
    elseif upper == "TURN" then
        return "turn"
    elseif upper == "JUMP_BACK" then
        return "dodge"
    elseif upper == "WAIT" or upper == "WAIT_EXT" or upper == "WAIT_LONGER" then
        return "wait"
    end
    return "none"
end

return FightAi

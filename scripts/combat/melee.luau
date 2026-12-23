--!strict
-- Directional melee combat state: combo chaining (`DEF_OPT_FRAME` / `DEF_WINDOW` /
-- `DEF_HIT_END`) and parry windows (`DEF_PAR_FRAME`).

local Actors = require("@core/actors")
local Combat = require("@combat/combat")

export type MeleeState = {
    attacking: boolean,
    attack_serial: number,
    combo_stage: number,
    started_at: number,
    duration: number,
    combo_window_open: boolean,
    combo_open_until: number,
    combo_queued: boolean,
    parry_window_open: boolean,
    parry_until: number,
    optimal_frame: boolean,
    last_tag: string?,
    hit_ended: boolean,
}

local Melee = {}

local DEFAULT_ATTACK_DURATION = 0.80
local DEFAULT_COMBO_WINDOW = 0.35
local DEFAULT_PARRY_WINDOW = 0.30

function Melee.new(duration: number?): MeleeState
    return {
        attacking = false,
        attack_serial = 0,
        combo_stage = 0,
        started_at = 0,
        duration = duration or DEFAULT_ATTACK_DURATION,
        combo_window_open = false,
        combo_open_until = 0,
        combo_queued = false,
        parry_window_open = false,
        parry_until = 0,
        optimal_frame = false,
        last_tag = nil,
        hit_ended = false,
    }
end

--- Starts a new melee swing; `duration` is the full swing animation length.
function Melee.start(state: MeleeState, now: number, duration: number?): MeleeState
    state.attacking = true
    state.attack_serial += 1
    state.started_at = now
    state.duration = duration or state.duration or DEFAULT_ATTACK_DURATION
    state.combo_window_open = false
    state.combo_open_until = 0
    state.combo_queued = false
    state.parry_window_open = false
    state.parry_until = 0
    state.optimal_frame = false
    state.hit_ended = false
    state.last_tag = nil
    return state
end

--- Advances timed windows; safe to call every fixed tick.
function Melee.advance(state: MeleeState, now: number)
    if state.combo_window_open and now > state.combo_open_until then
        state.combo_window_open = false
        state.combo_queued = false
    end
    if state.parry_window_open and now > state.parry_until then
        state.parry_window_open = false
    end
end

--- Handles an animation frame tag (`DEF_OPT_FRAME`, `DEF_WINDOW`, `DEF_HIT_END`,
--- `DEF_PAR_FRAME`) and returns the gameplay transition (or nil if not relevant).
function Melee.on_tag(
    state: MeleeState,
    tag: string,
    now: number,
    window_secs: number?
): string?
    local upper = string.upper(tag)
    state.last_tag = upper
    Melee.advance(state, now)

    if upper == "DEF_OPT_FRAME" then
        state.optimal_frame = true
        return "optimal_frame"
    elseif upper == "DEF_WINDOW" then
        state.combo_window_open = true
        state.combo_open_until = now + (window_secs or DEFAULT_COMBO_WINDOW)
        return "combo_window"
    elseif upper == "DEF_PAR_FRAME" then
        state.parry_window_open = true
        state.parry_until = now + (window_secs or DEFAULT_PARRY_WINDOW)
        return "parry_window"
    elseif upper == "DEF_HIT_END" then
        state.combo_window_open = false
        state.parry_window_open = false
        state.hit_ended = true
        if state.combo_queued then
            state.combo_queued = false
            state.combo_stage += 1
            state.attack_serial += 1
            state.attacking = true
            state.started_at = now
            state.optimal_frame = false
            state.hit_ended = false
            return "combo_chain"
        end
        state.attacking = false
        return "hit_end"
    end
    return nil
end

--- Buffers a follow-up attack while the combo window is open. Returns true if queued.
function Melee.request_combo(state: MeleeState, now: number): boolean
    Melee.advance(state, now)
    if state.attacking and state.combo_window_open and now <= state.combo_open_until then
        state.combo_queued = true
        return true
    end
    return false
end

--- Returns true while the current swing is inside its combo chaining window.
function Melee.can_chain(state: MeleeState, now: number): boolean
    Melee.advance(state, now)
    return state.attacking and state.combo_window_open and now <= state.combo_open_until
end

--- Returns true while `DEF_PAR_FRAME` is active (can negate an incoming frontal hit).
function Melee.can_parry(state: MeleeState, now: number): boolean
    Melee.advance(state, now)
    return state.parry_window_open and now <= state.parry_until
end

--- Attempts to parry; consumes the active parry window on success.
function Melee.try_parry(state: MeleeState, now: number): boolean
    if not Melee.can_parry(state, now) then
        return false
    end
    state.parry_window_open = false
    state.parry_until = 0
    return true
end

--- Routes Hero melee swings through the active Gothic ruleset.
function Melee.on_hero_attack(
    attacker_id: number,
    target_id: number,
    weapon_drawn: boolean,
    now: number
)
    local rules = Actors.active_rules()
    local attacker = State.actors and State.actors[attacker_id]
    if attacker == nil then
        return
    end
    local serial = (attacker.attack_serial or 0) + 1
    attacker.attack_serial = serial
    local weapon_damage = 0
    if weapon_drawn then
        weapon_damage = attacker.weapon_damage or 10
        if type(attacker.melee_weapon) == "number" and attacker.melee_weapon > 0 then
            local vm_damage = engine.vm.get_int("gothic", attacker.melee_weapon, "damage", 0)
            if type(vm_damage) == "number" and vm_damage > 0 then
                weapon_damage = vm_damage
            end
        end
    end
    local crit = (serial % 7) == 0
    Combat.melee_hit(
        attacker_id,
        target_id,
        { damage = weapon_damage, is_blunt = false },
        crit,
        rules,
        now
    )
end

return Melee

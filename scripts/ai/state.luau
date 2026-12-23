--!strict
-- Shared Daedalus `ZS_*` state-machine runner (`Init` -> `_Loop` -> `_End`) for
-- NPC routines, monster schedulers, and external state transitions.

local Actors = require("@core/actors")
local AiQueue = require("@ai/queue")

local StateMachine = {}

local TICK_INTERVAL_SECS = 0.25

local function ensure_state()
    if State.ai_states == nil then
        State.ai_states = {}
    end
end

--- Returns true when `actor` currently has a live `ZS_*` state.
function StateMachine.is_active(actor: number): boolean
    ensure_state()
    local entry = State.ai_states[actor]
    return entry ~= nil and entry.active == true
end

--- Returns the currently active state symbol id for `actor`, if any.
function StateMachine.current(actor: number): number?
    ensure_state()
    local entry = State.ai_states[actor]
    if entry == nil then
        return nil
    end
    return entry.state_sym
end

local function actor_rec(actor: number): ScriptActorRecord?
    if State.actors ~= nil then
        return State.actors[actor]
    end
    return nil
end

local function set_actor_state(actor: number, state_sym: number)
    local rec = actor_rec(actor)
    if rec == nil then
        return
    end
    if type(rec.state) == "number" and rec.state ~= 0 and rec.state ~= state_sym then
        rec.prev_state = rec.state
    end
    rec.state = state_sym
end

local function clear_actor_state(actor: number)
    local rec = actor_rec(actor)
    if rec == nil then
        return
    end
    if type(rec.state) == "number" and rec.state ~= 0 then
        rec.prev_state = rec.state
    end
    rec.state = 0
end

local function other_for(actor: number, hero: number?): number?
    local rec = actor_rec(actor)
    if rec ~= nil and type(rec.target) == "number" and rec.target > 0 then
        return rec.target
    end
    return hero
end

--- Enters `state_sym` on `actor`, invoking its init function and resolving `_Loop`/`_End`.
function StateMachine.start(
    actor: number,
    state_sym: number,
    other_override: number?,
    victim_override: number?
): boolean
    ensure_state()
    if type(actor) ~= "number" or type(state_sym) ~= "number" or state_sym <= 0 then
        return false
    end
    local existing = State.ai_states[actor]
    if existing ~= nil and existing.state_sym == state_sym and existing.active == true then
        return false
    end
    if existing ~= nil then
        StateMachine.stop(actor, true)
    end
    set_actor_state(actor, state_sym)

    local state_name = engine.vm.symbol_name("gothic", state_sym)
    if state_name == nil then
        return false
    end
    local upper = string.upper(state_name)
    local loop_sym = engine.vm.find_symbol("gothic", upper .. "_LOOP")
    local end_sym = engine.vm.find_symbol("gothic", upper .. "_END")
    local now = State.sim_time or 0

    State.ai_states[actor] = {
        state_sym = state_sym,
        state_name = upper,
        loop_sym = loop_sym,
        end_sym = end_sym,
        started_at = now,
        last_tick = -1000,
        active = true,
        other_inst = other_override,
        victim_inst = victim_override,
    }

    local hero = engine.vm.get_global_instance("gothic", "HERO")
    local other = if type(other_override) == "number" then other_override else other_for(actor, hero)
    local victim = if type(victim_override) == "number" then victim_override else nil
    engine.vm.call_scoped("gothic", state_sym, {}, actor, other, victim)
    return true
end

--- Leaves `actor`'s active state, optionally invoking its `_End` function.
function StateMachine.stop(actor: number, run_end: boolean?)
    ensure_state()
    local entry = State.ai_states[actor]
    if entry == nil then
        return
    end
    State.ai_states[actor] = nil
    clear_actor_state(actor)
    if run_end ~= false and entry.end_sym ~= nil then
        local hero = engine.vm.get_global_instance("gothic", "HERO")
        local other = if type(entry.other_inst) == "number" then entry.other_inst else other_for(actor, hero)
        local victim = if type(entry.victim_inst) == "number" then entry.victim_inst else nil
        engine.vm.call_scoped("gothic", entry.end_sym, {}, actor, other, victim)
    end
end

--- Ticks `actor`'s active state when its AI queue is empty. Returns true when the state completed.
function StateMachine.tick(actor: number, now_secs: number): boolean
    ensure_state()
    local entry = State.ai_states[actor]
    if entry == nil or entry.active ~= true then
        return false
    end
    if AiQueue.has_pending(actor, now_secs) then
        return false
    end
    if now_secs - (entry.last_tick or -1000) < TICK_INTERVAL_SECS then
        return false
    end
    entry.last_tick = now_secs

    local hero = engine.vm.get_global_instance("gothic", "HERO")
    local other = if type(entry.other_inst) == "number" then entry.other_inst else other_for(actor, hero)
    local victim = if type(entry.victim_inst) == "number" then entry.victim_inst else nil
    if entry.loop_sym ~= nil then
        local ret = engine.vm.call_scoped("gothic", entry.loop_sym, {}, actor, other, victim)
        if type(ret) == "number" and ret ~= 0 then
            StateMachine.stop(actor, true)
            return true
        end
        return false
    end

    local rules = Actors.active_rules()
    if rules.zs_missing_loop_ends_state == true then
        StateMachine.stop(actor, true)
        return true
    end
    return false
end

--- Returns seconds since `actor` entered its active state.
function StateMachine.state_time(actor: number, now_secs: number): number
    ensure_state()
    local entry = State.ai_states[actor]
    if entry == nil then
        return 0
    end
    return math.max(0, now_secs - (entry.started_at or now_secs))
end

--- Sets `actor`'s state elapsed clock to `seconds` (for `Npc_SetStateTime`).
function StateMachine.set_state_time(actor: number, seconds: number, now_secs: number)
    ensure_state()
    local entry = State.ai_states[actor]
    if entry ~= nil then
        entry.started_at = now_secs - math.max(0, seconds)
    end
end

return StateMachine

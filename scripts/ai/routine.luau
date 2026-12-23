--!strict
-- `TA_Min` daily routine scheduler and Near/Mid/Far NPC simulation LOD bands.

export type RoutineEntry = {
    start_h: number,
    start_m: number,
    stop_h: number,
    stop_m: number,
    state_fn: number,
    waypoint: string,
}

export type LodBand = "near" | "mid" | "far"

local Actors = require("@core/actors")
local AiQueue = require("@ai/queue")
local StateMachine = require("@ai/state")

local NEAR_DIST_M = 35.0
local MID_DIST_M = 80.0
local MID_TICK_INTERVAL_SECS = 0.2 -- 5 Hz
local STATE_RESTART_COOLDOWN_SECS = 0.25

local Routine = {
    NEAR_DIST_M = NEAR_DIST_M,
    MID_DIST_M = MID_DIST_M,
}

local function to_minutes(h: number, m: number): number
    return (h % 24) * 60 + (m % 60)
end

--- Returns true if `(hour, minute)` falls within `[start_h:start_m, stop_h:stop_m)`,
--- handling midnight wrap-around (e.g. 22:00 -> 06:00).
function Routine.is_time_in_range(
    hour: number,
    minute: number,
    start_h: number,
    start_m: number,
    stop_h: number,
    stop_m: number
): boolean
    local now = to_minutes(hour, minute)
    local t1 = to_minutes(start_h, start_m)
    local t2 = to_minutes(stop_h, stop_m)
    if t1 == t2 then
        return true
    elseif t1 < t2 then
        return now >= t1 and now < t2
    else
        return now >= t1 or now < t2
    end
end

--- Finds the active `TA_Min` routine entry for `(hour, minute)`, or nil.
function Routine.find_active_entry(entries: { RoutineEntry }, hour: number, minute: number): (number?, RoutineEntry?)
    for idx, entry in ipairs(entries) do
        if Routine.is_time_in_range(hour, minute, entry.start_h, entry.start_m, entry.stop_h, entry.stop_m) then
            return idx, entry
        end
    end
    return nil, nil
end

--- Classifies an NPC into Near (<=35m), Mid (35..80m), or Far (>80m) simulation LOD.
function Routine.classify_lod(hero_pos: vector, npc_pos: vector): LodBand
    local dx = npc_pos.x - hero_pos.x
    local dy = npc_pos.y - hero_pos.y
    local dz = npc_pos.z - hero_pos.z
    local dist_sq = dx * dx + dy * dy + dz * dz
    if dist_sq <= NEAR_DIST_M * NEAR_DIST_M then
        return "near"
    elseif dist_sq <= MID_DIST_M * MID_DIST_M then
        return "mid"
    else
        return "far"
    end
end

--- Writes the actor's active waypoint string into the Daedalus `self.wp` member.
local function sync_wp(inst: number, wp_name: string)
    if wp_name ~= "" then
        engine.vm.set_string("gothic", inst, "wp", wp_name, 0)
    end
end

local function can_restart_state(actor_rec: ScriptActorRecord, now_secs: number): boolean
    return now_secs - (actor_rec.last_state_completed_at or -1000) >= STATE_RESTART_COOLDOWN_SECS
end

--- Evaluates an actor's daily routine for the current world clock and applies LOD movement.
function Routine.update_actor(
    actor_rec: ScriptActorRecord,
    hero_pos: vector,
    hour: number,
    minute: number,
    now_secs: number
): boolean
    if actor_rec.dead == true or actor_rec.unconscious == true then
        return false
    end
    local session = State.dialog
    if session ~= nil and session.active and session.npc == actor_rec.instance then
        return false
    end

    local rec_pos = actor_rec.pos
    local npc_pos: vector
    if rec_pos ~= nil and Routine.classify_lod(hero_pos, rec_pos) == "far" then
        npc_pos = rec_pos
    else
        local live_pos = engine.world.actor_pose(actor_rec.instance)
        npc_pos = if live_pos ~= nil then live_pos
            elseif rec_pos ~= nil then rec_pos
            else vector.create(0, 0, 0)
    end
    local lod = Routine.classify_lod(hero_pos, npc_pos)
    actor_rec.lod = lod
    local minute_key = hour * 60 + minute
    if lod == "far" and actor_rec.last_far_minute == minute_key then
        return false
    end
    actor_rec.last_far_minute = minute_key
    local entries = actor_rec.routines

    -- Monsters and other routine-less NPCs run their `start_aistate` scheduler.
    if entries == nil or #entries == 0 then
        if lod ~= "far" then
            local start_state = actor_rec.start_aistate or 0
            if type(start_state) == "number" and start_state > 0 then
                if StateMachine.is_active(actor_rec.instance) then
                    local completed = StateMachine.tick(actor_rec.instance, now_secs)
                    if completed then
                        actor_rec.last_state_completed_at = now_secs
                    end
                elseif can_restart_state(actor_rec, now_secs) then
                    StateMachine.start(actor_rec.instance, start_state)
                end
            end
        end
        return false
    end

    local function tick_random_animation()
        local ra = actor_rec.random_ani
        if ra == nil then
            return
        end
        if now_secs < (ra.next_at or 0) then
            return
        end
        local anim: string? = nil
        local labels = ra.labels
        if labels ~= nil and #labels > 0 then
            local next_index = ((actor_rec.random_ani_index or 0) % #labels) + 1
            actor_rec.random_ani_index = next_index
            anim = labels[next_index]
        elseif type(ra.base) == "string" and ra.base ~= "" then
            local count = ra.count or 0
            if count > 1 and string.match(ra.base, "%d$") == nil then
                local next_index = ((actor_rec.random_ani_index or 0) % count) + 1
                actor_rec.random_ani_index = next_index
                anim = ra.base .. tostring(next_index)
            else
                anim = ra.base
            end
        end
        if anim ~= nil and engine ~= nil then
            engine.cmd.play_anim(actor_rec.instance, anim, 0, false)
        end
        ra.next_at = now_secs + math.max(1.0, ra.freq or 4.0)
    end
    if lod == "mid" then
        local last = actor_rec.last_lod_tick or 0
        if now_secs - last < MID_TICK_INTERVAL_SECS then
            return false
        end
        actor_rec.last_lod_tick = now_secs
    end
    if lod ~= "far" then
        tick_random_animation()
    end

    local active_idx, entry = Routine.find_active_entry(entries, hour, minute)
    if active_idx == nil or entry == nil then
        return false
    end

    local changed = actor_rec.active_routine_idx ~= active_idx
    if changed then
        actor_rec.active_routine_idx = active_idx
        StateMachine.stop(actor_rec.instance, true)
        actor_rec.routine_state_idx = nil
        actor_rec.waypoint = entry.waypoint
        sync_wp(actor_rec.instance, entry.waypoint)
        local _wp_id, wp_pos, wp_dir = engine.world.find_waypoint(entry.waypoint)
        if wp_pos ~= nil then
            local yaw = if wp_dir ~= nil then math.atan2(-wp_dir.x, -wp_dir.z) else 0.0
            if lod == "far" then
                -- Far-NPC LOD: teleport directly to routine destination on time boundary.
                engine.cmd.teleport(actor_rec.instance, wp_pos, yaw)
                engine.cmd.set_move_intent(actor_rec.instance, vector.create(0, 0, 0), 0.0, yaw)
                actor_rec.yaw = yaw
                AiQueue.clear(actor_rec.instance)
            else
                -- Near/Mid band: follow the WayNet path through the AI queue.
                AiQueue.enqueue(actor_rec.instance, {
                    kind = "GoToPoint",
                    str_arg = entry.waypoint,
                    speed = 2.6,
                })
            end
        end
    end

    -- Start the active ZS_* state function on routine change or entry into the near/mid LOD band.
    if lod ~= "far" and entry.state_fn ~= nil and entry.state_fn > 0 then
        if actor_rec.routine_state_idx ~= active_idx then
            if can_restart_state(actor_rec, now_secs) then
                actor_rec.routine_state_idx = active_idx
                StateMachine.start(actor_rec.instance, entry.state_fn)
            end
        else
            local completed = StateMachine.tick(actor_rec.instance, now_secs)
            if completed then
                actor_rec.routine_state_idx = nil
                actor_rec.last_state_completed_at = now_secs
            end
        end
    end

    return changed
end

function Routine.tick_all(hero_pos: vector, now_secs: number)
    if State.actors == nil then
        return
    end
    local h = engine.clock.hour()
    local m = engine.clock.minute()
    local minute_key = h * 60 + m
    for _, id in ipairs(Actors.sorted_ids()) do
        local rec = State.actors[id]
        if rec ~= nil and rec.instance ~= nil and rec.instance ~= State.hero_instance then
            -- Far-LOD actors only reschedule when their routine minute changes.
            if rec.pos ~= nil
                and Routine.classify_lod(hero_pos, rec.pos) == "far"
                and rec.last_far_minute == minute_key
            then
                rec.lod = "far"
            else
                Routine.update_actor(rec, hero_pos, h, m, now_secs)
            end
        end
    end
end

AiQueue.set_continue_routine_handler(function(
    _actor: number,
    rec: ScriptActorRecord,
    hero_pos: vector,
    now_secs: number
)
    Routine.update_actor(rec, hero_pos, engine.clock.hour(), engine.clock.minute(), now_secs)
end)

return Routine


--!strict
local Actors = require("@core/actors")
local FightAi = require("@combat/fight_ai")
local Combat = require("@combat/combat")
-- 50-action per-actor AI FIFO queue with exact two-NPC `aiOutOrderId` dialog barrier,
-- WayNet path following, focus/turn alignment, routines, and combat/dialog actions.

export type AiActionKind =
    -- Movement (9)
    "GoToNpc" | "GoToPoint" | "GoToNextFp" | "GotoItem" | "Teleport" | "SetWalkMode" | "AlignToWp" | "AlignToFp" | "Flee"
    -- Gaze / Turn (9)
    | "LookAt" | "LookAtNpc" | "StopLookAt" | "TurnToNpc" | "TurnAway" | "WhirlToNpc" | "PointAt" | "PointAtNpc" | "StopPointAt"
    -- Posture / Anim (5)
    | "PlayAnim" | "PlayAnimBs" | "StandUp" | "StandUpQuick" | "Wait"
    -- Combat (10)
    | "DrawWeapon" | "DrawWeaponMelee" | "DrawWeaponRange" | "DrawSpell" | "RemoveWeapon" | "Attack" | "Dodge" | "FinishingMove" | "UnEquipWeapons" | "UnEquipArmor"
    -- Items / Mobs (8)
    | "EquipArmor" | "EquipBestArmor" | "EquipMelee" | "EquipRange" | "TakeItem" | "UseItem" | "UseItemToState" | "UseMob"
    -- Dialog / Print (6)
    | "ProcessInfo" | "StopProcessInfo" | "Output" | "OutputSvm" | "OutputSvmOverlay" | "PrintScreen"
    -- States (3)
    | "StartState" | "ContinueRoutine" | "SetNpcsToState"

export type AiAction = {
    kind: AiActionKind,
    target: number?,
    other_inst: number?,
    victim_inst: number?,
    radius: number?,
    str_arg: string?,
    voice_key: string?,
    num_arg: number?,
    vec_arg: vector?,
    order_id: number?,
    duration: number?,
    elapsed: number?,
    started: boolean?,
    speed: number?,
    nav_points: { any }?,
    nav_index: number?,
    nav_waypoint: string?,
    nav_final_dir: vector?,
    nav_final_yaw: number?,
    arrival_radius: number?,
    fp_id: number?,
}

local AiQueue = {}

local continue_routine_handler: ((number, ScriptActorRecord, vector, number) -> ())? = nil
local dialog_stop_handler: (() -> ())? = nil
local state_start_handler: ((number, number, number?, number?) -> boolean)? = nil

--- Registers the routine module's continuation hook without introducing a require cycle.
function AiQueue.set_continue_routine_handler(handler: (number, ScriptActorRecord, vector, number) -> ())
    continue_routine_handler = handler
end

--- Registers the dialog module's StopProcessInfo completion hook.
function AiQueue.set_dialog_stop_handler(handler: () -> ())
    dialog_stop_handler = handler
end

--- Registers the state-machine runner hook used by StartState/SetNpcsToState actions.
function AiQueue.set_state_start_handler(handler: (number, number, number?, number?) -> boolean)
    state_start_handler = handler
end

local function start_state(actor: number, state_sym: number, other: number?, victim: number?): boolean
    if state_start_handler ~= nil then
        return state_start_handler(actor, state_sym, other, victim)
    end
    return false
end

local function ensure_state()
    if State.ai_queues == nil then
        State.ai_queues = {}
    end
    if State.active_queue_actors == nil then
        State.active_queue_actors = {}
    end
    if State.ai_barriers == nil then
        State.ai_barriers = {}
    end
    if State.dialog_order_seq == nil then
        State.dialog_order_seq = 0
    end
    if State.dialog_transcript == nil then
        State.dialog_transcript = {}
    end
end

function AiQueue.get_queue(actor: number): { AiAction }
    ensure_state()
    local q: { AiAction }? = State.ai_queues[actor]
    if q == nil then
        q = {}
        State.ai_queues[actor] = q
    end
    return q :: { AiAction }
end

function AiQueue.clear(actor: number)
    ensure_state()
    State.ai_queues[actor] = {}
    State.active_queue_actors[actor] = nil
    State.ai_barriers[actor] = 0
end

function AiQueue.enqueue(actor: number, action: AiAction)
    local q = AiQueue.get_queue(actor)
    table.insert(q, action)
    State.active_queue_actors[actor] = true
end

function AiQueue.has_pending(actor: number, now_secs: number?): boolean
    ensure_state()
    local q = State.ai_queues[actor]
    if q ~= nil and #q > 0 then
        return true
    end
    local barrier = State.ai_barriers[actor] or 0
    return now_secs ~= nil and barrier > now_secs
end

function AiQueue.begin_dialog(): number
    ensure_state()
    State.dialog_order_seq = 0
    return 0
end

function AiQueue.next_order_id(): number
    ensure_state()
    local id = State.dialog_order_seq
    State.dialog_order_seq = id + 1
    return id
end

function AiQueue.enqueue_output(
    actor: number,
    partner: number?,
    cutscene_name: string,
    duration_secs: number?,
    kind: AiActionKind?,
    voice_key: string?
): number
    local order_id = AiQueue.next_order_id()
    AiQueue.enqueue(actor, {
        kind = kind or "Output",
        target = partner,
        str_arg = cutscene_name,
        voice_key = voice_key,
        order_id = order_id,
        duration = duration_secs or 1.5,
        elapsed = 0,
        started = false,
    })
    return order_id
end

function AiQueue.enqueue_stop_dialog(actor: number, partner: number?): number
    local order_id = AiQueue.next_order_id()
    AiQueue.enqueue(actor, {
        kind = "StopProcessInfo",
        target = partner,
        order_id = order_id,
    })
    return order_id
end

local function is_ordered_dialog_action(kind: AiActionKind): boolean
    return kind == "Output"
        or kind == "OutputSvm"
        or kind == "StopProcessInfo"
end

--- Returns true when `actor` has queued dialogue output/stop actions or a line still sounding.
function AiQueue.has_pending_dialog(actor: number, now_secs: number?): boolean
    ensure_state()
    local q: { AiAction }? = State.ai_queues[actor]
    if q ~= nil then
        for _, act in ipairs(q) do
            if is_ordered_dialog_action(act.kind) then
                return true
            end
        end
    end
    local barrier = State.ai_barriers[actor] or 0
    return now_secs ~= nil and barrier > now_secs
end

--- Drops queued dialogue actions for `actor` while preserving non-dialog AI actions.
function AiQueue.clear_dialog_actions(actor: number)
    ensure_state()
    local q: { AiAction }? = State.ai_queues[actor]
    if q ~= nil then
        local kept: { AiAction } = {}
        for _, act in ipairs(q) do
            if not is_ordered_dialog_action(act.kind) then
                table.insert(kept, act)
            end
        end
        State.ai_queues[actor] = kept
        if #kept == 0 then
            State.active_queue_actors[actor] = nil
        else
            State.active_queue_actors[actor] = true
        end
    end
    State.ai_barriers[actor] = 0
end

function AiQueue.min_pending_order_id(actor: number): number?
    ensure_state()
    local q: { AiAction }? = State.ai_queues[actor]
    if q == nil then
        return nil
    end
    local min_id: number? = nil
    for _, act in ipairs(q) do
        if is_ordered_dialog_action(act.kind) and act.order_id ~= nil then
            if min_id == nil or act.order_id < min_id then
                min_id = act.order_id
            end
        end
    end
    return min_id
end

local function actor_name(actor: number): string
    if State.actors ~= nil and State.actors[actor] ~= nil and State.actors[actor].name ~= "" then
        return State.actors[actor].name
    end
    return engine.vm.get_string("gothic", actor, "name", 0) or "NPC"
end

local function actor_rec(actor: number): ScriptActorRecord?
    if State.actors ~= nil then
        return State.actors[actor]
    end
    return nil
end

local function actor_yaw(actor: number): number
    local rec = actor_rec(actor)
    if rec ~= nil and rec.yaw ~= nil then
        return rec.yaw
    end
    return 0.0
end

local function horizontal_dist(a: vector, b: vector): number
    local dx = a.x - b.x
    local dz = a.z - b.z
    return math.sqrt(dx * dx + dz * dz)
end

local function yaw_to(from: vector, to: vector): number?
    local dx = to.x - from.x
    local dz = to.z - from.z
    if dx * dx + dz * dz < 1e-8 then
        return nil
    end
    return math.atan2(-dx, -dz)
end

local function angle_diff(a: number, b: number): number
    local diff = (a - b + math.pi) % (2.0 * math.pi)
    if diff < 0.0 then
        diff += 2.0 * math.pi
    end
    return math.abs(diff - math.pi)
end

local function face_point(actor: number, target_pos: vector): boolean
    local yaw = yaw_to(Actors.pos(actor), target_pos)
    if yaw == nil then
        return true
    end
    engine.cmd.set_move_intent(actor, vector.create(0, 0, 0), 0.0, yaw)
    return angle_diff(yaw, actor_yaw(actor)) <= 0.18
end

local function face_dir(actor: number, dir: vector?): boolean
    if dir == nil or (dir.x * dir.x + dir.z * dir.z) < 1e-8 then
        return true
    end
    local yaw = math.atan2(-dir.x, -dir.z)
    engine.cmd.set_move_intent(actor, vector.create(0, 0, 0), 0.0, yaw)
    return angle_diff(yaw, actor_yaw(actor)) <= 0.18
end

local function waypoint_path(from_pos: vector, dest_name: string): { any }?
    local dest_id, dest_pos, dest_dir = engine.world.find_waypoint(dest_name)
    if dest_pos == nil then
        return nil
    end
    local points: { any } = {}
    local near_id, _near_pos = engine.world.nearest_waypoint(from_pos)
    if near_id ~= nil and dest_id ~= nil then
        local path = engine.world.find_path(near_id, dest_id)
        if type(path) == "table" then
            for _, wp_id in ipairs(path) do
                local pos, dir = engine.world.waypoint_pos(wp_id)
                if pos ~= nil then
                    table.insert(points, { pos = pos, dir = dir })
                end
            end
        end
    end
    if #points == 0 then
        table.insert(points, { pos = dest_pos, dir = dest_dir })
    else
        local last = points[#points]
        if horizontal_dist(last.pos, dest_pos) > 0.1 then
            table.insert(points, { pos = dest_pos, dir = dest_dir })
        else
            last.pos = dest_pos
            last.dir = dest_dir
        end
    end
    return points
end

--- Advances an action along its precomputed navigation points; returns true once arrived.
local function tick_nav(actor: number, act: any): boolean
    local rec = actor_rec(actor)
    local pos = Actors.pos(actor)
    local points = act.nav_points
    if points == nil then
        points = {}
        act.nav_points = points
        act.nav_index = 1
    end
    local idx = act.nav_index or 1
    local arrival = act.arrival_radius or 0.75
    while points[idx] ~= nil do
        local target = points[idx].pos
        if horizontal_dist(pos, target) <= arrival then
            idx += 1
        else
            break
        end
    end
    act.nav_index = idx
    local pt = points[idx]
    if pt == nil then
        local yaw = act.nav_final_yaw
        if yaw == nil and act.nav_final_dir ~= nil then
            yaw = math.atan2(-act.nav_final_dir.x, -act.nav_final_dir.z)
        end
        if yaw == nil then
            yaw = actor_yaw(actor)
        end
        engine.cmd.set_move_intent(actor, vector.create(0, 0, 0), 0.0, yaw)
        if rec ~= nil and act.nav_waypoint ~= nil and act.nav_waypoint ~= "" then
            rec.waypoint = act.nav_waypoint
            engine.vm.set_string("gothic", actor, "wp", act.nav_waypoint, 0)
        end
        return true
    end
    local dx = pt.pos.x - pos.x
    local dz = pt.pos.z - pos.z
    local len = math.sqrt(dx * dx + dz * dz)
    if len < 1e-5 then
        act.nav_index = idx + 1
        return false
    end
    local dir = vector.create(dx / len, 0.0, dz / len)
    local yaw = math.atan2(-dx, -dz)
    engine.cmd.set_move_intent(actor, dir, act.speed or 2.6, yaw)
    return false
end

local function init_nav_points(actor: number, act: any, points: { any }?)
    act.nav_points = points or {}
    act.nav_index = 1
end

function AiQueue.tick_actor(actor: number, now_secs: number, dt_secs: number)
    ensure_state()
    local actor_record = if State.actors ~= nil then State.actors[actor] else nil
    if actor_record ~= nil
        and (actor_record.dead == true or actor_record.unconscious == true)
    then
        AiQueue.clear(actor)
        return
    end
    local q: { AiAction }? = State.ai_queues[actor]
    if q == nil or #q == 0 then
        return
    end

    local act = q[1]
    local barrier = State.ai_barriers[actor] or 0

    -- Overlay speech is non-blocking: play it once and keep the queue moving.
    if act.kind == "OutputSvmOverlay" then
        local line_text = act.str_arg or ""
        local voice_key = act.voice_key or line_text
        local dur = act.duration or 1.5
        if not act.started then
            act.started = true
            engine.cmd.play_voice(actor, voice_key .. ".WAV")
            engine.cmd.show_subtitle(actor_name(actor), line_text, actor == State.hero_instance)
            engine.cmd.start_morph(actor, "VISEME", math.floor(dur * 1000))
        end
        table.remove(q, 1)
        return
    end

    if is_ordered_dialog_action(act.kind) then
        local partner = act.target
        if partner ~= nil then
            local partner_min = AiQueue.min_pending_order_id(partner)
            if partner_min ~= nil and act.order_id ~= nil and partner_min < act.order_id then
                -- Wait for partner's earlier-ordered line to finish first!
                return
            end
            local partner_barrier = State.ai_barriers[partner] or 0
            if partner_barrier > now_secs then
                return
            end
        end
        if barrier > now_secs then
            return
        end

        if act.kind == "StopProcessInfo" then
            table.remove(q, 1)
            State.active_subtitle = nil
            engine.cmd.show_subtitle(nil, nil)
            engine.cmd.set_dialog_choices({})
            if dialog_stop_handler ~= nil then
                dialog_stop_handler()
            end
            return
        end

        -- Execute dialog line (Output / OutputSvm / OutputSvmOverlay)
        local line_text = act.str_arg or ""
        local voice_key = act.voice_key or line_text
        local dur = act.duration or 1.5
        if not act.started then
            act.started = true
            act.elapsed = 0
            State.ai_barriers[actor] = now_secs + dur
            State.active_subtitle = {
                actor = actor,
                expires_at = now_secs + dur,
            }
            local speaker_name = actor_name(actor)
            engine.cmd.play_voice(actor, voice_key .. ".WAV")
            engine.cmd.show_subtitle(speaker_name, line_text, actor == State.hero_instance)
            engine.cmd.start_morph(actor, "VISEME", math.floor(dur * 1000))
            local rules_table = Actors.active_rules()
            local gesture_count = math.max(1, math.floor(rules_table.dialog_gesture_count or 10))
            local gesture_idx = ((act.order_id or 0) % gesture_count) + 1
            engine.cmd.play_anim(actor, string.format("T_DIALOGGESTURE_%02d", gesture_idx), 1, false)
            table.insert(State.dialog_transcript, {
                speaker = actor,
                line = line_text,
                order_id = act.order_id or 0,
                time = now_secs,
            })
            -- Keep the transcript bounded so long sessions do not bloat save state.
            while #State.dialog_transcript > 256 do
                table.remove(State.dialog_transcript, 1)
            end
        end

        -- Pop once the line starts (barrier gates subsequent actions cleanly).
        table.remove(q, 1)
        return
    end

    if barrier > now_secs then
        return
    end

    if act.kind == "Wait" then
        local elapsed = (act.elapsed or 0) + dt_secs
        act.elapsed = elapsed
        if elapsed >= (act.duration or 0) then
            table.remove(q, 1)
        end
        return
    elseif act.kind == "Teleport" then
        local wp_name = act.str_arg or ""
        local _wp_id, pos, dir = engine.world.find_waypoint(wp_name)
        if pos ~= nil then
            local yaw = if dir ~= nil then math.atan2(-dir.x, -dir.z) else 0
            engine.cmd.teleport(actor, pos, yaw)
            local rec = actor_rec(actor)
            if rec ~= nil then
                rec.waypoint = wp_name
                rec.yaw = yaw
            end
        end
        table.remove(q, 1)
        return
    elseif act.kind == "GoToPoint" then
        local wp_name = act.str_arg or ""
        if act.nav_points == nil then
            local points = waypoint_path(Actors.pos(actor), wp_name)
            if points == nil then
                table.remove(q, 1)
                return
            end
            init_nav_points(actor, act, points)
            act.nav_waypoint = wp_name
            act.arrival_radius = 0.75
        end
        if tick_nav(actor, act) then
            table.remove(q, 1)
        end
        return
    elseif act.kind == "GoToNextFp" then
        if act.nav_points == nil then
            local rec = actor_rec(actor)
            local exclude = if rec ~= nil and type(rec.current_fp) == "number" then rec.current_fp else nil
            local fp_id, pos, dir = engine.world.find_free_point(Actors.pos(actor), act.str_arg or "", 60.0, actor, exclude)
            if fp_id == nil or pos == nil then
                table.remove(q, 1)
                return
            end
            act.fp_id = fp_id
            init_nav_points(actor, act, { { pos = pos, dir = dir } })
            act.arrival_radius = 0.6
            act.nav_final_dir = dir
        end
        if tick_nav(actor, act) then
            local rec = actor_rec(actor)
            local fp_id = act.fp_id
            if rec ~= nil and fp_id ~= nil then
                local prev = rec.current_fp
                if type(prev) == "number" and prev ~= fp_id then
                    engine.world.release_free_point(prev, actor)
                end
                engine.world.acquire_free_point(fp_id, actor)
                rec.current_fp = fp_id
            end
            table.remove(q, 1)
        end
        return
    elseif act.kind == "GoToNpc" then
        local target = act.target
        if target == nil then
            table.remove(q, 1)
            return
        end
        local target_pos = Actors.pos(target)
        local pos = Actors.pos(actor)
        local dx = target_pos.x - pos.x
        local dz = target_pos.z - pos.z
        local dist = math.sqrt(dx * dx + dz * dz)
        if dist <= 1.35 then
            local yaw = yaw_to(pos, target_pos) or actor_yaw(actor)
            engine.cmd.set_move_intent(actor, vector.create(0, 0, 0), 0.0, yaw)
            table.remove(q, 1)
            return
        end
        local dir = vector.create(dx / dist, 0.0, dz / dist)
        engine.cmd.set_move_intent(actor, dir, act.speed or 3.0, math.atan2(-dx, -dz))
        return
    elseif act.kind == "GotoItem" then
        if act.target == nil then
            table.remove(q, 1)
            return
        end
        local target_pos = Actors.pos(act.target)
        local pos = Actors.pos(actor)
        local dx = target_pos.x - pos.x
        local dz = target_pos.z - pos.z
        local dist = math.sqrt(dx * dx + dz * dz)
        if dist <= 1.0 then
            engine.cmd.set_move_intent(actor, vector.create(0, 0, 0), 0.0, actor_yaw(actor))
            table.remove(q, 1)
            return
        end
        local dir = vector.create(dx / dist, 0.0, dz / dist)
        engine.cmd.set_move_intent(actor, dir, act.speed or 2.6, math.atan2(-dx, -dz))
        return
    elseif act.kind == "Flee" then
        local target = act.target
        if target == nil then
            table.remove(q, 1)
            return
        end
        local target_pos = Actors.pos(target)
        local pos = Actors.pos(actor)
        local dx = pos.x - target_pos.x
        local dz = pos.z - target_pos.z
        local dist = math.sqrt(dx * dx + dz * dz)
        local elapsed = (act.elapsed or 0.0) + dt_secs
        act.elapsed = elapsed
        if dist >= 12.0 or elapsed >= (act.duration or 5.0) or dist < 1e-4 then
            engine.cmd.set_move_intent(actor, vector.create(0, 0, 0), 0.0, actor_yaw(actor))
            table.remove(q, 1)
            return
        end
        local dir = vector.create(dx / dist, 0.0, dz / dist)
        engine.cmd.set_move_intent(actor, dir, 4.0, math.atan2(-dx, -dz))
        return
    elseif act.kind == "TurnToNpc" or act.kind == "LookAtNpc" or act.kind == "WhirlToNpc" then
        local target = act.target
        if target == nil then
            table.remove(q, 1)
            return
        end
        if face_point(actor, Actors.pos(target)) then
            table.remove(q, 1)
        end
        return
    elseif act.kind == "AlignToWp" or act.kind == "LookAt" then
        local wp_name = act.str_arg or ""
        local _id, pos, dir = engine.world.find_waypoint(wp_name)
        if pos == nil then
            table.remove(q, 1)
            return
        end
        local done = if dir ~= nil then face_dir(actor, dir) else face_point(actor, pos)
        if done then
            table.remove(q, 1)
        end
        return
    elseif act.kind == "AlignToFp" then
        local pos = act.vec_arg
        local dir = act.vec_arg
        if pos == nil then
            local _fp_id, fp_pos, fp_dir = engine.world.find_free_point(Actors.pos(actor), act.str_arg or "", 30.0, actor)
            pos = fp_pos
            dir = fp_dir
        end
        if pos == nil then
            table.remove(q, 1)
        elseif dir ~= nil then
            if face_dir(actor, dir) then
                table.remove(q, 1)
            end
        elseif face_point(actor, pos) then
            table.remove(q, 1)
        end
        return
    elseif act.kind == "PointAt" then
        if act.str_arg ~= nil and act.str_arg ~= "" then
            local _id, pos = engine.world.find_waypoint(act.str_arg)
            if pos ~= nil then
                engine.cmd.set_move_intent(actor, vector.create(0, 0, 0), 0.0, yaw_to(Actors.pos(actor), pos) or actor_yaw(actor))
            end
        end
        engine.cmd.play_anim(actor, "T_POINT", 1, true)
        table.remove(q, 1)
        return
    elseif act.kind == "PointAtNpc" then
        if act.target ~= nil then
            engine.cmd.set_move_intent(actor, vector.create(0, 0, 0), 0.0, yaw_to(Actors.pos(actor), Actors.pos(act.target)) or actor_yaw(actor))
        end
        engine.cmd.play_anim(actor, "T_POINT", 1, true)
        table.remove(q, 1)
        return
    elseif act.kind == "SetWalkMode" then
        local rec = actor_rec(actor)
        if rec ~= nil then
            rec.walk_mode = act.num_arg or 0
        end
        table.remove(q, 1)
        return
    elseif act.kind == "StandUp" or act.kind == "StandUpQuick" then
        engine.cmd.play_anim(actor, "T_STANDUP", 0, true)
        table.remove(q, 1)
        return
    elseif act.kind == "StopLookAt" or act.kind == "StopPointAt" then
        table.remove(q, 1)
        return
    elseif act.kind == "PlayAnim" or act.kind == "PlayAnimBs" then
        if act.str_arg ~= nil then
            engine.cmd.play_anim(actor, act.str_arg, 0, true)
        end
        table.remove(q, 1)
        return
    elseif act.kind == "PrintScreen" then
        if act.str_arg ~= nil then
            engine.cmd.print(act.str_arg)
        end
        table.remove(q, 1)
        return
    elseif act.kind == "StartState" then
        -- Pop before executing so state callbacks that push follow-up actions see a clean head.
        table.remove(q, 1)
        if act.num_arg ~= nil and act.num_arg > 0 then
            local rec = actor_rec(actor)
            if rec ~= nil and type(act.str_arg) == "string" and act.str_arg ~= "" then
                rec.waypoint = act.str_arg
                engine.vm.set_string("gothic", actor, "wp", act.str_arg, 0)
            end
            if not start_state(actor, act.num_arg, act.other_inst, act.victim_inst) then
                engine.vm.call_scoped("gothic", act.num_arg, {}, actor, act.other_inst, act.victim_inst)
            end
        end
        return
    elseif act.kind == "SetNpcsToState" then
        local state_sym = act.num_arg or 0
        if state_sym > 0 and State.actors ~= nil then
            local origin = Actors.pos(actor)
            local radius = act.radius or 1000.0
            local radius_sq = radius * radius
            local ids: { number } = {}
            for id in pairs(State.actors) do
                if type(id) == "number" then
                    table.insert(ids, id)
                end
            end
            table.sort(ids)
            for _, id in ipairs(ids) do
                if id ~= actor then
                    local rec = State.actors[id]
                    if rec ~= nil and rec.dead ~= true then
                        local other_pos = Actors.pos(id)
                        local dx = other_pos.x - origin.x
                        local dy = other_pos.y - origin.y
                        local dz = other_pos.z - origin.z
                        if dx * dx + dy * dy + dz * dz <= radius_sq then
                            if not start_state(id, state_sym, rec.target, nil) then
                                engine.vm.call_scoped("gothic", state_sym, {}, id, rec.target, nil)
                            end
                        end
                    end
                end
            end
        end
        table.remove(q, 1)
        return
    elseif act.kind == "Attack" then
        local rec = actor_rec(actor)
        if rec == nil then
            table.remove(q, 1)
            return
        end
        local target = rec.target
        if type(target) ~= "number" or target <= 0 then
            __ferrum_dispatch_external("NPC_GETNEXTTARGET", { actor })
            target = rec.target
        end
        if type(target) ~= "number" or target <= 0 then
            table.remove(q, 1)
            return
        end
        local target_rec = actor_rec(target)
        if target_rec == nil
            or (target_rec.actor ~= nil and target_rec.actor.hp ~= nil and target_rec.actor.hp <= 0)
        then
            rec.target = nil
            table.remove(q, 1)
            return
        end
        local pos = Actors.pos(actor)
        local target_pos = Actors.pos(target)
        local dist = horizontal_dist(pos, target_pos)
        local desired_yaw = yaw_to(pos, target_pos) or actor_yaw(actor)
        local facing_err = angle_diff(desired_yaw, actor_yaw(actor))
        local in_focus_angle = facing_err <= 0.85
        local tactic_id = engine.vm.get_int("gothic", actor, "fight_tactic", 0) or 0
        local tables = FightAi.load_tables(tactic_id)
        local is_monster = rec.is_human == false or (rec.actor ~= nil and rec.actor.is_monster == true)
        local weapon_state: FightAi.WeaponState = "fist"
        if type(rec.weapon_state) == "string" then
            weapon_state = rec.weapon_state :: FightAi.WeaponState
        elseif is_monster then
            weapon_state = "fist"
        elseif rec.ranged_weapon ~= nil and rec.ranged_weapon ~= 0 then
            weapon_state = "bow"
        elseif rec.melee_weapon ~= nil and rec.melee_weapon ~= 0 then
            weapon_state = "w1h"
        end
        local weapon_range = if is_monster then 2.0 else 1.8
        local guard_range = if is_monster then 3.0 else 2.6
        local fight_state: FightAi.FightAiState = {
            distance_m = dist,
            weapon_range_m = weapon_range,
            guard_range_m = guard_range,
            far_range_m = 15.0,
            weapon_state = weapon_state,
            in_focus_angle = in_focus_angle,
            target_prehit = rec.target_prehit == true,
            target_running = false,
            hit_flag = false,
            body_running = false,
        }
        local now = State.sim_time or 0
        local roll = ((rec.attack_serial or 0) * 0.6180339887 + now * 0.37) % 1.0
        local move = FightAi.choose_move(fight_state, tables, roll)
        local action = FightAi.action_from_move(move)
        local dx = target_pos.x - pos.x
        local dz = target_pos.z - pos.z
        local len = math.max(dist, 0.001)
        local dir_to = vector.create(dx / len, 0.0, dz / len)

        if dist > weapon_range or action == "move" then
            engine.cmd.set_move_intent(actor, dir_to, 4.6, desired_yaw)
            table.remove(q, 1)
            return
        end
        if action == "turn" or not in_focus_angle then
            engine.cmd.set_move_intent(actor, vector.create(0, 0, 0), 0.0, desired_yaw)
            table.remove(q, 1)
            return
        end
        if action == "dodge" then
            local back = vector.create(-dir_to.x, 0.0, -dir_to.z)
            engine.cmd.set_move_intent(actor, back, 3.2, desired_yaw)
            engine.cmd.play_anim(actor, "T_JUMPBACK", 0, true)
            table.remove(q, 1)
            return
        end
        if action == "strafe" then
            local side = vector.create(-dir_to.z, 0.0, dir_to.x)
            engine.cmd.set_move_intent(actor, side, 2.8, desired_yaw)
            table.remove(q, 1)
            return
        end
        if action == "attack" then
            if now < (rec.next_attack_at or 0) then
                engine.cmd.set_move_intent(actor, vector.create(0, 0, 0), 0.0, desired_yaw)
                table.remove(q, 1)
                return
            end
            rec.next_attack_at = now + 0.85
            rec.attack_serial = (rec.attack_serial or 0) + 1
            rec.last_action = "Attack"
            local use_weapon = weapon_state == "w1h" or weapon_state == "w2h"
            local anim = if use_weapon then "S_1HATTACK" else "S_FISTATTACK"
            engine.cmd.play_anim(actor, anim, 0, true)
            engine.cmd.play_sfx(if use_weapon then "SWORD_SWING" else "PUNCH", nil, 16.0)
            local rules = Actors.active_rules()
            local weapon_damage = rec.weapon_damage or (if is_monster then 0 else 12)
            if type(rec.melee_weapon) == "number" and rec.melee_weapon > 0 then
                local vm_damage = engine.vm.get_int("gothic", rec.melee_weapon, "damage", 0)
                if type(vm_damage) == "number" and vm_damage > 0 then
                    weapon_damage = vm_damage
                end
            end
            local crit = roll < 0.2
            Combat.melee_hit(actor, target, { damage = weapon_damage, is_blunt = false }, crit, rules, now)
            rec.target_prehit = false
            table.remove(q, 1)
            return
        end
        engine.cmd.set_move_intent(actor, vector.create(0, 0, 0), 0.0, desired_yaw)
        table.remove(q, 1)
        return
    elseif act.kind == "Dodge" then
        engine.cmd.play_anim(actor, "T_JUMPBACK", 0, true)
        table.remove(q, 1)
        return
    elseif act.kind == "FinishingMove" then
        engine.cmd.play_anim(actor, "S_FINISHINGMOVE", 0, true)
        table.remove(q, 1)
        return
    elseif act.kind == "DrawWeapon" or act.kind == "DrawWeaponMelee" then
        local rec = actor_rec(actor)
        if rec ~= nil then
            rec.fight_mode = 2
            rec.drawing_weapon = false
            rec.ready_weapon = true
            rec.readied_weapon = rec.melee_weapon
        end
        engine.cmd.play_anim(actor, "T_RUN_2_1H", 0, true)
        engine.cmd.play_sfx("DRAW_WEAPON", nil, 15.0)
        table.remove(q, 1)
        return
    elseif act.kind == "DrawWeaponRange" then
        local rec = actor_rec(actor)
        if rec ~= nil then
            rec.fight_mode = 5
            rec.drawing_weapon = false
            rec.ready_weapon = true
            rec.readied_weapon = rec.ranged_weapon
        end
        engine.cmd.play_anim(actor, "S_DRAW_BOW", 0, true)
        table.remove(q, 1)
        return
    elseif act.kind == "DrawSpell" then
        local rec = actor_rec(actor)
        if rec ~= nil then
            rec.fight_mode = 7
            rec.drawing_spell = true
        end
        engine.cmd.play_anim(actor, "S_DRAWSPELL", 0, true)
        table.remove(q, 1)
        return
    elseif act.kind == "RemoveWeapon" or act.kind == "UnEquipWeapons" then
        local rec = actor_rec(actor)
        if rec ~= nil then
            rec.fight_mode = 0
            rec.ready_weapon = false
            rec.readied_weapon = nil
            rec.drawing_spell = false
        end
        engine.cmd.play_anim(actor, "T_1H_2_RUN", 0, true)
        table.remove(q, 1)
        return
    elseif act.kind == "UseMob" then
        local scheme = act.str_arg or ""
        local mob_id = engine.world.find_vob(scheme)
        if mob_id ~= nil then
            local _s, _c, _f, _p, _b, _t, state_raw, _count, locked, _k, _p2, _u, trigger_raw =
                engine.world.vob_info(mob_id)
            local state = state_raw or 0
            local trigger = trigger_raw or ""
            if state ~= act.num_arg then
                engine.cmd.set_vob_state(mob_id, act.num_arg or state, locked == true)
                engine.cmd.play_anim(actor, "T_USE_MOB", 0, true)
                if trigger ~= "" then
                    engine.cmd.trigger_vob(trigger, actor)
                end
            end
        end
        table.remove(q, 1)
        return
    elseif act.kind == "ContinueRoutine" then
        local _hero_inst, hero_pos_raw = engine.world.hero_pose()
        local hero_pos = hero_pos_raw or vector.create(0, 0, 0)
        local rec = actor_rec(actor)
        if rec ~= nil then
            rec.active_routine_idx = nil
            if continue_routine_handler ~= nil then
                continue_routine_handler(actor, rec, hero_pos, now_secs)
            end
        end
        table.remove(q, 1)
        return
    else
        -- All other immediate/stub actions pop cleanly after applying minimal state.
        table.remove(q, 1)
    end
end

function AiQueue.tick_all(now_secs: number, dt_secs: number)
    ensure_state()
    -- Deterministic iteration order across actors that actually have queued actions.
    -- Idle ticks are O(1) because active actor membership is maintained on enqueue/pop.
    local ids: { number } = {}
    for actor_id in pairs(State.active_queue_actors) do
        if type(actor_id) == "number" then
            table.insert(ids, actor_id)
        end
    end
    if #ids > 0 then
        table.sort(ids)
        for _, actor_id in ipairs(ids) do
            AiQueue.tick_actor(actor_id, now_secs, dt_secs)
            local q = State.ai_queues[actor_id]
            if q == nil or #q == 0 then
                State.active_queue_actors[actor_id] = nil
            end
        end
    end

    -- Clear the subtitle once the last line's display duration has elapsed.
    local active_sub = State.active_subtitle
    if active_sub ~= nil and now_secs >= (active_sub.expires_at or 0) then
        State.active_subtitle = nil
        engine.cmd.show_subtitle(nil, nil)
    end
end

return AiQueue

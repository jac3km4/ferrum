--!strict
-- Perception registration, range configuration, and timer-gated passive broadcast.

local Actors = require("@core/actors")

local Perception = {}

local PERC_ASSESSPLAYER = 1
local PERC_ASSESSENEMY = 2
local PERC_ASSESSFIGHTER = 3
local PERC_ASSESSBODY = 4
local PERC_ASSESSDAMAGE = 8
local PERC_ASSESSOTHERSDAMAGE = 9
local PERC_ASSESSFIGHTSOUND = 13
local PERC_ASSESSWARN = 15
local PERC_ASSESSMAGIC = 27

Perception.PERC_ASSESSPLAYER = PERC_ASSESSPLAYER
Perception.PERC_ASSESSENEMY = PERC_ASSESSENEMY
Perception.PERC_ASSESSFIGHTER = PERC_ASSESSFIGHTER
Perception.PERC_ASSESSBODY = PERC_ASSESSBODY
Perception.PERC_ASSESSDAMAGE = PERC_ASSESSDAMAGE
Perception.PERC_ASSESSOTHERSDAMAGE = PERC_ASSESSOTHERSDAMAGE
Perception.PERC_ASSESSFIGHTSOUND = PERC_ASSESSFIGHTSOUND
Perception.PERC_ASSESSWARN = PERC_ASSESSWARN
Perception.PERC_ASSESSMAGIC = PERC_ASSESSMAGIC

local MAX_PERC_EVENTS = 256
local cached_listener_ids: { number } = {}
local cached_listener_revision = -1
local function record_event(event: { [string]: any })
    table.insert(State.perc_events, event)
    while #State.perc_events > MAX_PERC_EVENTS do
        table.remove(State.perc_events, 1)
    end
end

local function sorted_listener_ids(): { number }
    local revision = State.perceptions_revision or 0
    if revision ~= cached_listener_revision then
        cached_listener_revision = revision
        table.clear(cached_listener_ids)
        for id in pairs(State.perceptions) do
            if type(id) == "number" then
                table.insert(cached_listener_ids, id)
            end
        end
        table.sort(cached_listener_ids)
    end
    return cached_listener_ids
end

local function ensure_state()
    if State.perceptions == nil then
        State.perceptions = {}
    end
    if State.perc_ranges == nil then
        State.perc_ranges = {}
    end
    if State.perc_events == nil then
        State.perc_events = {}
    end
    if State.perceptions_revision == nil then
        State.perceptions_revision = 0
    end
end

function Perception.set_range(perc_id: number, range_m: number)
    ensure_state()
    State.perc_ranges[perc_id] = range_m
end

function Perception.get_range(perc_id: number): number
    ensure_state()
    return State.perc_ranges[perc_id] or 15.0
end

function Perception.enable(actor: number, perc_id: number, handler_fn: number)
    ensure_state()
    local entry = State.perceptions[actor]
    if entry == nil then
        local created: ScriptPerceptionRecord = {
            handlers = {},
            interval = 1.0,
            last_fired = 0,
            last_fired_by = {},
        }
        State.perceptions[actor] = created
        entry = created
    end
    if entry.handlers[perc_id] == nil then
        State.perceptions_revision = (State.perceptions_revision or 0) + 1
    end
    entry.handlers[perc_id] = handler_fn
end

function Perception.disable(actor: number, perc_id: number)
    ensure_state()
    local entry = State.perceptions[actor]
    if entry ~= nil and entry.handlers[perc_id] ~= nil then
        entry.handlers[perc_id] = nil
        State.perceptions_revision = (State.perceptions_revision or 0) + 1
    end
end

function Perception.set_time(actor: number, interval_secs: number)
    ensure_state()
    local entry = State.perceptions[actor]
    if entry == nil then
        local created: ScriptPerceptionRecord = {
            handlers = {},
            interval = interval_secs,
            last_fired = 0,
            last_fired_by = {},
        }
        State.perceptions[actor] = created
        State.perceptions_revision = (State.perceptions_revision or 0) + 1
    else
        entry.interval = math.max(0.05, interval_secs)
    end
end

local function can_fire(entry: ScriptPerceptionRecord, perc_id: number, now_secs: number, force: boolean): boolean
    if force then
        return true
    end
    local last: { [number]: number } = entry.last_fired_by or {}
    entry.last_fired_by = last
    local previous = last[perc_id] or -1000
    return (now_secs - previous) >= entry.interval
end

local function mark_fired(entry: ScriptPerceptionRecord, perc_id: number, now_secs: number)
    entry.last_fired = now_secs
    local last: { [number]: number } = entry.last_fired_by or {}
    entry.last_fired_by = last
    last[perc_id] = now_secs
end

--- Returns the last poll timestamp for `(actor, perc_id)`, or nil if never polled.
function Perception.last_fired_at(actor: number, perc_id: number): number?
    local entry = if State.perceptions ~= nil then State.perceptions[actor] else nil
    if entry == nil or entry.last_fired_by == nil then
        return nil
    end
    return entry.last_fired_by[perc_id]
end

--- Broadcasts a passive perception from `sender` at `origin` to all listening NPCs within range.
function Perception.broadcast(
    sender: number,
    perc_id: number,
    origin: vector,
    now_secs: number,
    victim: number?,
    other: number?
): number
    ensure_state()
    local range_m = Perception.get_range(perc_id)
    local range_sq = range_m * range_m
    local notified = 0
    local other_inst = other or sender

    for _, listener_id in ipairs(sorted_listener_ids()) do
        local entry = State.perceptions[listener_id]
        if entry ~= nil and listener_id ~= sender then
            local handler_fn = entry.handlers[perc_id]
            if handler_fn ~= nil and can_fire(entry, perc_id, now_secs, false) then
                local live_pos = engine.world.actor_pose(listener_id)
                local listener_rec = if State.actors ~= nil then State.actors[listener_id] else nil
                local listener_pos = if listener_rec ~= nil then listener_rec.pos else nil
                local pos: vector = if live_pos ~= nil then live_pos
                    elseif listener_pos ~= nil then listener_pos
                    else vector.create(0, 0, 0)
                local dx = pos.x - origin.x
                local dy = pos.y - origin.y
                local dz = pos.z - origin.z
                if (dx * dx + dy * dy + dz * dz) <= range_sq then
                    mark_fired(entry, perc_id, now_secs)
                    notified += 1
                    record_event({
                        listener = listener_id,
                        sender = sender,
                        victim = victim,
                        other = other_inst,
                        perc_id = perc_id,
                        handler_fn = handler_fn,
                        time = now_secs,
                    })
                    if handler_fn > 0 then
                        engine.vm.call_scoped("gothic", handler_fn, {}, listener_id, other_inst, victim or sender)
                    end
                end
            end
        end
    end

    return notified
end

local function in_range(a: vector, b: vector, range_m: number): boolean
    local dx = a.x - b.x
    local dy = a.y - b.y
    local dz = a.z - b.z
    return (dx * dx + dy * dy + dz * dz) <= range_m * range_m
end

local function actor_alive(inst: number): boolean
    local rec = State.actors and State.actors[inst]
    if rec == nil or rec.dead == true then
        return false
    end
    if rec.actor ~= nil and type(rec.actor.hp) == "number" and rec.actor.hp <= 0 then
        return false
    end
    return true
end

local function actor_guild(inst: number): number
    local rec = State.actors and State.actors[inst]
    if rec ~= nil and rec.actor ~= nil and type(rec.actor.guild) == "number" then
        return rec.actor.guild
    end
    return engine.vm.get_int("gothic", inst, "guild", 0) or 0
end

local function is_hostile(listener: number, target: number): boolean
    local rec = State.actors and State.actors[listener]
    if rec ~= nil then
        if type(rec.temp_attitude) == "number" then
            return math.floor(rec.temp_attitude) == 0
        end
        -- Personal permanent attitude applies only toward the Hero.
        if target == State.hero_instance and type(rec.attitude) == "number" then
            return math.floor(rec.attitude) == 0
        end
    end
    local key = string.format("%d:%d", actor_guild(listener), actor_guild(target))
    if State.guild_attitudes ~= nil and type(State.guild_attitudes[key]) == "number" then
        return State.guild_attitudes[key] == 0
    end
    return false
end

local function fire(listener: number, perc_id: number, handler: number, target: number, now_secs: number)
    record_event({
        listener = listener,
        sender = target,
        perc_id = perc_id,
        handler_fn = handler,
        time = now_secs,
    })
    engine.vm.call_scoped("gothic", handler, {}, listener, target, nil)
end

local function poll_listener(
    listener: number,
    now_secs: number,
    hero_pos: vector?,
    hero_inst: number?,
    force: boolean
)
    local entry = State.perceptions[listener]
    if entry == nil or entry.handlers == nil then
        return
    end
    local rec = State.actors and State.actors[listener]
    if rec ~= nil and (rec.lod == "far" or rec.dead == true or rec.unconscious == true) then
        return
    end
    local lpos = Actors.live_pos(listener)
    if lpos == nil then
        return
    end
    local eye_a = vector.create(lpos.x, lpos.y + 1.5, lpos.z)

    local player_handler = entry.handlers[PERC_ASSESSPLAYER]
    if player_handler ~= nil and player_handler > 0 and hero_pos ~= nil and hero_inst ~= nil
        and can_fire(entry, PERC_ASSESSPLAYER, now_secs, force)
    then
        if in_range(lpos, hero_pos, Perception.get_range(PERC_ASSESSPLAYER)) then
            local eye_b = vector.create(hero_pos.x, hero_pos.y + 1.5, hero_pos.z)
            if engine.world.has_los(eye_a, eye_b) then
                fire(listener, PERC_ASSESSPLAYER, player_handler, hero_inst, now_secs)
            end
        end
        -- Consume the interval even on a miss so passive polling stays O(1) per second.
        mark_fired(entry, PERC_ASSESSPLAYER, now_secs)
    end

    local enemy_handler = entry.handlers[PERC_ASSESSENEMY]
    if enemy_handler ~= nil and enemy_handler > 0
        and can_fire(entry, PERC_ASSESSENEMY, now_secs, force)
    then
        local range_m = Perception.get_range(PERC_ASSESSENEMY)
        local range_sq = range_m * range_m
        local best_id: number? = nil
        local best_dist = range_sq
        local function consider(id: number, pos: vector?)
            if id == listener or pos == nil or not actor_alive(id) or not is_hostile(listener, id) then
                return
            end
            local dx = pos.x - lpos.x
            local dy = pos.y - lpos.y
            local dz = pos.z - lpos.z
            local dist_sq = dx * dx + dy * dy + dz * dz
            if dist_sq <= best_dist then
                local eye_b = vector.create(pos.x, pos.y + 1.5, pos.z)
                if engine.world.has_los(eye_a, eye_b) then
                    best_dist = dist_sq
                    best_id = id
                end
            end
        end
        if hero_inst ~= nil then
            consider(hero_inst, hero_pos)
        end
        local nearby = engine.world.query_sphere(lpos, range_m, "actor")
        for _, row in ipairs(nearby) do
            if type(row.id) == "number" and type(row.pos) == "vector" and row.id ~= hero_inst then
                consider(row.id, row.pos)
            end
        end
        if best_id ~= nil then
            fire(listener, PERC_ASSESSENEMY, enemy_handler, best_id, now_secs)
        end
        mark_fired(entry, PERC_ASSESSENEMY, now_secs)
    end
end

--- Actively polls registered listeners for seeing the hero or a hostile enemy.
function Perception.tick_all(now_secs: number, _dt_secs: number, hero_pos: vector?, hero_inst: number?)
    ensure_state()
    if hero_pos == nil or hero_inst == nil then
        return
    end
    local ids = sorted_listener_ids()
    local count = #ids
    if count == 0 then
        return
    end
    -- Stagger listeners round-robin across ticks so large populations never spike a frame.
    local max_per_tick = 24
    local start = (State.perc_tick_cursor or 0) % count
    local budget = math.min(max_per_tick, count)
    for offset = 0, budget - 1 do
        local listener = ids[((start + offset) % count) + 1]
        if listener ~= hero_inst then
            poll_listener(listener, now_secs, hero_pos, hero_inst, false)
        end
    end
    State.perc_tick_cursor = (start + budget) % count
end

--- Immediately refreshes perceptions for one actor (`NPC_PerceiveAll`).
function Perception.perceive(actor: number, now_secs: number, hero_pos: vector?, hero_inst: number?)
    ensure_state()
    poll_listener(actor, now_secs, hero_pos, hero_inst, true)
end

--- Triggers direct damage perception on the victim and bystander awareness nearby.
function Perception.on_damage(
    victim: number,
    attacker: number?,
    amount: number,
    now_secs: number
)
    ensure_state()
    local center = Actors.live_pos(victim) or (if attacker ~= nil then Actors.live_pos(attacker) else nil)
    if center == nil then
        return
    end
    local other = attacker or victim
    local function fire_for(listener: number, perc_id: number, sender: number)
        local entry = State.perceptions[listener]
        if entry == nil or entry.handlers == nil then
            return
        end
        local handler = entry.handlers[perc_id]
        if handler == nil or handler <= 0 then
            return
        end
        local last: { [number]: number } = entry.last_fired_by or {}
        entry.last_fired_by = last
        local previous = last[perc_id] or -1000
        if (now_secs - previous) < 0.05 then
            return
        end
        local lpos = Actors.live_pos(listener)
        if perc_id ~= PERC_ASSESSDAMAGE then
            if lpos == nil or not in_range(lpos, center, Perception.get_range(perc_id)) then
                return
            end
        end
        mark_fired(entry, perc_id, now_secs)
        record_event({
            listener = listener,
            sender = sender,
            perc_id = perc_id,
            handler_fn = handler,
            damage = amount,
            time = now_secs,
        })
        engine.vm.call_scoped("gothic", handler, {}, listener, sender, victim)
    end

    fire_for(victim, PERC_ASSESSDAMAGE, other)
    for _, listener in ipairs(sorted_listener_ids()) do
        if listener ~= victim then
            fire_for(listener, PERC_ASSESSOTHERSDAMAGE, other)
        end
    end
end

return Perception


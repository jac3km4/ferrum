--!strict
-- Focus candidate scoring and interaction prompt selection driven by BVH/ECS queries.

local Stations = require("@interactions/stations")

export type FocusCandidate = {
    kind: string,
    id: number,
    label: string,
    priority: number,
    max_dist: number,
    pos: vector,
    action_hint: string?,
    hp_fraction: number?,
}

export type FocusResult = {
    kind: string,
    id: number,
    label: string,
    score: number,
    pos: vector,
    action_hint: string?,
    hp_fraction: number?,
}

local Focus = {}

Focus.FOCUS_RANGE_NPC = 10.0
Focus.FOCUS_RANGE_MOB = 6.0
Focus.FOCUS_RANGE_ITEM = 5.0
Focus.INTERACT_RANGE_NPC = 3.5
Focus.INTERACT_RANGE_MOB = 3.0
Focus.INTERACT_RANGE_ITEM = 2.6

function Focus.action_hint(scheme: string): string
    local kind = Stations.classify(scheme)
    if kind == "bed" then
        return "[F] Sleep"
    elseif kind == "bench" then
        return "[F] Sit"
    elseif kind == "chest" or kind == "door" then
        return "[F] Open"
    elseif kind == "ladder" then
        return "[F] Climb"
    end
    return "[F] Use"
end

--- Scores a candidate using the canonical distance + forward-cone formula.
function Focus.score(
    hero_pos: vector,
    hero_fwd: vector,
    target_pos: vector,
    priority: number,
    max_dist: number
): number?
    local dx = target_pos.x - hero_pos.x
    local dy = target_pos.y - hero_pos.y
    local dz = target_pos.z - hero_pos.z
    local dist = math.sqrt(dx * dx + dy * dy + dz * dz)
    if dist > max_dist or dist < 0.01 then
        return nil
    end
    local hlen = math.sqrt(dx * dx + dz * dz)
    local dot = 1.0
    if hlen > 0.01 then
        local flen = math.sqrt(hero_fwd.x * hero_fwd.x + hero_fwd.z * hero_fwd.z)
        if flen > 0.01 then
            dot = (dx * hero_fwd.x + dz * hero_fwd.z) / (hlen * flen)
        end
    end
    if dot < 0.5 then
        return nil
    end
    local dist_factor = 1.0 - dist / max_dist
    local angle_factor = (dot - 0.5) * 2.0
    return priority * (0.65 * dist_factor + 0.35 * angle_factor)
end

function Focus.select(candidates: { FocusCandidate }, hero_pos: vector, hero_fwd: vector): FocusResult?
    local best: FocusResult? = nil
    for _, cand in ipairs(candidates) do
        local score = Focus.score(hero_pos, hero_fwd, cand.pos, cand.priority, cand.max_dist)
        if score ~= nil and (best == nil or score > best.score) then
            best = {
                kind = cand.kind,
                id = cand.id,
                label = cand.label,
                score = score,
                pos = cand.pos,
                action_hint = cand.action_hint,
                hp_fraction = cand.hp_fraction,
            }
        end
    end
    return best
end

local function dist3(a: vector, b: vector): number
    local dx = a.x - b.x
    local dy = a.y - b.y
    local dz = a.z - b.z
    return math.sqrt(dx * dx + dy * dy + dz * dz)
end

local function has_los(hero_pos: vector, target_pos: vector): boolean
    if engine == nil or engine.world == nil then
        return true
    end
    local eye = vector.create(hero_pos.x, hero_pos.y + 1.55, hero_pos.z)
    local target = vector.create(target_pos.x, target_pos.y + 1.0, target_pos.z)
    return engine.world.has_los(eye, target)
end

--- Queries nearby entities from Rust and publishes the best focus prompt to the HUD.
--- Returns the selected focus result so interaction actions can reuse the same target.
function Focus.tick(): FocusResult?
    if engine == nil or engine.world == nil then
        return nil
    end
    local hero_inst, hero_pos_raw, hero_fwd_raw = engine.world.hero_pose()
    if hero_inst == nil or hero_pos_raw == nil or hero_fwd_raw == nil then
        if engine.ui ~= nil then
            engine.ui.set_focus_prompt(nil, nil, nil)
        end
        return nil
    end
    local hero_pos = hero_pos_raw
    local hero_fwd = hero_fwd_raw
    local rows = engine.world.query_sphere(hero_pos, Focus.FOCUS_RANGE_NPC, "all")
    local candidates: { FocusCandidate } = {}
    local hero_id = State.hero_instance
    for _, row in ipairs(rows) do
        if row.id ~= hero_id then
            local max_dist = Focus.FOCUS_RANGE_NPC
            local priority = 0.82
            local label = if type(row.name) == "string" and row.name ~= "" then row.name else "NPC"
            local hint: string? = nil
            local target_pos = row.pos
            local hp_fraction: number? = nil
            if row.kind == "vob" then
                max_dist = Focus.FOCUS_RANGE_MOB
                priority = 0.85
                local scheme_raw, _class, focus_name_raw, anchor_raw, bottom_y_raw, top_y_raw =
                    engine.world.vob_info(row.id)
                local scheme = scheme_raw or ""
                local focus_name = focus_name_raw or ""
                local anchor = anchor_raw or row.pos
                local bottom_y = bottom_y_raw or row.pos.y
                local top_y = top_y_raw or row.pos.y
                local y = math.max(bottom_y, math.min(hero_pos.y, top_y))
                target_pos = vector.create(anchor.x, y, anchor.z)
                label = if focus_name ~= "" then focus_name else scheme
                hint = if dist3(target_pos, hero_pos) <= Focus.INTERACT_RANGE_MOB
                    then Focus.action_hint(scheme)
                    else nil
            elseif row.kind == "item" then
                max_dist = Focus.FOCUS_RANGE_ITEM
                priority = 0.7
                label = if type(row.name) == "string" and row.name ~= "" then row.name else "Item"
                hint = if dist3(target_pos, hero_pos) <= Focus.INTERACT_RANGE_ITEM
                    then "[F] Take"
                    else nil
            else
                local talkable = row.is_human == true
                priority = if talkable then 1.0 else 0.82
                local hp = if type(row.hp) == "number" then row.hp else 100.0
                local max_hp = if type(row.max_hp) == "number" and row.max_hp > 0.0
                    then row.max_hp
                    else 100.0
                hp_fraction = math.max(0.0, math.min(hp / max_hp, 1.0))
                local dead = hp <= 0.0
                hint = if talkable and not dead
                        and dist3(target_pos, hero_pos) <= Focus.INTERACT_RANGE_NPC
                    then "[F] Talk"
                    else nil
            end
            if has_los(hero_pos, target_pos) then
                table.insert(candidates, {
                    kind = row.kind,
                    id = row.id,
                    label = label,
                    priority = priority,
                    max_dist = max_dist,
                    pos = target_pos,
                    action_hint = hint,
                    hp_fraction = hp_fraction,
                })
            end
        end
    end
    local best = Focus.select(candidates, hero_pos, hero_fwd)
    if best == nil then
        if engine.ui ~= nil then
            engine.ui.set_focus_prompt(nil, nil, nil)
        end
        State.focus_target = nil
        return nil
    end
    if engine.ui ~= nil then
        engine.ui.set_focus_prompt(best.label, best.action_hint, best.hp_fraction)
    end
    State.focus_target = best
    return best
end

return Focus

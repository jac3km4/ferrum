--!strict
-- Gameplay combat orchestrator: applies rule-driven melee/ranged damage to actor
-- records, updates HP/consciousness, and emits hit reactions.

local Domain = require("@types/domain")
local Perception = require("@ai/perception")
type ActorView = Domain.ActorView
type WeaponView = Domain.WeaponView
type GameRules = Domain.GameRules

export type DamageResult = {
    applied: boolean,
    damage: number,
    hp_before: number,
    hp_after: number,
    unconscious: boolean,
    dead: boolean,
    reason: string?,
}

local Combat = {}

local MAX_COMBAT_HITS = 256

local death_cleanup_handler: ((number, boolean) -> ())? = nil

--- Registers the AI/state teardown callback invoked when an actor reaches 0 HP.
function Combat.set_death_cleanup(handler: (number, boolean) -> ())
    death_cleanup_handler = handler
end

local function ensure_actors()
    if State.actors == nil then
        State.actors = {}
    end
end

local function actor_record(id: number): ScriptActorRecord?
    ensure_actors()
    return State.actors[id]
end

local function get_actor_view(id: number): ActorView?
    local view = Combat.ensure_actor_view(id)
    return view
end

--- Ensures and returns a mutable actor view for actor `id` in `State.actors`.
function Combat.ensure_actor_view(id: number): ActorView?
    local rec = actor_record(id)
    if rec == nil then
        return nil
    end
    if rec.actor ~= nil then
        return rec.actor
    end
    local view: ActorView = {
        strength = rec.strength or 10,
        dexterity = rec.dexterity or 10,
        hp = rec.hp or 100,
        max_hp = rec.max_hp or 100,
        protection_edge = rec.protection_edge or 0,
        protection_blunt = rec.protection_blunt or 0,
        protection_point = rec.protection_point or 0,
        protection_fire = rec.protection_fire or 0,
        protection_magic = rec.protection_magic or 0,
        lockpick_talent = rec.lockpick_talent or 0,
    }
    rec.actor = view
    return view
end

--- Pure melee damage calculation wrapper for tests and AI prediction.
function Combat.melee_damage(
    attacker: ActorView,
    victim: ActorView,
    weapon: WeaponView?,
    is_crit: boolean,
    rules: GameRules
): number
    return rules.calc_melee_damage(attacker, victim, weapon, is_crit)
end

--- Pure ranged damage calculation wrapper.
function Combat.ranged_damage(
    attacker: ActorView,
    victim: ActorView,
    weapon: WeaponView,
    dist_m: number?,
    rules: GameRules
): number
    return rules.calc_ranged_damage(attacker, victim, weapon, dist_m, false)
end

--- Applies raw damage to `victim_id`, updating both State and the shared actor view.
function Combat.apply_damage(
    attacker_id: number,
    victim_id: number,
    amount: number,
    rules: GameRules,
    now: number?
): DamageResult
    ensure_actors()
    local victim_rec = actor_record(victim_id)
    local victim = get_actor_view(victim_id)
    local attacker = get_actor_view(attacker_id) or victim
    if victim_rec == nil or victim == nil or attacker == nil then
        return {
            applied = false,
            damage = 0,
            hp_before = 0,
            hp_after = 0,
            unconscious = false,
            dead = false,
            reason = "missing_actor",
        }
    end
    local hp_before = victim.hp
    if hp_before <= 0 then
        return {
            applied = false,
            damage = 0,
            hp_before = hp_before,
            hp_after = hp_before,
            unconscious = victim_rec.unconscious == true,
            dead = victim_rec.dead == true,
            reason = "already_down",
        }
    end
    local damage = math.max(0, math.floor(amount))
    local hp_after = math.max(0, hp_before - damage)
    victim.hp = hp_after
    if victim_rec.actor == nil then
        victim_rec.actor = victim
    end
    victim_rec.actor.hp = hp_after
    victim_rec.hp = hp_after
    local down = hp_after <= 0
    local unconscious = down and rules.should_drop_unconscious(victim, attacker)
    local dead = down and not unconscious
    victim_rec.unconscious = unconscious
    victim_rec.dead = dead

    if State.combat_hits == nil then
        State.combat_hits = {}
    end
    local hits = State.combat_hits
    table.insert(hits, {
        attacker = attacker_id,
        victim = victim_id,
        damage = damage,
        hp_after = hp_after,
        unconscious = unconscious,
        dead = dead,
        time = now or State.sim_time or 0,
    })
    -- Keep recent combat history bounded so long sessions do not bloat save state.
    while #hits > MAX_COMBAT_HITS do
        table.remove(hits, 1)
    end

    engine.cmd.set_health_bar(victim_id, hp_after, victim.max_hp, unconscious)
    engine.vm.set_int("gothic", victim_id, "attribute", hp_after, 0)
    local event_time = now or State.sim_time or 0
    if down then
        if death_cleanup_handler ~= nil then
            death_cleanup_handler(victim_id, unconscious)
        else
            State.ai_queues = State.ai_queues or {}
            State.ai_states = State.ai_states or {}
            State.ai_queues[victim_id] = {}
            State.ai_states[victim_id] = nil
            if victim_rec.state ~= nil and victim_rec.state ~= 0 then
                victim_rec.prev_state = victim_rec.state
                victim_rec.state = 0
            end
        end
        engine.cmd.set_move_intent(victim_id, vector.create(0, 0, 0), 0.0, victim_rec.yaw or 0.0)
        engine.cmd.set_weapon_drawn(victim_id, false, nil)
        engine.cmd.stop_anim(victim_id, 2)
        engine.cmd.stop_anim(victim_id, 1)
        if unconscious then
            engine.cmd.play_anim(victim_id, "T_STAND_2_WOUNDEDB", 1, true)
        else
            engine.cmd.play_anim(victim_id, "T_DEAD", 1, true)
        end
    else
        engine.cmd.play_anim(victim_id, "T_STUMBLEB", 2, true)
    end
    engine.cmd.start_morph(victim_id, "VISEME", 400)
    local victim_pos = engine.world.actor_pose(victim_id)
    engine.cmd.play_sfx(if down then "HUMAN_FALL" else "HUMAN_HURT", victim_pos, 20.0)
    if victim_id ~= attacker_id and damage > 0 then
        Perception.on_damage(victim_id, attacker_id, damage, event_time)
    end
    return {
        applied = true,
        damage = damage,
        hp_before = hp_before,
        hp_after = hp_after,
        unconscious = unconscious,
        dead = dead,
        reason = nil,
    }
end

--- Resolves a melee hit through the active ruleset and applies the resulting damage.
function Combat.melee_hit(
    attacker_id: number,
    victim_id: number,
    weapon: WeaponView?,
    is_crit: boolean,
    rules: GameRules,
    now: number?
): DamageResult
    local attacker = get_actor_view(attacker_id)
    local victim = get_actor_view(victim_id)
    if attacker == nil or victim == nil then
        return {
            applied = false,
            damage = 0,
            hp_before = 0,
            hp_after = 0,
            unconscious = false,
            dead = false,
            reason = "missing_actor",
        }
    end
    local dmg = rules.calc_melee_damage(attacker, victim, weapon, is_crit)
    if dmg <= 0 and rules.min_damage <= 0 then
        return {
            applied = true,
            damage = 0,
            hp_before = victim.hp,
            hp_after = victim.hp,
            unconscious = false,
            dead = false,
            reason = nil,
        }
    end
    return Combat.apply_damage(attacker_id, victim_id, dmg, rules, now)
end

--- Resolves a ranged hit (projectile sweep callback) and applies rule damage.
function Combat.ranged_hit(
    attacker_id: number,
    victim_id: number,
    weapon: WeaponView,
    dist_m: number,
    rules: GameRules,
    now: number?
): DamageResult
    local attacker = get_actor_view(attacker_id)
    local victim = get_actor_view(victim_id)
    if attacker == nil or victim == nil then
        return {
            applied = false,
            damage = 0,
            hp_before = 0,
            hp_after = 0,
            unconscious = false,
            dead = false,
            reason = "missing_actor",
        }
    end
    local dmg = rules.calc_ranged_damage(attacker, victim, weapon, dist_m, false)
    return Combat.apply_damage(attacker_id, victim_id, dmg, rules, now)
end

--- Returns a serializable view of current combat state for UI/save.
function Combat.snapshot(): { { [string]: any } }
    local out: { { [string]: any } } = {}
    if State.combat_hits ~= nil then
        for _, hit in ipairs(State.combat_hits) do
            table.insert(out, hit)
        end
    end
    return out
end

return Combat

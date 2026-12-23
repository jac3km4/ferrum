--!strict
-- `VisualFx.dat` + `ParticleFx.dat` multi-stage magic pipeline: rune/scroll invest,
-- mana drain, cast/fly/impact commands, and target collection.

local Domain = require("@types/domain")
local Ranged = require("@combat/ranged")
type ActorView = Domain.ActorView
type GameRules = Domain.GameRules

local MAX_SPELL_CASTS = 256

export type SpellDef = {
    name: string,
    mana_cost: number,
    damage: number,
    damage_type: string,
    projectile: boolean,
    projectile_speed: number,
    gravity: number,
    visual_fx: string,
    stages: { string },
    target_collect: number,
    sfx: string?,
}

export type CastResult = {
    ok: boolean,
    reason: string?,
    spell: SpellDef?,
    mana_left: number,
    damage: number,
    targets: { number },
}

local BUILTINS: { [string]: SpellDef } = {
    FIREBOLT = {
        name = "FIREBOLT",
        mana_cost = 10,
        damage = 20,
        damage_type = "fire",
        projectile = true,
        projectile_speed = 28.0,
        gravity = 0.0,
        visual_fx = "FX_SPELL_FIREBOLT",
        stages = { "FX_SPELL_FIREBOLT_HAND", "FX_SPELL_FIREBOLT_FLY", "FX_SPELL_FIREBOLT_HIT" },
        target_collect = 1,
        sfx = "SPELL_FIREBOLT",
    },
    LIGHT = {
        name = "LIGHT",
        mana_cost = 5,
        damage = 0,
        damage_type = "magic",
        projectile = false,
        projectile_speed = 0.0,
        gravity = 0.0,
        visual_fx = "FX_SPELL_LIGHT",
        stages = { "FX_SPELL_LIGHT_INVEST", "FX_SPELL_LIGHT_CAST" },
        target_collect = 0,
        sfx = "SPELL_LIGHT",
    },
    HEAL = {
        name = "HEAL",
        mana_cost = 15,
        damage = 0,
        damage_type = "magic",
        projectile = false,
        projectile_speed = 0.0,
        gravity = 0.0,
        visual_fx = "FX_SPELL_HEAL",
        stages = { "FX_SPELL_HEAL_INVEST", "FX_SPELL_HEAL_IMPACT" },
        target_collect = 1,
        sfx = "SPELL_HEAL",
    },
    FIREBALL = {
        name = "FIREBALL",
        mana_cost = 20,
        damage = 40,
        damage_type = "fire",
        projectile = true,
        projectile_speed = 32.0,
        gravity = 0.0,
        visual_fx = "FX_SPELL_FIREBALL",
        stages = { "FX_SPELL_FIREBALL_HAND", "FX_SPELL_FIREBALL_FLY", "FX_SPELL_FIREBALL_HIT" },
        target_collect = 1,
        sfx = "SPELL_FIREBALL",
    },
}

local Magic = {}

--- Looks up a built-in or `State.spell_defs` spell definition by case-insensitive name.
function Magic.get_spell(spell_name: string): SpellDef?
    local key = string.upper(spell_name)
    if State ~= nil and type(State.spell_defs) == "table" and State.spell_defs[key] ~= nil then
        return State.spell_defs[key]
    end
    return BUILTINS[key]
end

--- Validates mana and consciousness before casting.
function Magic.can_cast(caster: ActorView, spell_name: string): (boolean, string?, SpellDef?)
    local spell = Magic.get_spell(spell_name)
    if spell == nil then
        return false, "unknown_spell", nil
    end
    if caster.is_player ~= true and caster.max_hp ~= nil and caster.hp <= 0 then
        return false, "dead", spell
    end
    local mana = caster.mana or 0
    if mana < spell.mana_cost then
        return false, "no_mana", spell
    end
    return true, nil, spell
end

--- Filters candidate actors using `Rules.can_collide_with_spell`.
function Magic.collect_targets(
    rules: GameRules,
    spell: SpellDef,
    candidates: { { id: number, actor: ActorView } }
): { number }
    local out: { number } = {}
    local view: Domain.SpellView = {
        id = 0,
        mana_cost = spell.mana_cost,
        damage = spell.damage,
        target_collect = spell.target_collect,
    }
    for _, cand in ipairs(candidates) do
        if rules.can_collide_with_spell(cand.actor, view) then
            table.insert(out, cand.id)
        end
    end
    return out
end

local function emit_spell_fx(
    caster_id: number,
    caster: ActorView,
    target_id: number?,
    target_pos: vector,
    spell: SpellDef
)
    local origin = engine.world.actor_pose(caster_id) or vector.create(0, 0, 0)
    local hand = vector.create(origin.x, origin.y + 1.4, origin.z)

    engine.cmd.play_anim(caster_id, "S_SPELL", 0, true)
    engine.cmd.start_morph(caster_id, "VISEME", 300)
    engine.cmd.spawn_vfx(spell.visual_fx, caster_id, target_id)
    if #spell.stages >= 1 then
        engine.cmd.spawn_pfx(spell.stages[1], hand, caster_id)
    end
    if spell.sfx ~= nil then
        engine.cmd.play_sfx(spell.sfx, hand, 30.0)
    end

    if spell.projectile then
        local speed = spell.projectile_speed
        local velocity = Ranged.ballistic_velocity(hand, target_pos, speed, spell.gravity)
            or Ranged.aim_direction(hand, target_pos) * speed
        engine.cmd.launch_projectile(caster_id, hand, velocity, "spell")
        if #spell.stages >= 2 then
            engine.cmd.spawn_pfx(spell.stages[2], hand, caster_id)
        end
    else
        local impact_pos = target_pos
        engine.cmd.spawn_pfx(spell.stages[#spell.stages], impact_pos, target_id)
    end
    local _health = caster.hp
end

--- Executes one spell cast: validates/deducts mana, emits VFX/PFX/projectile commands,
--- and returns collected targets and raw spell damage.
function Magic.cast(
    caster_id: number,
    caster: ActorView,
    target_id: number?,
    target_pos: vector,
    spell_name: string,
    rules: GameRules,
    now: number?
): CastResult
    local ok, reason, spell = Magic.can_cast(caster, spell_name)
    if not ok or spell == nil then
        return {
            ok = false,
            reason = reason,
            spell = spell,
            mana_left = caster.mana or 0,
            damage = 0,
            targets = {},
        }
    end
    local mana = caster.mana or 0
    local mana_left = math.max(0, mana - spell.mana_cost)
    caster.mana = mana_left
    if State ~= nil and State.actors ~= nil and State.actors[caster_id] ~= nil then
        State.actors[caster_id].mana = mana_left
    end
    if State ~= nil then
        if State.spell_casts == nil then
            State.spell_casts = {}
        end
        local casts = State.spell_casts
        table.insert(casts, {
            caster = caster_id,
            target = target_id,
            spell = spell.name,
            mana_cost = spell.mana_cost,
            time = now or 0,
        })
        -- Keep recent cast history bounded so long sessions do not bloat save state.
        while #casts > MAX_SPELL_CASTS do
            table.remove(casts, 1)
        end
    end
    emit_spell_fx(caster_id, caster, target_id, target_pos, spell)
    local targets: { number } = {}
    if target_id ~= nil then
        local target_actor = if State ~= nil and State.actors ~= nil and State.actors[target_id] ~= nil
            then State.actors[target_id]
            else nil
        if target_actor ~= nil and target_actor.actor ~= nil then
            targets = Magic.collect_targets(rules, spell, {
                { id = target_id, actor = target_actor.actor },
            })
        elseif spell.target_collect ~= 0 or spell.projectile then
            table.insert(targets, target_id)
        end
    end
    local damage = if #targets > 0 or not spell.projectile then spell.damage else 0
    return {
        ok = true,
        reason = nil,
        spell = spell,
        mana_left = mana_left,
        damage = damage,
        targets = targets,
    }
end

--- Returns a serializable view of recent spell casts for UI/save.
function Magic.snapshot(): { { [string]: any } }
    local out: { { [string]: any } } = {}
    if State.spell_casts ~= nil then
        for _, cast in ipairs(State.spell_casts) do
            table.insert(out, cast)
        end
    end
    return out
end

return Magic

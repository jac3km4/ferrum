--!strict
local Domain = require("@types/domain")
local Common = require("@rules/common")
type ActorView = Domain.ActorView
type WeaponView = Domain.WeaponView
type SpellView = Domain.SpellView
type GameRules = Domain.GameRules

local G2Rules: GameRules = {
    version = "g2",
    min_damage = 5,
    ranged_uses_dex = true,
    dialog_gesture_count = 11,
    zs_missing_loop_ends_state = true,
    human_guild_threshold = 16, -- GIL_SEPERATOR_HUM
    aivar = {
        party_member = 15,
    },

    -- Gothic 2: critical hits deal full `strength + weapon - protection`; normal hits
    -- deal one tenth (`(damage - 1) / 10`, integer truncation) with a hard minimum of 5.
    calc_melee_damage = function(attacker: ActorView, victim: ActorView, weapon: WeaponView?, is_crit: boolean): number
        local wd = if weapon ~= nil then weapon.damage else 0
        local prot = if weapon ~= nil and weapon.is_blunt then victim.protection_blunt else victim.protection_edge
        local raw = math.max(0, attacker.strength + wd - prot)
        if is_crit then
            return math.max(5, raw)
        end
        local normal = math.floor(math.max(0, raw - 1) / 10)
        return math.max(5, normal)
    end,

    -- Gothic 2 adds dexterity to bow/crossbow damage and enforces the minimum hit damage.
    calc_ranged_damage = function(attacker: ActorView, victim: ActorView, weapon: WeaponView, _dist_m: number?, _is_crit: boolean?): number
        local raw = attacker.dexterity + weapon.damage - victim.protection_point
        return math.max(5, raw)
    end,

    calc_lockpick_break_chance = function(actor: ActorView): number
        return math.clamp((100 - actor.dexterity) / 100, 0.05, 0.95)
    end,

    -- G2 `C_DropUnconscious` fallback: living humans can be knocked out, undead cannot.
    should_drop_unconscious = function(victim: ActorView, attacker: ActorView): boolean
        return Common.is_human(victim) and Common.is_human(attacker) and victim.is_undead ~= true
    end,

    -- G2 `C_CanNpcCollideWithSpell` fallback respects magic immunity.
    can_collide_with_spell = function(npc: ActorView, spell: SpellView): boolean
        if npc.spell_immune == true then
            return false
        end
        local collect = spell.target_collect or 1
        return collect ~= 0
    end,

    on_missing_mob_item = function(_actor: ActorView, missing_kind: string): string
        if missing_kind == "key" then
            return "You don't have the required key."
        elseif missing_kind == "lockpick" then
            return "You need a lockpick."
        elseif missing_kind == "item" then
            return "You don't have the item required."
        end
        return "You cannot use this right now."
    end,
}

return G2Rules

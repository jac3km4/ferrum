--!strict
local Domain = require("@types/domain")
local Common = require("@rules/common")
type ActorView = Domain.ActorView
type WeaponView = Domain.WeaponView
type SpellView = Domain.SpellView
type GameRules = Domain.GameRules

local G1Rules: GameRules = {
    version = "g1",
    min_damage = 0,
    ranged_uses_dex = false,
    dialog_gesture_count = 21,
    zs_missing_loop_ends_state = false,
    human_guild_threshold = 16, -- GIL_SEPERATOR_HUM
    aivar = {
        party_member = 36,
    },

    -- Gothic 1: full strength + weapon damage on normal hits; a critical hit doubles
    -- the weapon's damage contribution (`DAM_CRIT_MULTIPLIER = 2`), never strength.
    calc_melee_damage = function(attacker: ActorView, victim: ActorView, weapon: WeaponView?, is_crit: boolean): number
        local wd = if weapon ~= nil then weapon.damage else 0
        local prot = if weapon ~= nil and weapon.is_blunt then victim.protection_blunt else victim.protection_edge
        local mul = if is_crit then 2 else 1
        return math.max(0, attacker.strength + wd * mul - prot)
    end,

    -- Gothic 1 ranged attacks never add dexterity; critical hits multiply bow/crossbow damage.
    calc_ranged_damage = function(attacker: ActorView, victim: ActorView, weapon: WeaponView, _dist_m: number?, is_crit: boolean?): number
        local wd = if is_crit == true then weapon.damage * 2 else weapon.damage
        local _ = attacker
        return math.max(0, wd - victim.protection_point)
    end,

    calc_lockpick_break_chance = function(actor: ActorView): number
        if actor.lockpick_talent >= 2 then
            return 0.25
        elseif actor.lockpick_talent == 1 then
            return 0.50
        else
            return 1.00
        end
    end,

    -- G1 fallback: humans knock humans unconscious; monsters die.
    should_drop_unconscious = function(victim: ActorView, attacker: ActorView): boolean
        return Common.is_human(victim) and Common.is_human(attacker)
    end,

    -- G1 checks the spell target-collection mask against the NPC targetable mask.
    can_collide_with_spell = function(npc: ActorView, spell: SpellView): boolean
        local collect = spell.target_collect or 0
        local targetable = npc.targetable_mask or 0xFFFF
        return bit32.band(collect, targetable) ~= 0
    end,

    on_missing_mob_item = function(_actor: ActorView, missing_kind: string): string
        if missing_kind == "key" then
            return "You need the right key."
        elseif missing_kind == "lockpick" then
            return "You need lockpicks."
        elseif missing_kind == "item" then
            return "You need a suitable tool for this."
        end
        return "You cannot use this right now."
    end,
}

return G1Rules

--!strict

export type ActorView = {
    strength: number,
    dexterity: number,
    hp: number,
    max_hp: number,
    protection_edge: number,
    protection_blunt: number,
    protection_point: number,
    protection_fire: number,
    protection_magic: number,
    lockpick_talent: number,
    inventory: { [number | string]: number }?,
    is_monster: boolean?,
    is_human: boolean?,
    is_player: boolean?,
    is_undead: boolean?,
    spell_immune: boolean?,
    protection_fall: number?,
    fall_height_threshold: number?,
    fall_damage_per_meter: number?,
    guild: number?,
    targetable_mask: number?,
    talent_1h: number?,
    talent_2h: number?,
    mana: number?,
    max_mana: number?,
}

export type WeaponView = {
    damage: number,
    is_blunt: boolean,
    range: number?,
    damage_type: string?,
}

export type SpellView = {
    id: number?,
    mana_cost: number?,
    damage: number?,
    target_collect: number?,
    targetable_mask: number?,
    is_projectile: boolean?,
}

export type GameRules = {
    version: "g1" | "g2",
    min_damage: number,
    ranged_uses_dex: boolean,
    dialog_gesture_count: number,
    zs_missing_loop_ends_state: boolean,
    human_guild_threshold: number,
    aivar: {
        party_member: number,
    },
    calc_melee_damage: (attacker: ActorView, victim: ActorView, weapon: WeaponView?, is_crit: boolean) -> number,
    calc_ranged_damage: (attacker: ActorView, victim: ActorView, weapon: WeaponView, dist_m: number?, is_crit: boolean?) -> number,
    calc_lockpick_break_chance: (actor: ActorView) -> number,
    should_drop_unconscious: (victim: ActorView, attacker: ActorView) -> boolean,
    can_collide_with_spell: (npc: ActorView, spell: SpellView) -> boolean,
    on_missing_mob_item: (actor: ActorView, missing_kind: string) -> string,
}

export type RoutineEntry = {
    start_h: number,
    start_m: number,
    stop_h: number,
    stop_m: number,
    state_fn: number,
    waypoint: string,
}

export type ActorRecord = {
    instance: number,
    symbol_id: number,
    name: string,
    waypoint: string,
    mds: string?,
    body_mesh: string?,
    head_mesh: string?,
    skin: number,
    face: number,
    inventory: { [number]: number },
    equipped: { number },
    routines: { RoutineEntry },
}

export type ItemRecord = {
    instance: number,
    symbol_id: number,
    name: string,
    waypoint: string,
}

return {}

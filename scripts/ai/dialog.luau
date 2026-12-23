--!strict
local Actors = require("@core/actors")
-- Dialog session controller: known infos, C_INFO choice resolution, `Info_AddChoice`/`Info_ClearChoices`, and UI choice sync.

export type DialogChoice = {
    info_id: number,
    label: string,
    fn_sym: number,
    important: boolean,
}

local AiQueue = require("@ai/queue")

local Dialog = {}

local function ensure_state()
    if State.known_infos == nil then
        State.known_infos = {}
    end
    if State.dialog_choices == nil then
        State.dialog_choices = {}
    end
    if State.c_info_by_npc == nil then
        State.c_info_by_npc = {}
    end
end

function Dialog.mark_known(owner_sym: number, info_sym: number)
    ensure_state()
    local key = tostring(owner_sym) .. ":" .. tostring(info_sym)
    State.known_infos[key] = true
end

function Dialog.knows_info(owner_sym: number, info_sym: number): boolean
    ensure_state()
    local key = tostring(owner_sym) .. ":" .. tostring(info_sym)
    return State.known_infos[key] == true
end

local function resolve_hero_sym(hero: number?): number
    local hero_inst = hero or State.hero_instance or engine.vm.get_global_instance("gothic", "HERO")
    if type(hero_inst) == "number" then
        return engine.vm.instance_symbol("gothic", hero_inst) or hero_inst
    end
    return 0
end

function Dialog.skip_line(now: number)
    local _ = now
    State.active_subtitle = nil
    engine.cmd.show_subtitle(nil, nil)
    if State.ai_barriers ~= nil and State.dialog ~= nil then
        if State.dialog.npc ~= nil then
            State.ai_barriers[State.dialog.npc] = 0
        end
        if State.dialog.hero ~= nil then
            State.ai_barriers[State.dialog.hero] = 0
        end
    end
end

local function sync_rows(rows: { { index: number, label: string, important: boolean } })
    if State.dialog_ui_quiet == true then
        return
    end
    engine.cmd.set_dialog_choices(rows)
end

function Dialog.sync_ui_choices(info_id: number)
    ensure_state()
    local list = State.dialog_choices[info_id] or {}
    local ui_rows: { { index: number, label: string, important: boolean } } = {}
    for idx, ch in ipairs(list) do
        table.insert(ui_rows, {
            index = idx - 1,
            label = ch.label,
            important = ch.important,
        })
    end
    sync_rows(ui_rows)
end

function Dialog.clear_choices(info_id: number)
    ensure_state()
    State.dialog_choices[info_id] = {}
    Dialog.sync_ui_choices(info_id)
end

function Dialog.add_choice(info_id: number, label: string, fn_sym: number, important: boolean?)
    ensure_state()
    local list = State.dialog_choices[info_id]
    if list == nil then
        list = {}
        State.dialog_choices[info_id] = list
    end
    table.insert(list, {
        info_id = info_id,
        label = label,
        fn_sym = fn_sym,
        important = important == true,
    })
    State.last_choice_info_id = info_id
    State.dialog_choices_version = (State.dialog_choices_version or 0) + 1
    Dialog.sync_ui_choices(info_id)
end

function Dialog.choose(info_id: number, zero_based_index: number): boolean
    ensure_state()
    local list = State.dialog_choices[info_id]
    if list == nil then
        return false
    end
    local entry = list[zero_based_index + 1]
    if entry == nil then
        return false
    end
    -- Clicked sub-choices are single-use; keeping them causes repeated/stale menu rows.
    table.remove(list, zero_based_index + 1)
    Dialog.sync_ui_choices(info_id)
    local session = State.dialog
    local self_inst = if session ~= nil and session.active then session.npc else nil
    local other_inst = if session ~= nil and session.active then session.hero else nil
    if entry.fn_sym > 0 then
        engine.vm.call_scoped("gothic", entry.fn_sym, {}, self_inst, other_inst, nil)
    end
    return true
end

local function is_talkable(inst: number): boolean
    if State.actors == nil then
        return true
    end
    local rec = State.actors[inst]
    if rec == nil then
        return true
    end
    if rec.is_human == false then
        return false
    end
    if rec.actor ~= nil and rec.actor.is_human == false then
        return false
    end
    return true
end
Dialog.is_talkable = is_talkable

local function horizontal_dist_sq(a: vector, b: vector): number
    local dx = a.x - b.x
    local dz = a.z - b.z
    return dx * dx + dz * dz
end

local function yaw_to(from: vector, to: vector): number
    return math.atan2(-(to.x - from.x), -(to.z - from.z))
end

local function get_infos(npc_sym: number): { any }
    ensure_state()
    local cached: { any }? = State.c_info_by_npc[npc_sym]
    if cached == nil then
        cached = engine.vm.get_npc_infos("gothic", npc_sym) or {}
        State.c_info_by_npc[npc_sym] = cached
    end
    return cached
end

local function info_condition(info: any, npc: number, hero: number?): boolean
    if info.condition == nil or info.condition <= 0 then
        return true
    end
    local result = engine.vm.call_scoped("gothic", info.condition, {}, npc, hero, nil)
    return (tonumber(result) or 0) ~= 0
end

local function execute_info(npc: number, hero: number?, info: any): number?
    ensure_state()
    -- Start from a clean per-info choice table; Info_AddChoice repopulates it.
    State.dialog_choices = {}
    State.last_choice_info_id = nil
    local prev_quiet = State.dialog_ui_quiet
    State.dialog_ui_quiet = true
    if info.information ~= nil and info.information > 0 then
        engine.vm.call_scoped("gothic", info.information, {}, npc, hero, nil)
    end
    State.dialog_ui_quiet = prev_quiet
    -- Known info keys are always (hero symbol, info symbol): retail scripts call
    -- Npc_KnowsInfo(PC_HERO, DIA_*) to gate global quest/dialog progression.
    Dialog.mark_known(resolve_hero_sym(hero), info.symbol)
    local key = State.last_choice_info_id
    if key ~= nil then
        local list = State.dialog_choices[key]
        if list ~= nil and #list > 0 then
            return key
        end
    end
    return nil
end

local function has_subchoices(info_symbol: number): boolean
    local list = State.dialog_choices[info_symbol]
    return list ~= nil and #list > 0
end

local function has_pending_lines(npc: number, hero: number?): boolean
    local now = State.sim_time or 0
    return AiQueue.has_pending_dialog(npc, now)
        or (hero ~= nil and AiQueue.has_pending_dialog(hero, now))
end

local function hide_choices()
    engine.cmd.set_dialog_choices({})
end

local function begin_waiting(session: any, npc: number, hero: number?, pending_subchoice: number?): boolean
    if not has_pending_lines(npc, hero) then
        return false
    end
    session.waiting_lines = true
    session.pending_subchoice_info = pending_subchoice
    hide_choices()
    return true
end

function Dialog.refresh_choices()
    ensure_state()
    local session = State.dialog
    if session == nil or not session.active then
        return
    end
    local npc = session.npc
    local hero = session.hero
    local npc_sym = engine.vm.instance_symbol("gothic", npc) or npc
    local hero_sym = resolve_hero_sym(hero)
    local infos = get_infos(npc_sym)
    local options: { any } = {}
    local did_important = false
    local executed_important: { [number]: boolean } = session.executed_important or {}
    session.executed_important = executed_important

    for _, info in ipairs(infos) do
        local known = Dialog.knows_info(hero_sym, info.symbol)
        if not executed_important[info.symbol]
            and (info.permanent == true or not known)
            and info.important == true
            and info_condition(info, npc, hero)
        then
            executed_important[info.symbol] = true
            local sub_key = execute_info(npc, hero, info)
            did_important = true
            if sub_key ~= nil then
                if begin_waiting(session, npc, hero, sub_key) then
                    return
                end
                session.pending_subchoice_info = nil
                session.subchoice_info = sub_key
                session.info_options = {}
                Dialog.sync_ui_choices(sub_key)
                return
            end
            if begin_waiting(session, npc, hero, nil) then
                return
            end
        end
    end

    for _, info in ipairs(infos) do
        local known = Dialog.knows_info(hero_sym, info.symbol)
        local available = info.permanent == true or not known
        if info.important ~= true and available and info_condition(info, npc, hero) then
            table.insert(options, info)
        end
    end

    session.pending_subchoice_info = nil
    session.subchoice_info = nil
    session.info_options = options
    local rows: { { index: number, label: string, important: boolean } } = {}
    for idx, info in ipairs(options) do
        local label = info.description
        if label == nil or label == "" then
            label = "Continue"
        end
        table.insert(rows, { index = idx - 1, label = label, important = info.important == true })
    end
    if #rows == 0 then
        if did_important or has_pending_lines(npc, hero) then
            session.waiting_lines = true
            hide_choices()
            return
        end
        Dialog.finish()
        return
    end
    sync_rows(rows)
end

function Dialog.start(npc: number, hero: number?)
    ensure_state()
    if npc == nil or npc <= 0 or not is_talkable(npc) then
        return
    end
    local hero_inst = hero or engine.vm.get_global_instance("gothic", "HERO")
    if State.dialog ~= nil and State.dialog.active then
        if State.dialog.npc == npc then
            Dialog.refresh_choices()
            return
        end
        Dialog.end_session(false)
    end
    AiQueue.clear(npc)
    if hero_inst ~= nil then
        AiQueue.clear_dialog_actions(hero_inst)
    end
    State.active_subtitle = nil
    engine.cmd.show_subtitle(nil, nil)
    hide_choices()
    engine.cmd.set_active_panel("dialog")
    State.dialog = {
        active = true,
        npc = npc,
        hero = hero_inst,
        subchoice_info = nil,
        pending_subchoice_info = nil,
        info_options = {},
        executed_important = {},
        waiting_lines = false,
    }
    local npc_pos = Actors.pos(npc)
    local _hero_inst, live_hero_pos = engine.world.hero_pose()
    local hero_pos = if hero_inst ~= nil
        then Actors.pos(hero_inst)
        else if live_hero_pos ~= nil then live_hero_pos else vector.create(0, 0, 0)
    engine.cmd.set_move_intent(npc, vector.create(0, 0, 0), 0.0, yaw_to(npc_pos, hero_pos))
    Dialog.refresh_choices()
end

function Dialog.end_session(_clear_ui: boolean)
    ensure_state()
    local session = State.dialog
    local npc = if session ~= nil then session.npc else nil
    local hero = if session ~= nil then session.hero else nil
    if session ~= nil and session.active and npc ~= nil and State.actors ~= nil then
        local rec = State.actors[npc]
        if rec ~= nil then
            rec.active_routine_idx = nil
            rec.routine_state_idx = nil
        end
    end
    if type(npc) == "number" then
        AiQueue.clear_dialog_actions(npc)
    end
    if type(hero) == "number" then
        AiQueue.clear_dialog_actions(hero)
    end
    State.dialog = nil
    State.active_subtitle = nil
    engine.cmd.show_subtitle(nil, nil)
    engine.cmd.set_dialog_choices({})
    engine.cmd.set_active_panel("none")
end

function Dialog.finish()
    Dialog.end_session(true)
end

function Dialog.on_ai_stop()
    if State.dialog ~= nil and State.dialog.active then
        Dialog.end_session(false)
    end
end

function Dialog.on_choice(zero_based_index: number)
    ensure_state()
    local session = State.dialog
    if session == nil or not session.active or session.waiting_lines then
        return
    end
    local npc = session.npc
    local hero = session.hero

    if session.subchoice_info ~= nil then
        local info_sym = session.subchoice_info
        local prev_quiet = State.dialog_ui_quiet
        State.dialog_ui_quiet = true
        State.last_choice_info_id = nil
        Dialog.choose(info_sym, zero_based_index)
        State.dialog_ui_quiet = prev_quiet
        -- Follow-up info functions may add another sub-choice level under any info key.
        local next_key = State.last_choice_info_id
        local pending_key: number? = nil
        if next_key ~= nil and has_subchoices(next_key) then
            pending_key = next_key
        elseif has_subchoices(info_sym) then
            pending_key = info_sym
        end
        if begin_waiting(session, npc, hero, pending_key) then
            return
        end
        if pending_key ~= nil then
            session.subchoice_info = pending_key
            Dialog.sync_ui_choices(pending_key)
            return
        end
        session.subchoice_info = nil
        Dialog.refresh_choices()
        return
    end

    local info = session.info_options[zero_based_index + 1]
    if info == nil then
        Dialog.finish()
        return
    end
    local sub_key = execute_info(npc, hero, info)
    if sub_key ~= nil then
        if begin_waiting(session, npc, hero, sub_key) then
            return
        end
        session.pending_subchoice_info = nil
        session.subchoice_info = sub_key
        session.info_options = {}
        Dialog.sync_ui_choices(sub_key)
        return
    end
    if begin_waiting(session, npc, hero, nil) then
        return
    end
    session.subchoice_info = nil
    Dialog.refresh_choices()
end

local function queue_pending(actor: number?, now_secs: number): boolean
    if actor == nil then
        return false
    end
    return AiQueue.has_pending_dialog(actor, now_secs)
end

function Dialog.tick(now_secs: number, hero_pos: vector?, hero_inst: number?)
    ensure_state()
    local session = State.dialog
    if session ~= nil and session.active then
        if session.waiting_lines then
            if not queue_pending(session.npc, now_secs) and not queue_pending(session.hero, now_secs) then
                session.waiting_lines = false
                local pending = session.pending_subchoice_info
                session.pending_subchoice_info = nil
                if pending ~= nil and has_subchoices(pending) then
                    session.subchoice_info = pending
                    Dialog.sync_ui_choices(pending)
                else
                    Dialog.refresh_choices()
                end
            end
        end
        return
    end

    -- Periodic automatic PERC_ASSESSPLAYER-equivalent check for important C_INFOs.
    local every = 0.35
    local last = State.last_dialog_poll or -1000
    if now_secs - last < every then
        return
    end
    State.last_dialog_poll = now_secs
    if hero_pos == nil or hero_inst == nil or State.actors == nil then
        return
    end
    local hero_sym = resolve_hero_sym(hero_inst)
    local range_sq = 12.0 * 12.0
    local actor_ids: { number } = {}
    for actor in pairs(State.actors) do
        if type(actor) == "number" then
            table.insert(actor_ids, actor)
        end
    end
    table.sort(actor_ids)
    for _, actor in ipairs(actor_ids) do
        local rec = State.actors[actor]
        local pos = Actors.pos(actor)
        if actor ~= hero_inst and is_talkable(actor) then
            local alive = true
            if rec.actor ~= nil and rec.actor.hp ~= nil and rec.actor.hp <= 0 then
                alive = false
            end
            if alive and horizontal_dist_sq(pos, hero_pos) <= range_sq then
                local npc_sym = engine.vm.instance_symbol("gothic", actor) or actor
                local infos = get_infos(npc_sym)
                for _, info in ipairs(infos) do
                    if info.important == true
                        and not Dialog.knows_info(hero_sym, info.symbol)
                        and info_condition(info, actor, hero_inst)
                    then
                        Dialog.start(actor, hero_inst)
                        return
                    end
                end
            end
        end
    end
end

return Dialog


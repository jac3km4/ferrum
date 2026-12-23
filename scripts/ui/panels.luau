--!strict
-- Generic modal panel presentation helpers shared by inventory/character/quest/menu modules.

local Inventory = require("@ui/inventory")
local Action = require("@interactions/action")
local Camera = require("@ui/camera")
local Character = require("@ui/character")
local QuestLog = require("@ui/quest_log")
local Menu = require("@ui/menu")

local Panels = {}

--- Synchronizes the active modal panel content and backing view-model data.
function Panels.sync_active()
    local panel = State.active_panel or "none"
    local hero = State.hero_instance
    if panel == "inventory" then
        if type(hero) == "number" then
            Inventory.sync_world(hero, State.ui_selected_inventory)
        end
    elseif panel == "container" or panel == "trade" then
        if type(State.open_container_vob) == "number" then
            Inventory.sync_container(State.open_container_vob, State.ui_selected_container)
        end
    elseif panel == "character" then
        Character.sync(hero)
    elseif panel == "quest_log" then
        QuestLog.sync()
    elseif panel == "menu" then
        Menu.sync(nil, State.ui_selected_menu)
    else
        engine.ui.set_panel(panel, nil)
    end
end

--- Toggles one modal panel from a UI hotkey action.
function Panels.toggle(panel: string)
    local current = State.active_panel or "none"
    local target = if current == panel then "none" else panel
    if target == "menu" then
        State.ui_selected_menu = 0
        engine.cmd.open_menu_screen("MENU_INGAME")
    end
    Panels.on_panel_changed(target)
    if target == "menu" then
        State.ui_dirty_next = true
    end
end

--- Closes the active modal panel (Escape / back action).
function Panels.back()
    local current = State.active_panel or "none"
    if current ~= "none" then
        Panels.on_panel_changed("none")
    end
end

--- Handles a panel open/close transition by updating camera and container state.
function Panels.on_panel_changed(panel: string)
    local previous = State.active_panel or "none"
    if previous == "container" and panel ~= "container" then
        local vob = State.open_container_vob
        if type(vob) == "number" then
            local scheme, _c, _f, _p, _b, _t, _state, _count, locked =
                engine.world.vob_info(vob)
            engine.cmd.set_vob_state(vob, 0, locked)
            local hero = State.hero_instance
            if type(hero) == "number" then
                Action.close_station_pose(hero, scheme or "")
            end
        end
        State.open_container_vob = nil
    end
    State.active_panel = panel
    if panel == "dialog" then
        if State.dialog_camera_active ~= true then
            Camera.apply("dialog")
            State.dialog_camera_active = true
        end
    elseif State.dialog_camera_active == true then
        Camera.apply("third_person")
        State.dialog_camera_active = false
    end
    Panels.sync_active()
end

--- Handles selection cursor changes from keyboard navigation.
function Panels.on_selection_changed(panel: string, index: number?)
    if panel == "inventory" then
        State.ui_selected_inventory = index
    elseif panel == "container" then
        State.ui_selected_container = index
    elseif panel == "menu" then
        State.ui_selected_menu = index
    end
    Panels.sync_active()
end

return Panels

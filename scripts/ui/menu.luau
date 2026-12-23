--!strict
-- Pause/main menu row projection and action dispatch.

export type MenuItemView = { id: string, label: string, enabled: boolean }

local Menu = {}

local DEFAULT_ITEMS: { MenuItemView } = {
    { id = "MENU_ITEM_RESUME", label = "Resume", enabled = true },
    { id = "MENU_ITEM_OPTIONS", label = "Options", enabled = true },
    { id = "MENU_ITEM_EXIT", label = "Exit", enabled = true },
}

function Menu.default_items(): { MenuItemView }
    local out: { MenuItemView } = {}
    for _, item in ipairs(DEFAULT_ITEMS) do
        table.insert(out, { id = item.id, label = item.label, enabled = item.enabled })
    end
    return out
end

function Menu.sync(items: { MenuItemView }?, selected: number?)
    local entries = items
    if entries == nil and engine ~= nil and engine.ui ~= nil and engine.ui.menu_items ~= nil then
        local live = engine.ui.menu_items()
        if type(live) == "table" and #live > 0 then
            entries = live
        end
    end
    local rows = entries or Menu.default_items()
    local chosen = selected or 0
    local content = {}
    for idx, item in ipairs(rows) do
        local is_selected = idx - 1 == chosen
        local label = item.label
        if is_selected then
            label = "> " .. label
        else
            label = "  " .. label
        end
        table.insert(content, {
            label = label,
            style = if is_selected then "selected" elseif item.enabled then "normal" else "dim",
        })
    end
    engine.ui.set_menu_items(rows)
    engine.ui.set_panel("menu", {
        title = "MENU",
        background_key = "MENU_INGAME",
        rows = content,
    })
end

--- Executes a selected menu id through console/engine settings, returning true if handled.
function Menu.select(id: string): boolean
    local upper = string.upper(id)
    if upper:find("RESUME") ~= nil or upper:find("BACK") ~= nil or upper:find("CANCEL") ~= nil then
        engine.ui.set_panel("none", nil)
        return true
    elseif upper:find("EXIT") ~= nil or upper:find("QUIT") ~= nil then
        engine.cmd.set_engine_setting("app_exit")
        return true
    elseif upper:find("OPTION") ~= nil then
        State.ui_selected_menu = 0
        engine.cmd.open_menu_screen("MENU_OPTIONS")
        engine.cmd.console_output("Menu: " .. id)
        return true
    end
    engine.cmd.console_output("Menu: " .. id)
    return false
end

return Menu

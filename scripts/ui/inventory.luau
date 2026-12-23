--!strict
-- Event-driven inventory panel data, transfer, equip, drop, and consume actions.
-- Bevy ECS (`InventoryOf`/`EquippedBy`/`WorldItem`) is the single authoritative store.

local Actors = require("@core/actors")

export type InventorySlotView = {
    item: number?,
    name: string,
    visual: string?,
    stack_count: number,
    equipped: boolean,
}

export type WorldSlot = {
    item: number,
    name: string,
    visual: string,
    stack_count: number,
    equipped: boolean,
    item_type: number,
    mainflag: number,
    equip_slot: string,
}

local Inventory = {}

function Inventory.add(actor: number, item_sym: number, count: number?): number
    local amount = math.max(1, count or 1)
    engine.cmd.give_instance_item(actor, item_sym, amount)
    return amount
end

function Inventory.remove(actor: number, item_sym: number, count: number?): number
    local amount = math.max(1, count or 1)
    engine.cmd.remove_inventory_item(actor, item_sym, amount)
    return amount
end

function Inventory.count(actor: number, item_sym: number): number
    return engine.rel.item_count(actor, item_sym)
end

--- Builds declarative UI rows for an actor inventory.
function Inventory.slots(actor: number): { InventorySlotView }
    return Inventory.to_view_slots(Inventory.world_slots(actor, nil))
end

function Inventory.to_view_slots(slots: { WorldSlot }): { InventorySlotView }
    local out: { InventorySlotView } = {}
    for _, slot in ipairs(slots) do
        table.insert(out, {
            item = slot.item,
            name = slot.name,
            visual = slot.visual,
            stack_count = slot.stack_count,
            equipped = slot.equipped,
        })
    end
    return out
end

--- Queries live ECS item rows for an actor or container VobId.
function Inventory.world_slots(actor: number?, vob_id: number?): { WorldSlot }
    local rows = engine.world.inventory(actor, vob_id)
    local out: { WorldSlot } = {}
    for _, row in ipairs(rows) do
        table.insert(out, {
            item = row.item,
            name = row.name,
            visual = row.visual,
            stack_count = row.stack_count,
            equipped = row.equipped,
            item_type = row.item_type,
            mainflag = row.mainflag or 0,
            equip_slot = row.equip_slot,
        })
    end
    return out
end

--- Synchronizes live ECS inventory slots into the modal panel and content rows.
function Inventory.sync_world(actor: number, selected: number?)
    local slots = Inventory.world_slots(actor, nil)
    local chosen = selected
    if chosen == nil and #slots > 0 then
        chosen = 0
    end
    local rows = {}
    for idx, slot in ipairs(slots) do
        local label = slot.name
        if slot.stack_count > 1 then
            label = string.format("%s (x%d)", label, slot.stack_count)
        end
        local is_selected = chosen == idx - 1
        if is_selected then
            label = "> " .. label
        else
            label = "  " .. label
        end
        table.insert(rows, { label = label, style = if is_selected then "selected" else "normal" })
    end
    engine.ui.set_inventory(Inventory.to_view_slots(slots), chosen)
    engine.ui.set_panel("inventory", {
        title = "INVENTORY",
        background_key = "INV_BACK",
        rows = rows,
    })
end

--- Synchronizes the open container VOB inventory into the trade/container panel.
function Inventory.sync_container(vob_id: number, selected: number?)
    local slots = Inventory.world_slots(nil, vob_id)
    local chosen = selected
    if chosen == nil and #slots > 0 then
        chosen = 0
    end
    local rows = {}
    for idx, slot in ipairs(slots) do
        local is_selected = chosen == idx - 1
        local label = string.format("%s (x%d)", slot.name, slot.stack_count)
        if is_selected then
            label = "> " .. label
        else
            label = "  " .. label
        end
        table.insert(rows, { label = label, style = if is_selected then "selected" else "normal" })
    end
    engine.ui.set_trade_offer(Inventory.to_view_slots(slots))
    engine.ui.set_panel(if State.active_panel == "trade" then "trade" else "container", {
        title = if State.active_panel == "trade" then "TRADE" else "CONTAINER",
        background_key = "INV_BACK",
        rows = rows,
    })
end

--- Handles inventory/container UI actions emitted by ferrum-ui.
function Inventory.handle_ui(ev: { [string]: any })
    local hero = State.hero_instance
    if type(hero) ~= "number" then
        return
    end
    local kind = ev.ui_kind
    local index = ev.index
    if kind == "InventoryClick" and type(index) == "number" then
        local slots = Inventory.world_slots(hero, nil)
        local slot = slots[index + 1]
        if slot == nil then
            return
        end
        if slot.equipped then
            engine.cmd.unequip_item(hero, slot.item)
            State.ui_dirty_next = true
            return
        end
        if bit32.band(slot.mainflag or 0, 8 + 32) ~= 0 then
            engine.vm.call_item_use(hero, slot.item, 0)
            engine.cmd.consume_item(slot.item)
            engine.ui.toast("Consumed " .. slot.name)
            local rec = Actors.get(hero)
            if rec ~= nil then
                local stats = engine.vm.get_actor_combat_stats(hero)
                if type(stats) == "table" then
                    rec.actor = rec.actor or {}
                    rec.actor.hp = stats.hp
                    rec.actor.max_hp = stats.max_hp
                    rec.actor.mana = stats.mana
                    rec.actor.max_mana = stats.max_mana
                end
            end
            State.ui_dirty_next = true
        else
            engine.cmd.equip_item(hero, slot.item, slot.equip_slot)
            State.ui_dirty_next = true
        end
    elseif kind == "DropItem" and type(index) == "number" then
        local slots = Inventory.world_slots(hero, nil)
        local slot = slots[index + 1]
        if slot == nil then
            return
        end
        local hero_inst, hero_pos, hero_fwd = engine.world.hero_pose()
        local base = if hero_inst ~= nil and hero_pos ~= nil and hero_fwd ~= nil
            then hero_pos
            else vector.create(0, 0, 0)
        local fwd = if hero_fwd ~= nil then hero_fwd else vector.create(0, 0, -1)
        local drop_pos = base + fwd * 0.85 + vector.create(0, 0.25, 0)
        engine.cmd.drop_item(slot.item, drop_pos)
        engine.ui.toast("Dropped " .. slot.name)
        State.ui_dirty_next = true
    elseif kind == "InventoryTransfer" and type(index) == "number" then
        local to_container = ev.to_container == true
        local container_vob = State.open_container_vob
        if type(container_vob) ~= "number" then
            return
        end
        if to_container then
            local slots = Inventory.world_slots(hero, nil)
            local slot = slots[index + 1]
            if slot == nil then
                return
            end
            engine.cmd.transfer_item_to_vob(slot.item, container_vob)
        else
            local slots = Inventory.world_slots(nil, container_vob)
            local slot = slots[index + 1]
            if slot == nil then
                return
            end
            engine.cmd.transfer_inventory(slot.item, hero)
        end
        State.ui_dirty_next = true
    end
end

return Inventory

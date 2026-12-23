--!strict

local A = require("@tests/assert")
local Inventory = require("@ui/inventory")

return {
    name = "inventory",
    run = function()
        local slots: { Inventory.WorldSlot } = {
            {
                item = 7,
                name = "Apple",
                visual = "ITFO_APPLE",
                stack_count = 3,
                equipped = false,
                item_type = 0,
                mainflag = 8,
                equip_slot = "armor",
            },
        }
        local view = Inventory.to_view_slots(slots)
        A.equal(#view, 1)
        A.equal(view[1].name, "Apple")
        A.equal(view[1].stack_count, 3)
    end,
}

--!strict

local A = require("@tests/assert")
local Dialog = require("@ai/dialog")

return {
    name = "dialog",
    run = function()
        State.known_infos = {}
        State.dialog_ui_quiet = true
        State.dialog_choices = {}
        State.c_info_by_npc = {}
        Dialog.mark_known(10, 20)
        A.truthy(Dialog.knows_info(10, 20))
        A.falsy(Dialog.knows_info(20, 20))
        Dialog.add_choice(99, "Hello", 0, false)
        A.equal(#State.dialog_choices[99], 1)
        Dialog.clear_choices(99)
        A.equal(#State.dialog_choices[99], 0)
    end,
}

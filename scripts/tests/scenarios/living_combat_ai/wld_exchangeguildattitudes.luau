--!strict

return function(): (number, number, number, number)
    local World = require("@externals/world")
    local Npc = require("@externals/npc")
    World.WLD_EXCHANGEGUILDATTITUDES({ "GIL_ATTITUDES" })
    local S = require("@tests/fixtures").frame()
    local a01: number = S.guild_attitudes["0:1"] or 0
    local a10: number = S.guild_attitudes["1:0"] or 0
    local a22: number = S.guild_attitudes["2:2"] or 0
    local npc_att = Npc.NPC_GETGUILDATTITUDE({ 1, 0 })
    return a01, a10, a22, npc_att
end

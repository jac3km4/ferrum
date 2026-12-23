--!strict
--!nolint BuiltinGlobalWrite

return function(): (number, number, number)
    local S = require("@tests/fixtures").frame()
    __ferrum_dispatch_external = function(name, args)
        local Npc = require("@externals/npc")
        if string.upper(name) == "NPC_GETNEXTTARGET" then
            return Npc.NPC_GETNEXTTARGET(args)
        elseif string.upper(name) == "NPC_GETTARGET" then
            return Npc.NPC_GETTARGET(args)
        end
        return 0
    end
    local Perception = require("@ai/perception")
    local AiQueue = require("@ai/queue")
    local handler = engine.vm.find_symbol("gothic", "ZS_TEST_PERC")
    S.sim_time = 1.0
    S.hero_instance = 20
    S.hero_pos = vector.create(1.5, 0, 0)
    S.actors = {
        [10] = {
            instance = 10,
            name = "Scavenger",
            pos = vector.create(0, 0, 0),
            yaw = math.atan2(-1.5, 0),
            is_human = false,
            routines = {},
            actor = {
                strength = 10,
                dexterity = 10,
                hp = 50,
                max_hp = 50,
                protection_edge = 0,
                protection_blunt = 0,
                protection_point = 0,
                protection_fire = 0,
                protection_magic = 0,
                lockpick_talent = 0,
                guild = 20,
                is_human = false,
                is_monster = true,
            },
        },
        [20] = {
            instance = 20,
            name = "Hero",
            pos = vector.create(1.5, 0, 0),
            routines = {},
            actor = {
                strength = 10,
                dexterity = 10,
                hp = 50,
                max_hp = 50,
                protection_edge = 0,
                protection_blunt = 0,
                protection_point = 0,
                protection_fire = 0,
                protection_magic = 0,
                lockpick_talent = 0,
                guild = 1,
                is_human = true,
            },
        },
    }
    S.actors[10].attitude = 0
    S.guild_attitudes = { ["20:1"] = 0 }
    Perception.enable(10, Perception.PERC_ASSESSENEMY, handler or 0)
    Perception.set_range(Perception.PERC_ASSESSENEMY, 15.0)
    Perception.tick_all(1.0, 0.25, S.hero_pos, 20)
    local count = #S.perc_events
    local last: number = S.perc_events[count] and S.perc_events[count].perc_id or -1
    local last_sender: number = S.perc_events[count] and S.perc_events[count].sender or -1
    S.fight_tactics = { [0] = { my_w_focus = { "ATTACK" } } }
    AiQueue.enqueue(10, { kind = "Attack" })
    AiQueue.tick_actor(10, 10.0, 0.016)
    return count, last, last_sender
end

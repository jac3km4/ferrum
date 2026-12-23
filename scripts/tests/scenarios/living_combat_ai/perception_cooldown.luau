--!strict

return function(): (number, number, number, number)
    local S = require("@tests/fixtures").frame()
    S.actors = {
        [10] = {
            instance = 10,
            name = "Watcher",
            pos = vector.create(100, 0, 0),
            yaw = 0,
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
    }
    local Perception = require("@ai/perception")
    local handler = engine.vm.find_symbol("gothic", "ZS_TEST_PERC") or 1
    Perception.enable(10, Perception.PERC_ASSESSPLAYER, handler)
    Perception.set_range(Perception.PERC_ASSESSPLAYER, 5.0)
    Perception.set_time(10, 1.0)
    local hero_pos = vector.create(0, 0, 0)
    Perception.tick_all(1.0, 0.25, hero_pos, 20)
    local first: number = Perception.last_fired_at(10, Perception.PERC_ASSESSPLAYER) or -1
    Perception.tick_all(1.5, 0.25, hero_pos, 20)
    local second: number = Perception.last_fired_at(10, Perception.PERC_ASSESSPLAYER) or -1
    Perception.tick_all(2.2, 0.25, hero_pos, 20)
    local third: number = Perception.last_fired_at(10, Perception.PERC_ASSESSPLAYER) or -1
    return first, second, third, #S.perc_events
end

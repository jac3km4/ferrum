--!strict

return function(hero: number, diego: number): ()
    local S = require("@tests/fixtures").frame()
    S.hero_instance = hero
    S.hero_pos = vector.create(0, 0, 0)
    S.actors = {
        [hero] = {
            instance = hero,
            name = "Hero",
            pos = vector.create(0, 0, 0),
            routines = {},
        },
        [diego] = {
            instance = diego,
            name = "Diego",
            pos = vector.create(3, 0, 0),
            routines = {},
        },
    }
end

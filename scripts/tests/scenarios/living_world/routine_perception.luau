--!strict

return function(): (number, number)
    local S = require("@tests/fixtures").frame()
    local Perception = require("@ai/perception")
    Perception.set_range(1, 15.0)
    Perception.enable(50, 1, 0)
    S.actors[50].pos = vector.create(5, 0, 0)
    local near = Perception.broadcast(99, 1, vector.create(0, 0, 0), 10.0)
    local far = Perception.broadcast(99, 1, vector.create(50, 0, 0), 20.0)
    return near, far
end

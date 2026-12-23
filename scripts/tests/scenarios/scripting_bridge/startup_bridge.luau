--!strict
--!nolint BuiltinGlobalWrite

return function(): ()
    local S = require("@tests/fixtures").frame()
    __ferrum_dispatch_external = function(name: string, args: { any }): any
        local upper = string.upper(name)
        if upper == "WLD_INSERTNPC" then
            local sym_id = args[1]
            local wp_name = args[2]
            local inst = engine.vm.instantiate_by_id("gothic", sym_id)
            if inst ~= nil then
                local wp_id, pos, _dir = engine.world.find_waypoint(wp_name)
                local spawn_pos = pos or vector.create(0, 0, 0)
                engine.cmd.spawn_actor(inst, spawn_pos, 0, wp_id)
                S.last_npc_name = engine.vm.get_string("gothic", inst, "name", 0)
            end
        elseif upper == "MDL_SETVISUAL" then
            local inst = args[1]
            local mds = args[2]
            if inst ~= nil then
                engine.cmd.set_instance_visual(inst, mds)
            end
        end
        return 0
    end

    on_world_startup = function(_world_name: string)
        S.version = engine.game_version()
        S.day = engine.clock.day()
        engine.vm.call("gothic", "STARTUP_WORLD", {})
    end
end

--!strict
-- Camera policy mapping play modes to Camera.dat presets and rig specs.

local Camera = {}

function Camera.mode_for(play_mode: string): string
    if play_mode == "dialog" then
        return "dialog"
    elseif play_mode == "inventory" or play_mode == "document" then
        return "inventory"
    elseif play_mode == "cutscene" then
        return "cutscene"
    elseif play_mode == "pause_menu" then
        return "mobsi"
    end
    return "third_person"
end

function Camera.apply(play_mode: string)
    engine.cmd.set_camera_mode(Camera.mode_for(play_mode))
end

return Camera

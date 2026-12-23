--!strict
-- Developer console parser executing engine settings and sandboxed Luau commands.

local Mods = require("@core/mods")

export type ParsedConsole =
    | { kind: "help" }
    | { kind: "clear" }
    | { kind: "time", hour: number, minute: number }
    | { kind: "teleport", waypoint: string }
    | { kind: "weather", weather: string }
    | { kind: "gizmos", enabled: boolean }
    | { kind: "render_preset", preset: string }
    | { kind: "render_feature", feature: string, enabled: boolean }
    | { kind: "script", code: string }

local Console = {}

local function bool_arg(text: string?): boolean
    if text == nil then
        return true
    end
    local lower = string.lower(text)
    return lower == "1" or lower == "on" or lower == "true" or lower == "enable"
end

function Console.parse(input: string): ParsedConsole
    local words: { string } = {}
    for word in string.gmatch(input, "%S+") do
        table.insert(words, word)
    end
    if #words == 0 then
        return { kind = "help" }
    end
    local cmd = string.lower(words[1])
    if cmd == "help" or cmd == "?" then
        return { kind = "help" }
    elseif cmd == "clear" or cmd == "cls" then
        return { kind = "clear" }
    elseif cmd == "time" or cmd == "settime" then
        local hour = (tonumber(words[2]) or 12) % 24
        local minute = (tonumber(words[3]) or 0) % 60
        return { kind = "time", hour = hour, minute = minute }
    elseif cmd == "tp" or cmd == "goto" or cmd == "waypoint" then
        return { kind = "teleport", waypoint = string.upper(words[2] or "") }
    elseif cmd == "weather" or cmd == "sky" then
        return { kind = "weather", weather = string.lower(words[2] or "clear") }
    elseif cmd == "gizmos" then
        return { kind = "gizmos", enabled = bool_arg(words[2]) }
    elseif cmd == "gfx" or cmd == "graphics" then
        local first = string.lower(words[2] or "")
        if first == "preset" then
            return { kind = "render_preset", preset = string.lower(words[3] or "modern") }
        elseif first == "modern" or first == "balanced" or first == "classic" then
            return { kind = "render_preset", preset = first }
        end
        return { kind = "render_feature", feature = first, enabled = bool_arg(words[3]) }
    end
    return { kind = "script", code = input }
end

--- Executes a parsed console command, returning an optional output message.
function Console.execute(parsed: ParsedConsole): string?
    if parsed.kind == "time" then
        engine.cmd.set_engine_setting("clock", {
            seconds_of_day = parsed.hour * 3600.0 + parsed.minute * 60.0,
        })
        return string.format("Time set to %02d:%02d", parsed.hour, parsed.minute)
    elseif parsed.kind == "weather" then
        engine.cmd.set_engine_setting("weather", { kind = parsed.weather, intensity = 0.85 })
        return "Weather: " .. parsed.weather
    elseif parsed.kind == "gizmos" then
        engine.cmd.set_engine_setting("gizmos", parsed.enabled)
        return if parsed.enabled then "Gizmos: on" else "Gizmos: off"
    elseif parsed.kind == "render_preset" then
        engine.cmd.set_engine_setting("render_preset", parsed.preset)
        return "Render preset: " .. parsed.preset
    elseif parsed.kind == "render_feature" then
        engine.cmd.set_engine_setting("render_feature", {
            feature = parsed.feature,
            enabled = parsed.enabled,
        })
        local state = if parsed.enabled then "on" else "off"
        return "Render feature " .. parsed.feature .. ": " .. state
    elseif parsed.kind == "teleport" then
        local _id, pos, dir = engine.world.find_waypoint(parsed.waypoint)
        if pos ~= nil then
            local yaw = if dir ~= nil then math.atan2(-dir.x, -dir.z) else 0.0
            local hero_inst = engine.world.hero_pose()
            if hero_inst ~= nil then
                engine.cmd.teleport(hero_inst, pos, yaw)
            end
            return "Teleported to " .. parsed.waypoint
        end
        return "Unknown waypoint: " .. parsed.waypoint
    end
    return nil
end

--- Executes a raw developer console input line and writes feedback to the console.
function Console.handle(input: string)
    local mod_result = Mods.handle_command(input)
    if mod_result ~= nil then
        engine.cmd.console_output(mod_result)
        return
    end
    local parsed = Console.parse(input)
    local message = Console.execute(parsed)
    if message ~= nil then
        engine.cmd.console_output(message)
    elseif parsed.kind == "help" then
        engine.cmd.console_output("Commands: time, tp, weather, gizmos, gfx, help, clear, <luau>")
    elseif parsed.kind == "clear" then
        engine.cmd.console_output("-- cleared --")
    elseif parsed.kind == "script" then
        engine.cmd.eval_script(parsed.code)
    end
end

return Console

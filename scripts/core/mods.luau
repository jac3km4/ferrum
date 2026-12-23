--!strict
-- Sandboxed mod hook registry and typed `mod_api` factory.

export type ModArgs = { raw: string, words: { string } }

export type ModApi = {
    on_world_startup: (fn: (world_name: string) -> ()) -> (),
    on_tick: (fn: (dt: number, sim_time: number) -> ()) -> (),
    on_event: (event_kind: string, fn: (ev: any) -> boolean?) -> (),
    wrap_external: (name: string, fn: (args: { any }, next_fn: (args: { any }) -> any) -> any) -> (),
    register_command: (name: string, fn: (args: ModArgs) -> string?) -> (),
    extend_rules: (fn: (rules: any) -> any) -> (),
    state: () -> { [string]: any },
}

local Registry = require("@externals/registry")

local startup_hooks: { (world_name: string) -> () } = {}
local tick_hooks: { (dt: number, sim_time: number) -> () } = {}
local event_hooks: { [string]: { (ev: any) -> boolean? } } = {}
local command_handlers: { [string]: (args: ModArgs) -> string? } = {}
local rule_extenders: { (rules: any) -> any } = {}
local Mods = {}

local function log_message(message: string)
    local ok = pcall(function()
        engine.cmd.console_output(message)
    end)
    if not ok then
        print(message)
    end
end

local function isolate(mod_id: string, hook_name: string, fn: (...any) -> any): (...any) -> any
    return function(...)
        local args = table.pack(...)
        local ok, result = pcall(function()
            return fn(table.unpack(args, 1, args.n))
        end)
        if not ok then
            log_message("[mod " .. mod_id .. "] " .. hook_name .. " error: " .. tostring(result))
            return nil
        end
        return result
    end
end

local function ensure_state(mod_id: string): { [string]: any }
    local mods = State.mods or {}
    State.mods = mods
    local state = mods[mod_id]
    if type(state) ~= "table" then
        state = {}
        mods[mod_id] = state
    end
    return state :: { [string]: any }
end

function Mods.create_api(mod_id: string): ModApi
    local api: ModApi = {
        on_world_startup = function(fn: (world_name: string) -> ())
            table.insert(startup_hooks, isolate(mod_id, "on_world_startup", fn))
        end,
        on_tick = function(fn: (dt: number, sim_time: number) -> ())
            table.insert(tick_hooks, isolate(mod_id, "on_tick", fn))
        end,
        on_event = function(event_kind: string, fn: (ev: any) -> boolean?)
            local key = string.upper(event_kind)
            local list = event_hooks[key]
            if list == nil then
                list = {}
                event_hooks[key] = list
            end
            table.insert(list, isolate(mod_id, "on_event(" .. key .. ")", fn))
        end,
        wrap_external = function(
            name: string,
            fn: (args: { any }, next_fn: (args: { any }) -> any) -> any
        )
            Registry.add_middleware(name, function(args, next_fn)
                local ok, result = pcall(function()
                    return fn(args, next_fn)
                end)
                if not ok then
                    log_message("[mod " .. mod_id .. "] wrap_external(" .. name .. ") error: " .. tostring(result))
                    return next_fn(args)
                end
                return result
            end)
        end,
        register_command = function(name: string, fn: (args: ModArgs) -> string?)
            command_handlers[string.upper(name)] = isolate(mod_id, "command(" .. name .. ")", fn)
        end,
        extend_rules = function(fn: (rules: any) -> any)
            table.insert(rule_extenders, isolate(mod_id, "extend_rules", fn))
        end,
        state = function(): { [string]: any }
            return ensure_state(mod_id)
        end,
    }
    return api
end

function Mods.on_world_startup(world_name: string)
    ensure_state("__core")
    for _, hook in ipairs(startup_hooks) do
        hook(world_name)
    end
end

function Mods.on_tick(dt: number, sim_time: number)
    for _, hook in ipairs(tick_hooks) do
        hook(dt, sim_time)
    end
end

--- Dispatches one event to mods; returns true when a mod consumes/overrides it.
function Mods.dispatch_event(ev: any): boolean
    if type(ev) ~= "table" or type(ev.kind) ~= "string" then
        return false
    end
    local key = string.upper(ev.kind)
    for _, table_key in ipairs({ "*", key }) do
        local hooks = event_hooks[table_key]
        if hooks ~= nil then
            for _, hook in ipairs(hooks) do
                if hook(ev) == true then
                    return true
                end
            end
        end
    end
    return false
end

function Mods.apply_rule_extenders(rules: any): any
    local out = rules
    for _, extender in ipairs(rule_extenders) do
        local next_rules = extender(out)
        if type(next_rules) == "table" then
            out = next_rules
        end
    end
    return out
end

--- Executes a registered mod console command, returning its output or nil when unknown.
function Mods.handle_command(input: string): string?
    local words: { string } = {}
    for word in string.gmatch(input, "%S+") do
        table.insert(words, word)
    end
    if #words == 0 then
        return nil
    end
    local handler = command_handlers[string.upper(words[1])]
    if handler == nil then
        return nil
    end
    local result = handler({ raw = input, words = words })
    return if type(result) == "string" then result else "ok"
end

return Mods

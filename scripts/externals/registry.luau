--!strict
local WorldExternals = require("@externals/world")
local ModelExternals = require("@externals/model")
local HelperExternals = require("@externals/helper")
local AiExternals = require("@externals/ai")
local NpcExternals = require("@externals/npc")
local MobExternals = require("@externals/mob")

local Registry: { [string]: (args: { any }) -> any } = {}
local Wrappers: { [string]: { (args: { any }, next_fn: (args: { any }) -> any) -> any } } = {}

local function merge(tbl: { [string]: any })
    for k, v in pairs(tbl) do
        if type(v) == "function" then
            Registry[string.upper(k)] = v
        end
    end
end

merge(WorldExternals :: any)
merge(ModelExternals :: any)
merge(HelperExternals :: any)
merge(AiExternals :: any)
merge(NpcExternals :: any)
merge(MobExternals :: any)

local warned: { [string]: boolean } = {}

local function base_dispatch(key: string, args: { any }): any
    local handler = Registry[key]
    if handler ~= nil then
        return handler(args)
    end
    if __ferrum_verbose_externals ~= false and not warned[key] then
        warned[key] = true
        print("[ferrum] unimplemented external: " .. key)
    end
    return 0
end

local function dispatch(name: string, args: { any }): any
    local key = string.upper(name)
    local wrappers = Wrappers[key]
    if wrappers == nil or #wrappers == 0 then
        return base_dispatch(key, args)
    end
    local next_fn: (args: { any }) -> any = function(a)
        return base_dispatch(key, a)
    end
    for i = #wrappers, 1, -1 do
        local wrapper = wrappers[i] :: any
        local inner = next_fn
        next_fn = function(a)
            return wrapper(a, inner)
        end
    end
    return next_fn(args)
end

--- Registers middleware around one external; wrappers run in LIFO order.
local function add_middleware(name: string, fn: (args: { any }, next_fn: (args: { any }) -> any) -> any)
    local key = string.upper(name)
    local list = Wrappers[key]
    if list == nil then
        list = {}
        Wrappers[key] = list
    end
    table.insert(list, fn)
end

return {
    dispatch = dispatch,
    handlers = Registry,
    add_middleware = add_middleware,
}

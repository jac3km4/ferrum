--!strict
-- Bed, bench, chest, door, ladder, campfire, and crafting-station classification/actions.

export type StationKind = "bed" | "bench" | "chest" | "door" | "ladder" | "campfire" | "alchemy" | "smithing" | "lever" | "generic"

local Stations = {}

function Stations.classify(scheme: string): StationKind
    local upper = string.upper(scheme or "")
    if string.sub(upper, 1, 3) == "BED" then
        return "bed"
    elseif string.sub(upper, 1, 5) == "BENCH" or string.sub(upper, 1, 3) == "SIT" then
        return "bench"
    elseif string.sub(upper, 1, 5) == "CHEST" or string.sub(upper, 1, 9) == "CONTAINER" then
        return "chest"
    elseif string.sub(upper, 1, 4) == "DOOR" then
        return "door"
    elseif string.sub(upper, 1, 6) == "LADDER" then
        return "ladder"
    elseif string.find(upper, "FIRE", 1, true) ~= nil then
        return "campfire"
    elseif string.sub(upper, 1, 8) == "ALCHEMY" then
        return "alchemy"
    elseif string.sub(upper, 1, 5) == "SMITH" or string.find(upper, "ANVIL", 1, true) ~= nil
        or string.find(upper, "FORGE", 1, true) ~= nil
    then
        return "smithing"
    elseif string.sub(upper, 1, 5) == "LEVER" or string.sub(upper, 1, 6) == "SWITCH" then
        return "lever"
    end
    return "generic"
end

--- Normalizes a chest scheme/focus string to CHESTBIG or CHESTSMALL.
function Stations.chest_scheme(scheme: string): string
    local upper = string.upper(scheme or "")
    if string.find(upper, "CHESTBIG", 1, true) ~= nil then
        return "CHESTBIG"
    end
    return "CHESTSMALL"
end

--- Returns the ordered animation clip for entering a station kind, or nil if none.
function Stations.enter_clip(scheme: string): string?
    local kind = Stations.classify(scheme)
    if kind == "bed" then
        return "T_BED_STAND_2_S0"
    elseif kind == "bench" then
        return "T_BENCH_STAND_2_S0"
    elseif kind == "chest" then
        return "T_" .. Stations.chest_scheme(scheme) .. "_STAND_2_S0"
    elseif kind == "alchemy" then
        return "T_ALCHEMY_STAND_2_S0"
    elseif kind == "smithing" then
        return "T_SMITHWEAPON_STAND_2_S0"
    end
    return nil
end

--- Returns the ordered animation clip for leaving a station kind, or nil if none.
function Stations.leave_clip(scheme: string): string?
    local kind = Stations.classify(scheme)
    if kind == "bed" then
        return "T_BED_S0_2_STAND"
    elseif kind == "bench" then
        return "T_BENCH_S0_2_STAND"
    elseif kind == "chest" then
        return "T_" .. Stations.chest_scheme(scheme) .. "_S0_2_STAND"
    elseif kind == "alchemy" then
        return "T_ALCHEMY_S0_2_STAND"
    elseif kind == "smithing" then
        return "T_SMITHWEAPON_S0_2_STAND"
    end
    return nil
end

return Stations

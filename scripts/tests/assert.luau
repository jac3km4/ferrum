--!strict
-- Minimal zero-dependency assertion helpers for the pure Luau unit suite.

local Assert = {}

local function fail(message: string, detail: string?): never
    if detail ~= nil then
        error(string.format("ASSERTION FAILED: %s (%s)", message, detail), 2)
    end
    error("ASSERTION FAILED: " .. message, 2)
end

function Assert.equal(actual: any, expected: any, message: string?)
    if actual ~= expected then
        fail(message or "values differ", string.format("expected %s, got %s", tostring(expected), tostring(actual)))
    end
end

function Assert.near(actual: number, expected: number, tolerance: number?, message: string?)
    local eps = tolerance or 1e-5
    if math.abs(actual - expected) > eps then
        fail(message or "numbers differ", string.format("expected %.6f +/- %.6f, got %.6f", expected, eps, actual))
    end
end

function Assert.truthy(value: any, message: string?)
    if not value then
        fail(message or "expected truthy value")
    end
end

function Assert.falsy(value: any, message: string?)
    if value then
        fail(message or "expected falsy value")
    end
end

function Assert.is_true(value: boolean, message: string?)
    Assert.equal(value, true, message)
end

function Assert.is_false(value: boolean, message: string?)
    Assert.equal(value, false, message)
end

return Assert

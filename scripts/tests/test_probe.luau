--!strict
-- Test-only probe for observing Daedalus external calls without reading gameplay State tables.

export type TestProbe = {
    marks: { number },
}

local probe: TestProbe = { marks = {} }
return probe

--!strict
-- Public mod contract documentation for user `init.luau` scripts.
-- The canonical declarations are generated into `state.d.luau` by ferrum-scripting::typegen.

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

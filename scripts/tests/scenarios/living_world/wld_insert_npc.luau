--!strict

return function(npc_sym: number): ()
    __ferrum_dispatch_external("WLD_INSERTNPC", { npc_sym, "WP_START" })
end

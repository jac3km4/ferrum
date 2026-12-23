--!strict

return function(hero: number, info_sym: number): number
    return __ferrum_dispatch_external("NPC_KNOWSINFO", { hero, info_sym })
end

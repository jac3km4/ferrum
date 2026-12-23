--!strict
-- `AI_*` Daedalus externals: enqueues typed actions into the actor's FIFO `AiQueue`.

local AiQueue = require("@ai/queue")

local AiExternals = {}

local function line_duration(text: string): number
    local _, words = string.gsub(text, "%S+", "")
    return math.clamp(1.2 + words * 0.35, 1.5, 6.0)
end

--- Resolves a `$NAME` speech-variant macro through the speaker's `SVM_<voice>` instance.
local function resolve_svm(speaker: number, raw_name: string): (string?, string?)
    local member = string.match(raw_name, "^%$(.+)$")
    if member == nil then
        return nil, nil
    end
    member = string.upper(member)
    local voice = engine.vm.get_int("gothic", speaker, "voice", 0) or 0
    if voice <= 0 and State.actors ~= nil and State.actors[speaker] ~= nil then
        local rec_voice = State.actors[speaker].voice
        if type(rec_voice) == "number" then
            voice = rec_voice
        end
    end
    if voice <= 0 then
        return nil, nil
    end
    local voice_key = string.format("SVM_%d_%s", voice, member)
    if State.svm_instances == nil then
        State.svm_instances = {}
    end
    local svm_inst = State.svm_instances[voice]
    if svm_inst == nil then
        local class_name = string.format("SVM_%d", voice)
        if engine.vm.find_symbol("gothic", class_name) == nil then
            return nil, voice_key
        end
        svm_inst = engine.vm.instantiate("gothic", class_name)
        if svm_inst ~= nil then
            State.svm_instances[voice] = svm_inst
        end
    end
    if svm_inst == nil then
        return nil, voice_key
    end
    local text = engine.vm.get_string("gothic", svm_inst, member, 0)
    if text ~= nil and text ~= "" then
        return text, voice_key
    end
    return nil, voice_key
end

-- Dialog / Output (with exact `aiOutOrderId` two-NPC barrier)
function AiExternals.AI_PROCESSINFOS(args: { any }): number
    local actor = args[1]
    if type(actor) == "number" then
        AiQueue.begin_dialog()
        AiQueue.enqueue(actor, { kind = "ProcessInfo" })
    end
    return 0
end

function AiExternals.AI_STOPPROCESSINFOS(args: { any }): number
    local actor = args[1]
    local partner = if type(args[2]) == "number" then args[2] else nil
    if partner == nil and State.dialog ~= nil and State.dialog.active then
        if actor == State.dialog.npc then
            partner = State.dialog.hero
        elseif actor == State.dialog.hero then
            partner = State.dialog.npc
        end
    end
    if type(actor) == "number" then
        AiQueue.enqueue_stop_dialog(actor, partner)
    end
    return 0
end

function AiExternals.AI_OUTPUT(args: { any }): number
    local speaker = args[1]
    local target = if type(args[2]) == "number" then args[2] else nil
    local cutscene_name = if type(args[3]) == "string" then args[3] else ""
    if type(speaker) == "number" then
        AiQueue.enqueue_output(speaker, target, cutscene_name, 1.5, "Output")
    end
    return 0
end

function AiExternals.AI_OUTPUTSVM(args: { any }): number
    local speaker = args[1]
    local target = if type(args[2]) == "number" then args[2] else nil
    local svm_name = if type(args[3]) == "string" then args[3] else ""
    if type(speaker) == "number" then
        local text, voice_key = resolve_svm(speaker, svm_name)
        local subtitle = text or voice_key
        if subtitle ~= nil then
            AiQueue.enqueue_output(
                speaker,
                target,
                subtitle,
                line_duration(text or ""),
                "OutputSvm",
                voice_key
            )
        end
    end
    return 0
end

function AiExternals.AI_OUTPUTSVM_OVERLAY(args: { any }): number
    local speaker = args[1]
    local target = if type(args[2]) == "number" then args[2] else nil
    local svm_name = if type(args[3]) == "string" then args[3] else ""
    if type(speaker) == "number" then
        local text, voice_key = resolve_svm(speaker, svm_name)
        local subtitle = text or voice_key
        if subtitle ~= nil then
            AiQueue.enqueue_output(
                speaker,
                target,
                subtitle,
                line_duration(text or ""),
                "OutputSvmOverlay",
                voice_key
            )
        end
    end
    return 0
end

-- Movement
function AiExternals.AI_GOTOWP(args: { any }): number
    local actor = args[1]
    local wp = if type(args[2]) == "string" then args[2] else ""
    if type(actor) == "number" then
        AiQueue.enqueue(actor, { kind = "GoToPoint", str_arg = wp })
    end
    return 0
end

function AiExternals.AI_GOTONPC(args: { any }): number
    local actor = args[1]
    local target = if type(args[2]) == "number" then args[2] else nil
    if type(actor) == "number" then
        AiQueue.enqueue(actor, { kind = "GoToNpc", target = target })
    end
    return 0
end

function AiExternals.AI_GOTOFP(args: { any }): number
    local actor = args[1]
    local fp = if type(args[2]) == "string" then args[2] else ""
    if type(actor) == "number" then
        AiQueue.enqueue(actor, { kind = "GoToNextFp", str_arg = fp })
    end
    return 0
end

function AiExternals.AI_GOTONEXTFP(args: { any }): number
    return AiExternals.AI_GOTOFP(args)
end

function AiExternals.AI_TELEPORT(args: { any }): number
    local actor = args[1]
    local wp = if type(args[2]) == "string" then args[2] else ""
    if type(actor) == "number" then
        AiQueue.enqueue(actor, { kind = "Teleport", str_arg = wp })
    end
    return 0
end

function AiExternals.AI_SETWALKMODE(args: { any }): number
    local actor = args[1]
    local mode = if type(args[2]) == "number" then args[2] else 0
    if type(actor) == "number" then
        AiQueue.enqueue(actor, { kind = "SetWalkMode", num_arg = mode })
    end
    return 0
end

function AiExternals.AI_ALIGNTOWP(args: { any }): number
    local actor = args[1]
    if type(actor) == "number" then
        local wp = if type(args[2]) == "string" then args[2] else ""
        if wp == "" then
            wp = engine.vm.get_string("gothic", actor, "wp", 0) or ""
        end
        if wp == "" and State.actors ~= nil and State.actors[actor] ~= nil then
            local rec_wp = State.actors[actor].waypoint
            if type(rec_wp) == "string" then
                wp = rec_wp
            end
        end
        AiQueue.enqueue(actor, { kind = "AlignToWp", str_arg = wp })
    end
    return 0
end

function AiExternals.AI_ALIGNTOFP(args: { any }): number
    local actor = args[1]
    local fp = if type(args[2]) == "string" then args[2] else ""
    if type(actor) == "number" then
        AiQueue.enqueue(actor, { kind = "AlignToFp", str_arg = fp })
    end
    return 0
end

-- Gaze & Turn
function AiExternals.AI_TURNTONPC(args: { any }): number
    local actor = args[1]
    local target = if type(args[2]) == "number" then args[2] else nil
    if type(actor) == "number" then
        AiQueue.enqueue(actor, { kind = "TurnToNpc", target = target })
    end
    return 0
end

function AiExternals.AI_LOOKAT(args: { any }): number
    local actor = args[1]
    local wp = if type(args[2]) == "string" then args[2] else ""
    if type(actor) == "number" then
        AiQueue.enqueue(actor, { kind = "LookAt", str_arg = wp })
    end
    return 0
end

function AiExternals.AI_LOOKATNPC(args: { any }): number
    local actor = args[1]
    local target = if type(args[2]) == "number" then args[2] else nil
    if type(actor) == "number" then
        AiQueue.enqueue(actor, { kind = "LookAtNpc", target = target })
    end
    return 0
end

function AiExternals.AI_STOPLOOKAT(args: { any }): number
    local actor = args[1]
    if type(actor) == "number" then
        AiQueue.enqueue(actor, { kind = "StopLookAt" })
    end
    return 0
end

function AiExternals.AI_POINTAT(args: { any }): number
    local actor = args[1]
    local wp = if type(args[2]) == "string" then args[2] else ""
    if type(actor) == "number" then
        AiQueue.enqueue(actor, { kind = "PointAt", str_arg = wp })
    end
    return 0
end

function AiExternals.AI_POINTATNPC(args: { any }): number
    local actor = args[1]
    local target = if type(args[2]) == "number" then args[2] else nil
    if type(actor) == "number" then
        AiQueue.enqueue(actor, { kind = "PointAtNpc", target = target })
    end
    return 0
end

function AiExternals.AI_STOPPOINTAT(args: { any }): number
    local actor = args[1]
    if type(actor) == "number" then
        AiQueue.enqueue(actor, { kind = "StopPointAt" })
    end
    return 0
end

-- Posture / Anim
function AiExternals.AI_WAIT(args: { any }): number
    local actor = args[1]
    local secs = if type(args[2]) == "number" then args[2] else 0
    if type(actor) == "number" then
        AiQueue.enqueue(actor, { kind = "Wait", duration = secs, elapsed = 0 })
    end
    return 0
end

function AiExternals.AI_PLAYANI(args: { any }): number
    local actor = args[1]
    local anim = if type(args[2]) == "string" then args[2] else ""
    if type(actor) == "number" then
        AiQueue.enqueue(actor, { kind = "PlayAnim", str_arg = anim })
    end
    return 0
end

function AiExternals.AI_PLAYANIBS(args: { any }): number
    local actor = args[1]
    local anim = if type(args[2]) == "string" then args[2] else ""
    local bs = if type(args[3]) == "number" then args[3] else 0
    if type(actor) == "number" then
        AiQueue.enqueue(actor, { kind = "PlayAnimBs", str_arg = anim, num_arg = bs })
    end
    return 0
end

function AiExternals.AI_STANDUP(args: { any }): number
    local actor = args[1]
    if type(actor) == "number" then
        AiQueue.enqueue(actor, { kind = "StandUp" })
    end
    return 0
end

function AiExternals.AI_STANDUPQUICK(args: { any }): number
    local actor = args[1]
    if type(actor) == "number" then
        AiQueue.enqueue(actor, { kind = "StandUpQuick" })
    end
    return 0
end

-- Combat / Equipment / Items / States
function AiExternals.AI_DRAWWEAPON(args: { any }): number
    local actor = args[1]
    if type(actor) == "number" then
        AiQueue.enqueue(actor, { kind = "DrawWeapon" })
    end
    return 0
end

function AiExternals.AI_REMOVEWEAPON(args: { any }): number
    local actor = args[1]
    if type(actor) == "number" then
        AiQueue.enqueue(actor, { kind = "RemoveWeapon" })
    end
    return 0
end

function AiExternals.AI_EQUIPBESTARMOR(args: { any }): number
    local actor = args[1]
    if type(actor) == "number" then
        AiQueue.enqueue(actor, { kind = "EquipBestArmor" })
    end
    return 0
end

function AiExternals.AI_EQUIPBESTMELEEWEAPON(args: { any }): number
    local actor = args[1]
    if type(actor) == "number" then
        AiQueue.enqueue(actor, { kind = "EquipMelee" })
    end
    return 0
end

function AiExternals.AI_EQUIPBESTRANGEDWEAPON(args: { any }): number
    local actor = args[1]
    if type(actor) == "number" then
        AiQueue.enqueue(actor, { kind = "EquipRange" })
    end
    return 0
end

function AiExternals.AI_USEITEM(args: { any }): number
    local actor = args[1]
    local item_sym = if type(args[2]) == "number" then args[2] else 0
    if type(actor) == "number" then
        AiQueue.enqueue(actor, { kind = "UseItem", num_arg = item_sym })
    end
    return 0
end

function AiExternals.AI_USEITEMTOSTATE(args: { any }): number
    local actor = args[1]
    local item_sym = if type(args[2]) == "number" then args[2] else 0
    if type(actor) == "number" then
        AiQueue.enqueue(actor, { kind = "UseItemToState", num_arg = item_sym })
    end
    return 0
end

function AiExternals.AI_USEMOB(args: { any }): number
    local actor = args[1]
    local mob_scheme = if type(args[2]) == "string" then args[2] else ""
    local state = if type(args[3]) == "number" then args[3] else 0
    if type(actor) == "number" then
        AiQueue.enqueue(actor, { kind = "UseMob", str_arg = mob_scheme, num_arg = state })
    end
    return 0
end

function AiExternals.AI_SETNPCSTOSTATE(args: { any }): number
    local actor = args[1]
    local state_sym = if type(args[2]) == "number" then args[2] else 0
    local radius_cm = if type(args[3]) == "number" then args[3] else 0
    if type(actor) == "number" and state_sym > 0 then
        local radius_m = if radius_cm > 0 then radius_cm * 0.01 else 1000.0
        AiQueue.enqueue(actor, {
            kind = "SetNpcsToState",
            num_arg = state_sym,
            radius = radius_m,
        })
    end
    return 0
end

function AiExternals.AI_STARTSTATE(args: { any }): number
    local actor = args[1]
    local state_fn = if type(args[2]) == "number" then args[2] else 0
    local wp = if type(args[4]) == "string" then args[4] else ""
    if type(actor) == "number" then
        AiQueue.enqueue(actor, {
            kind = "StartState",
            num_arg = state_fn,
            str_arg = wp,
            other_inst = engine.vm.get_global_instance("gothic", "OTHER"),
            victim_inst = engine.vm.get_global_instance("gothic", "VICTIM"),
        })
    end
    return 0
end

function AiExternals.AI_CONTINUEROUTINE(args: { any }): number
    local actor = args[1]
    if type(actor) == "number" then
        AiQueue.enqueue(actor, { kind = "ContinueRoutine" })
    end
    return 0
end

function AiExternals.AI_PRINTSCREEN(args: { any }): number
    local text = if type(args[1]) == "string" then args[1] else ""
    engine.cmd.print(text)
    return 0
end

-- Extended combat / movement / item queue actions
function AiExternals.AI_WAITMS(args: { any }): number
    local actor = args[1]
    local ms = if type(args[2]) == "number" then args[2] else 0
    if type(actor) == "number" then
        AiQueue.enqueue(actor, { kind = "Wait", duration = math.max(0, ms) / 1000.0, elapsed = 0 })
    end
    return 0
end

function AiExternals.AI_ATTACK(args: { any }): number
    local actor = args[1]
    if type(actor) == "number" then
        AiQueue.enqueue(actor, { kind = "Attack" })
    end
    return 0
end

function AiExternals.AI_DODGE(args: { any }): number
    local actor = args[1]
    local direction = if type(args[2]) == "number" then args[2] else 0
    if type(actor) == "number" then
        AiQueue.enqueue(actor, { kind = "Dodge", num_arg = direction })
    end
    return 0
end

function AiExternals.AI_FINISHINGMOVE(args: { any }): number
    local actor = args[1]
    if type(actor) == "number" then
        AiQueue.enqueue(actor, { kind = "FinishingMove" })
    end
    return 0
end

function AiExternals.AI_DRAWWEAPONMELEE(args: { any }): number
    local actor = args[1]
    if type(actor) == "number" then
        AiQueue.enqueue(actor, { kind = "DrawWeaponMelee" })
    end
    return 0
end

function AiExternals.AI_DRAWWEAPONRANGE(args: { any }): number
    local actor = args[1]
    if type(actor) == "number" then
        AiQueue.enqueue(actor, { kind = "DrawWeaponRange" })
    end
    return 0
end

function AiExternals.AI_DRAWSPELL(args: { any }): number
    local actor = args[1]
    if type(actor) == "number" then
        AiQueue.enqueue(actor, { kind = "DrawSpell" })
    end
    return 0
end

function AiExternals.AI_UNEQUIPWEAPONS(args: { any }): number
    local actor = args[1]
    if type(actor) == "number" then
        AiQueue.enqueue(actor, { kind = "UnEquipWeapons" })
    end
    return 0
end

function AiExternals.AI_UNEQUIPARMOR(args: { any }): number
    local actor = args[1]
    if type(actor) == "number" then
        AiQueue.enqueue(actor, { kind = "UnEquipArmor" })
    end
    return 0
end

function AiExternals.AI_GOTOITEM(args: { any }): number
    local actor = args[1]
    local item = if type(args[2]) == "number" then args[2] else nil
    if type(actor) == "number" then
        AiQueue.enqueue(actor, { kind = "GotoItem", target = item })
    end
    return 0
end

function AiExternals.AI_FLEE(args: { any }): number
    local actor = args[1]
    local target = if type(args[2]) == "number" then args[2] else nil
    if type(actor) == "number" then
        AiQueue.enqueue(actor, { kind = "Flee", target = target })
    end
    return 0
end

return AiExternals

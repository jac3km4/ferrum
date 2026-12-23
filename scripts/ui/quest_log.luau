--!strict
-- Quest log topic/status/note projection for the parchment modal panel.

export type QuestEntry = { topic: string, status: string, notes: { string } }

local QuestLog = {}

function QuestLog.entries(): { QuestEntry }
    local out: { QuestEntry } = {}
    if State.quest_log == nil then
        return out
    end
    local topics: { string } = {}
    for topic in pairs(State.quest_log) do
        table.insert(topics, topic)
    end
    table.sort(topics)
    for _, topic in ipairs(topics) do
        local rec = State.quest_log[topic]
        local notes: { string } = {}
        for _, note in ipairs(rec.notes or {}) do
            table.insert(notes, note)
        end
        table.insert(out, {
            topic = topic,
            status = tostring(rec.status or "RUNNING"),
            notes = notes,
        })
    end
    return out
end

function QuestLog.sync()
    local entries = QuestLog.entries()
    local rows = {}
    for _, entry in ipairs(entries) do
        table.insert(rows, {
            label = string.format("%s [%s] - %s", entry.topic, entry.status, table.concat(entry.notes, "; ")),
            style = "normal",
        })
    end
    engine.ui.set_quest_log(entries)
    engine.ui.set_panel("quest_log", {
        title = "QUEST LOG",
        background_key = "LOG_PAPER",
        rows = rows,
    })
end

return QuestLog

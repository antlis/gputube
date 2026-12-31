-- mpv has no "error" property. Keep only the HTTP status and numeric format ID, never signed URLs.
-- A request may fail and recover, so report it only if the file fails too.
local key = "user-data/gputube/stream-error"
local status
local function reset()
    status = nil
    mp.set_property(key, "")
end

mp.enable_messages("warn")
mp.register_event("start-file", reset)
mp.register_event("file-loaded", reset)
mp.register_event("log-message", function(event)
    if event.prefix == "stream" and status == "HTTP error 403" then
        local itag = event.text:match("Failed to open .-[?&]itag=(%d+)")
        if itag and #itag <= 10 then
            status = status .. " (itag " .. itag .. ")"
        end
    elseif event.prefix == "ffmpeg" then
        local code = event.text:match("HTTP error (%d%d%d)")
        if code == "403" or code == "429" then
            status = "HTTP error " .. code
        end
    end
end)
mp.register_event("end-file", function(event)
    if event.reason == "error" and status then
        mp.set_property(key, status)
    end
    status = nil
end)

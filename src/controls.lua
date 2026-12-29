-- Hover controls for gputube's embedded player, drawn by mpv itself (the video is a
-- separate native window, so the app can't draw over it). Moving the pointer over the video
-- shows a bar like YouTube's: a seek line, then play/pause, previous/next, mute + volume and the
-- time on the left, and -10 s/+10 s, subtitles, gear, chapters/transcript, picture-in-picture and
-- fullscreen on the right. It hides after a moment. What only the app can do (previous/next video,
-- subtitles, picture-in-picture, the In this video panel) is passed to it through the
-- user-data/gputube/action property.
-- Clicks elsewhere on the video keep their meaning: one click pauses, a double click toggles
-- fullscreen.
local mp = require 'mp'
local options = require 'mp.options'
local utils = require 'mp.utils'

local opts = { accent = "2F41C8", cc = true, chapters = true, chapterbar = true } -- accent: ASS colour, BBGGRR; cc: the subtitles button; chapters: the In this video button; chapterbar: chapter marks and hover titles on the seek bar
options.read_options(opts, "gputube-controls")

local overlay = mp.create_osd_overlay("ass-events")
local visible = false
local hide_timer
local autoplay = true
local L = {} -- layout of the current frame: named rectangles {x1, y1, x2, y2}

local LEFT = { "play", "prev", "next", "mute", "vol", "time" }
local RIGHT = { "back10", "fwd10" }
if opts.cc then RIGHT[#RIGHT + 1] = "cc" end
RIGHT[#RIGHT + 1] = "settings"
if opts.chapters then RIGHT[#RIGHT + 1] = "chapters" end
RIGHT[#RIGHT + 1] = "pip"
RIGHT[#RIGHT + 1] = "full"
-- What goes first when the video is too narrow for everything.
local DROP = { "back10", "fwd10", "pip", "chapters", "cc", "prev", "time", "vol", "settings" }

local function i(v) return math.floor(v + 0.5) end

-- The pictures of the video for the seek line (see src/backend/storyboard.rs): the app hands over
-- where the converted sheets are in the user-data/gputube/storyboard property.
local sb
local segments = {}
local picture_shown = false
mp.observe_property("user-data/gputube/storyboard", "native", function(_, v)
    sb = nil
    if type(v) == "string" and v ~= "" then sb = utils.parse_json(v) end
end)

-- The frame showing second t: its sheet's file, and where the frame is in the sheet's pixels.
local function frame_at(t)
    if not sb or not sb.interval or sb.interval <= 0 then return nil end
    local per = sb.cols * sb.rows
    local index = math.floor(math.max(0, t) / sb.interval)
    local sheet = math.min(math.floor(index / per), sb.n - 1)
    local on_sheet = per
    if sheet == sb.n - 1 then on_sheet = sb.last_frames end
    local cell = math.min(index - sheet * per, on_sheet - 1)
    if math.floor(index / per) > sb.n - 1 then cell = on_sheet - 1 end
    local raw = sb.sheets and sb.sheets[sheet + 1]
    if type(raw) ~= "table" then return nil end
    return raw, (cell % sb.cols) * sb.w, math.floor(cell / sb.cols) * sb.h
end

-- Chapters for the seek bar and hover label, from mpv's chapter-list (set by the app).
local function read_chapters()
    local list = {}
    local raw = mp.get_property_native("chapter-list")
    if type(raw) ~= "table" then return list end
    for _, c in ipairs(raw) do
        local time = tonumber(c.time)
        local title = tostring(c.title or ""):match("^%s*(.-)%s*$")
        -- Native SABR's EDL streams appear as URL-titled chapters; they are not YouTube chapters.
        if time and time == time and not title:match("^%a[%w+.-]*://") then
            list[#list + 1] = { time = time, title = title }
        end
    end
    for index, c in ipairs(list) do
        if c.title == "" then c.title = string.format("Chapter %d", index) end
    end
    return list
end

local function chapter_title_at(list, t)
    local found
    for _, c in ipairs(list) do
        if c.time <= t and (not found or c.time >= found.time) then found = c end
    end
    return found and found.title or nil
end

-- Fit a title into roughly max_units single-width characters; UTF-8 aware, no font measuring.
local function fit_title(s, max_units)
    local out, units, cut = {}, 0, false
    local pos, n = 1, #s
    while pos <= n do
        local b = s:byte(pos)
        local step, width
        if b < 0x80 then step, width = 1, 1
        elseif b < 0xE0 then step, width = 2, 1.5
        elseif b < 0xF0 then step, width = 3, 2
        else step, width = 4, 2 end
        if units + width > max_units then
            cut = true
            break
        end
        out[#out + 1] = s:sub(pos, pos + step - 1)
        units = units + width
        pos = pos + step
    end
    if cut then
        out[#out + 1] = "..."
        units = units + 2
    end
    return table.concat(out), units
end

-- Keep metadata as plain single-line text: `{` starts an ASS override block and `\N`/`\n`/`\h`
-- are line/space escapes. A zero-width space after a literal backslash stops it forming one.
local ASS_ZWSP = "\226\128\139"
local function escape_ass_text(s)
    s = tostring(s or ""):gsub("%c", " ")
    s = s:gsub("\\", "\\" .. ASS_ZWSP)
    return (s:gsub("{", "\\{"))
end

-- SponsorBlock segments in normalized [0, 1] seek-bar coordinates, longest first so shorter
-- segments paint on top (the app sends all categories; see src/backend/sponsorblock.rs).
local function visible_segment_spans(list, dur)
    local out = {}
    if not dur or dur ~= dur or dur <= 0 then return out end
    for _, s in ipairs(list) do
        local start, stop = tonumber(s.start), tonumber(s.stop)
        if start and stop and start == start and stop == stop and stop >= start and start <= dur and stop >= 0 then
            local len = math.max(0, stop - start)
            local a = math.max(0, math.min(1, math.max(0, start) / dur))
            local b = math.max(a, math.min(1, math.max(0, stop) / dur))
            if b - a < 0.004 then
                b = math.min(1, a + 0.004)
                a = math.max(0, b - 0.004)
            end
            if b > a then
                out[#out + 1] = { a = a, b = b, len = len, name = s.name or "Segment", ass = s.ass or "AAAAAA" }
            end
        end
    end
    table.sort(out, function(x, y) return x.len > y.len end)
    return out
end

-- Distinct segment categories covering `frac` (shortest/most specific first).
local function hovered_segment_labels(spans, frac)
    local out = {}
    for i = #spans, 1, -1 do
        local s = spans[i]
        if frac >= s.a and frac <= s.b then
            local seen = false
            for _, o in ipairs(out) do
                if o.name == s.name then seen = true break end
            end
            if not seen then out[#out + 1] = s end
        end
    end
    return out
end

local function remove_picture()
    if picture_shown then
        picture_shown = false
        mp.command_native({ name = "overlay-remove", id = 0 })
    end
end

local viewport_height

local function layout()
    local w, h = mp.get_osd_size()
    if not w or w < 120 or h < 120 then return false end
    local u = math.max(1, h / 540)
    -- A 1080p texture can be displayed in a much smaller pane. Target a
    -- 38 logical pixel button, capped on tiny pictures to leave video visible.
    if viewport_height and viewport_height > 0 then
        u = math.max(u, math.min(h / 300, w / 240, h * 38 / (46 * viewport_height)))
    end
    local bar, m = i(46 * u), i(12 * u)
    local ty = h - bar
    local size = function(name)
        if name == "vol" then return i(96 * u) end
        if name == "time" then return i(138 * u) end
        return bar
    end
    local present = {}
    for _, n in ipairs(LEFT) do present[n] = true end
    for _, n in ipairs(RIGHT) do present[n] = true end
    local function total()
        local t = 0
        for n in pairs(present) do t = t + size(n) end
        return t
    end
    local d = 1
    while total() > w - 2 * m and d <= #DROP do
        present[DROP[d]] = nil
        d = d + 1
    end
    L = { w = w, h = h, u = u, bar = bar, m = m, ty = ty }
    L.panel = { 0, ty - i(26 * u), w, h }
    L.seek = { m, ty - i(18 * u), w - m, ty + i(2 * u) }
    local x = m
    for _, n in ipairs(LEFT) do
        if present[n] then
            L[n] = { x, ty, x + size(n), h }
            x = x + size(n)
        end
    end
    x = w - m
    for k = #RIGHT, 1, -1 do
        local n = RIGHT[k]
        if present[n] then
            L[n] = { x - size(n), ty, x, h }
            x = x - size(n)
        end
    end
    -- Top-right autoplay switch (shown with the bar, like YouTube's).
    local aw, ah = math.min(i(132 * u), w - 2 * m), i(30 * u)
    local ax2, ay1 = w - m, m
    L.autoplay = { ax2 - aw, ay1, ax2, ay1 + ah }
    return true
end

local function inside(r, x, y) return r and x >= r[1] and x <= r[3] and y >= r[2] and y <= r[4] end

-- Filled polygon from a flat list of points.
local function poly(color, alpha, pts)
    local d = { "m", i(pts[1]), i(pts[2]) }
    for k = 3, #pts, 2 do
        d[#d + 1] = "l"
        d[#d + 1] = i(pts[k])
        d[#d + 1] = i(pts[k + 1])
    end
    return string.format("{\\an7\\pos(0,0)\\bord0\\shad0\\1c&H%s&\\1a&H%02X&\\p1}%s{\\p0}", color, alpha, table.concat(d, " "))
end

local function rect(color, alpha, x1, y1, x2, y2)
    return poly(color, alpha, { x1, y1, x2, y1, x2, y2, x1, y2 })
end

-- A gear with a centre hole: eight broad teeth around a round body. The hole is a second
-- contour with the opposite winding (libass fills it out).
local function cog(color, alpha, cx, cy, s)
    local teeth, r_out, r_root, r_hole = 8, s * 0.46, s * 0.30, s * 0.115
    local pts = {}
    local function at(a, r)
        pts[#pts + 1] = cx + math.cos(a) * r
        pts[#pts + 1] = cy + math.sin(a) * r
    end
    local pitch = 2 * math.pi / teeth
    for k = 0, teeth - 1 do
        local a = k * pitch
        at(a - pitch * 0.29, r_root)
        at(a - pitch * 0.18, r_out)
        at(a + pitch * 0.18, r_out)
        at(a + pitch * 0.29, r_root)
        at(a + pitch * 0.50, r_root)
    end
    local d = { "m", i(pts[1]), i(pts[2]) }
    for k = 3, #pts, 2 do
        d[#d + 1] = "l"
        d[#d + 1] = i(pts[k])
        d[#d + 1] = i(pts[k + 1])
    end
    local n = 20
    d[#d + 1] = "m"
    d[#d + 1] = i(cx + r_hole)
    d[#d + 1] = i(cy)
    for k = 1, n do
        local a = -k / n * 2 * math.pi
        d[#d + 1] = "l"
        d[#d + 1] = i(cx + math.cos(a) * r_hole)
        d[#d + 1] = i(cy + math.sin(a) * r_hole)
    end
    return string.format("{\\an7\\pos(0,0)\\bord0\\shad0\\1c&H%s&\\1a&H%02X&\\p1}%s{\\p0}", color, alpha, table.concat(d, " "))
end

local function clock(sec)
    sec = math.max(0, math.floor(sec or 0))
    local h, m, s = math.floor(sec / 3600), math.floor(sec % 3600 / 60), sec % 60
    if h > 0 then return string.format("%d:%02d:%02d", h, m, s) end
    return string.format("%d:%02d", m, s)
end

local function center(r) return (r[1] + r[3]) / 2, (r[2] + r[4]) / 2 end

local function render()
    if not visible or not layout() then return end
    local u, bar, m, ty, w, h = L.u, L.bar, L.m, L.ty, L.w, L.h
    local paused = mp.get_property_bool("pause")
    local pos = mp.get_property_number("time-pos") or 0
    local dur = mp.get_property_number("duration") or 0
    local vol = mp.get_property_number("volume") or 100
    local muted = mp.get_property_bool("mute")
    local chapters = opts.chapterbar and read_chapters() or {}
    local spans = visible_segment_spans(segments, dur)
    local white, grey = "FFFFFF", "A0A0A0"
    local s = bar * 0.5
    local out = {}
    local function add(str) out[#out + 1] = str end

    -- shade behind the controls, darker towards the bottom
    add(rect("000000", 0xC0, 0, L.panel[2], w, ty + i(bar * 0.4)))
    add(rect("000000", 0x90, 0, ty + i(bar * 0.4), w, h))

    -- seek line
    local sy1, sy2 = ty - i(8 * u), ty - i(5 * u)
    add(rect(grey, 0x70, m, sy1, w - m, sy2))
    if dur > 0 then
        local x = m + (w - 2 * m) * math.min(1, pos / dur)
        add(rect(opts.accent, 0x00, m, sy1, x, sy2))
        for _, s in ipairs(spans) do
            local x1 = m + (w - 2 * m) * s.a
            local x2 = m + (w - 2 * m) * s.b
            add(rect(s.ass, 0x4D, x1, sy1 - i(u), x2, sy2 + i(u)))
        end
        for _, c in ipairs(chapters) do
            if c.time > 0 and c.time < dur then
                local tx = m + (w - 2 * m) * (c.time / dur)
                add(rect("000000", 0x60, tx - i(u), sy1 - i(2 * u), tx + i(u), sy2 + i(2 * u)))
            end
        end
        add(rect(opts.accent, 0x00, x - i(3 * u), sy1 - i(2 * u), x + i(3 * u), sy2 + i(2 * u)))
    end

    -- pointing at the seek line: the time there, and the picture of the video at that moment
    local mx, my = mp.get_mouse_pos()
    if dur > 0 and inside(L.seek, mx, my) then
        local t = math.max(0, math.min(1, (mx - m) / (w - 2 * m))) * dur
        local raw, fx, fy = frame_at(t)
        local pw, ph = 0, 0
        if raw then pw, ph = sb.w, sb.h end
        local chapter = chapter_title_at(chapters, t)
        local title, title_units = nil, 0
        if chapter then title, title_units = fit_title(chapter, 26) end
        local label_lines = {}
        local covering = hovered_segment_labels(spans, t / dur)
        for index, s in ipairs(covering) do
            if index <= 3 then
                local text, units = fit_title(s.name, 22)
                label_lines[#label_lines + 1] = { text = text, units = units, ass = s.ass }
            elseif index == 4 then
                label_lines[#label_lines + 1] = { text = string.format("+%d more", #covering - 3), units = 6 }
            end
        end
        local line_h, pad, time_h = i(17 * u), i(4 * u), i(18 * u)
        local lw, lh = i(54 * u), i(22 * u)
        local detailed = title ~= nil or #label_lines > 0
        if detailed then
            local max_units = title_units
            for _, line in ipairs(label_lines) do
                max_units = math.max(max_units, line.units + (line.ass and 2.2 or 0))
            end
            lw = math.min(w - 2 * m, i(math.max(54, max_units * 7.5 + 18) * u))
            lh = pad * 2 + (title and line_h or 0) + #label_lines * line_h + time_h
        end
        local half = math.max(pw, lw) / 2 + i(6 * u)
        local hx = math.max(half, math.min(w - half, mx))
        local ly2 = sy1 - i(10 * u) -- the label's bottom
        local ly1 = ly2 - lh
        add(rect("000000", 0x60, hx - lw / 2, ly1, hx + lw / 2, ly2))
        if detailed then
            local y = ly1 + pad
            if title then
                add(string.format("{\\an5\\pos(%d,%d)\\bord0\\shad0\\fs%d\\1c&H%s&}%s", i(hx), i(y + line_h / 2), i(14 * u), white, escape_ass_text(title)))
                y = y + line_h
            end
            for _, line in ipairs(label_lines) do
                if line.ass then
                    local text_w = line.units * 7.5 * u
                    local sw, gap = i(7 * u), i(4 * u)
                    local left = hx - (sw + gap + text_w) / 2
                    local top = i(y + (line_h - i(7 * u)) / 2)
                    add(rect(line.ass, 0x00, left, top, left + sw, top + sw))
                    add(string.format("{\\an5\\pos(%d,%d)\\bord0\\shad0\\fs%d\\1c&H%s&}%s", i(left + sw + gap + text_w / 2), i(y + line_h / 2), i(13 * u), white, escape_ass_text(line.text)))
                else
                    add(string.format("{\\an5\\pos(%d,%d)\\bord0\\shad0\\fs%d\\1c&H%s&}%s", i(hx), i(y + line_h / 2), i(12 * u), grey, escape_ass_text(line.text)))
                end
                y = y + line_h
            end
            add(string.format("{\\an5\\pos(%d,%d)\\bord0\\shad0\\fs%d\\1c&H%s&}%s", i(hx), i(y + time_h / 2), i(13 * u), grey, clock(t)))
        else
            add(string.format("{\\an5\\pos(%d,%d)\\bord0\\shad0\\fs%d\\1c&H%s&}%s", i(hx), i((ly1 + ly2) / 2), i(15 * u), white, clock(t)))
        end
        if raw then
            local ix, iy = i(hx - pw / 2), i(ly1 - ph - i(4 * u))
            picture_shown = true
            mp.command_native({ name = "overlay-add", id = 0, x = ix, y = iy, file = raw.file, offset = (fy * raw.w + fx) * 4,
                fmt = "bgra", w = pw, h = ph, stride = raw.w * 4 })
        else
            remove_picture()
        end
    else
        remove_picture()
    end

    local cx, cy
    if L.play then
        cx, cy = center(L.play)
        if paused then
            add(poly(white, 0, { cx - s * 0.3, cy - s * 0.45, cx - s * 0.3, cy + s * 0.45, cx + s * 0.45, cy }))
        else
            add(rect(white, 0, cx - s * 0.32, cy - s * 0.42, cx - s * 0.08, cy + s * 0.42))
            add(rect(white, 0, cx + s * 0.08, cy - s * 0.42, cx + s * 0.32, cy + s * 0.42))
        end
    end
    if L.prev then
        cx, cy = center(L.prev)
        add(rect(white, 0, cx - s * 0.4, cy - s * 0.4, cx - s * 0.3, cy + s * 0.4))
        add(poly(white, 0, { cx + s * 0.4, cy - s * 0.4, cx + s * 0.4, cy + s * 0.4, cx - s * 0.25, cy }))
    end
    if L.next then
        cx, cy = center(L.next)
        add(poly(white, 0, { cx - s * 0.4, cy - s * 0.4, cx - s * 0.4, cy + s * 0.4, cx + s * 0.25, cy }))
        add(rect(white, 0, cx + s * 0.3, cy - s * 0.4, cx + s * 0.4, cy + s * 0.4))
    end

    -- speaker (with a cross when muted), then the volume slider
    if L.mute then
        cx, cy = center(L.mute)
        add(poly(white, 0, { cx - s * 0.45, cy - s * 0.18, cx - s * 0.22, cy - s * 0.18, cx + s * 0.06, cy - s * 0.45,
            cx + s * 0.06, cy + s * 0.45, cx - s * 0.22, cy + s * 0.18, cx - s * 0.45, cy + s * 0.18 }))
        if muted or vol <= 0 then
            local t = s * 0.06
            add(poly(white, 0, { cx + s * 0.18 - t, cy - s * 0.2, cx + s * 0.18 + t, cy - s * 0.2 - t, cx + s * 0.5 + t, cy + s * 0.2,
                cx + s * 0.5 - t, cy + s * 0.2 + t }))
            add(poly(white, 0, { cx + s * 0.5 - t, cy - s * 0.2 - t, cx + s * 0.5 + t, cy - s * 0.2, cx + s * 0.18 + t, cy + s * 0.2 + t,
                cx + s * 0.18 - t, cy + s * 0.2 }))
        else
            add(rect(white, 0, cx + s * 0.18, cy - s * 0.16, cx + s * 0.24, cy + s * 0.16))
            add(rect(white, 0, cx + s * 0.32, cy - s * 0.3, cx + s * 0.38, cy + s * 0.3))
        end
    end
    if L.vol then
        local vx1, vx2 = L.vol[1] + i(10 * u), L.vol[3] - i(10 * u)
        local vy = (L.vol[2] + L.vol[4]) / 2
        add(rect(grey, 0x70, vx1, vy - i(2 * u), vx2, vy + i(2 * u)))
        local fill = vx1 + (vx2 - vx1) * (muted and 0 or math.min(100, vol)) / 100
        add(rect(white, 0, vx1, vy - i(2 * u), fill, vy + i(2 * u)))
        add(rect(white, 0, fill - i(3 * u), vy - i(6 * u), fill + i(3 * u), vy + i(6 * u)))
    end
    if L.time then
        local _, ty2 = center(L.time)
        add(string.format("{\\an4\\pos(%d,%d)\\bord0\\shad1\\fs%d\\1c&H%s&}%s / %s", L.time[1] + i(6 * u), i(ty2), i(17 * u), white, clock(pos), clock(dur)))
    end
    if L.autoplay then
        local r = L.autoplay
        local cy = (r[2] + r[4]) / 2
        add(rect("000000", 0xA0, r[1], r[2], r[3], r[4]))
        local sw, sh = i(34 * u), i(18 * u)
        local sx2 = r[3] - i(8 * u)
        local sx1 = sx2 - sw
        if autoplay then
            add(rect(opts.accent, 0x00, sx1, i(cy - sh / 2), sx2, i(cy + sh / 2)))
        else
            add(rect(grey, 0x90, sx1, i(cy - sh / 2), sx2, i(cy + sh / 2)))
        end
        local kn = i(12 * u)
        local kx = autoplay and (sx2 - kn - i(3 * u)) or (sx1 + i(3 * u))
        add(rect(white, 0, kx, i(cy - kn / 2), kx + kn, i(cy + kn / 2)))
        add(string.format("{\\an4\\pos(%d,%d)\\bord0\\shad0\\fs%d\\1c&H%s&}Autoplay", r[1] + i(9 * u), i(cy), i(16 * u), white))
    end

    -- right side: -10 s, +10 s, subtitles, gear, In this video, picture-in-picture, fullscreen
    if L.back10 then
        cx, cy = center(L.back10)
        add(poly(white, 0, { cx + s * 0.05, cy - s * 0.38, cx + s * 0.05, cy + s * 0.38, cx - s * 0.4, cy }))
        add(poly(white, 0, { cx + s * 0.5, cy - s * 0.38, cx + s * 0.5, cy + s * 0.38, cx + s * 0.05, cy }))
    end
    if L.fwd10 then
        cx, cy = center(L.fwd10)
        add(poly(white, 0, { cx - s * 0.5, cy - s * 0.38, cx - s * 0.5, cy + s * 0.38, cx - s * 0.05, cy }))
        add(poly(white, 0, { cx - s * 0.05, cy - s * 0.38, cx - s * 0.05, cy + s * 0.38, cx + s * 0.4, cy }))
    end
    if L.cc then
        -- A "CC" box: filled while subtitles show, an outline while they don't.
        cx, cy = center(L.cc)
        local sid = mp.get_property("sid")
        local on = sid ~= nil and sid ~= "no" and mp.get_property_bool("sub-visibility")
        local a, b, t = s * 0.52, s * 0.36, s * 0.07
        if on then
            add(rect(white, 0, cx - a, cy - b, cx + a, cy + b))
        else
            add(rect(white, 0, cx - a, cy - b, cx + a, cy - b + t))
            add(rect(white, 0, cx - a, cy + b - t, cx + a, cy + b))
            add(rect(white, 0, cx - a, cy - b, cx - a + t, cy + b))
            add(rect(white, 0, cx + a - t, cy - b, cx + a, cy + b))
        end
        add(string.format("{\\an5\\pos(%d,%d)\\bord0\\shad0\\b1\\fs%d\\1c&H%s&}CC", i(cx), i(cy), i(15 * u), on and "000000" or white))
    end
    if L.settings then
        cx, cy = center(L.settings)
        add(cog(white, 0, cx, cy, s))
    end
    if L.chapters then
        -- A short list: three bullets with their lines.
        cx, cy = center(L.chapters)
        local a, t, gap = s * 0.5, s * 0.09, s * 0.11
        for k = -1, 1 do
            local y = cy + k * s * 0.28
            add(rect(white, 0, cx - a, y - t, cx - a + 2 * t, y + t))
            add(rect(white, 0, cx - a + 2 * t + gap, y - t, cx + a, y + t))
        end
    end
    if L.pip then
        cx, cy = center(L.pip)
        local a, b, t = s * 0.5, s * 0.36, s * 0.07
        add(rect(white, 0, cx - a, cy - b, cx + a, cy - b + t))
        add(rect(white, 0, cx - a, cy + b - t, cx + a, cy + b))
        add(rect(white, 0, cx - a, cy - b, cx - a + t, cy + b))
        add(rect(white, 0, cx + a - t, cy - b, cx + a, cy + b))
        add(rect(white, 0, cx + a * 0.05, cy + b * 0.05, cx + a - t * 2, cy + b - t * 2))
    end
    if L.full then
        cx, cy = center(L.full)
        local a, len, t = s * 0.42, s * 0.28, s * 0.09
        for _, d in ipairs({ { -1, -1 }, { 1, -1 }, { -1, 1 }, { 1, 1 } }) do
            local px, py = cx + d[1] * a, cy + d[2] * a
            add(rect(white, 0, math.min(px, px - d[1] * len), math.min(py, py - d[2] * t), math.max(px, px - d[1] * len), math.max(py, py - d[2] * t)))
            add(rect(white, 0, math.min(px, px - d[1] * t), math.min(py, py - d[2] * len), math.max(px, px - d[1] * t), math.max(py, py - d[2] * len)))
        end
    end

    overlay.res_x, overlay.res_y = w, h
    overlay.data = table.concat(out, "\n")
    overlay:update()
end

-- The app owns the accent colour; update it live without restarting mpv.
mp.observe_property("user-data/gputube/accent", "native", function(_, v)
    if type(v) == "string" and v ~= "" then opts.accent = v end
    if visible then render() end
end)

-- The app owns the autoplay setting and mirrors it here so the switch never needs a reload.
mp.observe_property("user-data/gputube/autoplay", "native", function(_, v)
    if v ~= nil then
        autoplay = v == true or v == "yes" or v == "true" or v == 1 or v == "1"
    end
    if visible then render() end
end)

mp.register_script_message("gputube-viewport", function(height)
    viewport_height = tonumber(height)
    if visible then render() end
end)

local function hide()
    visible = false
    overlay:remove()
    remove_picture()
end

local function show()
    visible = true
    render()
    if hide_timer then hide_timer:kill() end
    local x, y = mp.get_mouse_pos()
    -- stays while the pointer is on the bar itself
    if layout() and not (inside(L.panel, x, y) or inside(L.autoplay, x, y)) then
        hide_timer = mp.add_timeout(2.5, hide)
    end
end

mp.observe_property("mouse-pos", "native", function(_, p)
    if p and p.hover then
        show()
    elseif visible then
        if hide_timer then hide_timer:kill() end
        hide_timer = mp.add_timeout(0.4, hide)
    end
end)

-- The app's menus hide the video's input region while they are open, so the pointer never enters
-- the player after they close; show the bar once more when the app says a menu is gone.
mp.observe_property("user-data/gputube/show-controls", "native", function(_, v)
    if v then show() end
end)

for _, name in ipairs({ "pause", "volume", "mute", "fullscreen", "duration", "sid", "sub-visibility" }) do
    mp.observe_property(name, nil, function() if visible then render() end end)
end
mp.add_periodic_timer(0.25, function() if visible then render() end end)
mp.observe_property("chapter-list", "native", function() if visible then render() end end)
mp.observe_property("user-data/gputube/segments", "native", function(_, v)
    segments = {}
    if type(v) == "string" and v ~= "" then
        local parsed = utils.parse_json(v)
        if type(parsed) == "table" then
            for _, s in ipairs(parsed) do
                if type(s) == "table" then
                    local start, stop = tonumber(s.start), tonumber(s["end"])
                    if start and stop and start == start and stop == stop and stop >= start then
                        local ass = tostring(s.ass or "AAAAAA")
                        if not ass:match("^%x%x%x%x%x%x$") then ass = "AAAAAA" end
                        segments[#segments + 1] = { start = start, stop = stop, name = tostring(s.name or "Segment"), ass = ass }
                    end
                end
            end
        end
    end
    if visible then render() end
end)

-- A seek fetches the new range before the picture moves, and playback waits when the cache runs
-- dry: say so over the video, or a frozen frame with no OSD (osd-level=0) looks stuck. Shown
-- after a moment, so the seeks that finish at once don't flash it.
local status = mp.create_osd_overlay("ass-events")
local status_shown, status_timer, status_phase = false, nil, 0

local function status_clear()
    if status_shown then
        status_shown = false
        status:remove()
    end
end

local function status_draw()
    local w, h = mp.get_osd_size()
    if not w or w == 0 then return end
    local u = math.max(1, h / 540)
    local cx, cy = w / 2, h / 2
    local radius, dot = 22 * u, 4 * u
    local out = {}
    for k = 0, 7 do
        local a = k / 8 * 2 * math.pi - math.pi / 2
        local px, py = cx + math.cos(a) * radius, cy + math.sin(a) * radius
        local alpha = math.floor(((k - status_phase) % 8) * 30)
        local pts = {}
        for j = 0, 11 do
            local aa = j / 12 * 2 * math.pi
            pts[#pts + 1] = px + math.cos(aa) * dot
            pts[#pts + 1] = py + math.sin(aa) * dot
        end
        out[#out + 1] = poly("FFFFFF", alpha, pts)
    end
    status.res_x, status.res_y = w, h
    status.data = table.concat(out, "\n")
    status:update()
end

local function status_show()
    if not (mp.get_property_bool("seeking") or mp.get_property_bool("paused-for-cache")) then return end
    local w, h = mp.get_osd_size()
    if not w or w == 0 then return end
    status_shown = true
    status_phase = 0
    status_draw()
end

local function status_update()
    if status_timer then status_timer:kill() end
    status_timer = nil
    if mp.get_property_bool("seeking") or mp.get_property_bool("paused-for-cache") then
        status_timer = mp.add_timeout(0.3, status_show)
    else
        status_clear()
    end
end

mp.add_periodic_timer(0.1, function()
    if status_shown then
        status_phase = (status_phase + 1) % 8
        status_draw()
    end
end)
for _, name in ipairs({ "seeking", "paused-for-cache" }) do
    mp.observe_property(name, "bool", status_update)
end

local function on_bar(x, y)
    return visible and layout() and (inside(L.panel, x, y) or inside(L.autoplay, x, y))
end
local function ask_app(what) mp.set_property("user-data/gputube/action", what) end

mp.add_forced_key_binding("MBTN_LEFT", "gputube-click", function()
    local x, y = mp.get_mouse_pos()
    if not on_bar(x, y) then
        mp.commandv("cycle", "pause")
    elseif inside(L.play, x, y) then
        mp.commandv("cycle", "pause")
    elseif inside(L.prev, x, y) then
        ask_app("prev")
    elseif inside(L.next, x, y) then
        ask_app("next")
    elseif inside(L.autoplay, x, y) then
        ask_app("autoplay")
    elseif inside(L.mute, x, y) then
        mp.commandv("cycle", "mute")
    elseif inside(L.vol, x, y) then
        local vx1, vx2 = L.vol[1] + i(10 * L.u), L.vol[3] - i(10 * L.u)
        mp.set_property_native("mute", false)
        mp.set_property_number("volume", math.max(0, math.min(100, (x - vx1) / (vx2 - vx1) * 100)))
    elseif inside(L.back10, x, y) then
        mp.commandv("seek", -10)
    elseif inside(L.fwd10, x, y) then
        mp.commandv("seek", 10)
    elseif inside(L.cc, x, y) then
        ask_app("subtitles")
    elseif inside(L.settings, x, y) then
        ask_app(string.format("gear %d %d", x, y))
    elseif inside(L.chapters, x, y) then
        ask_app("chapters")
    elseif inside(L.pip, x, y) then
        ask_app("pip")
    elseif inside(L.full, x, y) then
        mp.commandv("cycle", "fullscreen")
    elseif inside(L.seek, x, y) then
        mp.commandv("seek", math.max(0, math.min(100, (x - L.m) / (L.w - 2 * L.m) * 100)), "absolute-percent+exact")
    end
    if visible then show() end
end)

-- Right click: the app opens its video menu where the pointer is (x y in this window's pixels).
mp.add_forced_key_binding("MBTN_RIGHT", "gputube-menu", function()
  local x, y = mp.get_mouse_pos()
  ask_app(string.format("menu %d %d", x, y))
end)

mp.add_forced_key_binding("MBTN_LEFT_DBL", "gputube-dblclick", function()
    local x, y = mp.get_mouse_pos()
    if not on_bar(x, y) then mp.commandv("cycle", "fullscreen") end
end)

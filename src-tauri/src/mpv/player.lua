-- Bundled with Fred TV and loaded into mpv with --script.
-- Gives the on-screen buttons plain-language behaviour:
--   * audio button: can never leave playback without audio
--   * subtitle button: a list with a clearly labelled "Off"
--   * menu button: a short menu instead of mpv's raw command lists
--   * playlist buttons: a list of titles, never of stream addresses
-- Two default inputs are replaced with weak bindings, which a user's own
-- input.conf still overrides: right click on the picture (our menu instead of
-- mpv's raw context menu) and # (next real audio track, never "no audio").

local has_input, input = pcall(require, "mp.input")
local can_select = has_input and input.select ~= nil

local CODEC_NAMES = {
    h264 = "H.264", hevc = "H.265 (HEVC)", mpeg2video = "MPEG-2", mpeg4 = "MPEG-4",
    av1 = "AV1", vp9 = "VP9", aac = "AAC", ac3 = "Dolby Digital",
    eac3 = "Dolby Digital Plus", mp2 = "MP2", mp3 = "MP3", opus = "Opus",
    dts = "DTS", truehd = "Dolby TrueHD", flac = "FLAC", vorbis = "Vorbis",
}

-- Lets tests (and the curious) see which action ran last.
local function note(action)
    mp.set_property("user-data/open-tv-player/last-action", action)
end

local function tracks_of(kind)
    local tracks = {}
    for _, track in ipairs(mp.get_property_native("track-list") or {}) do
        if track.type == kind then
            tracks[#tracks + 1] = track
        end
    end
    return tracks
end

local function describe(track)
    local parts = {}
    if track.lang then parts[#parts + 1] = track.lang end
    if track.title then parts[#parts + 1] = track.title end
    if track.codec then parts[#parts + 1] = track.codec end
    if track["demux-channel-count"] then
        parts[#parts + 1] = track["demux-channel-count"] .. "ch"
    end
    if #parts == 0 then parts[1] = "track " .. track.id end
    return table.concat(parts, " ")
end

-- Subtitle formats mean nothing to a viewer; language and title do.
local function describe_subtitles(track)
    local parts = {}
    if track.lang then parts[#parts + 1] = track.lang end
    if track.title then parts[#parts + 1] = track.title end
    if #parts == 0 then parts[1] = "Subtitles " .. track.id end
    return table.concat(parts, " ")
end

local function selected_index(tracks)
    for index, track in ipairs(tracks) do
        if track.selected then return index end
    end
    return 0
end

local function mark(is_current, label)
    return (is_current and "● " or "○ ") .. label
end

---------------------------------------------------------------- audio

local function use_audio(track, note)
    mp.set_property_native("aid", track.id)
    mp.osd_message("Audio: " .. describe(track) .. (note or ""))
end

-- Steps to the next or previous real track; "no audio" is never a stop.
local function cycle_audio(step)
    note("cycle-audio")
    local tracks = tracks_of("audio")
    if #tracks == 0 then
        mp.osd_message("No audio track")
    elseif #tracks == 1 then
        use_audio(tracks[1], " (only track)")
    else
        local current = selected_index(tracks)
        use_audio(tracks[current == 0 and 1 or (current - 1 + step) % #tracks + 1])
    end
end

local function select_audio()
    note("select-audio")
    local tracks = tracks_of("audio")
    if #tracks < 2 or not can_select then
        cycle_audio(1)
        note("select-audio")
        return
    end
    local current = selected_index(tracks)
    local items = {}
    for index, track in ipairs(tracks) do
        items[index] = mark(index == current, describe(track))
    end
    input.select({
        prompt = "Audio track:",
        items = items,
        default_item = current > 0 and current or 1,
        submit = function(index)
            if tracks[index] then use_audio(tracks[index]) end
        end,
    })
end

------------------------------------------------------------ subtitles

local function select_subtitles()
    note("select-subtitles")
    local tracks = tracks_of("sub")
    if #tracks == 0 then
        mp.osd_message("This stream has no subtitles")
        return
    end
    if not can_select then
        mp.command("cycle sub")
        return
    end
    local current = selected_index(tracks)
    local items = { mark(current == 0, "Off (no subtitles)") }
    for index, track in ipairs(tracks) do
        items[index + 1] = mark(index == current, describe_subtitles(track))
    end
    input.select({
        prompt = "Subtitles:",
        items = items,
        default_item = current + 1,
        submit = function(index)
            if index == 1 then
                mp.set_property_native("sid", false)
                mp.osd_message("Subtitles: off")
            elseif tracks[index - 1] then
                mp.set_property_native("sid", tracks[index - 1].id)
                mp.osd_message("Subtitles: " .. describe_subtitles(tracks[index - 1]))
            end
        end,
    })
end

-------------------------------------------------------- picture shape

local SHAPES = {
    { label = "Fit (original shape)", aspect = "no", panscan = 0 },
    { label = "Wide 16:9", aspect = "16:9", panscan = 0, ratio = 16 / 9 },
    { label = "Classic 4:3", aspect = "4:3", panscan = 0, ratio = 4 / 3 },
    { label = "Fill the window (crops the edges)", aspect = "no", panscan = 1 },
}

local function current_shape()
    if (mp.get_property_number("panscan") or 0) >= 0.99 then return 4 end
    local override = tonumber(mp.get_property("video-aspect-override") or "")
    for index, shape in ipairs(SHAPES) do
        if shape.ratio and override and math.abs(override - shape.ratio) < 0.01 then
            return index
        end
    end
    return 1
end

local function use_shape(index)
    local shape = SHAPES[index]
    if not shape then return end
    mp.set_property("video-aspect-override", shape.aspect)
    mp.set_property_number("panscan", shape.panscan)
    mp.osd_message("Picture: " .. shape.label)
end

local function select_shape()
    note("picture-shape")
    if not can_select then
        use_shape(current_shape() % #SHAPES + 1)
        return
    end
    local current = current_shape()
    local items = {}
    for index, shape in ipairs(SHAPES) do
        items[index] = mark(index == current, shape.label)
    end
    input.select({
        prompt = "Picture shape:",
        items = items,
        default_item = current,
        submit = use_shape,
    })
end

----------------------------------------------------------------- cards

-- A card is a read-only panel: a title and rows of "label   text".
-- Any key or click closes it.
local card = mp.create_osd_overlay("ass-events")
local card_timer = nil
local CARD_KEYS = {
    "ESC", "ENTER", "SPACE", "BS", "UP", "DOWN", "LEFT", "RIGHT", "TAB",
    "MBTN_LEFT", "MBTN_RIGHT", "ANY_UNICODE",
}

local function ass_text(text)
    return (tostring(text):gsub("\\", "/"):gsub("[{}]", ""):gsub("\n", " "))
end

local function hide_card()
    card:remove()
    if card_timer then
        card_timer:kill()
        card_timer = nil
    end
    for index in ipairs(CARD_KEYS) do
        mp.remove_key_binding("open-tv-card-" .. index)
    end
end

local function show_card(title, rows)
    hide_card()
    local dims = mp.get_property_native("osd-dimensions") or {}
    local res_y = 720
    local res_x = res_y * ((dims.w and dims.h and dims.h > 0) and dims.w / dims.h or 16 / 9)
    local size, line, pad = 26, 34, 28
    local label_width = 0
    for _, row in ipairs(rows) do
        label_width = math.max(label_width, #row[1])
    end
    local text_x = pad + label_width * size * 0.58 + 24
    local longest = #title
    for _, row in ipairs(rows) do
        longest = math.max(longest, #row[2])
    end
    local width = math.min(res_x - 40, text_x + longest * size * 0.5 + pad)
    width = math.max(width, 420)
    local height = pad * 2 + line * (#rows + 2.6)
    local left, top = (res_x - width) / 2, (res_y - height) / 2

    local labels, texts = {}, {}
    for index, row in ipairs(rows) do
        labels[index] = ass_text(row[1])
        texts[index] = ass_text(row[2])
    end
    local style = string.format("{\\bord0\\shad0\\fs%d\\1c&HFFFFFF&\\1a&H00&}", size)
    local function at(x, y) return string.format("{\\an7\\pos(%d,%d)}", x, y) end
    card.res_x, card.res_y = res_x, res_y
    card.data = table.concat({
        -- panel
        string.format("%s{\\bord0\\shad0\\1c&H101010&\\1a&H28&\\p1}m 0 0 l %d 0 %d %d 0 %d{\\p0}",
            at(left, top), width, width, height, height),
        at(left + pad, top + pad) .. style .. "{\\b1}" .. ass_text(title) .. "{\\b0}",
        at(left + pad, top + pad + line * 1.5) .. style .. "{\\1c&H9FD8FF&}" .. table.concat(labels, "\\N"),
        at(left + text_x, top + pad + line * 1.5) .. style .. table.concat(texts, "\\N"),
        at(left + pad, top + height - pad - line * 0.8) .. style
            .. "{\\fs20\\1a&H60&}Press any key to close",
    }, "\n")
    card:update()
    for index, key in ipairs(CARD_KEYS) do
        mp.add_forced_key_binding(key, "open-tv-card-" .. index, hide_card)
    end
    card_timer = mp.add_timeout(30, hide_card)
end

local function show_shortcuts()
    note("shortcuts")
    local rows = {
        { "Space", "Pause or play" },
        { "F", "Full screen on or off (or double-click the picture)" },
        { "Esc", "Leave full screen" },
        { "M", "Mute or unmute" },
        { "9 and 0", "Volume down and up (or the mouse wheel)" },
    }
    local duration = mp.get_property_number("duration")
    if duration and duration > 0 and mp.get_property_native("seekable") then
        rows[#rows + 1] = { "Left and Right", "Jump back or forward 5 seconds" }
        rows[#rows + 1] = { "Down and Up", "Jump back or forward 1 minute" }
    end
    if #tracks_of("audio") > 1 then
        rows[#rows + 1] = { "#", "Next audio track" }
    end
    if #tracks_of("sub") > 0 then
        rows[#rows + 1] = { "J", "Next subtitles (cycles through off)" }
    end
    rows[#rows + 1] = { "Q", "Close the player" }
    show_card("Keyboard shortcuts", rows)
end

local function codec_name(codec)
    if not codec then return nil end
    return CODEC_NAMES[codec] or codec:upper()
end

local function join(parts)
    local present = {}
    for _, part in ipairs(parts) do
        if part and part ~= "" then present[#present + 1] = part end
    end
    return table.concat(present, ", ")
end

local function show_stream_details()
    note("stream-details")
    local rows = {}
    local title = mp.get_property("media-title")
    if title and title ~= "" then rows[#rows + 1] = { "Playing", title } end

    local width = mp.get_property_number("video-params/w") or mp.get_property_number("width")
    local height = mp.get_property_number("video-params/h") or mp.get_property_number("height")
    local fps = mp.get_property_number("container-fps")
    local video = join({
        width and height and string.format("%d × %d", width, height),
        fps and fps > 0 and string.format("%s frames per second", tostring(math.floor(fps * 100 + 0.5) / 100)),
        codec_name(mp.get_property("video-format")),
    })
    rows[#rows + 1] = { "Picture", video ~= "" and video or "none" }

    local audio = "none (use Audio track in the menu)"
    if mp.get_property_native("aid") then
        local channels = mp.get_property_number("audio-params/channel-count")
        local rate = mp.get_property_number("audio-params/samplerate")
        local described = join({
            codec_name(mp.get_property("audio-codec-name")),
            channels and (channels == 1 and "mono" or channels == 2 and "stereo" or channels .. " channels"),
            rate and string.format("%g kHz", rate / 1000),
        })
        if described ~= "" then audio = described end
    end
    rows[#rows + 1] = { "Sound", audio }

    local bitrate = (mp.get_property_number("video-bitrate") or 0)
        + (mp.get_property_number("audio-bitrate") or 0)
    if bitrate > 0 then
        rows[#rows + 1] = { "Data rate", string.format("%.1f Mbit/s", bitrate / 1e6) }
    end
    local hwdec = mp.get_property("hwdec-current")
    if hwdec then
        rows[#rows + 1] = { "Decoding", hwdec ~= "no" and "hardware" or "software" }
    end
    local buffered = mp.get_property_number("demuxer-cache-duration")
    if buffered then
        local seconds = math.floor(buffered + 0.5)
        rows[#rows + 1] = { "Buffered", seconds == 1 and "1 second" or seconds .. " seconds" }
    end
    show_card("Stream details", rows)
end

-------------------------------------------------------------- playlist

-- Entries are named by title only. Their addresses are never shown: a
-- stream address can contain the account's user name and password.
local function select_playlist()
    note("select-playlist")
    local playlist = mp.get_property_native("playlist") or {}
    if #playlist < 2 then
        mp.osd_message("Nothing else is queued")
        return
    end
    local items, current = {}, 1
    for index, entry in ipairs(playlist) do
        if entry.current or entry.playing then current = index end
        local title = entry.title and entry.title ~= "" and entry.title or ("Item " .. index)
        items[index] = mark(entry.current or entry.playing, index .. " of " .. #playlist .. "  " .. title)
    end
    if not can_select then
        mp.osd_message("Playing " .. current .. " of " .. #playlist)
        return
    end
    input.select({
        prompt = "Up next:",
        items = items,
        default_item = current,
        submit = function(index)
            if index ~= current and playlist[index] then
                mp.set_property_number("playlist-pos", index - 1)
            end
        end,
    })
end

------------------------------------------------------------------ menu

local MENU = {
    { "Audio track", select_audio },
    { "Subtitles", select_subtitles },
    { "Picture shape", select_shape },
    { "Keyboard shortcuts", show_shortcuts },
    { "Stream details", show_stream_details },
}

local function open_menu()
    note("menu")
    if not can_select then
        show_shortcuts()
        return
    end
    local items = {}
    for index, entry in ipairs(MENU) do
        items[index] = entry[1]
    end
    input.select({
        prompt = "Menu:",
        items = items,
        submit = function(index)
            local entry = MENU[index]
            -- let this list close before the entry opens its own
            if entry then mp.add_timeout(0.05, entry[2]) end
        end,
    })
end

mp.add_key_binding(nil, "select-audio", select_audio)
mp.add_key_binding(nil, "next-audio", function() cycle_audio(1) end)
mp.add_key_binding(nil, "previous-audio", function() cycle_audio(-1) end)
mp.add_key_binding(nil, "select-subtitles", select_subtitles)
mp.add_key_binding(nil, "picture-shape", select_shape)
mp.add_key_binding(nil, "shortcuts", show_shortcuts)
mp.add_key_binding(nil, "stream-details", show_stream_details)
mp.add_key_binding(nil, "select-playlist", select_playlist)
mp.add_key_binding(nil, "menu", open_menu)

-- Weak bindings: they replace mpv's built-in defaults for these inputs, and
-- anything the user binds in their own input.conf replaces them in turn.
mp.add_key_binding("MBTN_RIGHT", "picture-menu", open_menu)
mp.add_key_binding("SHARP", "next-audio-key", function() cycle_audio(1) end)

local logpath = os.getenv('FORGE_OPEN_EDITOR_LOG') or 'forge-open-editor.log'
local show_mode = tonumber(os.getenv('FORGE_OPEN_EDITOR_SHOW_MODE') or '3')

local function log(s)
  local f = io.open(logpath, 'a')
  if f then
    f:write(s .. '\n')
    f:close()
  end
end

if reaper.CountTracks(0) == 0 then
  reaper.InsertTrackAtIndex(0, true)
end

local tr = reaper.GetTrack(0, 0)
local idx = reaper.TrackFX_AddByName(tr, 'VST3:Forge', false, -1000)
log('add VST3:Forge=' .. tostring(idx))

if idx >= 0 then
  reaper.TrackFX_Show(tr, idx, show_mode)
  log('open=' .. tostring(reaper.TrackFX_GetOpen(tr, idx)))
end

local frames = 0
local function loop()
  frames = frames + 1
  if frames == 30 and idx >= 0 then
    log('ready frames=' .. tostring(frames) ..
      ' open=' .. tostring(reaper.TrackFX_GetOpen(tr, idx)))
  end
  if frames < 120 then
    reaper.defer(loop)
  else
    log('done')
    reaper.Main_OnCommand(40004, 0)
  end
end
reaper.defer(loop)

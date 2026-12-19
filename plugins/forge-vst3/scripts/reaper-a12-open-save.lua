local logpath = os.getenv('FORGE_A12_OPEN_SAVE_LOG') or 'forge-a12-open-save.log'
local saveas = os.getenv('FORGE_A12_OPEN_SAVE_PROJECT') or 'forge-a12-open-save.RPP'

local function log(s)
  local f = io.open(logpath, 'a')
  if f then
    f:write(s .. '\n')
    f:close()
  end
end

for track_index = 0, reaper.CountTracks(0) - 1 do
  local track = reaper.GetTrack(0, track_index)
  if track then
    for fx_index = 0, reaper.TrackFX_GetCount(track) - 1 do
      local _, fxname = reaper.TrackFX_GetFXName(track, fx_index, '')
      if string.find(fxname, 'Forge', 1, true) then
        for param_index = 0, 6 do
          local value = reaper.TrackFX_GetParam(track, fx_index, param_index)
          log('readback track=' .. tostring(track_index + 1) ..
            ' fx=' .. tostring(fx_index) ..
            ' param' .. tostring(param_index) .. '=' ..
            string.format('%.17g', value))
        end
      end
    end
  end
end

reaper.Main_SaveProjectEx(0, saveas, 0)
log('saved')
reaper.defer(function()
  reaper.Main_OnCommand(40004, 0)
end)

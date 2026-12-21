local logpath = os.getenv('FORGE_BROWSER_REOPEN_LOG') or 'forge-browser-reopen.log'
local finishtoken = os.getenv('FORGE_BROWSER_REOPEN_FINISH') or 'forge-browser-reopen-finish'

local function log(s)
  local f = io.open(logpath, 'a')
  if f then
    f:write(s .. '\n')
    f:close()
  end
end

local function exists(path)
  local f = io.open(path, 'r')
  if f then
    f:close()
    return true
  end
  return false
end

tr1 = reaper.GetTrack(0, 0)
tr2 = reaper.GetTrack(0, 1)
fx1 = tr1 and reaper.TrackFX_GetCount(tr1) > 0 and 0 or -1
fx2 = tr2 and reaper.TrackFX_GetCount(tr2) > 0 and 0 or -1
log('reopeninstances=' .. tostring(fx1) .. ',' .. tostring(fx2))
if fx1 >= 0 and fx2 >= 0 then
  reaper.TrackFX_Show(tr1, fx1, 3)
  log('reopeneditoropen=' .. tostring(reaper.TrackFX_GetOpen(tr1, fx1)))
  for lane = 0, 1 do
    local track = lane == 0 and tr1 or tr2
    local fx = lane == 0 and fx1 or fx2
    for index = 0, 6 do
      log('reopen_state frame=0 lane=' .. tostring(lane + 1) ..
        ' param' .. tostring(index) .. '=' ..
        string.format('%.17g', reaper.TrackFX_GetParam(track, fx, index)))
    end
    log('reopen_state frame=0 lane=' .. tostring(lane + 1) ..
      ' param13=' .. string.format('%.17g', reaper.TrackFX_GetParam(track, fx, 13)))
  end
end
log('reopencomplete frame=0')

local function loop()
  if exists(finishtoken) then
    log('reopendone')
    reaper.Main_OnCommand(40004, 0)
  else
    reaper.defer(loop)
  end
end
reaper.defer(loop)

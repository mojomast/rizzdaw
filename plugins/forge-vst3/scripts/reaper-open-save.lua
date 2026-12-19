local logpath = os.getenv('FORGE_OPEN_SAVE_LOG') or 'forge-open-save.log'
local saveas = os.getenv('FORGE_OPEN_SAVE_PROJECT') or 'forge-open-save.RPP'
local recover_program = tonumber(os.getenv('FORGE_RECOVER_PROGRAM') or '')

local function log(s)
  local f = io.open(logpath, 'a')
  if f then
    f:write(s .. '\n')
    f:close()
  end
end

local tr = reaper.GetTrack(0, 0)
if tr then
  local envelope = reaper.GetFXEnvelope(tr, 0, 13, false)
  log('programenvelope=' .. tostring(envelope ~= nil))
  if envelope then
    log('envpoints=' .. tostring(reaper.CountEnvelopePoints(envelope)))
  end
  local value, minval, maxval = reaper.TrackFX_GetParam(tr, 0, 13)
  log('initialparam13 value=' .. tostring(value) ..
    ' min=' .. tostring(minval) .. ' max=' .. tostring(maxval))
  if recover_program then
    log('setparam13=' .. tostring(reaper.TrackFX_SetParam(tr, 0, 13, recover_program)) ..
      ' value=' .. tostring(recover_program))
    local recovered, rmin, rmax = reaper.TrackFX_GetParam(tr, 0, 13)
    log('recoveredparam13 value=' .. tostring(recovered) ..
      ' min=' .. tostring(rmin) .. ' max=' .. tostring(rmax))
  end
end

reaper.Main_SaveProjectEx(0, saveas, 0)
log('saved')

local function quitloop()
  reaper.Main_OnCommand(40004, 0)
end
reaper.defer(quitloop)

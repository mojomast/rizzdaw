local logpath = os.getenv('FORGE_BROWSER_LOG') or 'forge-browser.log'
local finalproject = os.getenv('FORGE_BROWSER_PROJECT') or 'forge-browser-final.RPP'
local renderdir = os.getenv('FORGE_BROWSER_RENDER_DIR') or '.'
local renderpattern = os.getenv('FORGE_BROWSER_RENDER_PATTERN') or 'forge-browser-final'
local automationtoken = os.getenv('FORGE_BROWSER_AUTOMATION_READY') or 'forge-browser-automation-ready'
local savetoken = os.getenv('FORGE_BROWSER_SAVE_READY') or 'forge-browser-save-ready'
local reopentoken = os.getenv('FORGE_BROWSER_REOPEN_READY') or 'forge-browser-reopen-ready'
local finishtoken = os.getenv('FORGE_BROWSER_FINISH_READY') or 'forge-browser-finish-ready'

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

local function param(track, fx, index)
  return reaper.TrackFX_GetParam(track, fx, index)
end

local function scan_instances()
  tr1 = reaper.GetTrack(0, 0)
  tr2 = reaper.GetTrack(0, 1)
  fx1 = tr1 and reaper.TrackFX_GetCount(tr1) > 0 and 0 or -1
  fx2 = tr2 and reaper.TrackFX_GetCount(tr2) > 0 and 0 or -1
end

local function log_state(prefix, frame)
  for lane = 0, 1 do
    local track = lane == 0 and tr1 or tr2
    local fx = lane == 0 and fx1 or fx2
    if track and fx and fx >= 0 then
      for index = 0, 6 do
        log(prefix .. ' frame=' .. tostring(frame) ..
          ' lane=' .. tostring(lane + 1) ..
          ' param' .. tostring(index) .. '=' ..
          string.format('%.17g', param(track, fx, index)))
      end
      log(prefix .. ' frame=' .. tostring(frame) ..
        ' lane=' .. tostring(lane + 1) ..
        ' param13=' .. string.format('%.17g', param(track, fx, 13)))
    end
  end
end

log('appversion=' .. tostring(reaper.GetAppVersion()))
while reaper.CountTracks(0) < 2 do
  reaper.InsertTrackAtIndex(reaper.CountTracks(0), true)
end
tr1 = reaper.GetTrack(0, 0)
tr2 = reaper.GetTrack(0, 1)
reaper.GetSetMediaTrackInfo_String(tr1, 'P_NAME', 'Forge browser journey', true)
reaper.GetSetMediaTrackInfo_String(tr2, 'P_NAME', 'Forge browser independent modified', true)
reaper.SetCurrentBPM(0, 120, false)
reaper.SetEditCurPos(0, false, false)
fx1 = reaper.TrackFX_AddByName(tr1, 'VST3:Forge', false, -1000)
fx2 = reaper.TrackFX_AddByName(tr2, 'VST3:Forge', false, -1000)
log('add instance1=' .. tostring(fx1) .. ' instance2=' .. tostring(fx2))

if fx1 >= 0 and fx2 >= 0 then
  local item1 = reaper.CreateNewMIDIItemInProj(tr1, 0, 3.0, false)
  local take1 = reaper.GetActiveTake(item1)
  reaper.MIDI_InsertNote(take1, false, false, 0, 2880, 0, 60, 100, false)
  local item2 = reaper.CreateNewMIDIItemInProj(tr2, 0, 3.0, false)
  local take2 = reaper.GetActiveTake(item2)
  reaper.MIDI_InsertNote(take2, false, false, 0, 2880, 0, 64, 96, false)

  reaper.GetSetProjectInfo(0, 'RENDER_SETTINGS', 0, true)
  reaper.GetSetProjectInfo(0, 'RENDER_BOUNDSFLAG', 0, true)
  reaper.GetSetProjectInfo(0, 'RENDER_STARTPOS', 0, true)
  reaper.GetSetProjectInfo(0, 'RENDER_ENDPOS', 3, true)
  reaper.GetSetProjectInfo(0, 'RENDER_SRATE', 48000, true)
  reaper.GetSetProjectInfo(0, 'RENDER_CHANNELS', 2, true)
  reaper.GetSetProjectInfo(0, 'RENDER_TAILFLAG', 0, true)
  reaper.GetSetProjectInfo_String(0, 'RENDER_FILE', renderdir, true)
  reaper.GetSetProjectInfo_String(0, 'RENDER_PATTERN', renderpattern, true)

  reaper.TrackFX_SetParamNormalized(tr2, fx2, 13, 1.0 / 127.0)
  log('instance2_program_requested value=' .. string.format('%.17g', 1.0 / 127.0))
  reaper.TrackFX_Show(tr1, fx1, 3)
  log('initialopen=' .. tostring(reaper.TrackFX_GetOpen(tr1, fx1)))
end

local frames = 0
local automation_written = false
local final_saved = false
local reopen_requested = false
local reopen_frame = nil
local reopen_logged = false
local function loop()
  frames = frames + 1
  if fx1 >= 0 and fx2 >= 0 and frames % 5 == 0 then
    for lane = 0, 1 do
      local track = lane == 0 and tr1 or tr2
      local fx = lane == 0 and fx1 or fx2
      for index = 0, 6 do
        log('sample frame=' .. tostring(frames) ..
          ' lane=' .. tostring(lane + 1) ..
          ' index=' .. tostring(index) ..
          ' value=' .. string.format('%.17g', param(track, fx, index)))
      end
      log('sample frame=' .. tostring(frames) ..
        ' lane=' .. tostring(lane + 1) ..
        ' index=13 value=' .. string.format('%.17g', param(track, fx, 13)))
    end
  end

  if frames == 30 and fx1 >= 0 then
    reaper.TrackFX_SetParamNormalized(tr2, fx2, 2, 0.66)
    reaper.TrackFX_SetParamNormalized(tr2, fx2, 5, 0.71)
    log('instance2_modified_written frame=' .. tostring(frames))
    log('ready frame=' .. tostring(frames) ..
      ' open=' .. tostring(reaper.TrackFX_GetOpen(tr1, fx1)))
    log_state('ready_state', frames)
  end

  if not automation_written and exists(automationtoken) then
    automation_written = true
    reaper.TrackFX_SetParamNormalized(tr1, fx1, 5, 0.73)
    log('automationwritten frame=' .. tostring(frames) ..
      ' lane=1 param5=' .. string.format('%.17g', param(tr1, fx1, 5)))
    log_state('automation_state', frames)
  end

  if automation_written and not final_saved and exists(savetoken) then
    final_saved = true
    reaper.Main_SaveProjectEx(0, finalproject, 0)
    log('finalsaved frame=' .. tostring(frames))
    log_state('final_state', frames)
  end

  if final_saved and not reopen_requested and exists(reopentoken) then
    reopen_requested = true
    reopen_frame = frames
    reaper.Main_openProject(finalproject)
    log('reopenrequested frame=' .. tostring(frames))
  end

  if reopen_requested and not reopen_logged and frames >= reopen_frame + 25 then
    scan_instances()
    if tr1 and tr2 and fx1 >= 0 and fx2 >= 0 then
      reopen_logged = true
      reaper.TrackFX_Show(tr1, fx1, 3)
      log('reopeneditoropen=' .. tostring(reaper.TrackFX_GetOpen(tr1, fx1)))
      log_state('reopen_state', frames)
      log('reopencomplete frame=' .. tostring(frames))
    end
  end

  if exists(finishtoken) then
    log('done')
    reaper.Main_OnCommand(40004, 0)
  elseif frames < 1800 then
    reaper.defer(loop)
  else
    log('timeout')
    reaper.Main_OnCommand(40004, 0)
  end
end
reaper.defer(loop)

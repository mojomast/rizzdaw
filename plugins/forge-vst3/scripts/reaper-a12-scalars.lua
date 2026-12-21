local logpath = os.getenv('FORGE_A12_LOG') or 'forge-a12-scalars.log'
local inputproject = os.getenv('FORGE_A12_INPUT_PROJECT') or 'forge-a12-input.RPP'
local finalproject = os.getenv('FORGE_A12_FINAL_PROJECT') or 'forge-a12-final.RPP'
local renderdir = os.getenv('FORGE_A12_RENDER_DIR') or '.'
local renderpattern = os.getenv('FORGE_A12_RENDER_PATTERN') or 'forge-a12-input'
local inputtoken = os.getenv('FORGE_A12_INPUT_READY') or 'forge-a12-input-ready'
local finaltoken = os.getenv('FORGE_A12_FINAL_READY') or 'forge-a12-final-ready'
local contentiontoken = os.getenv('FORGE_A12_CONTENTION_READY') or 'forge-a12-contention-ready'
local postreleasetoken = os.getenv('FORGE_A12_POST_RELEASE') or 'forge-a12-post-release'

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

local function log_state(prefix, frame)
  for lane = 0, 1 do
    local track = lane == 0 and tr1 or tr2
    local fx = lane == 0 and fx1 or fx2
    if track and fx >= 0 then
      for index = 0, 6 do
        log(prefix .. ' frame=' .. tostring(frame) ..
          ' lane=' .. tostring(lane + 1) ..
          ' param' .. tostring(index) .. '=' ..
          string.format('%.17g', param(track, fx, index)))
      end
    end
  end
end

log('appversion=' .. tostring(reaper.GetAppVersion()))

while reaper.CountTracks(0) < 2 do
  reaper.InsertTrackAtIndex(reaper.CountTracks(0), true)
end

tr1 = reaper.GetTrack(0, 0)
tr2 = reaper.GetTrack(0, 1)
reaper.GetSetMediaTrackInfo_String(tr1, 'P_NAME', 'Forge A1.2 input instance', true)
reaper.GetSetMediaTrackInfo_String(tr2, 'P_NAME', 'Forge A1.2 independent instance', true)
reaper.SetCurrentBPM(0, 120, false)
reaper.SetEditCurPos(0, false, false)

fx1 = reaper.TrackFX_AddByName(tr1, 'VST3:Forge', false, -1000)
fx2 = reaper.TrackFX_AddByName(tr2, 'VST3:Forge', false, -1000)
log('add instance1=' .. tostring(fx1) .. ' instance2=' .. tostring(fx2))

if fx1 >= 0 and fx2 >= 0 then
  local item1 = reaper.CreateNewMIDIItemInProj(tr1, 0, 12.25, false)
  local take1 = reaper.GetActiveTake(item1)
  log('insertnote1=' .. tostring(
    reaper.MIDI_InsertNote(take1, false, false, 0, 24000, 0, 60, 100, false)))
  local item2 = reaper.CreateNewMIDIItemInProj(tr2, 0.25, 12.5, false)
  local take2 = reaper.GetActiveTake(item2)
  log('insertnote2=' .. tostring(
    reaper.MIDI_InsertNote(take2, false, false, 0, 24000, 0, 64, 96, false)))

  reaper.GetSetProjectInfo(0, 'RENDER_SETTINGS', 0, true)
  reaper.GetSetProjectInfo(0, 'RENDER_BOUNDSFLAG', 0, true)
  reaper.GetSetProjectInfo(0, 'RENDER_STARTPOS', 0, true)
  reaper.GetSetProjectInfo(0, 'RENDER_ENDPOS', 12.5, true)
  reaper.GetSetProjectInfo(0, 'RENDER_SRATE', 48000, true)
  reaper.GetSetProjectInfo(0, 'RENDER_CHANNELS', 2, true)
  reaper.GetSetProjectInfo(0, 'RENDER_TAILFLAG', 0, true)
  reaper.GetSetProjectInfo_String(0, 'RENDER_FILE', renderdir, true)
  reaper.GetSetProjectInfo_String(0, 'RENDER_PATTERN', renderpattern, true)

  reaper.TrackFX_Show(tr1, fx1, 3)
  log('initialopen=' .. tostring(reaper.TrackFX_GetOpen(tr1, fx1)))
end

local frames = 0
local last_values = {}
local input_saved = false
local contention_started = false
local postrelease_logged = false
local final_saved = false
local final_frame = nil
local contention_end_position = nil
local function loop()
  frames = frames + 1
  if fx1 >= 0 and fx2 >= 0 and frames % 5 == 0 then
    for lane = 0, 1 do
      local track = lane == 0 and tr1 or tr2
      local fx = lane == 0 and fx1 or fx2
      for index = 0, 6 do
        local value = param(track, fx, index)
        local key = lane * 16 + index
        if last_values[key] == nil or math.abs(value - last_values[key]) > 1e-9 then
          log('param frame=' .. tostring(frames) ..
            ' lane=' .. tostring(lane + 1) ..
            ' index=' .. tostring(index) ..
            ' value=' .. string.format('%.17g', value))
          last_values[key] = value
        end
      end
    end
  end

  if frames == 30 and fx1 >= 0 then
    log('ready frame=' .. tostring(frames) ..
      ' open=' .. tostring(reaper.TrackFX_GetOpen(tr1, fx1)))
    log_state('ready_state', frames)
  elseif frames == 60 then
    reaper.SetEditCurPos(0, false, false)
    reaper.Main_OnCommand(1007, 0)
    log('playback_started state=' .. tostring(reaper.GetPlayState()) ..
      ' position=' .. string.format('%.6f', reaper.GetPlayPosition()))
  elseif frames == 80 and fx1 >= 0 then
    reaper.TrackFX_Show(tr1, fx1, 2)
    log('editor_closed_during_playback open=' .. tostring(reaper.TrackFX_GetOpen(tr1, fx1)) ..
      ' playstate=' .. tostring(reaper.GetPlayState()))
  elseif frames == 110 and fx1 >= 0 then
    reaper.TrackFX_Show(tr1, fx1, 3)
    log('editor_reopened_during_playback open=' .. tostring(reaper.TrackFX_GetOpen(tr1, fx1)) ..
      ' playstate=' .. tostring(reaper.GetPlayState()) ..
      ' position=' .. string.format('%.6f', reaper.GetPlayPosition()))
  end

  if not input_saved and exists(inputtoken) then
    input_saved = true
    reaper.Main_SaveProjectEx(0, inputproject, 0)
    log('inputonlysaved frame=' .. tostring(frames))
    log_state('inputonly_state', frames)
  end

  if input_saved and not contention_started and exists(contentiontoken) then
    local value = param(tr1, fx1, 2)
    contention_started = true
    local prior_automode = reaper.GetMediaTrackInfo_Value(tr1, 'I_AUTOMODE')
    reaper.SetMediaTrackInfo_Value(tr1, 'I_AUTOMODE', 1)
    log('automode before=' .. tostring(prior_automode) ..
      ' after=' .. tostring(reaper.GetMediaTrackInfo_Value(tr1, 'I_AUTOMODE')))
    contention_envelope = reaper.GetFXEnvelope(tr1, fx1, 2, true)
    log('contentionenvelope=' .. tostring(contention_envelope ~= nil))
    if contention_envelope then
      local position = reaper.GetPlayPosition()
      contention_end_position = position + 0.25
      reaper.InsertEnvelopePoint(contention_envelope, position, value, 0, 0, false, true)
      reaper.InsertEnvelopePoint(contention_envelope, contention_end_position, 0.4, 0, 0, false, true)
      reaper.Envelope_SortPoints(contention_envelope)
      log('automationoverwrite frame=' .. tostring(frames) ..
        ' position=' .. string.format('%.6f', position) ..
        ' start=' .. string.format('%.17g', value) ..
        ' end=0.4')
    end
    -- REAPER does not let this direct write override the open editor gesture
    -- merely because a future envelope point exists. It is still the concurrent
    -- host-write request exercised here; the envelope then preserves that host
    -- value after release.
    reaper.TrackFX_SetParamNormalized(tr1, fx1, 2, 0.4)
    log('directtakeover frame=' .. tostring(frames) ..
      ' value=' .. string.format('%.17g', param(tr1, fx1, 2)))
    log('hostoverwrite frame=' .. tostring(frames) ..
      ' value=' .. string.format('%.17g', param(tr1, fx1, 2)) ..
      ' playstate=' .. tostring(reaper.GetPlayState()))
  end

  if contention_started and not postrelease_logged and exists(postreleasetoken) then
    postrelease_logged = true
    log('postrelease frame=' .. tostring(frames))
    log_state('postrelease_state', frames)
    log('postrelease_complete frame=' .. tostring(frames))
  end

  if contention_started and not final_saved and exists(finaltoken) then
    final_saved = true
    final_frame = frames
    local final_position = reaper.GetPlayPosition()
    local recall_position = final_position
    if contention_end_position ~= nil and recall_position < contention_end_position + 0.02 then
      recall_position = contention_end_position + 0.02
    end
    reaper.Main_OnCommand(1016, 0)
    reaper.SetEditCurPos(recall_position, false, false)
    reaper.Main_SaveProjectEx(0, finalproject, 0)
    log('finalsaved frame=' .. tostring(frames) ..
      ' recallposition=' .. string.format('%.6f', recall_position))
    log_state('final_state', frames)
  end

  if final_saved and final_frame and frames >= final_frame + 20 then
    log('done')
    reaper.Main_OnCommand(40004, 0)
  elseif frames < 1500 then
    reaper.defer(loop)
  else
    log('timeout')
    reaper.Main_OnCommand(40004, 0)
  end
end
reaper.defer(loop)

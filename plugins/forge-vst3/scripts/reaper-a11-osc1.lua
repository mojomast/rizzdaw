local logpath = os.getenv('FORGE_A11_LOG') or 'forge-a11-osc1.log'
local projectpath = os.getenv('FORGE_A11_PROJECT') or 'forge-a11-osc1.RPP'
local renderdir = os.getenv('FORGE_A11_RENDER_DIR') or '.'
local renderpattern = os.getenv('FORGE_A11_RENDER_PATTERN') or 'forge-a11-input'

local function log(s)
  local f = io.open(logpath, 'a')
  if f then
    f:write(s .. '\n')
    f:close()
  end
end

local function param2()
  local value = reaper.TrackFX_GetParam(tr, idx, 2)
  return value
end

log('appversion=' .. tostring(reaper.GetAppVersion()))

if reaper.CountTracks(0) == 0 then
  reaper.InsertTrackAtIndex(0, true)
end

tr = reaper.GetTrack(0, 0)
reaper.GetSetMediaTrackInfo_String(tr, 'P_NAME', 'Forge A1.1 osc1.pos', true)
reaper.SetCurrentBPM(0, 120, false)
reaper.SetEditCurPos(0, false, false)

idx = reaper.TrackFX_AddByName(tr, 'VST3:Forge', false, -1000)
log('add VST3:Forge=' .. tostring(idx))

if idx >= 0 then
  local _, fxname = reaper.TrackFX_GetFXName(tr, idx, '')
  log('fxname=' .. tostring(fxname))
  reaper.CreateNewMIDIItemInProj(tr, 0, 0.25, false)
  local item = reaper.CreateNewMIDIItemInProj(tr, 1.25, 2.25, false)
  local take = reaper.GetActiveTake(item)
  log('insertnote=' .. tostring(
    reaper.MIDI_InsertNote(take, false, false, 0, 960, 0, 60, 100, false)))

  reaper.GetSetProjectInfo(0, 'RENDER_SETTINGS', 0, true)
  reaper.GetSetProjectInfo(0, 'RENDER_BOUNDSFLAG', 0, true)
  reaper.GetSetProjectInfo(0, 'RENDER_STARTPOS', 0, true)
  reaper.GetSetProjectInfo(0, 'RENDER_ENDPOS', 3, true)
  reaper.GetSetProjectInfo(0, 'RENDER_SRATE', 48000, true)
  reaper.GetSetProjectInfo(0, 'RENDER_CHANNELS', 2, true)
  reaper.GetSetProjectInfo(0, 'RENDER_TAILFLAG', 0, true)
  reaper.GetSetProjectInfo_String(0, 'RENDER_FILE', renderdir, true)
  reaper.GetSetProjectInfo_String(0, 'RENDER_PATTERN', renderpattern, true)

  reaper.TrackFX_Show(tr, idx, 3)
  log('initialopen=' .. tostring(reaper.TrackFX_GetOpen(tr, idx)))
end

local frames = 0
local last_value = nil
local function loop()
  frames = frames + 1
  if idx >= 0 and frames % 5 == 0 then
    local value = param2()
    if last_value == nil or math.abs(value - last_value) > 1e-9 then
      log('param2 frame=' .. tostring(frames) .. ' value=' .. string.format('%.17g', value))
      last_value = value
    end
  end
  if frames == 30 and idx >= 0 then
    log('ready frame=' .. tostring(frames) ..
      ' open=' .. tostring(reaper.TrackFX_GetOpen(tr, idx)) ..
      ' param2=' .. string.format('%.17g', param2()))
  elseif frames == 60 then
    reaper.SetEditCurPos(0, false, false)
    reaper.Main_OnCommand(1007, 0)
    log('playback_started state=' .. tostring(reaper.GetPlayState()) ..
      ' position=' .. string.format('%.6f', reaper.GetPlayPosition()))
  elseif frames == 80 and idx >= 0 then
    reaper.TrackFX_Show(tr, idx, 2)
    log('editor_closed_during_playback open=' .. tostring(reaper.TrackFX_GetOpen(tr, idx)) ..
      ' playstate=' .. tostring(reaper.GetPlayState()))
  elseif frames == 110 and idx >= 0 then
    reaper.TrackFX_Show(tr, idx, 3)
    log('editor_reopened_during_playback open=' .. tostring(reaper.TrackFX_GetOpen(tr, idx)) ..
      ' playstate=' .. tostring(reaper.GetPlayState()) ..
      ' position=' .. string.format('%.6f', reaper.GetPlayPosition()))
  elseif frames == 260 and idx >= 0 then
    reaper.TrackFX_SetParam(tr, idx, 2, 0.4)
    log('hostmove frame=' .. tostring(frames) ..
      ' value=' .. string.format('%.17g', param2()) ..
      ' playstate=' .. tostring(reaper.GetPlayState()))
  elseif frames == 340 and idx >= 0 then
    reaper.TrackFX_SetParam(tr, idx, 2, 0.62)
    log('hostreturn frame=' .. tostring(frames) ..
      ' value=' .. string.format('%.17g', param2()) ..
      ' playstate=' .. tostring(reaper.GetPlayState()))
  elseif frames == 420 and idx >= 0 then
    reaper.Main_OnCommand(1016, 0)
    reaper.Main_SaveProjectEx(0, projectpath, 0)
    log('saved frame=' .. tostring(frames) ..
      ' param2=' .. string.format('%.17g', param2()) ..
      ' playstate=' .. tostring(reaper.GetPlayState()))
  end

  if frames < 460 then
    reaper.defer(loop)
  else
    log('done')
    reaper.Main_OnCommand(40004, 0)
  end
end
reaper.defer(loop)

local logpath = os.getenv('FORGE_BUILD_LOG') or 'forge-build.log'
local projectpath = os.getenv('FORGE_PROJECT') or 'forge-smoke.RPP'
local renderdir = os.getenv('FORGE_RENDER_DIR') or '.'
local renderpattern = os.getenv('FORGE_RENDER_PATTERN') or 'forge-render'
local cutoff = tonumber(os.getenv('FORGE_CUTOFF') or '')
local program = tonumber(os.getenv('FORGE_PROGRAM') or '')
local program_automation = tonumber(os.getenv('FORGE_PROGRAM_AUTOMATION') or '')
local pitchbend_direct = tonumber(os.getenv('FORGE_PITCHBEND_DIRECT') or '')
local midi_pitchbend = tonumber(os.getenv('FORGE_MIDI_PITCHBEND') or '')
local midi_performance = os.getenv('FORGE_MIDI_PERFORMANCE') or ''
local midi_lifecycle = os.getenv('FORGE_MIDI_LIFECYCLE') or ''
local note_length_ppq = tonumber(os.getenv('FORGE_NOTE_LENGTH_PPQ') or '') or 960
local render_srate = tonumber(os.getenv('FORGE_RENDER_SRATE') or '') or 48000
local vstpreset = os.getenv('FORGE_VST3_PRESET') or ''
local function performance_requested(name)
  if midi_performance == 'all' then
    return true
  end
  return string.find(',' .. midi_performance .. ',', ',' .. name .. ',', 1, true) ~= nil
end
local function numeric_list(value)
  local out = {}
  for token in string.gmatch(value or '', '[^,]+') do
    out[#out + 1] = tonumber(token)
  end
  return out
end

local scalar_direct = numeric_list(os.getenv('FORGE_SCALAR_DIRECT'))
local scalar_automation = numeric_list(os.getenv('FORGE_SCALAR_AUTOMATION'))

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
reaper.GetSetMediaTrackInfo_String(tr, 'P_NAME', 'Forge compatibility', true)
reaper.SetCurrentBPM(0, 120, false)

local idx = reaper.TrackFX_AddByName(tr, 'VST3:Forge', false, -1000)
log('add VST3:Forge=' .. tostring(idx))
log('fxcount=' .. tostring(reaper.TrackFX_GetCount(tr)))

if idx >= 0 then
  local _, fxname = reaper.TrackFX_GetFXName(tr, idx, '')
  log('fxname=' .. tostring(fxname))
  log('paramcount=' .. tostring(reaper.TrackFX_GetNumParams(tr, idx)))
  if cutoff then
    local scalar_values = {cutoff, 0.75, 0.62, 0.58, 0.77, 0.66, 0.44}
    for param, value in ipairs(scalar_values) do
      log('setparam' .. tostring(param - 1) .. '=' ..
        tostring(reaper.TrackFX_SetParam(tr, idx, param - 1, value)) ..
        ' value=' .. tostring(value))
    end
  end
  if #scalar_direct > 0 then
    for param, value in ipairs(scalar_direct) do
      log('setparam' .. tostring(param - 1) .. '=' ..
        tostring(reaper.TrackFX_SetParam(tr, idx, param - 1, value)) ..
        ' value=' .. tostring(value))
    end
  end
  if pitchbend_direct then
    log('setparam9=' .. tostring(reaper.TrackFX_SetParam(tr, idx, 9, pitchbend_direct)) ..
      ' value=' .. tostring(pitchbend_direct))
    local value, minval, maxval = reaper.TrackFX_GetParam(tr, idx, 9)
    log('getparam9 value=' .. tostring(value) ..
      ' min=' .. tostring(minval) .. ' max=' .. tostring(maxval))
  end
  if program then
    log('setparam13=' .. tostring(reaper.TrackFX_SetParam(tr, idx, 13, program)) ..
      ' value=' .. tostring(program))
    local value, minval, maxval = reaper.TrackFX_GetParam(tr, idx, 13)
    log('getparam13 value=' .. tostring(value) ..
      ' min=' .. tostring(minval) .. ' max=' .. tostring(maxval))
  end
  if vstpreset ~= '' then
    log('setvstpreset=' .. tostring(reaper.TrackFX_SetPreset(tr, idx, vstpreset)))
    local preset_ok, preset_name = reaper.TrackFX_GetPreset(tr, idx, '')
    log('getvstpreset=' .. tostring(preset_ok) .. ' name=' .. tostring(preset_name))
    for _, param in ipairs({0, 2, 13}) do
      local value, minval, maxval = reaper.TrackFX_GetParam(tr, idx, param)
      log('vstpresetparam' .. tostring(param) .. ' value=' .. tostring(value) ..
        ' min=' .. tostring(minval) .. ' max=' .. tostring(maxval))
    end
  end
  if program_automation then
    local envelope = reaper.GetFXEnvelope(tr, idx, 13, true)
    log('programenvelope=' .. tostring(envelope ~= nil))
    if envelope then
      log('insertenv13=' .. tostring(
        reaper.InsertEnvelopePoint(envelope, -1.0, program_automation, 1, 0.0, false, true)))
      reaper.Envelope_SortPoints(envelope)
      for point = reaper.CountEnvelopePoints(envelope) - 1, 0, -1 do
        local ok, time, value = reaper.GetEnvelopePoint(envelope, point)
        log('envpoint' .. tostring(point) .. ' ok=' .. tostring(ok) ..
          ' time=' .. tostring(time) .. ' value=' .. tostring(value))
        if time == 0 then
          log('overwriteenvpoint' .. tostring(point) .. '=' .. tostring(
            reaper.SetEnvelopePoint(
              envelope, point, time, program_automation, 1, 0.0, false, true)))
        end
      end
      reaper.Envelope_SortPoints(envelope)
      log('envpoints=' .. tostring(reaper.CountEnvelopePoints(envelope)))
    end
  end
  if #scalar_automation > 0 then
    for param, automation_value in ipairs(scalar_automation) do
      local parameter = param - 1
      local envelope = reaper.GetFXEnvelope(tr, idx, parameter, true)
      log('scalarenvelope' .. tostring(parameter) .. '=' .. tostring(envelope ~= nil))
      if envelope then
        log('insertenv' .. tostring(parameter) .. '=' .. tostring(
          reaper.InsertEnvelopePoint(envelope, -1.0, automation_value, 0, 0.0, false, true)))
        reaper.Envelope_SortPoints(envelope)
        for point = reaper.CountEnvelopePoints(envelope) - 1, 0, -1 do
          local ok, time, value = reaper.GetEnvelopePoint(envelope, point)
          log('scalarpoint' .. tostring(parameter) .. '.' .. tostring(point) ..
            ' ok=' .. tostring(ok) ..
            ' time=' .. tostring(time) .. ' value=' .. tostring(value))
          if time == 0 then
            log('overwritescalarpoint' .. tostring(parameter) .. '.' .. tostring(point) .. '=' .. tostring(
              reaper.SetEnvelopePoint(
                envelope, point, time, automation_value, 0, 0.0, false, true)))
          end
        end
        reaper.Envelope_SortPoints(envelope)
        log('scalarpoints' .. tostring(parameter) .. '=' .. tostring(reaper.CountEnvelopePoints(envelope)))
      end
    end
  end

  -- Queue-only program replacement is block-boundary ordered, while REAPER's
  -- offline renderer can use large blocks. Keep the track active with an empty
  -- primer item and start the compared note after that initial preparation block.
  reaper.CreateNewMIDIItemInProj(tr, 0, 0.25, false)
  if midi_pitchbend or midi_performance ~= '' or midi_lifecycle ~= '' then
    local control_end = 1.25
    if midi_lifecycle ~= '' then
      control_end = 2.25
    end
    local midi_item = reaper.CreateNewMIDIItemInProj(tr, 1.0, control_end, false)
    local midi_take = reaper.GetActiveTake(midi_item)
    if midi_pitchbend then
      local bend_value = math.max(0, math.min(16383, math.floor(midi_pitchbend)))
      local lsb = bend_value % 128
      local msb = math.floor(bend_value / 128)
      log('insertpitchbend=' .. tostring(
        reaper.MIDI_InsertCC(midi_take, false, false, 0, 0xE0, 0, lsb, msb)) ..
        ' value=' .. tostring(bend_value) .. ' lsb=' .. tostring(lsb) ..
        ' msb=' .. tostring(msb))
    end
    if performance_requested('wheel') then
      log('insertmodwheel=' .. tostring(
        reaper.MIDI_InsertCC(midi_take, false, false, 0, 0xB0, 0, 1, 127)))
    end
    if performance_requested('pressure') then
      log('insertpressure=' .. tostring(
        reaper.MIDI_InsertCC(midi_take, false, false, 0, 0xD0, 0, 127, 0)))
    end
    if performance_requested('sustain') then
      log('insertsustain=' .. tostring(
        reaper.MIDI_InsertCC(midi_take, false, false, 0, 0xB0, 0, 64, 127)))
    end
    if midi_lifecycle == 'allnotes' then
      log('insertallnotesoff=' .. tostring(
        reaper.MIDI_InsertCC(midi_take, false, false, 960, 0xB0, 0, 123, 0)))
    end
    if midi_lifecycle == 'allsound' then
      log('insertallsoundoff=' .. tostring(
        reaper.MIDI_InsertCC(midi_take, false, false, 960, 0xB0, 0, 120, 0)))
    end
  end
  local item = reaper.CreateNewMIDIItemInProj(tr, 1.25, 2.25, false)
  local take = reaper.GetActiveTake(item)
  log('insertnote=' .. tostring(
    reaper.MIDI_InsertNote(take, false, false, 0, note_length_ppq, 0, 60, 100, false)) ..
    ' lengthppq=' .. tostring(note_length_ppq))
end

reaper.GetSetProjectInfo(0, 'RENDER_SETTINGS', 0, true)
reaper.GetSetProjectInfo(0, 'RENDER_BOUNDSFLAG', 0, true)
reaper.GetSetProjectInfo(0, 'RENDER_STARTPOS', 0, true)
reaper.GetSetProjectInfo(0, 'RENDER_ENDPOS', 3, true)
reaper.GetSetProjectInfo(0, 'RENDER_SRATE', render_srate, true)
log('rendersrate=' .. tostring(render_srate))
reaper.GetSetProjectInfo(0, 'RENDER_CHANNELS', 2, true)
reaper.GetSetProjectInfo(0, 'RENDER_TAILFLAG', 0, true)
reaper.GetSetProjectInfo_String(0, 'RENDER_FILE', renderdir, true)
reaper.GetSetProjectInfo_String(0, 'RENDER_PATTERN', renderpattern, true)
reaper.Main_SaveProjectEx(0, projectpath, 0)
log('saved')

local function quitloop()
  reaper.Main_OnCommand(40004, 0)
end
reaper.defer(quitloop)

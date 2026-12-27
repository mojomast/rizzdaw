//! Measure Stop in the output callback clock, independently of the UI and
//! loopback capture clock. Never open an input or physical output.
use crate::controller::{Controller, MidiNote, manifold::grain_voice::GrainVoice, monitor::Input};
use anyhow::{Context, Result};
use rizz_audio_io::fake::{FakeBackend, FakeDevice};
use rizz_engine::alloc_guard;
use rizzdaw_cli::Staging;

const C4: Input = Input::NoteOn {
    sample: 0,
    channel: 0,
    pitch: 60,
    note_id: 60,
    velocity: 0.8,
};

fn trace(block: usize, song: bool, grain: bool) -> Result<Vec<f32>> {
    let dir = Staging::new(&std::env::temp_dir())?;
    let path = Controller::create(&dir.path().join("Stop.rizz"))?;
    let mut ctl = Controller::open(path, true)?;
    if song {
        let track = ctl.project().tracks()[0].id();
        ctl.record_midi(
            track,
            0,
            vec![MidiNote {
                start: 0,
                duration: 1920,
                key: 69,
                velocity: 100,
            }],
        )?;
    }
    let device = FakeBackend::new();
    device.add_device(FakeDevice::new("stop", "Stop"));
    device.set_default(Some("stop"));
    ctl.replace_output(Some(Default::default()), Box::new(device.clone()))?;
    assert_eq!(ctl.render_rate(), 48_000);
    let cb = device.callbacks().context("callback missing")?;
    let render = |frames: usize| {
        let mut out = vec![f32::NAN; frames * 2];
        for part in out.chunks_mut(block * 2) {
            alloc_guard::assert_no_alloc(|| cb.render(part, 2));
        }
        assert!(out.iter().all(|v| v.is_finite()));
        out
    };
    render(block);
    let mut voice = GrainVoice::prepare([0.25, -0.125].repeat(48_000), 48_000, 48_000)?;
    assert!(voice.set_parameter(0, 200.) && voice.set_parameter(1, 80.));
    ctl.install_grain_preview(Box::new(voice), 48_000)?;
    render(block);
    if grain {
        ctl.monitor_input(C4)?;
    }
    let held = render(24_013);
    assert_eq!(held.iter().any(|v| v.abs() > 1e-5), grain);
    ctl.play()?;
    let active = render(12_037);
    assert!(active.iter().rev().take(256).any(|v| v.abs() > 1e-5));
    // A second attack queued on the old epoch must not escape cancellation.
    if grain {
        ctl.monitor_input(C4)?;
    }
    ctl.stop()?;
    let tail = render(48_000);
    assert!(!ctl.telemetry().status.playing);
    assert!(
        tail[240 * 2..].iter().all(|&v| v == 0.),
        "signal after the transport fade at {block}"
    );
    if song {
        assert!(tail[..240 * 2].iter().any(|v| v.abs() > 1e-5));
    } else {
        assert!(
            tail.iter().all(|&v| v == 0.),
            "dry monitor survived Stop at {block}"
        );
    }
    ctl.monitor_input(C4)?;
    assert!(
        render(12_000).iter().any(|v| v.abs() > 1e-5),
        "fresh gate silent"
    );
    Ok(tail)
}

#[test]
fn stop_separates_grain_cancellation_from_transport_fade() -> Result<()> {
    assert!(alloc_guard::is_installed());
    for block in [127, 512] {
        trace(block, false, true)?;
        let reference = trace(block, true, false)?;
        let combined = trace(block, true, true)?;
        let first = combined.iter().zip(&reference).position(|(a, b)| a != b);
        assert_eq!(
            first, None,
            "monitor residual at interleaved sample, block={block}"
        );
    }
    Ok(())
}

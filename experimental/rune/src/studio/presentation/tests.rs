use super::*;
use rizzdaw_rune::design::Direction;
use rune::{Cx, Env, KeyEvent, Runtime};

const BRIGHTNESS: Binding = Binding {
    device: Device::Strings,
    key: "brightness",
    caption: "Brightness",
    min: 0.,
    max: 1.,
    default: 0.72,
    step: 0.01,
};

#[test]
fn display_scale_is_not_the_raw_factory_step() {
    let mut data = Device::Strings.fixture().clone();
    let hint = BRIGHTNESS.hint(&data).unwrap();
    assert_eq!(
        (hint.label, hint.unit, hint.factor),
        ("Brightness", "%", 100.)
    );
    data["presentation"]["parameters"][2]["display_scale"] = 1.into();
    assert!(BRIGHTNESS.hint(&data).is_none());
    let decay = Binding {
        key: "decay",
        min: 0.05,
        max: 20.,
        default: 2.5,
        ..BRIGHTNESS
    };
    assert_eq!(decay.hint(&data).unwrap().unit, "s");
    data["presentation"]["parameters"][1]["scale"]["kind"] = "linear".into();
    assert!(decay.hint(&data).is_none());
}

#[test]
fn source_mode_uses_stable_ids_and_cannot_expose_freeze_or_voice_inputs() {
    let mut data = Device::Grain.fixture().clone();
    let start = Binding {
        device: Device::Grain,
        key: "regionStart",
        default: 0.,
        ..BRIGHTNESS
    };
    data["presentation"]["parameters"]
        .as_array_mut()
        .unwrap()
        .reverse();
    assert_eq!(start.hint(&data).unwrap().label, "Region Start");
    let hints = data["presentation"]["parameters"].as_array_mut().unwrap();
    hints.push(hints[1].clone());
    assert!(start.hint(&data).is_none());
    for key in ["freeze", "enabled", "wetMix"] {
        assert!(Binding { key, ..start }.identity().is_none());
    }
    for key in ["freqHz", "trigger"] {
        assert!(Binding { key, ..BRIGHTNESS }.identity().is_none());
    }
}

#[test]
fn rune_steps_in_raw_units_and_unavailable_rows_have_no_edit_path() {
    let mut rt = Runtime::new(
        Vec::<Edit>::new(),
        |_, _: &mut Cx<Vec<Edit>>| {
            let t = Direction::Precision.tokens();
            let emit = |state: &mut Vec<Edit>, edit| state.push(edit);
            rune::col()
                .child(scalar(t, "brightness".into(), BRIGHTNESS, Some(0.72), emit))
                .child(scalar(t, "missing".into(), BRIGHTNESS, None, emit))
        },
        (360., 100.),
        Env::new(true, 1.),
    );
    rt.frame(0.);
    assert!(
        rt.elements()
            .iter()
            .any(|e| e.label.as_deref() == Some("Brightness unavailable")
                && e.disabled
                && !e.focusable)
    );
    assert!(
        rt.elements()
            .iter()
            .any(|e| e.text.as_deref() == Some("72 %"))
    );
    rt.update(|_, tx| {
        tx.focus("brightness", true);
    });
    rt.frame(0.016);
    for key in [Key::Right, Key::Delete] {
        let event = KeyEvent::from(key);
        rt.key(event.clone());
        rt.key_up(event);
        rt.frame(0.016);
    }
    assert_eq!(rt.state, [Edit::Nudge(0.01), Edit::Set(0.72)]);
}

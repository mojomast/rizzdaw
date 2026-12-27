//! UI-thread `manifold-canvas-v1` draw lists, lowered to one native Rune Shape.
//! Contract: ShamanicArts/manifold a5884ebc3a58c477ffa69cccc4748972103455da,
//! `packages/manifold/ui/manifold-canvas.d.ts` and `crates/manifold-ui/src/canvas.rs`.
//! Accept the command array only. No callbacks, component discovery or execution.
//! Fill-only boxes/discs and stroke-only lines/grids/polylines are deliberate:
//! never silently discard a stroke, fill, clip, text, path or unknown field.

use crate::design::{CAPTION, Tokens};
use crate::workspace_ui::strings::{STRING_PARAMS, STRIP_HEIGHT, STRIP_WIDTH, StringsModel};
use rune::{Color, El, LineCap, Shape, canvas, text};
use serde::Deserialize;

const MAX_BYTES: usize = 32 * 1024;
const MAX_COMMANDS: usize = 256;
// Charge each box/disc, each grid line, and each polyline vertex (including closure).
const MAX_WORK: usize = 1024;

#[derive(Debug, PartialEq, Eq)]
pub(crate) enum CanvasError {
    OverBudget,
    UnsupportedOrMalformed,
    UnsupportedColor,
    InvalidGeometry,
    OutsideCanvas,
    InvalidParameter,
}

#[derive(Deserialize)]
#[serde(
    tag = "op",
    rename_all = "camelCase",
    rename_all_fields = "camelCase",
    deny_unknown_fields
)]
enum Command {
    Clear {
        color: Option<Ink>,
    },
    Rect {
        x: f32,
        y: f32,
        w: f32,
        h: f32,
        fill: Ink,
        radius: Option<f32>,
    },
    Circle {
        cx: f32,
        cy: f32,
        r: f32,
        fill: Ink,
    },
    Line {
        x1: f32,
        y1: f32,
        x2: f32,
        y2: f32,
        stroke: Ink,
        stroke_width: Option<f32>,
    },
    Polyline {
        points: Vec<[f32; 2]>,
        stroke: Ink,
        stroke_width: Option<f32>,
        #[serde(default)]
        closed: bool,
    },
    Grid {
        x: f32,
        y: f32,
        w: f32,
        h: f32,
        cols: usize,
        rows: usize,
        stroke: Option<Ink>,
        stroke_width: Option<f32>,
    },
}

// Only a trusted native producer can pass a resolved theme colour (e.g. pressure
// alpha). Wire commands must always name an allowed token or supply strict hex.
#[derive(Deserialize)]
#[serde(from = "String")]
enum Ink {
    Token(String),
    Native(Color),
}

impl From<String> for Ink {
    fn from(value: String) -> Self {
        Self::Token(value)
    }
}

impl Ink {
    fn resolve(self, t: Tokens) -> Result<Color, CanvasError> {
        let token = match self {
            Self::Native(color) => return Ok(color),
            Self::Token(s) => s,
        };
        Ok(match token.as_str() {
            "well" | "canvas" => t.background,
            "panel" => t.panel,
            "grid" | "border" => t.stroke,
            "text" | "wellText" => t.text,
            "muted" | "wellMuted" => t.secondary,
            "accent" | "scope" | "palette" => t.accent,
            "live" => t.ok,
            "warn" => t.warning,
            "err" => t.danger,
            _ => {
                let hex = token
                    .strip_prefix('#')
                    .ok_or(CanvasError::UnsupportedColor)?;
                if !matches!(hex.len(), 3 | 6 | 8) || !hex.bytes().all(|c| c.is_ascii_hexdigit()) {
                    return Err(CanvasError::UnsupportedColor);
                }
                let bits =
                    u32::from_str_radix(hex, 16).map_err(|_| CanvasError::UnsupportedColor)?;
                match hex.len() {
                    3 => Color::srgb_u8(
                        (bits >> 8) as u8 * 17,
                        ((bits >> 4) & 15) as u8 * 17,
                        (bits & 15) as u8 * 17,
                    ),
                    6 => Color::srgb(bits),
                    _ => Color::srgba(bits),
                }
            }
        })
    }
}

pub(crate) struct Canvas(Vec<Command>);

impl TryFrom<&[u8]> for Canvas {
    type Error = CanvasError;

    fn try_from(bytes: &[u8]) -> Result<Self, CanvasError> {
        // Cap the input *before* serde allocates strings, points or command buffers.
        if bytes.len() > MAX_BYTES {
            return Err(CanvasError::OverBudget);
        }
        let commands: Vec<Command> =
            serde_json::from_slice(bytes).map_err(|_| CanvasError::UnsupportedOrMalformed)?;
        if commands.len() > MAX_COMMANDS {
            return Err(CanvasError::OverBudget);
        }
        Ok(Self(commands))
    }
}

fn thickness(value: Option<f32>, default: f32) -> Result<f32, CanvasError> {
    let width = value.unwrap_or(default);
    if !(0.1..=16.0).contains(&width) {
        return Err(CanvasError::InvalidGeometry);
    }
    Ok(width)
}

impl Canvas {
    /// Logical points at the element's intended size. Check the entire painted
    /// extent, including round caps. On any failure no partial Shape escapes.
    pub(crate) fn shape(self, [width, height]: [f32; 2], t: Tokens) -> Result<Shape, CanvasError> {
        use CanvasError::{InvalidGeometry, OutsideCanvas, OverBudget};
        if !(1.0..=4096.0).contains(&width) || !(1.0..=4096.0).contains(&height) {
            return Err(InvalidGeometry);
        }
        let check_rect = |x: f32, y: f32, w: f32, h: f32| {
            if !(w > 0.0 && h > 0.0) {
                Err(InvalidGeometry)
            } else if !(x >= 0.0 && y >= 0.0 && w <= width - x && h <= height - y) {
                Err(OutsideCanvas)
            } else {
                Ok(())
            }
        };
        let check_point = |[x, y]: [f32; 2], margin: f32| {
            check_rect(x - margin, y - margin, margin * 2.0, margin * 2.0)
        };
        let mut remaining = MAX_WORK;
        let mut shape = Shape::with_capacity(self.0.len());
        for command in self.0 {
            // Bound expansion *before* looping, even for usize::MAX counts.
            let cost = match &command {
                Command::Grid { cols, rows, .. } => {
                    if *cols == 0 || *rows == 0 || (*cols == 1 && *rows == 1) {
                        return Err(InvalidGeometry);
                    }
                    (cols - 1).saturating_add(rows - 1)
                }
                Command::Polyline { points, closed, .. } => points.len() + usize::from(*closed),
                _ => 1,
            };
            remaining = remaining.checked_sub(cost).ok_or(OverBudget)?;
            shape = match command {
                Command::Clear { color } => {
                    let fill = color
                        .map(|c| c.resolve(t))
                        .transpose()?
                        .unwrap_or(t.background);
                    shape.rect([0.0, 0.0, width, height], fill)
                }
                Command::Rect {
                    x,
                    y,
                    w,
                    h,
                    fill,
                    radius,
                } => {
                    check_rect(x, y, w, h)?;
                    let radius = radius.unwrap_or(0.0);
                    if !(0.0..=w.min(h) * 0.5).contains(&radius) {
                        return Err(InvalidGeometry);
                    }
                    shape.rounded_rect([x, y, w, h], radius, fill.resolve(t)?)
                }
                Command::Circle { cx, cy, r, fill } => {
                    check_point([cx, cy], r)?;
                    shape.rounded_rect([cx - r, cy - r, 2.0 * r, 2.0 * r], r, fill.resolve(t)?)
                }
                Command::Line {
                    x1,
                    y1,
                    x2,
                    y2,
                    stroke,
                    stroke_width,
                } => {
                    let sw = thickness(stroke_width, 1.0)?;
                    let (a, b) = ([x1, y1], [x2, y2]);
                    check_point(a, sw * 0.5)?;
                    check_point(b, sw * 0.5)?;
                    if a == b {
                        return Err(InvalidGeometry);
                    }
                    shape.segment(a, b, sw, LineCap::Round, stroke.resolve(t)?)
                }
                Command::Polyline {
                    points,
                    stroke,
                    stroke_width,
                    closed,
                } => {
                    let sw = thickness(stroke_width, 1.5)?;
                    if points.len() < 2 + usize::from(closed)
                        || points.windows(2).any(|p| p[0] == p[1])
                        || (closed && points.first() == points.last())
                    {
                        return Err(InvalidGeometry);
                    }
                    for point in &points {
                        check_point(*point, sw * 0.5)?;
                    }
                    shape.stroke_with(points, closed, sw, LineCap::Round, stroke.resolve(t)?)
                }
                Command::Grid {
                    x,
                    y,
                    w,
                    h,
                    cols,
                    rows,
                    stroke,
                    stroke_width,
                } => {
                    check_rect(x, y, w, h)?;
                    let sw = thickness(stroke_width, 1.0)?;
                    let color = stroke
                        .map(|c| c.resolve(t))
                        .transpose()?
                        .unwrap_or(t.stroke);
                    // V1 divides into cells; no outside frame. Butt caps stop at the edges.
                    for col in 1..cols {
                        let gx = x + w * (col as f32 / cols as f32);
                        check_rect(gx - sw * 0.5, y, sw, h)?;
                        shape = shape.segment([gx, y], [gx, y + h], sw, LineCap::Butt, color);
                    }
                    for row in 1..rows {
                        let gy = y + h * (row as f32 / rows as f32);
                        check_rect(x, gy - sw * 0.5, w, sw)?;
                        shape = shape.segment([x, gy], [x + w, gy], sw, LineCap::Butt, color);
                    }
                    shape
                }
            };
        }
        Ok(shape.view_box(width, height))
    }
}

/// Studio's real Expressive Strings draft/applied comparison. Build commands
/// directly so a drag never serializes and reparses the instrument model.
fn excitation_shape(model: &StringsModel, t: Tokens) -> Result<Shape, CanvasError> {
    let (_, _, min, max, _, _) = STRING_PARAMS[2];
    let (pick, saved_pick) = (model.values[2], model.saved[2]);
    let (pressure, saved_pressure) = (model.values[4], model.saved[4]);
    if ![pick, saved_pick].iter().all(|v| (min..=max).contains(v))
        || ![pressure, saved_pressure]
            .iter()
            .all(|v| (0.0..=1.0).contains(v))
    {
        return Err(CanvasError::InvalidParameter);
    }
    let mid = STRIP_HEIGHT * 0.5;
    let mut list = Vec::with_capacity(6);
    list.push(Command::Grid {
        x: 0.0,
        y: 8.0,
        w: STRIP_WIDTH,
        h: STRIP_HEIGHT - 16.0,
        cols: 4,
        rows: 1,
        stroke: None,
        stroke_width: Some(0.5),
    });
    let mut rect = |x, y, w, h, color| {
        list.push(Command::Rect {
            x,
            y,
            w,
            h,
            fill: Ink::Native(color),
            radius: None,
        })
    };
    rect(0.0, mid - 0.5, STRIP_WIDTH, 1.0, t.secondary);
    // At the two legal endpoints keep the full marker inside its hit surface.
    let left = |value: f32, w: f32| {
        let x = (value - min) / (max - min) * STRIP_WIDTH;
        (x - w * 0.5).clamp(0.0, STRIP_WIDTH - w)
    };
    if (saved_pick - pick).abs() > 1e-4 {
        rect(
            left(saved_pick, 2.0),
            12.0,
            2.0,
            STRIP_HEIGHT - 24.0,
            t.secondary.alpha(0.65),
        );
    }
    rect(left(pick, 3.0), 8.0, 3.0, STRIP_HEIGHT - 16.0, t.accent);
    if saved_pressure > 0.0 && (saved_pressure - pressure).abs() > 1e-4 {
        rect(
            0.0,
            mid - 8.0,
            STRIP_WIDTH,
            4.0,
            t.secondary.alpha(saved_pressure * 0.45),
        );
    }
    if pressure > 0.0 {
        rect(
            0.0,
            mid + 4.0,
            STRIP_WIDTH,
            6.0,
            t.accent.alpha(pressure * 0.5),
        );
    }
    Canvas(list).shape([STRIP_WIDTH, STRIP_HEIGHT], t)
}

/// The host keeps the strip's existing key, a11y readout, drag and keyboard handlers.
pub(crate) fn excitation_canvas(model: &StringsModel, t: Tokens) -> El {
    match excitation_shape(model, t) {
        Ok(shape) => canvas(shape),
        Err(_) => text("Excitation display unavailable")
            .font(CAPTION)
            .color(t.warning),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::design::Direction;
    use CanvasError::*;

    fn draw(json: &str) -> Result<Shape, CanvasError> {
        Canvas::try_from(json.as_bytes())?.shape([100.0, 60.0], Direction::Precision.tokens())
    }

    #[test]
    fn rejects_invalid_dimensions_and_paint_crossing_any_edge() {
        let t = Direction::Precision.tokens();
        for size in [
            [0., 1.],
            [1., -1.],
            [4097., 1.],
            [1., f32::NAN],
            [f32::INFINITY, 1.],
        ] {
            assert_eq!(Canvas(vec![]).shape(size, t), Err(InvalidGeometry));
        }
        for bad in [
            r#"[{"op":"rect","x":99,"y":1,"w":2,"h":2,"fill":"text"}]"#,
            r#"[{"op":"circle","cx":4,"cy":59,"r":2,"fill":"text"}]"#,
            r#"[{"op":"line","x1":0,"y1":3,"x2":5,"y2":2,"stroke":"accent"}]"#,
            r#"[{"op":"polyline","points":[[1,2],[3,0.5],[4,5]],"stroke":"text"}]"#,
            r#"[{"op":"grid","x":0,"y":0,"w":2,"h":20,"cols":2,"rows":1,"strokeWidth":3}]"#,
        ] {
            assert_eq!(draw(bad), Err(OutsideCanvas), "{bad}");
        }
        for bad in [
            r#"[{"op":"rect","x":0,"y":0,"w":2,"h":2,"radius":2,"fill":"text"}]"#,
            r#"[{"op":"circle","cx":4,"cy":5,"r":-2,"fill":"text"}]"#,
            r#"[{"op":"line","x1":2,"y1":3,"x2":5,"y2":2,"stroke":"accent","strokeWidth":0}]"#,
            r#"[{"op":"polyline","points":[[1,2]],"stroke":"text"}]"#,
            r#"[{"op":"grid","x":0,"y":0,"w":20,"h":20,"cols":0,"rows":2}]"#,
        ] {
            assert_eq!(draw(bad), Err(InvalidGeometry), "{bad}");
        }
    }

    #[test]
    fn caps_bytes_commands_and_aggregate_work_before_expansion() {
        let mut padded = format!("[]{}", " ".repeat(32766));
        assert!(draw(&padded).is_ok());
        padded.push(' ');
        assert_eq!(draw(&padded), Err(OverBudget));
        let clears = |n| format!("[{}]", vec![r#"{"op":"clear"}"#; n].join(","));
        assert!(draw(&clears(256)).is_ok());
        assert_eq!(draw(&clears(257)), Err(OverBudget));
        let grid = |cols| {
            format!(
                r#"{{"op":"grid","x":0,"y":0,"w":100,"h":60,"cols":{cols},"rows":1,"strokeWidth":0.1}}"#
            )
        };
        assert_eq!(draw(&format!("[{}]", grid(usize::MAX))), Err(OverBudget));
        let points = vec!["[1,2],[3,4]"; 256].join(",");
        let combined = |cols| {
            format!(
                r#"[{},{{"op":"polyline","points":[{points}],"stroke":"accent"}}]"#,
                grid(cols)
            )
        };
        assert!(draw(&combined(513)).is_ok());
        assert_eq!(draw(&combined(514)), Err(OverBudget));
    }

    #[test]
    fn strings_preserves_both_pick_endpoints_and_zero_pressure_silence() {
        let t = Direction::Instrument.tokens();
        let mut model = StringsModel {
            key: "test".into(),
            values: [2.5, 0.72, 0.95, 0.12, 0.0, 0.35, 0.85],
            saved: [2.5, 0.72, 0.05, 0.12, 0.0, 0.35, 0.85],
            preset: None,
            revision: 1,
        };
        let silent = Shape::new()
            .segment([120., 8.], [120., 56.], 0.5, LineCap::Butt, t.stroke)
            .segment([240., 8.], [240., 56.], 0.5, LineCap::Butt, t.stroke)
            .segment([360., 8.], [360., 56.], 0.5, LineCap::Butt, t.stroke)
            .rect([0., 31.5, 480., 1.], t.secondary)
            .rect([0., 12., 2., 40.], t.secondary.alpha(0.65))
            .rect([477., 8., 3., 48.], t.accent)
            .view_box(480., 64.);
        assert_eq!(excitation_shape(&model, t), Ok(silent.clone()));
        model.saved[4] = 1.;
        model.values[4] = 0.5;
        assert_eq!(
            excitation_shape(&model, t),
            Ok(silent
                .rect([0., 24., 480., 4.], t.secondary.alpha(0.45))
                .rect([0., 36., 480., 6.], t.accent.alpha(0.25)))
        );
        model.values[4] = f32::NAN;
        assert_eq!(excitation_shape(&model, t), Err(InvalidParameter));
    }

    #[test]
    fn wire_defaults_order_hex_and_interior_grid() {
        let input = r##"[
            {"op":"clear"},
            {"op":"rect","x":0,"y":2,"w":10,"h":8,"radius":2,"fill":"#3af"},
            {"op":"circle","cx":90,"cy":50,"r":10,"fill":"#12345680"},
            {"op":"grid","x":10,"y":0,"w":80,"h":60,"cols":2,"rows":3},
            {"op":"line","x1":1,"y1":2,"x2":99,"y2":4,"strokeWidth":2,"stroke":"#abcdef"},
            {"op":"polyline","points":[[5,5],[20,10],[30,5]],"closed":true,"stroke":"accent"}
        ]"##;
        let t = Direction::Precision.tokens();
        let expected = Shape::new()
            .rect([0., 0., 100., 60.], t.background)
            .rounded_rect([0., 2., 10., 8.], 2., Color::srgb(0x33aaff))
            .rounded_rect([80., 40., 20., 20.], 10., Color::srgba(0x12345680))
            .segment([50., 0.], [50., 60.], 1., LineCap::Butt, t.stroke)
            .segment([10., 20.], [90., 20.], 1., LineCap::Butt, t.stroke)
            .segment([10., 40.], [90., 40.], 1., LineCap::Butt, t.stroke)
            .segment(
                [1., 2.],
                [99., 4.],
                2.,
                LineCap::Round,
                Color::srgb(0xabcdef),
            )
            .stroke_with(
                [[5., 5.], [20., 10.], [30., 5.]],
                true,
                1.5,
                LineCap::Round,
                t.accent,
            )
            .view_box(100., 60.);
        let parsed = Canvas::try_from(input.as_bytes()).unwrap();
        assert_eq!(parsed.shape([100., 60.], t), Ok(expected));
    }

    #[test]
    fn unsupported_or_malformed_never_returns_a_partial_list() {
        for op in ["path", "clip", "unclip", "tag", "text", "image"] {
            let list = format!(r#"[{{"op":"clear"}},{{"op":"{op}"}}]"#);
            assert_eq!(draw(&list), Err(UnsupportedOrMalformed));
        }
        for bad in [
            r#"[{"op":"circle","cx":5,"cy":5,"r":1,"fill":"accent","stroke":"text"}]"#,
            r#"[{"op":"polyline","points":[[2,2],[8,3]],"stroke":"text","fill":"accent"}]"#,
            r#"[{"op":"line","x1":1,"x2":3,"y1":1,"y2":5,"stroke":"text","stroke_width":5}]"#,
            r#"[{"op":"clear","op":"clear"}]"#,
            r#"[{"op":"polyline","points":[[1,2,3]],"stroke":"text"}]"#,
        ] {
            assert_eq!(draw(bad), Err(UnsupportedOrMalformed), "{bad}");
        }
        for token in ["#abcd", "#12g", "#+12", "palette:unknown", ""] {
            assert_eq!(
                draw(&format!(r#"[{{"op":"clear","color":"{token}"}}]"#)),
                Err(UnsupportedColor)
            );
        }
    }
}

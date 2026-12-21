//! Host-neutral pitch offset presentation and exact-entry conversion.
//!
//! The canonical format decomposes a signed pitch offset into semitones and a
//! positive cent remainder. One leading sign applies to the whole offset, so a
//! small negative offset intentionally keeps a signed zero semitone component
//! (`-0st25.00ct`). This is presentation/conversion only; it does not alter
//! canonical patch values or synthesis.
use serde::Serialize;

/// Decomposed pitch-offset readout. `cents` is the signed input in cents,
/// while `semitones` and `remainder_cents` are nonnegative magnitude parts.
#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct PitchReadout {
    pub cents: f64,
    pub negative: bool,
    pub semitones: u64,
    pub remainder_cents: f64,
    pub text: String,
    pub accessibility_text: String,
}

/// Format a finite signed cent offset using canonical semitone/cent units.
/// Exact zero is positive by convention; lane/sign state is represented by the
/// leading sign rather than by a negative-zero floating-point value.
pub fn pitch_readout(cents: f64) -> Result<PitchReadout, String> {
    if !cents.is_finite() {
        return Err("Forge pitch offset must be finite cents".into());
    }
    let negative = cents < 0.;
    let hundredths = (cents.abs() * 100.).round();
    if hundredths > 1_000_000_000. {
        return Err("Forge pitch offset is outside the presentable range".into());
    }
    let hundredths = hundredths as u64;
    let semitones = hundredths / 10_000;
    let remainder_hundredths = hundredths % 10_000;
    let remainder_cents = remainder_hundredths as f64 / 100.;
    let sign = if negative { "-" } else { "+" };
    let text = format!("{sign}{semitones}st{remainder_cents:.2}ct");
    let semitone_word = if semitones == 1 {
        "semitone"
    } else {
        "semitones"
    };
    let cent_word = if remainder_cents == 1. {
        "cent"
    } else {
        "cents"
    };
    let sign_word = if negative { "minus" } else { "plus" };
    let accessibility_text =
        format!("{sign_word} {semitones} {semitone_word} and {remainder_cents:.2} {cent_word}");
    Ok(PitchReadout {
        cents,
        negative,
        semitones,
        remainder_cents,
        text,
        accessibility_text,
    })
}

pub(crate) fn comma_grouping_candidate(text: &str) -> Option<String> {
    let text = text.trim();
    if !text.contains(',') || text.contains('.') {
        return None;
    }
    let (sign, unsigned) = if let Some(rest) = text.strip_prefix('-') {
        ("-", rest)
    } else if let Some(rest) = text.strip_prefix('+') {
        ("+", rest)
    } else {
        ("", text)
    };
    let parts: Vec<_> = unsigned.split(',').collect();
    if parts.len() < 2
        || parts[0].is_empty()
        || parts[0].starts_with('0')
        || parts[0].len() > 3
        || !parts[0].chars().all(|c| c.is_ascii_digit())
        || parts[1..]
            .iter()
            .any(|part| part.len() != 3 || !part.chars().all(|c| c.is_ascii_digit()))
    {
        return None;
    }
    Some(format!("{sign}{}", parts.concat()))
}

fn pitch_number(text: &str, reject_grouping_shape: bool) -> Option<f64> {
    let text = text.trim();
    if text.is_empty() || text.contains('+') || text.contains('-') {
        return None;
    }
    if reject_grouping_shape && comma_grouping_candidate(text).is_some() {
        return None;
    }
    text.replace(',', ".")
        .parse::<f64>()
        .ok()
        .filter(|value| value.is_finite())
}

fn spaced_pitch_tokens(text: &str) -> Vec<String> {
    let mut spaced = String::new();
    let mut previous = None;
    for c in text.trim().chars() {
        if previous.is_some_and(|p: char| {
            (p.is_ascii_digit() || p == '.' || p == ',') && c.is_ascii_alphabetic()
        }) || previous.is_some_and(|p: char| p.is_ascii_alphabetic() && c.is_ascii_digit())
        {
            spaced.push(' ');
        }
        spaced.push(c);
        previous = Some(c);
    }
    spaced.split_whitespace().map(str::to_owned).collect()
}

fn semitone_unit(unit: &str) -> bool {
    matches!(unit, "st" | "semitone" | "semitones")
}

fn cent_unit(unit: &str) -> bool {
    matches!(unit, "ct" | "cent" | "cents")
}

/// Parse a signed pitch offset into cents. Accepted exact-entry forms are the
/// canonical composite (`+0st25.00ct`), decimal semitones (`0.25 st`),
/// cents (`25 ct` or `25 cents`) and bare cent numbers (`25`). Decimal commas
/// are accepted. Grouping-shaped commas are rejected in standalone amounts,
/// where `1,000 cents` is ambiguous; inside a composite cents remainder they
/// are decimal commas because thousands grouping has no remainder meaning.
/// Composite cent remainders must be below one semitone. One leading sign
/// applies to the complete composite value; signed component pieces are
/// rejected as ambiguous.
pub fn parse_pitch_cents(text: &str) -> Result<f64, String> {
    let invalid = || "Enter pitch as semitones/cents".to_owned();
    let text = text.trim().replace('−', "-");
    if text.is_empty() {
        return Err(invalid());
    }
    let (negative, body) = if let Some(rest) = text.strip_prefix('-') {
        (true, rest.trim())
    } else if let Some(rest) = text.strip_prefix('+') {
        (false, rest.trim())
    } else {
        (false, text.as_str())
    };
    if body.is_empty() || body.contains('+') || body.contains('-') {
        return Err(invalid());
    }
    let tokens = spaced_pitch_tokens(body);
    let cents = match tokens.as_slice() {
        [number] => pitch_number(number, true).ok_or_else(invalid)?,
        [number, unit] => {
            let number = pitch_number(number, true).ok_or_else(invalid)?;
            let unit = unit.to_ascii_lowercase();
            if semitone_unit(&unit) {
                number * 100.
            } else if cent_unit(&unit) {
                number
            } else {
                return Err(invalid());
            }
        }
        [semitones, semitone_unit_text, cents, cent_unit_text] => {
            let semitones = pitch_number(semitones, true).ok_or_else(invalid)?;
            let cents = pitch_number(cents, false).ok_or_else(invalid)?;
            if !semitone_unit(&semitone_unit_text.to_ascii_lowercase())
                || !cent_unit(&cent_unit_text.to_ascii_lowercase())
            {
                return Err(invalid());
            }
            if cents >= 100. {
                return Err(invalid());
            }
            semitones * 100. + cents
        }
        _ => return Err(invalid()),
    };
    if !cents.is_finite() {
        return Err(invalid());
    }
    Ok(if negative && cents != 0. {
        -cents
    } else {
        cents
    })
}

#[cfg(test)]
mod tests {
    use super::{parse_pitch_cents, pitch_readout};

    #[test]
    fn signed_zero_and_exact_entry_roundtrip() {
        let negative = pitch_readout(-25.).unwrap();
        assert_eq!(negative.text, "-0st25.00ct");
        assert_eq!(
            negative.accessibility_text,
            "minus 0 semitones and 25.00 cents"
        );
        assert_eq!(parse_pitch_cents(&negative.text).unwrap(), -25.);
        let positive = pitch_readout(25.).unwrap();
        assert_eq!(positive.text, "+0st25.00ct");
        assert_eq!(parse_pitch_cents(&positive.text).unwrap(), 25.);
        assert_eq!(pitch_readout(0.).unwrap().text, "+0st0.00ct");
        assert_eq!(pitch_readout(100.).unwrap().text, "+1st0.00ct");
        assert_eq!(parse_pitch_cents("0.25 st").unwrap(), 25.);
        assert_eq!(parse_pitch_cents("25 cents").unwrap(), 25.);
        assert_eq!(parse_pitch_cents("25").unwrap(), 25.);
        assert!(parse_pitch_cents("-0st-25ct").is_err());
        assert!(parse_pitch_cents("1,000 cents").is_err());
        assert_eq!(parse_pitch_cents("0,500").unwrap(), 0.5);
        assert_eq!(parse_pitch_cents("25,00").unwrap(), 25.);
        assert_eq!(parse_pitch_cents("+0st25,125ct").unwrap(), 25.125);
        assert!(parse_pitch_cents("25,125 ct").is_err());
        assert!(parse_pitch_cents("+0st100ct").is_err());
        assert_eq!(parse_pitch_cents("+0st99,999ct").unwrap(), 99.999);
        assert_eq!(
            parse_pitch_cents("-0st0ct").unwrap().to_bits(),
            0.0f64.to_bits()
        );
    }
}

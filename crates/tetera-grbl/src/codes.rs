//! What grblHAL's alarm and error numbers mean, in our words, from grbl 1.1's and grblHAL's
//! documentation (`docs/hardware/grblhal.md`). A controller lists its own with `$EA` and
//! `$EE`; these name the ones the documentation gives, for messages.

/// What `ALARM:<code>` means, if the documentation names it.
///
/// grbl 1.1 gives 1 to 9; grblHAL keeps them, and adds 10, its emergency stop, where grbl 1.1
/// had a homing failure, and 11, homing needed at start.
pub fn alarm(code: u16) -> Option<&'static str> {
    Some(match code {
        1 => "a hard limit was hit: the position is likely lost, so home again",
        2 => "a motion's target is past the travel: the position is kept",
        3 => "a reset while moving: the position may be lost, so home again",
        4 => "the probe wasn't as expected when probing began",
        5 => "the probe touched nothing within its travel",
        6 => "homing failed: the controller was reset while homing",
        7 => "homing failed: the safety door opened while homing",
        8 => "homing failed: pulling off didn't clear the limit switch",
        9 => "homing failed: no limit switch was found within the search",
        10 => "the emergency stop is pressed",
        11 => "the stage must be homed before it moves",
        _ => return None,
    })
}

/// Whether alarm `code` leaves the controller answering only reports until it is reset, as
/// it says with `[MSG:Reset to continue]`: a hard limit, a soft limit, and grblHAL's
/// emergency stop.
pub fn needs_reset(code: u16) -> bool {
    matches!(code, 1 | 2 | 10)
}

/// What `error:<code>` means, if the documentation names it: grbl 1.1's 1 to 38, which
/// grblHAL keeps.
pub fn error(code: u16) -> Option<&'static str> {
    Some(match code {
        1 => "a G-code word has no letter",
        2 => "a number is missing or malformed",
        3 => "the `$` command isn't known",
        4 => "a value that must be positive is negative",
        5 => "homing isn't turned on in the settings",
        6 => "the step pulse is under 3 µs",
        7 => "the settings couldn't be read, so the defaults are in use",
        8 => "the `$` command needs the controller idle",
        9 => "G-code is locked out in alarm or while jogging",
        10 => "soft limits need homing turned on",
        11 => "the line is too long",
        12 => "the setting would step faster than the controller can",
        13 => "the safety door is open",
        14 => "the line is too long to keep",
        15 => "the jog's target is past the travel",
        16 => "the jog command is malformed, or has a word a jog can't take",
        17 => "laser mode needs a PWM output",
        20 => "a G-code command isn't supported",
        21 => "a line has two commands of one modal group",
        22 => "no feed rate is set",
        23 => "a command needs a whole number",
        24 => "a line has two commands that need axis words",
        25 => "a word comes twice in a line",
        26 => "a command needs axis words, and has none",
        27 => "a line number is out of range",
        28 => "a command lacks a word it needs",
        29 => "G59.1, G59.2 and G59.3 aren't supported",
        30 => "G53 goes only with G0 and G1",
        31 => "a line has axis words that no command uses",
        32 => "an arc has no axis in its plane",
        33 => "a motion's target is invalid",
        34 => "an arc's radius can't be reached",
        35 => "an arc lacks its offsets",
        36 => "a line has words that nothing uses",
        37 => "G43.1's axis isn't the tool length's",
        38 => "the tool number is too high",
        _ => return None,
    })
}

/// `ALARM:<code>` as a message: `alarm 2, a motion's target is past the travel: …`.
pub fn describe_alarm(code: u16) -> String {
    match alarm(code) {
        Some(what) => format!("alarm {code}, {what}"),
        None => format!("alarm {code}, which the documentation doesn't name: `$EA` lists them"),
    }
}

/// `error:<code>` as a message: `error 15, the jog's target is past the travel`.
pub fn describe_error(code: u16) -> String {
    match error(code) {
        Some(what) => format!("error {code}, {what}"),
        None => format!("error {code}, which the documentation doesn't name: `$EE` lists them"),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_documented_code_is_named_and_the_rest_point_to_the_controllers_lists() {
        assert!((1..=11).all(|n| alarm(n).is_some()));
        let errors = (1..=38).filter(|&n| error(n).is_some()).count();
        assert_eq!(errors, 36, "grbl 1.1 has no 18 or 19");
        assert_eq!(
            (error(18), error(19), alarm(0), alarm(12)),
            (None, None, None, None)
        );
        assert_eq!(
            describe_alarm(6),
            "alarm 6, homing failed: the controller was reset while homing"
        );
        assert_eq!(
            describe_error(15),
            "error 15, the jog's target is past the travel"
        );
        assert!(describe_alarm(40).ends_with("`$EA` lists them"));
        assert!(describe_error(79).ends_with("`$EE` lists them"));
    }
}

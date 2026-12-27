use std::collections::HashSet;

pub const EV_KEY: u16 = 0x01;
pub const EV_REL: u16 = 0x02;

const KEY_LEFT_META: u16 = 125;
const KEY_RIGHT_META: u16 = 126;
const KEY_LEFT_ALT: u16 = 56;
const KEY_RIGHT_ALT: u16 = 100;
const KEY_LEFT_CTRL: u16 = 29;
const KEY_RIGHT_CTRL: u16 = 97;
const KEY_LEFT_SHIFT: u16 = 42;
const KEY_RIGHT_SHIFT: u16 = 54;

const REL_WHEEL: u16 = 8;
const REL_HWHEEL: u16 = 9;
const REL_WHEEL_HI: u16 = 10;
const REL_HWHEEL_HI: u16 = 11;

fn modifier_group(code: u16) -> Option<&'static str> {
    match code {
        KEY_LEFT_META | KEY_RIGHT_META => Some("SUPER"),
        KEY_LEFT_ALT | KEY_RIGHT_ALT => Some("ALT"),
        KEY_LEFT_CTRL | KEY_RIGHT_CTRL => Some("CTRL"),
        KEY_LEFT_SHIFT | KEY_RIGHT_SHIFT => Some("SHIFT"),
        _ => None,
    }
}

pub(crate) fn is_modifier(code: u16) -> bool {
    modifier_group(code).is_some()
}

/// Pure modifier-alone state machine (keyd-style overload semantics).
#[derive(Default)]
pub struct Machine {
    held: HashSet<u16>,
    modifiers: HashSet<u16>,
    candidate: bool,
}

impl Machine {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn reset(&mut self) {
        self.held.clear();
        self.modifiers.clear();
        self.candidate = false;
    }

    /// Consumes one evdev event; returns the fired group when a
    /// modifier was released alone.
    pub fn process(&mut self, event_type: u16, code: u16, value: i32) -> &'static str {
        match event_type {
            EV_KEY => self.process_key(code, value),
            EV_REL => {
                // Wheel scrolling is real combo input; pointer
                // movement is not.
                if matches!(code, REL_WHEEL | REL_HWHEEL | REL_WHEEL_HI | REL_HWHEEL_HI) {
                    self.candidate = false;
                }
                ""
            }
            _ => "",
        }
    }

    fn process_key(&mut self, code: u16, value: i32) -> &'static str {
        match value {
            1 => {
                if modifier_group(code).is_some() {
                    self.modifiers.insert(code);
                    if !self.candidate && self.held.is_empty() {
                        self.candidate = true;
                    }
                    return "";
                }
                self.held.insert(code);
                self.candidate = false;
                ""
            }
            0 => {
                if let Some(group) = modifier_group(code) {
                    self.modifiers.remove(&code);
                    if self.candidate && self.modifiers.is_empty() {
                        self.candidate = false;
                        return group;
                    }
                } else {
                    self.held.remove(&code);
                }
                ""
            }
            _ => "",
        }
    }
}

/// A fired modifier-alone event.
#[derive(Debug, Clone, PartialEq)]
pub struct Fired {
    pub group: String,
    pub command: String,
}

impl std::fmt::Display for Fired {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "{} alone -> {}", self.group, self.command)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const SUPER_L: u16 = KEY_LEFT_META;
    const SUPER_R: u16 = KEY_RIGHT_META;
    const SHIFT_L: u16 = KEY_LEFT_SHIFT;
    const KEY_A: u16 = 30;

    fn press(m: &mut Machine, code: u16) {
        assert_eq!(m.process(EV_KEY, code, 1), "");
    }
    fn release(m: &mut Machine, code: u16) -> &'static str {
        m.process(EV_KEY, code, 0)
    }

    #[test]
    fn fires_on_lone_release() {
        let mut m = Machine::new();
        press(&mut m, SUPER_L);
        assert_eq!(release(&mut m, SUPER_L), "SUPER");
    }

    #[test]
    fn other_key_cancels() {
        let mut m = Machine::new();
        press(&mut m, SUPER_L);
        press(&mut m, KEY_A);
        release(&mut m, KEY_A);
        assert_eq!(release(&mut m, SUPER_L), "");
    }

    #[test]
    fn held_key_prevents_candidate() {
        let mut m = Machine::new();
        press(&mut m, KEY_A);
        press(&mut m, SUPER_L);
        release(&mut m, SUPER_L);
        release(&mut m, KEY_A);
        // Second attempt after everything released fires.
        press(&mut m, SUPER_L);
        assert_eq!(release(&mut m, SUPER_L), "SUPER");
    }

    #[test]
    fn wheel_cancels_but_pointer_motion_does_not() {
        let mut m = Machine::new();
        press(&mut m, SUPER_L);
        m.process(EV_REL, 0, 5); // REL_X motion
        assert_eq!(release(&mut m, SUPER_L), "SUPER");

        let mut m = Machine::new();
        press(&mut m, SUPER_L);
        m.process(EV_REL, REL_WHEEL, 1);
        assert_eq!(release(&mut m, SUPER_L), "");
    }

    #[test]
    fn two_modifiers_fire_last_released_group() {
        let mut m = Machine::new();
        press(&mut m, SUPER_L);
        press(&mut m, SHIFT_L);
        assert_eq!(release(&mut m, SUPER_L), "");
        assert_eq!(release(&mut m, SHIFT_L), "SHIFT");
    }

    #[test]
    fn both_super_sides_share_candidate() {
        let mut m = Machine::new();
        press(&mut m, SUPER_L);
        press(&mut m, SUPER_R);
        assert_eq!(release(&mut m, SUPER_L), "");
        assert_eq!(release(&mut m, SUPER_R), "SUPER");
    }

    #[test]
    fn reset_clears_state() {
        let mut m = Machine::new();
        press(&mut m, SUPER_L);
        m.reset();
        assert_eq!(release(&mut m, SUPER_L), "");
    }

    #[test]
    fn repeat_events_do_not_fire() {
        let mut m = Machine::new();
        press(&mut m, SUPER_L);
        assert_eq!(m.process(EV_KEY, SUPER_L, 2), "");
        assert_eq!(release(&mut m, SUPER_L), "SUPER");
    }
}

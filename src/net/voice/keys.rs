//! Voice keyboard shortcuts (Push to Talk, mute, deafen).
//!
//! On Windows the running media engine polls the bound keys with
//! `GetAsyncKeyState`, so they also work while another window is focused
//! (only the keys the user bound are ever read). Elsewhere there is no
//! portable global shortcut API: the app forwards its own window's key
//! events instead.

use iced::keyboard::key::Code;
use serde::{Deserialize, Serialize};

/// The bound keys are read system wide while in a call.
pub const GLOBAL_KEYS: bool = cfg!(windows);

const VK_SHIFT: u16 = 0x10;
const VK_CONTROL: u16 = 0x11;
const VK_ALT: u16 = 0x12;

macro_rules! keys {
    ($($code:ident $vk:literal),* $(,)?) => {
        &[$((Code::$code, stringify!($code), $vk)),*]
    };
}

/// Bindable physical keys with their Windows virtual-key codes.
/// Punctuation is left out: its codes depend on the keyboard layout.
const KEYS: &[(Code, &str, u16)] = keys![
    KeyA 0x41, KeyB 0x42, KeyC 0x43, KeyD 0x44, KeyE 0x45, KeyF 0x46, KeyG 0x47,
    KeyH 0x48, KeyI 0x49, KeyJ 0x4A, KeyK 0x4B, KeyL 0x4C, KeyM 0x4D, KeyN 0x4E,
    KeyO 0x4F, KeyP 0x50, KeyQ 0x51, KeyR 0x52, KeyS 0x53, KeyT 0x54, KeyU 0x55,
    KeyV 0x56, KeyW 0x57, KeyX 0x58, KeyY 0x59, KeyZ 0x5A,
    Digit0 0x30, Digit1 0x31, Digit2 0x32, Digit3 0x33, Digit4 0x34,
    Digit5 0x35, Digit6 0x36, Digit7 0x37, Digit8 0x38, Digit9 0x39,
    F1 0x70, F2 0x71, F3 0x72, F4 0x73, F5 0x74, F6 0x75, F7 0x76, F8 0x77,
    F9 0x78, F10 0x79, F11 0x7A, F12 0x7B, F13 0x7C, F14 0x7D, F15 0x7E,
    F16 0x7F, F17 0x80, F18 0x81, F19 0x82, F20 0x83, F21 0x84, F22 0x85,
    F23 0x86, F24 0x87,
    Numpad0 0x60, Numpad1 0x61, Numpad2 0x62, Numpad3 0x63, Numpad4 0x64,
    Numpad5 0x65, Numpad6 0x66, Numpad7 0x67, Numpad8 0x68, Numpad9 0x69,
    NumpadMultiply 0x6A, NumpadAdd 0x6B, NumpadSubtract 0x6D,
    NumpadDecimal 0x6E, NumpadDivide 0x6F,
    Space 0x20, Tab 0x09, CapsLock 0x14, ScrollLock 0x91, Pause 0x13,
    Insert 0x2D, Delete 0x2E, Home 0x24, End 0x23, PageUp 0x21, PageDown 0x22,
    ArrowLeft 0x25, ArrowUp 0x26, ArrowRight 0x27, ArrowDown 0x28,
    ShiftLeft 0xA0, ShiftRight 0xA1, ControlLeft 0xA2, ControlRight 0xA3,
    AltLeft 0xA4, AltRight 0xA5,
];

/// Bindable mouse buttons: (name, virtual-key code, label).
const MOUSE: [(&str, u16, &str); 3] = [
    ("Mouse3", 0x04, "Mouse 3"),
    ("Mouse4", 0x05, "Mouse 4"),
    ("Mouse5", 0x06, "Mouse 5"),
];

/// Which action a shortcut triggers.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Shortcut {
    PushToTalk,
    ToggleMute,
    ToggleDeafen,
}

/// A key or mouse button going down or up in our own window.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct KeyInput {
    /// Physical key name (matches [`Combo::key`]).
    pub key: &'static str,
    /// Windows virtual-key code under the current layout.
    pub vk: u16,
    pub ctrl: bool,
    pub shift: bool,
    pub alt: bool,
    pub down: bool,
    pub repeat: bool,
}

impl KeyInput {
    /// A keyboard key, or `None` when it cannot be bound. `typed` is the
    /// key's character without modifiers: a Latin letter decides the
    /// virtual-key code, so AZERTY and QWERTZ users bind what they see.
    pub fn key(
        code: Code,
        typed: Option<&str>,
        modifiers: iced::keyboard::Modifiers,
        down: bool,
        repeat: bool,
    ) -> Option<Self> {
        let &(_, key, table_vk) = KEYS.iter().find(|k| k.0 == code)?;
        let letter = typed.and_then(|t| {
            let mut chars = t.chars();
            let c = chars.next()?;
            (chars.next().is_none() && c.is_ascii_alphabetic())
                .then(|| u16::from(c.to_ascii_uppercase() as u8))
        });
        Some(Self {
            key,
            vk: letter.unwrap_or(table_vk),
            ctrl: modifiers.control(),
            shift: modifiers.shift(),
            alt: modifiers.alt(),
            down,
            repeat,
        })
    }

    /// The middle or a side mouse button.
    pub fn mouse(button: iced::mouse::Button, down: bool) -> Option<Self> {
        let i = match button {
            iced::mouse::Button::Middle => 0,
            iced::mouse::Button::Back => 1,
            iced::mouse::Button::Forward => 2,
            _ => return None,
        };
        let (key, vk, _) = MOUSE[i];
        Some(Self {
            key,
            vk,
            ctrl: false,
            shift: false,
            alt: false,
            down,
            repeat: false,
        })
    }

    pub fn is_modifier(&self) -> bool {
        modifier_family(self.vk).is_some()
    }
}

/// The generic modifier a left / right modifier key belongs to.
fn modifier_family(vk: u16) -> Option<u16> {
    match vk {
        0xA0 | 0xA1 => Some(VK_SHIFT),
        0xA2 | 0xA3 => Some(VK_CONTROL),
        0xA4 | 0xA5 => Some(VK_ALT),
        _ => None,
    }
}

/// A recorded shortcut, as stored in the voice settings.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Combo {
    pub key: String,
    pub vk: u16,
    #[serde(default)]
    pub ctrl: bool,
    #[serde(default)]
    pub shift: bool,
    #[serde(default)]
    pub alt: bool,
}

impl Combo {
    /// The shortcut made of `input` and the modifiers held with it (none
    /// when the key is itself a modifier).
    pub fn from_input(input: &KeyInput) -> Self {
        let plain = input.is_modifier();
        Self {
            key: input.key.to_owned(),
            vk: input.vk,
            ctrl: input.ctrl && !plain,
            shift: input.shift && !plain,
            alt: input.alt && !plain,
        }
    }

    pub fn bind(&self) -> Bind {
        Bind {
            vk: self.vk,
            ctrl: self.ctrl,
            shift: self.shift,
            alt: self.alt,
        }
    }

    /// Push to Talk: the key with at least the required modifiers (more
    /// may be held, e.g. Shift while running in a game).
    pub fn starts_hold(&self, input: &KeyInput) -> bool {
        input.key == self.key
            && (!self.ctrl || input.ctrl)
            && (!self.shift || input.shift)
            && (!self.alt || input.alt)
    }

    /// Toggles: the key with exactly these modifiers.
    pub fn matches(&self, input: &KeyInput) -> bool {
        input.key == self.key
            && (input.is_modifier()
                || (input.ctrl == self.ctrl && input.shift == self.shift && input.alt == self.alt))
    }

    /// For the settings page, e.g. `Ctrl + Shift + M`.
    pub fn label(&self) -> String {
        let mut out = String::new();
        for (on, name) in [
            (self.ctrl, "Ctrl"),
            (self.shift, "Shift"),
            (self.alt, "Alt"),
        ] {
            if on {
                out.push_str(name);
                out.push_str(" + ");
            }
        }
        let letter = (0x41..=0x5A)
            .contains(&self.vk)
            .then(|| char::from(self.vk as u8));
        if let Some(c) = letter {
            out.push(c);
        } else if let Some(m) = MOUSE.iter().find(|m| m.0 == self.key) {
            out.push_str(m.2);
        } else {
            out.push_str(self.key.strip_prefix("Digit").unwrap_or(&self.key));
        }
        out
    }
}

/// The part of a [`Combo`] the media engine polls.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Bind {
    pub vk: u16,
    pub ctrl: bool,
    pub shift: bool,
    pub alt: bool,
}

impl Bind {
    fn modifiers(&self) -> [(bool, u16); 3] {
        [
            (self.ctrl, VK_CONTROL),
            (self.shift, VK_SHIFT),
            (self.alt, VK_ALT),
        ]
    }
}

/// Shortcut settings shared with the engine.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Shortcuts {
    /// Input mode is Push to Talk (instead of voice activity).
    pub ptt: bool,
    pub ptt_key: Option<Bind>,
    /// 20 ms frames the microphone stays open after the key is released.
    pub release_frames: u32,
    pub mute: Option<Bind>,
    pub deafen: Option<Bind>,
}

/// What one poll found.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Polled {
    pub ptt_down: bool,
    /// The mute / deafen shortcut was just pressed.
    pub mute: bool,
    pub deafen: bool,
}

/// Turns key states into hold and press edges.
#[derive(Debug, Default)]
pub struct Poller {
    mute_was: bool,
    deafen_was: bool,
}

impl Poller {
    pub fn poll(&mut self, s: &Shortcuts, down: impl Fn(u16) -> bool) -> Polled {
        let held = |b: &Bind, exact: bool| {
            down(b.vk)
                && b.modifiers().iter().all(|&(wanted, vk)| {
                    if modifier_family(b.vk) == Some(vk) {
                        true
                    } else if exact {
                        down(vk) == wanted
                    } else {
                        !wanted || down(vk)
                    }
                })
        };
        let mute = s.mute.as_ref().is_some_and(|b| held(b, true));
        let deafen = s.deafen.as_ref().is_some_and(|b| held(b, true));
        let out = Polled {
            ptt_down: s.ptt && s.ptt_key.as_ref().is_some_and(|b| held(b, false)),
            mute: mute && !self.mute_was,
            deafen: deafen && !self.deafen_was,
        };
        self.mute_was = mute;
        self.deafen_was = deafen;
        out
    }
}

/// Whether the key is down right now, in any window.
#[cfg(windows)]
pub fn key_down(vk: u16) -> bool {
    use windows_sys::Win32::UI::Input::KeyboardAndMouse::GetAsyncKeyState;
    // SAFETY: takes any virtual-key code by value and only reads state.
    unsafe { GetAsyncKeyState(i32::from(vk)) < 0 }
}

/// No portable global key state here: the app forwards window events.
#[cfg(not(windows))]
pub fn key_down(_vk: u16) -> bool {
    false
}

#[cfg(test)]
mod tests {
    use super::*;
    use iced::keyboard::Modifiers;

    fn press(code: Code, typed: &str, m: Modifiers) -> KeyInput {
        KeyInput::key(code, Some(typed), m, true, false).unwrap()
    }

    #[test]
    fn combos_record_label_and_match() {
        let m = press(Code::KeyM, "m", Modifiers::CTRL | Modifiers::SHIFT);
        let c = Combo::from_input(&m);
        assert_eq!(c.label(), "Ctrl + Shift + M");
        assert!(c.matches(&m));
        assert!(!c.matches(&press(Code::KeyM, "m", Modifiers::CTRL)));
        // A modifier alone is a plain key.
        let rc = press(Code::ControlRight, "", Modifiers::CTRL);
        let c = Combo::from_input(&rc);
        assert!(!c.ctrl);
        assert_eq!(c.label(), "ControlRight");
        assert!(c.matches(&rc));
        // The typed letter wins over the physical position (AZERTY).
        let a = press(Code::KeyQ, "a", Modifiers::empty());
        assert_eq!((a.vk, Combo::from_input(&a).label()), (0x41, "A".into()));
        let one = press(Code::Digit1, "&", Modifiers::empty());
        assert_eq!(Combo::from_input(&one).label(), "1");
        assert!(KeyInput::key(Code::Comma, Some(","), Modifiers::empty(), true, false).is_none());
        let side = KeyInput::mouse(iced::mouse::Button::Back, true).unwrap();
        assert_eq!(Combo::from_input(&side).label(), "Mouse 4");
        // Push to Talk accepts extra modifiers; toggles do not.
        let v = Combo::from_input(&press(Code::KeyV, "v", Modifiers::empty()));
        assert!(v.starts_hold(&press(Code::KeyV, "v", Modifiers::SHIFT)));
        assert!(!v.matches(&press(Code::KeyV, "v", Modifiers::SHIFT)));
    }

    #[test]
    fn poller_holds_and_edges() {
        let s = Shortcuts {
            ptt: true,
            ptt_key: Some(Bind {
                vk: 0x56,
                ctrl: false,
                shift: false,
                alt: false,
            }),
            mute: Some(Bind {
                vk: 0x4D,
                ctrl: true,
                shift: false,
                alt: false,
            }),
            ..Default::default()
        };
        let mut p = Poller::default();
        assert_eq!(p.poll(&s, |_| false), Polled::default());
        assert!(p.poll(&s, |vk| vk == 0x56 || vk == VK_SHIFT).ptt_down);
        // Ctrl+M fires once while held.
        let ctrl_m = |vk: u16| vk == 0x4D || vk == VK_CONTROL;
        assert!(p.poll(&s, ctrl_m).mute);
        assert!(!p.poll(&s, ctrl_m).mute);
        assert!(!p.poll(&s, |_| false).mute);
        assert!(p.poll(&s, ctrl_m).mute);
        // Wrong modifiers do not fire.
        p.poll(&s, |_| false);
        assert!(!p.poll(&s, |vk| ctrl_m(vk) || vk == VK_SHIFT).mute);
        // A modifier bound on its own does not require itself to be off.
        let s = Shortcuts {
            deafen: Some(Bind {
                vk: 0xA3,
                ctrl: false,
                shift: false,
                alt: false,
            }),
            ..Default::default()
        };
        assert!(p.poll(&s, |vk| vk == 0xA3 || vk == VK_CONTROL).deafen);
    }
}

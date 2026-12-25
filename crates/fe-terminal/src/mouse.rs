//! Typed terminal mouse reports. No arbitrary escape-sequence injection:
//! bytes are derived only from a bounded grid location, physical action,
//! keyboard modifiers, and the child-advertised DEC mouse mode.
use super::{Error, KeyModifiers, TerminalModel};
pub use vt100::{MouseProtocolEncoding, MouseProtocolMode};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum MouseButton { Left, Middle, Right }
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum MouseAction {
    Press(MouseButton),
    Release(MouseButton),
    Move(Option<MouseButton>),
    WheelUp, WheelDown, WheelLeft, WheelRight,
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct MouseEvent {
    pub row: u16,
    pub col: u16,
    pub action: MouseAction,
    pub modifiers: KeyModifiers,
}

fn button_code(button: MouseButton) -> u8 {
    match button { MouseButton::Left => 0, MouseButton::Middle => 1, MouseButton::Right => 2 }
}

pub(super) fn encode(
    mode: MouseProtocolMode, encoding: MouseProtocolEncoding,
    rows: u16, cols: u16, event: MouseEvent,
) -> Result<Option<Vec<u8>>, Error> {
    use MouseAction as A;
    use MouseProtocolMode as M;
    use MouseProtocolEncoding as E;
    if event.row >= rows || event.col >= cols { return Err(Error::InvalidInput); }
    let forward = match mode {
        M::None => false,
        M::Press => matches!(event.action, A::Press(_)),
        M::PressRelease => !matches!(event.action, A::Move(_)),
        M::ButtonMotion => !matches!(event.action, A::Move(None)),
        M::AnyMotion => true,
    };
    if !forward { return Ok(None); }
    let released = matches!(event.action, A::Release(_));
    let mut code = match event.action {
        A::Press(button) => button_code(button),
        A::Release(button) => if encoding == E::Sgr { button_code(button) } else { 3 },
        A::Move(button) => 32 + button.map_or(3, button_code),
        A::WheelUp => 64, A::WheelDown => 65,
        A::WheelLeft => 66, A::WheelRight => 67,
    };
    if mode != M::Press {
        code += 4 * u8::from(event.modifiers.shift) + 8 * u8::from(event.modifiers.alt)
            + 16 * u8::from(event.modifiers.ctrl);
    }
    let (col, row) = (u32::from(event.col) + 1, u32::from(event.row) + 1);
    match encoding {
        E::Sgr => Ok(Some(format!("\x1b[<{code};{col};{row}{}", if released { 'm' } else { 'M' }).into_bytes())),
        E::Default if col <= 223 && row <= 223 => Ok(Some(vec![0x1b,b'[',b'M',code + 32,(col + 32) as u8,(row + 32) as u8])),
        E::Utf8 if col <= 2015 && row <= 2015 => {
            let mut result = b"\x1b[M".to_vec();
            for codepoint in [u32::from(code) + 32, col + 32, row + 32] {
                let ch = char::from_u32(codepoint).ok_or(Error::InvalidInput)?;
                let mut utf8 = [0; 4];
                result.extend_from_slice(ch.encode_utf8(&mut utf8).as_bytes());
            }
            Ok(Some(result))
        }
        // Legacy coordinate range is not representable; never clamp to a
        // different cell or fabricate another button/action report.
        _ => Ok(None),
    }
}

impl TerminalModel {
    pub fn mouse_mode(&self) -> MouseProtocolMode { self.parser.screen().mouse_protocol_mode() }
    pub fn mouse_encoding(&self) -> MouseProtocolEncoding { self.parser.screen().mouse_protocol_encoding() }
    pub fn mouse_bytes(&self, event: MouseEvent) -> Result<Option<Vec<u8>>, Error> {
        if self.scrollback_offset() > 0 { return Ok(None); }
        encode(self.mouse_mode(), self.mouse_encoding(), self.size().rows(), self.size().cols(), event)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::TerminalSize;
    fn event(action: MouseAction, col: u16, row: u16) -> MouseEvent {
        MouseEvent { row, col, action, modifiers: KeyModifiers::default() }
    }
    #[test]
    fn child_modes_gate_exact_press_release_motion_wheel_and_modifiers() {
        use MouseAction as A;
        use MouseButton as B;
        let mut model = TerminalModel::new(TerminalSize::new(12, 80).unwrap());
        let at = |a| event(a, 4, 7);
        assert_eq!(model.mouse_bytes(at(A::Press(B::Left))).unwrap(), None);
        model.process(b"\x1b[?9h").unwrap();
        assert_eq!(model.mouse_bytes(at(A::Press(B::Right))).unwrap().unwrap(), b"\x1b[M\x22\x25\x28");
        assert_eq!(model.mouse_bytes(at(A::Release(B::Right))).unwrap(), None);
        assert_eq!(model.mouse_bytes(at(A::WheelDown)).unwrap(), None);
        model.process(b"\x1b[?9l\x1b[?1000h\x1b[?1006h").unwrap();
        let mut press = at(A::Press(B::Middle));
        press.modifiers = KeyModifiers { shift: true, alt: true, ctrl:true };
        assert_eq!(model.mouse_bytes(press).unwrap().unwrap(), b"\x1b[<29;5;8M");
        assert_eq!(model.mouse_bytes(at(A::Release(B::Middle))).unwrap().unwrap(), b"\x1b[<1;5;8m");
        assert_eq!(model.mouse_bytes(at(A::Move(Some(B::Left)))).unwrap(), None);
        assert_eq!(model.mouse_bytes(at(A::WheelUp)).unwrap().unwrap(), b"\x1b[<64;5;8M");
        model.process(b"\x1b[?1000l\x1b[?1002h").unwrap();
        assert_eq!(model.mouse_bytes(at(A::Move(Some(B::Right)))).unwrap().unwrap(), b"\x1b[<34;5;8M");
        assert_eq!(model.mouse_bytes(at(A::Move(None))).unwrap(), None);
        model.process(b"\x1b[?1002l\x1b[?1003h").unwrap();
        assert_eq!(model.mouse_bytes(at(A::Move(None))).unwrap().unwrap(), b"\x1b[<35;5;8M");
        assert_eq!(model.mouse_bytes(event(A::Press(B::Left),80,0)), Err(Error::InvalidInput));
        model.process(b"\x1b[?1003l").unwrap();
        assert_eq!(model.mouse_bytes(at(A::Press(B::Left))).unwrap(), None);
    }
    #[test]
    fn legacy_and_utf8_coordinates_refuse_overflow_and_preserve_release_code() {
        use MouseAction as A;
        use MouseButton as B;
        use MouseProtocolMode as M;
        use MouseProtocolEncoding as E;
        let release = event(A::Release(B::Right), 222, 0);
        assert_eq!(encode(M::PressRelease,E::Default,10,300,release).unwrap().unwrap(), b"\x1b[M\x23\xff!" );
        assert_eq!(encode(M::PressRelease,E::Default,10,300,event(A::Press(B::Left),223,0)).unwrap(),None);
        assert_eq!(encode(M::PressRelease,E::Utf8,10,300,event(A::Press(B::Left),223,0)).unwrap().unwrap(), "\x1b[M \u{100}!".as_bytes());
        assert_eq!(encode(M::AnyMotion,E::Utf8,10,2500,event(A::Move(None),2015,0)).unwrap(), None);
    }
    #[test]
    fn scrolled_history_never_reports_coordinates_to_the_live_child() {
        let mut model = TerminalModel::new(TerminalSize::new(3, 20).unwrap());
        model.process(b"one\r\ntwo\r\nthree\r\nfour\r\nfive\r\n\x1b[?1003h\x1b[?1006h").unwrap();
        model.set_scrollback(2);
        assert!(model.scrollback_offset()>0);
        let click = event(MouseAction::Press(MouseButton::Left),0,0);
        assert_eq!(model.mouse_bytes(click).unwrap(),None);
        assert!(model.scrollback_offset()>0);
        model.set_scrollback(0);
        assert_eq!(model.mouse_bytes(click).unwrap().unwrap(), b"\x1b[<0;1;1M");
    }
}

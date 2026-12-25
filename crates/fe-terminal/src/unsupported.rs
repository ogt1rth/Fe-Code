use crate::*;

pub struct TerminalSession {
    _private: (),
}
impl TerminalSession {
    pub fn start_user_shell(
        _: &std::path::Path,
        _: TerminalSize,
        consent: LaunchConsent,
    ) -> Result<Self, Error> {
        if consent == LaunchConsent::Denied {
            return Err(Error::Denied);
        }
        Err(Error::Unsupported)
    }
    pub fn start_profile(_: &crate::ShellLaunch, _: TerminalSize, consent: LaunchConsent) -> Result<Self, Error> {
        if consent == LaunchConsent::Denied { Err(Error::Denied) } else { Err(Error::Unsupported) }
    }
    pub fn poll(&mut self) -> bool {
        false
    }
    pub(crate) fn poll_chunks(&mut self, _: usize) -> bool {
        false
    }
    // Unconstructible via public launch API; platform stubs report unsupported.
    pub fn model(&self) -> &TerminalModel {
        unreachable!("PTY unsupported")
    }
    pub fn integration(&self)->Option<&ShellIntegration>{None}
    pub fn status(&self) -> &SessionStatus {
        unreachable!("PTY unsupported")
    }
    pub fn resize(&mut self, _: TerminalSize) -> Result<(), Error> {
        Err(Error::Unsupported)
    }
    pub fn send_key(&mut self, _: TerminalKey) -> Result<(), Error> {
        Err(Error::Unsupported)
    }
    pub fn send_text(&mut self, _: &str) -> Result<(), Error> {
        Err(Error::Unsupported)
    }
    pub fn paste_text(&mut self, _: &str) -> Result<(), Error> {
        Err(Error::Unsupported)
    }
    pub fn paste_reviewed(&mut self, _: &PasteReview, _: bool) -> Result<(), Error> {
        Err(Error::Unsupported)
    }
    pub fn send_mouse(&mut self, _: MouseEvent) -> Result<(), Error> {
        Err(Error::Unsupported)
    }
    pub fn set_scrollback(&mut self, _: usize) {}
    pub fn close(&mut self) {}
}

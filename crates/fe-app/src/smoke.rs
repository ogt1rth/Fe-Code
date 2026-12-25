//! Enabled only by the explicit gui-smoke feature, not part of the release UI.
//! Drives the same native window and input handlers as the production editor.
use super::*;
pub struct Smoke {
    frame: usize,
    large: bool,
    file: PathBuf,
    _temp: tempfile::TempDir,
}
impl Smoke {
    pub fn create(large: bool) -> std::io::Result<Self> {
        let temp = tempfile::tempdir()?;
        let file = temp.path().join("smoke.rs");
        std::fs::write(
            &file,
            if large {
                "abcdefghijklmnopqrstuvwxyz\n".repeat(4000) + "FINISH"
            } else {
                String::new()
            },
        )?;
        Ok(Self {
            frame: 0,
            large,
            file,
            _temp: temp,
        })
    }
    pub fn path(&self) -> PathBuf {
        self.file.clone()
    }
    pub fn input(&mut self, raw: &mut egui::RawInput) {
        self.frame += 1;
        let key = |raw: &mut egui::RawInput, key: Key, mods: Modifiers| {
            raw.modifiers = mods;
            for pressed in [true, false] {
                raw.events.push(egui::Event::Key {
                    key,
                    physical_key: None,
                    pressed,
                    repeat: false,
                    modifiers: mods,
                })
            }
        };
        if self.large {
            match self.frame {
                3 => key(raw, Key::End, Modifiers::COMMAND),
                4 => {
                    for _ in 0..7 {
                        key(raw, Key::ArrowLeft, Modifiers::SHIFT)
                    }
                }
                5 => raw.events.push(egui::Event::Text(" ✓".into())),
                6 => key(raw, Key::S, Modifiers::COMMAND),
                8 => {
                    let expected = "abcdefghijklmnopqrstuvwxyz\n".repeat(3999)
                        + "abcdefghijklmnopqrstuvwxyz ✓";
                    assert_eq!(
                        std::fs::read_to_string(&self.file).unwrap(),
                        expected,
                        "viewport selection/edit did not survive save"
                    );
                    println!("FE_CODE_VIEWPORT_SMOKE_PASS: jumped to final row, selected across a newline and replaced/saved exact 108 KB fixture");
                }
                _ => {}
            }
            return;
        }
        match self.frame {
            4 => raw
                .events
                .push(egui::Event::Text("fn main() { /* Fe Code ⚙ */ }".into())),
            6 => key(raw, Key::S, Modifiers::COMMAND),
            8 => {
                assert_eq!(
                    std::fs::read_to_string(&self.file).unwrap(),
                    "fn main() { /* Fe Code ⚙ */ }",
                    "native text insertion + Cmd/Ctrl+S did not save"
                );
                println!("FE_CODE_NATIVE_SMOKE_PASS: real window + editor input + command handler + disk round trip");
            }
            _ => {}
        }
    }
    pub fn finished(&self) -> bool {
        self.frame >= 8
    }
}
use eframe::egui::Modifiers;

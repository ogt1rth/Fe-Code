//! Fe Code keybinding resolution follows the pinned Code-OSS KeybindingResolver
//! precedence, chord matching and removal semantics for the supported subset.
//! Copyright (c) Microsoft Corporation. See LICENSE-Code-OSS.txt and README.md.
//! This is a pure resolver; callers are responsible for scope, input handling,
//! chord timeout and explicit action dispatch. No global shortcuts or execution.
#![forbid(unsafe_code)]
mod context;
pub use context::{Context, Value, When};

use std::{collections::HashMap, fmt, str::FromStr};
const MAX_CHORDS: usize = 8;
const MAX_BINDINGS: usize = 4096;
const MAX_CANDIDATES: usize = 256;

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Error(String);
impl Error {
    pub(crate) fn new(msg: impl Into<String>) -> Self {
        Self(msg.into())
    }
}
impl fmt::Display for Error {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.0)
    }
}
impl std::error::Error for Error {}

#[derive(Clone, Debug, Eq, PartialEq, Hash)]
pub struct Chord {
    modifiers: u8,
    key: String,
}
impl Chord {
    pub fn parse(label: &str) -> Result<Self, Error> {
        if label.is_empty()
            || label.len() > 64
            || label.chars().any(char::is_whitespace)
            || (label.starts_with('+') && label != "+")
        {
            return Err(Error::new("invalid chord"));
        }
        let lower = label.to_ascii_lowercase();
        let (prefix, last) = if lower == "+" {
            ("", "plus")
        } else if let Some(s) = lower.strip_suffix("++") {
            (s, "plus")
        } else {
            lower.rsplit_once('+').unwrap_or(("", lower.as_str()))
        };
        let mut modifiers = 0;
        for value in prefix.split('+').filter(|_| !prefix.is_empty()) {
            let bit = modifier(value).ok_or_else(|| Error::new("invalid chord modifier"))?;
            if modifiers & bit != 0 {
                return Err(Error::new("duplicate chord modifier"));
            }
            modifiers |= bit;
        }
        let key = normal_key(last).ok_or_else(|| Error::new("unsupported dispatch key"))?;
        if let Some(bit) = modifier(last) {
            // Single modifier chord can be used as one step of a sequence,
            // though the first UI adapter may not emit such dispatch events.
            if modifiers != 0 || bit == 0 {
                return Err(Error::new("modifier-only step cannot have other modifiers"));
            }
        }
        Ok(Self { modifiers, key })
    }
    pub fn ctrl(&self) -> bool {
        self.modifiers & 1 != 0
    }
    pub fn shift(&self) -> bool {
        self.modifiers & 2 != 0
    }
    pub fn alt(&self) -> bool {
        self.modifiers & 4 != 0
    }
    pub fn meta(&self) -> bool {
        self.modifiers & 8 != 0
    }
    pub fn key(&self) -> &str {
        &self.key
    }
}
fn modifier(s: &str) -> Option<u8> {
    Some(match s {
        "ctrl" | "control" => 1,
        "shift" => 2,
        "alt" | "option" => 4,
        "cmd" | "command" | "meta" | "super" | "win" => 8,
        _ => return None,
    })
}
fn normal_key(s: &str) -> Option<String> {
    let named = match s {
        "esc" => "escape",
        "return" => "enter",
        "leftarrow" => "left",
        "rightarrow" => "right",
        "uparrow" => "up",
        "downarrow" => "down",
        "spacebar" => "space",
        "pgup" => "pageup",
        "pgdn" => "pagedown",
        "del" => "delete",
        "control" => "ctrl",
        "option" => "alt",
        "command" | "meta" | "super" | "win" => "cmd",
        "equal" => "=",
        "minus" => "-",
        "comma" => ",",
        "period" => ".",
        "slash" => "/",
        "backslash" => "\\",
        "semicolon" => ";",
        "quote" => "'",
        "backquote" => "`",
        "bracketleft" => "[",
        "bracketright" => "]",
        other => other,
    };
    let common = [
        "escape",
        "enter",
        "left",
        "right",
        "up",
        "down",
        "space",
        "pageup",
        "pagedown",
        "home",
        "end",
        "tab",
        "backspace",
        "delete",
        "insert",
        "pause",
        "capslock",
        "numlock",
        "scrolllock",
        "printscreen",
        "ctrl",
        "shift",
        "alt",
        "cmd",
        "plus",
    ];
    if let Some(n) = named
        .strip_prefix('f')
        .and_then(|value| value.parse::<u8>().ok())
        .filter(|n| (1..=24).contains(n))
    {
        return Some(format!("f{n}"));
    }
    if common.contains(&named) || named.len() == 1 && named.as_bytes()[0].is_ascii_graphic() {
        Some(named.to_owned())
    } else {
        None
    }
}
impl FromStr for Chord {
    type Err = Error;
    fn from_str(s: &str) -> Result<Self, Self::Err> {
        Self::parse(s)
    }
}
impl fmt::Display for Chord {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        for (flag, label) in [
            (self.ctrl(), "ctrl+"),
            (self.shift(), "shift+"),
            (self.alt(), "alt+"),
            (self.meta(), "cmd+"),
        ] {
            if flag {
                f.write_str(label)?;
            }
        }
        f.write_str(&self.key)
    }
}
pub fn parse_sequence(keys: &str) -> Result<Vec<Chord>, Error> {
    if keys.len() > 512 {
        return Err(Error::new("keybinding too long"));
    }
    let mut out = vec![];
    for chord in keys.split_whitespace() {
        if out.len() == MAX_CHORDS {
            return Err(Error::new("too many chords"));
        }
        out.push(Chord::parse(chord)?);
    }
    Ok(out)
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Binding {
    chords: Vec<Chord>,
    command: String,
    when: When,
    bubble: bool,
}
impl Binding {
    /// Empty key sequences declare an unbound command or (with a -command)
    /// target all default keybindings. The empty command is an explicit no-op.
    pub fn new(keys: &str, command: &str, when: &str) -> Result<Self, Error> {
        let (command, bubble) = command
            .strip_prefix('^')
            .map_or((command, false), |s| (s, true));
        if command.len() > 256
            || command.chars().any(|c| c.is_whitespace() || c.is_control())
            || command == "-"
            || command.starts_with('^')
        {
            return Err(Error::new("invalid command id"));
        }
        if bubble && command.starts_with('-') {
            return Err(Error::new("cannot bubble a removal"));
        }
        Ok(Self {
            chords: parse_sequence(keys)?,
            command: command.to_owned(),
            when: When::parse(when)?,
            bubble,
        })
    }
    /// Build a rule whose contributed condition may only narrow a mandatory
    /// native guard. The source and guard never share a parser input.
    pub fn guarded_booleans(
        keys: &str,
        command: &str,
        condition: &str,
        allowed_contexts: &[&str],
        guard: &When,
    ) -> Result<Self, Error> {
        let mut binding = Self::new(keys, command, "")?;
        binding.when = When::guarded_booleans(condition, allowed_contexts, guard)?;
        Ok(binding)
    }
    pub fn chords(&self) -> &[Chord] {
        &self.chords
    }
    pub fn command(&self) -> &str {
        &self.command
    }
    pub fn when(&self) -> &When {
        &self.when
    }
    pub fn bubble(&self) -> bool {
        self.bubble
    }
    fn removal_target(&self) -> Option<&str> {
        self.command.strip_prefix('-')
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Resolution<'a> {
    NoMatch,
    MoreChords(&'a Binding),
    Found(&'a Binding),
}
/// Code-OSS keybinding resolver port of resolution and removal semantics:
/// removal rules are gathered by command ID, defaults are removed by prefix and
/// implication (not user bindings), and matching registrations are considered
/// from last to first. Lookup omits a prior binding only if later conditions
/// wholly include it AND one chord sequence is the prefix of the other.
#[derive(Clone, Debug)]
pub struct Resolver {
    bindings: Vec<Binding>,
    by_first: HashMap<Chord, Vec<usize>>,
    lookup: HashMap<String, Vec<usize>>,
}
impl Resolver {
    pub fn new(defaults: Vec<Binding>, overrides: Vec<Binding>) -> Result<Self, Error> {
        if defaults
            .len()
            .checked_add(overrides.len())
            .is_none_or(|n| n > MAX_BINDINGS)
        {
            return Err(Error::new("too many keybinding rules"));
        }
        let combined: Vec<_> = defaults
            .into_iter()
            .map(|b| (b, true))
            .chain(overrides.into_iter().map(|b| (b, false)))
            .collect();
        let mut removals: HashMap<String, Vec<&Binding>> = HashMap::new();
        for (b, _) in &combined {
            if let Some(target) = b.removal_target() {
                let entries = removals.entry(target.into()).or_default();
                if entries.len() >= MAX_CANDIDATES {
                    return Err(Error::new("too many removals for one command"));
                }
                entries.push(b);
            }
        }
        let bindings = combined
            .iter()
            .filter(|(item, is_default)| {
                if item.removal_target().is_some() {
                    return false;
                }
                if !*is_default {
                    return true;
                }
                !removals.get(item.command()).is_some_and(|entries| {
                    entries.iter().any(|rule| {
                        item.chords.starts_with(&rule.chords) && item.when.implies(&rule.when)
                    })
                })
            })
            .map(|(item, _)| item.clone())
            .collect::<Vec<_>>();
        let mut by_first: HashMap<Chord, Vec<usize>> = HashMap::new();
        let mut shadowed = vec![false; bindings.len()];
        for (id, item) in bindings.iter().enumerate() {
            if item.chords.is_empty() || item.when.is_never() {
                continue;
            }
            let conflicts = by_first.entry(item.chords[0].clone()).or_default();
            if conflicts.len() >= MAX_CANDIDATES {
                return Err(Error::new("too many keybindings sharing first chord"));
            }
            for prev_id in conflicts.iter().copied() {
                let prev = &bindings[prev_id];
                if prev.command != item.command
                    && (prev.chords.starts_with(&item.chords)
                        || item.chords.starts_with(&prev.chords))
                    && prev.when.implies(&item.when)
                {
                    shadowed[prev_id] = true;
                }
            }
            conflicts.push(id);
        }
        let mut lookup: HashMap<String, Vec<usize>> = HashMap::new();
        for (id, b) in bindings.iter().enumerate() {
            if !shadowed[id] && !b.chords.is_empty() && !b.when.is_never() && !b.command.is_empty()
            {
                lookup.entry(b.command.clone()).or_default().push(id);
            }
        }
        Ok(Self {
            bindings,
            by_first,
            lookup,
        })
    }
    pub fn bindings(&self) -> &[Binding] {
        &self.bindings
    }
    /// `pressed` includes the current keypress and any previous chord steps.
    /// A wrong follow-up has no match; it doesn't silently execute a shorter
    /// conflicting binding or the new step as another command.
    pub fn resolve<'a>(&'a self, context: &Context, pressed: &[Chord]) -> Resolution<'a> {
        if pressed.is_empty() || pressed.len() > MAX_CHORDS {
            return Resolution::NoMatch;
        }
        let Some(candidates) = self.by_first.get(&pressed[0]) else {
            return Resolution::NoMatch;
        };
        for id in candidates.iter().rev() {
            let binding = &self.bindings[*id];
            if binding.chords.starts_with(pressed) && binding.when.evaluate(context) {
                return if binding.chords.len() == pressed.len() {
                    Resolution::Found(binding)
                } else {
                    Resolution::MoreChords(binding)
                };
            }
        }
        Resolution::NoMatch
    }
    pub fn lookup_keybindings(&self, command: &str) -> Vec<&Binding> {
        self.lookup
            .get(command)
            .map(|items| items.iter().rev().map(|id| &self.bindings[*id]).collect())
            .unwrap_or_default()
    }
    pub fn lookup_primary(
        &self,
        command: &str,
        context: &Context,
        enforce: bool,
    ) -> Option<&Binding> {
        let items = self.lookup.get(command)?;
        items
            .iter()
            .rev()
            .map(|id| &self.bindings[*id])
            .find(|b| b.when.evaluate(context))
            .or_else(|| (!enforce).then(|| &self.bindings[*items.last().expect("nonempty lookup")]))
    }
}
/// UI helper: explicit caller reset on focus loss, cancel or timeout.
#[derive(Clone, Debug, Default)]
pub struct ChordState {
    pending: Vec<Chord>,
}
impl ChordState {
    pub fn pending(&self) -> &[Chord] {
        &self.pending
    }
    pub fn reset(&mut self) {
        self.pending.clear()
    }
    pub fn feed<'a>(
        &mut self,
        resolver: &'a Resolver,
        context: &Context,
        key: Chord,
    ) -> Resolution<'a> {
        self.pending.push(key);
        let result = resolver.resolve(context, &self.pending);
        if !matches!(result, Resolution::MoreChords(_)) {
            self.reset();
        }
        result
    }
}

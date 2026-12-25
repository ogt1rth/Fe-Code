//! Inert, bounded editor font requests. Family names are never paths.
use std::sync::{Arc,OnceLock};

pub const MAX_FONT_FAMILY_BYTES:usize=512;
pub const DEFAULT_FONT_FAMILY:&str=if cfg!(target_os="macos"){ "Menlo, Monaco, 'Courier New', monospace" }
    else if cfg!(windows){ "Consolas, 'Courier New', monospace" } else { "'Droid Sans Mono', monospace" };

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct FontFamilies { raw:Arc<str>, names:Arc<[String]> }
impl Default for FontFamilies {
    fn default()->Self{static DEFAULT:OnceLock<FontFamilies>=OnceLock::new();DEFAULT.get_or_init(||Self::parse(DEFAULT_FONT_FAMILY).unwrap()).clone()}
}
impl FontFamilies {
    pub fn raw(&self)->&str{&self.raw}
    pub fn names(&self)->&[String]{&self.names}
    pub fn parse(raw:&str)->Option<Self>{
        if raw.len()>MAX_FONT_FAMILY_BYTES || raw.chars().any(|c|c.is_control()||matches!(c,'/'|'\\'|':'|'('|')'|'{'|'}'|';')) {return None;}
        let mut names=vec![];let mut item=String::new();let mut quote=None;
        for c in raw.chars().chain(std::iter::once(',')) {
            if let Some(q)=quote { if c==q{quote=None}else{item.push(c)} }
            else if matches!(c,'\''|'"'){quote=Some(c)}
            else if c==','{ let name=item.trim();
                if !name.is_empty(){ if name.len()>128||names.len()>=16{return None} names.push(name.to_ascii_lowercase()); }
                item.clear();
            }else{item.push(c)}
        }
        if quote.is_some(){return None}
        Some(Self{raw:Arc::from(raw),names:names.into()})
    }
}

#[derive(Clone,Copy,Debug,Default,Eq,PartialEq)]
pub enum FontWeight{#[default] Normal,Bold,Number(u16)}
impl FontWeight {
    pub fn number(self)->u16{match self{Self::Normal=>400,Self::Bold=>700,Self::Number(n)=>n}}
    pub fn parse(s:&str)->Option<Self>{match s{"normal"=>Some(Self::Normal),"bold"=>Some(Self::Bold),_=>{
        if s.is_empty()||s.len()>4||s.starts_with('0')||!s.bytes().all(|b|b.is_ascii_digit()){return None}
        s.parse().ok().filter(|v| (1..=1000).contains(v)).map(Self::Number)
    }}}
    pub(super) fn json(v:&serde_json::Value)->Option<Self>{if let Some(s)=v.as_str(){Self::parse(s)}else{
        v.as_u64().filter(|n|(1..=1000).contains(n)).map(|n|Self::Number(n as u16))}}
}
impl std::fmt::Display for FontWeight{fn fmt(&self,f:&mut std::fmt::Formatter<'_>)->std::fmt::Result{match self{Self::Normal=>f.write_str("normal"),Self::Bold=>f.write_str("bold"),Self::Number(n)=>n.fmt(f)}}}

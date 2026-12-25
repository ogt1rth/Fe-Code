//! A typeface enters only the choosing native window, after a second explicit
//! review action. Disk paths never enter the editor font-family resolver.
use super::*;
use std::{path::Path, sync::Arc};

const MAX_FACES_PER_COLLECTION:u32=16;
const MAX_INSTALLED:usize=4;
const MAX_SESSION_BYTES:usize=8*1024*1024;

#[derive(Clone,Debug)]
pub(crate) struct Choice { pub(crate) family:String, pub(crate) weight:u16, index:u32 }
pub(crate) struct Review { bytes:Arc<[u8]>, pub(crate) faces:Vec<Choice> }
impl Review {
    pub(crate) fn read(path:&Path)->Result<Self,String>{
        let bytes=fe_settings::read_selected_font(path).map_err(|e|e.to_string())?;
        Self::parse(bytes)
    }
    fn parse(bytes:Vec<u8>)->Result<Self,String>{
        if bytes.len()>fe_settings::MAX_IMPORTED_FONT_BYTES || !matches!(bytes.get(..4),Some(b"\x00\x01\x00\x00"|b"true"|b"OTTO"|b"ttcf")){
            return Err("Choose an uncompressed OpenType or TrueType font, at most 4 MiB".into())
        }
        let n=ttf_parser::fonts_in_collection(&bytes).unwrap_or(1);
        if !(1..=MAX_FACES_PER_COLLECTION).contains(&n){return Err("Font collections must contain 1–16 faces".into())}
        let mut faces=Vec::new();
        for index in 0..n{
            let Ok(face)=ttf_parser::Face::parse(&bytes,index)else{continue};
            if face.is_italic() || face.is_oblique() || !['A','m','0'].into_iter().all(|c| face.glyph_index(c).and_then(|id|face.glyph_bounding_box(id)).is_some()){continue}
            let Some(family)=[ttf_parser::name_id::TYPOGRAPHIC_FAMILY,ttf_parser::name_id::FAMILY].into_iter().find_map(|id|
                face.names().into_iter().filter(|n|n.name_id==id && n.name.len()<=512).filter_map(|n|n.to_string()).find(|s|valid_name(s))
            )else{continue};
            let weight=face.weight().to_number();
            if (1..=1000).contains(&weight) && !faces.iter().any(|f:&Choice|f.family.eq_ignore_ascii_case(&family)&&f.weight==weight){
                faces.push(Choice{family,weight,index});
            }
        }
        if faces.is_empty(){return Err("No usable upright text face with a distinct family name was found".into())}
        Ok(Self{bytes:bytes.into(),faces})
    }
}
fn valid_name(s:&str)->bool {
    !s.is_empty() && s.len()<=128 && s.trim()==s && !s.contains([',','\'','"']) &&
        fe_settings::FontFamilies::parse(s).is_some_and(|list|list.names().len()==1) &&
        !SPECS.iter().any(|spec|spec.names.iter().any(|v|v.eq_ignore_ascii_case(s))) &&
        !["monospace","serif","sans-serif","cursive","fantasy","system-ui"].iter().any(|v|v.eq_ignore_ascii_case(s))
}
#[derive(Clone)]
struct Entry { choice:Choice, bytes:Arc<[u8]>, alias:String }
#[derive(Clone,Default)]
struct Catalog(Vec<Entry>);
fn key()->egui::Id{egui::Id::new("fe.editor.reviewed-fonts")}
pub(crate) fn install(c:&egui::Context,review:&Review,selected:usize)->Result<(),String>{
    let choice=review.faces.get(selected).ok_or("Select a reviewed face")?.clone();
    c.data_mut(|d|->Result<(),String>{
        let cat=d.get_temp_mut_or_default::<Catalog>(key());
        if cat.0.iter().any(|e|e.choice.family.eq_ignore_ascii_case(&choice.family)&&e.choice.weight==choice.weight){return Err("That family and weight is already available in this window".into())}
        if cat.0.len()>=MAX_INSTALLED || review.bytes.len()+cat.0.iter().map(|e|e.bytes.len()).sum::<usize>()>MAX_SESSION_BYTES{return Err("Window font limit reached (4 faces or 8 MiB); no font was added".into())}
        let alias=format!("fe.editor.reviewed.{}",cat.0.len());
        cat.0.push(Entry{choice,bytes:review.bytes.clone(),alias});Ok(())
    })?;
    super::publish(c);
    Ok(())
}
pub(super) fn alias_for(c:&egui::Context,name:&str,target:u16)->Option<String>{
    c.data(|d|d.get_temp::<Catalog>(key())).and_then(|cat|cat.0.iter()
        .filter(|e|e.choice.family.eq_ignore_ascii_case(name)).min_by_key(|e|rank(e.choice.weight,target)).map(|e|e.alias.clone()))
}
pub(super) fn add_to(c:&egui::Context,defs:&mut FontDefinitions,fallback:&[String]){
    let Some(cat)=c.data(|d|d.get_temp::<Catalog>(key()))else{return};
    for entry in cat.0 {
        if defs.font_data.contains_key(&entry.alias){continue}
        let mut data=FontData::from_owned(entry.bytes.as_ref().to_vec());data.index=entry.choice.index;
        defs.font_data.insert(entry.alias.clone(),data);
        let chain=std::iter::once(entry.alias.clone()).chain(fallback.iter().cloned()).collect();
        defs.families.insert(FontFamily::Name(entry.alias.into()),chain);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn untrusted_or_inappropriate_font_inputs_never_become_a_face() {
        for data in [vec![],b"wOFFignored".to_vec(),b"OTTOoops".to_vec(),b"ttcf\x00\x01\x00\x00\x00\x00\x00\x11".to_vec()]{
            assert!(Review::parse(data).is_err());
        }
        for name in ["A,B","../../foo","system-ui","monospace","Quoted'Name",""]{assert!(!valid_name(name));}
    }
}

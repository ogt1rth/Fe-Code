//! Fixed OS font catalog: never interpolate a setting into a path or search
//! user folders. Font bytes stay on the machine; only metadata/code ships.
use eframe::egui::{self, FontData, FontDefinitions, FontFamily, FontId};
use fe_settings::Settings;
#[path="editor_font_import.rs"] pub(crate) mod imported;
use std::{fs::File, io::Read, sync::{OnceLock, atomic::{AtomicBool, Ordering}}, time::Duration};

const MAX_FONT:usize=8*1024*1024;
struct Spec { key:&'static str, names:&'static [&'static str], files:&'static [&'static str] }
#[cfg(target_os="macos")]
const SPECS:&[Spec]=&[
    Spec{key:"menlo",names:&["menlo","monospace"],files:&["/System/Library/Fonts/Menlo.ttc"]},
    Spec{key:"monaco",names:&["monaco"],files:&["/System/Library/Fonts/Monaco.ttf"]},
    Spec{key:"courier",names:&["courier new"],files:&["/System/Library/Fonts/Supplemental/Courier New.ttf","/System/Library/Fonts/Supplemental/Courier New Bold.ttf"]},
];
#[cfg(windows)]
const SPECS:&[Spec]=&[
    Spec{key:"consolas",names:&["consolas","monospace"],files:&[r"C:\Windows\Fonts\consola.ttf",r"C:\Windows\Fonts\consolab.ttf"]},
    Spec{key:"courier",names:&["courier new"],files:&[r"C:\Windows\Fonts\cour.ttf",r"C:\Windows\Fonts\courbd.ttf"]},
];
#[cfg(not(any(target_os="macos",windows)))]
const SPECS:&[Spec]=&[
    Spec{key:"droid",names:&["droid sans mono"],files:&["/usr/share/fonts/truetype/droid/DroidSansMono.ttf"]},
    Spec{key:"dejavu",names:&["dejavu sans mono","monospace"],files:&["/usr/share/fonts/truetype/dejavu/DejaVuSansMono.ttf","/usr/share/fonts/truetype/dejavu/DejaVuSansMono-Bold.ttf"]},
    Spec{key:"liberation",names:&["liberation mono","courier new"],files:&["/usr/share/fonts/truetype/liberation2/LiberationMono-Regular.ttf","/usr/share/fonts/truetype/liberation2/LiberationMono-Bold.ttf"]},
];

struct Blob { bytes:Box<[u8]>, faces:Vec<(u32,u16)> }
#[derive(Default)]
struct Slot { data:OnceLock<Vec<Blob>>, started:AtomicBool }
fn slots()->&'static [Slot] {
    static SLOTS:OnceLock<Vec<Slot>>=OnceLock::new();
    SLOTS.get_or_init(||(0..SPECS.len()).map(|_|Slot::default()).collect())
}
fn bytes(path:&str)->Option<Box<[u8]>>{
    let file=File::open(path).ok()?;let m=file.metadata().ok()?;
    if !m.is_file()||m.len()>MAX_FONT as u64{return None}
    let mut data=Vec::with_capacity(m.len() as usize);
    file.take((MAX_FONT+1) as u64).read_to_end(&mut data).ok()?;
    (data.len()<=MAX_FONT).then(||data.into_boxed_slice())
}
fn load(i:usize)->Vec<Blob>{
    SPECS[i].files.iter().filter_map(|path|{
        let bytes=bytes(path)?;
        let n=ttf_parser::fonts_in_collection(&bytes).unwrap_or(1).min(32);
        let faces=(0..n).filter_map(|index|{
            let face=ttf_parser::Face::parse(&bytes,index).ok()?;
            (!face.is_italic()&&!face.is_oblique()).then_some((index,face.weight().to_number()))
        }).collect::<Vec<_>>();
        (!faces.is_empty()).then_some(Blob{bytes,faces})
    }).collect()
}
fn installed(i:usize,c:&egui::Context)->Option<&'static Vec<Blob>>{
    let slot=&slots()[i];
    if let Some(data)=slot.data.get(){return Some(data)}
    if !slot.started.swap(true,Ordering::AcqRel){
        let ctx=c.clone();
        if std::thread::Builder::new().name("fe-editor-font".into()).spawn(move||{
            slot.data.get_or_init(||load(i));ctx.request_repaint();
        }).is_err(){let _=slot.data.set(vec![]);}
    }
    // A second window may have requested the same process-wide slot.
    c.request_repaint_after(Duration::from_millis(40));None
}
fn rank(weight:u16,target:u16)->(u8,u16){
    let pass=if (400..=500).contains(&target){
        if (target..=500).contains(&weight){0}else if weight<target{1}else{2}
    }else if (target<400&&weight<=target)||(target>500&&weight>=target){0}else{1};
    (pass,weight.abs_diff(target))
}
fn alias(spec:&Spec,blob:usize,index:u32)->String{format!("fe.editor.face.{}.{}.{}",spec.key,blob,index)}
fn face(bytes:&'static [u8],index:u32)->FontData{let mut f=FontData::from_static(bytes);f.index=index;f}
/// Only the already-used default UI/editor resources are read at startup.
pub(crate) fn base(defs:&mut FontDefinitions){
    #[cfg(target_os="macos")] {
        static UI:OnceLock<Option<Box<[u8]>>>=OnceLock::new();
        if let Some(data)=UI.get_or_init(||bytes("/System/Library/Fonts/SFNS.ttf")) {
            defs.font_data.insert("system-ui".into(),FontData::from_static(data));
            defs.families.entry(FontFamily::Proportional).or_default().insert(0,"system-ui".into());
        }
        let data=slots()[0].data.get_or_init(||load(0));
        if let Some((b,index))=data.iter().flat_map(|b| b.faces.iter().map(move |(index,weight)|(b,*index,*weight)))
            .min_by_key(|(_,_,w)|rank(*w,400)).map(|(b,index,_)|(b,index)){
            defs.font_data.insert("system-editor".into(),face(&b.bytes,index));
            defs.families.entry(FontFamily::Monospace).or_default().insert(0,"system-editor".into());
        }
    }
    #[cfg(not(target_os="macos"))] let _=defs;
}
fn publish(c:&egui::Context){
    let mut defs=c.fonts(|f|f.with_definitions(Clone::clone));
    let fallback=defs.families.get(&FontFamily::Monospace).cloned().unwrap_or_default();
    for (i,slot) in slots().iter().enumerate(){
        let Some(blobs)=slot.data.get()else{continue};
        for (bi,b) in blobs.iter().enumerate(){for &(index,_) in &b.faces{
            let name=alias(&SPECS[i],bi,index);
            if defs.font_data.contains_key(&name){continue}
            defs.font_data.insert(name.clone(),face(&b.bytes,index));
            let mut chain=Vec::with_capacity(fallback.len()+1);chain.push(name.clone());chain.extend(fallback.iter().cloned());
            defs.families.insert(FontFamily::Name(name.into()),chain);
        }}
    }
    imported::add_to(c,&mut defs,&fallback);
    c.set_fonts(defs);c.request_repaint();
}
pub(crate) fn id(c:&egui::Context,prefs:&Settings,size:f32)->FontId{
    let weight=prefs.font_weight.number();
    // The normal pinned Mac default is already the workbench's installed Menlo.
    if cfg!(target_os="macos") && prefs.font_family.raw()==fe_settings::DEFAULT_FONT_FAMILY && weight==400 {return FontId::monospace(size)}
    for name in prefs.font_family.names().iter().map(String::as_str).chain(std::iter::once("monospace")){
        if let Some(alias)=imported::alias_for(c,name,weight){
            let family=FontFamily::Name(alias.into());
            if c.fonts(|f|f.with_definitions(|defs|defs.families.contains_key(&family))){return FontId::new(size,family)}
            publish(c);return FontId::monospace(size)
        }
        let Some(i)=SPECS.iter().position(|s|s.names.contains(&name))else{continue};
        let Some(blobs)=installed(i,c)else{continue};
        let chosen=blobs.iter().enumerate().flat_map(|(bi,b)|b.faces.iter().map(move|&(index,w)|(bi,index,w))).min_by_key(|t|rank(t.2,weight));
        if let Some((bi,index,_))=chosen {
            let family=FontFamily::Name(alias(&SPECS[i],bi,index).into());
            if c.fonts(|f|f.with_definitions(|defs|defs.families.contains_key(&family))){return FontId::new(size,family)}
            publish(c);return FontId::monospace(size)
        }
    }
    FontId::monospace(size)
}

/// Report the physical first face actually installed in egui, not the first
/// name in a request. Cache metadata: no parsing or disk read per Settings row.
pub(crate) fn label(c:&egui::Context,prefs:&Settings)->String{
    let family=id(c,prefs,prefs.font_size).family;
    let key=c.fonts(|f|f.with_definitions(|defs|defs.families.get(&family).and_then(|v|v.first()).cloned()));
    let Some(key)=key else{return "Built-in monospace fallback".into()};
    let token=egui::Id::new("fe.editor.actual.face").with(&key);
    if let Some(value)=c.data(|d|d.get_temp::<String>(token)){return value}
    let label=c.fonts(|f|f.with_definitions(|defs|{
        let data=defs.font_data.get(&key)?;
        let parsed=ttf_parser::Face::parse(&data.font,data.index).ok()?;
        let name=[ttf_parser::name_id::TYPOGRAPHIC_FAMILY,ttf_parser::name_id::FAMILY].into_iter()
            .find_map(|id|parsed.names().into_iter().filter(|n|n.name_id==id).find_map(|n|n.to_string()))
            .unwrap_or_else(||key.clone());
        Some(format!("{name} · {}",parsed.weight().to_number()))
    })).unwrap_or(key);
    c.data_mut(|d|d.insert_temp(token,label.clone()));label
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn weight_selection_follows_real_css_face_search_order() {
        let weights=[300u16,400,700,900];
        for (target,answer) in [(100,300),(350,300),(400,400),(450,400),(500,400),(501,700),(800,900),(1000,900)] {
            assert_eq!(weights.into_iter().min_by_key(|w|rank(*w,target)),Some(answer));
        }
    }
}

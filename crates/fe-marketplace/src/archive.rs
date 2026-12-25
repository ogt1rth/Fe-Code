//! Strict bounded ZIP32 reader. No generic archive extraction, path/mode
//! restoration, ZIP64, encryption, arbitrary compression, or symlinks.
use super::*;
use flate2::bufread::DeflateDecoder;
use serde::Deserialize;
use std::{collections::{HashMap,HashSet},io::Read};
use unicode_normalization::UnicodeNormalization;

const MAX_SINGLE:usize=32*1024*1024;
const MAX_MANIFEST:usize=1024*1024;
const MAX_LICENSE:usize=64*1024;
const MAX_PREFIX_BYTES:usize=16*1024*1024;

pub(crate) struct FileData{pub path:PathBuf,pub bytes:Vec<u8>}
struct Entry{
    name:String,method:u16,flags:u16,crc:u32,compressed:usize,uncompressed:usize,
    local:usize,is_dir:bool,
}
fn u16at(b:&[u8],i:usize)->Result<u16,Error>{Ok(u16::from_le_bytes(b.get(i..i+2).ok_or(Error::Invalid("truncated ZIP field"))?.try_into().unwrap()))}
fn u32at(b:&[u8],i:usize)->Result<u32,Error>{Ok(u32::from_le_bytes(b.get(i..i+4).ok_or(Error::Invalid("truncated ZIP field"))?.try_into().unwrap()))}
fn part(b:&[u8],start:usize,count:usize)->Result<&[u8],Error>{
    b.get(start..start.checked_add(count).ok_or(Error::Invalid("ZIP length overflow"))?).ok_or(Error::Invalid("truncated ZIP data"))
}
fn extras(mut bytes:&[u8])->Result<(),Error>{
    let mut ids=HashSet::new();
    while !bytes.is_empty(){
        let id=u16at(bytes,0)?;
        let len=usize::from(u16at(bytes,2)?);
        if matches!(id,0x0001|0x7075|0x9901|0x000d|0x756e)||!ids.insert(id){
            return Err(Error::Unsupported("ZIP64, alternate path, encrypted or conflicting ZIP metadata"));
        }
        bytes=bytes.get(4+len..).ok_or(Error::Invalid("truncated ZIP extra field"))?;
    }
    Ok(())
}
fn normalized_path(name:&str)->Result<(String,bool),Error>{
    if name.is_empty()||name.len()>1024||name.starts_with('/')||name.contains(['\\',':'])
        ||name.chars().any(|c|c.is_control()||matches!(c,'\u{061c}'|'\u{200e}'|'\u{200f}'|'\u{202a}'..='\u{202e}'|'\u{2066}'..='\u{2069}')){
        return Err(Error::Invalid("unsafe ZIP path"));
    }
    let dir=name.ends_with('/');
    let relative=name.strip_suffix('/').unwrap_or(name);
    if relative.split('/').count()>48{return Err(Error::Invalid("ZIP path depth"));}
    for p in relative.split('/'){
        if p.is_empty()||p=="."||p==".."||p.ends_with(['.',' '])||p.len()>255{
            return Err(Error::Invalid("ZIP traversal or nonportable path"));
        }
        // Reject compatibility characters that normalize to a separator,
        // a traversal segment, trailing space or reserved device spelling.
        let normalized=p.nfkc().collect::<String>();
        if normalized.is_empty()||normalized=="."||normalized==".."||normalized.contains(['/', '\\', ':'])
            ||normalized.ends_with(['.',' ']){
            return Err(Error::Invalid("unsafe normalized ZIP path"));
        }
        let stem=normalized.split('.').next().unwrap_or("").to_ascii_uppercase();
        if matches!(stem.as_str(),"CON"|"PRN"|"AUX"|"NUL")
            || (stem.len()==4 && (stem.starts_with("COM")||stem.starts_with("LPT"))&&matches!(stem.as_bytes()[3],b'1'..=b'9')){
            return Err(Error::Invalid("reserved ZIP path component"));
        }
    }
    Ok((relative.nfkc().flat_map(char::to_lowercase).collect(),dir))
}
fn register_prefix(prefixes:&mut HashMap<String,String>,bytes:&mut usize,prefix:&str)->Result<(),Error>{
    let normalized=prefix.nfkc().flat_map(char::to_lowercase).collect::<String>();
    match prefixes.entry(normalized){
        std::collections::hash_map::Entry::Vacant(v)=>{
            *bytes=bytes.checked_add(v.key().len()+prefix.len()).ok_or(Error::Invalid("ZIP path prefix budget"))?;
            if *bytes>MAX_PREFIX_BYTES{return Err(Error::Invalid("ZIP path prefix budget"));}
            v.insert(prefix.to_owned());
        },
        std::collections::hash_map::Entry::Occupied(o) if o.get()!=prefix=>
            return Err(Error::Invalid("aliased ZIP directory prefix")),
        _=>{},
    }
    Ok(())
}
fn directory(b:&[u8])->Result<(Vec<Entry>,usize),Error>{
    if b.len()<22||b.len()>MAX_ARCHIVE_BYTES{return Err(Error::Invalid("ZIP archive byte limit"));}
    let start=b.len().saturating_sub(65_557);
    let mut tail=None;
    for i in (start..=b.len()-22).rev(){
        if b.get(i..i+4)==Some(b"PK\x05\x06")&&i+22+usize::from(u16at(b,i+20)?)==b.len()
            && tail.replace(i).is_some(){return Err(Error::Invalid("ambiguous ZIP directory end"));}
    }
    let end=tail.ok_or(Error::Invalid("missing ZIP32 directory end"))?;
    let count=usize::from(u16at(b,end+10)?);
    let start=u32at(b,end+16)? as usize;
    let size=u32at(b,end+12)? as usize;
    if u16at(b,end+4)?!=0||u16at(b,end+6)?!=0||usize::from(u16at(b,end+8)?)!=count
        ||count==0||count>MAX_FILES||start.checked_add(size)!=Some(end){
        return Err(Error::Invalid("multi-disk, ZIP64 or invalid central directory"));
    }
    let mut at=start;
    let mut entries=Vec::with_capacity(count);
    let mut names=HashMap::new();
    let mut prefixes=HashMap::new();
    let mut prefix_bytes=0;
    let mut total=0usize;
    for _ in 0..count{
        if part(b,at,4)?!=b"PK\x01\x02"{return Err(Error::Invalid("ZIP central header"));}
        let needed=u16at(b,at+6)?;
        let flags=u16at(b,at+8)?;
        let method=u16at(b,at+10)?;
        let crc=u32at(b,at+16)?;
        let compressed=u32at(b,at+20)? as usize;
        let uncompressed=u32at(b,at+24)? as usize;
        let name_len=usize::from(u16at(b,at+28)?);
        let extra_len=usize::from(u16at(b,at+30)?);
        let comment_len=usize::from(u16at(b,at+32)?);
        let disk=u16at(b,at+34)?;
        let attr=u32at(b,at+38)?;
        let local=u32at(b,at+42)? as usize;
        let mode=(attr>>16)&0o170000;
        let permitted_flags=0x0800|0x0008|if method==8{0x0006}else{0};
        if needed>20||disk!=0||!matches!(method,0|8)||flags&!permitted_flags!=0
            ||!matches!(mode,0|0o100000|0o040000)||compressed>MAX_ARCHIVE_BYTES||uncompressed>MAX_SINGLE{
            return Err(Error::Unsupported("encrypted, special, ZIP64 or over-budget archive entry"));
        }
        total=total.checked_add(uncompressed).ok_or(Error::Invalid("ZIP expansion limit"))?;
        if total>MAX_UNCOMPRESSED_BYTES{return Err(Error::Invalid("ZIP expansion limit"));}
        let name=std::str::from_utf8(part(b,at+46,name_len)?).map_err(|_|Error::Invalid("ZIP path encoding"))?.to_owned();
        let (key,is_dir)=normalized_path(&name)?;
        let receipt=format!("extension/{}",store::RECEIPT_NAME);
        if key==receipt||key.strip_prefix(&receipt).is_some_and(|rest|rest.starts_with('/')){
            return Err(Error::Invalid("reserved FE Code installation receipt path"));
        }
        // Directory prefixes must have one exact spelling, even if two
        // different descendants would otherwise have distinct full keys.
        let relative=name.trim_end_matches('/');
        for (i,_) in relative.match_indices('/'){
            register_prefix(&mut prefixes,&mut prefix_bytes,&relative[..i])?;
        }
        if is_dir{register_prefix(&mut prefixes,&mut prefix_bytes,relative)?;}
        if (is_dir&&mode==0o100000)||(!is_dir&&(mode==0o040000||attr&0x10!=0))
            ||is_dir&&(uncompressed!=0||compressed!=0||crc!=0||method!=0)
            ||names.insert(key,is_dir).is_some(){
            return Err(Error::Invalid("duplicate, special or mismatched ZIP path"));
        }
        extras(part(b,at+46+name_len,extra_len)?)?;
        at=at.checked_add(46+name_len+extra_len+comment_len).ok_or(Error::Invalid("ZIP directory overflow"))?;
        if at>end{return Err(Error::Invalid("ZIP directory bounds"));}
        entries.push(Entry{name,method,flags,crc,compressed,uncompressed,local,is_dir});
    }
    if at!=end{return Err(Error::Invalid("ZIP central directory trailing data"));}
    for key in names.keys(){
        for (i,_) in key.match_indices('/'){
            if names.get(&key[..i])==Some(&false){return Err(Error::Invalid("ZIP file/directory collision"));}
        }
    }
    Ok((entries,start))
}
fn local_data<'a>(bytes:&'a[u8],entry:&Entry,central:usize)->Result<(&'a[u8],usize),Error>{
    let at=entry.local;
    if at>=central||part(bytes,at,4)?!=b"PK\x03\x04"{return Err(Error::Invalid("ZIP local header"));}
    let needed=u16at(bytes,at+4)?;
    let flags=u16at(bytes,at+6)?;
    let method=u16at(bytes,at+8)?;
    let crc=u32at(bytes,at+14)?;
    let compressed=u32at(bytes,at+18)? as usize;
    let uncompressed=u32at(bytes,at+22)? as usize;
    let n=usize::from(u16at(bytes,at+26)?);
    let x=usize::from(u16at(bytes,at+28)?);
    let descriptor=flags&8!=0;
    if needed>20||flags!=entry.flags||method!=entry.method||part(bytes,at+30,n)?!=entry.name.as_bytes()
        ||(!descriptor&&(crc!=entry.crc||compressed!=entry.compressed||uncompressed!=entry.uncompressed))
        ||(descriptor&&((crc!=0&&crc!=entry.crc)||(compressed!=0&&compressed!=entry.compressed)
            ||(uncompressed!=0&&uncompressed!=entry.uncompressed))){
        return Err(Error::Invalid("ZIP central/local header mismatch"));
    }
    extras(part(bytes,at+30+n,x)?)?;
    let data_start=at.checked_add(30+n+x).ok_or(Error::Invalid("ZIP local overflow"))?;
    let mut end=data_start.checked_add(entry.compressed).ok_or(Error::Invalid("ZIP data overflow"))?;
    let data=part(bytes,data_start,entry.compressed)?;
    if descriptor{
        if bytes.get(end..end+4)==Some(b"PK\x07\x08"){end+=4;}
        if u32at(bytes,end)?!=entry.crc||u32at(bytes,end+4)? as usize!=entry.compressed||u32at(bytes,end+8)? as usize!=entry.uncompressed{
            return Err(Error::Invalid("ZIP data descriptor mismatch"));
        }
        end+=12;
    }
    if end>central{return Err(Error::Invalid("ZIP local data crosses directory"));}
    Ok((data,end))
}
fn unpack(entry:&Entry,data:&[u8],cancel:&Cancellation)->Result<Vec<u8>,Error>{
    cancel.check()?;
    let mut out=Vec::with_capacity(entry.uncompressed.min(256*1024));
    if entry.method==0{
        if data.len()!=entry.uncompressed{return Err(Error::Invalid("stored ZIP size mismatch"));}
        out.extend_from_slice(data);
    }else{
        let mut decoder=DeflateDecoder::new(data);
        let mut chunk=[0u8;32*1024];
        loop{
            cancel.check()?;
            let n=decoder.read(&mut chunk)?;
            if n==0{break;}
            if out.len().saturating_add(n)>entry.uncompressed{return Err(Error::Invalid("ZIP deflate expansion exceeds reviewed size"));}
            out.extend_from_slice(&chunk[..n]);
        }
        if decoder.total_in()!=data.len() as u64{return Err(Error::Invalid("trailing compressed ZIP bytes"));}
    }
    if out.len()!=entry.uncompressed||crc32fast::hash(&out)!=entry.crc{return Err(Error::Invalid("ZIP entry size or CRC mismatch"));}
    Ok(out)
}
#[derive(Deserialize)]
struct Manifest{publisher:String,name:String,version:String,license:Option<String>}
fn license_text(files:&[FileData],license:Option<&str>)->Option<String>{
    let preferred=license.and_then(|s|s.strip_prefix("SEE LICENSE IN "));
    let file=files.iter().find(|f|preferred.is_some_and(|p|f.path==Path::new(p)))
        .or_else(||files.iter().find(|f|matches!(f.path.to_str(),Some("LICENSE"|"LICENSE.txt"|"LICENSE.md"|"LICENCE"|"LICENCE.txt"))))?;
    let text=std::str::from_utf8(&file.bytes).ok()?;
    if text.contains('\0'){return None;}
    let mut end=text.len().min(MAX_LICENSE);
    while !text.is_char_boundary(end){end-=1;}
    let mut out=text[..end].chars().map(|c|match c{
        '\n'|'\r'|'\t'=>c,'\u{061c}'|'\u{200e}'|'\u{200f}'|'\u{202a}'..='\u{202e}'|'\u{2066}'..='\u{2069}'=>'�',
        c if c.is_control()=>'�',c=>c
    }).collect::<String>();
    if end<text.len(){out.push_str("\n[License text truncated to 64 KiB; inspect the complete installed license document.]");}
    Some(out)
}
pub(crate) fn review(bytes:Vec<u8>,source:String,release:Option<(&Release,bool)>,cancel:&Cancellation)->Result<ReviewedVsix,Error>{
    cancel.check()?;
    let sha256=digest(&bytes);
    let (mut entries,central)=directory(&bytes)?;
    entries.sort_by_key(|e|e.local);
    let mut end=0;
    let mut files=Vec::new();
    let mut directories=Vec::new();
    let mut total=0usize;
    for entry in entries{
        cancel.check()?;
        if entry.local!=end{return Err(Error::Invalid("overlapping, gapped or prefixed ZIP local entries"));}
        let (data,next)=local_data(&bytes,&entry,central)?;
        end=next;
        let out=unpack(&entry,data,cancel)?;
        // VSIX container metadata is validated but never extracted.
        if let Some(relative)=entry.name.strip_prefix("extension/"){
            if entry.is_dir{
                let relative=relative.trim_end_matches('/');
                if !relative.is_empty(){directories.push(PathBuf::from(relative));}
            }else{
                if relative.is_empty(){return Err(Error::Invalid("empty extension file path"));}
                total+=out.len();
                files.push(FileData{path:PathBuf::from(relative),bytes:out});
            }
        }
    }
    if end!=central{return Err(Error::Invalid("ZIP unaccounted local bytes"));}
    let manifest=files.iter().find(|f|f.path==Path::new("package.json")).ok_or(Error::Invalid("VSIX extension/package.json missing"))?;
    if manifest.bytes.len()>MAX_MANIFEST{return Err(Error::Invalid("extension manifest byte limit"));}
    let manifest:Manifest=serde_json::from_slice(&manifest.bytes)?;
    let id=ExtensionId::new(&manifest.publisher,&manifest.name)?;
    let version=version(&manifest.version)?;
    let license=manifest.license.map(|s|bounded_label(&s,1024)).transpose()?;
    if let Some((release,_))=release{
        if release.id!=id||release.version!=version||release.license.as_ref().is_some_and(|l|Some(l)!=license.as_ref()){
            return Err(Error::Invalid("downloaded manifest identity/version/license mismatch"));
        }
    }
    let license_text=license_text(&files,license.as_deref());
    let summary=ReviewSummary{id,version,license,license_text,sha256,files:files.len(),uncompressed_bytes:total as u64,
        source,registry_checksum_verified:release.is_some_and(|(_,verified)|verified)};
    Ok(ReviewedVsix{summary,files,directories,from_registry:release.is_some()})
}

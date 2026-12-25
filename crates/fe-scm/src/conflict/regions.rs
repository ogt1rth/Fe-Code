//! A bounded three-way, in-memory conflict transcript. Resolution never
//! writes Git data. The selected marker range must be uniquely identified in
//! a result buffer made from this exact transcript (plus prior accepted
//! choices), not merely a pair of similar-looking text fragments.
use crate::Error;
use std::ops::Range;

pub const MAX_RESULT_BYTES:usize=2*1024*1024;
const MAX_REGIONS:usize=128;
const MAX_STATES:usize=1024;

#[derive(Debug,Clone,Copy,PartialEq,Eq)]
pub enum Choice{Current,Incoming,Both}
#[derive(Debug,Clone,PartialEq,Eq)]
pub struct ConflictRegion{
    pub current:String,
    pub base:Option<String>,
    pub incoming:String,
}
impl ConflictRegion{
    fn chosen(&self,choice:Choice)->String{
        match choice{
            Choice::Current=>self.current.clone(),
            Choice::Incoming=>self.incoming.clone(),
            Choice::Both=>format!("{}{}",self.current,self.incoming),
        }
    }
    fn matches_result(&self,other:&Self)->bool{
        self.current==other.current && self.incoming==other.incoming
            && other.base.as_ref().is_none_or(|base|self.base.as_ref()==Some(base))
    }
}
#[derive(Debug,Clone,PartialEq,Eq)]
pub struct MergeEdit{
    pub region:usize,
    pub range:Range<usize>,
    pub expected:String,
    pub replacement:String,
    pub choice:Choice,
}
#[derive(Debug,Clone,PartialEq,Eq)]
pub struct MergePlan{
    common:Vec<String>,
    regions:Vec<ConflictRegion>,
}
struct Marked{
    range:Range<usize>,
    parts:ConflictRegion,
}
#[derive(Clone,Copy,PartialEq,Eq)]
enum Marker{Start,Base,Divide,End}
fn marker(line:&str)->Result<Option<Marker>,()>{
    let line=line.strip_suffix('\n').unwrap_or(line);
    let line=line.strip_suffix('\r').unwrap_or(line);
    for (prefix,kind) in [("<<<<<<<",Marker::Start),("|||||||",Marker::Base),("=======",Marker::Divide),(">>>>>>>",Marker::End)]{
        if let Some(suffix)=line.strip_prefix(prefix){
            if (kind==Marker::Divide && suffix.is_empty()) ||
                (kind!=Marker::Divide && (suffix.is_empty() || suffix.starts_with(' ')) && !suffix.chars().any(char::is_control)){
                return Ok(Some(kind));
            }
            return Err(());
        }
    }
    Ok(None)
}
fn parse(text:&str)->Option<Vec<Marked>>{
    if text.len()>MAX_RESULT_BYTES{return None;}
    let mut regions=Vec::new();
    let mut offset=0usize;
    let mut start=None;
    let mut current_start=0;
    let mut current_end=None;
    let mut base_start=None;
    let mut base_end=None;
    let mut incoming_start=None;
    for line in text.split_inclusive('\n'){
        let next=offset+line.len();
        match marker(line).ok()?{
            None=>{},
            Some(Marker::Start) if start.is_none()=>{
                if !line.ends_with('\n'){return None;}
                start=Some(offset);current_start=next;current_end=None;
                base_start=None;base_end=None;incoming_start=None;
            }
            Some(Marker::Base) if start.is_some() && current_end.is_none() && incoming_start.is_none()=>{
                if !line.ends_with('\n'){return None;}
                current_end=Some(offset);base_start=Some(next);
            }
            Some(Marker::Divide) if start.is_some() && incoming_start.is_none()=>{
                if !line.ends_with('\n'){return None;}
                if base_start.is_some(){base_end=Some(offset);}else{current_end=Some(offset);}
                incoming_start=Some(next);
            }
            Some(Marker::End) if start.is_some() && incoming_start.is_some()=>{
                let base=match (base_start,base_end){(Some(a),Some(b))=>Some(text[a..b].to_owned()),(None,None)=>None,_=>return None};
                regions.push(Marked{range:start.take()?..next,parts:ConflictRegion{
                    current:text[current_start..current_end?].to_owned(),
                    base,incoming:text[incoming_start?..offset].to_owned()
                }});
                if regions.len()>MAX_REGIONS{return None;}
            }
            _=>return None,
        }
        offset=next;
    }
    if start.is_some(){return None;}Some(regions)
}
impl MergePlan{
    pub(super) fn from_stages(base:&str,current:&str,incoming:&str)->Result<Option<Self>,Error>{
        // An absent final newline or preexisting marker-like line would
        // make the exact literal result transcript ambiguous.
        for text in [base,current,incoming]{
            if (!text.is_empty() && !text.ends_with('\n')) || text.split_inclusive('\n').any(|l|!matches!(marker(l),Ok(None))){
                return Ok(None);
            }
        }
        let mut b=git2::MergeFileInput::new();b.content(base.as_bytes());
        let mut c=git2::MergeFileInput::new();c.content(current.as_bytes());
        let mut i=git2::MergeFileInput::new();i.content(incoming.as_bytes());
        let mut opts=git2::MergeFileOptions::new();
        opts.style_diff3(true).marker_size(7);
        opts.ancestor_label("FE Base")?;
        opts.our_label("FE Current")?;
        opts.their_label("FE Incoming")?;
        let result=git2::merge_file(&b,&c,&i,Some(&mut opts))?;
        if result.is_automergeable(){return Ok(None);}
        let Ok(text)=std::str::from_utf8(result.content())else{return Ok(None);};
        let Some(marked)=parse(text)else{return Ok(None);};
        if marked.is_empty(){return Ok(None);}
        let mut common=Vec::new();let mut regions=Vec::new();let mut pos=0;
        for entry in marked{
            if entry.parts.base.is_none(){return Ok(None);}
            common.push(text[pos..entry.range.start].to_owned());
            regions.push(entry.parts);pos=entry.range.end;
        }
        common.push(text[pos..].to_owned());
        Ok(Some(Self{common,regions}))
    }
    pub fn regions(&self)->&[ConflictRegion]{&self.regions}
    /// Determine a single exact marker range in the supplied result buffer.
    /// Accept standard or diff3 labels and already-applied Current/Incoming/
    /// Both choices. Arbitrary surrounding edits, custom/conflicting marker
    /// grammar, mismatches and ambiguous alignments all decline the action.
    pub fn review(&self,buffer:&str,region:usize,choice:Choice)->Option<MergeEdit>{
        let candidate=self.regions.get(region)?;
        let markers=parse(buffer)?;
        #[derive(Clone,PartialEq,Eq,Hash)]
        struct State{pos:usize,selected:Option<Range<usize>>}
        let mut states=vec![State{pos:0,selected:None}];
        for (idx,expected) in self.regions.iter().enumerate(){
            let shared=&self.common[idx];
            let mut next=std::collections::HashSet::new();
            for mut state in states{
                if !buffer.get(state.pos..)?.starts_with(shared){continue;}
                state.pos+=shared.len();
                if let Ok(n)=markers.binary_search_by_key(&state.pos,|m|m.range.start){
                    let actual=&markers[n];
                    if !expected.matches_result(&actual.parts){continue;}
                    if idx==region{state.selected=Some(actual.range.clone());}
                    state.pos=actual.range.end;
                    next.insert(state);
                }else{
                    for accepted in [Choice::Current,Choice::Incoming,Choice::Both]{
                        let text=expected.chosen(accepted);
                        if buffer.get(state.pos..)?.starts_with(&text){
                            let mut state=state.clone();state.pos+=text.len();next.insert(state);
                        }
                    }
                }
                if next.len()>MAX_STATES{return None;}
            }
            if next.is_empty(){return None;}
            states=next.into_iter().collect();
        }
        states.retain(|s|buffer.get(s.pos..)==self.common.last().map(String::as_str));
        if states.len()!=1{return None;}
        let range=states.pop()?.selected?;
        let replacement=candidate.chosen(choice);
        if buffer.len()-range.len()+replacement.len()>MAX_RESULT_BYTES{return None;}
        Some(MergeEdit{region,expected:buffer[range.clone()].to_owned(),range,replacement,choice})
    }
}

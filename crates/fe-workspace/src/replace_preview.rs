//! Read-only, complete, bounded replacement plan for ONE selected UTF-8 file.
//! This module has no write API. Every affected line is shown in full; a limit
//! refuses the preview rather than staging a misleading partial replacement.
use super::{invalid, text_search::Matcher, TextSearchOptions};
use std::{borrow::Cow,io,ops::Range,sync::Arc};
use fe_find::{preserve_match_case,ReplacementTemplate};

pub const MAX_REPLACE_FILE: usize=1024*1024;
pub const MAX_REPLACEMENT: usize=4096;
const MAX_EDITS:usize=512;
const MAX_REVIEW_BYTES:usize=64*1024;
const MAX_LINE:usize=4096;

#[derive(Debug)]
pub struct ReplaceLine {pub number:usize, pub before:Range<usize>, pub after:String}
#[derive(Debug)]
pub struct FileReplacePreview {
    pub lines:Vec<ReplaceLine>,
    pub matches:usize,
    source:Arc<str>,
    splice:Range<usize>,
    inserted:String,
}
impl FileReplacePreview {
    pub fn source(&self)->&str {&self.source}
    pub fn splice(&self)->(Range<usize>,&str){(self.splice.clone(),&self.inserted)}
    pub fn build(source:Arc<str>,query:&str,replacement:&str,opts:TextSearchOptions)->io::Result<Self>{
        Self::build_with_case(source,query,replacement,opts,false)
    }
    pub fn build_with_case(source:Arc<str>,query:&str,replacement:&str,opts:TextSearchOptions,preserve:bool)->io::Result<Self>{
        if source.len()>MAX_REPLACE_FILE {return Err(invalid("Replace preview is limited to 1 MiB per file."));}
        if query.is_empty() || query.contains(['\r','\n']) {return Err(invalid("Enter a single-line search pattern."));}
        if replacement.len()>MAX_REPLACEMENT || replacement.contains(['\r','\n','\0']) {
            return Err(invalid("Enter a single-line replacement of at most 4096 bytes."));
        }
        let matcher=Matcher::new(query,opts)?;
        if opts.regex && unsupported_reference(replacement) {
            return Err(invalid("Named, input-prefix and input-suffix replacement references are not supported."));
        }
        let template=if opts.regex && !preserve {
            Some(ReplacementTemplate::new(replacement,true).map_err(|e|io::Error::other(e.to_string()))?)
        } else {None};
        if matches!(&matcher,Matcher::Pattern(regex) if regex.captures_len()>101) {
            return Err(invalid("A replacement may capture at most 100 groups."));
        }
        let (mut lines,mut edits)=(Vec::new(),Vec::<(Range<usize>,Cow<'_,str>)>::new());
        let (mut start,mut number,mut review_bytes)=(0,0,0usize);
        // Separate CR, LF and CRLF without normalizing any source bytes.
        while start<source.len() {
            number+=1;
            let rest=&source[start..];
            let len=rest.find(['\r','\n']).unwrap_or(rest.len());
            let line=&rest[..len];
            let first=edits.len();
            let mut expanded_bytes=0usize;
            let check=|n:usize|->io::Result<()> {
                if n>=MAX_EDITS {return Err(invalid("Too many matches for one reviewed file (512 maximum)."));}
                if line.len()>MAX_LINE {return Err(invalid("A matching line is too long to preview in full."));}
                Ok(())
            };
            if opts.regex {
                let Matcher::Pattern(regex)=&matcher else{return Err(invalid("No regular expression available."));};
                for captures in regex.captures_iter(line){
                    check(edits.len())?;
                    let m=captures.get(0).expect("regex captures contain the full match");
                    let value=if let Some(template)=&template {template.expand_capped(&captures,MAX_LINE)}
                        else {ReplacementTemplate::new(&preserve_match_case(m.as_str(),replacement),true)
                            .and_then(|t|t.expand_capped(&captures,MAX_LINE))}.map_err(|e|io::Error::other(e.to_string()))?;
                    expanded_bytes+=value.len();
                    if expanded_bytes>MAX_LINE{return Err(invalid("A replacement line is too long to preview in full."));}
                    if value.contains(['\r','\n','\0']){return Err(invalid("Multi-line replacement output is not supported by this review."));}
                    edits.push((start+m.start()..start+m.end(),Cow::Owned(value)));
                }
            } else {
                let mut failure=None;
                matcher.visit(line,|r|{
                    if let Err(e)=check(edits.len()){failure=Some(e);return false;}
                    let text=if preserve {Cow::Owned(preserve_match_case(&line[r.clone()],replacement))} else {Cow::Borrowed(replacement)};
                    expanded_bytes+=text.len();
                    if expanded_bytes>MAX_LINE {failure=Some(invalid("A replacement line is too long to preview in full."));return false;}
                    edits.push((start+r.start..start+r.end,text));true
                });
                if let Some(e)=failure {return Err(e);}
            }
            if edits.len()>first {
                let mut after=String::new();
                let mut prev=start;
                for (r,value) in &edits[first..] {
                    if after.len()+(r.start-prev)+value.len()>MAX_LINE {
                        return Err(invalid("A replacement line is too long to preview in full."));
                    }
                    after.push_str(&source[prev..r.start]);after.push_str(value);prev=r.end;
                }
                after.push_str(&source[prev..start+len]);
                if after.len()>MAX_LINE {return Err(invalid("A replacement line is too long to preview in full."));}
                review_bytes+=line.len()+after.len();
                if review_bytes>MAX_REVIEW_BYTES {return Err(invalid("The complete before/after review exceeds 64 KiB."));}
                lines.push(ReplaceLine{number,before:start..start+len,after});
            }
            let end=start+len;
            start=end+if source[end..].starts_with("\r\n"){2}else if end<source.len(){1}else{0};
        }
        let (Some((first,_)),Some((last,_)))=(edits.first(),edits.last()) else {
            return Err(invalid("No matches remain in this file."));
        };
        let splice=first.start..last.end;
        let removed=edits.iter().map(|(r,_)|r.len()).sum::<usize>();
        let added=edits.iter().map(|(_,s)|s.len()).sum::<usize>();
        if source.len()-removed+added>MAX_REPLACE_FILE {return Err(invalid("Replacement would exceed the 1 MiB preview limit."));}
        let mut inserted=String::with_capacity(splice.len()-removed+added);
        let mut prev=splice.start;
        for (r,v) in &edits {inserted.push_str(&source[prev..r.start]);inserted.push_str(v);prev=r.end;}
        if source[splice.clone()]==inserted {return Err(invalid("The replacement would not change this file."));}
        Ok(Self{source,lines,matches:edits.len(),splice,inserted})
    }
}

// Match the shared template scanner's escaping, including a literal $$.
fn unsupported_reference(s:&str)->bool {
    let mut chars=s.chars().peekable();
    while let Some(ch)=chars.next(){
        match ch {
            '\\'=>{chars.next();}
            '$'=>match chars.peek() {
                Some('$')=>{chars.next();}
                Some('<'|'\''|'`')=>return true,
                _=>{}
            },
            _=>{}
        }
    }
    false
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn exact_literal_review_preserves_mixed_line_endings_unicode_and_original_ranges() {
        let opts=TextSearchOptions{match_case:false,whole_word:true,regex:false};
        let plan=FileReplacePreview::build(Arc::from("λ CAT\r\nconcatenate cat\rcat!\nlast"),"cat","$1",opts).unwrap();
        assert_eq!(plan.matches,3);
        assert_eq!(plan.lines.iter().map(|r|(&plan.source()[r.before.clone()],r.after.as_str(),r.number)).collect::<Vec<_>>(),
            vec![("λ CAT","λ $1",1),("concatenate cat","concatenate $1",2),("cat!","$1!",3)]);
        let (range,replacement)=plan.splice();
        let mut text=plan.source().to_owned();
        text.replace_range(range,replacement);
        assert_eq!(text,"λ $1\r\nconcatenate $1\r$1!\nlast");
    }
    #[test]
    fn no_partial_review_for_truncation_long_lines_noop_or_unsupported_modes() {
        let o=TextSearchOptions::default();
        for (source,query,replace) in [("a".repeat(513),"a","b"),("a".repeat(4097),"a","b"),("a".into(),"a","a"),("a".into(),"z","c"),("a".into(),"a","\n")] {
            assert!(FileReplacePreview::build(source.into(),query,replace,o).is_err());
        }
        assert!(FileReplacePreview::build("a".into(),"(?=a)","c",TextSearchOptions{regex:true,..o}).is_err());
    }
    #[test]
    fn reviewed_capture_output_is_bounded_and_each_match_uses_its_own_bytes(){
        let opt=TextSearchOptions{regex:true,match_case:true,whole_word:false};
        let a=FileReplacePreview::build("É:8, Ω:22\r\nX:1".into(),r"(\p{L}):(\d+)",r"$2-\l$1-$$",opt).unwrap();
        assert_eq!(a.lines[0].after,"8-é-$, 22-ω-$");assert_eq!(a.lines[1].after,"1-x-$");
        assert!(FileReplacePreview::build("aaa".into(),r"(a+)",&"$1".repeat(1800),opt).is_err());
        assert!(FileReplacePreview::build("aaa".into(),"a",r"\n",opt).is_err());
        assert!(FileReplacePreview::build("aaa".into(),"a","$<name>",opt).is_err());
        let z=FileReplacePreview::build("éx".into(),"^","pre",opt).unwrap();assert_eq!(z.lines[0].after,"preéx");
    }
    #[test]
    fn case_preservation_changes_only_the_reviewed_replacement(){
        let opts=TextSearchOptions::default();
        let a=FileReplacePreview::build_with_case("CAT Cat cat".into(),"cat","dog",opts,true).unwrap();
        assert_eq!(a.lines[0].after,"DOG Dog dog");
        let b=FileReplacePreview::build_with_case("ABC abc".into(),r"(a)bc","$1-new",TextSearchOptions{regex:true,..opts},true).unwrap();
        assert_eq!(b.lines[0].after,"A-NEW a-new");
    }

}

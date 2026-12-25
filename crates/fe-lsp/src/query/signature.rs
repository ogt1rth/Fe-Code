//! LSP 3.17 SignatureHelp. Offsets in a parameter tuple are UTF-16 offsets
//! *inside its signature label*, not UTF-8 offsets or editor positions.
use super::*;
use std::ops::Range as ByteRange;

#[derive(Clone,Debug,PartialEq,Eq)]
pub struct Parameter{
    pub label:String, pub span:Option<ByteRange<usize>>, pub documentation:Option<String>,
}
#[derive(Clone,Debug,PartialEq,Eq)]
pub struct Signature{
    pub label:String,pub documentation:Option<String>,pub parameters:Vec<Parameter>,
    pub active_parameter:Option<usize>,
}
#[derive(Clone,Debug,PartialEq,Eq)]
pub struct SignatureHelp{pub signatures:Vec<Signature>,pub active_signature:usize}
const MAX_SIGNATURES:usize=32;
const MAX_PARAMETERS:usize=128;
const TOTAL:usize=256*1024;
fn charge(left:&mut usize,size:usize)->Result<()>{
    *left=left.checked_sub(size).ok_or_else(||invalid("signature help total display bound exceeded"))?;Ok(())
}
fn label(v:&Value,left:&mut usize)->Result<String>{
    let raw=v.as_str().ok_or_else(||invalid("missing signature or parameter label"))?;
    let s=bounded_display(raw,4096).ok_or_else(||invalid("signature label bound exceeded"))?;
    if s!=raw||s.is_empty(){return Err(invalid("signature label contains invalid display characters"));}
    charge(left,s.len())?;Ok(s)
}
fn docs(v:Option<&Value>,left:&mut usize)->Result<Option<String>>{
    let Some(v)=v.filter(|v|!v.is_null())else{return Ok(None);};
    if !v.is_string() && !matches!(v.get("kind").and_then(Value::as_str),Some("plaintext"|"markdown")){
        return Err(invalid("unrecognized signature documentation"));
    }
    let s=markup_text(v,16*1024)?;charge(left,s.len())?;Ok(Some(s))
}
fn active(v:Option<&Value>)->Result<Option<Option<usize>>>{
    match v{
        None=>Ok(None),Some(Value::Null)=>Ok(Some(None)),
        Some(v)=>Ok(Some(Some(v.as_u64().and_then(|n|u32::try_from(n).ok()).map(|n|n as usize)
            .ok_or_else(||invalid("invalid active signature or parameter"))?))),
    }
}
fn offset(label:&str,want:usize)->Option<usize>{
    let mut units=0;
    for (i,ch) in label.char_indices(){
        if units==want{return Some(i);}
        if units>want{return None;}
        units+=ch.len_utf16();
    }
    (units==want).then_some(label.len())
}
pub(super) fn parse(v:&Value)->Result<Option<SignatureHelp>>{
    if v.is_null(){return Ok(None);}
    let sigs=v.get("signatures").and_then(Value::as_array).ok_or_else(||invalid("signature help lacks signatures"))?;
    if sigs.len()>MAX_SIGNATURES{return Err(invalid("too many signatures"));}
    if sigs.is_empty(){return Ok(None);}
    let active_signature=active(v.get("activeSignature"))?.flatten().filter(|&i|i<sigs.len()).unwrap_or(0);
    let global=active(v.get("activeParameter"))?;
    let mut left=TOTAL;let mut signatures=Vec::with_capacity(sigs.len());
    for s in sigs{
        let title=label(&s["label"],&mut left)?;
        let documentation=docs(s.get("documentation"),&mut left)?;
        let mut parameters=Vec::new();let mut search_at=0;
        if let Some(raw)=s.get("parameters"){
            let params=raw.as_array().ok_or_else(||invalid("signature parameters must be an array"))?;
            if params.len()>MAX_PARAMETERS{return Err(invalid("too many signature parameters"));}
            for p in params{
                let (name,span)=if let Some(pair)=p["label"].as_array(){
                    let [start,end]=pair.as_slice() else{return Err(invalid("parameter offsets must be a pair"));};
                    let to_byte=|x:&Value|x.as_u64().and_then(|n|usize::try_from(n).ok()).and_then(|n|offset(&title,n));
                    let (Some(a),Some(b))=(to_byte(start),to_byte(end))else{return Err(invalid("signature offset is not a UTF-16 boundary"));};
                    let sub=title.get(a..b).ok_or_else(||invalid("reversed signature label range"))?;
                    charge(&mut left,sub.len())?;(sub.to_owned(),Some(a..b))
                }else{
                    let sub=label(&p["label"],&mut left)?;
                    // Match whole parameter names in order. Never silently
                    // highlight part of the function name for a missing label.
                    let boundary=|c:char|!(c.is_alphanumeric()||c=='_');
                    let mut candidates=title[search_at..].match_indices(&sub).map(|(i,_)|i+search_at)
                        .filter(|&a|{let b=a+sub.len();
                            let left=sub.chars().next().is_some_and(boundary)||title[..a].chars().next_back().is_none_or(boundary);
                            let right=sub.chars().next_back().is_some_and(boundary)||title[b..].chars().next().is_none_or(boundary);
                            left&&right });
                    let first=candidates.next();
                    // In e.g. x(x), the string form alone cannot distinguish
                    // the callable name from its parameter. Keep the docs,
                    // but don't guess a bold argument; providers can send
                    // the offset pair to disambiguate.
                    let span=first.filter(|_|candidates.next().is_none()).map(|a|a..a+sub.len());
                    (sub,span)
                };
                if let Some(r)=&span{search_at=r.end;}
                parameters.push(Parameter{label:name,span,documentation:docs(p.get("documentation"),&mut left)?});
            }
        }
        let chosen=active(s.get("activeParameter"))?.or(global).unwrap_or(Some(0));
        let active_parameter=chosen.and_then(|i|(!parameters.is_empty()).then_some(if i<parameters.len(){i}else{0}));
        signatures.push(Signature{label:title,documentation,parameters,active_parameter});
    }
    Ok(Some(SignatureHelp{signatures,active_signature}))
}
#[cfg(test)]
mod tests{
    use super::*;use serde_json::json;
    #[test]
    fn tuple_is_utf16_inside_label_and_local_active_overrides_global(){
        let help=parse(&json!({"activeSignature":9,"activeParameter":0,"signatures":[{"label":"fn(😀, x)","parameters":[{"label":[3,5]},{"label":"x","documentation":{"kind":"markdown","value":"[literal](command:test)"}}],"activeParameter":1},{"label":"other()"}]})).unwrap().unwrap();
        assert_eq!(help.active_signature,0);let s=&help.signatures[0];assert_eq!(s.active_parameter,Some(1));
        assert_eq!(s.parameters[0].span,Some(3..7));assert_eq!(s.parameters[0].label,"😀");assert_eq!(s.parameters[1].span,Some(9..10));
        assert_eq!(s.parameters[1].documentation.as_deref(),Some("[literal](command:test)"));
        assert!(help.signatures[1].active_parameter.is_none());
    }
    #[test]
    fn ambiguous_literal_label_keeps_docs_but_never_highlights_callable_name(){
        let s=parse(&json!({"signatures":[{"label":"x(x)","parameters":[{"label":"x","documentation":"the argument"}]}]})).unwrap().unwrap();
        let p=&s.signatures[0].parameters[0];assert_eq!(p.span,None);assert_eq!(p.documentation.as_deref(),Some("the argument"));
    }
    #[test]
    fn malformed_offsets_types_and_unbounded_results_rejected(){
        for entry in [json!([1,2]),json!([3,1]),json!([0,99]),json!([0]),json!([-1,2]),json!([0,0.5]),json!(null)] {
            assert!(parse(&json!({"signatures":[{"label":"a😀b","parameters":[{"label":entry}]}]})).is_err());
        }
        assert!(parse(&json!({"signatures":[{"label":"bad\u{202e}label"}]})).is_err());
        assert!(parse(&json!({"signatures":vec![json!({"label":"f()"});MAX_SIGNATURES+1]})).is_err());
        assert!(parse(&json!({"activeParameter":"0","signatures":[{"label":"f()"}]})).is_err());
        assert_eq!(parse(&json!({"signatures":[]})).unwrap(),None);assert_eq!(parse(&Value::Null).unwrap(),None);
    }
}

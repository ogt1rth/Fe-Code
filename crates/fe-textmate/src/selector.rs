//! Scope-selector subset used by the bundled injections. Deliberately rejects
//! unbalanced and unrecognized constructs rather than broadening predicates.
pub(crate) fn priority(selector:&str,scopes:&[String])->Result<Option<i8>,()>{
    let alternatives=split_top(selector.trim(),&[',','|'])?;
    let mut best=None;
    for selector in alternatives {
        let (p,s)=if let Some(s)=selector.strip_prefix("L:"){(-1,s)}
        else if let Some(s)=selector.strip_prefix("R:"){(1,s)}
        else {(0,selector)};
        if evaluate(s.trim(),scopes,0)? {
            best=Some(best.map_or(p,|current:i8|current.min(p)));
        }
    }
    Ok(best)
}
fn scope_matches(pattern:&str,scope:&str)->bool{
    let mut parts=scope.split('.');
    for part in pattern.split('.') {
        let Some(actual)=parts.next()else{return false;};
        if part!="*"&&part!=actual{return false;}
    }
    true
}
fn split_top<'a>(s:&'a str,separators:&[char])->Result<Vec<&'a str>,()>{
    let mut level=0usize;
    let mut start=0;
    let mut out=Vec::new();
    for (idx,ch) in s.char_indices(){
        match ch {
            '('=>{level+=1;if level>16{return Err(());}},
            ')'=>{level=level.checked_sub(1).ok_or(())?;},
            _ if level==0&&separators.contains(&ch)=>{out.push(s[start..idx].trim());start=idx+ch.len_utf8();},
            _=>{}
        }
    }
    if level!=0{return Err(());}
    out.push(s[start..].trim());
    Ok(out)
}
fn evaluate(s:&str,scopes:&[String],depth:usize)->Result<bool,()>{
    if depth>24||s.is_empty(){return Err(());}
    let alternatives=split_top(s,&[',','|'])?;
    if alternatives.len()>1 {
        let mut matched=false;
        for alt in alternatives{matched|=evaluate(alt,scopes,depth+1)?;}
        return Ok(matched);
    }
    // Top-level exclusion operator must be surrounded by whitespace so a
    // hyphen in an actual scope identifier remains literal.
    let mut level=0;
    let mut neg=Vec::new();
    let mut start=0;
    for (i,ch) in s.char_indices(){
        match ch{'('=>level+=1,')'=>level-=1,'-' if level==0&&s[..i].ends_with(char::is_whitespace)&&s[i+1..].starts_with(char::is_whitespace)=>{
            neg.push(s[start..i].trim());start=i+1;
        },_=>{}}
    }
    if !neg.is_empty(){
        neg.push(s[start..].trim());
        let mut matched=evaluate(neg[0],scopes,depth+1)?;
        for item in &neg[1..]{matched&=!evaluate(item,scopes,depth+1)?;}
        return Ok(matched);
    }
    if s.starts_with('(')&&s.ends_with(')'){
        return evaluate(&s[1..s.len()-1],scopes,depth+1);
    }
    let mut cursor=0;
    for component in s.split_whitespace(){
        if !component.chars().all(|ch|ch.is_ascii_alphanumeric()||matches!(ch,'.'|'_'|'-'|'*')){
            return Err(());
        }
        let Some(next)=scopes[cursor..].iter().position(|scope|scope_matches(component,scope))else{return Ok(false);};
        cursor+=next+1;
    }
    Ok(true)
}
#[cfg(test)]
mod tests{
    use super::*;
    #[test]fn injection_priority_and_selector_exclusion(){
        let s=["text.html.markdown","meta.paragraph.markdown","string.quoted"].map(String::from);
        assert_eq!(priority("L:meta.paragraph.markdown - (comment, string)",&s),Ok(None));
        assert_eq!(priority("R:text.html meta.paragraph",&s),Ok(Some(1)));
        assert_eq!(priority("L:meta.paragraph.*",&s),Ok(Some(-1)));
    }
}

//! Source: Code-OSS src/vs/base/common/search.ts at 37fc5ba (MIT).
//! Match the case pattern of the selected text. Case mapping uses Unicode
//! scalars; no byte slicing of the first letter and no malformed surrogate.
pub fn preserve_match_case(found:&str,replacement:&str)->String{
    if found.is_empty() || replacement.is_empty(){return replacement.to_owned();}
    fn aligned(a:&str,b:&str,c:char)->bool{
        let n=a.bytes().filter(|&k|k==c as u8).count();
        n>0 && n==b.bytes().filter(|&k|k==c as u8).count()
    }
    let hyphen=aligned(found,replacement,'-');let under=aligned(found,replacement,'_');
    let delimiter=match (hyphen,under){(true,false)=>Some('-'),(false,true)=>Some('_'),_=>None};
    if let Some(d)=delimiter {
        return found.split(d).zip(replacement.split(d)).map(|(a,b)|preserve_match_case(a,b)).collect::<Vec<_>>().join(&d.to_string());
    }
    if found.to_uppercase()==found{return replacement.to_uppercase();}
    if found.to_lowercase()==found{return replacement.to_lowercase();}
    let first=found.chars().next().expect("nonempty");
    let mut chars=replacement.chars();
    let insert=chars.next().expect("nonempty");
    if first.to_lowercase().ne(std::iter::once(first)){
        insert.to_uppercase().chain(chars).collect()
    } else if first.to_uppercase().ne(std::iter::once(first)){
        insert.to_lowercase().chain(chars).collect()
    } else {replacement.to_owned()}
}

#[cfg(test)]
mod tests{
    use super::*;
    #[test]
    fn upper_lower_mixed_delimiters_and_unicode_keep_the_expected_case_pattern(){
        for (a,b,want) in [("SOME","new","NEW"),("some","New","new"),("MixedCase","tWo","TWo"),
            ("mixedCase","TWo","tWo"),("HTTP-id","server-Tag","SERVER-tag"),("Name_ID","item_key","Item_KEY"),
            ("ß","Ä","ä"),("Étage","straße","Straße"),("1","a","A"),("","MiX","MiX")]{
            assert_eq!(preserve_match_case(a,b),want,"{a:?} -> {b:?}");
        }
    }
}

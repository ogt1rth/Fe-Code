//! Source-driven path associations: pinned Code OSS language contributions.
use fancy_regex::{Regex, RegexBuilder};
use globset::{GlobBuilder, GlobMatcher};
use serde_json::Value;
use std::{collections::BTreeMap, path::Path};

#[derive(Clone, Debug, Default)]
pub struct Language {
    pub id: String,
    pub aliases: Vec<String>,
    pub scope: Option<String>,
}
#[derive(Default)]
pub(crate) struct Associations {
    pub languages: BTreeMap<String, Language>,
    filenames: Vec<(String, String)>,
    extensions: Vec<(String, String)>,
    patterns: Vec<(usize, bool, GlobMatcher, String)>,
    first_lines: Vec<(Regex, String)>,
    pub diagnostics: Vec<String>,
}
fn strings(value: &Value) -> impl Iterator<Item=&str> {
    value.as_array().into_iter().flatten().filter_map(Value::as_str)
}
impl Associations {
    pub fn from_index(index: &Value) -> Self {
        let mut result = Self::default();
        // Built-in core mode (not an extension contribution): pinned
        // src/vs/editor/common/languages/modesRegistry.ts.
        result.languages.insert("plaintext".into(),Language{id:"plaintext".into(),aliases:vec!["Plain Text".into(),"text".into()],scope:None});
        result.extensions.push((".txt".into(),"plaintext".into()));
        for entry in index["languages"].as_array().into_iter().flatten() {
            let Some(id) = entry["id"].as_str() else {continue};
            let language = result.languages.entry(id.into()).or_default();
            language.id = id.into();
            for alias in strings(&entry["aliases"]) {
                if !language.aliases.iter().any(|a|a==alias) {language.aliases.push(alias.into());}
            }
            for name in strings(&entry["filenames"]) {
                result.filenames.push((name.to_ascii_lowercase(),id.into()));
            }
            for ext in strings(&entry["extensions"]) {
                result.extensions.push((ext.to_ascii_lowercase(),id.into()));
            }
            for pattern in strings(&entry["filenamePatterns"]) {
                // Code OSS's filename pattern uses basename when no slash is present.
                match GlobBuilder::new(pattern).case_insensitive(true).literal_separator(true).build() {
                    Ok(glob)=>result.patterns.push((pattern.len(),pattern.contains('/'),glob.compile_matcher(),id.into())),
                    Err(e)=>result.diagnostics.push(format!("{id}: filename pattern {pattern}: {e}")),
                }
            }
            if let Some(first)=entry["firstLine"].as_str() {
                match RegexBuilder::new(first).backtrack_limit(20_000).delegate_size_limit(2<<20).build() {
                    Ok(regex)=>result.first_lines.push((regex,id.into())),
                    Err(e)=>result.diagnostics.push(format!("{id}: unsupported first-line expression: {e}")),
                }
            }
        }
        for grammar in index["grammars"].as_array().into_iter().flatten() {
            for contribution in grammar["contributions"].as_array().into_iter().flatten() {
                if let (Some(id),Some(scope))=(contribution["language"].as_str(),contribution["scopeName"].as_str()) {
                    let lang=result.languages.entry(id.into()).or_insert_with(||Language{id:id.into(),..Default::default()});
                    lang.scope=Some(scope.into());
                }
            }
        }
        result
    }
    pub fn detect(&self,path:&Path,first_line:Option<&str>)->Option<&Language>{
        let basename=path.file_name()?.to_str()?.to_ascii_lowercase();
        let path_string=path.to_string_lossy();
        if let Some((_,id))=self.filenames.iter().rev().find(|(name,_)|name==&basename){
            return self.languages.get(id);
        }
        if let Some((_,(_,_,_,id)))=self.patterns.iter().enumerate().filter(|(_,(_,with_path,glob,_))|glob.is_match(if *with_path{path_string.as_ref()}else{&basename})).max_by_key(|(idx,(len,_,_,_))|(*len,*idx)) {
            return self.languages.get(id);
        }
        if let Some((_,(_,id)))=self.extensions.iter().enumerate().filter(|(_, (ext,_))|basename.ends_with(ext)).max_by_key(|(idx,(ext,_))|(ext.len(),*idx)){
            return self.languages.get(id);
        }
        let first=first_line?;
        if first.len()>4096 {return None;}
        let first=first.strip_prefix('\u{feff}').unwrap_or(first);
        for (regex,id) in self.first_lines.iter().rev(){
            if regex.is_match(first).unwrap_or(false){return self.languages.get(id);}
        }
        None
    }
}
